import type { Engine } from "../engine/pkg/ligma_core";
import type { ExportPreset, SceneNode } from "../types";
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

/** Renders one node through one of its export presets and downloads it.
 * Resolves to a message for the user, or null when all went well. */
export async function exportNode(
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
  const canvas = document.createElement("canvas");
  const [w, h] = engine.export_size(node.id);
  canvas.width = Math.max(1, Math.ceil(w * preset.scale));
  canvas.height = Math.max(1, Math.ceil(h * preset.scale));
  engine.render_export(canvas.getContext("2d")!, node.id, preset.scale);
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
  if (blob) {
    const suffix = preset.scale !== 1 ? `@${preset.scale}x` : "";
    download(blob, `${node.name}${suffix}.png`);
  }
  return null;
}
