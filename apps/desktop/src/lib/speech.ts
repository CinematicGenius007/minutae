// Speech-to-text choices shared by Settings → Transcription and "Transcribe again".
import type { SelectEntry } from "@minutae/ui";
import type { WhisperModel } from "./types";

export const MODEL_COPY: Record<WhisperModel, { name: string; desc: string }> = {
  tiny: { name: "Tiny", desc: "Fastest. Fine for short, clear calls." },
  base: { name: "Base", desc: "Good balance for most laptops." },
  small: { name: "Small", desc: "Recommended. Handles accents and crosstalk well." },
  medium: { name: "Medium", desc: "Most accurate. Needs 16 GB memory." },
};

/** The computer's language, named in its own locale ("English"). Unset `language` follows it. */
function systemLanguageName(): string | null {
  const code = navigator.language?.split("-")[0];
  if (!code) return null;
  try {
    return new Intl.DisplayNames([navigator.language], { type: "language" }).of(code) ?? null;
  } catch {
    return null;
  }
}

/** Select value for `language: null` (the computer's language). */
export const SYSTEM_LANGUAGE = "system";
export const SYSTEM_LANGUAGE_NAME = systemLanguageName();
export const SYSTEM_LANGUAGE_LABEL = SYSTEM_LANGUAGE_NAME
  ? `Same as this computer (${SYSTEM_LANGUAGE_NAME})`
  : "Same as this computer";

export const FIXED_LANGUAGES: { value: string; label: string }[] = [
  { value: "en", label: "English" },
  { value: "es", label: "Spanish" },
  { value: "fr", label: "French" },
  { value: "de", label: "German" },
  { value: "it", label: "Italian" },
  { value: "pt", label: "Portuguese" },
  { value: "nl", label: "Dutch" },
  { value: "hi", label: "Hindi" },
  { value: "ja", label: "Japanese" },
  { value: "ko", label: "Korean" },
  { value: "zh", label: "Chinese" },
];

/** Settings → Transcription → Language. */
export const LANGUAGE_OPTIONS: SelectEntry[] = [
  { value: SYSTEM_LANGUAGE, label: SYSTEM_LANGUAGE_LABEL },
  { value: "auto", label: "Detect for each recording" },
  "separator",
  ...FIXED_LANGUAGES,
];

/** How Settings' `language` reads in a sentence ("English", "detected per recording"). */
export function languageName(language: string | null): string {
  if (language === null) return SYSTEM_LANGUAGE_NAME ?? "this computer's language";
  if (language === "auto") return "detected";
  return FIXED_LANGUAGES.find((l) => l.value === language)?.label ?? language;
}
