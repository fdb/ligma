import type { Context } from "hono";
import type { AppEnv } from "./env";

const FAMILY_RE = /^[A-Za-z0-9 ]{1,60}$/;
const MAX_CHARS = 400;
const WEIGHTS = [100, 200, 300, 400, 500, 600, 700, 800, 900];
/** The weight and file of each style in a stylesheet. */
const FACE_RE = /font-weight: (\d+);[^}]*?url\((https:\/\/fonts\.gstatic\.com\/[^)]+)\)/g;
const GOOGLE = "https://fonts.googleapis.com/css2";

/** The closest style of a Google Fonts family as a plain TrueType file, for writing
 * into exported documents. Google only sends browsers compressed pieces of a
 * font, which can't be embedded. `chars` asks for just those characters.
 * `X-Font-Italic` says whether the file is really slanted. */
export async function getFont(c: Context<AppEnv>) {
  const family = c.req.param("family") ?? "";
  if (!FAMILY_RE.test(family)) return c.text("invalid font family", 400);
  // `bold` is what pages from before font weights send.
  const asked = Number(c.req.query("weight")) || (c.req.query("bold") === "1" ? 700 : 400);
  const chars = [...(c.req.query("chars") ?? "")].slice(0, MAX_CHARS).join("");
  const text = chars ? `&text=${encodeURIComponent(chars)}` : "";
  const name = encodeURIComponent(family);

  // Google leaves out the weights that a family doesn't have, but refuses an
  // italic that it doesn't have.
  const upright = `${name}:wght@${WEIGHTS.join(";")}`;
  const slanted = `${name}:ital,wght@${WEIGHTS.map((w) => `1,${w}`).join(";")}`;
  const wanted = c.req.query("italic") === "1" ? [slanted, upright] : [upright];
  for (const query of wanted) {
    const css = await fetch(`${GOOGLE}?family=${query}${text}`);
    if (!css.ok) {
      await css.body?.cancel();
      continue;
    }
    const faces = [...(await css.text()).matchAll(FACE_RE)].map(([, weight, url]) => ({ off: Math.abs(+weight - asked), url }));
    const file = faces.sort((a, b) => a.off - b.off)[0]?.url;
    if (!file) continue;
    const font = await fetch(file);
    if (!font.ok || !font.body) break;
    return c.body(font.body, 200, {
      "Content-Type": "font/ttf",
      "Cache-Control": "public, max-age=604800",
      "X-Font-Italic": query === slanted ? "1" : "0",
    });
  }
  return c.text("font not found", 404);
}
