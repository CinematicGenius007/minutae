// IPC contract: types shared by the Tauri backend (Rust, serde camelCase) and the UI.
// Source of truth for phase 2. Rust DTOs in apps/desktop/src-tauri/src/dto.rs must serialize to exactly these shapes.
// Times are ISO-8601 strings; durations/offsets are milliseconds.

export type Uuid = string;
export type Os = "macos" | "windows" | "linux";

export type MeetingStatus = "recording" | "processing" | "done" | "failed";
export type Track = "mic" | "system";
export type Stage = "transcribing" | "diarizing" | "summarizing" | "indexing" | "downloadingModel";

export type FailureKind =
  | "notInstalled" | "notLoggedIn" | "rateLimited" | "timeout" | "cancelled" | "invalidOutput"
  | "modelRejected" | "unavailable" | "noProviderReady" | "permissionDenied" | "modelMissing" | "io" | "internal";

export interface Failure { kind: FailureKind; message: string; fix: string | null }

export interface Progress { meetingId: Uuid | null; stage: Stage; fraction: number; etaSeconds: number | null }

export interface Meeting {
  id: Uuid; title: string; startedAt: string; endedAt: string | null;
  status: MeetingStatus; sourceApp: string | null; failure: Failure | null;
}

export interface MeetingListItem {
  id: Uuid; title: string; startedAt: string; durationMs: number | null; status: MeetingStatus;
  /** One-line summary, or a status line while processing. */
  takeaway: string | null;
  people: string[];
  openActions: number; totalActions: number;
  progress: Progress | null; failure: Failure | null;
}

/** "Today", "Yesterday", "Earlier this week", "Last week", "November 2026"... computed by backend. */
export interface DayGroup { label: string; items: MeetingListItem[] }

export interface WeekStats { recordedMs: number; openActions: number }

export interface Speaker { id: Uuid; meetingId: Uuid; label: string; displayName: string | null; track: Track }
export interface Segment { startMs: number; endMs: number; text: string; track: Track; speakerId: Uuid | null }
export interface ActionItem { id: Uuid; text: string; owner: string | null; due: string | null; done: boolean; sourceMs: number | null }
export interface Moment { meetingId: Uuid; atMs: number; label: string }

export interface Summary {
  overview: string; points: string[]; decisions: string[]; takeaway: string;
  markdown: string; markdownPath: string | null; provider: string; model: string;
}

export interface MeetingDetail {
  meeting: Meeting;
  durationMs: number | null;
  speakers: Speaker[];
  segments: Segment[];
  summary: Summary | null;
  actionItems: ActionItem[];
  moments: Moment[];
  /** Absolute file paths; play through `audioUrl()` (convertFileSrc). */
  audio: { mic: string | null; system: string | null } | null;
  progress: Progress | null;
  /** What echo cancellation did before transcription; null for meetings transcribed before it existed. */
  echoCancel: EchoCancelReport | null;
}

// Meeting tape and content management.
export interface WaveformRange { startMs: number; endMs: number }
export type TrackWaveform =
  | { state: "ready"; levels: number[] }
  | { state: "missing" }
  | { state: "deleted" }
  | { state: "unreadable"; reason: string };
export interface MeetingWaveform { range: WaveformRange; mic: TrackWaveform; system: TrackWaveform }
export interface ActionItemInput { text: string; owner?: string | null; due?: string | null; sourceMs?: number | null }
/** The change is saved. `markdownNotice` says why an existing Markdown file was left unchanged. */
export interface ActionChangeResult { markdownNotice: string | null }
export interface SavedActionItem extends ActionChangeResult { item: ActionItem }

export type MeetingPart = "audio" | "transcript" | "summary" | "markdown";
export interface MeetingPartInfo {
  part: MeetingPart; present: boolean; bytes: number | null; blockedReason: string | null;
}
export interface MeetingContents {
  parts: MeetingPartInfo[];
  durationMs: number | null; trackCount: number; lineCount: number; speakerCount: number;
  transcriptExcerpt: string | null; decisionCount: number; actionCount: number; markCount: number;
  summaryExcerpt: string | null; markdownPath: string | null; markdownNotice: string | null;
}
export interface MeetingPartFailure { part: MeetingPart; reason: string }
export interface MeetingDeletion {
  deleted: MeetingPart[]; failures: MeetingPartFailure[]; meetingRemoved: boolean; remaining: MeetingContents | null;
  markdownNotice: string | null;
}
export interface RecordingDiscardInfo {
  meetingId: Uuid; durationMs: number; audioBytes: number; liveLineCount: number; markCount: number; trackCount: number;
}
export interface RecordingDiscard { meetingId: Uuid; cleanupError: string | null }

/** Why the mic track was transcribed without echo cancellation. */
export type EchoSkip = "off" | "noSystemTrack" | "systemSilent" | "noEcho" | "ineffective";
export interface EchoCancelReport {
  /** True when transcription used the cleaned mic track (`mic.clean.wav`). */
  ran: boolean;
  skipped: EchoSkip | null;
  /** How much quieter the speaker echo got, dB. */
  erleDb: number | null;
  delayMs: number | null;
  driftPpm: number | null;
  elapsedMs: number;
}

export type RecordingPhase = "idle" | "recording" | "paused" | "stopping";
/** Live captions for this recording: on, turned off in Settings, or no Whisper model downloaded. */
export type CaptionStatus = "on" | "off" | "noModel";
export interface RecordingState {
  phase: RecordingPhase; meetingId: Uuid | null; title: string | null; sourceApp: string | null;
  elapsedMs: number; systemAudio: "on" | "off" | "unavailable"; systemAudioError: string | null;
  captions: CaptionStatus;
  /** While system audio is on: only the call app ("app") or everything the computer plays ("all"). */
  systemAudioScope: "app" | "all" | null;
}
export interface LevelFrame { elapsedMs: number; mic: number; system: number }
/**
 * `recording://caption`: one live caption line (best effort; the full transcript comes after stop).
 * A later line with the same `id` replaces it (partial → final). A final line with empty `text`
 * removes it. `speaker` is "You" (mic) or "Them" (system audio). `atMs`/`endMs` are on the
 * recording timeline (pauses excluded).
 */
export interface CaptionLine {
  id: number; meetingId: Uuid; track: Track; speaker: string;
  atMs: number; endMs: number; text: string; final: boolean;
}

export type ShapePreset = "tidy" | "verbatim" | "chatMessage" | "email" | "notesAndLists" | "codeAndCommit";
export type Capitals = "sentence" | "asSaid" | "relaxed";
export type LineBreaks = "singleLine" | "preserve" | "spoken" | "email" | "notesAndLists";
export interface Shape {
  preset: ShapePreset; capitals: Capitals; dropFinalPeriod: boolean; tidy: boolean;
  spokenPunctuation: boolean; lineBreaks: LineBreaks; rewriteWithLocalModel: boolean;
}
/** Applies to prose presets. Verbatim and Code & commit ignore these edits. */
export interface ShapeEdits { capitals?: Capitals | null; dropFinalPeriod?: boolean | null }
export interface AppIdentity {
  macosBundleId: string | null; windowsExecutable: string | null; x11WindowClass: string | null; displayName: string | null;
}
export interface AppMatcher {
  kind: "macosBundleId" | "windowsExecutable" | "x11WindowClass" | "displayName";
  value: string;
}
export interface DictationAppRule { app: AppMatcher; displayName: string; preset: ShapePreset }
export interface DictationApp { app: AppMatcher; displayName: string; suggestedPreset: ShapePreset | null }
export interface DictationCapabilities {
  /** A passive HUD is available even when pointer controls are disabled. */
  hudVisible: boolean;
  /** The HUD window can take clicks without stealing focus (macOS only). It still passes
   * clicks through except while the current state shows a control (today: error). */
  hudInteractive: boolean;
  localRewriteAvailable: boolean;
  cloudRewrite: "planned";
}
export interface DictationShapeOptions {
  /** Factory values. Use these to display Reset shape before saving. */
  presets: Shape[];
  /** Ordered by Option/Alt plus digit, starting at 1. */
  quickPresets: ShapePreset[];
  defaultShape: Shape;
  capabilities: DictationCapabilities;
}

export interface Dictation {
  id: Uuid; createdAt: string; text: string; rawText: string; targetApp: string | null;
  wordCount: number; durationMs: number; inserted: boolean;
  appIdentity: AppIdentity | null; shape: Shape | null;
  /** The text before the first history edit. Null until the dictation is edited. */
  originalText: string | null;
  editedAt: string | null;
  /** Labels of what the edits taught the lexicon, such as "post hog → PostHog" or "Minutae". */
  taught: string[];
}
/** One thing a history edit would teach: a spelling or a heard → written pair. */
export interface LearnedLabel { kind: LexiconKind; label: string }
export interface DictationEditPreview { teaches: LearnedLabel[] }
export interface DictationEditResult {
  dictation: Dictation;
  /** Lexicon entries this edit created or advanced. */
  learned: LexiconEntry[];
  /** Learned entries this edit muted because the user changed a fix back. */
  dropped: LexiconEntry[];
}
export interface DictationStats { wordsThisWeek: number; minutesSaved: number }

export type HudFixAction = "microphoneSettings" | "transcriptionSettings" | "retry" | "dictationSettings";
export type CopyReason = "accessibilityNotTrusted" | "noTextField" | "wayland" | "secureInput"
  | "pasteFailed" | "focusChanged" | "multilineTerminal";

/** A listening HUD reports only shortcut presets available with the current modifiers. */
export type HudState =
  | { state: "idle" }
  | { state: "listening"; level: number; handsFree: boolean; app: string | null; shape: ShapePreset; shortcutPresets: ShapePreset[] }
  | { state: "processing" }
  | { state: "inserted"; words: number; undoAvailable: boolean; resultId: Uuid | null }
  | { state: "copied"; words: number; reason: string; reasonCode: CopyReason }
  | { state: "error"; message: string; fixAction: HudFixAction };

export type SearchKind = "all" | "meetings" | "dictations" | "actionItems";
export interface SearchHit {
  kind: "meeting" | "dictation" | "actionItem" | "summary";
  meetingId: Uuid | null; dictationId: Uuid | null;
  title: string; snippet: string; highlights: [number, number][]; atMs: number | null; date: string;
}
export interface Answer { text: string; sources: SearchHit[]; provider: string }

export type Appearance = "system" | "light" | "dark";
export type WhisperModel = "tiny" | "base" | "small" | "medium";

/** Choices for `transcribe_again`. `null` follows Settings. */
export interface TranscribeAgainOptions {
  /** `null`: Settings' language; "auto": detect from speech; else an ISO 639-1 code. */
  language: string | null;
  /** `null`: Settings' model. Must be downloaded. */
  model: WhisperModel | null;
  /** `false` keeps the current summary and export. */
  summarize: boolean;
}
export type Transport = "codexCli" | "grokCli" | "ollama" | "api";
/** "auto": clean the mic track when the speakers can be heard in it (skipped with headphones). */
export type EchoCancelMode = "auto" | "off";

export type LexiconKind = "spelling" | "replacement";
export type LexiconSource = "user" | "learned" | "people";
export type LexiconState = "pending" | "active" | "muted";
/** Why an entry is muted: unused for 90 days, changed back by the user, or turned off. */
export type MutedReason = "unused" | "reverted" | "user";
export interface LexiconFilters {
  kind?: LexiconKind;
  source?: LexiconSource;
  state?: LexiconState;
  appScope?: string | null;
}
export interface LexiconInput {
  phrase: string;
  kind: LexiconKind;
  heard: string | null;
  source: LexiconSource;
  state: LexiconState;
  evidenceCount?: number;
  appScope: string | null;
}
export interface LexiconEntry extends LexiconInput {
  id: Uuid;
  evidenceCount: number;
  hits: number;
  lastUsedAt: string | null;
  createdAt: string;
  /** The latest edit that taught a learned entry. */
  lastSeenAt: string | null;
  stateChangedAt: string | null;
  mutedReason: MutedReason | null;
}

export interface AppSettings {
  mcpEnabled: boolean; mcpIncludeDictations: boolean;
  appearance: Appearance; launchAtLogin: boolean; autoDetectMeetings: boolean; promptDelaySeconds: number;
  stopWhenCallEnds: boolean; includeSystemAudio: boolean; microphone: string | null; recordShortcut: string;
  transcribeWhere: "local" | "cloud"; whisperModel: WhisperModel; language: string | null; labelSpeakers: boolean;
  /** Live captions while recording (only when a Whisper model is downloaded). */
  liveCaptions: boolean;
  echoCancellation: EchoCancelMode;
  transportOrder: Transport[]; apiFallbackEnabled: boolean; summaryLength: "brief" | "detailed";
  summariesPath: string | null; codexModel: string | null; ollamaModel: string;
  dictationHotkey: string; dictationMode: "hold" | "toggle"; tidyDictation: boolean; keepDictationAudio: boolean;
  dictationDefaultShape: ShapePreset | null; dictationShapeEdits: Partial<Record<ShapePreset, ShapeEdits>>;
  dictationAppRules: DictationAppRule[]; dictationStartSound: boolean;
  dictationModelIdleUnloadMinutes: number;
  dictationRetentionDays: number | null; deleteAudioAfterDays: number | null; recordingsPath: string | null;
}

export interface InputDevice { id: string; name: string; isDefault: boolean }

export type PermissionState = "granted" | "denied" | "notDetermined" | "notRequired" | "unsupported";
export interface Permissions { microphone: PermissionState; systemAudio: PermissionState; accessibility: PermissionState }

export interface PlatformInfo { os: Os; sessionKind: "x11" | "wayland" | null; appVersion: string }

/** native: keys from settings (macOS, Windows, X11). portal: the desktop owns the keys (Wayland).
 *  unavailable: Wayland without a GlobalShortcuts portal; use `minutae --toggle-dictation`. */
export type ShortcutBackend = "native" | "portal" | "unavailable";
export interface ShortcutStatus {
  backend: ShortcutBackend;
  /** Portal only: the trigger the desktop assigned, as it describes it. */
  dictateTrigger: string | null;
  recordTrigger: string | null;
  /** The portal can open its own shortcut settings (`configure_shortcuts`). */
  canConfigure: boolean;
  /** false: the desktop never reports key releases, so hold-to-talk works as press-to-toggle. null: not known yet. */
  holdSupported: boolean | null;
  /** Why the portal is unavailable or binding failed. */
  detail: string | null;
  cancelDetail: string | null;
}
/** "disabled": update checks are off (MINUTAE_UPDATE_CHECK=off). */
export type UpdatePhase = "disabled" | "idle" | "checking" | "upToDate" | "available" | "installing" | "error";
export interface UpdateStatus {
  phase: UpdatePhase; currentVersion: string;
  /** Newer version on offer (available / installing). */
  version: string | null; notes: string | null;
  /** 0..1 download progress while installing; null when the size is unknown. */
  fraction: number | null;
  /** One sentence when phase is "error". */
  error: string | null;
  /** How this copy was installed: release download / install.sh, Scoop, or a source build. */
  channel: InstallChannel;
  /** The app installs the update itself ("Install and restart"). */
  canInstall: boolean;
  /** When it can't: the command that updates this copy, e.g. "scoop update minutae". null = download from GitHub. */
  updateCommand: string | null;
}
export type InstallChannel = "direct" | "scoop" | "source";

export type ModelState = "missing" | "downloading" | "ready";
export interface ModelInfo { model: WhisperModel; sizeBytes: number; state: ModelState; fraction: number | null }
export interface DiarizeModelInfo { state: ModelState; fraction: number | null; sizeBytes: number }

export type Availability = "ready" | "notInstalled" | "notLoggedIn" | "unavailable";
export interface ProviderStatus { transport: Transport; name: string; availability: Availability; detail: string | null; model: string | null }
export type ApiProvider = "anthropic" | "openai" | "gemini" | "grok";

export interface UsageByProvider { provider: string; calls: number; tokens: number; costUsd: number }
export interface UsageMonth {
  year: number; month: number; totalUsd: number; summaries: number; tokens: number;
  /** 0..1 share of calls that ran on-device (free). */
  freeShare: number; byProvider: UsageByProvider[]; byDay: { day: number; costUsd: number }[];
}

export interface StorageUsage { recordingsBytes: number; modelsBytes: number; indexBytes: number; dataDir: string }

/** An older Minutae database: the Swift Mac app or the Tauri v1 app (MIG-10). */
export type LegacySourceKind = "swift" | "tauriV1";
export interface LegacySource {
  kind: LegacySourceKind; name: string; path: string;
  meetings: number; dictations: number;
  /** Meetings and dictations from this source already imported. */
  alreadyImported: number;
  /** Audio a run would copy into the recordings folder. */
  audioBytes: number;
  /** Plain sentence when the database can't be read. */
  error: string | null;
}
export interface LegacyScan {
  sources: LegacySource[];
  /** An import started earlier is still running (progress events will follow). */
  running: boolean;
}
export interface ImportProgress { source: LegacySourceKind; done: number; total: number; title: string | null }
export interface ImportIssue {
  source: LegacySourceKind;
  /** Empty when the whole source failed. */
  legacyId: string; title: string | null; reason: string;
  /** false: imported anyway (e.g. without its audio). */
  failed: boolean;
}
export interface ImportResult {
  imported: number; dictations: number; skipped: number; failed: number; copiedBytes: number; issues: ImportIssue[];
}
export interface ImportFinished { result: ImportResult | null; error: string | null }

export type Route =
  | "/" | "/live" | "/dictate" | "/library" | "/onboarding" | "/gallery"
  | `/meetings/${string}` | `/settings/${SettingsSection}` | `/settings/dictation/vocabulary`;
export type SettingsSection = "general" | "transcription" | "summaries" | "dictation" | "storage" | "usage";
