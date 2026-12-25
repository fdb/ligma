import type { Engine } from "../engine/pkg/ligma_core";
import type { Skipped } from "./svg";

interface Report {
  needs: { fonts: [string, boolean, boolean][]; images: string[]; characters: string[] };
  skipped: Skipped[];
}

/** The PDF library is as large as the editor, so it loads on first use. */
async function formats() {
  const module = await import("../engine/formats/ligma_formats");
  await module.default();
  return module;
}

async function fetchBytes(url: string) {
  const res = await fetch(url).catch(() => null);
  return res?.ok ? { bytes: new Uint8Array(await res.arrayBuffer()), headers: res.headers } : null;
}

/** Writes layers as the pages of a PDF, with the fonts and pictures they
 * use. What can't be fetched is replaced and ends up in `skipped`. */
export async function writePdf(engine: Engine, pages: number[], title: string) {
  const { PdfExport } = await formats();
  const pdf = new PdfExport(engine.to_json(), new Uint32Array(pages), title);
  try {
    const asked = new Set<string>();
    const lostFonts = new Set<string>();
    for (;;) {
      const result = pdf.run();
      const { needs, skipped }: Report = JSON.parse(result.report());
      const fresh = (key: string) => !asked.has(key) && asked.add(key);
      const jobs = [
        ...needs.fonts
          .filter((font) => fresh(`font ${font}`))
          .map(async ([family, bold, italic]) => {
            const query = `bold=${bold ? 1 : 0}&italic=${italic ? 1 : 0}`;
            const file = await fetchBytes(`/api/fonts/${encodeURIComponent(family)}?${query}`);
            if (file) {
              const slanted = file.headers.get("X-Font-Italic") === "1";
              pdf.add_font(family, bold, italic, slanted, file.bytes);
            } else lostFonts.add(family);
          }),
        ...needs.images
          .filter((hash) => hash && fresh(`image ${hash}`))
          .map(async (hash) => {
            const file = await fetchBytes(`/api/assets/${encodeURIComponent(hash)}`);
            if (file) pdf.add_image(hash, file.bytes);
          }),
        ...fallbackFonts(needs.characters)
          .filter(fresh)
          .map(async (url) => {
            const file = await fetchBytes(url);
            if (file) pdf.add_fallback(file.bytes);
          }),
      ];
      if (jobs.length > 0) {
        result.free();
        await Promise.all(jobs);
        continue;
      }
      const bytes = result.bytes() as Uint8Array<ArrayBuffer>;
      result.free();
      if (lostFonts.size > 0) {
        skipped.push({ what: `the fonts ${[...lostFonts].join(" and ")}`, count: 1 });
      }
      return { bytes, skipped };
    }
  } finally {
    pdf.free();
  }
}

/** Scripts with too many characters to download whole. */
const LARGE: [RegExp, string][] = [
  [/\p{Script=Hangul}/u, "Noto Sans KR"],
  [/[\p{Script=Hiragana}\p{Script=Katakana}]/u, "Noto Sans JP"],
  [/\p{Script=Han}/u, "Noto Sans SC"],
  [/\p{Emoji_Presentation}/u, "Noto Color Emoji"],
];
const SMALL: [RegExp, string][] = [
  [/\p{Script=Arabic}/u, "Noto Sans Arabic"],
  [/\p{Script=Hebrew}/u, "Noto Sans Hebrew"],
  [/\p{Script=Devanagari}/u, "Noto Sans Devanagari"],
  [/\p{Script=Bengali}/u, "Noto Sans Bengali"],
  [/\p{Script=Tamil}/u, "Noto Sans Tamil"],
  [/\p{Script=Thai}/u, "Noto Sans Thai"],
  [/\p{Script=Armenian}/u, "Noto Sans Armenian"],
  [/\p{Script=Georgian}/u, "Noto Sans Georgian"],
  [/\p{Letter}/u, "Noto Sans"],
  [/\p{Script=Common}/u, "Noto Sans"],
  [/\p{Script=Common}/u, "Noto Sans Math"],
  [/\p{Script=Common}/u, "Noto Sans Symbols 2"],
];

/** Where to find fonts for characters that the chosen families lack. A
 * browser picks one of the computer's own fonts, which a page can't read. */
function fallbackFonts(characters: string[]) {
  const urls: string[] = [];
  // Japanese text mixes in Chinese characters, drawn the Japanese way.
  const japanese = characters.some((c) => LARGE[1][0].test(c));
  for (const [script, family] of LARGE) {
    const chars = characters.filter((c) => script.test(c));
    const name = japanese && family === "Noto Sans SC" ? "Noto Sans JP" : family;
    for (let i = 0; i < chars.length; i += 200) {
      const some = encodeURIComponent(chars.slice(i, i + 200).join(""));
      urls.push(`/api/fonts/${encodeURIComponent(name)}?chars=${some}`);
    }
  }
  const rest = characters.filter((c) => !LARGE.some(([script]) => script.test(c)));
  for (const [script, family] of SMALL) {
    if (rest.some((c) => script.test(c))) urls.push(`/api/fonts/${encodeURIComponent(family)}`);
  }
  return urls;
}
