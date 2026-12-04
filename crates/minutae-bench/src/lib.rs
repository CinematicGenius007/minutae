//! minutae-bench — an accuracy and latency bench for Minutae's speech-to-text.
//!
//! - [`asr`]: run the real `WhisperTranscriber` and the dictation post-processing
//!   over a JSONL manifest of WAV clips; write raw + final text and timings.
//! - [`score`]: corpus WER / CER, silent-clip insertion rate, name exact-match,
//!   p50/p95 decode time and real-time factor, per group.
//! - [`compare`]: paired bootstrap interval of WER(b) − WER(a) and the keep rule.
//!
//! Metrics and the bootstrap are implemented here (no external scoring crates) so
//! their behaviour is pinned by unit tests. See `README.md` and `docs/accuracy.md`.

pub mod asr;
pub mod compare;
pub mod metrics;
pub mod record;
pub mod score;
pub mod stats;
pub mod sysinfo;
