// "Transcribe again…" from the detail toolbar: rerun speech-to-text with other choices.
// Every choice starts at "As in Settings", so confirming without changes reruns the defaults.
import { Checkbox, ConfirmDialog, Select, type SelectEntry } from "@minutae/ui";
import { useEffect, useId, useState } from "react";
import { useSettings } from "../../hooks";
import { api } from "../../lib/api";
import { FIXED_LANGUAGES, MODEL_COPY, languageName } from "../../lib/speech";
import type { ModelInfo, TranscribeAgainOptions, WhisperModel } from "../../lib/types";
import s from "./Detail.module.css";

const SETTINGS = "settings";

export interface TranscribeAgainDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Whether the meeting has a summary to keep when the box is cleared. */
  hasSummary: boolean;
  onConfirm: (options: TranscribeAgainOptions) => void;
  /** Where focus goes on close (the menu item that opened it is gone by then). */
  onCloseAutoFocus?: (event: Event) => void;
}

export function TranscribeAgainDialog({ open, onOpenChange, hasSummary, onConfirm, onCloseAutoFocus }: TranscribeAgainDialogProps) {
  const { settings } = useSettings();
  const [models, setModels] = useState<ModelInfo[] | null>(null);
  const [language, setLanguage] = useState(SETTINGS);
  const [model, setModel] = useState(SETTINGS);
  const [summarize, setSummarize] = useState(true);
  const langId = useId();
  const modelId = useId();

  useEffect(() => {
    if (!open) return;
    setLanguage(SETTINGS);
    setModel(SETTINGS);
    setSummarize(true);
    api.listModels().then(setModels, () => setModels([]));
  }, [open]);

  const settingsLanguage = settings?.language ?? null;
  const languageOptions: SelectEntry[] = [
    {
      value: SETTINGS,
      label: settingsLanguage === "auto" ? "As in Settings (detect from speech)" : `As in Settings (${languageName(settingsLanguage)})`,
    },
    { value: "auto", label: "Detect from speech" },
    "separator",
    ...FIXED_LANGUAGES,
  ];

  const settingsModel = settings?.whisperModel ?? null;
  const ready = (models ?? []).filter((m) => m.state === "ready" && m.model !== settingsModel);
  const modelOptions: SelectEntry[] = [
    { value: SETTINGS, label: settingsModel ? `As in Settings (${MODEL_COPY[settingsModel].name})` : "As in Settings" },
    ...(ready.length ? (["separator"] as const) : []),
    ...ready.map((m) => ({ value: m.model, label: MODEL_COPY[m.model].name })),
  ];

  return (
    <ConfirmDialog
      open={open}
      onOpenChange={onOpenChange}
      onCloseAutoFocus={onCloseAutoFocus}
      title="Transcribe this meeting again?"
      description="The transcript and speaker names are replaced. Changes you made to them are lost."
      confirmLabel="Transcribe again"
      destructive={false}
      onConfirm={() =>
        onConfirm({
          language: language === SETTINGS ? null : language,
          model: model === SETTINGS ? null : (model as WhisperModel),
          summarize,
        })
      }
    >
      <div className={s.dialogField}>
        <span id={langId} className={s.dialogLabel}>
          Language
        </span>
        <Select aria-labelledby={langId} options={languageOptions} value={language} onValueChange={setLanguage} fullWidth />
      </div>
      <div className={s.dialogField}>
        <span id={modelId} className={s.dialogLabel}>
          Speech model
        </span>
        <Select aria-labelledby={modelId} options={modelOptions} value={model} onValueChange={setModel} fullWidth />
      </div>
      <Checkbox
        checked={summarize}
        onCheckedChange={(v) => setSummarize(v === true)}
        label={hasSummary ? "Write the summary again" : "Write a summary"}
      />
    </ConfirmDialog>
  );
}
