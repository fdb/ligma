import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import init, { Engine } from "./pkg/ligma_core";
import { fetchContent, type Saved } from "../lib/content";
import { ensureSceneFonts } from "../lib/fonts";
import { ensureSceneImages } from "../lib/images";
import type { Scene } from "../types";
import { readScene } from "./mirror";

// init() must run exactly once per page: wasm-bindgen's loader has no
// in-flight guard, so two concurrent calls (e.g. StrictMode's double
// effect) instantiate two WASM instances and the second silently
// rebinds the module's memory — corrupting every live Engine pointer.
let wasmReady: Promise<unknown> | undefined;

// What people do, as opposed to what follows from it. "input", "change" and
// "click" are left out: the browser has already changed the field by then, and
// drawing it again would undo that before anyone reads it.
const ACTIONS = [
  "pointerdown",
  "pointerup",
  "dblclick",
  "contextmenu",
  "keydown",
  "dragstart",
  "drop",
  "paste",
];

/**
 * Boots the WASM engine, loads the document, and keeps a React snapshot of
 * the scene in sync. The engine is the source of truth; `scene` is a
 * read-only mirror refreshed whenever the engine's generation counter
 * changes: every frame, and before each click or key press, so that nobody
 * acts on what was there a frame ago. `loaded` is what the server had.
 * `failed` is set when the content could not be loaded: opening an empty
 * canvas instead would let autosave overwrite the real file.
 */
export function useEngine(docId: string) {
  const [engine, setEngine] = useState<Engine | null>(null);
  const [scene, setScene] = useState<Scene | null>(null);
  const [loaded, setLoaded] = useState<Saved | null>(null);
  const [failed, setFailed] = useState(false);
  const generation = useRef(-1);
  const latest = useRef<Scene | null>(null);

  useEffect(() => {
    let cancelled = false;
    setEngine(null);
    setScene(null);
    setLoaded(null);
    setFailed(false);
    generation.current = -1;
    latest.current = null;
    (async () => {
      await (wasmReady ??= init());
      const e = new Engine();
      let saved: Saved;
      try {
        saved = await fetchContent(docId);
        if (!e.load_json(saved.json)) throw new Error("unreadable document");
      } catch {
        if (!cancelled) setFailed(true);
        return;
      }
      if (cancelled) return;
      // Ground-truth access for E2E tests and console debugging.
      if (import.meta.env.DEV) (window as unknown as { __engine?: Engine }).__engine = e;
      setEngine(e);
      setLoaded(saved);
    })();
    return () => {
      cancelled = true;
    };
  }, [docId]);

  useEffect(() => {
    if (!engine) return;
    const sync = () => {
      const gen = engine.generation();
      if (gen === generation.current) return;
      generation.current = gen;
      const next = readScene(engine, latest.current);
      if (next.nodes !== latest.current?.nodes) {
        ensureSceneImages(next); // start fetching any newly referenced assets
        ensureSceneFonts(next);
      }
      latest.current = next;
      setScene(next);
    };
    let raf = 0;
    const tick = () => {
      sync();
      raf = requestAnimationFrame(tick);
    };
    tick();
    // This runs before React's handlers. Not on the window: listeners there
    // that are replaced by the drawing would miss the event.
    const catchUp = () => flushSync(sync);
    ACTIONS.forEach((a) => document.addEventListener(a, catchUp, true));
    return () => {
      cancelAnimationFrame(raf);
      ACTIONS.forEach((a) => document.removeEventListener(a, catchUp, true));
    };
  }, [engine]);

  return { engine, scene, loaded, failed };
}
