//! Digital transport failure detection, independent of devices and wall-clock sleeps.

/// Below this amplitude the transport is effectively delivering exact zeros.
pub const DIGITAL_ZERO: f32 = 1e-7;
/// A running microphone may deliver zeros for this long before recovery is attempted.
pub const SILENCE_MS: u64 = 1_500;
/// Allow extra startup settling time when no real audio has arrived yet.
pub const STARTUP_SILENCE_MS: u64 = 2_000;
/// Give the reopened device two seconds to deliver real audio (even if callbacks stop).
pub const RECOVERY_TIMEOUT_MS: u64 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DigitalSilence {
    pub since_sample: u64,
}

pub struct SilenceDetector {
    rate: u32,
    position: u64,
    real_audio: bool,
    zero_since: Option<u64>,
    reported: bool,
}

impl SilenceDetector {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            position: 0,
            real_audio: false,
            zero_since: None,
            reported: false,
        }
    }

    pub(crate) fn feed_at(&mut self, start: u64, samples: &[f32]) -> Option<DigitalSilence> {
        // Resampler latency can put the written timeline a few samples behind
        // the input already inspected. Never count the same input time twice.
        self.position = self.position.max(start);
        self.feed(samples)
    }

    /// Reports once per silent run; ordinary quiet noise resets the run.
    pub fn feed(&mut self, samples: &[f32]) -> Option<DigitalSilence> {
        let mut detected = None;
        for &sample in samples {
            if sample.abs() < DIGITAL_ZERO {
                let since = *self.zero_since.get_or_insert(self.position);
                let ms = if self.real_audio {
                    SILENCE_MS
                } else {
                    STARTUP_SILENCE_MS
                };
                if !self.reported && self.position + 1 - since >= u64::from(self.rate) * ms / 1000 {
                    self.reported = true;
                    detected = Some(DigitalSilence {
                        since_sample: since,
                    });
                }
            } else {
                self.real_audio = true;
                self.zero_since = None;
                self.reported = false;
            }
            self.position += 1;
        }
        detected
    }
}

/// Recovery policy: at most one reopen per recording, including later dropouts.
/// Times are samples on the recording timeline; callers can tick without new input.
#[derive(Default)]
pub(crate) struct Recovery {
    pub gap: Option<(u64, Option<u64>)>,
    attempted: bool,
    deadline: Option<u64>,
    failed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Reopen,
    Recovered,
    Failed,
}

impl Recovery {
    pub fn observe(&mut self, now: u64, detected: Option<u64>, real_audio: bool) -> Option<Action> {
        if self.failed {
            return None;
        }
        if let Some(since) = detected
            && self.gap.is_none_or(|(_, end)| end.is_some())
        {
            self.gap = Some((since, None));
            if self.attempted {
                self.failed = true;
                return Some(Action::Failed);
            }
            self.attempted = true;
            self.deadline = Some(now + u64::from(crate::SAMPLE_RATE) * RECOVERY_TIMEOUT_MS / 1000);
            return Some(Action::Reopen);
        }
        if let Some(deadline) = self.deadline {
            if real_audio {
                if let Some((_, end)) = &mut self.gap {
                    *end = Some(now);
                }
                self.deadline = None;
                return Some(Action::Recovered);
            }
            if now >= deadline {
                self.deadline = None;
                self.failed = true;
                return Some(Action::Failed);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_zeros_after_audio_across_buffers_at_threshold() {
        let mut d = SilenceDetector::new(1000);
        assert_eq!(d.feed(&[0.2; 3000]), None);
        assert_eq!(d.feed(&[0.0; 1499]), None);
        assert_eq!(d.feed(&[0.0]), Some(DigitalSilence { since_sample: 3000 }));
        assert_eq!(d.feed(&[0.0; 2000]), None);
    }

    #[test]
    fn startup_and_near_zero_threshold() {
        let mut d = SilenceDetector::new(1000);
        assert_eq!(d.feed(&[1e-8; 1999]), None);
        assert_eq!(d.feed(&[0.0]), Some(DigitalSilence { since_sample: 0 }));
    }

    #[test]
    fn quiet_room_noise_is_not_digital_silence() {
        let mut d = SilenceDetector::new(1000);
        for _ in 0..100 {
            assert_eq!(d.feed(&[0.00001, -0.00001, 0.0]), None);
        }
        assert_eq!(d.feed(&[0.000001; 5000]), None);
    }

    #[test]
    fn recovery_is_once_and_records_the_gap() {
        let mut r = Recovery::default();
        assert_eq!(r.observe(72_000, Some(48_000), false), Some(Action::Reopen));
        assert_eq!(r.observe(73_000, None, false), None);
        assert_eq!(r.observe(74_000, None, true), Some(Action::Recovered));
        assert_eq!(r.gap, Some((48_000, Some(74_000))));
        assert_eq!(
            r.observe(120_000, Some(96_000), false),
            Some(Action::Failed)
        );
        assert_eq!(r.observe(150_000, None, false), None);
    }

    #[test]
    fn failed_recovery_needs_no_callbacks_or_sleeps() {
        let mut r = Recovery::default();
        assert_eq!(r.observe(32_000, Some(0), false), Some(Action::Reopen));
        assert_eq!(r.observe(63_999, None, false), None);
        assert_eq!(r.observe(64_000, None, false), Some(Action::Failed));
        assert_eq!(r.gap, Some((0, None)));
    }
}
