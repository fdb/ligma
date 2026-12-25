import type { Engine } from "../engine/pkg/ligma_core";
import { drawAgain } from "./redraw";

const system = window.matchMedia("(prefers-color-scheme: dark)");

/** Keeps an engine's canvas light or dark, like the app around it. */
export function followDark(engine: Engine) {
  const tell = () => {
    engine.set_dark(system.matches);
    drawAgain();
  };
  tell();
  system.addEventListener("change", tell);
  return () => system.removeEventListener("change", tell);
}
