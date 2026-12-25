import { useEffect, useRef, useState } from "react";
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

/**
 * Boots the WASM engine, loads the document, and keeps a React snapshot of
 * the scene in sync. The engine is the source of truth; `scene` is a
 * read-only mirror refreshed whenever the engine's generation counter
 * changes. `loaded` is what the server had. `failed` is set when the content could not be loaded: opening an
 * empty canvas instead would let autosave overwrite the real file.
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
    let raf = 0;
    const tick = () => {
      const gen = engine.generation();
      if (gen !== generation.current) {
        generation.current = gen;
        const next = readScene(engine, latest.current);
        if (next.nodes !== latest.current?.nodes) {
          ensureSceneImages(next); // start fetching any newly referenced assets
          ensureSceneFonts(next);
        }
        latest.current = next;
        setScene(next);
      }
      raf = requestAnimationFrame(tick);
    };
    tick();
    return () => cancelAnimationFrame(raf);
  }, [engine]);

  return { engine, scene, loaded, failed };
}
