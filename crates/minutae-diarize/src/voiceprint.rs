//! Per-speaker voice prints (docs/PLAN-LEARN.md, PPL-02).
//!
//! After diarization, each speaker's clean speech (stretches of at least
//! [`MIN_TURN_MS`] where nobody else talks) is embedded with the same CAM++ model
//! diarization uses, and the per-turn embeddings are averaged, weighted by length,
//! into one L2-normalised vector. A speaker with less than [`MIN_SPEECH_MS`] of clean
//! speech gets no print.
//!
//! **Voice prints are biometric data.** [`VoicePrint`]'s `Debug` never shows the
//! vector, nothing here logs an embedding, and the type is deliberately not
//! `Serialize`: storing one is an explicit act (PPL-01, PPL-08).
//!
//! [`voice_prints`] is pure apart from calling the embedder: no file, store or
//! pipeline access.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use minutae_core::{Segment, Track};
use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig};

use crate::{DiarizeError, DiarizeModels, Result, SpeakerTurn};

/// Sample rate every embedder input uses.
pub const EMBED_SAMPLE_RATE: u32 = 16_000;
/// Shortest clean stretch that is embedded. Shorter ones give noisy embeddings.
pub const MIN_TURN_MS: u64 = 1_500;
/// A speaker needs at least this much clean speech in total to get a print.
pub const MIN_SPEECH_MS: u64 = 15_000;

/// The mic file to take the local speaker's voice from: the echo-cancelled
/// `mic.clean.wav` when it exists (the raw mic also carries the other people
/// through the laptop speakers), else `mic.wav`.
pub fn mic_audio_path(recording_dir: &Path) -> PathBuf {
    let clean = recording_dir.join("mic.clean.wav");
    if clean.exists() {
        clean
    } else {
        recording_dir.join("mic.wav")
    }
}

/// Turns 16 kHz mono audio into a speaker embedding.
pub trait SpeakerEmbedder: Send + Sync {
    /// Embed 16 kHz mono f32 samples. Every call on one embedder returns the same length.
    fn embed(&self, samples: &[f32]) -> Result<Vec<f32>>;

    /// Identifies the model, so prints from different models are never compared (PPL-04).
    fn model_id(&self) -> String;
}

/// sherpa-onnx speaker embedding extractor over the diarization embedding model
/// (3D-Speaker CAM++, [`crate::EMBEDDING_FILE`]). Loaded on first use. Blocking.
pub struct SherpaEmbedder {
    model: PathBuf,
    threads: i32,
    engine: Mutex<Option<SpeakerEmbeddingExtractor>>,
}

impl SherpaEmbedder {
    /// Uses the downloaded diarization embedding model; `ModelMissing` if it isn't there.
    pub fn new(models: &DiarizeModels) -> Result<Self> {
        let path = models.embedding_path();
        if !path.exists() {
            return Err(DiarizeError::ModelMissing);
        }
        Ok(Self::with_path(path))
    }

    pub fn with_path(embedding_onnx: impl Into<PathBuf>) -> Self {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().min(4))
            .unwrap_or(2) as i32;
        Self {
            model: embedding_onnx.into(),
            threads,
            engine: Mutex::new(None),
        }
    }

    pub fn with_threads(mut self, threads: u32) -> Self {
        self.threads = threads.max(1) as i32;
        self
    }
}

impl SpeakerEmbedder for SherpaEmbedder {
    fn embed(&self, samples: &[f32]) -> Result<Vec<f32>> {
        let mut guard = self
            .engine
            .lock()
            .map_err(|_| DiarizeError::Engine("embedder lock poisoned".into()))?;
        if guard.is_none() {
            if !self.model.exists() {
                return Err(DiarizeError::ModelMissing);
            }
            let config = SpeakerEmbeddingExtractorConfig {
                model: Some(self.model.to_string_lossy().into_owned()),
                num_threads: self.threads,
                ..Default::default()
            };
            let engine = SpeakerEmbeddingExtractor::create(&config).ok_or_else(|| {
                DiarizeError::Engine("could not load the speaker embedding model".into())
            })?;
            *guard = Some(engine);
        }
        let engine = guard.as_ref().expect("engine initialised above");
        let stream = engine
            .create_stream()
            .ok_or_else(|| DiarizeError::Engine("could not create an embedding stream".into()))?;
        stream.accept_waveform(EMBED_SAMPLE_RATE as i32, samples);
        stream.input_finished();
        if !engine.is_ready(&stream) {
            return Err(DiarizeError::Engine("too little audio to embed".into()));
        }
        engine
            .compute(&stream)
            .ok_or_else(|| DiarizeError::Engine("embedding returned no result".into()))
    }

    fn model_id(&self) -> String {
        self.model
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// Deterministic stand-in for tests: a 2-dim embedding `[mean, 1.0]` of the samples,
/// so audio filled with a constant level gives a known direction.
#[derive(Debug, Clone, Copy, Default)]
pub struct FakeEmbedder;

impl SpeakerEmbedder for FakeEmbedder {
    fn embed(&self, samples: &[f32]) -> Result<Vec<f32>> {
        let mean = if samples.is_empty() {
            0.0
        } else {
            samples.iter().sum::<f32>() / samples.len() as f32
        };
        Ok(vec![mean, 1.0])
    }

    fn model_id(&self) -> String {
        "fake".into()
    }
}

/// One stretch of speech by one speaker, on one track. `speaker` is whatever key the
/// caller uses: a raw diarizer index, or a merged [`Segment`]'s speaker id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeakerSpan<K> {
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker: K,
    pub track: Track,
}

impl SpeakerSpan<u32> {
    /// Diarizer turns of one track.
    pub fn from_turns(turns: &[SpeakerTurn], track: Track) -> Vec<Self> {
        turns
            .iter()
            .map(|t| Self {
                start_ms: t.start_ms,
                end_ms: t.end_ms,
                speaker: t.speaker,
                track,
            })
            .collect()
    }
}

impl SpeakerSpan<minutae_core::SpeakerId> {
    /// Merged transcript segments ([`crate::merge`] output); unattributed ones are skipped.
    pub fn from_segments(segments: &[Segment]) -> Vec<Self> {
        segments
            .iter()
            .filter_map(|s| {
                Some(Self {
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    speaker: s.speaker_id?,
                    track: s.track,
                })
            })
            .collect()
    }
}

/// 16 kHz mono samples per track. For the mic, pass the echo-cancelled track
/// ([`mic_audio_path`]). Spans on a track with no audio are ignored.
#[derive(Debug, Clone, Copy, Default)]
pub struct TrackAudio<'a> {
    pub mic: Option<&'a [f32]>,
    pub system: Option<&'a [f32]>,
}

impl<'a> TrackAudio<'a> {
    fn get(&self, track: Track) -> Option<&'a [f32]> {
        match track {
            Track::Mic => self.mic,
            Track::System => self.system,
        }
    }
}

/// One speaker's voice print. **Biometric**: `Debug` shows only its size.
#[derive(Clone, PartialEq)]
pub struct VoicePrint<K> {
    pub speaker: K,
    /// L2-normalised, length-weighted mean of the per-turn embeddings.
    pub embedding: Vec<f32>,
    /// [`SpeakerEmbedder::model_id`] of the embedder that made it.
    pub model_id: String,
    /// Clean speech that went into the print.
    pub speech_seconds: f32,
    /// Clean turns that went into the print.
    pub turns: u32,
}

impl<K: fmt::Debug> fmt::Debug for VoicePrint<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoicePrint")
            .field("speaker", &self.speaker)
            .field("dims", &self.embedding.len())
            .field("model_id", &self.model_id)
            .field("speech_seconds", &self.speech_seconds)
            .field("turns", &self.turns)
            .finish_non_exhaustive()
    }
}

/// Voice prints for every speaker in `spans` with enough clean speech, ordered by key.
///
/// - Same-speaker spans on one track are joined first (no double counting).
/// - Any time where another speaker also talks, on either track, is cut out: the
///   cleaned mic can still carry echo and the diarizer is unsure at overlaps.
/// - What remains is split into clean turns; turns shorter than [`MIN_TURN_MS`] are
///   dropped, the rest embedded (clipped to the track's audio).
/// - Each turn embedding is L2-normalised, then averaged weighted by turn length,
///   then normalised again.
/// - Speakers under [`MIN_SPEECH_MS`] of clean speech get no print.
pub fn voice_prints<K: Copy + Ord>(
    spans: &[SpeakerSpan<K>],
    audio: TrackAudio<'_>,
    embedder: &dyn SpeakerEmbedder,
) -> Result<Vec<VoicePrint<K>>> {
    // (speaker, track) → joined intervals.
    let mut own: BTreeMap<(K, TrackKey), Vec<(u64, u64)>> = BTreeMap::new();
    for s in spans.iter().filter(|s| s.end_ms > s.start_ms) {
        own.entry((s.speaker, TrackKey::from(s.track)))
            .or_default()
            .push((s.start_ms, s.end_ms));
    }
    for v in own.values_mut() {
        *v = union(std::mem::take(v));
    }

    // Clean turns per speaker (track kept for the audio lookup).
    let mut clean: BTreeMap<K, Vec<(Track, u64, u64)>> = BTreeMap::new();
    for (&(speaker, track), intervals) in &own {
        let others = union(
            spans
                .iter()
                .filter(|s| s.speaker != speaker && s.end_ms > s.start_ms)
                .map(|s| (s.start_ms, s.end_ms))
                .collect(),
        );
        let Some(samples) = audio.get(track.into()) else {
            continue;
        };
        let audio_ms = samples.len() as u64 * 1000 / EMBED_SAMPLE_RATE as u64;
        for &(start, end) in intervals {
            for (a, b) in subtract((start, end.min(audio_ms)), &others) {
                if b - a >= MIN_TURN_MS {
                    clean.entry(speaker).or_default().push((track.into(), a, b));
                }
            }
        }
    }

    let model_id = embedder.model_id();
    let mut prints = Vec::new();
    for (speaker, turns) in clean {
        let total_ms: u64 = turns.iter().map(|&(_, a, b)| b - a).sum();
        if total_ms < MIN_SPEECH_MS {
            continue;
        }
        let mut sum: Vec<f64> = Vec::new();
        let (mut used_ms, mut used) = (0u64, 0u32);
        for (track, a, b) in turns {
            let samples = audio.get(track).expect("turns only on tracks with audio");
            let slice = &samples[ms_to_sample(a)..ms_to_sample(b).min(samples.len())];
            let e = embedder.embed(slice)?;
            if sum.is_empty() {
                sum = vec![0.0; e.len()];
            } else if e.len() != sum.len() {
                return Err(DiarizeError::Engine(
                    "speaker embeddings changed size".into(),
                ));
            }
            let norm = l2(e.iter().map(|&x| x as f64));
            if !norm.is_finite() || norm == 0.0 {
                continue;
            }
            let w = (b - a) as f64 / norm;
            for (acc, x) in sum.iter_mut().zip(&e) {
                *acc += *x as f64 * w;
            }
            used_ms += b - a;
            used += 1;
        }
        let norm = l2(sum.iter().copied());
        if used_ms < MIN_SPEECH_MS || !norm.is_finite() || norm == 0.0 {
            continue;
        }
        prints.push(VoicePrint {
            speaker,
            embedding: sum.iter().map(|x| (x / norm) as f32).collect(),
            model_id: model_id.clone(),
            speech_seconds: used_ms as f32 / 1000.0,
            turns: used,
        });
    }
    Ok(prints)
}

/// `Track` has no `Ord`; this keeps the map ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TrackKey {
    Mic,
    System,
}

impl From<Track> for TrackKey {
    fn from(t: Track) -> Self {
        match t {
            Track::Mic => TrackKey::Mic,
            Track::System => TrackKey::System,
        }
    }
}

impl From<TrackKey> for Track {
    fn from(t: TrackKey) -> Self {
        match t {
            TrackKey::Mic => Track::Mic,
            TrackKey::System => Track::System,
        }
    }
}

fn ms_to_sample(ms: u64) -> usize {
    (ms * EMBED_SAMPLE_RATE as u64 / 1000) as usize
}

fn l2(xs: impl Iterator<Item = f64>) -> f64 {
    xs.map(|x| x * x).sum::<f64>().sqrt()
}

/// Sorted, non-overlapping union of half-open intervals.
fn union(mut v: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    v.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::with_capacity(v.len());
    for (a, b) in v {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// `(start, end)` minus the sorted, disjoint `cut` intervals.
fn subtract((start, end): (u64, u64), cut: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut cursor = start;
    for &(a, b) in cut {
        if b <= cursor {
            continue;
        }
        if a >= end {
            break;
        }
        if a > cursor {
            out.push((cursor, a));
        }
        cursor = cursor.max(b);
        if cursor >= end {
            break;
        }
    }
    if cursor < end {
        out.push((cursor, end));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: usize = EMBED_SAMPLE_RATE as usize;

    /// Audio of `secs` seconds filled with `level`, with `(start_s, end_s, level)` patches.
    fn audio(secs: usize, patches: &[(usize, usize, f32)]) -> Vec<f32> {
        let mut v = vec![0.0; secs * SR];
        for &(a, b, level) in patches {
            v[a * SR..b * SR].fill(level);
        }
        v
    }

    fn span(start_s: f64, end_s: f64, speaker: u32, track: Track) -> SpeakerSpan<u32> {
        SpeakerSpan {
            start_ms: (start_s * 1000.0) as u64,
            end_ms: (end_s * 1000.0) as u64,
            speaker,
            track,
        }
    }

    fn sys(start_s: f64, end_s: f64, speaker: u32) -> SpeakerSpan<u32> {
        span(start_s, end_s, speaker, Track::System)
    }

    fn system_only(samples: &[f32]) -> TrackAudio<'_> {
        TrackAudio {
            mic: None,
            system: Some(samples),
        }
    }

    /// Counts calls and records each input length.
    #[derive(Default)]
    struct Spy(Mutex<Vec<usize>>);

    impl SpeakerEmbedder for Spy {
        fn embed(&self, samples: &[f32]) -> Result<Vec<f32>> {
            self.0.lock().unwrap().push(samples.len());
            FakeEmbedder.embed(samples)
        }
        fn model_id(&self) -> String {
            "spy".into()
        }
    }

    fn norm(v: &[f32]) -> f32 {
        v.iter().map(|x| x * x).sum::<f32>().sqrt()
    }

    #[test]
    fn interval_helpers() {
        assert_eq!(
            union(vec![(5, 8), (0, 2), (1, 3), (3, 4)]),
            [(0, 4), (5, 8)]
        );
        assert_eq!(
            subtract((0, 10), &[(2, 3), (5, 6)]),
            [(0, 2), (3, 5), (6, 10)]
        );
        assert_eq!(subtract((0, 10), &[(0, 10)]), []);
        assert_eq!(subtract((2, 8), &[(0, 3), (7, 20)]), [(3, 7)]);
        assert_eq!(subtract((0, 4), &[]), [(0, 4)]);
    }

    #[test]
    fn overlap_is_cut_out() {
        let a = audio(40, &[]);
        // Speaker 0 talks 0–20 s; speaker 1 talks over them at 5–7 s and alone 20–37 s.
        let spans = [sys(0.0, 20.0, 0), sys(5.0, 7.0, 1), sys(20.0, 37.0, 1)];
        let spy = Spy::default();
        let prints = voice_prints(&spans, system_only(&a), &spy).unwrap();
        assert_eq!(prints.len(), 2);
        // 0: 0–5 + 7–20 = 18 s in two turns; 1: the 5–7 s overlap is dropped.
        assert_eq!((prints[0].speaker, prints[0].turns), (0, 2));
        assert!((prints[0].speech_seconds - 18.0).abs() < 1e-3);
        assert_eq!((prints[1].speaker, prints[1].turns), (1, 1));
        assert!((prints[1].speech_seconds - 17.0).abs() < 1e-3);
        assert_eq!(*spy.0.lock().unwrap(), [5 * SR, 13 * SR, 17 * SR]);
    }

    #[test]
    fn overlap_across_tracks_is_cut_out() {
        let mic = audio(30, &[]);
        let system = audio(30, &[]);
        let spans = [
            span(0.0, 20.0, 0, Track::Mic),
            span(10.0, 15.0, 1, Track::System),
        ];
        let prints = voice_prints(
            &spans,
            TrackAudio {
                mic: Some(&mic),
                system: Some(&system),
            },
            &FakeEmbedder,
        )
        .unwrap();
        assert_eq!(prints.len(), 1);
        assert!((prints[0].speech_seconds - 15.0).abs() < 1e-3);
        assert_eq!(prints[0].turns, 2);
    }

    #[test]
    fn short_turns_are_dropped() {
        let a = audio(60, &[]);
        // Twenty 1.4 s turns (28 s) never count; ten 1.5 s turns (15 s) do.
        let short: Vec<_> = (0..20)
            .map(|i| sys(i as f64 * 2.0, i as f64 * 2.0 + 1.4, 0))
            .collect();
        assert!(
            voice_prints(&short, system_only(&a), &FakeEmbedder)
                .unwrap()
                .is_empty()
        );
        let ok: Vec<_> = (0..10)
            .map(|i| sys(i as f64 * 2.0, i as f64 * 2.0 + 1.5, 0))
            .collect();
        let p = voice_prints(&ok, system_only(&a), &FakeEmbedder).unwrap();
        assert_eq!(p[0].turns, 10);
        assert!((p[0].speech_seconds - 15.0).abs() < 1e-3);
    }

    #[test]
    fn overlap_leaving_short_pieces_drops_them() {
        let a = audio(40, &[]);
        // Speaker 1 at 1–2 s leaves 0–1 s (too short) and 2–17 s (kept) of speaker 0.
        let spans = [sys(0.0, 17.0, 0), sys(1.0, 2.0, 1)];
        let p = voice_prints(&spans, system_only(&a), &FakeEmbedder).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].turns, 1);
        assert!((p[0].speech_seconds - 15.0).abs() < 1e-3);
    }

    #[test]
    fn speaker_floor_is_fifteen_seconds() {
        let a = audio(60, &[]);
        let under = [sys(0.0, 14.9, 0)];
        assert!(
            voice_prints(&under, system_only(&a), &FakeEmbedder)
                .unwrap()
                .is_empty()
        );
        let at = [sys(0.0, 15.0, 0)];
        assert_eq!(
            voice_prints(&at, system_only(&a), &FakeEmbedder)
                .unwrap()
                .len(),
            1
        );
        // Speech past the end of the audio doesn't count.
        let short_audio = audio(10, &[]);
        let clipped = [sys(0.0, 30.0, 0)];
        assert!(
            voice_prints(&clipped, system_only(&short_audio), &FakeEmbedder)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn same_speaker_spans_are_joined() {
        let a = audio(30, &[]);
        // Duplicate/overlapping spans of one speaker count once.
        let spans = [sys(0.0, 10.0, 0), sys(5.0, 16.0, 0), sys(0.0, 16.0, 0)];
        let p = voice_prints(&spans, system_only(&a), &FakeEmbedder).unwrap();
        assert_eq!(p[0].turns, 1);
        assert!((p[0].speech_seconds - 16.0).abs() < 1e-3);
    }

    #[test]
    fn missing_track_audio_is_ignored() {
        let a = audio(30, &[]);
        let spans = [span(0.0, 20.0, 0, Track::Mic)];
        assert!(
            voice_prints(&spans, system_only(&a), &FakeEmbedder)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn mean_is_weighted_by_length() {
        // Turn 1: 10 s at level 0 → [0, 1]. Turn 2: 5 s at level 1 → [1, 1]/√2.
        let a = audio(20, &[(12, 17, 1.0)]);
        let spans = [sys(0.0, 10.0, 0), sys(12.0, 17.0, 0)];
        let p = voice_prints(&spans, system_only(&a), &FakeEmbedder).unwrap();
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let (x, y) = (5.0 * h, 10.0 + 5.0 * h);
        let n = (x * x + y * y).sqrt();
        assert!(
            (p[0].embedding[0] as f64 - x / n).abs() < 1e-5,
            "{:?}",
            p[0].embedding
        );
        assert!((p[0].embedding[1] as f64 - y / n).abs() < 1e-5);
        // An unweighted mean would differ.
        let unweighted = h / (h * h + (1.0 + h).powi(2)).sqrt();
        assert!((p[0].embedding[0] as f64 - unweighted).abs() > 0.05);
    }

    #[test]
    fn print_is_normalised() {
        let a = audio(40, &[(0, 20, 3.0), (20, 40, -0.5)]);
        let spans = [sys(0.0, 20.0, 0), sys(20.0, 40.0, 1)];
        let prints = voice_prints(&spans, system_only(&a), &FakeEmbedder).unwrap();
        assert_eq!(prints.len(), 2);
        for p in &prints {
            assert_eq!(p.embedding.len(), 2);
            assert!((norm(&p.embedding) - 1.0).abs() < 1e-5);
            assert_eq!(p.model_id, "fake");
        }
        // Distinct levels → distinct directions.
        assert!((prints[0].embedding[0] - prints[1].embedding[0]).abs() > 0.5);
    }

    #[test]
    fn debug_never_shows_the_vector() {
        let p = VoicePrint {
            speaker: 7u32,
            embedding: vec![0.123_456, -0.654_321, 0.777_777],
            model_id: "m".into(),
            speech_seconds: 21.5,
            turns: 4,
        };
        let s = format!("{p:?} {p:#?}");
        assert!(s.contains("dims: 3"), "{s}");
        assert!(s.contains("21.5"));
        for leak in ["0.123", "0.654", "0.777", "embedding", "["] {
            assert!(!s.contains(leak), "{leak} in {s}");
        }
    }

    #[test]
    fn spans_from_turns_and_segments() {
        let turns = [SpeakerTurn {
            start_ms: 1,
            end_ms: 2,
            speaker: 3,
        }];
        let s = SpeakerSpan::from_turns(&turns, Track::System);
        assert_eq!(
            s,
            [SpeakerSpan {
                start_ms: 1,
                end_ms: 2,
                speaker: 3,
                track: Track::System
            }]
        );

        let id = uuid::Uuid::new_v4();
        let seg = |speaker_id| Segment {
            start_ms: 0,
            end_ms: 10,
            text: String::new(),
            track: Track::Mic,
            speaker_id,
        };
        let s = SpeakerSpan::from_segments(&[seg(Some(id)), seg(None)]);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].speaker, id);
    }

    #[test]
    fn mic_path_prefers_clean() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(mic_audio_path(dir.path()), dir.path().join("mic.wav"));
        std::fs::write(dir.path().join("mic.clean.wav"), b"").unwrap();
        assert_eq!(mic_audio_path(dir.path()), dir.path().join("mic.clean.wav"));
    }

    #[test]
    fn sherpa_embedder_missing_model() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            SherpaEmbedder::new(&DiarizeModels::with_models_dir(dir.path())),
            Err(DiarizeError::ModelMissing)
        ));
        let e = SherpaEmbedder::with_path(dir.path().join("e.onnx"));
        assert!(matches!(
            e.embed(&[0.0; 16_000]),
            Err(DiarizeError::ModelMissing)
        ));
        assert_eq!(e.model_id(), "e.onnx");
    }

    /// Real CAM++ model: `MINUTAE_DIARIZE_MODELS=<models_dir> cargo test -p minutae-diarize -- --ignored`.
    #[test]
    #[ignore = "needs the downloaded diarization embedding model"]
    fn sherpa_embedder_real_model() {
        let dir = std::env::var("MINUTAE_DIARIZE_MODELS")
            .map(PathBuf::from)
            .unwrap_or_else(|_| minutae_core::paths::models_dir());
        let Ok(e) = SherpaEmbedder::new(&DiarizeModels::with_models_dir(dir)) else {
            eprintln!("embedding model not on disk; skipping");
            return;
        };
        // A 2 s tone: just check shape and determinism, not speaker identity.
        let tone: Vec<f32> = (0..2 * SR)
            .map(|i| 0.3 * (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / SR as f32).sin())
            .collect();
        let a = e.embed(&tone).unwrap();
        let b = e.embed(&tone).unwrap();
        assert!(a.len() >= 128);
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-4));
    }
}
