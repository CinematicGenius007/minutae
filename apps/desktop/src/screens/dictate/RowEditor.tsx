import { Button, Textarea, usePlatform } from "@minutae/ui";
import { Check } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { errorText, useDebounced } from "../../hooks";
import { api } from "../../lib/api";
import type { Dictation, DictationEditResult, LearnedLabel } from "../../lib/types";
import s from "./dictate.module.css";

/** How long typing pauses before the "Saving teaches it …" preview asks the backend. */
const PREVIEW_MS = 250;

interface RowEditorProps {
  dictation: Dictation;
  onCancel: () => void;
  onSaved: (result: DictationEditResult) => void;
}

/**
 * Inline editor for one history row. The text is the user's; the backend only previews and
 * saves it, so the preview never writes into the textarea and the caret stays where it is.
 */
export function RowEditor({ dictation, onCancel, onSaved }: RowEditorProps) {
  const platform = usePlatform();
  const [draft, setDraft] = useState(dictation.text);
  const [teaches, setTeaches] = useState<LearnedLabel[]>([]);
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const area = useRef<HTMLTextAreaElement>(null);

  const text = draft.trim();
  const empty = text === "";
  const unchanged = text === dictation.text;
  const settled = useDebounced(text, PREVIEW_MS);

  // Open with the caret at the end, ready to type.
  useEffect(() => {
    const el = area.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, []);

  useEffect(() => {
    if (settled === "" || settled === dictation.text) {
      setTeaches([]);
      return;
    }
    let live = true;
    api
      .previewDictationEdit(dictation.id, settled)
      .then((preview) => live && setTeaches(preview.teaches))
      .catch(() => live && setTeaches([]));
    return () => {
      live = false;
    };
  }, [settled, dictation.id, dictation.text]);

  const save = async () => {
    if (saving || empty || unchanged) return;
    setSaving(true);
    setFailure(null);
    try {
      onSaved(await api.saveDictationEdit(dictation.id, text));
    } catch (e) {
      setFailure(errorText(e));
      setSaving(false);
    }
  };

  const hint = platform === "mac" ? "⌘↵ save · esc" : "Ctrl+↵ save · esc";

  return (
    <div className={s.editor}>
      <Textarea
        ref={area}
        aria-label="Edit dictation"
        value={draft}
        error={empty ? "A dictation can't be empty. Delete it instead." : undefined}
        readOnly={saving}
        onChange={(e) => {
          setDraft(e.currentTarget.value);
          setFailure(null);
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onCancel();
          } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
            e.preventDefault();
            void save();
          }
        }}
      />
      <div className={s.editFoot}>
        <p className={s.editStatus} role="status" aria-live="polite">
          {failure ? (
            <span className={s.editFailure}>Couldn't save it. {failure}</span>
          ) : teaches.length > 0 ? (
            <>
              <Check size={14} strokeWidth={2.2} aria-hidden className={s.editCheck} />
              <span>
                Saving teaches it <span className={s.pair}>{teaches.map((t) => t.label).join(", ")}</span>
              </span>
            </>
          ) : null}
        </p>
        <div className={s.editControls}>
          <span className={s.editHint} aria-hidden>
            {hint}
          </span>
          <Button variant="secondary" onClick={onCancel} disabled={saving}>
            Cancel
          </Button>
          <Button onClick={() => void save()} disabled={empty || unchanged} loading={saving}>
            Save
          </Button>
        </div>
      </div>
    </div>
  );
}
