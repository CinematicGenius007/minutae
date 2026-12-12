//! Runs the real Whisper model. Ignored by default: `cargo test --workspace` needs no model.
//!
//!   MINUTAE_BENCH_MODEL=tiny cargo test -p minutae-bench --test real_model -- --ignored
//!
//! Uses `ggml-$MINUTAE_BENCH_MODEL.bin` (default `base`) from `$MINUTAE_BENCH_MODELS_DIR`
//! or the app's model directory.

use std::time::Duration;

use minutae_asr::{ModelManager, WhisperTranscriber};
use minutae_bench::asr::{self, AsrRun};
use minutae_bench::record::{ManifestEntry, RunSettings};

#[test]
#[ignore = "needs a downloaded Whisper model"]
fn skips_synthetic_silence_with_real_model() {
    let model = std::env::var("MINUTAE_BENCH_MODEL").unwrap_or_else(|_| "base".into());
    let dir = std::env::var_os("MINUTAE_BENCH_MODELS_DIR")
        .map(Into::into)
        .unwrap_or_else(|| ModelManager::new().dir().to_path_buf());
    let path = dir.join(format!("ggml-{model}.bin"));
    assert!(path.is_file(), "model not found: {}", path.display());

    let tmp = tempfile::tempdir().unwrap();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(tmp.path().join("s.wav"), spec).unwrap();
    for _ in 0..32_000 {
        w.write_sample(0i16).unwrap();
    }
    w.finalize().unwrap();

    let t = WhisperTranscriber::new(&path);
    t.preload().unwrap();
    let run = AsrRun {
        transcriber: &t,
        model: model.clone(),
        model_sha256: asr::sha256_file(&path).unwrap(),
        settings: RunSettings {
            language: Some("en".into()),
            vocabulary: vec![],
            beam_size: None,
            threads: None,
            gpu: true,
            speech_gate: true,
            shape: "tidy".into(),
            vad_model: None,
        },
        load_ms: None,
    };
    let entries = vec![ManifestEntry {
        id: "silence".into(),
        audio: "s.wav".into(),
        reference: String::new(),
        tags: vec!["silence".into()],
    }];
    let recs = asr::run(&run, &entries, tmp.path(), &mut Vec::new(), |_| {});
    t.unload_and_wait(Duration::from_secs(30));
    let recs = recs.unwrap();
    assert_eq!(recs.len(), 1);
    assert!(recs[0].raw.is_empty());
    assert!(recs[0].final_text.is_empty());
    assert!(recs[0].decode_ms > 0.0);
    assert!((recs[0].audio_s - 2.0).abs() < 1e-9);
    assert_eq!(recs[0].model_sha256.len(), 64);
}
