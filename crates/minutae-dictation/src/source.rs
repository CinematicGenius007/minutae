//! Seams to the audio and speech crates. The app wires the real
//! implementations (minutae-audio, minutae-asr); tests use `crate::fakes`.

use std::sync::{Arc, atomic::AtomicBool};

use async_trait::async_trait;
use tokio::sync::watch;
use uuid::Uuid;

use crate::replacements::Replacement;

/// Sample rate the controller expects from [`AudioSource::stop`].
pub const SAMPLE_RATE: u32 = 16_000;

/// Microphone capture for one dictation at a time.
pub trait AudioSource: Send + Sync {
    /// Opens the microphone. Called on key-down; must return quickly.
    fn start(&self) -> anyhow::Result<()>;
    /// Closes the microphone and returns everything captured since `start`,
    /// as 16 kHz mono f32 samples.
    fn stop(&self) -> anyhow::Result<Vec<f32>>;
    /// A fatal input problem: finish and transcribe what was captured so far.
    fn failed(&self) -> bool {
        false
    }
    /// A partial-audio warning, retained through stop so successful transcription
    /// still tells the user which portion of their dictation was lost.
    fn notice(&self) -> Option<String> {
        None
    }
    /// Input level in 0.0..=1.0 for the HUD meter. The controller reads it
    /// only while listening, so the source may publish all the time.
    fn levels(&self) -> watch::Receiver<f32>;
}

/// The user's lexicon: active spellings (used by both the speech decoder and
/// text cleanup) and active replacements (applied after ASR, before the shape).
#[async_trait]
pub trait SpellingSource: Send + Sync {
    async fn active_spellings(&self, app_scope: Option<&str>) -> anyhow::Result<Vec<String>>;

    /// Global replacements plus those scoped to `app_scope`.
    async fn active_replacements(
        &self,
        app_scope: Option<&str>,
    ) -> anyhow::Result<Vec<Replacement>>;

    /// Counts one use of each replacement that fired in a finished dictation.
    /// Best effort: the controller only logs a failure.
    async fn record_replacement_hits(&self, ids: &[Uuid]) -> anyhow::Result<()>;
}

/// Speech-to-text for a short clip. Heavy work should run off the async
/// executor (e.g. `spawn_blocking`) inside the implementation.
#[async_trait]
pub trait SpeechToText: Send + Sync {
    /// Request background model loading before capture. Returns whether it was already warm.
    /// Must never wait for the model.
    fn prepare(&self) -> bool {
        false
    }

    /// `vocabulary` is the user's word list, for use as a prompt/bias.
    /// Stop the transcription when `cancel` is set.
    async fn transcribe(
        &self,
        samples: &[f32],
        vocabulary: &[String],
        cancel: Arc<AtomicBool>,
    ) -> anyhow::Result<String>;
}
