import type { Context } from "hono";
import type { AppEnv } from "./env";

const FAMILY_RE = /^[A-Za-z0-9 ]{1,60}$/;
const MAX_CHARS = 400;
const GOOGLE = "https://fonts.googleapis.com/css2";

/** One style of a Google Fonts family as a plain TrueType file, for writing
 * into exported documents. Google only sends browsers compressed pieces of a
 * font, which can't be embedded. `chars` asks for just those characters.
 * `X-Font-Italic` says whether the file is really slanted. */
export async function getFont(c: Context<AppEnv>) {
  const family = c.req.param("family") ?? "";
  if (!FAMILY_RE.test(family)) return c.text("invalid font family", 400);
  const bold = c.req.query("bold") === "1";
  const chars = [...(c.req.query("chars") ?? "")].slice(0, MAX_CHARS).join("");
  const text = chars ? `&text=${encodeURIComponent(chars)}` : "";
  const name = encodeURIComponent(family);

  // Not every family has an italic or a bold.
  const upright = bold ? [`${name}:wght@400;700`, name] : [name];
  const slanted = bold ? [`${name}:ital,wght@1,400;1,700`, `${name}:ital@1`] : [`${name}:ital@1`];
  const wanted = c.req.query("italic") === "1" ? [...slanted, ...upright] : upright;
  for (const query of wanted) {
    const css = await fetch(`${GOOGLE}?family=${query}${text}`);
    if (!css.ok) {
      await css.body?.cancel();
      continue;
    }
    // One @font-face per weight, lightest first.
    const files = [...(await css.text()).matchAll(/url\((https:\/\/fonts\.gstatic\.com\/[^)]+)\)/g)];
    const file = files.at(-1)?.[1];
    if (!file) continue;
    const font = await fetch(file);
    if (!font.ok || !font.body) break;
    return c.body(font.body, 200, {
      "Content-Type": "font/ttf",
      "Cache-Control": "public, max-age=604800",
      "X-Font-Italic": slanted.includes(query) ? "1" : "0",
    });
  }
  return c.text("font not found", 404);
}
