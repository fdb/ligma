import { test } from "@playwright/test";
test("cold", async ({ page }) => {
  const t0 = Date.now(); const open = new Map<any, string>();
  page.on("console", (m) => console.log("L", Date.now() - t0, m.text().slice(0, 200)));
  page.on("framenavigated", (f) => console.log("L", Date.now() - t0, "nav", f.url()));
  page.on("request", (r) => open.set(r, r.url()));
  page.on("requestfinished", async (r) => { open.delete(r); if (/api/.test(r.url())) console.log("L", Date.now() - t0, r.url(), (await r.response())?.status()); });
  page.on("requestfailed", (r) => { open.delete(r); console.log("L", Date.now() - t0, "FAILED", r.url(), r.failure()?.errorText); });
  await page.goto("/"); console.log("L", Date.now() - t0, "loaded");
  const ok = await page.getByRole("button", { name: "Sign in with Google" }).waitFor({ timeout: 12000 }).then(() => true, () => false);
  console.log("RESULT", ok, Date.now() - t0, ok ? "" : [...open.values()].join(" ") + " BODY " + (await page.evaluate(() => document.body.innerText.slice(0, 300))));
});
