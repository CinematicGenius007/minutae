//! Test polling helpers.
//!
//! Rule: never use a fixed `sleep(...)` before asserting on background work in tests.
//! Fixed sleeps flake under CI load and slow down fast machines. Instead, poll for the
//! expected condition with [`wait_until`] / [`wait_for`] (sync) or [`wait_until_async`] /
//! [`wait_for_async`] (async) up to a generous deadline.

use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Polls `cond` until it returns `true` or `timeout` elapses.
/// Returns `true` if the condition became true before the deadline.
pub fn wait_until<F: FnMut() -> bool>(timeout: Duration, mut cond: F) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        std::thread::sleep(POLL_INTERVAL.min(deadline - now));
    }
}

/// Polls `f` until it returns `Some(T)` or `timeout` elapses.
pub fn wait_for<T, F: FnMut() -> Option<T>>(timeout: Duration, mut f: F) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(val) = f() {
            return Some(val);
        }
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        std::thread::sleep(POLL_INTERVAL.min(deadline - now));
    }
}

/// Async version of [`wait_until`]: polls `cond` until it returns `true` or `timeout` elapses.
pub async fn wait_until_async<F: FnMut() -> bool>(timeout: Duration, mut cond: F) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        tokio::time::sleep(POLL_INTERVAL.min(deadline - now)).await;
    }
}

/// Async version of [`wait_for`]: polls `f` until it returns `Some(T)` or `timeout` elapses.
pub async fn wait_for_async<T, F: FnMut() -> Option<T>>(timeout: Duration, mut f: F) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(val) = f() {
            return Some(val);
        }
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        tokio::time::sleep(POLL_INTERVAL.min(deadline - now)).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn wait_until_succeeds_when_background_thread_finishes() {
        let ready = Arc::new(AtomicBool::new(false));
        let r = ready.clone();
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(15));
            r.store(true, Ordering::SeqCst);
        });
        assert!(wait_until(Duration::from_secs(2), || {
            ready.load(Ordering::SeqCst)
        }));
        h.join().unwrap();
    }

    #[test]
    fn wait_until_returns_false_on_timeout() {
        assert!(!wait_until(Duration::from_millis(20), || false));
    }

    #[tokio::test]
    async fn wait_until_async_succeeds_and_times_out() {
        let ready = Arc::new(AtomicBool::new(false));
        let r = ready.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(15)).await;
            r.store(true, Ordering::SeqCst);
        });
        assert!(
            wait_until_async(Duration::from_secs(2), || ready.load(Ordering::SeqCst)).await
        );
        assert!(!wait_until_async(Duration::from_millis(20), || false).await);
        assert_eq!(
            wait_for_async(Duration::from_millis(50), || Some(42)).await,
            Some(42)
        );
    }
}
