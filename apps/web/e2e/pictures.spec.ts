import { readFile } from "node:fs/promises";
import { test, expect, type Page } from "@playwright/test";

const API = "http://127.0.0.1:8787";

let errors: string[];

test.beforeEach(async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  errors = [];
  page.on("console", (m) => {
    if (m.type() === "error" && !/Failed to load resource/.test(m.text())) errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(String(e)));
});

test.afterEach(() => {
  expect(errors, `console errors:\n${errors.join("\n")}`).toEqual([]);
});

const shape = (id: number, name: string, kind: string, x: number) => ({
  id, name, kind, x, y: 0, w: 40, h: 40, fills: [{ color: "#ff0000", opacity: 1 }],
  opacity: 1, cornerRadius: 0, text: "", fontSize: 16,
});

async function openDocument(page: Page, nodes: object[]) {
  const { id } = await (await page.request.post(`${API}/api/documents`)).json();
  const saved = await page.request.put(`${API}/api/documents/${id}`, {
    data: { version: 4, next_id: 100, nodes },
  });
  expect(saved.ok()).toBe(true);
  await page.goto(`/d/${id}`);
  await expect(page.locator("canvas")).toBeVisible();
}

const layers = (page: Page) => page.getByTestId("layers");

async function pickMenu(page: Page, menu: string, item: string) {
  await page.getByRole("button", { name: menu, exact: true }).click();
  await page.getByRole("button", { name: item }).click();
}

/** The size of a picture and the color of some of its pixels. */
const look = (page: Page, bytes: Buffer, at: [number, number][]) =>
  page.evaluate(
    async ([b64, at]) => {
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const bmp = await createImageBitmap(new Blob([bytes]));
      const canvas = new OffscreenCanvas(bmp.width, bmp.height);
      const ctx = canvas.getContext("2d")!;
      ctx.drawImage(bmp, 0, 0);
      const colors = at.map(([x, y]) => [...ctx.getImageData(x, y, 1, 1).data]);
      return { size: [bmp.width, bmp.height], colors };
    },
    [bytes.toString("base64"), at] as const,
  );

test("layers export as JPEG on white, several at once", async ({ page }) => {
  await openDocument(page, [shape(1, "Dot", "ellipse", 0), shape(2, "Box", "rect", 60)]);
  await layers(page).getByText("Dot").click();
  await page.getByTitle("Add export").click();
  await page.getByTitle("Format").selectOption("jpg");
  await expect(page.getByTitle("Format")).toHaveValue("jpg");
  await page.getByTitle("Scale").selectOption("2");
  await layers(page).getByText("Box").click({ modifiers: ["ControlOrMeta"] });

  const files = new Map<string, Buffer>();
  page.on("download", async (d) => files.set(d.suggestedFilename(), await readFile(await d.path())));
  await page.getByRole("button", { name: "Export 2 layers" }).click();
  await expect.poll(() => [...files.keys()].sort()).toEqual(["Box.png", "Dot@2x.jpg"]);

  const jpg = files.get("Dot@2x.jpg")!;
  expect([...jpg.subarray(0, 3)]).toEqual([0xff, 0xd8, 0xff]);
  const { size, colors } = await look(page, jpg, [[1, 1], [40, 40]]);
  expect(size).toEqual([80, 80]);
  expect(colors[0].slice(0, 3).every((c) => c > 247)).toBe(true);
  expect(colors[1][0] > 247 && colors[1][1] < 8).toBe(true);
});

test("copied layers and pictures paste, whichever is newest", async ({ page, context }) => {
  await openDocument(page, [shape(1, "Dot", "ellipse", 0)]);
  await layers(page).getByText("Dot").click();
  await pickMenu(page, "Edit", "Copy as PNG");
  await expect(page.getByRole("status")).toContainText("Copied as PNG.");
  await page.keyboard.press("ControlOrMeta+v");
  await expect(layers(page).getByText("Image 1")).toBeVisible();

  // Layers copied from the menu replace the picture, in every tab.
  await layers(page).getByText("Dot").click();
  await pickMenu(page, "Edit", "Copy ⌘C");
  await page.keyboard.press("ControlOrMeta+v");
  await expect(layers(page).getByText("Dot")).toHaveCount(2);
  const other = await context.newPage();
  await openDocument(other, []);
  await other.keyboard.press("ControlOrMeta+v");
  await expect(layers(other).getByText("Dot")).toHaveCount(1);

  const paste = async (text: string) => {
    await other.evaluate((t) => navigator.clipboard.writeText(t), text);
    await other.keyboard.press("ControlOrMeta+v");
  };
  await paste(`<svg viewBox="0 0 40 40"><rect id="Sky" width="40" height="40"/></svg>`);
  await expect(layers(other).getByText(/Sky|Pasted SVG/).first()).toBeVisible();
  await paste("Some words");
  await expect(layers(other).getByText("Some words")).toBeVisible();

  // On Linux the middle button pastes what is selected; here it only pans.
  const before = await layers(other).innerText();
  await other.evaluate(() => getSelection()!.selectAllChildren(document.querySelector("header")!));
  await other.locator("canvas").click({ button: "middle" });
  await other.waitForTimeout(200);
  expect(await layers(other).innerText()).toBe(before);
  await layers(other).getByText("Some words").click();

  // Cutting is one step, and gives the layers back.
  await other.keyboard.press("ControlOrMeta+x");
  await expect(layers(other).getByText("Some words")).toHaveCount(0);
  await other.keyboard.press("ControlOrMeta+v");
  await expect(layers(other).getByText("Some words")).toBeVisible();
});

test("several files are placed at once, large and unusual ones too", async ({ page }) => {
  await openDocument(page, []);
  // Noise doesn't compress, so this is more than the server takes.
  const noise = await page.evaluateHandle(async () => {
    const canvas = new OffscreenCanvas(2400, 1600);
    const ctx = canvas.getContext("2d")!;
    const image = ctx.createImageData(2400, 1600);
    for (let at = 0; at < image.data.length; at += 65536) {
      crypto.getRandomValues(image.data.subarray(at, at + 65536));
    }
    ctx.putImageData(image, 0, 0);
    return canvas.convertToBlob({ type: "image/png" });
  });
  expect(await noise.evaluate((b) => b.size)).toBeGreaterThan(8 * 1024 * 1024);

  // One blue pixel, in a format that the server doesn't store.
  const bmp = Buffer.alloc(58);
  bmp.write("BM");
  [[2, 58], [10, 54], [14, 40], [18, 1], [22, 1], [34, 4]].forEach(([at, v]) => bmp.writeUInt32LE(v, at));
  bmp.writeUInt16LE(1, 26);
  bmp.writeUInt16LE(24, 28);
  bmp[54] = 255;

  const dataTransfer = await noise.evaluateHandle((blob, bmp) => {
    const dt = new DataTransfer();
    dt.items.add(new File([blob], "photo.png", { type: "image/png" }));
    dt.items.add(new File(["no picture"], "notes.png", { type: "image/png" }));
    dt.items.add(new File([new Uint8Array(bmp)], "dot.bmp", { type: "image/bmp" }));
    return dt;
  }, [...bmp]);
  const stored: string[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && r.url().endsWith("/api/assets")) stored.push(r.headers()["content-type"]);
  });
  const box = (await page.locator("canvas").boundingBox())!;
  await page.dispatchEvent("canvas", "drop", {
    dataTransfer,
    clientX: box.x + 400,
    clientY: box.y + 300,
  });
  await expect(page.getByRole("status")).toContainText("notes.png could not be placed. This browser can't read it");
  await expect(layers(page).getByText(/^Image/)).toHaveCount(2);
  expect(stored).toEqual(["image/webp", "image/webp"]);

  // What was larger than the server takes still has its shape.
  const nodes = await page.evaluate(() => {
    const images = (window as any).__ligmaImages as Record<string, HTMLImageElement>;
    return Object.values(images).map((i) => i.naturalWidth / i.naturalHeight);
  });
  expect(nodes.map((r) => r.toFixed(2)).sort()).toEqual(["1.00", "1.50"]);
});
