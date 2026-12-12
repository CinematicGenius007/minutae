# Speech-to-text accuracy

How we measure Minutae's transcription and dictation accuracy and speed, the rule
for changing a default, and the results so far. The tool is
[`crates/minutae-bench`](../crates/minutae-bench/README.md).

## Method

**What runs.** The bench calls the same code as the app: `WhisperTranscriber`
(`minutae-asr`, whisper.cpp through whisper-rs, Metal on macOS) with the app's
`TranscribeOptions` (greedy unless `--beam`, vocabulary as `initial_prompt`), then
the dictation post-processing `postprocess::process_with_shape` with the default
shape (Tidy). Both texts are kept: `raw` (Whisper) and `final` (what dictation
would type). Audio comes from WAV files only, never the microphone, and is loaded
with the app's own `read_wav_16k_mono`. The bench defaults to the dictation
speech gate. To measure meeting ASR, run with `--no-speech-gate` and score
`--field raw`.

**Corpus.** `scripts/fetch-bench-corpus.sh <dir> <N>` builds it outside the repo:

- N LibriSpeech test-clean utterances (CC BY 4.0), picked round-robin over chapters
  so small N still covers many speakers. Deterministic.
- 8 synthetic no-speech clips made by ffmpeg: digital silence (1, 5, 30 s), low
  room tone (brown noise, low-passed; 10, 30 s), white noise (3 s) and pink noise
  (3, 8 s). Their reference is empty.
- To add (licences not yet verified): EdAcc for accents, AMI for meetings. See the
  bench README.

**Metrics.**

- **WER / CER**: corpus level, total edits / total reference words (characters),
  over clips with a non-empty reference. Text is normalised before scoring: NFC,
  lowercase, every non-alphanumeric character becomes a space (`--raw` keeps case
  and punctuation). Numbers are not normalised: "twenty" vs "20" counts as an error.
- **Silent-clip insertion rate**: share of empty-reference clips where the output
  has any word. Silent clips are not part of WER (it is undefined for them).
- **Name exact-match**: for listed names, how many reference occurrences the
  output spells exactly, same case.
- **Latency**: decode time per clip (p50, p95) and real-time factor (decode time /
  audio time) over warm clips. The first clip of a run is cold and is reported
  separately with the model load time.

**Comparing two configurations.** Run `asr` twice on the same manifest (A = current
default, B = candidate) and `compare --a A.jsonl --b B.jsonl`. Clips are paired by
id. A paired bootstrap (2000 resamples, fixed seed) resamples clips with
replacement and recomputes corpus WER(B) − WER(A) on each draw; the 2.5th and
97.5th percentiles give the 95% interval, in percentage points.

**Keep rule.** A change becomes the default only if, on held-out clips:

1. the upper bound of the paired 95% interval of WER(B) − WER(A) is **≤ +0.3
   points**, and
2. the silent-clip insertion count **does not rise**.

`compare` prints the verdict (`KEEP` / `REJECT`). Held-out means clips that were
not looked at while building or tuning the change: if a change was tuned on some
clips, decide on others. A run with no speech clips cannot pass rule 1. Speed
changes are judged on the same runs: report p50/p95 and RTF for both sides.

Record every decision run below with date, commit, hardware, model SHA-256 and
settings. Use a release build (`cargo run --release`); debug timings are meaningless.

## Results

### 2026-12-04 — baseline, whisper base (smoke run)

| | |
|---|---|
| Commit | `main` @ `9e07688` plus the bench (branch `feat/bench`) |
| Hardware | Apple M5, 10 threads, 24 GB, macOS 27.0.1, Metal on |
| Model | `ggml-base.bin`, SHA-256 `60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe` |
| Settings | `--language en`, greedy, default threads (min(cores, 8)), Tidy shape, no vocabulary |
| Corpus | `fetch-bench-corpus.sh <dir> 20`: 20 LibriSpeech test-clean utterances (538 words; the first utterance of 20 chapters, 9 speakers) + 8 synthetic negatives |

| Metric | `final` | `raw` |
|---|---|---|
| WER | 2.60% | 2.60% |
| CER | 1.07% | 1.07% |
| Silent-clip insertions | 8/8 | 8/8 |
| Decode ms p50 / p95 (27 warm clips) | 326 / 716 | |
| RTF p50 / p95 / total | 0.039 / 0.131 / 0.036 | |
| Cold first clip | 571 ms decode; model load 19.4 s (first Metal load) | |

Findings:

- **Whisper base invents text on every no-speech clip**: "You." on digital
  silence and room tone, "Thank you." on pink noise, and a full made-up sentence
  on 3 s of white noise. The dictation path has no silence gate before Whisper and
  the post-processing keeps these words, so a dictation with nothing said can type
  "You.". This is the main thing to fix next; any fix must keep WER within the keep
  rule.
- On clean read speech the post-processing does not change WER (`raw` = `final`
  after normalisation).
- 20 clips is a smoke run, not a decision run: use N ≥ 200 plus accented and
  meeting audio before changing a default.

Reproduce:

```bash
scripts/fetch-bench-corpus.sh ~/minutae-bench-corpus 20
cargo run --release -p minutae-bench -- asr --manifest ~/minutae-bench-corpus/manifest.jsonl \
  --model base --language en --out base.jsonl
cargo run --release -p minutae-bench -- score --hyp base.jsonl --group negative
```

### 2026-12-04 — dictation speech gate (ASR-21)

| | |
|---|---|
| Commits | `2a2d254` baseline → `1292823` speech gate |
| Hardware | Apple M5, 10 logical cores, 24 GB, macOS 27.0.1, Metal on |
| Model SHA-256 | Base `60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe`, tiny `be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21` |
| Settings | Release build, `--language en --threads 8`, greedy, full encoder context, Tidy, empty vocabulary. Candidate enables the gate. |
| Corpus | Generate 230 clips with `fetch-bench-corpus.sh` and skip the first 20 manifest lines from the earlier smoke run. The remaining 210 test-clean utterances cover 40 speakers and 4,840 reference words. Keep all eight synthetic negatives. |

The decoder-only probe enabled blank and non-speech token suppression and
single-segment mode, used a no-speech threshold of 0.4 and a log-probability
threshold of −0.5, and dropped segments with no-speech probability above 0.6.
It still inserted words on 8/8 negatives for both models. Reported no-speech
probabilities were near zero. The selected gate checks 40 ms frames for RMS,
zero crossings of the first difference, and amplitude variation. Clips that
pass go to the existing decoder with their original audio. The gate needed
neither another model nor a download.

| Dictation model | WER before → after | Paired 95% interval (pp) | Silent insertions before → after | Verdict |
|---|---:|---:|---:|---|
| Base | 5.87% → 5.87% | [0.00, 0.00] | 8/8 → 0/8 | KEEP |
| Tiny | 8.06% → 8.06% | [0.00, 0.00] | 7/8 → 0/8 | KEEP |

All 210 speech outputs were identical for each model. With the meeting ASR
settings (`--no-speech-gate`, scored with `--field raw`), all 218 outputs
matched the baseline for each model. Raw WER was 5.87% for base and 8.06% for
tiny, with 8/8 and 7/8 silent-clip insertions respectively. The speech corpus
was clean English read speech, and the meeting result measures the decoder
on those fixtures.

| Dictation model | Warm decode p50 / p95, ms before → after | Warm RTF p50 / p95 before → after |
|---|---:|---:|
| Base | 284 / 565 → 221 / 378 | 0.042 / 0.082 → 0.031 / 0.069 |
| Tiny | 119 / 217 → 126 / 230 | 0.017 / 0.035 → 0.017 / 0.036 |

These wall-clock timings include variation in machine load. All gated
negatives returned before Whisper in under 1.6 ms per clip.

### 2026-12-05 — fuzzy vocabulary guard (ASR-23) and correction similarity (DIC-22)

Text-only changes, measured with unit-test tables rather than audio. Neither
changes the ASR bench above, which runs with an empty vocabulary.

**ASR-23.** `apply_vocabulary` now skips its fuzzy match when the heard words
are common English (`crates/minutae-dictation/src/common_words.rs`). Exact and
spacing matches are unchanged. The list is SCOWL 2020.12.07, size ≤ 35,
english + american words (about 39,000 words with inflections), stored as
15,905 base forms, with the inflections derived by stripping suffixes. The
licence is permissive and only asks that the notice be kept, in
`crates/minutae-dictation/data/SCOWL-LICENSE.txt`. Absent set: real words near
a vocabulary term ("prism", "prisms", "options", "nation", "postures", "slick",
"post hogs"). None are rewritten now. Before the guard, "prisms", "postures",
"slick", "nation" and "post hogs" were rewritten. Present set: misheard names
that are not English words ("kubernetis", "minutiae", "postgress", "githubb").
All are still fixed. Test: `postprocess::tests::vocabulary_leaves_real_words_alone`.

**DIC-22 similarity floor.** Similarity is `1 − edit distance / longer length`
on lowercase letters and digits. Only pairs that pass every other rule are
measured. Results are in `correction::tests::SIMILARITY_SET`:

| Set | n | Range |
|---|---:|---|
| Misrecognitions to learn | 20 | 0.625 ("my sequel" → MySQL) – 0.923 |
| Name swaps to ignore | 12 | 0.000 – 0.538 ("cooper netties" → Kubernetes); next highest 0.500 (Supabase → Firebase) |

Decision: `MIN_SIMILARITY = 0.6`. It keeps every misrecognition and drops
every swap. The starting value of 0.65 would have dropped "my sequel" →
MySQL. The full detector table has 170 edit pairs and every one passes.

### 2026-12-05 — narrow self-correction repair (ASR-24) and filler-free prompt (ASR-25)

Text-only changes, measured with unit-test tables rather than audio. The ASR
bench above runs with an empty vocabulary and is unchanged.

**ASR-24.** Tidy dictation now repairs a spoken self-correction only in one
mirrored shape: `<preposition> a b, <marker>, <same preposition> c d` becomes
`<preposition> c d`. The markers are "no", "sorry", "actually", "wait" and
"I mean", one or two in a row, each set off by commas. The corrected phrase is
at most four words, starts with the same preposition and has no punctuation
inside. Determiners do not anchor a repair, "for" is not an anchor, and idioms
such as "in fact", "at least" and "to be" never count as a replacement. In
every other case the text stays as said. "to Pune, sorry, no, to Delhi" →
"to Delhi"; "in the last book, no, the whole thing…" is unchanged. The
cut-off-word rule (`remove_false_starts`) is also narrower: a word ending in
"-" or "—" is dropped only when one of the next three words starts with it
("sto- store", "I want-- I want"). Before, "It was huge— really big" lost
"huge". Test: `postprocess::tests::self_corrections` (12 repaired, 24 left
alone).

**ASR-25.** `TranscribeOptions::with_vocabulary` drops filler words (um, uh,
uhm, erm, hm, mhm, with repeated letters collapsed) from every vocabulary
entry before it builds the Whisper `initial_prompt`, following
arXiv:2503.06924. Real words that contain those letters ("drum", "Umami")
stay. The vocabulary is the only source of prompt text today; no prior
transcript context goes into the prompt. Test:
`tests::prompt_never_contains_fillers` in `crates/minutae-asr/src/lib.rs`.

### 2026-12-05 — Parakeet TDT 0.6B v3 spike (ASR-30)

Full write-up: [`docs/spikes/parakeet.md`](spikes/parakeet.md). The spike used
`ccbdb92` + `crates/minutae-bench/examples/parakeet_spike.rs` on an Apple M5
with 24 GB. Parakeet ran as int8 on the CPU through sherpa-onnx. Whisper ran
with `--language en --no-speech-gate` on Metal.

| Set | Whisper base | Whisper small | Parakeet v3 |
|---|---:|---:|---:|
| LibriSpeech test-clean, 150 clips, WER raw | 5.67% | 3.99% | 2.92% |
| EdAcc Indian English, 147 clips (3 speakers), WER raw | 22.70% | 16.72% | 16.45% |
| Silent-clip insertions (8) | 8/8 | 6/8 | 0/8 |
| RTF total, LibriSpeech | 0.028 | 0.076 (CPU only: 0.174) | 0.131 (CPU only) |
| Peak RSS | 0.35 GB | 0.80 GB | 1.97 GB |

Compared with small, Parakeet is −1.07 pts [−1.77, −0.43] on LibriSpeech and
−0.28 pts [−2.70, +2.23] on EdAcc.

Decision: **conditional go** for ASR-31 as an optional, opt-in engine, not
the default. Input longer than about 400 s aborts the process inside
onnxruntime, so the engine must only get chunks of 30 s or less. Hotword
biasing works only with beam search, and only up to a hotword score of about
5. At 6.5 and above the engine puts the names into silent clips.

### 2026-12-12 — silence skipping with Silero VAD (meetings only)

Run on `f2cf046` plus this change (VAD in `crates/minutae-asr/src/vad.rs`),
release build, Apple M5 with 24 GB, macOS 27.0.1. Whisper `small`
(`ggml-small.bin`, SHA-256 `1be3a9b2…fea987b`) on Metal with
`--language en --no-speech-gate`. B adds `--vad` with
`ggml-silero-v5.1.2.bin` (SHA-256 `29940d98…4ea2cf`, 885 098 bytes) and
whisper.cpp's default VAD settings (threshold 0.5, 250 ms minimum speech,
100 ms minimum silence, 30 ms padding). Speech spans are joined with 100 ms
of silence between them, decoded, and the timestamps are mapped back to the
original audio. Nothing was tuned: the defaults ran once on each set.

whisper.cpp applies its own VAD only in `whisper_full`. `WhisperState::full`
calls `whisper_full_with_state`, which skips it, so setting
`FullParams::enable_vad` has no effect in Minutae. A first run with that flag
gave output identical to A on every clip. The transcriber now runs Silero
itself through `WhisperVadContext`.

Sets, all held out (not looked at while building the change):

- **Short clips:** LibriSpeech test-clean utterances 231–430 (200 clips) plus
  the 8 silent clips.
- **Long recordings:** 20 clips of about 3.8 min. Each holds 10 held-out
  utterances with a 20–40 s quiet opening and 3–25 s pauses of digital silence
  or room tone between them (seed 7). These stand in for a meeting track,
  where one side is quiet most of the time.

| Set | WER A | WER B | B − A, 95% CI | Silent insertions | Keep rule |
|---|---:|---:|---:|---:|---|
| Short clips (208) | 4.09% | 4.26% | +0.18 [−0.14, +0.53] | 6/8 → 0/8 | **reject** |
| Long recordings (20) | 13.42% | 6.29% | −7.14 [−16.45, −0.88] | — | **keep** |

On long recordings CER went from 10.70% to 3.18%. 12 clips got better, 5
worse and 3 stayed the same. Without VAD, Whisper writes text into the
pauses and sometimes loses the speech after them. Decode time stayed about
the same: p50 per long clip 7118 ms (A) and 6825 ms (B), RTF total 0.077 and
0.083. On short clips, 13 got better and 13 worse, mostly in capital letters
and punctuation. The upper bound misses the +0.3 rule.

Decision: **on for meeting transcription, off for dictation.** The pipeline
downloads the model on first use (`ModelManager::download_vad`, size and
SHA-256 checked, 30 s limit). If it can't, the meeting is transcribed
without VAD. Dictation clips are short and already have the speech gate.
Tests: `vad::tests` (joining, time mapping), `pipeline::tests::meetings_use_the_vad_model_when_there_is_one`,
`models::tests::vad_model_downloads_once_and_is_checked`, and the ignored
real-model check `whisper::tests::real_vad_maps_times_back`. The real-model
check puts two utterances after a 20 s opening with a 15 s pause between
them. The first segment starts at 20.55 s and the second after the pause.
