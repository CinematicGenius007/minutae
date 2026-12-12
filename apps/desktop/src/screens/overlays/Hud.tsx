// Dictation HUD window (label "hud"). Transparent, never takes focus; shows the kit HudPill.
// The listening timer is measured here from the first "listening" event of a hold.
import { HudPill } from "@minutae/ui";
import { useEffect, useRef, useState } from "react";
import { useLoad } from "../../hooks";
import { api, events } from "../../lib/api";
import type { HudState } from "../../lib/types";
import s from "./overlays.module.css";
import { useIsland } from "./useIsland";
import { useTransparentWindow } from "./useTransparentWindow";

const BARS = 6;

export default function HudWindow() {
  useTransparentWindow();
  const island = useIsland();
  const [hud, setHud] = useState<HudState>({ state: "idle" });
  // macOS island: each dictation grows a fresh island out of the notch, and on idle the
  // last state stays on screen while the island collapses (the app hides the window after).
  const [session, setSession] = useState(0);
  const [levels, setLevels] = useState<number[]>(() => Array(BARS).fill(0.15));
  const [elapsedMs, setElapsedMs] = useState(0);
  const startedAt = useRef<number | null>(null);
  const lastShown = useRef<Exclude<HudState, { state: "idle" }> | null>(null);
  const wasIdle = useRef(true);
  const [subscribed, setSubscribed] = useState(false);
  const [options] = useLoad(api.dictationShapeOptions);

  useEffect(() => {
    let off: (() => void) | null = null;
    let dead = false;
    void events
      .hud((next) => {
        setHud(next);
        if (next.state !== "idle") {
          if (wasIdle.current) setSession((n) => n + 1);
          wasIdle.current = false;
          lastShown.current = next;
        } else wasIdle.current = true;
        if (next.state === "listening") {
          if (startedAt.current === null) {
            startedAt.current = Date.now();
            setElapsedMs(0);
          }
          // Rolling window of the most recent levels, newest last.
          setLevels((prev) => [...prev.slice(1 - BARS), Math.max(0.12, Math.min(1, next.level))]);
        } else {
          startedAt.current = null;
          setLevels(Array(BARS).fill(0.15));
        }
      })
      .then((u) => {
        if (dead) u();
        else {
          off = u;
          setSubscribed(true);
        }
      });
    return () => {
      dead = true;
      off?.();
    };
  }, []);

  const listening = hud.state === "listening";
  useEffect(() => {
    if (!listening) return;
    const t = setInterval(() => {
      if (startedAt.current !== null) setElapsedMs(Date.now() - startedAt.current);
    }, 250);
    return () => clearInterval(t);
  }, [listening]);

  // Only a window that can be clicked without stealing focus gets buttons.
  const interactive = options.data?.capabilities.hudInteractive === true;
  const finish = interactive ? () => { void api.finishDictation().catch(console.error); } : undefined;
  const cancel = interactive ? () => { void api.dismissDictationHud().catch(console.error); } : undefined;

  // Island: keep showing the last state while collapsing.
  const view: HudState = island && hud.state === "idle" && lastShown.current ? lastShown.current : hud;
  const pillClass = island ? s.islandPill : undefined;

  const pill =
    view.state === "idle" ? null : view.state === "listening" ? (
      <HudPill
        className={pillClass}
        state="listening"
        levels={levels}
        elapsedMs={elapsedMs}
        message={view.handsFree ? "Listening hands-free" : "Listening"}
        onFinish={finish}
        onCancel={cancel}
        escHint
      />
    ) : view.state === "processing" ? (
      <HudPill className={pillClass} state="processing" onCancel={cancel} escHint />
    ) : view.state === "inserted" ? (
      <HudPill className={pillClass} state="inserted" words={view.words} />
    ) : view.state === "copied" ? (
      <HudPill className={pillClass} state="copied" message={view.reason || "No text field · copied instead"} />
    ) : (
      <HudPill
        className={pillClass}
        state="error"
        message={view.message}
        onDismiss={options.data?.capabilities.hudInteractive
          ? () => { void api.dismissDictationError().catch(console.error); }
          : undefined}
      />
    );

  const ready = String(subscribed && options.status !== "loading");
  if (island) {
    return (
      <div className={s.islandStage} data-screen="hud" data-ready={ready}>
        {pill ? (
          <div key={session} className={`${s.island} mn-night`} data-leaving={hud.state === "idle" ? "" : undefined}>
            <div className={`${s.islandBody} ${s.islandHud}`}>{pill}</div>
          </div>
        ) : null}
      </div>
    );
  }
  return (
    <div className={s.hudStage} data-screen="hud" data-ready={ready}>
      {hud.state === "idle" ? null : pill}
    </div>
  );
}
