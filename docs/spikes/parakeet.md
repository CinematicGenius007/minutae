# Spike: Parakeet TDT 0.6B v3 through sherpa-onnx (ASR-30)

Date: 2026-12-05. Branch `spike/parakeet`, base `ccbdb92`. Plan: `docs/PLAN-LEARN.md` W4.

**Question.** Should Minutae add NVIDIA Parakeet TDT 0.6B v3 (int8 ONNX, run by
the sherpa-onnx we already link for diarization) as an optional English speech
engine next to Whisper?

**Answer: conditional go** for ASR-31 as an *optional, opt-in* engine for
English (and its other 24 European languages). Do not make it the default yet.
Before ASR-31 ships, three conditions must hold (see [Recommendation](#recommendation)):

1. never pass more than about 30 s of audio in one call (the model aborts the
   process above about 400 s);
2. a hotword score is set by measurement, with an absent-names test in CI;
3. Windows and Linux CI builds link the recognizer.

## Method

- **Code.** `crates/minutae-bench/examples/parakeet_spike.rs`. It is a cargo
  example with no app changes. It builds `sherpa_onnx::OfflineRecognizer` with
  `model_type = "nemo_transducer"` and runs a `minutae-bench` manifest. It
  writes the same JSONL records as `minutae-bench asr`, so `score` and
  `compare` work on the output without changes. Audio is loaded with the app's
  `read_wav_16k_mono`. The `final` text uses the same dictation
  post-processing (Tidy) as the app. `sherpa-onnx` 2.0.2 is a dev-dependency
  of `minutae-bench` with the same `static` feature as `minutae-diarize`.
  Model files are checked when the example runs, so it builds without them.
- **Model.** `sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8` from the k2-fsa
  `asr-models` release. Encoder SHA-256 `1afbe69c…0f2c479`. CPU provider,
  8 onnxruntime threads, greedy search unless noted.
- **Whisper baseline.** `minutae-bench asr --language en --no-speech-gate`
  (the meeting path; Parakeet has no speech gate). The models are
  `ggml-base.bin` (`60ed5bc3…`) and `ggml-small.bin` (`1be3a9b2…`), already on
  disk. Metal is on unless the row says CPU (`--no-gpu`).
- **Hardware.** Apple M5 (10 cores), 24 GB, macOS 27.0.1. All runs are release
  builds, one at a time.
- **Corpus.** All files are kept outside the repo and deleted after the spike.
  - **LibriSpeech test-clean**: 150 utterances (`fetch-bench-corpus.sh … 150`,
    3,457 reference words) plus the 8 synthetic no-speech clips. Licence
    CC BY 4.0.
  - **EdAcc test split, Indian English**: 150 utterances, fetched one by one
    from the Hugging Face datasets-server (about 62 MB), so the 3.9 GB of
    parquet shards were never downloaded. Licence CC BY-SA 4.0. The split has
    only 3 Indian English speakers, and one of them gives only 8 clips. Treat
    this as a small sample, not a decision set. References were cleaned:
    `<…>` tags and the fillers `um uh hmm mm mhm ah aah er erm eh oh` were
    removed, utterances marked `IGNORE_TIME_SEGMENT_IN_SCORING` were dropped,
    and only utterances with 4 or more words were kept.
  - The paired set drops the 3 EdAcc utterances longer than 60 s (199, 356 and
    536 s), because Parakeet cannot decode the 536 s one (see
    [Long audio](#long-audio)). That leaves **305 clips**: 158 LibriSpeech or
    silent, and 147 EdAcc (2,894 reference words).
  - **Names**: 30 clips made offline with macOS `say`, using the voices "Aman"
    (en_IN) and "Daniel" (en_GB). The microphone was never used. There are
    5 names: Raghunathan, Siobhan, Minutae, Anaya and Kowalczyk. Each name is
    in 3 carrier sentences ("Please send the draft to X before Friday.").
- **Scoring.** `minutae-bench score` / `compare`: corpus WER, a paired
  bootstrap 95% interval, and the keep rule from `docs/accuracy.md`. `raw` is
  the engine text. `final` is after Tidy, which drops fillers. This matters on
  EdAcc, because Parakeet writes "um" and "uh" and Whisper mostly does not.

## Numbers

### Accuracy and speed (305 paired clips)

| Engine | LibriSpeech WER (raw) | EdAcc Indian English WER (raw / final) | Silent-clip insertions | RTF LibriSpeech, total (p50 / p95) | RTF EdAcc, total | Peak RSS |
|---|---:|---:|---:|---:|---:|---:|
| Whisper base, Metal | 5.67% | 22.70% / 22.87% | 8/8 | 0.028 (0.031 / 0.074) | 0.033 | 0.35 GB |
| Whisper small, Metal | 3.99% | 16.72% / 17.04% | 6/8 | 0.076 (0.082 / 0.223) | 0.095 | 0.80 GB |
| Whisper base, CPU¹ | 5.64% | — | — | 0.060 (0.066 / 0.187) | — | 0.38 GB |
| Whisper small, CPU¹ | 3.99% | — | — | 0.174 (0.192 / 0.560) | — | 0.83 GB |
| **Parakeet v3 int8, CPU** | **2.92%** | **16.45% / 14.82%** | **0/8** | 0.131 (0.134 / 0.169) | 0.142 | 1.97 GB |

¹ LibriSpeech and silent clips only (158). Whisper has no GPU path on most
Windows and Linux machines, so this row is the fair comparison there.

Model load time: Parakeet 1.2–1.6 s; Whisper base 0.6 s and small 0.5 s, with
both files already in the page cache. Cold first clip: Parakeet 1.4 s for a
10 s clip.

Paired differences, WER(Parakeet) − WER(Whisper), raw unless noted:

| Set | vs base | vs small |
|---|---|---|
| LibriSpeech (158) | −2.75 pts [−3.75, −1.77] | −1.07 pts [−1.77, −0.43] |
| EdAcc Indian English (147) | −6.25 pts [−9.55, −3.02] | −0.28 pts [−2.70, +2.23] (no difference) |
| EdAcc Indian English, `final` | −8.05 pts [−11.12, −5.01] | −2.21 pts [−4.56, +0.13] |

Other settings:

- **Threads** (LibriSpeech, first 60 clips): 4 threads gave RTF 0.139,
  8 threads 0.117 and 10 threads 0.169. Use 4–8 threads.
- **CoreML**: not available in the static build. sherpa logs "Fallback to
  cpu!", so CPU is the only execution provider on macOS.
- **Beam search** (`modified_beam_search`, 4 paths), with no hotwords: WER
  +0.28 pts [−0.16, +0.86] against greedy, and RTF 0.224 against 0.136. Beam
  search alone does not help.

### Long audio

One clip per call, cut from the 536 s EdAcc utterance:

| Audio | Decode | RTF | Peak RSS |
|---:|---:|---:|---:|
| 60 s | 7.2 s | 0.12 | 1.86 GB |
| 120 s | 15.6 s | 0.13 | 2.56 GB |
| 240 s | 36.0 s | 0.15 | 3.96 GB |
| 360 s | 72.5 s | 0.20 | 5.55 GB |
| 420 s | **abort** | — | 5.37 GB |
| 480 s | **abort** | — | 5.95 GB |

Above about 400 s (5,000 encoder frames of 80 ms), onnxruntime throws inside
the encoder: `Attempting to broadcast an axis by a dimension other than 1.
250 by 5250`. The C++ exception is not caught, so **the whole process ends
with SIGABRT**. RAM grows by about 1 GB per minute of audio, and time grows
faster than linearly, because the encoder uses full attention.

### Hotwords (contextual biasing)

sherpa supports hotwords for NeMo transducers, but only with
`modified_beam_search`. The archive has no `bpe.vocab`, so sherpa cannot
tokenize the text itself. It does accept phrases that are already split into
pieces from `tokens.txt` (for example `▁Si ob han`). The example splits each
word into the fewest vocabulary pieces. A greedy longest-prefix split
matched fewer names. The context graph boosts only the exact piece sequence
it is given.

Names set, 30 clips, raw:

| Engine / setting | WER | Names exact (of 30) |
|---|---:|---:|
| Parakeet greedy | 18.75% | 2 |
| Parakeet beam, no hotwords | 18.75% | 2 |
| Parakeet beam + hotwords, score 3 | 15.42% | 9 |
| Parakeet beam + hotwords, score 5 | 13.33% | 20 |
| Parakeet beam + hotwords, score 6.5 | 7.50% | 26 |
| Parakeet beam + hotwords, score 8 | 5.83% | 30 |
| Whisper base / + vocabulary prompt | 21.67% / 12.08% | 3 / 22 |
| Whisper small / + vocabulary prompt | 18.75% / 12.08% | 10 / 25 |

The same 5 hotwords on clips that **do not** contain them. The baseline is
beam search without hotwords:

| Score | Set | WER change | Silent-clip insertions | Keep rule |
|---:|---|---|---:|---|
| 1.5, 3, 5 | LibriSpeech + silent (158) | +0.00 pts (only capitalisation changed) | 0/8 | KEEP |
| 6.5 | LibriSpeech + silent (158) | +1.13 pts [+0.33, +2.12] | **8/8** | REJECT |
| 8 | all 305 | **+20.28 pts** [+17.12, +23.56] | **8/8** | REJECT |

At score 8 the decoder fills silence and the starts of sentences with
"Anaya Anaya Anaya Anaya". Short names made of common pieces
(`▁A na ya`) are the worst case. Hotwords work, but the safe range is narrow:
at score 5 or below nothing broke and 20 of 30 names were right. Above that,
the engine invents names. This replaces the Whisper prompt for names only if
ASR-31 sets the score from absent/present sets (the ASR-21 method) and
perhaps scales it by piece count.

### Language detection

- Parakeet v3 has no language-ID output. sherpa's NeMo transducer result has
  no `lang` field (checked in `offline-recognizer-transducer-nemo-impl.h` at
  v2.0.2).
- The model picks the language by itself within its 25 languages: bg, hr, cs,
  da, nl, en, et, fi, fr, de, el, hu, it, lv, lt, mt, pl, pt, ro, sk, sl, es,
  sv, ru and uk. The German, English, Spanish and French sample clips and a
  German `say` clip all came out correct with no language setting.
- There is **no Hindi or any other Indian language**. Whisper stays the engine
  for those, and for any "auto" setting that needs to know the language
  first. "Auto" in ASR-31 has to get the language from somewhere else: the
  user's setting, or Whisper's own detection on the first 30 s.

### Size and licence

- **Download**: 487 MB (`.tar.bz2`). **On disk**: 670 MB (encoder 652 MB,
  decoder 12 MB, joiner 6 MB, tokens 94 KB). Whisper small is 488 MB and
  base is 148 MB.
- **Weights licence: CC BY 4.0** (`nvidia/parakeet-tdt-0.6b-v3` model card,
  "GOVERNING TERMS: Use of this model is governed by the CC-BY-4.0 license",
  checked 2026-12-05). Commercial use and redistribution are allowed with
  attribution. Credit NVIDIA, link the licence and say the model was converted
  to ONNX and quantised to int8 by k2-fsa/sherpa-onnx, for example in the
  model download screen and the about or licences page. sherpa-onnx is
  Apache-2.0.
- **App binary**: onnxruntime and sherpa are already linked for diarization,
  so the recognizer adds only sherpa's ASR code, not a second runtime. This
  was not measured on the app.

### Build and link

| OS | Status |
|---|---|
| macOS arm64 | **Measured.** A release build of `minutae-bench` plus the example took 1 m 43 s with `-j 4`. No warnings. `otool -L` shows no onnxruntime or sherpa dylib; both are static. `cargo clippy --workspace --all-targets -- -D warnings` is clean. |
| Windows x64 / arm64 | **Unverified.** `sherpa-onnx-sys` 2.0.2 links the same `win-*-static-MT-Release-lib` archive that `v4.yml` already links for diarization. The C API in that archive includes `SherpaOnnxCreateOfflineRecognizer`. `.cargo/config.toml` already sets `+crt-static`. Expected to work; not built. |
| Linux x64 / aarch64 | **Unverified.** It uses the `linux-*-static-lib` archive, also already linked in CI for diarization. Expected to work; not built. |

This branch has no PR, so CI did not run.

## Risks

1. **Process abort on long input.** An uncaught onnxruntime exception kills
   the app, so it cannot be turned into an error message. ASR-31 must split
   all input, meetings included, into chunks of 30 s or less, for example at
   Silero VAD boundaries (ASR-22). It must also refuse longer input before it
   calls sherpa. Short chunks also keep RAM near 1.9 GB and RTF near 0.13.
2. **RAM.** The peak is about 1.9–2.0 GB for clips up to 60 s, 2.5 times
   Whisper small. If Parakeet and a Whisper model are both kept warm (W1),
   they need about 2.8 GB. The idle unload in W1 matters more with
   Parakeet.
3. **Speed on Apple Silicon.** With CPU only, Parakeet is slower than
   Whisper small on Metal (RTF 0.131 against 0.076) and about 4 times slower
   than Whisper base. A 5 s dictation takes about 0.7 s to decode, against
   about 0.2 s for base. On machines without a GPU, Parakeet is faster than
   Whisper small (0.131 against 0.174) and more accurate.
4. **Hotword cliff.** Between score 5 and 6.5 the result goes from "no harm"
   to "insertions on every silent clip". A score that is too high, or a short
   common-piece name, makes the engine invent words. This needs a guard test,
   like the ASR-23 guard.
5. **Fillers.** Parakeet writes "um" and "uh", which Whisper usually leaves
   out. Dictation's Tidy shape removes them; meeting transcripts would keep
   them unless the same filter runs.
6. **Small accent sample.** The EdAcc result comes from 3 speakers. Before
   Parakeet becomes the default for English, rerun on more Indian English
   speakers. Svarah (AI4Bharat) is one source, if its licence allows it.

## Recommendation

**Go for ASR-31 as an optional, opt-in English (+ EU languages) engine. No-go
as the default for now.**

Why go:

- On read English it is more accurate than Whisper small (−1.07 pts, the
  interval excludes 0) and far more accurate than base.
- On Indian English conversation it is as good as small and much better than
  base.
- It invented no words on 8 of 8 silent clips. Whisper base invents words on
  8 of 8 and small on 6 of 8 without the speech gate. This is the
  hallucination problem `accuracy.md` calls the main dictation issue.
- It runs on the sherpa we already ship, and the licence allows it.

Conditions for ASR-31:

1. Split input into chunks of 30 s or less, with a hard length check before
   each sherpa call. Without this, a long recording crashes the app.
2. Greedy search by default. Use beam search with hotwords only when the
   vocabulary is not empty. Set the hotword score from absent/present sets
   (start at 5 or less, never 8), and add an absent-set regression test.
3. Build on Windows and Linux in CI before the setting is shown there.
4. Download only after the user agrees (plan item 6). Show the 487 MB / 670 MB
   size and the CC BY 4.0 attribution.
5. Default engine on Apple Silicon: keep Whisper on Metal for speed until
   Parakeet has a GPU path or the bench shows users prefer accuracy. On
   CPU-only Windows and Linux, Parakeet can become the English default once
   condition 3 holds and a larger accent set confirms this result.

## Reproduce

```bash
# Model (487 MB) and corpus, outside the repo
mkdir -p ~/spike && cd ~/spike
curl -fsSL https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2 | tar -xjf -
scripts/fetch-bench-corpus.sh ~/spike/corpus 150

cargo build --release -j 4 -p minutae-bench --bin minutae-bench --example parakeet_spike
target/release/examples/parakeet_spike \
  --model-dir ~/spike/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8 \
  --manifest ~/spike/corpus/manifest.jsonl --out pk.jsonl
target/release/minutae-bench asr --manifest ~/spike/corpus/manifest.jsonl \
  --model small --language en --no-speech-gate --out wsmall.jsonl
target/release/minutae-bench compare --a wsmall.jsonl --b pk.jsonl --field raw

# Hotwords (beam search only)
target/release/examples/parakeet_spike --model-dir … --manifest names.jsonl \
  --decoding beam --hotwords "Raghunathan,Siobhan,Minutae,Anaya,Kowalczyk" \
  --hotwords-score 5 --out pk-hw5.jsonl
target/release/minutae-bench score --hyp pk-hw5.jsonl --field raw \
  --names "Raghunathan,Siobhan,Minutae,Anaya,Kowalczyk"
```

The EdAcc subset was fetched with a throwaway script. It filtered the
`edinburghcstr/edacc` test split by `accent = 'Indian English'` through
`datasets-server.huggingface.co/filter`, took utterances round-robin by
speaker, and converted each one with ffmpeg to 16 kHz mono. The script is
not committed. Add it to `fetch-bench-corpus.sh` in EVAL-02 if EdAcc becomes
a standing set.
