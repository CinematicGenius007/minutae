import { useEffect, useState } from "react";

/** "notch": the island joins the camera notch. "bar": it hangs from the menu bar. */
export type IslandMode = "notch" | "bar";

function read(): IslandMode | null {
  const v = document.documentElement.dataset.island;
  return v === "notch" || v === "bar" ? v : null;
}

/**
 * macOS places the HUD and call prompt windows at the top centre of the screen and
 * sets `<html data-island>` (with `--notch-w` / `--notch-h`) each time it shows them.
 * Other platforms never set it. `?island=notch|bar` sets it in the browser preview.
 */
export function useIsland(): IslandMode | null {
  const [mode, setMode] = useState<IslandMode | null>(() => {
    const q = new URLSearchParams(window.location.search).get("island");
    if (q === "notch" || q === "bar") {
      const root = document.documentElement;
      root.dataset.island = q;
      root.style.setProperty("--notch-w", q === "notch" ? "200px" : "0px");
      root.style.setProperty("--notch-h", q === "notch" ? "32px" : "24px");
    }
    return read();
  });
  useEffect(() => {
    const mo = new MutationObserver(() => setMode(read()));
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-island"] });
    setMode(read());
    return () => mo.disconnect();
  }, []);
  return mode;
}
