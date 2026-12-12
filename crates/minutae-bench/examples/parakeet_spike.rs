//! ASR-30 spike: NVIDIA Parakeet TDT 0.6B v3 (int8 ONNX) through sherpa-onnx's
//! offline transducer, over a `minutae-bench` manifest. Writes the same JSONL
//! hypothesis records as `minutae-bench asr`, so `score` and `compare` work on
//! the output unchanged. Spike code only: nothing in the app uses it.
//!
//! ```bash
//! # Model: https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/
//! #        sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2  (extract anywhere)
//! cargo run --release -p minutae-bench --example parakeet_spike -- \
//!   --model-dir ~/models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8 \
//!   --manifest ~/minutae-bench-corpus/manifest.jsonl --out parakeet.jsonl
//! # Hotword biasing (needs beam search): --decoding beam --hotwords "Priya,Siobhan"
//! cargo run --release -p minutae-bench -- score --hyp parakeet.jsonl --field raw
//! ```
//!
//! Model files are checked at runtime; the example builds without them.

use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::Parser;
use minutae_asr::read_wav_16k_mono;
use minutae_bench::asr::{resolve_audio, sha256_file};
use minutae_bench::record::{HypRecord, ManifestEntry, RunSettings, read_jsonl};
use minutae_bench::sysinfo;
use minutae_dictation::postprocess::process_with_shape;
use minutae_dictation::shapes::Shape;
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};

#[derive(Parser)]
#[command(about = "Parakeet TDT 0.6B v3 (sherpa-onnx) over a minutae-bench manifest")]
struct Args {
    /// Directory with encoder.int8.onnx, decoder.int8.onnx, joiner.int8.onnx, tokens.txt.
    #[arg(long)]
    model_dir: PathBuf,
    #[arg(long)]
    manifest: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// onnxruntime intra-op threads.
    #[arg(long, default_value_t = 8)]
    threads: i32,
    /// `greedy` (default) or `beam` (modified beam search; required for hotwords).
    #[arg(long, default_value = "greedy")]
    decoding: String,
    /// Beam width for `--decoding beam`.
    #[arg(long, default_value_t = 4)]
    beam: i32,
    /// Comma-separated names / phrases to bias towards (sherpa context graph).
    #[arg(long, value_delimiter = ',')]
    hotwords: Vec<String>,
    /// Per-token boost for hotwords.
    #[arg(long, default_value_t = 1.5)]
    hotwords_score: f32,
    /// onnxruntime execution provider: `cpu` or `coreml`.
    #[arg(long, default_value = "cpu")]
    provider: String,
    /// Only the first N clips.
    #[arg(long)]
    limit: Option<usize>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let file = |name: &str| -> Result<String> {
        let p = args.model_dir.join(name);
        if !p.is_file() {
            bail!(
                "missing {} (download and extract sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8)",
                p.display()
            );
        }
        Ok(p.to_string_lossy().into_owned())
    };
    let encoder = file("encoder.int8.onnx")?;
    let tokens = file("tokens.txt")?;

    let beam = match args.decoding.as_str() {
        "greedy" => false,
        "beam" => true,
        other => bail!("--decoding must be greedy or beam, not {other}"),
    };
    if !args.hotwords.is_empty() && !beam {
        bail!("hotwords need --decoding beam (greedy search ignores them)");
    }

    let mut config = OfflineRecognizerConfig::default();
    config.model_config.transducer = OfflineTransducerModelConfig {
        encoder: Some(encoder.clone()),
        decoder: Some(file("decoder.int8.onnx")?),
        joiner: Some(file("joiner.int8.onnx")?),
    };
    config.model_config.tokens = Some(tokens.clone());
    config.model_config.model_type = Some("nemo_transducer".into());
    config.model_config.num_threads = args.threads;
    config.model_config.provider = Some(args.provider.clone());
    config.decoding_method = Some(
        if beam {
            "modified_beam_search"
        } else {
            "greedy_search"
        }
        .into(),
    );
    config.max_active_paths = args.beam;
    config.hotwords_score = args.hotwords_score;

    let hotwords = if args.hotwords.is_empty() {
        None
    } else {
        let vocab = load_vocab(Path::new(&tokens))?;
        let mut lines = Vec::new();
        for h in &args.hotwords {
            match pretokenize(h, &vocab) {
                Some(line) => {
                    eprintln!("hotword {h:?} -> {line}");
                    lines.push(line);
                }
                None => eprintln!("hotword {h:?}: cannot tokenize, skipped"),
            }
        }
        Some(lines.join("/"))
    };

    let started = Instant::now();
    let recognizer = OfflineRecognizer::create(&config)
        .context("sherpa-onnx refused the config (see its log above)")?;
    let load_ms = started.elapsed().as_secs_f64() * 1000.0;
    eprintln!("model loaded in {load_ms:.0} ms");

    let model_sha256 = sha256_file(Path::new(&encoder))?;
    let mut entries: Vec<ManifestEntry> = read_jsonl(&args.manifest)?;
    if let Some(n) = args.limit {
        entries.truncate(n);
    }
    let manifest_dir = args
        .manifest
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let settings = RunSettings {
        language: None,
        vocabulary: args.hotwords.clone(),
        beam_size: beam.then_some(args.beam as u32),
        threads: Some(args.threads as u32),
        gpu: args.provider != "cpu",
        speech_gate: false,
        shape: "tidy".into(),
        vad_model: None,
    };
    let engine = format!(
        "sherpa-onnx parakeet-tdt-0.6b-v3-int8 ({}, {})",
        args.provider, args.decoding
    );
    let (os, cpu) = (sysinfo::os(), sysinfo::cpu());
    let shape = Shape::default();
    let mut out = BufWriter::new(
        std::fs::File::create(&args.out)
            .with_context(|| format!("creating {}", args.out.display()))?,
    );

    for (i, e) in entries.iter().enumerate() {
        let path = resolve_audio(&manifest_dir, &e.audio);
        let samples = read_wav_16k_mono(&path)
            .with_context(|| format!("clip {}: reading {}", e.id, path.display()))?;
        let t = Instant::now();
        let stream = match &hotwords {
            Some(h) => recognizer.create_stream_with_hotwords(h),
            None => recognizer.create_stream(),
        };
        stream.accept_waveform(minutae_asr::TARGET_SAMPLE_RATE as i32, &samples);
        recognizer.decode(&stream);
        let raw = stream
            .get_result()
            .map(|r| r.text.trim().to_string())
            .unwrap_or_default();
        let decode_ms = t.elapsed().as_secs_f64() * 1000.0;
        let final_text = process_with_shape(&raw, &shape, &args.hotwords);
        let rec = HypRecord {
            id: e.id.clone(),
            audio: e.audio.clone(),
            reference: e.reference.clone(),
            tags: e.tags.clone(),
            raw,
            final_text,
            engine: engine.clone(),
            model: "parakeet-tdt-0.6b-v3-int8".into(),
            model_sha256: model_sha256.clone(),
            settings: settings.clone(),
            os: os.clone(),
            cpu: cpu.clone(),
            cold: i == 0,
            load_ms: (i == 0).then_some(load_ms),
            decode_ms,
            audio_s: samples.len() as f64 / minutae_asr::TARGET_SAMPLE_RATE as f64,
        };
        serde_json::to_writer(&mut out, &rec)?;
        out.write_all(b"\n")?;
        eprintln!(
            "[{}/{}] {} {:.0} ms  {}",
            i + 1,
            entries.len(),
            rec.id,
            rec.decode_ms,
            rec.raw
        );
    }
    out.flush()?;
    Ok(())
}

/// Token pieces from sherpa's `tokens.txt` (`<piece> <id>` per line).
fn load_vocab(tokens: &Path) -> Result<HashSet<String>> {
    let text =
        std::fs::read_to_string(tokens).with_context(|| format!("reading {}", tokens.display()))?;
    Ok(text
        .lines()
        .filter_map(|l| l.rsplit_once(' ').map(|(p, _)| p.to_string()))
        .collect())
}

/// Splits a phrase into SentencePiece pieces from the model's vocabulary, in
/// the pre-tokenized form sherpa accepts as a hotword ("▁Pri ya"). The model
/// ships no `bpe.vocab` (piece scores), so sherpa cannot encode raw text
/// itself; this picks the split with the fewest pieces per word (ties: longer
/// first piece). The model may still emit a different split for the same
/// spelling, and the context graph only boosts the exact split given.
/// `None` if some part has no matching piece.
fn pretokenize(phrase: &str, vocab: &HashSet<String>) -> Option<String> {
    let mut pieces = Vec::new();
    for word in phrase.split_whitespace() {
        let w = format!("\u{2581}{word}");
        let bounds: Vec<usize> = w.char_indices().map(|(i, _)| i).chain([w.len()]).collect();
        // best[j] = (pieces, start of last piece) for the prefix ending at bounds[j].
        let mut best: Vec<Option<(usize, usize)>> = vec![None; bounds.len()];
        best[0] = Some((0, 0));
        for j in 1..bounds.len() {
            for i in 0..j {
                let Some((n, _)) = best[i] else { continue };
                if !vocab.contains(&w[bounds[i]..bounds[j]]) {
                    continue;
                }
                // `<` keeps the earliest (longest-suffix) split on ties when
                // walking back, i.e. the longest first piece.
                if best[j].is_none_or(|(m, _)| n + 1 < m) {
                    best[j] = Some((n + 1, i));
                }
            }
        }
        let mut j = bounds.len() - 1;
        let mut word_pieces = Vec::new();
        while j > 0 {
            let (_, i) = best[j]?;
            word_pieces.push(&w[bounds[i]..bounds[j]]);
            j = i;
        }
        pieces.extend(word_pieces.into_iter().rev().map(String::from));
    }
    (!pieces.is_empty()).then(|| pieces.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pretokenize_longest_match() {
        let vocab: HashSet<String> = ["\u{2581}Pri", "\u{2581}P", "ya", "y", "a", "\u{2581}S"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(
            pretokenize("Priya", &vocab).as_deref(),
            Some("\u{2581}Pri ya")
        );
        assert_eq!(pretokenize("Qx", &vocab), None);
    }
}
