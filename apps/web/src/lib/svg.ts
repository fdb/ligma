import type { Engine } from "../engine/pkg/ligma_core";
import { showImage } from "./images";

/** Something a file format couldn't hold, and how often. */
export interface Skipped {
  what: string;
  count: number;
}

export function listSkipped(skipped: Skipped[]) {
  return skipped.map((s) => (s.count > 1 ? `${s.what} (${s.count})` : s.what)).join(", ");
}

interface Imported {
  id: number;
  skipped: Skipped[];
  images: Bitmap[];
}

interface Bitmap {
  mime: string;
  bytes: Uint8Array<ArrayBuffer>;
}

export function isSvg(file: File) {
  return file.type === "image/svg+xml" || /\.svg$/i.test(file.name);
}

/** Imports an SVG file centered on a world point, and stores the bitmaps
 * embedded in it. Resolves to a message for the user, or null when
 * everything came through. */
export async function importSvg(
  engine: Engine,
  file: File,
  x: number,
  y: number,
): Promise<string | null> {
  const name = file.name.replace(/\.svg$/i, "");
  let result: Imported;
  try {
    result = engine.import_svg(await file.text(), name, x, y);
  } catch (e) {
    return `${file.name} could not be imported. ${e instanceof Error ? e.message : ""}`.trim();
  }
  const problems: string[] = [];
  if (result.skipped.length > 0) {
    problems.push(`Ligma left out or simplified: ${listSkipped(result.skipped)}.`);
  }
  const lost = await storeImages(result.images);
  if (lost) problems.push(lost);
  return problems.length > 0 ? `Imported ${file.name}. ${problems.join(" ")}` : null;
}

/** Stores the bitmaps of imported artwork. Resolves to a message for the
 * user when some of them are lost. */
export async function storeImages(images: Bitmap[]) {
  const stored = await Promise.all(images.map(storeImage));
  const lost = stored.filter((ok) => !ok).length;
  return lost > 0 ? `${lost} of its images could not be uploaded. Undo and import it again to retry.` : null;
}

async function storeImage({ mime, bytes }: Bitmap) {
  try {
    // Assets are named by their content, so this lands under the hash
    // the imported layers already refer to.
    const res = await fetch("/api/assets", {
      method: "POST",
      headers: { "Content-Type": mime },
      body: bytes,
    });
    if (!res.ok) return false;
    // The layers asked for it before it was there.
    const { hash } = (await res.json()) as { hash: string };
    await showImage(hash, new Blob([bytes], { type: mime }));
    return true;
  } catch {
    return false;
  }
}

/** Serializes a node as an SVG that stands on its own: bitmaps are
 * embedded, because their addresses only work inside the app. */
export async function standaloneSvg(engine: Engine, id: number) {
  const svg = engine.export_svg(id);
  const hashes = new Set([...svg.matchAll(/href="\/api\/assets\/([0-9a-f]{32})"/g)].map((m) => m[1]));
  const data = new Map<string, string>();
  await Promise.all(
    [...hashes].map(async (hash) => {
      const res = await fetch(`/api/assets/${hash}`);
      if (res.ok) data.set(hash, await dataUri(await res.blob()));
    }),
  );
  return svg.replace(
    /href="\/api\/assets\/([0-9a-f]{32})"/g,
    (whole, hash: string) => (data.has(hash) ? `href="${data.get(hash)}"` : whole),
  );
}

function dataUri(blob: Blob) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}
