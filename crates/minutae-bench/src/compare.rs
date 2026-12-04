//! `compare`: is system B better or worse than baseline A on the same clips?
//!
//! Clips are paired by `id`. The headline is a paired bootstrap 95% interval of
//! corpus WER(b) − WER(a) plus the keep rule from docs/accuracy.md.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::Serialize;

use crate::metrics::{self, ClipErrors, Norm};
use crate::record::{Field, HypRecord};
use crate::stats::{PairedClip, paired_bootstrap};

/// Largest allowed upper bound of the WER-difference interval, in percentage points.
pub const KEEP_MAX_UPPER_POINTS: f64 = 0.3;

#[derive(Debug, Clone)]
pub struct CompareOpts {
    pub field: Field,
    pub norm: Norm,
    pub resamples: usize,
    pub seed: u64,
}

impl Default for CompareOpts {
    fn default() -> Self {
        Self {
            field: Field::Final,
            norm: Norm::Standard,
            resamples: 2000,
            seed: 20_261_204,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompareReport {
    pub paired: usize,
    pub only_in_a: Vec<String>,
    pub only_in_b: Vec<String>,
    pub wer_a: Option<f64>,
    pub wer_b: Option<f64>,
    /// WER(b) − WER(a) and its 95% interval, in percentage points.
    pub delta_points: Option<f64>,
    pub ci_low_points: Option<f64>,
    pub ci_high_points: Option<f64>,
    pub resamples: usize,
    pub seed: u64,
    /// Per clip, by word errors (on silent clips: inserted words).
    pub better: usize,
    pub worse: usize,
    pub same: usize,
    pub silent_clips: usize,
    pub silent_inserted_a: usize,
    pub silent_inserted_b: usize,
    /// Upper bound ≤ +0.3 points.
    pub wer_rule_ok: bool,
    /// Silent-clip insertions did not rise.
    pub silence_rule_ok: bool,
    pub keep: bool,
}

pub fn compare(a: &[HypRecord], b: &[HypRecord], opts: &CompareOpts) -> CompareReport {
    let b_by_id: HashMap<&str, &HypRecord> = b.iter().map(|r| (r.id.as_str(), r)).collect();
    let a_ids: std::collections::HashSet<&str> = a.iter().map(|r| r.id.as_str()).collect();
    let mut pairs: Vec<(ClipErrors, ClipErrors)> = Vec::new();
    let mut only_in_a = Vec::new();
    for ra in a {
        match b_by_id.get(ra.id.as_str()) {
            Some(rb) => pairs.push((
                ClipErrors::score(&ra.reference, ra.text(opts.field), opts.norm),
                // Score both against A's reference so a manifest edit can't skew the pair.
                ClipErrors::score(&ra.reference, rb.text(opts.field), opts.norm),
            )),
            None => only_in_a.push(ra.id.clone()),
        }
    }
    let only_in_b = b
        .iter()
        .filter(|r| !a_ids.contains(r.id.as_str()))
        .map(|r| r.id.clone())
        .collect();

    let ea: Vec<ClipErrors> = pairs.iter().map(|p| p.0).collect();
    let eb: Vec<ClipErrors> = pairs.iter().map(|p| p.1).collect();
    let paired: Vec<PairedClip> = pairs
        .iter()
        .map(|(x, y)| PairedClip {
            ref_words: x.ref_words,
            errors_a: x.word_errors,
            errors_b: y.word_errors,
        })
        .collect();
    let ci = paired_bootstrap(&paired, opts.resamples, opts.seed);
    let (better, worse, same) = pairs.iter().fold((0, 0, 0), |(b, w, s), (x, y)| {
        match y.word_errors.cmp(&x.word_errors) {
            std::cmp::Ordering::Less => (b + 1, w, s),
            std::cmp::Ordering::Greater => (b, w + 1, s),
            std::cmp::Ordering::Equal => (b, w, s + 1),
        }
    });
    let (ins_a, silent) = metrics::silent_insertions(&ea);
    let (ins_b, _) = metrics::silent_insertions(&eb);
    let hi = ci.map(|c| c.hi * 100.0);
    // Without speech clips there is no evidence about WER: the rule fails.
    let wer_rule_ok = hi.is_some_and(|h| h <= KEEP_MAX_UPPER_POINTS + 1e-9);
    let silence_rule_ok = ins_b <= ins_a;
    CompareReport {
        paired: pairs.len(),
        only_in_a,
        only_in_b,
        wer_a: metrics::corpus_wer(&ea),
        wer_b: metrics::corpus_wer(&eb),
        delta_points: ci.map(|c| c.delta * 100.0),
        ci_low_points: ci.map(|c| c.lo * 100.0),
        ci_high_points: hi,
        resamples: opts.resamples,
        seed: opts.seed,
        better,
        worse,
        same,
        silent_clips: silent,
        silent_inserted_a: ins_a,
        silent_inserted_b: ins_b,
        wer_rule_ok,
        silence_rule_ok,
        keep: wer_rule_ok && silence_rule_ok,
    }
}

fn pts(v: Option<f64>) -> String {
    v.map_or("—".into(), |v| format!("{v:+.2}"))
}

fn pct(v: Option<f64>) -> String {
    v.map_or("—".into(), |v| format!("{:.2}%", v * 100.0))
}

pub fn render(r: &CompareReport) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "paired clips: {}", r.paired);
    if !r.only_in_a.is_empty() || !r.only_in_b.is_empty() {
        let _ = writeln!(
            s,
            "unpaired (ignored): {} only in A, {} only in B",
            r.only_in_a.len(),
            r.only_in_b.len()
        );
    }
    let _ = writeln!(s, "WER A: {}   WER B: {}", pct(r.wer_a), pct(r.wer_b));
    let _ = writeln!(
        s,
        "WER(B) − WER(A): {} points, 95% CI [{}, {}] ({} resamples, seed {})",
        pts(r.delta_points),
        pts(r.ci_low_points),
        pts(r.ci_high_points),
        r.resamples,
        r.seed
    );
    let _ = writeln!(
        s,
        "clips: {} better, {} worse, {} same",
        r.better, r.worse, r.same
    );
    let _ = writeln!(
        s,
        "silent-clip insertions: A {}/{}, B {}/{}",
        r.silent_inserted_a, r.silent_clips, r.silent_inserted_b, r.silent_clips
    );
    let _ = writeln!(
        s,
        "keep rule (upper bound ≤ +{KEEP_MAX_UPPER_POINTS} points: {}; silent insertions not up: {}): {}",
        if r.wer_rule_ok { "yes" } else { "no" },
        if r.silence_rule_ok { "yes" } else { "no" },
        if r.keep { "KEEP" } else { "REJECT" }
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::score::tests::rec;

    #[test]
    fn identical_runs_keep() {
        let a: Vec<HypRecord> = (1..=10)
            .map(|i| {
                rec(
                    &format!("c{i}"),
                    "one two three four",
                    "One two three for.",
                    &[],
                    1.0,
                )
            })
            .collect();
        let r = compare(&a, &a, &CompareOpts::default());
        assert_eq!(r.paired, 10);
        assert_eq!(
            (r.delta_points, r.ci_low_points, r.ci_high_points),
            (Some(0.0), Some(0.0), Some(0.0))
        );
        assert_eq!((r.better, r.worse, r.same), (0, 0, 10));
        assert!(r.keep);
    }

    #[test]
    fn worse_run_is_rejected_and_counts_clips() {
        let a: Vec<HypRecord> = (1..=10)
            .map(|i| {
                rec(
                    &format!("c{i}"),
                    "one two three four",
                    "One two three four.",
                    &[],
                    1.0,
                )
            })
            .collect();
        let mut b = a.clone();
        b[0].final_text = "One two.".into();
        b[1].final_text = "One two three four five.".into();
        let r = compare(&a, &b, &CompareOpts::default());
        assert_eq!((r.better, r.worse, r.same), (0, 2, 8));
        assert!((r.delta_points.unwrap() - 7.5).abs() < 1e-9);
        assert!(r.ci_high_points.unwrap() > KEEP_MAX_UPPER_POINTS);
        assert!(!r.wer_rule_ok && !r.keep);
    }

    #[test]
    fn more_silent_insertions_is_rejected() {
        let a = vec![
            rec("c1", "hello", "Hello.", &[], 1.0),
            rec("s1", "", "", &["silence"], 1.0),
        ];
        let mut b = a.clone();
        b[1].final_text = "Thank you.".into();
        let r = compare(&a, &b, &CompareOpts::default());
        assert_eq!(
            (r.silent_inserted_a, r.silent_inserted_b, r.silent_clips),
            (0, 1, 1)
        );
        assert!(r.wer_rule_ok);
        assert!(!r.silence_rule_ok && !r.keep);
        assert_eq!(r.worse, 1);
    }

    #[test]
    fn unpaired_and_all_silent() {
        let a = vec![rec("s1", "", "", &[], 1.0), rec("s2", "", "", &[], 1.0)];
        let b = vec![rec("s1", "", "", &[], 1.0), rec("s3", "", "", &[], 1.0)];
        let r = compare(&a, &b, &CompareOpts::default());
        assert_eq!(r.paired, 1);
        assert_eq!(
            (r.only_in_a.clone(), r.only_in_b.clone()),
            (vec!["s2".to_string()], vec!["s3".to_string()])
        );
        assert_eq!(r.wer_a, None);
        assert_eq!(r.delta_points, None);
        // No speech clips: no evidence, so the WER rule cannot pass.
        assert!(!r.wer_rule_ok && !r.keep);
        let text = render(&r);
        assert!(text.contains("REJECT"), "{text}");
    }
}
