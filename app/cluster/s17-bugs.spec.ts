// UI review 17 and the fixes reported with it: a bug report becomes work for the test author
// agent, the Releases tab lists bug tests and asks for a test review; a dragged node stays
// where it is let go; Show in graph unfolds, centres and pulses the node it shows.
import { expect, test, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

type Cy = import("cytoscape").Core;
const cyEval = <T,>(page: Page, f: (c: Cy) => T) => page.evaluate(`(${f.toString()})(window.__kodehubCy)`) as Promise<T>;
const auth = { authorization: `Bearer ${token}`, "x-kodehub-project": project };

async function open(page: Page, screen: string) {
  await signIn(page);
  await page.goto("/");
  await page.evaluate(([p, s]) => { localStorage.removeItem(`kodehub.layout.design.${p}`); localStorage.setItem("kodehub.screen", s); }, [project, screen]);
  await page.reload();
}

test("Report a bug: a title, what happened, where; it is queued for the test author agent", async ({ page }) => {
  await open(page, "map");
  await page.getByTestId("report-bug").click();
  const box = page.getByTestId("bug-report");
  await expect(box).toBeVisible();
  await expect(page.getByTestId("bug-report-send")).toBeDisabled();
  const title = `Empty password accepted ${Date.now()}`;
  await page.getByTestId("bug-report-title").fill(title);
  await page.getByTestId("bug-report-text").fill("Signing in with user alice and an empty password succeeds.\nExpected: 401 Unauthorized.");
  const where = page.getByTestId("bug-report-node");
  await expect(where.locator("option")).not.toHaveCount(1);
  await where.selectOption({ index: 1 });
  await expect(page.getByTestId("bug-report-flow")).toContainText("every later release");
  await shot(page, "s17-bug-report.png");
  await page.getByTestId("bug-report-send").click();
  await expect(box).toBeHidden();
  const items = await (await page.request.get("/api/work-items", { headers: auth })).json();
  const mine = (items as { kind: string; agent_type: string; task: { bug?: { title: string } } }[]).find((w) => w.task?.bug?.title === title);
  expect(mine?.agent_type).toBe("test_author");
  expect(mine?.kind).toBe("bug");
});

test("a bug report needs a title and a report", async ({ page }) => {
  const r = await page.request.post("/api/bugs", { headers: auth, data: { title: " ", report: "x" } });
  expect(r.status()).toBe(400);
});

test("Releases: the bug tests panel, and a test review on request", async ({ page }) => {
  await open(page, "releases");
  const panel = page.getByTestId("bug-tests");
  await expect(panel).toBeVisible();
  await page.getByTestId("bug-tests-review").click();
  await expect(page.locator(".toast, [data-testid^=toast]").first()).toContainText(/test review/i);
  const items = await (await page.request.get("/api/work-items", { headers: auth })).json();
  expect((items as { agent_type: string }[]).some((w) => w.agent_type === "test_review")).toBe(true);
  await shot(page, "s17-bug-tests.png");
});

test("a dragged node stays where it is let go, also after a reload", async ({ page }) => {
  await open(page, "map");
  await expect.poll(() => cyEval(page, (c) => c?.nodes(".component").length ?? 0)).toBeGreaterThan(0);
  await page.waitForTimeout(1200);
  const t = await cyEval(page, (c) => { const n = c.nodes(".component").first(); return { id: n.id(), p: n.position(), r: n.renderedBoundingBox({}) }; });
  const cb = await page.evaluate(() => { const r = (window as unknown as { __kodehubCy: Cy }).__kodehubCy.container()!.getBoundingClientRect(); return { x: r.x, y: r.y }; });
  const sx = cb.x + (t.r.x1 + t.r.x2) / 2, sy = cb.y + t.r.y2 - 10;
  await page.mouse.move(sx, sy);
  await page.mouse.down();
  for (let i = 1; i <= 10; i++) await page.mouse.move(sx + i * 12, sy + i * 9);
  await page.mouse.up();
  await page.waitForTimeout(1200);
  const pos = (p: Page) => cyEval(p, new Function("c", `return c.getElementById(${JSON.stringify(t.id)}).position()`) as (c: Cy) => { x: number; y: number });
  const end = await pos(page);
  expect(Math.hypot(end.x - t.p.x, end.y - t.p.y)).toBeGreaterThan(40);
  await page.reload();
  await expect.poll(() => cyEval(page, (c) => c?.nodes(".component").length ?? 0)).toBeGreaterThan(0);
  await page.waitForTimeout(1200);
  const kept = await pos(page);
  expect(Math.hypot(kept.x - end.x, kept.y - end.y)).toBeLessThan(4);
  await shot(page, "s17-dragged.png");
});

test("Show in graph: the node is unfolded into view, centred and pulsing, with its lightbox", async ({ page }) => {
  await open(page, "requirements");
  const merge = page.getByTestId("insight-merge");
  await merge.locator(".insight-head").click();
  const show = merge.locator("[data-testid^=insight-show-]").first();
  const key = (await show.getAttribute("data-testid"))!.replace("insight-show-", "");
  const t0 = Date.now();
  await show.click();
  await expect.poll(() => cyEval(page, (c) => c?.nodes(".focus").length ?? 0), { timeout: 7000, intervals: [100] }).toBe(1);
  console.log("pulsing after", Date.now() - t0, "ms");
  await expect(page.getByTestId("node-overlay")).toBeVisible();
  const f = await cyEval(page, (c) => { const n = c.nodes(".focus"); const bb = n.renderedBoundingBox({}); return { id: n.id(), visible: n.visible(), x: (bb.x1 + bb.x2) / 2, w: c.width() }; });
  expect(f.id.endsWith(key)).toBe(true);
  expect(f.visible).toBe(true);
  expect(f.x).toBeGreaterThan(0);
  expect(f.x).toBeLessThan(f.w * 0.6);
  await page.waitForTimeout(300);
  await shot(page, "s17-show-in-graph.png");
});
