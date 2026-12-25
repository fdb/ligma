// Draws background.svg at one and two pixels per point, with the app's own
// font. Needs Playwright: run it from apps/web with `node ../desktop/mac/dmg/render.mjs`.
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
const { chromium } = createRequire(`${process.cwd()}/`)("playwright");

const file = (path) => new URL(path, import.meta.url);
const font = readFileSync(file("../../../../crates/ligma-render/fonts/HankenGrotesk.ttf")).toString("base64");
const browser = await chromium.launch();
for (const [scale, name] of [[1, "background.png"], [2, "background@2x.png"]]) {
  const page = await browser.newPage({ viewport: { width: 660, height: 420 }, deviceScaleFactor: scale });
  await page.setContent(`<style>
    @font-face { font-family: "Hanken Grotesk"; font-weight: 100 900; src: url(data:font/ttf;base64,${font}) }
    body { margin: 0 } svg { display: block }
  </style>${readFileSync(file("background.svg"), "utf8")}`);
  await page.evaluate(() => document.fonts.ready);
  await page.screenshot({ path: file(name).pathname });
}
await browser.close();
