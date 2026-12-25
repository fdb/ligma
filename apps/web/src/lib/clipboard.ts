import type { Engine } from "../engine/pkg/ligma_core";
import { middleOf, placeFiles } from "./import";

/** What copied layers are called on the clipboard. */
const LAYERS = "application/x-ligma";

/** Copies or cuts the selection, for menus. */
export function copyLayers(engine: Engine, cut = false) {
  // The browser only hands over its clipboard while it copies something.
  if (document.execCommand(cut ? "cut" : "copy")) return;
  if (cut) engine.cut_selection();
  else engine.copy_selection();
}

/** Connects the canvas to the system clipboard: layers travel between tabs,
 * and pictures, SVG and text come in from other apps. Returns how to stop. */
export function handleClipboard(
  engine: Engine,
  viewport: () => { w: number; h: number },
  onNotice: (message: string | null) => void,
) {
  /** What the engine's own clipboard holds, as it was copied. */
  let copied = "";
  /** When the middle mouse button was last let go. It pans the canvas, but
   * on Linux it also pastes whatever text is selected anywhere. */
  let middleUp = -Infinity;
  const onPointerUp = (e: PointerEvent) => {
    if (e.button === 1) middleUp = e.timeStamp;
  };

  const onCopy = (e: ClipboardEvent) => {
    if (isTyping(e.target)) return;
    const { selection } = JSON.parse(engine.view()) as { selection: number[] };
    if (selection.length === 0) return;
    e.preventDefault();
    if (e.type === "cut") engine.cut_selection();
    else engine.copy_selection();
    copied = engine.clipboard_json();
    e.clipboardData?.setData(LAYERS, copied);
  };

  const onPaste = async (e: ClipboardEvent) => {
    if (isTyping(e.target) || !e.clipboardData) return;
    e.preventDefault();
    if (e.timeStamp - middleUp < 100) return;
    // The clipboard is only readable until the first await.
    const layers = e.clipboardData.getData(LAYERS);
    const files = [...e.clipboardData.files];
    const text = e.clipboardData.getData("text/plain").trimEnd().replaceAll("\r\n", "\n");
    const view = viewport();

    // The engine moves its copy along with every paste, so that copies don't
    // cover each other. Only something new replaces it.
    if (layers && layers !== copied && engine.set_clipboard_json(layers)) copied = layers;
    if (layers || (files.length === 0 && !text.trim())) {
      engine.paste_in_view(view.w, view.h);
      return;
    }
    const middle = middleOf(engine, view);
    if (files.length > 0) {
      onNotice(await placeFiles(engine, files, middle));
    } else if (isSvgMarkup(text)) {
      onNotice(await placeFiles(engine, [new File([text], "Pasted SVG.svg")], middle));
    } else {
      const h = 22 * text.split("\n").length;
      engine.add_text(text, middle.x - 160, middle.y - h / 2, 480, h);
    }
  };

  window.addEventListener("pointerup", onPointerUp, true);
  window.addEventListener("copy", onCopy);
  window.addEventListener("cut", onCopy);
  window.addEventListener("paste", onPaste);
  return () => {
    window.removeEventListener("pointerup", onPointerUp, true);
    window.removeEventListener("copy", onCopy);
    window.removeEventListener("cut", onCopy);
    window.removeEventListener("paste", onPaste);
  };
}

/** Whether an event belongs to a text field. */
export function isTyping(target: EventTarget | null) {
  const t = target as HTMLElement;
  return t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable;
}

/** Whether text is an SVG file, or an `<svg>` element copied from a page. */
function isSvgMarkup(text: string) {
  return /^\s*(<svg[\s>]|(<\?xml|<!--|<!DOCTYPE svg)[^]*<svg[\s>])/.test(text);
}
