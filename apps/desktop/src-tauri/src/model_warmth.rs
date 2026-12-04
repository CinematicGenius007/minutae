//! Background-only dictation model lifecycle. No capture devices are touched here.
use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use tokio::{sync::mpsc, time::Instant};

#[async_trait]
pub(crate) trait ModelLifecycle: Send + Sync + 'static {
    fn enabled(&self) -> bool;
    fn is_warm(&self) -> bool;
    fn busy(&self) -> bool;
    fn idle_timeout(&self) -> Duration;
    async fn preload(&self) -> anyhow::Result<()>;
    async fn unload(&self);
}

pub(crate) struct ModelWarmer {
    backend: Arc<dyn ModelLifecycle>,
    requests: mpsc::Sender<()>,
}

impl ModelWarmer {
    pub fn start(backend: Arc<dyn ModelLifecycle>, rt: &tokio::runtime::Handle) -> Self {
        let (requests, rx) = mpsc::channel(1);
        rt.spawn(run(backend.clone(), rx));
        Self { backend, requests }
    }

    /// Never wait for model loading: capture starts immediately after this call.
    pub fn request(&self) -> bool {
        let warm = self.backend.is_warm();
        let _ = self.requests.try_send(());
        warm
    }
}

async fn run(backend: Arc<dyn ModelLifecycle>, mut requests: mpsc::Receiver<()>) {
    let mut last_use = Instant::now();
    let mut was_busy = false;
    // This task is started after window creation; yield before doing startup work.
    tokio::task::yield_now().await;
    if backend.enabled()
        && let Err(error) = backend.preload().await
    {
        tracing::warn!(%error, "dictation model preload failed");
    }
    let mut timer = tokio::time::interval(Duration::from_secs(30));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            request = requests.recv() => {
                if request.is_none() { break; }
                last_use = Instant::now();
                if backend.enabled() && let Err(error) = backend.preload().await {
                    tracing::warn!(%error, "dictation model preload failed");
                }
            }
            _ = timer.tick() => {
                let busy = backend.busy();
                if busy || was_busy {
                    last_use = Instant::now();
                    was_busy = busy;
                    continue;
                }
                let timeout = backend.idle_timeout();
                if !timeout.is_zero() && last_use.elapsed() >= timeout {
                    backend.unload().await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    struct Fake {
        enabled: bool,
        warm: AtomicBool,
        busy: AtomicBool,
        timeout: Duration,
        loads: AtomicUsize,
        unloads: AtomicUsize,
    }
    impl Fake {
        fn new(enabled: bool, minutes: u64) -> Arc<Self> {
            Arc::new(Self {
                enabled,
                warm: AtomicBool::new(false),
                busy: AtomicBool::new(false),
                timeout: Duration::from_secs(minutes * 60),
                loads: AtomicUsize::new(0),
                unloads: AtomicUsize::new(0),
            })
        }
    }
    #[async_trait]
    impl ModelLifecycle for Fake {
        fn enabled(&self) -> bool {
            self.enabled
        }
        fn is_warm(&self) -> bool {
            self.warm.load(SeqCst)
        }
        fn busy(&self) -> bool {
            self.busy.load(SeqCst)
        }
        fn idle_timeout(&self) -> Duration {
            self.timeout
        }
        async fn preload(&self) -> anyhow::Result<()> {
            self.loads.fetch_add(1, SeqCst);
            self.warm.store(true, SeqCst);
            Ok(())
        }
        async fn unload(&self) {
            if self.warm.swap(false, SeqCst) {
                self.unloads.fetch_add(1, SeqCst);
            }
        }
    }
    async fn settle() {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn startup_only_preloads_when_enabled() {
        for enabled in [true, false] {
            let fake = Fake::new(enabled, 30);
            let _warmer = ModelWarmer::start(fake.clone(), &tokio::runtime::Handle::current());
            settle().await;
            assert_eq!(fake.loads.load(SeqCst), usize::from(enabled));
        }
    }
    #[tokio::test(start_paused = true)]
    async fn idle_unloads_and_next_request_reloads() {
        let fake = Fake::new(true, 1);
        let warmer = ModelWarmer::start(fake.clone(), &tokio::runtime::Handle::current());
        settle().await;
        tokio::time::advance(Duration::from_secs(60)).await;
        settle().await;
        assert_eq!(fake.unloads.load(SeqCst), 1);
        assert!(!warmer.request());
        settle().await;
        assert!(fake.is_warm());
        assert_eq!(fake.loads.load(SeqCst), 2);
    }
    #[tokio::test(start_paused = true)]
    async fn idle_period_starts_after_processing_finishes() {
        let fake = Fake::new(true, 1);
        fake.busy.store(true, SeqCst);
        let _warmer = ModelWarmer::start(fake.clone(), &tokio::runtime::Handle::current());
        settle().await;
        tokio::time::advance(Duration::from_secs(120)).await;
        settle().await;
        fake.busy.store(false, SeqCst);
        tokio::time::advance(Duration::from_secs(30)).await;
        settle().await;
        tokio::time::advance(Duration::from_secs(59)).await;
        settle().await;
        assert!(fake.is_warm());
        tokio::time::advance(Duration::from_secs(31)).await;
        settle().await;
        assert!(!fake.is_warm());
    }

    #[tokio::test(start_paused = true)]
    async fn busy_or_zero_timeout_keeps_model_resident() {
        for minutes in [0, 1] {
            let fake = Fake::new(true, minutes);
            fake.busy.store(minutes != 0, SeqCst);
            let _warmer = ModelWarmer::start(fake.clone(), &tokio::runtime::Handle::current());
            settle().await;
            tokio::time::advance(Duration::from_secs(3600)).await;
            settle().await;
            assert_eq!(fake.unloads.load(SeqCst), 0);
        }
    }
}
