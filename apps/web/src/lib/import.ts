import type { Engine } from "../engine/pkg/ligma_core";
import { FONT_FAMILIES, hasFont } from "./fonts";
import { placementSize, uploadImage } from "./images";
import type { Scene } from "../types";
import type { PdfAnswer } from "./pdf.worker";
import { importSvg, isSvg, listSkipped, storeImages, type Skipped } from "./svg";

/** What the file dialog offers to import. */
export const IMPORTABLE = "image/svg+xml,.svg,application/pdf,.pdf,.ai";

/** A file that takes longer than this was made to. */
const TIME_LIMIT = 60_000;

/** Whether a file becomes layers, rather than one picture. */
function isArtwork(file: File) {
  return isSvg(file) || isPdf(file);
}

function isPdf(file: File) {
  return file.type === "application/pdf" || /\.(pdf|ai)$/i.test(file.name);
}

export interface Place {
  /** The world point to center the artwork on. */
  x: number;
  y: number;
  /** The size of the canvas on screen. */
  viewport: { w: number; h: number };
}

/** Places files on the canvas, each a step further than the last: pictures as
 * they are, artwork as layers. Resolves to a message for the user, or null
 * when everything came through. */
export async function placeFiles(engine: Engine, files: File[], place: Place) {
  const problems: string[] = [];
  const step = 24 / engine.zoom();
  for (const [i, file] of files.entries()) {
    const at = { ...place, x: place.x + i * step, y: place.y + i * step };
    const problem = await (isArtwork(file) ? importArtwork : placePicture)(engine, file, at);
    if (problem) problems.push(problem);
  }
  return problems.join(" ") || null;
}

async function placePicture(engine: Engine, file: File, { x, y }: Place) {
  try {
    const { hash, width, height } = await uploadImage(file);
    const { w, h } = placementSize(width, height);
    engine.add_image(hash, x - w / 2, y - h / 2, w, h);
    return null;
  } catch (e) {
    return `${file.name} could not be placed. ${e instanceof Error ? e.message : ""}`.trim();
  }
}

/** The middle of what the canvas shows. */
export function middleOf(engine: Engine, viewport: Place["viewport"]): Place {
  const { panX, panY, zoom } = JSON.parse(engine.view()) as Pick<Scene, "panX" | "panY" | "zoom">;
  return { x: (viewport.w / 2 - panX) / zoom, y: (viewport.h / 2 - panY) / zoom, viewport };
}

/** Imports a file as layers. Resolves to a message for the user, or null
 * when everything came through. */
function importArtwork(engine: Engine, file: File, place: Place): Promise<string | null> {
  return isPdf(file) ? importPdf(engine, file, place) : importSvg(engine, file, place.x, place.y);
}

async function importPdf(engine: Engine, file: File, { x, y, viewport }: Place) {
  const failed = (why: string) => `${file.name} could not be imported. ${why}`;
  const pdf = await readPdf(new Uint8Array(await file.arrayBuffer()));
  if ("error" in pdf) return failed(pdf.error);
  try {
    const name = file.name.replace(/\.(pdf|ai)$/i, "");
    engine.import_pages(pdf.pages, name, x, y, viewport.w, viewport.h);
  } catch (e) {
    return failed(e instanceof Error ? e.message : "");
  }

  const { skipped, missingFonts }: { skipped: Skipped[]; missingFonts: string[] } = JSON.parse(pdf.report);
  const problems: string[] = [];
  if (skipped.length > 0) problems.push(`Ligma left out or simplified: ${listSkipped(skipped)}.`);
  const [found, lost] = await Promise.all([
    Promise.all(missingFonts.map(hasFont)),
    storeImages(pdf.images),
  ]);
  const missing = missingFonts.filter((_, i) => !found[i]);
  if (missing.length > 0) problems.push(`Fonts it uses that aren't available: ${missing.join(", ")}.`);
  if (lost) problems.push(lost);
  return problems.length > 0 ? `Imported ${file.name}. ${problems.join(" ")}` : null;
}

/** Reads a PDF away from the page, where a hostile file can't freeze or
 * crash the editor. */
function readPdf(bytes: Uint8Array<ArrayBuffer>): Promise<PdfAnswer> {
  const worker = new Worker(new URL("./pdf.worker.ts", import.meta.url), { type: "module" });
  let timer: ReturnType<typeof setTimeout>;
  return new Promise<PdfAnswer>((resolve) => {
    timer = setTimeout(() => resolve({ error: "It is too complicated." }), TIME_LIMIT);
    worker.onmessage = (e: MessageEvent<PdfAnswer>) => resolve(e.data);
    worker.onerror = () => resolve({ error: "The PDF reader couldn't be loaded." });
    worker.postMessage({ bytes, families: FONT_FAMILIES }, [bytes.buffer]);
  }).finally(() => {
    clearTimeout(timer);
    worker.terminate();
  });
}
