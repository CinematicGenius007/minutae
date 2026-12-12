//! `minutae-bench` CLI. See README.md for the full workflow.

use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use minutae_asr::{ModelManager, WhisperTranscriber};
use minutae_bench::asr::{self, AsrRun};
use minutae_bench::compare::{self, CompareOpts};
use minutae_bench::metrics::Norm;
use minutae_bench::record::{Field, HypRecord, ManifestEntry, RunSettings, read_jsonl};
use minutae_bench::score::{self, ScoreOpts};

#[derive(Parser)]
#[command(
    name = "minutae-bench",
    version,
    about = "Speech-to-text accuracy and latency bench"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Transcribe a manifest with Whisper and write hypotheses (JSONL).
    Asr(AsrArgs),
    /// WER / CER, silent-clip insertions, names and latency of one hypothesis file.
    Score(ScoreArgs),
    /// Paired bootstrap of WER(b) − WER(a) and the keep rule.
    Compare(CompareArgs),
}

#[derive(clap::Args)]
struct AsrArgs {
    /// JSONL lines: {"id","audio","reference","tags"}; `audio` is relative to this file.
    #[arg(long)]
    manifest: PathBuf,
    /// Model name: loads `ggml-<model>.bin` (tiny, base, small, medium, ...).
    #[arg(long)]
    model: String,
    /// Directory holding the models. Default: the app's model directory.
    #[arg(long)]
    models_dir: Option<PathBuf>,
    /// ISO-639-1 code, or `auto` (default) to detect.
    #[arg(long, default_value = "auto")]
    language: String,
    /// Comma-separated vocabulary (primes the decoder and the post-processing).
    #[arg(long, value_delimiter = ',')]
    vocab: Vec<String>,
    /// Beam width. Default: greedy, like dictation.
    #[arg(long)]
    beam: Option<u32>,
    /// CPU threads. Default: min(cores, 8).
    #[arg(long)]
    threads: Option<u32>,
    /// Use the CPU only (no Metal / Vulkan / CUDA).
    #[arg(long)]
    no_gpu: bool,
    /// Disable the dictation gate to use the meeting transcription path.
    #[arg(long)]
    no_speech_gate: bool,
    /// Silero VAD model (`ggml-silero-*.bin`): decode only the speech whisper.cpp finds.
    #[arg(long)]
    vad: Option<PathBuf>,
    /// Only the first N clips.
    #[arg(long)]
    limit: Option<usize>,
    #[arg(long)]
    out: PathBuf,
}

#[derive(clap::Args)]
struct ScoreArgs {
    #[arg(long)]
    hyp: PathBuf,
    #[arg(long, value_enum, default_value_t = Field::Final)]
    field: Field,
    /// Break down by this tag key (`accent` groups `accent:*`). Default: every tag.
    #[arg(long)]
    group: Option<String>,
    /// Comma-separated names to check for exact spelling.
    #[arg(long, value_delimiter = ',')]
    names: Vec<String>,
    /// Keep case and punctuation (only NFC is applied).
    #[arg(long)]
    raw: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args)]
struct CompareArgs {
    /// Baseline hypotheses.
    #[arg(long)]
    a: PathBuf,
    /// Candidate hypotheses.
    #[arg(long)]
    b: PathBuf,
    #[arg(long, value_enum, default_value_t = Field::Final)]
    field: Field,
    #[arg(long)]
    raw: bool,
    #[arg(long, default_value_t = 2000)]
    resamples: usize,
    #[arg(long, default_value_t = CompareOpts::default().seed)]
    seed: u64,
    #[arg(long)]
    json: bool,
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Asr(a) => run_asr(a),
        Cmd::Score(a) => {
            let recs: Vec<HypRecord> = read_jsonl(&a.hyp)?;
            let report = score::score(
                &recs,
                &ScoreOpts {
                    field: a.field,
                    norm: norm(a.raw),
                    group: a.group,
                    names: clean_list(a.names),
                },
            );
            if a.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", score::render(&report));
            }
            Ok(())
        }
        Cmd::Compare(a) => {
            let ra: Vec<HypRecord> = read_jsonl(&a.a)?;
            let rb: Vec<HypRecord> = read_jsonl(&a.b)?;
            let report = compare::compare(
                &ra,
                &rb,
                &CompareOpts {
                    field: a.field,
                    norm: norm(a.raw),
                    resamples: a.resamples,
                    seed: a.seed,
                },
            );
            if a.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", compare::render(&report));
            }
            Ok(())
        }
    }
}

fn norm(raw: bool) -> Norm {
    if raw { Norm::Raw } else { Norm::Standard }
}

fn clean_list(v: Vec<String>) -> Vec<String> {
    v.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn run_asr(a: AsrArgs) -> Result<()> {
    let mut entries: Vec<ManifestEntry> = read_jsonl(&a.manifest)?;
    if let Some(n) = a.limit {
        entries.truncate(n);
    }
    if entries.is_empty() {
        bail!("{} has no clips", a.manifest.display());
    }
    let models_dir = a
        .models_dir
        .unwrap_or_else(|| ModelManager::new().dir().to_path_buf());
    let model_path = models_dir.join(format!("ggml-{}.bin", a.model));
    if !model_path.is_file() {
        bail!(
            "model not found: {} (download it in the app, or pass --models-dir)",
            model_path.display()
        );
    }
    eprintln!("hashing {} ...", model_path.display());
    let model_sha256 = asr::sha256_file(&model_path)?;
    let gpu = !a.no_gpu;
    let transcriber = WhisperTranscriber::new(&model_path).with_gpu(gpu);
    let started = Instant::now();
    transcriber.preload().context("loading model")?;
    let load_ms = started.elapsed().as_secs_f64() * 1000.0;
    eprintln!("loaded {} in {load_ms:.0} ms (gpu={gpu})", a.model);

    let language = Some(a.language.trim().to_string()).filter(|l| !l.is_empty() && l != "auto");
    let run = AsrRun {
        transcriber: &transcriber,
        model: a.model.clone(),
        model_sha256,
        settings: RunSettings {
            language,
            vocabulary: clean_list(a.vocab),
            beam_size: a.beam,
            threads: a.threads,
            gpu,
            speech_gate: !a.no_speech_gate,
            vad_model: a.vad.as_ref().map(|p| p.display().to_string()),
            shape: "tidy".into(),
        },
        load_ms: Some(load_ms),
    };
    let manifest_dir = a
        .manifest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file =
        std::fs::File::create(&a.out).with_context(|| format!("creating {}", a.out.display()))?;
    let mut out = BufWriter::new(file);
    let total = entries.len();
    let mut done = 0;
    let result = asr::run(&run, &entries, manifest_dir, &mut out, |r| {
        done += 1;
        eprintln!(
            "[{done}/{total}] {} {:.0} ms / {:.1} s{}",
            r.id,
            r.decode_ms,
            r.audio_s,
            if r.cold { " (cold)" } else { "" }
        );
    });
    // ggml-metal asserts at exit if a context is still alive.
    transcriber.unload_and_wait(Duration::from_secs(30));
    let records = result?;
    eprintln!("wrote {} records to {}", records.len(), a.out.display());
    Ok(())
}
