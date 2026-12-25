import { useEffect, useRef } from "react";
import { Engine } from "../engine/pkg/ligma_core";
import { ensureSceneFonts } from "../lib/fonts";
import { ensureSceneImages } from "../lib/images";
import { drawings } from "../lib/redraw";
import type { Scene } from "../types";

/** A picture of a whole document. */
export function Preview({ json, margin, testId }: { json: string; margin: number; testId: string }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const canvas = canvasRef.current!;
    const { clientWidth: w, clientHeight: h } = canvas;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    const engine = new Engine();
    if (!engine.load_json(json)) return () => engine.free();
    const scene = JSON.parse(engine.scene()) as Scene;
    ensureSceneImages(scene);
    ensureSceneFonts(scene);
    const ctx = canvas.getContext("2d")!;
    // Drawn again for each picture and font that arrives.
    let drawn = -1;
    let raf = 0;
    const tick = () => {
      if (drawn !== drawings()) {
        drawn = drawings();
        engine.fonts_changed();
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.clearRect(0, 0, canvas.width, canvas.height);
        engine.render_preview(ctx, w, h, margin, dpr);
      }
      raf = requestAnimationFrame(tick);
    };
    tick();
    return () => {
      cancelAnimationFrame(raf);
      engine.free();
    };
  }, [json, margin]);

  return <canvas ref={canvasRef} data-testid={testId} className="size-full" />;
}
