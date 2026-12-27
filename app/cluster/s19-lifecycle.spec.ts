// UI review 18.3 (D-182): expire a node (undone from the timeline, D-186), delete one made by mistake.
import { expect, test, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

type Cy = import("cytoscape").Core;
const auth = { authorization: `Bearer ${token}`, "x-kodehub-project": project };
const labels = (page: Page) => page.evaluate(() => (window as unknown as { __kodehubCy: Cy }).__kodehubCy.nodes().map((n) => n.data("label") as string));
const tap = (page: Page, label: string) => page.evaluate((m) => {
  const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
  const n = c.nodes().filter((x) => x.data("label") === m).first();
  n.emit("tap");
  return n.id();
}, label);
const mapNodes = async (page: Page) => (await (await page.request.get("/api/map", { headers: auth })).json()).nodes as { id: string; label: string; level: string; expires_at?: string }[];

test.beforeEach(async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.evaluate((p) => { localStorage.removeItem(`kodehub.layout.design.${p}`); localStorage.setItem("kodehub.screen", "map"); }, project);
  await page.reload();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __kodehubCy?: Cy }).__kodehubCy?.nodes(".symbol").length ?? 0)).toBeGreaterThan(3);
});

test.afterAll(async ({ request }) => {
  // whatever happened above, demo_users is back and no test node is left
  const nodes = (await (await request.get("/api/map", { headers: auth })).json()).nodes as { id: string; label: string }[];
  if (!nodes.some((n) => n.label === "demo_users")) {
    const ev = (await (await request.get("/api/timeline", { headers: auth })).json()).events as { label: string; release: string }[];
    const rel = ev.find((e) => e.label === "0.1.6")!.release;
    const old = (await (await request.get(`/api/map?at=${encodeURIComponent(rel)}`, { headers: auth })).json()).nodes as { id: string; label: string }[];
    const d = old.find((n) => n.label === "demo_users");
    if (d) await request.post("/api/design/nodes/restore", { headers: auth, data: { id: d.id, release: rel } });
  }
  for (const n of nodes.filter((n) => n.label.startsWith("lc_"))) {
    await request.post("/api/design/nodes/delete", { headers: auth, data: { id: n.id, confirm: n.label } });
  }
});

test("a node made by mistake is deleted, after typing its name; one that holds others cannot be", async ({ page }) => {
  const container = (await mapNodes(page)).find((n) => n.level === "container")!;
  const r = await page.request.post("/api/design/nodes", { headers: auth, data: { level: "component", name: "lc_mistake", parent: container.id } });
  expect(r.ok()).toBe(true);
  await page.reload();
  await expect.poll(() => labels(page).catch(() => [])).toContain("lc_mistake");
  await tap(page, "lc_mistake");
  const box = page.getByTestId("design-node-overlay");
  await box.getByTestId("lifecycle-delete").click();
  const form = box.getByTestId("lifecycle-delete-form");
  await expect(form).toContainText("This cannot be undone");
  await expect(box.getByTestId("lifecycle-delete-confirm")).toBeVisible();
  await expect(box.getByTestId("lifecycle-delete-go")).toBeDisabled();
  await box.getByTestId("lifecycle-delete-confirm").fill("lc_mistak");
  await expect(box.getByTestId("lifecycle-delete-go")).toBeDisabled();
  await box.getByTestId("lifecycle-delete-confirm").fill("lc_mistake");
  await shot(page, "s19-delete.png");
  await box.getByTestId("lifecycle-delete-go").click();
  await expect(box).toHaveCount(0);
  await expect.poll(() => labels(page)).not.toContain("lc_mistake");
  expect((await mapNodes(page)).some((n) => n.label === "lc_mistake")).toBe(false);
  // a box that holds others: delete those first
  await tap(page, container.label);
  await page.getByTestId("design-node-overlay").getByTestId("lifecycle-delete").click();
  await expect(page.getByTestId("lifecycle-delete-blocked")).toContainText("delete those first");
  await expect(page.getByTestId("lifecycle-delete-confirm")).toHaveCount(0);
});

test("code is expired, gone from the design; going back to before then brings it back", async ({ page }) => {
  await tap(page, "demo_users");
  const box = page.getByTestId("node-overlay");
  // released code cannot be deleted: a frozen release holds it
  await box.getByTestId("lifecycle-delete").click();
  await expect(box.getByTestId("lifecycle-delete-blocked")).toContainText("expire it instead");
  await box.getByTestId("lifecycle-expire").click();
  await expect(box.getByTestId("lifecycle-expire-form")).toContainText("drag the timeline");
  await shot(page, "s19-expire.png");
  await box.getByTestId("lifecycle-expire-go").click();
  await expect.poll(() => labels(page), { timeout: 10000 }).not.toContain("demo_users");
  await page.waitForTimeout(800);
  // no complaint from a panel still asking about it
  await expect(page.locator(".toast", { hasText: "unknown symbol" })).toHaveCount(0);
  // two changes back (the last is the expiry): there it is, and it can come back
  await page.getByTestId("time-prev").click();
  await expect(page.getByTestId("history-banner")).toContainText("Expired demo_users");
  await page.getByTestId("time-prev").click();
  await expect.poll(() => labels(page), { timeout: 10000 }).toContain("demo_users");
  await page.waitForTimeout(600);
  await tap(page, "demo_users");
  const exp = page.getByTestId("past-node-overlay");
  await expect(exp).toContainText("It expired");
  await shot(page, "s19-undo.png");
  await exp.getByTestId("past-restore").click();
  await expect(page.locator(".toast", { hasText: "is back in the design" })).toBeVisible();
  await page.getByTestId("time-live").click();
  // live again, from the server's own answer: it is back, no longer expired
  await expect.poll(async () => (await mapNodes(page)).some((n) => n.label === "demo_users"), { timeout: 10000 }).toBe(true);
  await expect.poll(() => labels(page), { timeout: 10000 }).toContain("demo_users");
});

test("an expiry set for later holds until then, then takes effect", async ({ page }) => {
  const container = (await mapNodes(page)).find((n) => n.level === "container")!;
  const r = await page.request.post("/api/design/nodes", { headers: auth, data: { level: "component", name: "lc_later", parent: container.id } });
  const id = (await r.json()).id;
  const at = new Date(Date.now() + 4000).toISOString();
  expect((await page.request.post("/api/design/nodes/expire", { headers: auth, data: { id, at } })).ok()).toBe(true);
  expect((await mapNodes(page)).find((n) => n.id === id)?.expires_at).toBeTruthy();
  await page.waitForTimeout(4500);
  expect((await mapNodes(page)).some((n) => n.id === id)).toBe(false);
  // and a person who can only read may not expire anything (no anonymous call either)
  expect((await page.request.post("/api/design/nodes/expire", { data: { id } })).status()).toBe(401);
  // cleanup: an expired node that never was released can still be deleted
  expect((await page.request.post("/api/design/nodes/delete", { headers: auth, data: { id, confirm: "lc_later" } })).ok()).toBe(true);
});
