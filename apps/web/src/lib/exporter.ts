import type { Engine } from "../engine/pkg/ligma_core";
import type { ExportPreset, SceneNode } from "../types";
import { encoded } from "./images";
import { writePdf } from "./pdf";
import { listSkipped, standaloneSvg } from "./svg";

function download(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

/** Downloads layers as the pages of one PDF. Resolves to a message for the
 * user, or null when everything came through. */
export async function exportPdf(
  engine: Engine,
  pages: number[],
  name: string,
): Promise<string | null> {
  try {
    const { bytes, skipped } = await writePdf(engine, pages, name);
    download(new Blob([bytes], { type: "application/pdf" }), `${name}.pdf`);
    if (skipped.length === 0) return null;
    return `Exported ${name}.pdf. It couldn't keep: ${listSkipped(skipped)}.`;
  } catch (e) {
    return `${name}.pdf could not be exported. ${e instanceof Error ? e.message : ""}`.trim();
  }
}

/** The longest side of an exported picture, as in the desktop app. */
const MAX_SIDE = 16_384;

/** Draws a layer as a picture file. Rejects with a message for the user. */
async function picture(engine: Engine, id: number, scale: number, format: "png" | "jpg") {
  const [w, h] = engine.export_size(id).map((side) => Math.max(1, Math.ceil(side * scale)));
  const tooLarge = `${w} × ${h} pixels is too large for this browser.`;
  if (Math.max(w, h) > MAX_SIDE) throw new Error(tooLarge);
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext("2d")!;
  engine.render_export(ctx, id, scale);
  if (format === "jpg") {
    // JPEG has no transparency, and browsers would fill in black.
    ctx.resetTransform();
    ctx.globalCompositeOperation = "destination-over";
    ctx.fillStyle = "#fff";
    ctx.fillRect(0, 0, w, h);
  }
  const blob = await encoded(canvas, format === "jpg" ? "image/jpeg" : "image/png");
  if (!blob) throw new Error(tooLarge);
  return blob;
}

/** Copies a layer as a picture for other apps, with enough pixels for a
 * sharp screen. Resolves to a message for the user. */
export async function copyPng(engine: Engine, id: number) {
  try {
    // Safari only allows this if the picture is promised right away.
    const png = picture(engine, id, 2, "png");
    await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
    return "Copied as PNG.";
  } catch (e) {
    return `This layer could not be copied as a picture. ${e instanceof Error ? e.message : ""}`.trim();
  }
}

/** Downloads layers in every format saved with them, or as a PNG when they
 * have none. Resolves to a message for the user, or null when all went well. */
export async function exportNodes(engine: Engine, nodes: SceneNode[]) {
  const plain: ExportPreset = { scale: 1, format: "png" };
  const problems = [];
  for (const node of nodes) {
    const presets = node.exportPresets.length > 0 ? node.exportPresets : [plain];
    for (const p of presets) problems.push(await exportNode(engine, node, p));
  }
  return problems.filter(Boolean).join(" ") || null;
}

/** Renders one node through one of its export presets and downloads it.
 * Resolves to a message for the user, or null when all went well. */
async function exportNode(
  engine: Engine,
  node: SceneNode,
  preset: ExportPreset,
): Promise<string | null> {
  if (preset.format === "pdf") return exportPdf(engine, [node.id], node.name);
  if (preset.format === "svg") {
    const svg = await standaloneSvg(engine, node.id);
    download(new Blob([svg], { type: "image/svg+xml" }), `${node.name}.svg`);
    return null;
  }
  const suffix = preset.scale !== 1 ? `@${preset.scale}x` : "";
  const name = `${node.name}${suffix}.${preset.format}`;
  try {
    download(await picture(engine, node.id, preset.scale, preset.format), name);
    return null;
  } catch (e) {
    return `${name} could not be exported. ${e instanceof Error ? e.message : ""}`.trim();
  }
}
