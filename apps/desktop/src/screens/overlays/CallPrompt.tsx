// Call-detected prompt window (label "prompt"). A non-activating panel: it never takes keyboard
// focus from the call app, so it has no key bindings or keycap hints; it is used with the pointer.
// If accepting fails the backend posts a notification, so the prompt just hides.
import { Button, Checkbox, localPhrase, usePlatform } from "@minutae/ui";
import { Mic } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, events } from "../../lib/api";
import s from "./overlays.module.css";
import { useIsland } from "./useIsland";
import { useTransparentWindow } from "./useTransparentWindow";

export default function CallPromptWindow() {
  useTransparentWindow();
  const island = useIsland();
  const platform = usePlatform();
  // Island: every call grows a fresh island out of the notch.
  const [shownFor, setShownFor] = useState(0);
  const [app, setApp] = useState<string | null>(null);
  const [visible, setVisible] = useState(true);
  const [always, setAlways] = useState(false);
  const [busy, setBusy] = useState<"record" | "dismiss" | null>(null);
  const busyRef = useRef(busy);
  busyRef.current = busy;

  useEffect(() => {
    const offs: (() => void)[] = [];
    let dead = false;
    const keep = (u: () => void) => (dead ? u() : offs.push(u));
    void events
      .callDetected((p) => {
        setApp(p.app);
        setAlways(false);
        setBusy(null);
        setVisible(true);
        setShownFor((n) => n + 1);
      })
      .then(keep);
    void events.callEnded(() => setVisible(false)).then(keep);
    return () => {
      dead = true;
      for (const u of offs) u();
    };
  }, []);

  const record = useCallback(() => {
    if (busyRef.current) return;
    setBusy("record");
    api
      .acceptCallPrompt()
      .catch(() => {})
      .finally(() => {
        setVisible(false);
        setBusy(null);
      });
  }, []);

  const dismiss = useCallback(() => {
    if (busyRef.current) return;
    setBusy("dismiss");
    api
      .dismissCallPrompt(always)
      .then(() => setVisible(false))
      .catch(() => setVisible(false))
      .finally(() => setBusy(null));
  }, [always]);

  // In the island the card stays while it collapses; the app hides the window after.
  if (!visible && !island) return null;
  const name = app ?? "An app";

  return (
    <div className={island ? s.islandStage : s.promptStage} data-screen="prompt" data-ready="true">
      <section
        key={island ? shownFor : undefined}
        className={island ? `${s.card} ${s.island} mn-night` : s.card}
        data-leaving={island && !visible ? "" : undefined}
        inert={island && !visible ? true : undefined}
        role="dialog"
        aria-labelledby="prompt-title"
        aria-describedby="prompt-body"
      >
        <div className={s.cardHead}>
          {/* Not red: nothing is being recorded yet (red means live). */}
          <Mic className={s.micIcon} size={16} aria-hidden />
          <h1 id="prompt-title" className={s.cardTitle}>
            {name} is using your mic
          </h1>
          <span className={s.now}>now</span>
        </div>
        <p id="prompt-body" className={s.cardBody}>
          Record this call? Audio stays {localPhrase(platform)}.
        </p>
        <div className={s.cardActions}>
          <Button className={s.grow} onClick={record} loading={busy === "record"}>
            Record
          </Button>
          <Button variant="secondary" className={`${s.grow} ${s.onRaised}`} onClick={dismiss} disabled={busy === "record"}>
            Not now
          </Button>
        </div>
        {app ? (
          <Checkbox
            className={s.check}
            label={<span className={s.checkLabel}>Always record {app} calls</span>}
            checked={always}
            onCheckedChange={(v) => setAlways(v === true)}
          />
        ) : null}
      </section>
    </div>
  );
}
