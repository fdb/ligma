import type { Engine } from "../engine/pkg/ligma_core";
import { FONT_FAMILIES, hasFont } from "./fonts";
import { placementSize, uploadImage } from "./images";
import type { Scene } from "../types";
import { choosePages } from "./choosePages";
import type { PdfPages } from "./pdf.worker";
import { PdfReader } from "./pdfReader";
import { importSvg, isSvg, listSkipped, storeImages, type Skipped } from "./svg";

/** What the file dialog offers to import. */
export const IMPORTABLE = "image/svg+xml,.svg,application/pdf,.pdf,.ai";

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

/** Puts something on the canvas. Resolves to a message for the user, or null
 * when everything came through. */
export type Insert = (engine: Engine, place: Place) => Promise<string | null>;

/** Reads a file and asks what the user wants from it. Resolves to null when
 * they changed their mind, and rejects with a message when it can't be read. */
export async function prepare(file: File): Promise<Insert | null> {
  if (isPdf(file)) return preparePdf(file);
  if (isSvg(file)) return (engine, { x, y }) => importSvg(engine, file, x, y);
  return (engine, place) => placePicture(engine, file, place);
}

/** Places files on the canvas, each a step further than the last: pictures as
 * they are, artwork as layers. Resolves to a message for the user, or null
 * when everything came through. */
export async function placeFiles(engine: Engine, files: File[], place: Place) {
  const problems: string[] = [];
  const step = 24 / engine.zoom();
  for (const [i, file] of files.entries()) {
    try {
      const insert = await prepare(file);
      const problem = await insert?.(engine, { ...place, x: place.x + i * step, y: place.y + i * step });
      if (problem) problems.push(problem);
    } catch (e) {
      problems.push(message(e));
    }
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
    return `${file.name} could not be placed. ${message(e)}`.trim();
  }
}

/** The middle of what the canvas shows. */
export function middleOf(engine: Engine, viewport: Place["viewport"]): Place {
  const { panX, panY, zoom } = JSON.parse(engine.view()) as Pick<Scene, "panX" | "panY" | "zoom">;
  return { x: (viewport.w / 2 - panX) / zoom, y: (viewport.h / 2 - panY) / zoom, viewport };
}

async function preparePdf(file: File): Promise<Insert | null> {
  const reader = new PdfReader(file);
  const name = file.name.replace(/\.(pdf|ai)$/i, "");
  const failed = (e: unknown) => `${file.name} could not be imported. ${message(e)}`.trim();
  try {
    const sizes = await reader.sizes();
    const pages = sizes.length > 1 ? await choosePages({ name, reader, sizes }) : [0];
    if (!pages) return null;
    const pdf = await reader.import(pages, FONT_FAMILIES);
    return async (engine, { x, y, viewport }) => {
      try {
        engine.import_pages(pdf.pages, name, x, y, viewport.w, viewport.h);
      } catch (e) {
        return failed(e);
      }
      const problem = await finishPdf(pdf);
      return problem && `Imported ${file.name}. ${problem}`;
    };
  } catch (e) {
    throw new Error(failed(e));
  } finally {
    reader.close();
  }
}

/** Stores the pictures of imported pages, and says what is missing. */
async function finishPdf(pdf: PdfPages) {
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
  return problems.join(" ") || null;
}

const message = (e: unknown) => (e instanceof Error ? e.message : "");
