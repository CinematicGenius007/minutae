// IPC contract: every command and event between the UI and the Rust backend.
// Command names are the Rust `#[tauri::command]` function names (snake_case); args are camelCase
// (Tauri converts). Outside Tauri (plain `vite dev`, screenshot tests) calls go to `mock.ts`.

import type {
  Answer, AppSettings, ApiProvider, CaptionLine, DayGroup, DiarizeModelInfo, Dictation, DictationStats,
  HudState, InputDevice, LevelFrame, MeetingDetail, Moment, ModelInfo, Permissions, PlatformInfo, Progress,
  ProviderStatus, RecordingState, SearchHit, SearchKind, ShortcutStatus, StorageUsage, UsageMonth, Uuid, WhisperModel, Route, TranscribeAgainOptions,
  AppMatcher, DictationApp, DictationAppRule, DictationShapeOptions, ShapeEdits, ShapePreset,
  Meeting, LegacyScan, ImportProgress, ImportFinished, UpdateStatus,
  ActionChangeResult, SavedActionItem, ActionItemInput, MeetingContents, MeetingDeletion, MeetingPart, MeetingWaveform,
  RecordingDiscard, RecordingDiscardInfo, WaveformRange, LexiconEntry, LexiconFilters, LexiconInput, LexiconState,
  DictationEditPreview, DictationEditResult,
} from "./types";
import { mockInvoke, mockListen } from "./mock";

export const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!inTauri) return mockInvoke<T>(cmd, args);
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export type Unlisten = () => void;
async function on<T>(event: string, cb: (payload: T) => void): Promise<Unlisten> {
  if (!inTauri) return mockListen<T>(event, cb);
  const { listen } = await import("@tauri-apps/api/event");
  return listen<T>(event, (e) => cb(e.payload));
}

export const api = {
  // app
  platform: () => call<PlatformInfo>("platform"),
  /** Which global shortcut backend is live and what the portal bound (Wayland). */
  shortcutStatus: () => call<ShortcutStatus>("shortcut_status"),
  /** Opens the desktop's own shortcut settings (portal ConfigureShortcuts). */
  configureShortcuts: () => call<void>("configure_shortcuts"),
  // Includes dictationModelIdleUnloadMinutes (0 keeps the speech model resident).
  // Includes mcpEnabled and mcpIncludeDictations; Connected apps UI follows in MCP-02.
  getSettings: () => call<AppSettings>("get_settings"),
  /** E.g. `{ echoCancellation: "off" }`; applies from the next transcription (and Retry). */
  updateSettings: (patch: Partial<AppSettings>) => call<AppSettings>("update_settings", { patch }),
  permissions: () => call<Permissions>("permissions"),
  requestPermission: (kind: keyof Permissions) => call<Permissions>("request_permission", { kind }),
  openSystemSettings: (kind: keyof Permissions) => call<void>("open_system_settings", { kind }),
  revealPath: (path: string) => call<void>("reveal_path", { path }),
  openPath: (path: string) => call<void>("open_path", { path }),
  copyText: (text: string) => call<void>("copy_text", { text }),
  /** Path → URL playable by <audio>. */
  audioUrl: async (path: string) => {
    // The browser mock hands out data: or blob: URLs as "paths"; real files only play inside Tauri.
    if (!inTauri) return /^(data|blob):/.test(path) ? path : "";
    const { convertFileSrc } = await import("@tauri-apps/api/core");
    return convertFileSrc(path);
  },
  onboardingDone: () => call<boolean>("onboarding_done"),
  finishOnboarding: () => call<void>("finish_onboarding"),
  /** Show the main window (at `route` if given) and close the menu-bar panel. */
  openMain: (route?: Route) => call<void>("open_main", { route: route ?? null }),
  quitApp: () => call<void>("quit_app"),

  // macOS menu-bar panel (window "tray")
  trayPanelHide: () => call<void>("tray_panel_hide"),
  /** The panel reports its content height in logical px; the window is resized to fit. */
  trayPanelResize: (height: number) => call<void>("tray_panel_resize", { height }),

  // meetings
  listMeetings: (limit = 200) => call<DayGroup[]>("list_meetings", { limit }),
  weekStats: () => call<{ recordedMs: number; openActions: number }>("week_stats"),
  /** Includes `echoCancel`, the echo-cancellation report of the last transcription. */
  getMeeting: (id: Uuid) => call<MeetingDetail>("get_meeting", { id }),
  renameMeeting: (id: Uuid, title: string) => call<void>("rename_meeting", { id, title }),
  deleteMeeting: (id: Uuid) => call<void>("delete_meeting", { id }),
  retryMeeting: (id: Uuid) => call<void>("retry_meeting", { id }),
  setActionDone: (id: Uuid, done: boolean) => call<ActionChangeResult>("set_action_done", { id, done }),
  renameSpeaker: (speakerId: Uuid, name: string) => call<void>("rename_speaker", { speakerId, name }),
  summaryMarkdown: (id: Uuid) => call<string>("summary_markdown", { id }),

  // meeting tape and content management
  meetingWaveformLevels: (id: Uuid, buckets: number, range?: WaveformRange) =>
    call<MeetingWaveform>("meeting_waveform_levels", { id, buckets, range: range ?? null }),
  /** Checklist changes (and `setActionDone`) report when the Markdown file was left unchanged. */
  addActionItem: (id: Uuid, item: ActionItemInput) => call<SavedActionItem>("add_action_item", { id, item }),
  editActionItem: (id: Uuid, itemId: Uuid, item: ActionItemInput) => call<SavedActionItem>("edit_action_item", { id, itemId, item }),
  deleteActionItem: (id: Uuid, itemId: Uuid) => call<ActionChangeResult>("delete_action_item", { id, itemId }),
  summarizeAgain: (id: Uuid) => call<void>("summarize_again", { id }),
  transcribeAgain: (id: Uuid, options: TranscribeAgainOptions) => call<void>("transcribe_again", { id, options }),
  /** Includes a notice when no Markdown export was found in known folders. */
  meetingContents: (id: Uuid) => call<MeetingContents>("meeting_contents", { id }),
  /** markdownNotice describes an absent export when Markdown was selected for deletion. */
  deleteMeetingParts: (id: Uuid, parts: MeetingPart[]) => call<MeetingDeletion>("delete_meeting_parts", { id, parts }),
  recordingDiscardInfo: (id: Uuid) => call<RecordingDiscardInfo>("recording_discard_info", { id }),
  discardRecording: (id: Uuid) => call<RecordingDiscard>("discard_recording", { id }),

  // recording
  recordingState: () => call<RecordingState>("recording_state"),
  startRecording: (opts: { title?: string; sourceApp?: string } = {}) => call<Meeting>("start_recording", opts),
  stopRecording: () => call<Uuid>("stop_recording"),
  pauseRecording: () => call<void>("pause_recording"),
  resumeRecording: () => call<void>("resume_recording"),
  markMoment: (label?: string) => call<Moment>("mark_moment", { label: label ?? null }),
  acceptCallPrompt: () => call<Meeting>("accept_call_prompt"),
  dismissCallPrompt: (always?: boolean) => call<void>("dismiss_call_prompt", { always: always ?? false }),
  listInputDevices: () => call<InputDevice[]>("list_input_devices"),

  // dictation
  /** HUD visibility and pointer interaction are separate capabilities. */
  listLexicon: (filters: LexiconFilters = {}) => call<LexiconEntry[]>("list_lexicon", { filters }),
  upsertLexiconEntry: (entry: LexiconInput) => call<LexiconEntry>("upsert_lexicon_entry", { entry }),
  setLexiconState: (id: Uuid, entryState: LexiconState) => call<LexiconEntry>("set_lexicon_state", { id, entryState }),
  deleteLexiconEntry: (id: Uuid) => call<void>("delete_lexicon_entry", { id }),
  dictationShapeOptions: () => call<DictationShapeOptions>("dictation_shape_options"),
  listDictationAppRules: () => call<DictationAppRule[]>("list_dictation_app_rules"),
  saveDictationAppRule: (rule: DictationAppRule) => call<AppSettings>("save_dictation_app_rule", { rule }),
  removeDictationAppRule: (matcher: AppMatcher) => call<AppSettings>("remove_dictation_app_rule", { matcher }),
  /** Verbatim and Code & commit ignore capitalization and final-period edits. */
  setDictationShapeEdits: (preset: ShapePreset, edits: ShapeEdits | null) =>
    call<AppSettings>("set_dictation_shape_edits", { preset, edits }),
  listDictationApps: () => call<DictationApp[]>("list_dictation_apps"),
  previewDictationShape: (sample: string, preset: ShapePreset, edits: ShapeEdits | null = null) =>
    call<string>("preview_dictation_shape", { sample, preset, edits }),
  getDictationHud: () => call<HudState>("get_dictation_hud"),
  switchDictationShape: (preset: ShapePreset) => call<void>("switch_dictation_shape", { preset }),
  setDictationHudInteraction: (hovered: boolean, focused: boolean) =>
    call<void>("set_dictation_hud_interaction", { hovered, focused }),
  /** Hide a result or error, or cancel an active dictation. */
  dismissDictationHud: () => call<void>("dismiss_dictation_hud"),
  /** Stop listening and type the text (the pill's ✓). No-op unless listening. */
  finishDictation: () => call<void>("finish_dictation"),
  dismissDictationError: () => call<void>("dismiss_dictation_error"),
  /** Requires a visible Inserted result with undoAvailable and a matching result ID. */
  undoDictationInsert: (resultId: Uuid) => call<void>("undo_dictation_insert", { resultId }),
  fixDictationError: () => call<void>("fix_dictation_error"),
  listDictations: (limit = 100) => call<Dictation[]>("list_dictations", { limit }),
  dictationStats: () => call<DictationStats>("dictation_stats"),
  deleteAllDictations: () => call<void>("delete_all_dictations"),
  deleteDictation: (id: Uuid) => call<void>("delete_dictation", { id }),
  previewDictationEdit: (id: Uuid, text: string) => call<DictationEditPreview>("preview_dictation_edit", { id, text }),
  saveDictationEdit: (id: Uuid, text: string) => call<DictationEditResult>("save_dictation_edit", { id, text }),

  // library
  search: (query: string, kind: SearchKind = "all") => call<SearchHit[]>("search", { query, kind }),
  ask: (question: string) => call<Answer>("ask", { question }),

  // models
  listModels: () => call<ModelInfo[]>("list_models"),
  downloadModel: (model: WhisperModel) => call<void>("download_model", { model }),
  cancelModelDownload: (model: WhisperModel) => call<void>("cancel_model_download", { model }),
  deleteModel: (model: WhisperModel) => call<void>("delete_model", { model }),
  diarizeModel: () => call<DiarizeModelInfo>("diarize_model"),
  downloadDiarizeModel: () => call<void>("download_diarize_model"),

  // providers
  providerStatuses: () => call<ProviderStatus[]>("provider_statuses"),
  setApiKey: (provider: ApiProvider, key: string) => call<void>("set_api_key", { provider, key }),
  clearApiKey: (provider: ApiProvider) => call<void>("clear_api_key", { provider }),
  /** Masked hint like "AIza••••3kQ", or null when no key. */
  apiKeyHint: (provider: ApiProvider) => call<string | null>("api_key_hint", { provider }),

  // usage + storage
  usageMonth: (year: number, month: number) => call<UsageMonth>("usage_month", { year, month }),
  storageUsage: () => call<StorageUsage>("storage_usage"),
  pickFolder: () => call<string | null>("pick_folder"),
  exportAll: () => call<string | null>("export_all"),
  /** A cleanup error can be reported after the library and settings have been erased. */
  eraseAll: () => call<void>("erase_all"),

  // import from older Minutae apps (MIG-10)
  /** Older databases found at their default paths, with counts. Reads only. */
  importLegacyScan: () => call<LegacyScan>("import_legacy_scan"),
  /** Starts the import and returns at once; follow `events.importProgress` / `events.importFinished`. */
  importLegacyRun: () => call<void>("import_legacy_run"),
  // updates
  updateStatus: () => call<UpdateStatus>("update_status"),
  /** Starts a check; returns "checking" at once. The result arrives on `events.updateStatus`. */
  checkForUpdates: () => call<UpdateStatus>("check_for_updates"),
  /** Downloads + installs the found update, then the app restarts. Rejects while recording. */
  installUpdate: () => call<UpdateStatus>("install_update"),
};

/** Backend → UI events. Event names are the strings below. */
export const events = {
  recordingState: (cb: (s: RecordingState) => void) => on("recording://state", cb),
  /** ~30 Hz while recording. */
  levels: (cb: (f: LevelFrame) => void) => on("recording://levels", cb),
  caption: (cb: (c: CaptionLine) => void) => on("recording://caption", cb),
  progress: (cb: (p: Progress) => void) => on("job://progress", cb),
  /** Any meeting row changed (status, title, summary...). Refetch list/detail. */
  meetingsChanged: (cb: (p: { meetingId: Uuid | null }) => void) => on("meetings://changed", cb),
  dictationsChanged: (cb: () => void) => on("dictations://changed", cb),
  callDetected: (cb: (p: { app: string | null }) => void) => on("call://detected", cb),
  callEnded: (cb: () => void) => on("call://ended", cb),
  hud: (cb: (s: HudState) => void) => on("dictation://hud", cb),
  modelProgress: (cb: (p: { model: WhisperModel | "diarize"; fraction: number; done: boolean; error: string | null }) => void) =>
    on("model://progress", cb),
  settingsChanged: (cb: (s: AppSettings) => void) => on("settings://changed", cb),
  /** Portal bound, failed, or learned that key releases never arrive. */
  shortcutsChanged: (cb: (s: ShortcutStatus) => void) => on("shortcuts://changed", cb),
  /** Tray / menu / shortcut asks the main window to navigate. */
  navigate: (cb: (p: { route: Route }) => void) => on("nav://goto", cb),
  importProgress: (cb: (p: ImportProgress) => void) => on("import://progress", cb),
  /** One per `importLegacyRun`. Meetings/dictations changed events follow. */
  importFinished: (cb: (p: ImportFinished) => void) => on("import://finished", cb),
  /** Updater phase / progress changed. */
  updateStatus: (cb: (s: UpdateStatus) => void) => on("update://status", cb),
  /** macOS menu-bar panel was just opened: refresh its data. */
  trayShown: (cb: () => void) => on("tray://shown", cb),
};
