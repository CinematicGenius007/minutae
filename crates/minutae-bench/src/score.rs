//! `score`: accuracy and latency of one hypothesis file, overall and per group.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use crate::metrics::{self, ClipErrors, Norm};
use crate::record::{Field, HypRecord};
use crate::stats::percentile;

#[derive(Debug, Clone, Default)]
pub struct ScoreOpts {
    pub field: Field,
    pub norm: Norm,
    /// Tag key to break results down by (`accent` groups `accent:*` tags).
    /// `None` = one group per distinct tag (groups may overlap).
    pub group: Option<String>,
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NameScore {
    pub name: String,
    pub hits: usize,
    pub occurrences: usize,
    /// `None` when the name never occurs in a reference.
    pub rate: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Latency {
    /// Clips used (warm only, unless every clip was cold).
    pub clips: usize,
    pub decode_ms_p50: Option<f64>,
    pub decode_ms_p95: Option<f64>,
    pub rtf_p50: Option<f64>,
    pub rtf_p95: Option<f64>,
    /// Total decode seconds / total audio seconds.
    pub rtf_total: Option<f64>,
    /// Decode time of the cold (first) clip, if it is in this set.
    pub cold_decode_ms: Option<f64>,
    pub load_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub clips: usize,
    pub speech_clips: usize,
    pub ref_words: usize,
    pub wer: Option<f64>,
    pub cer: Option<f64>,
    pub silent_clips: usize,
    pub silent_inserted: usize,
    /// `None` when there are no silent clips.
    pub silent_insertion_rate: Option<f64>,
    pub names: Vec<NameScore>,
    pub latency: Latency,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub field: String,
    pub normalisation: String,
    pub overall: Summary,
    pub groups: BTreeMap<String, Summary>,
}

pub fn summarize(records: &[&HypRecord], opts: &ScoreOpts) -> Summary {
    let errs: Vec<ClipErrors> = records
        .iter()
        .map(|r| ClipErrors::score(&r.reference, r.text(opts.field), opts.norm))
        .collect();
    let (silent_inserted, silent_clips) = metrics::silent_insertions(&errs);
    let names = opts
        .names
        .iter()
        .map(|n| {
            let (hits, occurrences) = records.iter().fold((0, 0), |(h, o), r| {
                let (dh, dn) = metrics::name_hits(&r.reference, r.text(opts.field), n);
                (h + dh, o + dn)
            });
            NameScore {
                name: n.clone(),
                hits,
                occurrences,
                rate: (occurrences > 0).then(|| hits as f64 / occurrences as f64),
            }
        })
        .collect();
    Summary {
        clips: records.len(),
        speech_clips: errs.iter().filter(|e| !e.is_silent()).count(),
        ref_words: errs.iter().map(|e| e.ref_words).sum(),
        wer: metrics::corpus_wer(&errs),
        cer: metrics::corpus_cer(&errs),
        silent_clips,
        silent_inserted,
        silent_insertion_rate: (silent_clips > 0)
            .then(|| silent_inserted as f64 / silent_clips as f64),
        names,
        latency: latency(records),
    }
}

fn latency(records: &[&HypRecord]) -> Latency {
    let warm: Vec<&HypRecord> = records.iter().copied().filter(|r| !r.cold).collect();
    let used: Vec<&HypRecord> = if warm.is_empty() {
        records.to_vec()
    } else {
        warm
    };
    let ms: Vec<f64> = used.iter().map(|r| r.decode_ms).collect();
    let rtf: Vec<f64> = used.iter().filter_map(|r| r.rtf()).collect();
    let audio: f64 = used.iter().map(|r| r.audio_s).sum();
    let decode: f64 = used.iter().map(|r| r.decode_ms).sum::<f64>() / 1000.0;
    let cold = records.iter().find(|r| r.cold);
    Latency {
        clips: used.len(),
        decode_ms_p50: percentile(&ms, 50.0),
        decode_ms_p95: percentile(&ms, 95.0),
        rtf_p50: percentile(&rtf, 50.0),
        rtf_p95: percentile(&rtf, 95.0),
        rtf_total: (audio > 0.0).then(|| decode / audio),
        cold_decode_ms: cold.map(|r| r.decode_ms),
        load_ms: cold.and_then(|r| r.load_ms),
    }
}

/// Group key(s) a clip belongs to.
fn groups_of(r: &HypRecord, group: Option<&str>) -> Vec<String> {
    match group {
        None => r.tags.clone(),
        Some(key) => {
            let prefix = format!("{key}:");
            let hits: Vec<String> = r
                .tags
                .iter()
                .filter(|t| *t == key || t.starts_with(&prefix))
                .cloned()
                .collect();
            if hits.is_empty() {
                vec![format!("{key}:(none)")]
            } else {
                hits
            }
        }
    }
}

pub fn score(records: &[HypRecord], opts: &ScoreOpts) -> Report {
    let all: Vec<&HypRecord> = records.iter().collect();
    let mut buckets: BTreeMap<String, Vec<&HypRecord>> = BTreeMap::new();
    for r in records {
        for g in groups_of(r, opts.group.as_deref()) {
            buckets.entry(g).or_default().push(r);
        }
    }
    Report {
        field: match opts.field {
            Field::Raw => "raw",
            Field::Final => "final",
        }
        .into(),
        normalisation: match opts.norm {
            Norm::Standard => "lowercase, NFC, punctuation to space",
            Norm::Raw => "NFC only (case and punctuation count)",
        }
        .into(),
        overall: summarize(&all, opts),
        groups: buckets
            .into_iter()
            .map(|(k, v)| (k, summarize(&v, opts)))
            .collect(),
    }
}

fn pct(v: Option<f64>) -> String {
    v.map_or("—".into(), |v| format!("{:.2}%", v * 100.0))
}

fn num(v: Option<f64>, digits: usize) -> String {
    v.map_or("—".into(), |v| format!("{v:.digits$}"))
}

/// Plain-text report.
pub fn render(report: &Report) -> String {
    let mut s = String::new();
    let o = &report.overall;
    let _ = writeln!(
        s,
        "field: {}   normalisation: {}",
        report.field, report.normalisation
    );
    let _ = writeln!(
        s,
        "clips: {} ({} speech, {} silent), reference words: {}",
        o.clips, o.speech_clips, o.silent_clips, o.ref_words
    );
    let _ = writeln!(s, "WER: {}   CER: {}", pct(o.wer), pct(o.cer));
    let _ = writeln!(
        s,
        "silent-clip insertions: {}/{} ({})",
        o.silent_inserted,
        o.silent_clips,
        pct(o.silent_insertion_rate)
    );
    for n in &o.names {
        let _ = writeln!(
            s,
            "name {:?}: {}/{} exact ({})",
            n.name,
            n.hits,
            n.occurrences,
            pct(n.rate)
        );
    }
    let l = &o.latency;
    let _ = writeln!(
        s,
        "decode ms p50/p95: {} / {} over {} warm clips; RTF p50/p95: {} / {}; RTF total: {}",
        num(l.decode_ms_p50, 0),
        num(l.decode_ms_p95, 0),
        l.clips,
        num(l.rtf_p50, 3),
        num(l.rtf_p95, 3),
        num(l.rtf_total, 3),
    );
    let _ = writeln!(
        s,
        "cold clip: {} ms decode, model load {} ms",
        num(l.cold_decode_ms, 0),
        num(l.load_ms, 0)
    );
    if !report.groups.is_empty() {
        let _ = writeln!(s);
        let _ = writeln!(
            s,
            "{:<28} {:>6} {:>8} {:>8} {:>10} {:>10}",
            "group", "clips", "WER", "CER", "silent ins", "p50 ms"
        );
        for (k, g) in &report.groups {
            let _ = writeln!(
                s,
                "{:<28} {:>6} {:>8} {:>8} {:>10} {:>10}",
                k,
                g.clips,
                pct(g.wer),
                pct(g.cer),
                if g.silent_clips > 0 {
                    format!("{}/{}", g.silent_inserted, g.silent_clips)
                } else {
                    "—".into()
                },
                num(g.latency.decode_ms_p50, 0),
            );
        }
    }
    s
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::record::RunSettings;

    pub(crate) fn rec(id: &str, reference: &str, hyp: &str, tags: &[&str], ms: f64) -> HypRecord {
        HypRecord {
            id: id.into(),
            audio: format!("{id}.wav"),
            reference: reference.into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            raw: hyp.to_lowercase(),
            final_text: hyp.into(),
            engine: "test".into(),
            model: "test".into(),
            model_sha256: String::new(),
            settings: RunSettings {
                language: None,
                vocabulary: vec![],
                beam_size: None,
                threads: None,
                gpu: false,
                speech_gate: false,
                vad_model: None,
                shape: "tidy".into(),
            },
            os: String::new(),
            cpu: String::new(),
            cold: id == "c0",
            load_ms: (id == "c0").then_some(500.0),
            decode_ms: ms,
            audio_s: 2.0,
        }
    }

    #[test]
    fn overall_and_groups() {
        let recs = vec![
            rec("c0", "the cat sat", "The cat sat.", &["accent:us"], 900.0),
            rec(
                "c1",
                "hello world",
                "Hello word.",
                &["accent:indian"],
                100.0,
            ),
            rec("c2", "", "Thank you.", &["silence"], 200.0),
            rec("c3", "", "", &["silence"], 300.0),
        ];
        let report = score(
            &recs,
            &ScoreOpts {
                group: Some("accent".into()),
                ..Default::default()
            },
        );
        let o = &report.overall;
        assert_eq!(
            (o.clips, o.speech_clips, o.silent_clips, o.ref_words),
            (4, 2, 2, 5)
        );
        assert!((o.wer.unwrap() - 0.2).abs() < 1e-12);
        assert_eq!((o.silent_inserted, o.silent_insertion_rate), (1, Some(0.5)));
        // Latency is over warm clips only; the cold clip is reported separately.
        assert_eq!(o.latency.clips, 3);
        assert_eq!(o.latency.decode_ms_p50, Some(200.0));
        assert_eq!(o.latency.cold_decode_ms, Some(900.0));
        assert_eq!(o.latency.load_ms, Some(500.0));
        assert!((o.latency.rtf_total.unwrap() - 0.1).abs() < 1e-12);
        let keys: Vec<&str> = report.groups.keys().map(String::as_str).collect();
        assert_eq!(keys, ["accent:(none)", "accent:indian", "accent:us"]);
        assert_eq!(report.groups["accent:us"].wer, Some(0.0));
        assert_eq!(report.groups["accent:indian"].wer, Some(0.5));
        assert_eq!(report.groups["accent:(none)"].wer, None);
        let text = render(&report);
        assert!(text.contains("WER: 20.00%"), "{text}");
        assert!(
            text.contains("silent-clip insertions: 1/2 (50.00%)"),
            "{text}"
        );
    }

    #[test]
    fn raw_field_and_raw_normalisation() {
        let recs = vec![rec("c1", "Hello there.", "Hello there.", &[], 1.0)];
        let fin = score(
            &recs,
            &ScoreOpts {
                norm: Norm::Raw,
                ..Default::default()
            },
        );
        assert_eq!(fin.overall.wer, Some(0.0));
        // `raw` here is the lowercased text, which raw normalisation counts as 1 error.
        let raw = score(
            &recs,
            &ScoreOpts {
                field: Field::Raw,
                norm: Norm::Raw,
                ..Default::default()
            },
        );
        assert_eq!(raw.overall.wer, Some(0.5));
    }

    #[test]
    fn default_groups_by_every_tag() {
        let recs = vec![
            rec("c1", "a b", "a b", &["x", "y"], 1.0),
            rec("c2", "a b", "a", &["y"], 1.0),
        ];
        let r = score(&recs, &ScoreOpts::default());
        assert_eq!(r.groups["x"].clips, 1);
        assert_eq!(r.groups["y"].clips, 2);
        assert_eq!(r.groups["y"].wer, Some(0.25));
    }

    #[test]
    fn names_rate() {
        let recs = vec![
            rec("c1", "call Priya now", "Call Priya now.", &[], 1.0),
            rec("c2", "ask priya", "Ask Pria.", &[], 1.0),
        ];
        let r = score(
            &recs,
            &ScoreOpts {
                names: vec!["Priya".into(), "Zed".into()],
                ..Default::default()
            },
        );
        assert_eq!(r.overall.names[0].hits, 1);
        assert_eq!(r.overall.names[0].occurrences, 2);
        assert_eq!(r.overall.names[0].rate, Some(0.5));
        assert_eq!(r.overall.names[1].rate, None);
    }
}
