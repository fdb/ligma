import type { Scene } from "../types";
import { drawAgain } from "./redraw";

/** Decoded image elements, keyed by asset hash. The WASM renderer reads
 * this map (window.__ligmaImages) when it draws, and arriving images ask
 * for that — no engine round-trip needed. */
const cache: Record<string, HTMLImageElement> = ((window as unknown as Record<string, any>)
  .__ligmaImages ??= {});
const loading = new Set<string>();

export function ensureImage(hash: string) {
  if (!hash || cache[hash] || loading.has(hash)) return;
  loading.add(hash);
  const img = new Image();
  img.onload = () => {
    cache[hash] = img;
    loading.delete(hash);
    drawAgain();
  };
  img.onerror = () => loading.delete(hash);
  img.src = `/api/assets/${hash}`;
}

/** Kick off loads for every image referenced by the scene. */
export function ensureSceneImages(scene: Scene) {
  const walk = (nodes: Scene["nodes"]) => {
    for (const n of nodes) {
      if (n.kind === "image") ensureImage(n.image);
      walk(n.children);
    }
  };
  walk(scene.nodes);
}

/** What the server stores: these types, up to this size. */
const STORED_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"];
const MAX_BYTES = 8 * 1024 * 1024;
/** Larger pictures only cost memory. The desktop app has the same limit. */
const MAX_SIDE = 8192;

/** Uploads a picture to the content-addressed asset store and primes the
 * cache. Resolves to the asset hash plus the size in pixels. Rejects with a
 * message for the user. */
export async function uploadImage(
  file: Blob,
): Promise<{ hash: string; width: number; height: number }> {
  const url = URL.createObjectURL(file);
  let picture = file;
  let width: number;
  let height: number;
  try {
    const img = await decode(url);
    ({ naturalWidth: width, naturalHeight: height } = img);
    const stored = STORED_TYPES.includes(file.type) && file.size <= MAX_BYTES;
    if (!stored || Math.max(width, height) > MAX_SIDE) picture = await converted(img, file.type);
  } finally {
    URL.revokeObjectURL(url);
  }
  const res = await fetch("/api/assets", {
    method: "POST",
    headers: { "Content-Type": picture.type },
    body: picture,
  }).catch(() => null);
  if (!res?.ok) throw new Error("It could not be uploaded. Try again in a moment.");
  const { hash } = (await res.json()) as { hash: string };
  await showImage(hash, picture);
  return { hash, width, height };
}

async function decode(url: string) {
  const img = new Image();
  img.src = url;
  try {
    await img.decode();
  } catch {
    throw new Error("This browser can't read it as a picture.");
  }
  return img;
}

/** The picture as a file that the server stores, no smaller than it has to
 * be. Photos become JPEG, and what may be see-through WebP. */
async function converted(img: HTMLImageElement, type: string): Promise<Blob> {
  const photo = ["image/jpeg", "image/heic", "image/heif"].includes(type);
  const { naturalWidth: w, naturalHeight: h } = img;
  for (let k = Math.min(1, MAX_SIDE / Math.max(w, h)); k > 0.05; k *= 0.75) {
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(w * k));
    canvas.height = Math.max(1, Math.round(h * k));
    const ctx = canvas.getContext("2d")!;
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    const blob = await encoded(canvas, photo ? "image/jpeg" : "image/webp");
    if (blob && blob.size <= MAX_BYTES) return blob;
  }
  throw new Error("It is too large.");
}

/** What is on a canvas as a picture file, or null if the browser ran out of
 * room. The desktop app writes JPEG with the same quality. */
export function encoded(canvas: HTMLCanvasElement, type: string) {
  return new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, 0.92));
}

/** Primes the cache with a picture that is at hand. Resolves to null when it
 * can't be decoded. */
export function showImage(hash: string, file: Blob): Promise<HTMLImageElement | null> {
  return new Promise((resolve) => {
    const img = new Image();
    img.onload = () => {
      cache[hash] = img;
      drawAgain();
      resolve(img);
    };
    img.onerror = () => resolve(null);
    img.src = URL.createObjectURL(file);
  });
}

/** Default placement size: fit within 400px, never upscale. */
export function placementSize(width: number, height: number) {
  const scale = Math.min(1, 400 / Math.max(width, height));
  return { w: Math.max(1, Math.round(width * scale)), h: Math.max(1, Math.round(height * scale)) };
}
