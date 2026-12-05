//! minutae-dictation: hold a hotkey, speak, release, and the cleaned-up text
//! is typed wherever the cursor is.
//!
//! - [`DictationController`]: the hotkey state machine (hold / toggle /
//!   double-tap hands-free), driven by `key_down` / `key_up` from the app's
//!   global shortcut, emitting [`HudState`] and finished [`minutae_core::Dictation`]s.
//! - [`shortcuts`]: press/release global shortcuts from the XDG GlobalShortcuts
//!   portal (Wayland), with hold → toggle fallback when releases never arrive.
//! - [`postprocess`]: pure text cleanup (fillers, repeats, spoken punctuation,
//!   vocabulary, capitalisation).
//! - [`replacements`]: user "heard → phrase" pairs, applied after ASR and
//!   before the shape.
//! - [`correction`]: learns lexicon candidates from the user's edits of
//!   inserted text; [`common_words`] keeps ordinary English out of both.
//! - [`Inserter`] / [`SystemInserter`]: clipboard + simulated paste per OS,
//!   with copy-only fallbacks.
//! - [`AudioSource`] / [`SpeechToText`]: seams the app fills with the real
//!   capture and whisper crates.
//!
//! See docs/CROSS-PLATFORM.md §3 for the per-OS limits.

pub mod common_words;
pub mod controller;
pub mod correction;
pub mod fakes;
pub mod insert;
pub mod platform;
pub mod postprocess;
pub mod replacements;
pub mod shapes;
pub mod shortcuts;
pub mod source;

pub use common_words::is_common_word;
pub use controller::{
    DictationConfig, DictationController, DictationDeps, DictationEvent, DictationState,
    FinishedDictation, HudFixAction, HudState, QUICK_PRESETS,
};
pub use correction::{
    CorrectionCandidate, CorrectionKind, EditLessons, candidate_label, detect_corrections,
    detect_reverts, lessons_from_edit,
};
pub use insert::{CopyReason, InsertOutcome, Inserter, InsertionControl, SystemInserter};
pub use platform::{
    InsertionSupport, SessionKind, accessibility_trusted, frontmost_app_name, insertion_support,
    prompt_accessibility, refresh_paste_keycode, session_kind,
};
pub use replacements::{Replaced, Replacement, apply_replacements};
pub use shortcuts::{
    BoundShortcut, KeyAction, KeySink, PortalBinding, PortalError, ReleaseSupport, ShortcutId,
    ShortcutPortal, ShortcutRequest, ShortcutSignal, SignalTranslator, run_router, xdg_trigger,
};
pub use source::{AudioSource, SAMPLE_RATE, SpeechToText, SpellingSource};
