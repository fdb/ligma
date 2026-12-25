import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { test, expect, type Page } from "@playwright/test";

const API = "http://127.0.0.1:8787";
/** Stands in for the fonts Google would send, so tests work offline. */
const FONT = fileURLToPath(
  new URL("../../../crates/ligma-render/fonts/HankenGrotesk.ttf", import.meta.url),
);

let errors: string[];

test.beforeEach(async ({ page }) => {
  errors = [];
  page.on("console", (m) => {
    if (m.type() === "error" && !/Failed to load resource/.test(m.text())) errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(String(e)));
});

test.afterEach(() => {
  expect(errors, `console errors:\n${errors.join("\n")}`).toEqual([]);
});

const base = { opacity: 1, cornerRadius: 0, text: "", fontSize: 16 };
const solid = (color: string) => [{ color, opacity: 1 }];

async function openDocument(page: Page, nodes: object[]) {
  const res = await page.request.post(`${API}/api/documents`);
  const { id } = (await res.json()) as { id: string };
  const saved = await page.request.put(`${API}/api/documents/${id}`, {
    data: { version: 4, next_id: 100, nodes },
  });
  expect(saved.ok()).toBe(true);
  await page.goto(`/d/${id}`);
  await expect(page.locator("canvas")).toBeVisible();
}

const frame = (id: number, name: string, x: number, children: object[]) => ({
  ...base, id, name, kind: "frame", x, y: 0, w: 200, h: 100, fills: solid("#ffffff"), children,
});
const text = (id: number, x: number, content: string, fontFamily: string) => ({
  ...base, id, name: content, kind: "text", x, y: 10, w: 180, h: 30, fills: solid("#111111"), text: content, fontFamily,
});

test("frames export as the pages of a PDF, with their fonts and pictures", async ({ page }) => {
  const asked: string[] = [];
  await page.route("**/api/fonts/**", async (route) => {
    const url = new URL(route.request().url());
    asked.push(decodeURIComponent(url.pathname.split("/").pop()!) + url.search);
    if (url.pathname.includes("Lora")) {
      await route.fulfill({ path: FONT, contentType: "font/ttf" });
    } else {
      await route.fulfill({ status: 404, body: "font not found" });
    }
  });
  await openDocument(page, [
    frame(1, "Second", 300, [text(2, 310, "One 日 more", "Lora")]),
    frame(3, "First", 0, [text(4, 10, "Hello", "Hanken Grotesk")]),
  ]);

  const waiting = page.waitForEvent("download");
  await page.getByRole("button", { name: "File" }).click();
  await page.getByRole("button", { name: "Export frames to PDF…" }).click();
  const download = await waiting;
  expect(download.suggestedFilename()).toBe("Untitled.pdf");
  const pdf = (await readFile(await download.path())).toString("latin1");
  expect(pdf.startsWith("%PDF-")).toBe(true);
  expect(pdf.match(/\/MediaBox ?\[0 0 200 100\]/g)).toHaveLength(2);

  // Only what the bundled font lacks is fetched, and each file once.
  expect(asked.filter((a) => a.startsWith("Lora"))).toEqual(["Lora?weight=400&italic=0"]);
  expect(asked.some((a) => a.startsWith("Noto Sans SC?chars="))).toBe(true);
  await expect(page.getByRole("status")).toContainText("characters that none of the fonts have");
});

test("a layer exports to PDF from its export settings", async ({ page }) => {
  await openDocument(page, [frame(1, "Card", 0, [text(2, 10, "Hello", "Hanken Grotesk")])]);
  await page.getByTestId("layers").getByText("Card").click();
  await page.getByTitle("Add export").click();
  await page
    .locator("select")
    .filter({ has: page.locator('option[value="pdf"]') })
    .last()
    .selectOption("pdf");
  const waiting = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export Card" }).click();
  expect((await waiting).suggestedFilename()).toBe("Card.pdf");
  await expect(page.getByRole("status")).toHaveCount(0);
});

test("a PDF comes in as frames with editable text, and damaged ones say so", async ({ page }) => {
  // Google Fonts has the first font, and nobody has the second.
  const asked: string[] = [];
  await page.route("https://fonts.googleapis.com/**", async (route) => {
    asked.push(route.request().url());
    const known = route.request().url().includes("Kalam");
    await route.fulfill({ status: known ? 200 : 400, contentType: "text/css", body: "" });
  });
  await openDocument(page, []);
  const pick = async (name: string, buffer: Buffer) => {
    await page.getByRole("button", { name: "File" }).click();
    await page.getByRole("button", { name: "Import SVG, PDF or Illustrator…" }).click();
    await page.getByTestId("artwork-input").setInputFiles({ name, mimeType: "application/pdf", buffer });
  };
  const font = (name: string) => `<< /Type /Font /Subtype /Type1 /BaseFont /${name} >>`;
  await pick(
    "Poster.ai",
    pdf(
      [
        "1 0 0 rg 20 20 40 40 re f 0 g BT /A 12 Tf 20 80 Td (Hello) Tj ET BT /B 12 Tf 100 20 Td (World) Tj ET q 40 0 0 40 150 50 cm BI /W 1 /H 1 /BPC 8 /CS /RGB ID abc EI Q",
      ],
      `/Font << /A ${font("Kalam-Bold")} /B ${font("NoSuchFont")} >>`,
    ),
  );
  const layers = page.getByTestId("layers");
  await expect(layers.getByText("Poster")).toBeVisible();
  await expect(page.getByRole("status")).toContainText("aren't available: No Such Font.");
  expect(asked.some((url) => url.includes("Kalam"))).toBe(true);
  await layers.getByTitle("Expand").click();
  await expect(layers.getByText("Hello")).toBeVisible();

  const pictures = () => page.evaluate(() => Object.keys((window as any).__ligmaImages).length);
  await expect.poll(pictures).toBe(1);

  await pick("Broken.pdf", Buffer.from("%PDF-1.7 nothing here"));
  await expect(page.getByRole("status")).toContainText("Broken.pdf could not be imported. This PDF is damaged.");
});

test("the pages of a PDF are chosen from previews, on the file list and in a file", async ({ page }) => {
  const colors = ["1 0 0", "0 1 0", "0 0 1", "1 1 0", "0 1 1"];
  const buffer = pdf(colors.map((c) => `${c} rg 0 0 100 100 re f`), "");
  const file = { name: "Deck.pdf", mimeType: "application/pdf", buffer };
  const dialog = page.getByRole("dialog", { name: "Choose pages of Deck" });
  const pages = dialog.getByLabel("Pages");
  const layers = page.getByTestId("layers");

  await page.goto("/");
  await page.getByTestId("open-input").setInputFiles(file);
  await expect(pages).toHaveValue("1-5");
  await expect(dialog.locator("canvas[data-drawn]")).toHaveCount(5);
  const third = await dialog.getByRole("button", { name: "Page 3" }).locator("canvas").evaluate((c) => {
    const { width, height } = c as HTMLCanvasElement;
    const ctx = (c as HTMLCanvasElement).getContext("2d")!;
    return [0.25, 0.75].map((x) => [...ctx.getImageData(width * x, height / 2, 1, 1).data].slice(0, 3));
  });
  expect(third).toEqual([[0, 0, 255], [255, 255, 255]]);

  await pages.fill("2-9");
  await expect(dialog.getByRole("alert")).toHaveText("This file has pages 1 to 5.");
  await expect(dialog.getByRole("button", { name: "Open", exact: false }).last()).toBeDisabled();
  await pages.fill("2-3, 5");
  await expect(dialog.getByRole("button", { pressed: true })).toHaveCount(3);
  await pages.press("Enter");
  await expect(page).toHaveURL(/\/d\//);
  await expect(layers.getByText(/^Page \d$/)).toHaveCount(3);
  await expect(layers.getByText("Page 5")).toBeVisible();
  await expect(page.getByTestId("doc-name")).toHaveValue("Deck");

  // In a file, clicking chooses too, and giving up changes nothing.
  const pick = () => page.getByTestId("artwork-input").setInputFiles(file);
  await pick();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(layers.getByText(/^Page \d$/)).toHaveCount(3);
  await pick();
  await dialog.getByRole("button", { name: "Page 1" }).click();
  await expect(pages).toHaveValue("1");
  await dialog.getByRole("button", { name: "Page 3" }).click({ modifiers: ["Shift"] });
  await expect(pages).toHaveValue("1-3");
  await dialog.getByRole("button", { name: "Page 2" }).click({ modifiers: ["ControlOrMeta"] });
  await expect(pages).toHaveValue("1, 3");
  await dialog.getByRole("button", { name: "Open 2 pages" }).click();
  await expect(layers.getByText(/^Page \d$/)).toHaveCount(5);
});

/** A PDF with a page, 200 by 100, for each drawing. */
function pdf(contents: string[], resources: string) {
  const kids = contents.map((_, i) => `${3 + 2 * i} 0 R`).join(" ");
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    `<< /Type /Pages /Kids [${kids}] /Count ${contents.length} >>`,
    ...contents.flatMap((content, i) => [
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents ${4 + 2 * i} 0 R /Resources << ${resources} >> >>`,
      `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
    ]),
  ];
  let out = "%PDF-1.7\n";
  let xref = `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  objects.forEach((object, i) => {
    xref += `${String(out.length).padStart(10, "0")} 00000 n \n`;
    out += `${i + 1} 0 obj\n${object}\nendobj\n`;
  });
  const trailer = `trailer << /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${out.length}\n%%EOF`;
  return Buffer.from(out + xref + trailer, "latin1");
}
