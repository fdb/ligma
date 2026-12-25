import { test, expect, type Browser, type Page } from "@playwright/test";

const API = "http://127.0.0.1:8787";

let errors: string[];

/** Connections fail and saves are refused on purpose here; anything else
 * on the console is a bug. */
function watch(page: Page) {
  page.on("console", (m) => {
    if (m.type() === "error" && !/Failed to load resource|WebSocket connection/.test(m.text()))
      errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(String(e)));
}

test.beforeEach(({ page }) => {
  errors = [];
  watch(page);
});

test.afterEach(() => {
  expect(errors, `console errors:\n${errors.join("\n")}`).toEqual([]);
});

async function openDocument(page: Page, id: string) {
  await page.goto(`http://localhost:5173/d/${id}`);
  await expect(page.locator("canvas")).toBeVisible();
}

/** A new file holding one rectangle, saved, with its id. */
async function newFile(page: Page): Promise<string> {
  const { id } = await (await page.request.post(`${API}/api/documents`)).json();
  await openDocument(page, id);
  await page.keyboard.press("r");
  const box = (await page.locator("canvas").boundingBox())!;
  await page.mouse.move(box.x + 250, box.y + 200);
  await page.mouse.down();
  await page.mouse.move(box.x + 350, box.y + 280, { steps: 5 });
  await page.mouse.up();
  await page.keyboard.press("Escape");
  await saved(page, id, (nodes) => nodes.length === 1);
  return id;
}

/** Someone else, in a browser of their own. */
async function openSecond(browser: Browser, id: string): Promise<Page> {
  const page = await (await browser.newContext()).newPage();
  watch(page);
  await openDocument(page, id);
  await expect.poll(() => layer(page, "Rectangle 1")).toBeTruthy();
  return page;
}

/** Waits until the server's content is as expected. */
async function saved(page: Page, id: string, ok: (nodes: any[]) => boolean) {
  await expect
    .poll(async () => ok((await (await page.request.get(`${API}/api/documents/${id}`)).json()).nodes), {
      timeout: 15_000,
    })
    .toBe(true);
}

const layer = (page: Page, name: string) =>
  page.evaluate((name) => {
    const engine = (window as any).__engine; // absent while the file loads
    const nodes = engine ? JSON.parse(engine.scene()).nodes : [];
    return nodes.find((n: any) => n.name === name) ?? null;
  }, name);

/** Calls the engine with the rectangle's id as the first argument. */
const edit = (page: Page, method: string, ...args: unknown[]) =>
  page.evaluate(
    ([method, args]) => {
      const engine = (window as any).__engine;
      const { nodes } = JSON.parse(engine.scene());
      engine[method](nodes.find((n: any) => n.name === "Rectangle 1").id, ...args);
    },
    [method, args] as [string, unknown[]],
  );

const addLayer = (page: Page) =>
  page.evaluate(() => {
    const engine = (window as any).__engine;
    engine.set_tool("ellipse");
    engine.pointer_down(500, 300, false, false, false);
    engine.pointer_move(560, 360);
    engine.pointer_up();
  });

test("offline edits blend with what someone else saved meanwhile", async ({ page, browser }) => {
  const id = await newFile(page);
  const other = await openSecond(browser, id);

  await page.context().setOffline(true);
  await edit(page, "set_field", "opacity", 0.5);
  await expect(page.getByRole("button", { name: "Offline" })).toBeVisible({ timeout: 10_000 });

  await edit(other, "set_field", "cornerRadius", 12);
  await addLayer(other);
  await saved(other, id, (nodes) => nodes.length === 2 && nodes[0].cornerRadius === 12);

  await page.context().setOffline(false);
  await saved(page, id, (n) => n.length === 2 && n[0].cornerRadius === 12 && n[0].opacity === 0.5);
  // Both see everything, without anyone reloading and without a question.
  await expect.poll(async () => (await layer(page, "Rectangle 1")).cornerRadius).toBe(12);
  await expect.poll(async () => (await layer(other, "Rectangle 1")).opacity).toBe(0.5);
  await expect(page.getByTestId("conflicts")).toHaveCount(0);

  // Undo only takes back this person's own change.
  await page.evaluate(() => (window as any).__engine.undo());
  await expect.poll(async () => (await layer(page, "Rectangle 1")).opacity).toBe(1);
  expect((await layer(page, "Rectangle 1")).cornerRadius).toBe(12);

  // The offline copy is in the history.
  const history = await (await page.request.get(`${API}/api/documents/${id}/versions`)).json();
  expect(history.filter((e: any) => e.copy)).toHaveLength(1);
  await other.context().close();
});

test("a real conflict keeps the server's side, and mine is one click away", async ({
  page,
  browser,
}) => {
  const id = await newFile(page);
  const other = await openSecond(browser, id);

  await page.context().setOffline(true);
  await edit(page, "set_field", "opacity", 0.5);
  await edit(page, "set_field", "cornerRadius", 4);
  await edit(other, "set_field", "opacity", 0.25);
  await edit(other, "set_field", "cornerRadius", 12);
  await saved(other, id, (nodes) => nodes[0].opacity === 0.25 && nodes[0].cornerRadius === 12);
  await page.context().setOffline(false);

  const list = page.getByTestId("conflicts");
  await expect(list.getByRole("heading")).toHaveText("Merged, 2 conflicts", { timeout: 15_000 });
  await expect(list.getByRole("listitem").filter({ hasText: "Opacity" })).toContainText("50%");
  expect(await layer(page, "Rectangle 1")).toMatchObject({ opacity: 0.25, cornerRadius: 12 });

  const row = (what: string) => list.getByRole("listitem").filter({ hasText: what });
  await row("Opacity").getByRole("button", { name: "Keep mine" }).click();
  await expect(list.getByRole("heading")).toHaveText("Merged, 1 conflict");
  await row("Corner radius").getByRole("button", { name: "Keep theirs" }).click();
  await expect(list).toHaveCount(0);

  await saved(page, id, (nodes) => nodes[0].opacity === 0.5 && nodes[0].cornerRadius === 12);
  await expect.poll(async () => (await layer(other, "Rectangle 1")).opacity).toBe(0.5);
  await other.context().close();
});

test("two people editing at once keep each other's work", async ({ page, browser }) => {
  const id = await newFile(page);
  const other = await openSecond(browser, id);
  // Saved within the same moment, so one of the two is refused at first.
  await Promise.all([edit(page, "set_field", "opacity", 0.5), edit(other, "set_field", "cornerRadius", 12)]);
  await saved(page, id, (nodes) => nodes[0].opacity === 0.5 && nodes[0].cornerRadius === 12);
  await other.context().close();
});

test("work that never reached the server is back after closing the tab", async ({
  page,
  browser,
}) => {
  const id = await newFile(page);
  // Routing wouldn't stop the save that a closing page still sends.
  await page.evaluate(() => {
    const real = window.fetch;
    window.fetch = (url, init) =>
      init?.method === "PUT" ? Promise.reject(new TypeError("offline")) : real(url, init);
  });
  await edit(page, "set_field", "opacity", 0.5);
  await expect(page.getByRole("button", { name: "Offline" })).toBeVisible({ timeout: 10_000 });
  const context = page.context();
  await page.close();

  const other = await openSecond(browser, id);
  expect((await layer(other, "Rectangle 1")).opacity).toBe(1);
  await edit(other, "set_field", "cornerRadius", 12);
  await saved(other, id, (nodes) => nodes[0].cornerRadius === 12);

  const again = await context.newPage();
  watch(again);
  await openDocument(again, id);
  await expect(again.getByRole("status")).toContainText("weren't saved last time are back");
  await saved(again, id, (nodes) => nodes[0].opacity === 0.5 && nodes[0].cornerRadius === 12);

  // Once saved, the draft is gone.
  await expect(again.getByRole("button", { name: "Saved", exact: true })).toBeVisible();
  await again.reload();
  await expect.poll(async () => (await layer(again, "Rectangle 1"))?.opacity).toBe(0.5);
  await expect(again.getByRole("status")).toHaveCount(0);
  await other.context().close();
});

test("version history previews an earlier version and restores it", async ({ page }) => {
  const id = await newFile(page);
  // A second save by the same person would join the first entry.
  const json = await (await page.request.get(`${API}/api/documents/${id}`)).text();
  await page.request.post(`${API}/api/documents/${id}/copies?name=Otter`, {
    headers: { "Content-Type": "application/json" },
    data: json,
  });
  await edit(page, "set_field", "opacity", 0.5);
  await saved(page, id, (nodes) => nodes[0].opacity === 0.5);

  await page.getByRole("button", { name: "File" }).click();
  await page.getByText("Version history…").click();
  const dialog = page.getByRole("dialog", { name: "Version history" });
  await expect(dialog.getByTestId("history-entry").first()).toContainText(/Latest, Guest/);
  const restore = dialog.getByRole("button", { name: "Restore this version" });
  await expect(restore).toBeDisabled();
  await dialog.getByText("Otter's copy before merging").click();
  await expect(dialog.getByTestId("history-preview")).toBeVisible();
  await restore.click();
  await expect(dialog).toHaveCount(0);
  await saved(page, id, (nodes) => nodes[0].opacity === 1);
  await page.evaluate(() => (window as any).__engine.undo());
  await expect.poll(async () => (await layer(page, "Rectangle 1")).opacity).toBe(0.5);
});

test("history only answers for entries of that file", async ({ page }) => {
  const missing = `${API}/api/documents/doesnotexist1/versions`;
  expect((await page.request.get(missing)).status()).toBe(404);
  const id = await newFile(page);
  const bad = await page.request.get(`${API}/api/documents/${id}/versions/..%2Fsecret`);
  expect(bad.status()).toBe(404);
});
