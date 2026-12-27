// The timeline (D-186) on the deployed hub: a project made for this test, with one release.
import { expect, test, type Page } from "@playwright/test";
import { shot, token } from "./session";

type Cy = import("cytoscape").Core;
interface N { id: string; label: string }
let project = "";
const headers = (p = project) => ({ authorization: `Bearer ${token}`, ...(p ? { "x-kodehub-project": p } : {}) });
const labels = (page: Page) => page.evaluate(() => (window as unknown as { __kodehubCy: Cy }).__kodehubCy.nodes().map((n) => n.data("label") as string));
const tap = (page: Page, label: string) => page.evaluate((m) => {
  (window as unknown as { __kodehubCy: Cy }).__kodehubCy.nodes().filter((x) => x.data("label") === m).first().emit("tap");
}, label);

test.beforeAll(async ({ request }) => {
  const r = await request.post("/api/projects", { headers: headers(""), data: { name: `Timeline check ${Date.now()}` } });
  expect(r.ok(), await r.text()).toBe(true);
  project = (await r.json()).id;
  const s = await request.post("/api/seed", { headers: headers(), data: { path: "examples/auth-poc" } });
  expect(s.ok(), await s.text()).toBe(true);
});
test.afterAll(async ({ request }) => {
  // the project made above, and nothing else
  if (project) await request.delete(`/api/projects/${project}`, { headers: headers("") });
});

test("expire in the only release, go back in time, restore; then drag through the whole history", async ({ page, request }) => {
  const releases = await (await request.get("/api/releases", { headers: headers() })).json();
  expect(releases.length).toBe(1);
  await page.addInitScript(([t, p]) => {
    localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); localStorage.setItem("kodehub.screen", "map");
  }, [token, project]);
  await page.goto("/");
  await expect.poll(() => labels(page).catch(() => [])).toContain("hash_password");
  await expect(page.getByTestId("time-slider")).toBeVisible();
  await page.waitForTimeout(3000);
  for (const [label, overlay] of [["hash_password", "node-overlay"], ["password-hashing", "design-node-overlay"]]) {
    await tap(page, label);
    const box = page.getByTestId(overlay);
    await box.getByTestId("lifecycle-expire").click();
    await box.getByTestId("lifecycle-expire-go").click();
    await expect.poll(() => labels(page)).not.toContain(label);
    // the panel that was open on it does not complain that it is gone
    await expect(page.locator(".toast", { hasText: "unknown symbol" })).toHaveCount(0);
    await page.getByTestId("time-prev").click();
    await expect(page.getByTestId("history-banner")).toContainText(`Expired ${label}`);
    await page.getByTestId("time-prev").click();
    await expect.poll(() => labels(page)).toContain(label);
    await tap(page, label);
    await expect(page.getByTestId("past-state")).toContainText("It expired");
    await shot(page, `s22-past-${label}.png`);
    await page.getByTestId("past-restore").click();
    await expect(page.locator(".toast", { hasText: `${label} is back in the design` })).toBeVisible();
    await page.getByTestId("time-live").click();
    await expect.poll(() => labels(page)).toContain("hash_password");
  }
  const live = (await (await request.get("/api/map", { headers: headers() })).json()).nodes as N[];
  expect(live.filter((n) => ["hash_password", "verify_password", "password-hashing"].includes(n.label)).length).toBe(3);
  // to the very start: an empty project
  const b = (await page.getByTestId("time-track").boundingBox())!;
  await page.mouse.move(b.x + b.width - 1, b.y + 15);
  await page.mouse.down();
  await page.mouse.move(b.x + b.width / 2, b.y + 15, { steps: 5 });
  await expect(page.getByTestId("time-bubble")).toBeVisible();
  await page.mouse.move(b.x, b.y + 15, { steps: 5 });
  await page.mouse.up();
  await expect.poll(() => labels(page)).not.toContain("hash_password");
  await page.getByTestId("time-live").click();
  await expect.poll(() => labels(page)).toContain("hash_password");
  await shot(page, "s22-live.png");
});
