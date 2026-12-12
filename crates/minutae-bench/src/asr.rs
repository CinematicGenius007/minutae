//! `asr`: transcribe every manifest clip with a [`Transcriber`] and write one
//! [`HypRecord`] per clip, with the raw text and the dictation-shaped text.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use minutae_asr::{TranscribeOptions, Transcriber, read_wav_16k_mono};
use minutae_dictation::postprocess::process_with_shape;
use minutae_dictation::shapes::Shape;
use sha2::{Digest, Sha256};

use crate::record::{HypRecord, ManifestEntry, RunSettings};
use crate::sysinfo;

/// What `asr` needs besides the clips.
pub struct AsrRun<'a> {
    pub transcriber: &'a dyn Transcriber,
    /// Short model name, e.g. `"base"`.
    pub model: String,
    pub model_sha256: String,
    pub settings: RunSettings,
    /// Time spent loading the model before the first clip, if measured.
    pub load_ms: Option<f64>,
}

/// Resolves a manifest `audio` path against the manifest's directory.
pub fn resolve_audio(manifest_dir: &Path, audio: &str) -> PathBuf {
    let p = Path::new(audio);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        manifest_dir.join(p)
    }
}

/// Transcribes `entries` in order, writing a JSONL line (flushed) per clip.
/// The first clip is marked cold. Returns the records written.
pub fn run(
    run: &AsrRun<'_>,
    entries: &[ManifestEntry],
    manifest_dir: &Path,
    out: &mut dyn Write,
    mut on_clip: impl FnMut(&HypRecord),
) -> Result<Vec<HypRecord>> {
    let opts = TranscribeOptions {
        language: run.settings.language.clone(),
        threads: run.settings.threads,
        beam_size: run.settings.beam_size,
        speech_gate: run.settings.speech_gate,
        vad_model: run
            .settings
            .vad_model
            .as_ref()
            .map(std::path::PathBuf::from),
        ..Default::default()
    }
    .with_vocabulary(&run.settings.vocabulary);
    let shape = Shape::default();
    let os = sysinfo::os();
    let cpu = sysinfo::cpu();
    let mut records = Vec::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        let path = resolve_audio(manifest_dir, &e.audio);
        let samples = read_wav_16k_mono(&path)
            .with_context(|| format!("clip {}: reading {}", e.id, path.display()))?;
        let started = Instant::now();
        let raw = run
            .transcriber
            .transcribe_text(&samples, &opts)
            .with_context(|| format!("clip {}: transcribing", e.id))?;
        let decode_ms = started.elapsed().as_secs_f64() * 1000.0;
        let final_text = process_with_shape(&raw, &shape, &run.settings.vocabulary);
        let rec = HypRecord {
            id: e.id.clone(),
            audio: e.audio.clone(),
            reference: e.reference.clone(),
            tags: e.tags.clone(),
            raw,
            final_text,
            engine: format!("whisper.cpp ({})", run.transcriber.model_name()),
            model: run.model.clone(),
            model_sha256: run.model_sha256.clone(),
            settings: run.settings.clone(),
            os: os.clone(),
            cpu: cpu.clone(),
            cold: i == 0,
            load_ms: if i == 0 { run.load_ms } else { None },
            decode_ms,
            audio_s: samples.len() as f64 / minutae_asr::TARGET_SAMPLE_RATE as f64,
        };
        serde_json::to_writer(&mut *out, &rec)?;
        out.write_all(b"\n")?;
        out.flush()?;
        on_clip(&rec);
        records.push(rec);
    }
    Ok(records)
}

/// Lower-case hex SHA-256 of a file, streamed.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).with_context(|| format!("hashing {}", path.display()))?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use minutae_asr::FakeTranscriber;

    fn write_wav(path: &Path, rate: u32, seconds: f32) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for _ in 0..(rate as f32 * seconds) as usize {
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn writes_raw_and_final_with_metadata() {
        let dir = tempfile::tempdir().unwrap();
        write_wav(&dir.path().join("a.wav"), 16_000, 2.0);
        // 48 kHz input is resampled to 16 kHz.
        write_wav(&dir.path().join("b.wav"), 48_000, 1.0);
        let entries = vec![
            ManifestEntry {
                id: "a".into(),
                audio: "a.wav".into(),
                reference: "um hello there".into(),
                tags: vec!["speech".into()],
            },
            ManifestEntry {
                id: "b".into(),
                audio: dir.path().join("b.wav").to_string_lossy().into_owned(),
                reference: String::new(),
                tags: vec!["silence".into()],
            },
        ];
        let fake = FakeTranscriber::new(vec![(0, 500, "um hello there".into())]);
        let run_cfg = AsrRun {
            transcriber: &fake,
            model: "fake".into(),
            model_sha256: "00".into(),
            settings: RunSettings {
                language: Some("en".into()),
                vocabulary: vec![],
                beam_size: None,
                threads: Some(2),
                gpu: false,
                speech_gate: true,
                vad_model: None,
                shape: "tidy".into(),
            },
            load_ms: Some(12.0),
        };
        let mut out = Vec::new();
        let recs = run(&run_cfg, &entries, dir.path(), &mut out, |_| {}).unwrap();
        assert_eq!(fake.calls(), 2);
        assert_eq!(recs[0].raw, "um hello there");
        // Default (tidy) shape drops the filler, capitalises and ends the sentence.
        assert_eq!(recs[0].final_text, "Hello there.");
        assert!(recs[0].cold && !recs[1].cold);
        assert_eq!((recs[0].load_ms, recs[1].load_ms), (Some(12.0), None));
        assert!((recs[0].audio_s - 2.0).abs() < 1e-9);
        assert!((recs[1].audio_s - 1.0).abs() < 1e-3);
        let mut lines: Vec<HypRecord> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        for (line, record) in lines.iter_mut().zip(&recs) {
            // Allow for float rounding during the JSON round trip.
            assert!((line.decode_ms - record.decode_ms).abs() < 1e-6);
            line.decode_ms = record.decode_ms;
        }
        assert_eq!(lines, recs);
        let json = serde_json::to_value(&recs[0]).unwrap();
        assert_eq!(json["final"], "Hello there.");
        assert_eq!(json["settings"]["threads"], 2);
        assert_eq!(json["settings"]["speech_gate"], true);
    }

    #[test]
    fn missing_audio_names_the_clip() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeTranscriber::default();
        let run_cfg = AsrRun {
            transcriber: &fake,
            model: "fake".into(),
            model_sha256: String::new(),
            settings: RunSettings {
                language: None,
                vocabulary: vec![],
                beam_size: None,
                threads: None,
                gpu: false,
                speech_gate: true,
                vad_model: None,
                shape: "tidy".into(),
            },
            load_ms: None,
        };
        let entries = vec![ManifestEntry {
            id: "gone".into(),
            audio: "gone.wav".into(),
            reference: String::new(),
            tags: vec![],
        }];
        let err = run(&run_cfg, &entries, dir.path(), &mut Vec::new(), |_| {}).unwrap_err();
        assert!(format!("{err:#}").contains("clip gone"), "{err:#}");
    }

    #[test]
    fn sha256_of_known_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256_file(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
