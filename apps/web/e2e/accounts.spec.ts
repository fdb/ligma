import { execFileSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { test as base, expect, type BrowserContext, type Page, type Request } from "@playwright/test";

const APP = "http://localhost:5173";
const API = "http://127.0.0.1:8787";

// Refused files answer 401/403/404, which the browser logs by itself, and a
// socket the server refuses or drops is part of revoking access.
const EXPECTED = /Failed to load resource.*(401|403|404)|WebSocket connection/;

/** Opens a separate browser, signed in as `account` unless it is null. */
type Person = (account: string | null) => Promise<Page>;

const test = base.extend<{ person: Person }>({
  person: async ({ browser }, use, testInfo) => {
    const errors: string[] = [];
    const waiting = new Set<Request>();
    const failed: string[] = [];
    const contexts: BrowserContext[] = [];
    await use(async (account) => {
      const context = await browser.newContext({ baseURL: APP });
      contexts.push(context);
      const page = await context.newPage();
      page.on("pageerror", (e) => errors.push(String(e)));
      page.on("console", (m) => {
        if (m.type() === "error" && !EXPECTED.test(m.text())) errors.push(m.text());
      });
      page.on("request", (r) => waiting.add(r));
      page.on("requestfinished", (r) => waiting.delete(r));
      page.on("requestfailed", (r) => {
        waiting.delete(r);
        failed.push(`${r.url()} ${r.failure()?.errorText}`);
      });
      page.on("response", (r) => {
        if (r.status() >= 500) failed.push(`${r.url()} ${r.status()}`);
      });
      await page.goto("/");
      if (account) await signIn(page, account);
      return page;
    });
    if (testInfo.status !== testInfo.expectedStatus) {
      const open = [...waiting].map((r) => r.url());
      console.log("Requests without an answer:", open, "failed:", failed, "errors:", errors);
    }
    // Left open, their render loops would slow down every later test.
    await Promise.all(contexts.map((c) => c.close()));
    expect(errors).toEqual([]);
  },
});

async function signIn(page: Page, account: string) {
  await page
    .getByRole("button", { name: /^Sign in (with Google|to keep)/ })
    .first()
    .click();
  await page.getByRole("link", { name: account }).click();
  await expect(page.getByRole("button", { name: "Account", exact: true })).toBeVisible();
}

async function newFile(page: Page): Promise<string> {
  await page.goto("/");
  await page.getByRole("button", { name: /New design file/ }).click();
  await page.waitForURL(/\/d\/[a-z2-7]{16}$/);
  await expect(page.locator("canvas")).toBeVisible();
  return page.url().split("/").pop()!;
}

async function drawRect(page: Page) {
  const box = (await page.locator("canvas").boundingBox())!;
  await page.keyboard.press("r");
  await page.mouse.move(box.x + 250, box.y + 200);
  await page.mouse.down();
  await page.mouse.move(box.x + 400, box.y + 300, { steps: 5 });
  await page.mouse.up();
}

const nodeCount = (page: Page) =>
  page.evaluate(() => {
    const engine = (window as any).__engine; // absent while the file loads
    return engine ? (JSON.parse(engine.scene()).nodes.length as number) : -1;
  });

async function invite(page: Page, email: string, role: "Can edit" | "Can view") {
  await page.getByLabel("Email address").fill(email);
  await page.getByLabel("Access for the new person").selectOption(role);
  await page.getByRole("button", { name: "Invite" }).click();
  await expect(
    page.getByTestId("share-member").filter({ hasText: email.toLowerCase() }),
  ).toBeVisible();
}

test("the sign-in button comes back after a hiccup of the server", async ({ page }) => {
  let asked = 0;
  await page.route("**/api/me", (route) =>
    ++asked === 1 ? route.fulfill({ status: 503 }) : route.continue(),
  );
  await page.goto("/");
  await expect(page.getByRole("button", { name: "Sign in with Google" })).toBeVisible();
  expect(asked).toBe(2);
});

test("sign in, cancel, sign out", async ({ person }) => {
  const page = await person(null);
  await page.getByRole("button", { name: "Sign in with Google" }).click();
  await page.getByRole("link", { name: "cancel" }).click();
  await expect(page.getByRole("alert")).toHaveText("Sign-in was cancelled.");

  await signIn(page, "alice");
  const [cookie] = (await page.context().cookies()).filter((c) => /session/.test(c.name));
  expect(cookie).toMatchObject({ httpOnly: true, sameSite: "Lax" });

  await page.getByRole("button", { name: "Account", exact: true }).click();
  await expect(page.getByText("alice@example.com")).toBeVisible();
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page.getByRole("button", { name: "Sign in with Google" })).toBeVisible();

  // Signing out ends the session itself, not just the cookie.
  const me = await page.request.get(`${APP}/api/me`, {
    headers: { Cookie: `${cookie.name}=${cookie.value}` },
  });
  expect((await me.json()).user).toBeNull();
});

test("a signed-in person's file is private until shared", async ({ person }) => {
  const alice = await person("alice");
  const id = await newFile(alice);
  await alice.getByTestId("doc-name").fill("Secret Plans");
  await alice.getByTestId("doc-name").press("Enter");

  const guest = await person(null);
  await guest.goto(`/d/${id}`);
  await expect(guest.getByText("This file is private")).toBeVisible();

  // No route leaks it or lets a stranger write to it.
  const url = `${API}/api/documents/${id}`;
  const calls = [
    guest.request.get(url),
    guest.request.get(`${url}/meta`),
    guest.request.get(`${url}/comments`),
    guest.request.get(`${url}/ws`),
    guest.request.get(`${url}/sharing`),
    guest.request.put(url, { data: { nodes: [] } }),
    guest.request.patch(url, { data: { name: "Mine now" } }),
    guest.request.post(`${url}/comments`, { data: { x: 0, y: 0, body: "hi" } }),
    guest.request.patch(`${url}/comments/x`, { data: { resolved: true } }),
    guest.request.put(`${url}/sharing`, { data: { link_role: "edit" } }),
    guest.request.put(`${url}/members/eve@example.com`, { data: { role: "edit" } }),
    guest.request.delete(`${url}/members/eve@example.com`),
    guest.request.post(`${url}/claim`, { data: { token: "x" } }),
  ];
  for (const res of await Promise.all(calls)) expect(res.status(), res.url()).toBe(401);
  const lookup = await guest.request.post(`${API}/api/documents/lookup`, { data: { ids: [id] } });
  expect(await lookup.json()).toEqual([]);
  expect(await (await guest.request.get(`${API}/api/documents`)).json()).toEqual([]);

  // Signing in from the file returns to it, still refused.
  await guest.getByRole("button", { name: "Sign in with Google" }).click();
  await guest.getByRole("link", { name: "bob" }).click();
  await expect(guest.getByText("bob@example.com doesn't have access")).toBeVisible();
});

test("invite an editor and a viewer, then revoke live", async ({ person }) => {
  const alice = await person("alice");
  const id = await newFile(alice);
  await drawRect(alice);
  await expect(alice.getByRole("button", { name: "Saved ✓" })).toBeVisible();
  await alice.getByRole("button", { name: "Share" }).click();
  await invite(alice, "Bob@Example.com", "Can edit");
  await invite(alice, "carol@example.com", "Can view");

  // Bob edits; it shows up for Alice, and in Bob's own list.
  const bob = await person("bob");
  await expect(bob.getByRole("link", { name: /Untitled.*Alice/ }).first()).toBeVisible();
  await bob.goto(`/d/${id}`);
  await expect.poll(() => nodeCount(bob)).toBe(1);
  await drawRect(bob);
  await expect(bob.getByRole("button", { name: "Saved ✓" })).toBeVisible();
  await expect.poll(() => nodeCount(alice)).toBe(2);
  await bob.getByRole("button", { name: "Share" }).click();
  await expect(bob.getByText("Alice owns this file")).toBeVisible();
  await bob.keyboard.press("Escape");

  // Carol can look and comment, but every way of editing is off.
  const carol = await person("carol");
  await carol.goto(`/d/${id}`);
  await expect(carol.getByText("View only")).toBeVisible();
  await expect.poll(() => nodeCount(carol)).toBe(2);
  await drawRect(carol);
  await carol.keyboard.press("ControlOrMeta+v");
  await carol.keyboard.press("Delete");
  const box = (await carol.locator("canvas").boundingBox())!;
  await carol.mouse.dblclick(box.x + box.width / 2, box.y + box.height / 2);
  await carol.mouse.click(box.x + box.width / 2, box.y + box.height / 2, { button: "right" });
  await expect(carol.getByText("Bring to front")).toHaveCount(0);
  expect(await nodeCount(carol)).toBe(2);
  const put = await carol.request.put(`${APP}/api/documents/${id}`, { data: { nodes: [] } });
  expect(put.status()).toBe(403);
  const history = await carol.request.get(`${APP}/api/documents/${id}/versions`);
  expect(history.status()).toBe(403);
  const copy = await carol.request.post(`${APP}/api/documents/${id}/copies`, { data: {} });
  expect(copy.status()).toBe(403);
  await carol.keyboard.press("c");
  await carol.getByTestId("comment-catcher").click({ position: { x: 100, y: 100 } });
  await carol.getByTestId("comment-input").fill("Looks good");
  await carol.getByTestId("comment-post").click();
  await carol.getByTestId("comment-pin").click();
  await expect(carol.getByTestId("comment-popover")).toContainText("Carol");
  await expect(carol.getByRole("button", { name: "Resolve" })).toHaveCount(0);

  // Changes reach files that are already open.
  await alice.getByLabel("Access for carol@example.com").selectOption("Can edit");
  await expect(carol.getByRole("button", { name: "Save" })).toBeVisible();
  await alice.getByLabel("Access for bob@example.com").selectOption("Remove");
  await expect(bob.getByText("bob@example.com doesn't have access")).toBeVisible();
  await expect(alice.locator("canvas")).toBeVisible();
});

test("link access: view, edit and off again", async ({ person }) => {
  const alice = await person("alice");
  const id = await newFile(alice);
  await alice.getByRole("button", { name: "Share" }).click();
  await alice.getByLabel("Link access").selectOption("view");
  const guest = await person(null);
  await expect
    .poll(async () => (await guest.request.get(`${API}/api/documents/${id}`)).status())
    .toBe(200);
  await guest.goto(`/d/${id}`);
  await expect(guest.getByText("View only")).toBeVisible();
  // Commenting needs a name.
  await expect(guest.getByTestId("comment-tool")).toHaveCount(0);
  const anon = await guest.request.post(`${API}/api/documents/${id}/comments`, {
    data: { x: 0, y: 0, body: "spam" },
  });
  expect(anon.status()).toBe(401);

  await alice.getByLabel("Link access").selectOption("edit");
  await expect(guest.getByRole("button", { name: "Save" })).toBeVisible();
  await guest.getByTitle("Back to your files").click();
  await expect(guest.getByRole("link", { name: /Untitled/ })).toBeVisible();

  await alice.getByLabel("Link access").selectOption("none");
  await expect
    .poll(async () => (await guest.request.get(`${API}/api/documents/${id}`)).status())
    .toBe(401);
  await guest.reload();
  await expect(guest.getByText("Nothing here yet")).toBeVisible();
});

test("files made before signing in move to the account", async ({ person }) => {
  const page = await person(null);
  const id = await newFile(page);

  // Knowing the link is not enough to take the file over.
  const thief = await person("bob");
  const stolen = await thief.request.post(`${APP}/api/documents/${id}/claim`, {
    data: { token: "guess" },
  });
  expect(stolen.status()).toBe(403);

  await signIn(page, "carol");
  await page.getByRole("button", { name: "Share" }).click();
  await expect(page.getByText("carol@example.com (you)")).toBeVisible();
  // The link had been open to anyone, and the dialog says so.
  await expect(page.getByLabel("Link access")).toHaveValue("edit");
});

test("unclaimed files are deleted after 30 days, and nothing else is", async ({ person }) => {
  test.setTimeout(60_000);
  const guest = await person(null);
  const make = async () => {
    const id = await newFile(guest);
    await drawRect(guest);
    await expect(guest.getByRole("button", { name: "Saved ✓" })).toBeVisible();
    return id;
  };
  const forgotten = await make();
  const recent = await make();
  await expect(guest.getByRole("button", { name: "Sign in to keep this" })).toBeVisible();
  const claimer = await person(null);
  const claimed = await newFile(claimer);
  await signIn(claimer, "alice");
  await claimer.goto("/");
  await expect(claimer.getByRole("link", { name: /Untitled/ }).first()).toBeVisible();

  // Backdate three files, plus one from before accounts (no access row).
  const legacy = `legacy-${Date.now()}`;
  const aged = "datetime('now', '-31 days')";
  // Retried, because the running worker may hold the database lock.
  await expect(async () => {
    execFileSync(
      "npx",
      [
        ...["wrangler", "d1", "execute", "ligma", "--local", "--persist-to", ".wrangler/e2e-state"],
        "--command",
        `INSERT OR IGNORE INTO documents (id, name, updated_at) VALUES ('${legacy}', 'Old', ${aged});
       UPDATE documents SET updated_at = ${aged} WHERE id IN ('${forgotten}', '${claimed}');
       UPDATE documents SET updated_at = datetime('now', '-29 days') WHERE id = '${recent}';`,
      ],
      { cwd: "../worker" },
    );
  }).toPass({ timeout: 40_000 });
  await guest.goto("/");
  await expect(guest.getByRole("link", { name: /last day/ }).first()).toBeVisible();

  const run = await guest.request.get(`${API}/cdn-cgi/handler/scheduled`);
  expect(run.ok()).toBe(true);
  const status = async (page: Page, id: string) =>
    (await page.request.get(`${APP}/api/documents/${id}`)).status();
  expect(await status(guest, forgotten)).toBe(404);
  expect(await status(guest, recent)).toBe(200);
  expect(await status(guest, legacy)).toBe(200);
  expect(await status(claimer, claimed)).toBe(200);
});

test("another site cannot use the session cookie", async ({ person }) => {
  const alice = await person("alice");
  for (const headers of [
    { "Sec-Fetch-Site": "cross-site" },
    { "Sec-Fetch-Site": "same-site" },
    { Origin: "https://evil.example" },
  ]) {
    const res = await alice.request.post(`${APP}/api/documents`, { headers });
    expect(res.status()).toBe(403);
  }
  // Nor can a sign-in link bounce people elsewhere.
  for (const target of ["https://evil.example/", "//evil.example", "/\\evil.example"]) {
    await alice.goto(`/api/auth/google/start?return_to=${encodeURIComponent(target)}`);
    await alice.getByRole("link", { name: "alice" }).click();
    await alice.waitForURL(`${APP}/`);
  }
  // A callback this browser didn't start signs nobody in.
  await alice.goto("/api/auth/google/callback?code=x&state=y");
  await expect(alice.getByRole("alert")).toContainText("didn't work");
});

test("native app: loopback sign-in, bearer token, conflict-safe saves", async ({
  person,
  request,
}) => {
  const verifier = randomBytes(32).toString("base64url");
  const challenge = createHash("sha256").update(verifier).digest("base64url");
  let deliver: (url: URL) => void;
  const callback = new Promise<URL>((r) => (deliver = r));
  const app = createServer((req, res) => {
    if (req.url!.startsWith("/callback")) deliver(new URL(req.url!, "http://127.0.0.1"));
    res.end("You can close this window.");
  });
  await new Promise<void>((r) => app.listen(0, "127.0.0.1", r));
  const { port } = app.address() as { port: number };

  const page = await person(null);
  await page.goto(
    `/api/auth/google/start?native_port=${port}&code_challenge=${challenge}&state=xyz`,
  );
  await page.getByRole("link", { name: "alice" }).click();
  const url = await callback;
  await expect(page.getByText("You can close this window.")).toBeVisible();
  expect(url.searchParams.get("state")).toBe("xyz");
  const code = url.searchParams.get("code");
  // The browser itself was not signed in along the way.
  expect((await (await page.request.get(`${APP}/api/me`)).json()).user).toBeNull();

  const trade = (code_verifier: string) =>
    request.post(`${API}/api/auth/token`, { data: { code, code_verifier } });
  const ok = await trade(verifier);
  const { token, user } = await ok.json();
  expect(user.email).toBe("alice@example.com");
  expect((await trade(verifier)).status()).toBe(400); // single use

  const headers = { Authorization: `Bearer ${token}` };
  const { id } = await (await request.post(`${API}/api/documents`, { headers })).json();
  const doc = `${API}/api/documents/${id}`;
  const first = await request.get(doc, { headers });
  const base = first.headers()["etag"];
  const save = (etag: string) =>
    request.put(doc, { headers: { ...headers, "If-Match": etag }, data: { nodes: [] } });
  const saved = await save(base);
  expect(saved.status()).toBe(204);
  expect((await save(base)).status()).toBe(412); // stale: refused, not overwritten
  expect((await save(saved.headers()["etag"])).status()).toBe(204);

  // Simultaneous saves each get their own version.
  const burst = await Promise.all(
    Array.from({ length: 5 }, () => request.put(doc, { headers, data: { nodes: [] } })),
  );
  expect(new Set(burst.map((r) => r.headers()["etag"])).size).toBe(5);

  app.close();
  await request.post(`${API}/api/auth/logout`, { headers });
  expect((await request.get(doc, { headers })).status()).toBe(401);
});
