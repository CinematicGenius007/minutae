//! Lightweight speech-presence check for 16 kHz mono clips.

use crate::TARGET_SAMPLE_RATE;

const BLOCK: usize = TARGET_SAMPLE_RATE as usize / 100; // 10 ms
const FRAME: usize = 4 * BLOCK;
// About -54 dBFS, above the synthetic room tone's frame RMS and low enough for quiet speech.
const MIN_RMS: f32 = 0.002;
// Measure crossings after differencing to remove DC and deemphasize the low frequencies
// that can make pink noise resemble voiced audio. Both noise colors exceeded 0.52 in the probe.
const MAX_CROSSING_RATE: f32 = 0.45;
// Six crossings in 40 ms keeps the gate above roughly 75 Hz (rumble and DC drift).
const MIN_CROSSINGS: usize = 6;
// Require a roughly 50% RMS change over 40 ms to reject steady tones and sweeps.
const MIN_POWER_RATIO: f32 = 2.25;

/// True if any overlapping frame has enough energy, a speech-like crossing rate,
/// and a changing amplitude envelope. The gate screens whole clips and never trims audio.
pub(crate) fn has_speech(samples: &[f32]) -> bool {
    let Some(last_frame) = samples.len().checked_sub(FRAME) else {
        return false;
    };
    (0..=last_frame)
        .step_by(FRAME / 2)
        .chain(std::iter::once(last_frame))
        .any(|start| frame_has_speech(&samples[start..start + FRAME]))
}

fn frame_has_speech(frame: &[f32]) -> bool {
    let mut total_power = 0.0;
    let mut min_power = f32::INFINITY;
    let mut max_power: f32 = 0.0;
    for block in frame.as_chunks::<BLOCK>().0 {
        let power: f32 = block.iter().map(|s| s * s).sum();
        total_power += power;
        min_power = min_power.min(power);
        max_power = max_power.max(power);
    }
    if total_power < FRAME as f32 * MIN_RMS * MIN_RMS || max_power < MIN_POWER_RATIO * min_power {
        return false;
    }

    let crossings = frame
        .windows(3)
        .filter(|w| (w[1] < w[0]) != (w[2] < w[1]))
        .count();
    crossings >= MIN_CROSSINGS && (crossings as f32) < MAX_CROSSING_RATE * (FRAME - 2) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn white_noise() -> impl Iterator<Item = f32> {
        (0..).scan(13u32, |seed, _| {
            *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            Some((*seed >> 8) as f32 / 8_388_608.0 - 1.0)
        })
    }

    fn signal(f: impl Fn(f32) -> f32) -> Vec<f32> {
        (0..TARGET_SAMPLE_RATE)
            .map(|i| f(i as f32 / TARGET_SAMPLE_RATE as f32))
            .collect()
    }

    #[test]
    fn rejects_silence_and_low_noise() {
        assert!(!has_speech(&[]));
        assert!(!has_speech(&[0.0; FRAME * 2]));
        let low: Vec<_> = white_noise().take(FRAME * 8).map(|s| s * 0.001).collect();
        assert!(!has_speech(&low));
    }

    #[test]
    fn rejects_white_and_pink_noise() {
        // Vary the noise level so the gate also has to distinguish its crossings from speech.
        let envelope = |i| if i % FRAME < FRAME / 2 { 1.0 } else { 0.1 };
        let white: Vec<_> = white_noise()
            .take(TARGET_SAMPLE_RATE as usize)
            .enumerate()
            .map(|(i, s)| s * 0.05 * envelope(i))
            .collect();
        assert!(!has_speech(&white));

        // Sum noise at octave-spaced update rates for a pink spectrum.
        let mut octaves = [0.0; 10];
        let mut noise = white_noise();
        let pink: Vec<_> = (0..white.len())
            .map(|i| {
                for (band, sample) in octaves.iter_mut().enumerate() {
                    if i % (1 << band) == 0 {
                        *sample = noise.next().unwrap();
                    }
                }
                octaves.iter().sum::<f32>() * 0.02 * envelope(i)
            })
            .collect();
        assert!(!has_speech(&pink));
    }

    #[test]
    fn rejects_steady_tones_and_sine_sweeps() {
        assert!(!has_speech(&signal(|t| 0.1 * (TAU * 440.0 * t).sin())));
        assert!(!has_speech(&signal(|t| {
            0.1 * (TAU * (80.0 * t + 1_460.0 * t * t)).sin()
        })));
        assert!(!has_speech(
            &signal(|t| 0.1 * (TAU * 1_500.0 * t * t).sin())
        ));
    }

    #[test]
    fn keeps_speech_like_amplitude_modulation() {
        let speech = signal(|t| {
            let envelope = 0.5 + 0.45 * (TAU * 5.0 * t).sin();
            0.01 * envelope * (TAU * 180.0 * t).sin()
        });
        assert!(has_speech(&speech));
    }
}
