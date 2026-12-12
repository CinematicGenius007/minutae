//! JSONL file formats: the input manifest and the hypothesis records `asr` writes.

use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// One manifest line. `audio` is relative to the manifest's directory unless absolute.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub id: String,
    pub audio: String,
    /// Empty for silence / noise clips.
    #[serde(default)]
    pub reference: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Decoder settings used for a run (recorded on every line).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunSettings {
    /// `None` = auto-detect.
    pub language: Option<String>,
    pub vocabulary: Vec<String>,
    /// `None` = greedy.
    pub beam_size: Option<u32>,
    /// `None` = whisper default (min(cores, 8)).
    pub threads: Option<u32>,
    pub gpu: bool,
    /// Older records predate the gate and always decoded the input.
    #[serde(default)]
    pub speech_gate: bool,
    /// Silero VAD model path when whisper.cpp's VAD was on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vad_model: Option<String>,
    /// Dictation shape used for `final` (`"tidy"` = the default shape).
    pub shape: String,
}

/// One `asr` output line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HypRecord {
    pub id: String,
    pub audio: String,
    pub reference: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Joined Whisper segments, before dictation post-processing.
    pub raw: String,
    /// After `postprocess::process_with_shape` with the default shape.
    #[serde(rename = "final")]
    pub final_text: String,
    pub engine: String,
    pub model: String,
    pub model_sha256: String,
    pub settings: RunSettings,
    pub os: String,
    pub cpu: String,
    /// First clip of the run (caches, GPU shaders and allocations not warmed up).
    pub cold: bool,
    /// Model load time; set on the first record only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_ms: Option<f64>,
    pub decode_ms: f64,
    pub audio_s: f64,
}

impl HypRecord {
    pub fn text(&self, field: Field) -> &str {
        match field {
            Field::Raw => &self.raw,
            Field::Final => &self.final_text,
        }
    }

    /// Real-time factor: decode time / audio time (lower is faster).
    pub fn rtf(&self) -> Option<f64> {
        (self.audio_s > 0.0).then(|| self.decode_ms / 1000.0 / self.audio_s)
    }
}

/// Which hypothesis text to score.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Field {
    Raw,
    #[default]
    Final,
}

/// Reads a JSONL file; blank lines are skipped. Errors name the line.
pub fn read_jsonl<T: DeserializeOwned>(path: &Path) -> Result<Vec<T>> {
    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut out = Vec::new();
    for (i, line) in BufReader::new(file).lines().enumerate() {
        let line = line.with_context(|| format!("reading {}", path.display()))?;
        if line.trim().is_empty() {
            continue;
        }
        out.push(
            serde_json::from_str(&line)
                .with_context(|| format!("{}:{}: invalid line", path.display(), i + 1))?,
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_defaults() {
        let e: ManifestEntry = serde_json::from_str(r#"{"id":"s1","audio":"s.wav"}"#).unwrap();
        assert_eq!(e.reference, "");
        assert!(e.tags.is_empty());
    }

    #[test]
    fn read_jsonl_reports_bad_line() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.jsonl");
        std::fs::write(&p, "{\"id\":\"a\",\"audio\":\"a.wav\"}\n\nnot json\n").unwrap();
        let err = read_jsonl::<ManifestEntry>(&p).unwrap_err();
        assert!(format!("{err:#}").contains("m.jsonl:3"), "{err:#}");
    }
}
