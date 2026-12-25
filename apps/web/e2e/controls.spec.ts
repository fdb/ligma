import { test, expect, type Page } from "@playwright/test";

const API = "http://127.0.0.1:8787";

let errors: string[];

test.beforeEach(async ({ page }) => {
  errors = [];
  page.on("console", (m) => {
    // 404s are expected: a new document has no comments or pictures yet.
    if (m.type() === "error" && !/404/.test(m.text())) errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(String(e)));
  const res = await page.request.post(`${API}/api/documents`);
  const { id } = (await res.json()) as { id: string };
  await page.goto(`/d/${id}`);
  await expect(page.locator("canvas")).toBeVisible();
});

test.afterEach(() => {
  expect(errors, `console errors:\n${errors.join("\n")}`).toEqual([]);
});

const scene = (page: Page) => page.evaluate(() => JSON.parse((window as any).__engine.scene()));
const layer = async (page: Page, i = 0) => (await scene(page)).nodes[i];
const panel = (page: Page) => page.getByTestId("properties");

async function at(page: Page, x: number, y: number) {
  const box = (await page.locator("canvas").boundingBox())!;
  return [box.x + x, box.y + y] as const;
}

async function drag(page: Page, x1: number, y1: number, x2: number, y2: number) {
  await page.mouse.move(...(await at(page, x1, y1)));
  await page.mouse.down();
  await page.mouse.move(...(await at(page, x2, y2)), { steps: 8 });
  await page.mouse.up();
}

async function rect(page: Page, x: number, y: number, size = 80) {
  await page.keyboard.press("r");
  await drag(page, x, y, x + size, y + size);
}

/** Types into a field of the panel, by its title. */
async function setField(page: Page, title: string, value: string) {
  const input = panel(page).getByLabel(title, { exact: true });
  await input.fill(value);
  await input.press("Enter");
}

test("several layers: shared values show, others say Mixed, and one edit reaches all", async ({
  page,
}) => {
  await rect(page, 200, 200, 80);
  await rect(page, 400, 200, 120);
  await page.keyboard.press("ControlOrMeta+a");
  await expect(panel(page).getByText("2 layers", { exact: true })).toBeVisible();
  const width = panel(page).getByLabel("Width", { exact: true });
  await expect(width).toHaveValue("Mixed");

  await setField(page, "Width", "60");
  await expect(width).toHaveValue("60");
  await panel(page).getByTestId("blend-mode").selectOption("multiply");
  await panel(page).getByTitle("Add shadow").click();
  let { nodes } = await scene(page);
  expect(nodes.map((n: any) => [n.w, n.blendMode, n.shadows.length])).toEqual([
    [60, "multiply", 1],
    [60, "multiply", 1],
  ]);

  // Each edit is one step back, for all layers.
  for (let i = 0; i < 3; i++) await page.keyboard.press("ControlOrMeta+z");
  ({ nodes } = await scene(page));
  expect(nodes.map((n: any) => [n.w, n.blendMode, n.shadows ?? []])).toEqual([
    [80, "normal", []],
    [120, "normal", []],
  ]);
});

test("shadows, blur and separate corners change the picture and persist", async ({ page }) => {
  await rect(page, 300, 200, 160);
  await page.keyboard.press("Escape");
  const pixel = async (x: number, y: number) =>
    page.evaluate(
      async ([px, py]) => {
        // The canvas is drawn in the next frame, and has handles until then.
        for (let i = 0; i < 2; i++) await new Promise(requestAnimationFrame);
        const canvas = document.querySelector("canvas")!;
        const dpr = canvas.width / canvas.getBoundingClientRect().width;
        return canvas.getContext("2d")!.getImageData(px * dpr, py * dpr, 1, 1).data[0];
      },
      [x, y],
    );
  const before = await pixel(380, 368);
  const corner = await pixel(303, 203);

  await page.mouse.click(...(await at(page, 380, 280)));
  await panel(page).getByTitle("Add shadow").click();
  await setField(page, "Shadow blur", "20");
  await setField(page, "Shadow offset down", "10");
  await setField(page, "Shadow opacity", "80");
  await panel(page).getByTitle("A radius for each corner").click();
  await setField(page, "Top left radius", "60");
  await page.keyboard.press("Escape");
  await expect.poll(() => pixel(380, 368)).toBeLessThan(before - 20);
  expect(await pixel(303, 203)).not.toBe(corner);

  const n = await layer(page);
  expect(n.shadows).toMatchObject([{ blur: 20, y: 10, opacity: 0.8, inner: false }]);
  expect(n.cornerRadii).toEqual([60, 0, 0, 0]);

  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText("Saved")).toBeVisible();
  await page.reload();
  await expect(page.locator("canvas")).toBeVisible();
  await expect.poll(async () => (await layer(page))?.cornerRadii).toEqual([60, 0, 0, 0]);
});

test("text: a click starts writing, and the panel sets weight and spacing", async ({ page }) => {
  await page.keyboard.press("t");
  await page.mouse.click(...(await at(page, 300, 250)));
  await expect(page.getByTestId("text-editor")).toBeFocused();
  await page.keyboard.type("Hello there");
  await page.keyboard.press("Escape");
  const before = await layer(page);
  expect(before).toMatchObject({ text: "Hello there", textFit: "width" });

  await panel(page).getByTestId("font-weight").selectOption("900");
  await setField(page, "Line height", "200");
  await setField(page, "Letter spacing", "10");
  const n = await layer(page);
  expect(n).toMatchObject({ fontWeight: 900, lineHeight: 2, letterSpacing: 0.1 });
  expect(n.h).toBe(32);
  expect(n.w).toBeGreaterThan(before.w + 15);
});

test("writing: undo, redo, and emoji are whole characters", async ({ page }) => {
  await page.keyboard.press("t");
  await page.mouse.click(...(await at(page, 300, 250)));
  const editor = page.getByTestId("text-editor");
  await expect(editor).toBeFocused();
  await page.keyboard.type("a👨‍👩‍👧b");
  await page.keyboard.press("Backspace");
  await page.keyboard.press("Backspace");
  await expect(editor).toHaveText("a");
  await page.keyboard.press("ControlOrMeta+z");
  await expect(editor).toHaveText("a👨‍👩‍👧b");
  await page.keyboard.press("ControlOrMeta+Shift+z");
  await expect(editor).toHaveText("a");

  // Bold on what comes after an emoji lands on the right characters.
  await page.keyboard.type("👍 bold");
  for (let i = 0; i < 4; i++) await page.keyboard.press("Shift+ArrowLeft");
  await page.keyboard.press("ControlOrMeta+b");
  await page.keyboard.press("Escape");
  const n = await layer(page);
  expect(n.text).toBe("a👍 bold");
  expect(n.spans).toMatchObject([{ start: 3, len: 4, bold: true }]);
});

test("keyboard: stacking, opacity, siblings, parents, and leaving a drag", async ({ page }) => {
  await rect(page, 200, 200);
  await rect(page, 300, 200);
  await rect(page, 400, 200);
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.press("Shift+H");
  expect((await layer(page)).x).toBeGreaterThan((await layer(page, 2)).x);
  await page.keyboard.press("Shift+H");
  await page.keyboard.press("Escape");
  await page.mouse.click(...(await at(page, 440, 240)));
  const names = async () => (await scene(page)).nodes.map((n: any) => n.name.slice(-1)).join("");
  await page.keyboard.press("ControlOrMeta+[");
  expect(await names()).toBe("132");
  await page.keyboard.press("[");
  expect(await names()).toBe("312");
  await page.keyboard.press("]");
  expect(await names()).toBe("123");

  const selected = async () => (await scene(page)).selection;
  const last = await selected();
  await page.keyboard.press("5");
  await page.keyboard.press("3");
  expect((await layer(page, 2)).opacity).toBeCloseTo(0.53);
  await page.keyboard.press("Tab");
  expect(await selected()).not.toEqual(last);
  await page.keyboard.press("Shift+Tab");
  expect(await selected()).toEqual(last);

  await page.keyboard.press("ControlOrMeta+a");
  expect(await selected()).toHaveLength(3);
  await page.keyboard.press("ControlOrMeta+g");
  const group = await selected();
  await page.keyboard.press("Enter");
  expect(await selected()).toHaveLength(3);
  await page.keyboard.press("Shift+Enter");
  expect(await selected()).toEqual(group);

  // Escape puts back what is being dragged.
  const { x } = await layer(page);
  await page.mouse.move(...(await at(page, 240, 240)));
  await page.mouse.down();
  await page.mouse.move(...(await at(page, 300, 300)), { steps: 5 });
  expect((await layer(page)).x).not.toBe(x);
  await page.keyboard.press("Escape");
  await page.mouse.up();
  expect((await layer(page)).x).toBe(x);
});

test("styles copy from one layer to another; paste in place keeps the spot", async ({ page }) => {
  await rect(page, 200, 200);
  await panel(page).getByTitle("Add shadow").click();
  await setField(page, "Corner radius", "12");
  await page.keyboard.press("Escape");
  await page.mouse.click(...(await at(page, 240, 240)));
  await page.keyboard.press("ControlOrMeta+Alt+c");
  await rect(page, 400, 200);
  await page.keyboard.press("ControlOrMeta+Alt+v");
  expect(await layer(page, 1)).toMatchObject({ cornerRadius: 12, shadows: [{ inner: false }] });

  await page.keyboard.press("ControlOrMeta+c");
  await page.keyboard.press("ControlOrMeta+Shift+v");
  const [, b, c] = (await scene(page)).nodes;
  expect([c.x, c.y]).toEqual([b.x, b.y]);
});

test("frames start from a list of sizes", async ({ page }) => {
  await page.keyboard.press("f");
  await panel(page).getByRole("button", { name: /^A4/ }).first().click();
  const frame = await layer(page);
  expect(frame).toMatchObject({ kind: "frame", w: 595, h: 842 });
  await expect(panel(page).getByTitle("Frame size")).toBeVisible();
});

test("shift-click in the layers list selects the rows between", async ({ page }) => {
  for (const x of [150, 250, 350, 450]) await rect(page, x, 200);
  const rows = page.getByTestId("layers").locator("[data-layer]");
  await rows.nth(0).click();
  await rows.nth(2).click({ modifiers: ["Shift"] });
  expect((await scene(page)).selection).toHaveLength(3);
  await rows.nth(1).click({ modifiers: ["ControlOrMeta"] });
  expect((await scene(page)).selection).toHaveLength(2);
});
