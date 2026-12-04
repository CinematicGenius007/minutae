//! Percentiles and the paired bootstrap, with a small seeded PRNG so results
//! are reproducible without a `rand` dependency.

/// SplitMix64: tiny, fast, good enough for resampling indices.
#[derive(Debug, Clone)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n` (Lemire's multiply-shift; bias is negligible for corpus sizes).
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next_u64() as u128 * n as u128) >> 64) as usize
    }
}

/// Linear-interpolated percentile (`p` in `0..=100`) of unsorted values; `None` if empty.
pub fn percentile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let rank = (p.clamp(0.0, 100.0) / 100.0) * (v.len() - 1) as f64;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    Some(v[lo] + (v[hi] - v[lo]) * (rank - lo as f64))
}

/// One clip seen by both systems: reference words and each system's word errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairedClip {
    pub ref_words: usize,
    pub errors_a: usize,
    pub errors_b: usize,
}

/// Result of [`paired_bootstrap`]; all values are WER(b) − WER(a) as fractions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BootstrapCi {
    pub delta: f64,
    pub lo: f64,
    pub hi: f64,
    pub resamples: usize,
}

/// Paired bootstrap of corpus WER(b) − WER(a): resample clips with replacement
/// `resamples` times, recompute both corpus WERs on the same draw, and take the
/// 2.5th / 97.5th percentiles of the difference. Clips must have a non-empty
/// reference; returns `None` when there are none.
pub fn paired_bootstrap(clips: &[PairedClip], resamples: usize, seed: u64) -> Option<BootstrapCi> {
    let clips: Vec<PairedClip> = clips.iter().copied().filter(|c| c.ref_words > 0).collect();
    if clips.is_empty() || resamples == 0 {
        return None;
    }
    let delta_of = |sum: (usize, usize, usize)| (sum.2 as f64 - sum.1 as f64) / sum.0 as f64;
    let total = clips.iter().fold((0, 0, 0), |s, c| {
        (s.0 + c.ref_words, s.1 + c.errors_a, s.2 + c.errors_b)
    });
    let mut rng = SplitMix64::new(seed);
    let mut deltas = Vec::with_capacity(resamples);
    for _ in 0..resamples {
        let mut s = (0, 0, 0);
        for _ in 0..clips.len() {
            let c = clips[rng.below(clips.len())];
            s = (s.0 + c.ref_words, s.1 + c.errors_a, s.2 + c.errors_b);
        }
        deltas.push(delta_of(s));
    }
    Some(BootstrapCi {
        delta: delta_of(total),
        lo: percentile(&deltas, 2.5)?,
        hi: percentile(&deltas, 97.5)?,
        resamples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles() {
        let v = [5.0, 1.0, 3.0, 2.0, 4.0];
        assert_eq!(percentile(&v, 50.0), Some(3.0));
        assert_eq!(percentile(&v, 0.0), Some(1.0));
        assert_eq!(percentile(&v, 100.0), Some(5.0));
        assert_eq!(percentile(&v, 25.0), Some(2.0));
        assert_eq!(percentile(&[1.0, 2.0], 50.0), Some(1.5));
        assert_eq!(percentile(&[], 50.0), None);
    }

    #[test]
    fn rng_is_seeded_and_in_range() {
        let a: Vec<usize> = {
            let mut r = SplitMix64::new(7);
            (0..100).map(|_| r.below(10)).collect()
        };
        let b: Vec<usize> = {
            let mut r = SplitMix64::new(7);
            (0..100).map(|_| r.below(10)).collect()
        };
        assert_eq!(a, b);
        assert!(a.iter().all(|&i| i < 10));
        // Every bucket gets hit in 100 draws.
        assert!((0..10).all(|k| a.contains(&k)));
    }

    #[test]
    fn identical_systems_have_zero_interval() {
        let clips: Vec<PairedClip> = (0..20)
            .map(|i| PairedClip {
                ref_words: 10,
                errors_a: i % 3,
                errors_b: i % 3,
            })
            .collect();
        let ci = paired_bootstrap(&clips, 2000, 1).unwrap();
        assert_eq!((ci.delta, ci.lo, ci.hi), (0.0, 0.0, 0.0));
    }

    #[test]
    fn uniformly_worse_system_has_positive_interval() {
        // b makes exactly one more error per 10-word clip: +10 points everywhere.
        let clips: Vec<PairedClip> = (0..30)
            .map(|i| PairedClip {
                ref_words: 10,
                errors_a: i % 2,
                errors_b: i % 2 + 1,
            })
            .collect();
        let ci = paired_bootstrap(&clips, 2000, 42).unwrap();
        assert!((ci.delta - 0.1).abs() < 1e-12);
        assert!((ci.lo - 0.1).abs() < 1e-12 && (ci.hi - 0.1).abs() < 1e-12);
    }

    #[test]
    fn mixed_differences_bracket_the_point_estimate() {
        let clips: Vec<PairedClip> = (0..40)
            .map(|i| PairedClip {
                ref_words: 10 + i % 5,
                errors_a: 2,
                errors_b: if i % 4 == 0 { 0 } else { 3 },
            })
            .collect();
        let ci = paired_bootstrap(&clips, 2000, 42).unwrap();
        assert!(ci.lo < ci.delta && ci.delta < ci.hi, "{ci:?}");
        // Same seed, same interval.
        assert_eq!(paired_bootstrap(&clips, 2000, 42).unwrap(), ci);
    }

    #[test]
    fn no_speech_clips_gives_none() {
        assert_eq!(paired_bootstrap(&[], 2000, 1), None);
        let silent = [PairedClip {
            ref_words: 0,
            errors_a: 2,
            errors_b: 0,
        }];
        assert_eq!(paired_bootstrap(&silent, 2000, 1), None);
    }
}
