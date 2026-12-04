# minutae-bench

Accuracy and latency bench for Minutae's speech-to-text. It runs the same code the
app runs (`WhisperTranscriber` with the dictation speech gate, then the dictation
post-processing `postprocess::process_with_shape` with the default shape) over a
corpus of WAV files, and scores the result. Method and the keep rule are in
[`docs/accuracy.md`](../../docs/accuracy.md).

Files only: the bench never opens the microphone.

## 1. Get a corpus

```bash
# Downloads LibriSpeech test-clean (~346 MB, once), converts N utterances to
# 16 kHz mono WAV and generates synthetic no-speech clips. The directory must be
# outside the repository.
scripts/fetch-bench-corpus.sh ~/minutae-bench-corpus 100
```

Needs `curl`, `tar` and `ffmpeg`. It prints each dataset's licence and writes
`~/minutae-bench-corpus/manifest.jsonl`.

### Manifest format

One JSON object per line. `audio` is relative to the manifest's directory (or absolute).
An empty `reference` marks a clip with no speech.

```json
{"id":"ls-1089-134686-0000","audio":"librispeech/1089-134686-0000.wav","reference":"HE HOPED THERE WOULD BE STEW FOR DINNER ...","tags":["librispeech","test-clean","speaker:1089"]}
{"id":"neg-room-tone-10s","audio":"negatives/room-tone-10s.wav","reference":"","tags":["silence","synthetic","negative:room-tone"]}
```

Any WAV works (any rate, any channel count); it is converted to 16 kHz mono with
the app's own loader (`minutae_asr::read_wav_16k_mono`). Tags are free-form;
`key:value` tags can be grouped by key (`--group accent`).

### Datasets still to add (TODO)

Licences below are **not verified**. Read each licence before downloading, and
record it here and in `fetch-bench-corpus.sh` once checked.

| Dataset | Why | URL | Licence |
|---|---|---|---|
| EdAcc (Edinburgh International Accents of English Corpus) | accented conversational English (`accent:*` tags) | https://groups.inf.ed.ac.uk/edacc/ | verify |
| AMI Meeting Corpus | real meetings, far-field and headset mics | https://groups.inf.ed.ac.uk/ami/corpus/ | verify |

## 2. Transcribe

```bash
cargo run --release -p minutae-bench -- asr \
  --manifest ~/minutae-bench-corpus/manifest.jsonl \
  --model base --language en \
  --out base.jsonl
```

| Flag | Meaning |
|---|---|
| `--model NAME` | loads `ggml-NAME.bin` (`tiny`, `base`, `small`, `medium`, or any other ggml file name) |
| `--models-dir DIR` | where the models are; default is the app's model directory (`~/Library/Minutae/models` on macOS) |
| `--language CODE` | `en`, `de`, ... or `auto` (default, like the app) |
| `--vocab "A,B"` | vocabulary: primes Whisper (`initial_prompt`) and feeds the post-processing, like the app |
| `--beam N` | beam search width; default greedy (what dictation uses) |
| `--threads N` | CPU threads; default min(cores, 8) |
| `--no-gpu` | CPU only (no Metal / Vulkan / CUDA) |
| `--no-speech-gate` | bypasses the dictation gate for the meeting ASR path. Score with `--field raw` to exclude dictation post-processing |
| `--limit N` | first N clips only |

Use `--release`: a debug build is several times slower and its latency numbers mean nothing.

Each output line holds the manifest fields plus `raw` (Whisper's text), `final`
(after dictation post-processing), `engine`, `model`, `model_sha256`, `settings`,
`os`, `cpu`, `cold` (true for the first clip), `load_ms` (first line only),
`decode_ms` and `audio_s`.

## 3. Score

```bash
cargo run --release -p minutae-bench -- score --hyp base.jsonl
cargo run --release -p minutae-bench -- score --hyp base.jsonl --field raw
cargo run --release -p minutae-bench -- score --hyp base.jsonl --group negative --names "Minutae,Priya"
cargo run --release -p minutae-bench -- score --hyp base.jsonl --raw --json
```

- **WER / CER**: corpus level, `sum(edits) / sum(reference words or characters)`,
  over clips with a non-empty reference. Default normalisation: NFC, lowercase,
  every non-alphanumeric character becomes a space. `--raw` applies NFC only, so case
  and punctuation count. CER is over the normalised words joined by single spaces.
- **Silent-clip insertion rate**: clips with an empty reference where the output
  has any word.
- **Names** (`--names`): for each name, occurrences in references
  (case-insensitive, whole words) and how many the output spells exactly
  (same case and spelling).
- **Latency**: p50/p95 decode ms and real-time factor (decode time / audio time)
  over warm clips; the cold first clip and the model load time are reported apart.
- **Groups**: `--group KEY` splits by `KEY:*` tags (clips without one go to
  `KEY:(none)`); without it there is one, possibly overlapping, group per tag.
- `--field raw|final` picks the text to score (default `final`).

## 4. Compare two runs

```bash
cargo run --release -p minutae-bench -- compare --a base.jsonl --b candidate.jsonl
```

Clips are paired by `id` and both are scored against A's reference. Prints WER of
each, WER(B) − WER(A) in percentage points with a paired bootstrap 95% interval
(2000 resamples, fixed seed; `--resamples`, `--seed` to change), how many clips got
better / worse / stayed the same, silent-clip insertions for each, and the keep
rule verdict (`KEEP` / `REJECT`).

## Tests

```bash
cargo test -p minutae-bench                       # no model needed
MINUTAE_BENCH_MODEL=base cargo test -p minutae-bench --test real_model -- --ignored
```
