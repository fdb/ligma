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
