import type { Scene } from "../types";

/** Curated Google Fonts offering (plus the built-in default). */
export const FONT_FAMILIES = [
  "Hanken Grotesk",
  "Archivo",
  "Bebas Neue",
  "Caveat",
  "DM Sans",
  "IBM Plex Mono",
  "Inter",
  "JetBrains Mono",
  "Lora",
  "Merriweather",
  "Montserrat",
  "Open Sans",
  "Pacifico",
  "Playfair Display",
  "Poppins",
  "Roboto",
  "Source Serif 4",
  "Space Grotesk",
  "Space Mono",
];

export const FONT_WEIGHTS = {
  100: "Thin",
  200: "Extra light",
  300: "Light",
  400: "Regular",
  500: "Medium",
  600: "Semibold",
  700: "Bold",
  800: "Extra bold",
  900: "Black",
};

/** Google leaves out the weights that a family doesn't have. */
const WEIGHTS = Object.keys(FONT_WEIGHTS).join(";");

const requested = new Set<string>(["Hanken Grotesk"]); // shipped with the app shell

/** Injects the Google Fonts stylesheet for a family (once). The canvas
 * is drawn again when the font arrives, see CanvasView. */
export function ensureFont(family: string) {
  if (!family || requested.has(family)) return;
  requested.add(family);
  const link = document.createElement("link");
  link.rel = "stylesheet";
  link.href = stylesheet(family);
  document.head.appendChild(link);
}

function stylesheet(family: string) {
  return `https://fonts.googleapis.com/css2?family=${encodeURIComponent(family).replace(/%20/g, "+")}:wght@${WEIGHTS}&display=swap`;
}

/** Whether text in a family will show in it: the computer has the font, or
 * Google Fonts does. */
export async function hasFont(family: string) {
  const ctx = document.createElement("canvas").getContext("2d");
  const width = (font: string) => {
    if (!ctx) return 0;
    ctx.font = `64px ${font}`;
    return ctx.measureText("Hamburgefonstiv 0123").width;
  };
  // A font that isn't there measures like whatever takes its place.
  const installed = ["monospace", "serif"].some((other) => width(`${JSON.stringify(family)}, ${other}`) !== width(other));
  if (installed) return true;
  const res = await fetch(stylesheet(family)).catch(() => null);
  return res?.ok ?? false;
}

/** Kick off loads for every font referenced by the scene. */
export function ensureSceneFonts(scene: Scene) {
  const walk = (nodes: Scene["nodes"]) => {
    for (const n of nodes) {
      if (n.kind === "text") {
        ensureFont(n.fontFamily);
        for (const s of n.spans) if (s.family) ensureFont(s.family);
      }
      walk(n.children);
    }
  };
  walk(scene.nodes);
}
