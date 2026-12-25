import type { Engine } from "../engine/pkg/ligma_core";
import { FONT_FAMILIES, hasFont } from "./fonts";
import type { PdfAnswer } from "./pdf.worker";
import { importSvg, isSvg, listSkipped, storeImages, type Skipped } from "./svg";

/** What the file dialog offers to import. */
export const IMPORTABLE = "image/svg+xml,.svg,application/pdf,.pdf,.ai";

/** A file that takes longer than this was made to. */
const TIME_LIMIT = 60_000;

/** Whether a file becomes layers, rather than one picture. */
export function isArtwork(file: File) {
  return isSvg(file) || isPdf(file);
}

function isPdf(file: File) {
  return file.type === "application/pdf" || /\.(pdf|ai)$/i.test(file.name);
}

interface Place {
  /** The world point to center the artwork on. */
  x: number;
  y: number;
  /** The size of the canvas on screen. */
  viewport: { w: number; h: number };
}

/** Imports a file as layers. Resolves to a message for the user, or null
 * when everything came through. */
export function importArtwork(engine: Engine, file: File, place: Place): Promise<string | null> {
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
