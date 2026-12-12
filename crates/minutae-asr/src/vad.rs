//! Silence skipping with Silero VAD.
//!
//! whisper.cpp applies its own VAD only in `whisper_full`, not in `whisper_full_with_state`
//! (what `WhisperState::full` calls), so the transcriber runs VAD itself: find the speech,
//! join it with short gaps, decode that, then map timestamps back to the original audio.

use std::path::Path;

use crate::TARGET_SAMPLE_RATE;

/// Silence put between joined speech spans, like whisper.cpp (100 ms).
const GAP: usize = TARGET_SAMPLE_RATE as usize / 10;

/// One kept span: where it starts in the original audio and in the joined audio, and its length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    original: usize,
    joined: usize,
    len: usize,
}

/// Speech joined into one buffer, with the way back to original time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Speech {
    pub audio: Vec<f32>,
    spans: Vec<Span>,
}

impl Speech {
    /// Original-audio time (ms) for a segment end at `joined_ms` in the joined audio.
    /// Times in a gap map to the end of the span before it.
    pub fn original_ms(&self, joined_ms: u64) -> u64 {
        let rate = TARGET_SAMPLE_RATE as u64;
        let at = (joined_ms * rate / 1000) as usize;
        let span = match self.spans.iter().rposition(|s| s.joined <= at) {
            Some(i) => self.spans[i],
            None => {
                return self
                    .spans
                    .first()
                    .map_or(0, |s| s.original as u64 * 1000 / rate);
            }
        };
        let within = (at - span.joined).min(span.len);
        (span.original + within) as u64 * 1000 / rate
    }

    /// Like [`Self::original_ms`] for a segment start: times at the end of a span or in
    /// the gap after it map to the start of the next span, where that speech begins.
    pub fn original_start_ms(&self, joined_ms: u64) -> u64 {
        let rate = TARGET_SAMPLE_RATE as u64;
        let at = (joined_ms * rate / 1000) as usize;
        if let Some(i) = self.spans.iter().rposition(|s| s.joined <= at)
            && at >= self.spans[i].joined + self.spans[i].len
            && let Some(next) = self.spans.get(i + 1)
        {
            return next.original as u64 * 1000 / rate;
        }
        self.original_ms(joined_ms)
    }
}

/// Joins `ranges` (sample ranges of `samples`, sorted) with [`GAP`] of silence between them.
pub(crate) fn join(samples: &[f32], ranges: &[(usize, usize)]) -> Speech {
    let mut audio = Vec::new();
    let mut spans = Vec::with_capacity(ranges.len());
    for &(start, end) in ranges {
        let (start, end) = (start.min(samples.len()), end.min(samples.len()));
        if end <= start {
            continue;
        }
        if !spans.is_empty() {
            audio.resize(audio.len() + GAP, 0.0);
        }
        spans.push(Span {
            original: start,
            joined: audio.len(),
            len: end - start,
        });
        audio.extend_from_slice(&samples[start..end]);
    }
    Speech { audio, spans }
}

/// Sample ranges of speech in `samples`, from the Silero model at `model`.
pub(crate) fn speech_ranges(
    model: &Path,
    samples: &[f32],
    threads: i32,
) -> Result<Vec<(usize, usize)>, String> {
    let path = model.to_str().ok_or("VAD model path is not UTF-8")?;
    let mut ctx_params = whisper_rs::WhisperVadContextParams::default();
    ctx_params.set_n_threads(threads.max(1));
    ctx_params.set_use_gpu(false);
    let mut ctx =
        whisper_rs::WhisperVadContext::new(path, ctx_params).map_err(|e| e.to_string())?;
    let segments = ctx
        .segments_from_samples(whisper_rs::WhisperVadParams::default(), samples)
        .map_err(|e| e.to_string())?;
    // Timestamps are centiseconds.
    let per_cs = TARGET_SAMPLE_RATE as f32 / 100.0;
    let mut ranges: Vec<(usize, usize)> = segments
        .map(|s| {
            (
                (s.start.max(0.0) * per_cs) as usize,
                (s.end.max(0.0) * per_cs) as usize,
            )
        })
        .filter(|(a, b)| b > a)
        .collect();
    ranges.sort_unstable();
    Ok(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: usize = TARGET_SAMPLE_RATE as usize; // one second

    #[test]
    fn join_keeps_speech_and_adds_gaps() {
        let samples: Vec<f32> = (0..10 * S).map(|i| i as f32).collect();
        let speech = join(&samples, &[(2 * S, 3 * S), (7 * S, 9 * S)]);
        assert_eq!(speech.audio.len(), S + GAP + 2 * S);
        assert_eq!(speech.audio[0], (2 * S) as f32);
        assert_eq!(speech.audio[S + GAP], (7 * S) as f32);
        assert!(speech.audio[S..S + GAP].iter().all(|&x| x == 0.0));
    }

    #[test]
    fn times_map_back_to_the_original_audio() {
        let samples = vec![0.1; 10 * S];
        // Speech at 2–3 s and 7–9 s: a 2 s quiet opening and a 4 s pause.
        let speech = join(&samples, &[(2 * S, 3 * S), (7 * S, 9 * S)]);
        assert_eq!(speech.original_ms(0), 2_000);
        assert_eq!(speech.original_ms(500), 2_500);
        // Inside the 100 ms gap: end of the first span.
        assert_eq!(speech.original_ms(1_050), 3_000);
        // Second span starts 1.1 s into the joined audio.
        assert_eq!(speech.original_ms(1_100), 7_000);
        assert_eq!(speech.original_ms(2_100), 8_000);
        // Past the end clamps to the end of the last span.
        assert_eq!(speech.original_ms(60_000), 9_000);
        // A segment starting at the end of a span or in the gap begins with the next span.
        assert_eq!(speech.original_start_ms(1_000), 7_000);
        assert_eq!(speech.original_start_ms(1_050), 7_000);
        assert_eq!(speech.original_start_ms(500), 2_500);
        assert_eq!(speech.original_start_ms(60_000), 9_000);
    }

    #[test]
    fn empty_and_out_of_range_spans_are_dropped() {
        let samples = vec![0.1; 2 * S];
        let speech = join(&samples, &[(S, S), (3 * S, 4 * S)]);
        assert!(speech.audio.is_empty());
        assert_eq!(speech.original_ms(100), 0);
    }
}
