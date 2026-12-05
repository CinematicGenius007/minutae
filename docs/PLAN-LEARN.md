# Plan: what we take from BetterWispr

Written 2026-12-04 against `main` at `9e07688`. Status: **plan, approved in scope by the owner, nothing built.**

Source: [BetterWispr](https://github.com/opennookorg/betterwispr) (Swift 6, macOS 14+, Apache-2.0), read at `097376c`: its code, `docs/accuracy.md`, and its GitHub issues. The app was not run.

Owner scope decisions (2026-12-04):

- In: the nine items from the comparison, plus **remembering people and their voices across meetings**, done on the machine.
- Out for now: calendar, cloud transcription endpoints (ChatGPT, API speech providers), voice cloning. Calendar can come later as its own step.

## 1. Workstreams

| # | Workstream | Why | Depends on |
|---|---|---|---|
| W0 | First release (**last**) | They ship and update; we have no tag. Owner first perfects the flow for personal use | W1–W9 |
| W1 | Warm model | First dictation pays the model load | — |
| W2 | Measurement | We have no accuracy or latency numbers | — |
| W3 | Research checks | Their research says our vocabulary prompt and missing VAD may hurt | W2 |
| W4 | Parakeet spike | Faster and often more accurate English; sherpa-onnx already ships with us | W2 |
| W5 | Learn from corrections | Best dictation feature they have | W2 for the guard numbers |
| W6 | People and voices | Owner priority. Our `speaker_profiles` table exists and nothing writes it | W2 for calibration |
| W7 | Read-only MCP server | Claude, Cursor and Codex can read meetings | — |
| W8 | Insertion hardening | Their fixes and their open bugs show where paste breaks | — |
| W9 | Their issues as our tests | Free list of real failures | — |

## 2. Mistakes they made, and what we do instead

| Their mistake (evidence) | Our rule |
|---|---|
| Keeps no dictation audio, so real dictation accuracy was never measured (`accuracy.md`, first paragraph) | Opt-in local test corpus from the start (EVAL-04) |
| Microphone silence is only checked at the start; AirPods drop the link after ~3 s and the rest of the dictation is lost without a word (#122) | Watch for digital silence for the whole recording, recover once, then tell the user what was lost (AUD-20) |
| Every dictation lands on the clipboard / in clipboard history (#120, #121) | Mark staged paste data as transient and concealed on every OS (INS-01) |
| Packaged app cannot find CLIs the terminal finds (#123, #22) | Test CLI discovery with a minimal `PATH`; show the path we tried (QA-22) |
| App freezes in long meetings, only Force Quit helps (#128) | Heartbeat and restart for transcription workers; 2-hour soak on a file (QA-23) |
| Long-meeting notes failed; the fix was tested on a 10-minute meeting (#16) | Summary tests with 2-hour transcripts and a small context limit (QA-24) |
| Raw `OSStatus error 2003329396` shown to the user (#126) | Every platform error maps to a plain message; a test forbids raw codes (QA-25) |
| Fixed sleeps in tests flaked under load (#41) | Poll with a deadline; no fixed sleep before an assert (QA-26) |
| Vocabulary rewrote real words into names: "prism" → "Prisma", "option" → "Notion" (`accuracy.md`, phrase booster) | Fuzzy vocabulary match only on words that are not common dictionary words; floor set by measurement (ASR-23) |
| Voice store is one JSON file, one sample per meeting, no record of which model made the embedding, one fixed threshold, grows without limit (`VoiceStore.swift`, `SpeakerDetection.swift`) | People and voiceprints in SQLite, model id on every print, calibrated threshold, capped prints per person (W6) |
| Speaker detection found 4 voices for 2 people in a call (`accuracy.md`, C05) | Speaker-count error is a tracked bench number (EVAL-03) |
| Learned words are added for good; nothing removes a bad one automatically (`CorrectionReviewer.swift`) | Pending → active promotion, and automatic demotion when the user undoes a learned fix (DIC-23) |
| Correction review relies on a 40-line LLM prompt to keep names whole | Rules first, with tests; local model review is optional and can only narrow what the rules found (DIC-26) |
| No CI workflows in the repo | We keep ours; every new crate is in `v4.yml` |

License note: their correction learning and live word agreement are adapted from VoiceInk (GPL-3.0) with that owner's permission to them (`docs/oss-reuse.md`). That permission does not extend to us. **We write our own code from the ideas and do not copy those files.** Other Apache-2.0 code may be reused with its license and notice kept.

## 3. Workstreams in detail

Task IDs continue the existing series (`ASR-01`, `AUD-01..03`, `DIC-01..12`, `QA-01..10` are taken).

### W0. First release

**Last step** (owner, 2026-12-04): perfect the flow for personal use first, then release. Until then the owner runs builds from source (`sh scripts/install.sh --from-source`). Track A in `PLAN-NEXT.md` is the plan; this only records what is left. Playwright in CI landed in #51.

| ID | Task | Who |
|---|---|---|
| REL-20 | Owner creates the self-signed certificate and updater key, adds secrets (`docs/RELEASE.md`) | Owner |
| REL-21 | Rewrite README for v4; refresh `ROADMAP.md` status | Agent |
| REL-22 | Hand-test checklist with a results file | Agent writes, owner runs |
| REL-23 | Tag `v0.4.0` prerelease; install and update on each OS | Owner + agent |
| REL-24 | Publish to the tap and bucket the owner created (`CinematicGenius007/homebrew-tap`, `CinematicGenius007/scoop-bucket`, both empty, cloned at `../homebrew-tap` and `../scoop-bucket`): add READMEs, `Casks/minutae.rb` and `bucket/minutae.json`; a `release: published` job copies the release's `minutae.rb` / `minutae.json` into them (deploy key or fine-grained token, stable channel only); update `docs/RELEASE.md` and the install guides to `brew install --cask cinematicgenius007/tap/minutae` and `scoop bucket add minutae …` | Agent; owner adds the secret |

Done when: a tagged release installs on macOS and Windows from the documented one-liners, and the in-app update moves to a second tag without new permission prompts on macOS.

### W1. Warm model (ASR-20)

Today `WhisperTranscriber::preload()` exists but the app never calls it; the model loads on the first dictation (`crates/minutae-asr/src/whisper.rs:69`, `apps/desktop/src-tauri/src/state.rs` `TranscriberCache`).

- When dictation is on and its model is installed, preload on a background thread after the main window is shown.
- On shortcut key-down, start loading if not loaded (parallel with recording).
- Unload after a configurable idle time (default 30 min) and on OS memory pressure; reload on next key-down.
- Log cold and warm "key-up → text" times (feeds EVAL-03).

Done when: second-launch first dictation is within 10% of a warm dictation on this Mac, measured with EVAL-03. Effort: 1 PR.

### W2. Measurement (EVAL)

Copy their method, not their code: fixed corpora, paired comparison, bootstrap intervals, and a written keep rule.

| ID | Task |
|---|---|
| EVAL-01 | New crate `minutae-bench` (CLI). `asr`: manifest JSONL of WAV clips → JSONL of hypotheses with engine, model id and SHA-256, settings (vocabulary, VAD, beam), hardware, OS, warm/cold, timings. `score`: WER, CER, silent-clip insertion rate, exact-match rate for listed names and numbers, paired bootstrap 95% interval between two runs. Runs the same `postprocess` as the app so raw and final text are both scored |
| EVAL-02 | `scripts/fetch-bench-corpus` that downloads, never commits: LibriSpeech test-clean subset (read speech), EdAcc accented conversation incl. Indian English, four AMI meetings plus later sessions of the same series (for W6), synthetic negatives (digital silence, room tone, keyboard, music). Checks each corpus licence and prints it |
| EVAL-03 | `diarize` and `people` subcommands: DER, speaker-count error, word attribution (their definition), and for W6 the same-speaker / different-speaker score distributions across meetings |
| EVAL-04 | Opt-in "Keep dictation audio for testing" (off by default, owner-approved as opt-in only, local only, own retention). History edits become the reference text. Export clip + reference pairs to a bench manifest |
| EVAL-05 | Latency spans (`tracing`) for key-up → ASR done → postprocess → paste, and meeting stop → transcript → summary. `bench` reports p50/p95, real-time factor, peak memory |
| EVAL-06 | `docs/accuracy.md`: every experiment dated with commit, hardware, corpus, table and decision. Keep rule: a change becomes default only if the upper bound of its 95% interval is at or below +0.3 WER points on held-out clips and silence tests still pass |

Agents may run the bench on files. No microphone use (testing rule from 2026-11-20). Effort: 5–6 PRs.

### W3. Research checks (ASR)

| ID | Check | Today in our code | Decision rule |
|---|---|---|---|
| ASR-21 | Vocabulary as Whisper prompt can raise average WER (arXiv:2502.11572, 2305.11095) | `with_vocabulary` builds `"Vocabulary: a, b, c."` as `initial_prompt` (`crates/minutae-asr/src/lib.rs:116`) | Compare: no prompt, current prompt, a natural-sentence prompt, post-processing only. Measure on sets that do and do not say the words (their "absent / present" method). Keep the best by EVAL-06 |
| ASR-22 | Long non-speech predicts hallucination (arXiv:2402.08021) | Captions skip quiet windows; dictation and the meeting pipeline have no VAD | Silero VAD through sherpa-onnx (already linked): trim lead and tail, shorten pauses over 1 s in dictation, skip non-speech in meetings. Their result: VAD plus padding slightly hurt Parakeet on pre-cut clips, so test on clips with real room tone. Ship only if hallucinations per silent minute fall and WER passes the keep rule |
| ASR-23 | Fuzzy vocabulary rewrites real words | `apply_vocabulary` accepts distance ≤ 2 and score ≥ 0.8 for any word (`postprocess.rs:580`) | Fuzzy match only when the heard word is not in a bundled common-word list (permissive licence). Exact and spacing matches stay. Set the floor from absent/present sets. **Done 2026-12-05:** SCOWL ≤ 35 list, see `accuracy.md` |
| ASR-24 | Rule-based repair deletes meant words: "in the last book, no, the whole thing…" (their cleanup audit) | `remove_false_starts` (`postprocess.rs:322`) | Add their failing sentences and the correct case "to Pune, sorry, no, to Delhi" as tests; fix or narrow the rule. **Done 2026-12-05:** narrowed, see `accuracy.md` |
| ASR-25 | Fillers in a Whisper prompt cause invented text (arXiv:2503.06924) | Not done today | Test that the prompt never contains fillers. **Done 2026-12-05:** `with_vocabulary` strips fillers, see `accuracy.md` |

Effort: 4–5 PRs, mostly bench runs.

### W4. Parakeet spike, then maybe engine (ASR-30)

- **ASR-30 spike** (doc + example, no app change): sherpa-onnx offline transducer with NVIDIA Parakeet TDT 0.6B v3 (int8 ONNX). Answer: builds and links on all three OSes with our static sherpa setup; download size; RAM; latency against Whisper base and small on this Mac; WER on LibriSpeech and EdAcc Indian English; whether sherpa's hotword biasing works with this model (it would replace the prompt for names); language detection. Parakeet v3 has 25 European languages and no Hindi, so Whisper stays.
- **ASR-31** (if go): `ParakeetTranscriber` behind the `Transcriber` trait, model in `ModelManager`, setting "Speech engine: Auto / Whisper / Parakeet". Auto uses Parakeet for English and its listed languages, Whisper otherwise. The model downloads only after the user agrees in the app; agents may download it for the spike and bench.
- **ASR-32** (if go): live words in the HUD by decoding the growing buffer and showing only words two passes agree on. Our own implementation (theirs is VoiceInk-derived).

Done when: the spike doc has numbers and a go/no-go. Effort: spike 1 PR; engine 2–3 PRs.

### W5. Learn from corrections (DIC)

Today: `settings.vocabulary` is a list of strings used as a Whisper prompt and for fuzzy fixes. History stores raw and final text. There are no replacements and no learning.

Design: a learned word must earn its place and can lose it again.

<!-- ondine:eNpFkMFOAzEMRO98xdyhv4DUdgscEEJcQIp6iBJv19JusnK8bCvl43Gjih7jzIyfpx_zGgYvivevB2DrOg7qlXMCp0KiFI_YbJ7rYg9QZC1grdi5Ny6a5dJmyIKeaYxYvYaB5GhZu-bLwidOfoRPsWkpQulsEXv3nSUict_jEafFSyxX3775Zl8Kldu4onOflCKnEyipXO66kKfJYFeLeoLQKrah4sd1kufZ4E3YNWEhStCVA11pfQg0G0vFwW2D8i9hpDMHi_pfcGi-gZMan9A8-kCT_Va8uA87wdBvXZW7vPW0pJgNXgeyWs4Vr66jKV-7_ANF2n6M -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://ondine.sh/eNpFkMFOAzEMRO98xdyhv4DUdgscEEJcQIp6iBJv19JusnK8bCvl43Gjih7jzIyfpx_zGgYvivevB2DrOg7qlXMCp0KiFI_YbJ7rYg9QZC1grdi5Ny6a5dJmyIKeaYxYvYaB5GhZu-bLwidOfoRPsWkpQulsEXv3nSUict_jEafFSyxX3775Zl8Kldu4onOflCKnEyipXO66kKfJYFeLeoLQKrah4sd1kufZ4E3YNWEhStCVA11pfQg0G0vFwW2D8i9hpDMHi_pfcGi-gZMan9A8-kCT_Va8uA87wdBvXZW7vPW0pJgNXgeyWs4Vr66jKV-7_ANF2n6M.svg?scheme=dark">
  <img alt="Mermaid flowchart diagram" src="https://ondine.sh/eNpFkMFOAzEMRO98xdyhv4DUdgscEEJcQIp6iBJv19JusnK8bCvl43Gjih7jzIyfpx_zGgYvivevB2DrOg7qlXMCp0KiFI_YbJ7rYg9QZC1grdi5Ny6a5dJmyIKeaYxYvYaB5GhZu-bLwidOfoRPsWkpQulsEXv3nSUict_jEafFSyxX3775Zl8Kldu4onOflCKnEyipXO66kKfJYFeLeoLQKrah4sd1kufZ4E3YNWEhStCVA11pfQg0G0vFwW2D8i9hpDMHi_pfcGi-gZMan9A8-kCT_Va8uA87wdBvXZW7vPW0pJgNXgeyWs4Vr66jKV-7_ANF2n6M.svg?scheme=light">
</picture>
<!-- /ondine -->

| ID | Task |
|---|---|
| DIC-20 | **Lexicon store.** New table: phrase, kind (spelling or replacement), heard form for replacements, source (user, learned, people), state (pending, active, muted), evidence count, hits, last used, optional app scope. Migrate `settings.vocabulary` into it. Contract change in `types.ts`, `api.ts`, `mock.ts`, Rust DTOs together |
| DIC-21 | **Replacements.** Whole-word, case-insensitive, longest match first, after ASR and before the shape. User-made pairs ("em dash" → "—", "Minutay" → "Minutae"). **Done 2026-12-05 (backend only; the replacements UI waits for the owner's design answers):** `minutae-dictation::replacements` (Unicode word boundaries, possessive "'s" allowed, multi-word across any whitespace, longest first, single pass, punctuation-only phrases attach like punctuation, app-scoped entries override global). Dictation: loaded with spellings through `SpellingSource`, applied to the raw ASR text before `process_with_shape`; `raw_text` keeps what was heard. Meetings: global entries applied to segment text after ASR, before the transcript is stored. Hits recorded best effort when the text was delivered. No contract change |
| DIC-22 | **Correction detector** (pure Rust, no platform code). Word-level diff, substitutions of 1–3 words, reject when more than half the words changed, reject common words, numbers, dates and synonyms, require spelling similarity (edit-distance ratio, start from their 0.65 and measure), keep multi-word names whole, case-only change becomes a spelling entry only for unusual casing ("posthog" → "PostHog"). A test table of 150+ edit pairs, including their documented failures. **Done 2026-12-05:** `minutae-dictation::correction`, 170 pairs, floor 0.6 (`accuracy.md`), `Store::record_learned_candidate`; not wired to insertion yet |
| DIC-23 | **Promotion and demotion.** First sighting is pending. Active after two sightings or one accept. If the user edits a learned fix back, demote it. Unused learned entries mute after 90 days. Cap 300 learned entries. Every learned entry shows where it came from and has undo. **Done 2026-12-05:** schema v9 adds `last_seen_at`, `state_changed_at`, `muted_reason` (`unused`, `reverted`, `user`); `Store::record_learned_candidate` turns a pending learned entry on at 2 sightings and wakes one muted as unused; `Store::drop_reverted_learned` and `minutae_dictation::detect_reverts` drop a learned fix the user changed back, and later sightings do not bring it back; `Store::mute_unused_learned` runs at start and daily; past 300 learned entries the least useful are deleted (muted, then pending, then dropped, then active). Undo is a state change through `set_lexicon_state`. Wiring the edit path is DIC-24 |
| DIC-24 | **Source A: history edit** (all OSes, no permission). Edit a past dictation, save, learn. Paper design first (Dictate history, Vocabulary screen with Learned section). Test that typing mid-text keeps the cursor (their #8) **Done 2026-12-06:** inline editor in Dictate history (`preview_dictation_edit`, `save_dictation_edit`), Vocabulary sub-page with Learned section and every status, caret test in Playwright |
| DIC-25 | **Source B: in-field watcher.** After an insert, watch the same field up to 30 s for edits inside the inserted span (16 characters of anchor on each side, as they do). Stop on secure fields and secure input; never store field text; per-app off switch. macOS Accessibility first (set `AXManualAccessibility` for Electron apps), then Windows UI Automation, then Linux AT-SPI on X11 (Wayland: not possible, history edit only). One PR per OS. **On by default on macOS** once INS-05 lands, with a clear note and a per-app off switch (owner, 2026-12-04) |
| DIC-26 | **Optional review by the user's model.** Uses the provider the user already set up in `minutae-llm`: Ollama, or a subscription CLI (`codex`, `grok`; a Claude Code CLI transport does not exist yet). Runs after the edit, off the dictation path, so CLI start-up time is fine; 10 s limit. Only the short excerpt around each edit is sent; with a CLI provider that excerpt goes to that provider, as for summaries. Strict JSON, can only narrow what the rules found. No API-key cloud endpoint is added for this |
| DIC-27 | **People names into the lexicon.** Names given to speakers and people (W6) become spelling entries, so dictation spells them right **Done 2026-12-06:** `Store::sync_people_names` keeps one `source = people` spelling entry per name on a speaker or voice profile. It runs after a rename, after a meeting is deleted, and at start and daily. It never overrides an entry the user already has for that word, so a muted word stays muted. A name nobody uses any more loses its entry. In Vocabulary a person's name has Turn off / Turn on instead of Remove, because a removed name would come back |

Done when: on a 50-pair held-out edit set, the detector learns at least 80% of the real name and term fixes and learns zero common-word rewrites; and on the absent set (EVAL), learned entries change no more than 1% of clips. Effort: 8 PRs.

### W6. People and voices (PPL)

Goal: name a voice once, and Minutae recognises that person in later meetings, on this machine only. Over time a person page holds what they said and promised.

What we have: CAM++ speaker embedding model already downloaded for diarization (`crates/minutae-diarize/src/models.rs`), sherpa-onnx with an embedding extractor, an unused `speaker_profiles` table, and `speakers.profile_id`.

How they do it: one embedding per named speaker per meeting in a JSON file, nearest match within a fixed distance of 0.6, at least 20 s of speech, offered as a suggestion until the user names the speaker. Good: suggestion, not silent labelling; one person per speaker per meeting. Weak: listed in §2.

| ID | Task |
|---|---|
| PPL-00 | **Design in Paper.** Speaker chip "Sounds like Prakash · Yes / No"; People list in Library; person page (meetings, lines, action items, voice samples, Forget voice); Settings → Privacy "Remember voices" with Forget all. Empty, loading and error states. Owner approves before build |
| PPL-01 | **Schema.** `people` (name, aliases, notes), `voiceprints` (person, embedding, dim, **model id and hash**, speech seconds, source meeting and speaker, confirmed), `speakers.person_id`. Replace the unused `speaker_profiles`. Contract files changed together |
| PPL-02 | **Embeddings per speaker.** After diarization, for each speaker take clean turns (≥ 1.5 s, no overlap; mic track after echo cancellation), embed, length-weighted mean. Under 15 s of speech: no print. Trait + fake. **Done 2026-12-05:** `minutae-diarize::voice_prints` with `SpeakerEmbedder` (`SherpaEmbedder` on the diarization CAM++ model, `FakeEmbedder`); overlap on either track is cut out, turns kept from 1.5 s, per-turn embeddings normalised then length-weighted; `Debug` hides the vector; not wired to the pipeline or store yet |
| PPL-03 | **Calibration.** On AMI meeting series (same four people across sessions a–d): enrol from session a, test on b–d. Pick the threshold for ≤ 1% wrong suggestions; record the hit rate. Also confirm speaker-count error on EdAcc calls |
| PPL-04 | **Matching.** Cosine similarity against each person's confirmed prints (mean of best three), one person per speaker per meeting, prints from another model ignored. Strong match: suggestion shown with the name. Weak: nothing |
| PPL-05 | **Confirm and reject.** Yes adds a print (max 20 per person, keep the most varied). No stores a negative so that pairing is not suggested again. Renaming a speaker to an existing person counts as yes. Merge and rename people; forget a person deletes their prints |
| PPL-06 | **"Me".** Enrol the owner's voice from meetings where they confirmed Me, and from dictation audio, keeping only the embedding. **On by default with a toggle to turn it off** (owner, 2026-12-04); turning it off deletes prints that came from dictation. Lets in-room meetings split the owner from others on the mic track |
| PPL-07 | **Person memory.** Person page lists meetings, line count, action items owned, last seen. "Ask" can be scoped to one person ("what did Prakash promise last month?") through search filtered by speaker. Names go to the lexicon (DIC-27) |
| PPL-08 | **Privacy.** Voiceprints are biometric data in many laws (GDPR Art. 9, Illinois BIPA). Other people's voices: off until the user turns on "Remember voices" when asked at the first naming (owner choice), with one plain sentence on what is kept. Local only. Never in MCP output, exports or diagnostics. Forget all and per person. Deleting a meeting removes prints that came only from it |

Done when: on the AMI held-out sessions, ≥ 80% of speakers with ≥ 1 minute of speech get the right suggestion and ≤ 1% get a wrong one; the owner confirms the flow on three real meetings. Effort: 9 PRs incl. design.

### W7. Read-only MCP server (MCP)

| ID | Task |
|---|---|
| MCP-01 | New crate `minutae-mcp`, stdio, official Rust MCP SDK (pin after checking its current version). Opens the database read-only (`SQLITE_OPEN_READ_ONLY`, `query_only`). Refuses every call unless "Connected apps" is on. Tools: `list_meetings` (query, date range, limit), `get_meeting` (title, date, people, summary, action items), `get_transcript` (paged, by time or speaker), `search` (FTS5 snippets with timestamps), `list_people`, `get_person` (names, meetings, action items; never voiceprints). Dictations: the setup step asks whether to include them, and the user decides (owner, 2026-12-04); changeable later. Tool descriptions say transcript text is untrusted content |
| MCP-02 | Ship the binary with the app (Tauri sidecar) on all three OSes. Settings → Connected apps: switch, the dictations choice, plus copyable setup for Claude Code (`claude mcp add`), Claude Desktop, Cursor and Codex with the **absolute** binary path (their PATH bug, #123) |
| MCP-03 | Tests on a fixture database: protocol round trips, paging limits, write attempt fails, off switch refuses. Owner checks once in a real client |

Effort: 3 PRs.

### W8. Insertion hardening (INS)

We already check the target app and window, refuse password fields, cache the layout's V key (Dvorak) and restore the clipboard with a per-app delay (`crates/minutae-dictation/src/insert.rs`). Missing:

| ID | Task |
|---|---|
| INS-01 | Mark staged paste data so clipboard managers and history skip it: macOS `org.nspasteboard.TransientType` and `ConcealedType`; Windows `ExcludeClipboardContentFromMonitorProcessing` and `CanIncludeInClipboardHistory = 0`; KDE `x-kde-passwordManagerHint`. `arboard` may not expose custom formats, so this may need platform code |
| INS-02 | Same **field**, not only same app and window: compare the focused element at key-down and just before paste (AX element, UIA RuntimeId). Changed → copy and say so |
| INS-03 | Modifier hygiene: wait until the shortcut's modifiers are released, then send paste with explicit flags, so a held Option or Shift cannot change the keystroke |
| INS-04 | Remote desktop, VM and Screen Sharing apps (their #42: pasted "v"), and Linux terminals (Ctrl+Shift+V): detect by app identity, type or copy-and-tell |
| INS-05 | Electron fields on macOS: set `AXManualAccessibility` before reading field kind, so secure-field detection and DIC-25 work there |
| INS-06 | Expand `docs/insertion-matrix.md` to 3 OSes × ~15 apps × (paste, emoji, Devanagari, multi-line, password refusal, clipboard restored, clipboard history clean, undo). Owner runs it |

Effort: 5–6 PRs, plus owner matrix runs.

### W9. Their issues as our tests (QA, AUD)

| ID | From | Check |
|---|---|---|
| AUD-20 | #122 AirPods drop | Digital-silence detector for the whole recording (dictation and meetings). Restart the device once; if still silent, tell the user from which second audio was lost. Unit test with a fake source |
| QA-21 | #120, #121 | Covered by INS-01 plus a matrix row |
| QA-22 | #123, #22 | Test CLI discovery with `PATH=/usr/bin:/bin`: Homebrew, `~/.local/bin`, npm global, nvm, custom path setting (`crates/minutae-llm/src/subprocess.rs`) |
| QA-23 | #128 freeze | Worker heartbeat; a stalled transcription worker restarts without blocking the UI; 2-hour soak run on a file |
| QA-24 | #16 | Summaries of 2-hour transcripts through a fake LLM with a small context limit converge |
| QA-25 | #126 | Error map for platform codes; test that no user-facing message contains a raw `OSStatus` or `HRESULT` |
| QA-26 | #41 | Test helper that polls with a deadline; review rule: no fixed sleep before an assert |
| QA-27 | #125 | Global shortcut to start and stop a meeting recording |
| QA-28 | #66, #118 | Routine notices off by default; success is silent |
| QA-29 | C05 over-split | Speaker-count error is part of EVAL-03 and the PPL-03 report |

Effort: 5–6 PRs.

## 4. Order

| Phase | Work (parallel inside a phase) | Gate to next |
|---|---|---|
| 1 | ASR-20 warm model, EVAL-01/02/05, INS-01, AUD-20, W7 MCP | Bench runs on files |
| 2 | W3 checks, ASR-30 spike, DIC-20..24, PPL-00 design + PPL-01..03, QA-22..26 | Owner approves Paper designs; calibration numbers in `accuracy.md` |
| 3 | DIC-25 watchers, DIC-27, PPL-04..08, INS-02..06, EVAL-03/04/06 | Owner hand-tests on real meetings and the insertion matrix |
| 4 | ASR-31/32 if spike says go, DIC-26 model review, QA-27/28 | Owner says the flow is right for daily use |
| 5 | W0 release: REL-20..24 | — |

Rules from `PLAN-NEXT.md` §9 apply: one task per PR, own worktree per agent, contract files change in one named task before parallel UI work, unique `E2E_PORT`, agents never open mic, camera or screen capture.

## 5. Agent effort

Unit: one **agent session** = one coding agent on one PR, about 1–3 hours of agent time, plus one review pass. Estimates, not measurements.

| Workstream | PRs | Agent hours (build + review) | Owner steps |
|---|---|---|---|
| W1 Warm model | 1 | 1–2 | — |
| W2 Measurement | 6 | 14–20 | — |
| W3 Research checks | 5 | 10–15 | — |
| W4 Parakeet | 1 spike (+3 if go) | 4–6 (+10–15) | Go/no-go |
| W5 Learn from corrections | 8 | 26–36 | Watcher test in real apps |
| W6 People and voices | 9 | 34–46 | Approve design, three real meetings |
| W7 MCP | 3 | 8–12 | One check in a real client |
| W8 Insertion | 6 | 14–20 | Matrix on 3 OSes |
| W9 Issues as tests | 6 | 12–18 | — |
| W0 Release (last) | 3 | 6–10 | Secrets, install and update on each OS |
| **Total** | **~48 (51 with Parakeet)** | **~130–185 (~140–200)** | |

With three agents in parallel (Rust, UI, review), that is roughly 45–65 hours of wall-clock agent time across five phases. Calendar time is set by the owner gates: design approvals, hardware tests and, at the end, release secrets.

## 6. Decisions (owner, 2026-12-04)

| # | Question | Decision |
|---|---|---|
| 1 | In-field correction watcher (DIC-25) default | On for macOS once INS-05 lands, per-app off switch |
| 2 | "Remember voices" for other people (PPL-08) | Ask at the first naming |
| 3 | Enrol "Me" from dictation audio (PPL-06) | Yes, on by default, toggle to turn it off; embedding only |
| 4 | Keep dictation audio for testing (EVAL-04) | Yes, opt-in only |
| 5 | Model review of learned words (DIC-26) | Ollama or the user's subscription CLIs (Codex, Grok; Claude Code once a transport exists). No new API-key endpoint |
| 6 | Parakeet download (ASR-31) | Only after the user agrees in the app; agents may download it for the spike and bench |
| 7 | Dictations in MCP (MCP-01/02) | Shown as a choice during setup; the user decides |
| 8 | Release (W0) | Last, after the owner has perfected the flow for personal use |

## 7. Not in this plan

Calendar, cloud and API transcription, the ChatGPT transcription endpoint, voice cloning, screen-context names, file and YouTube transcription, usage insights, website-specific modes, muting music while dictating. Revisit after phase 3.
