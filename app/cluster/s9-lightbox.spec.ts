// UI improvements, sections 9–10: lightboxes, and the Requirements tab's maintenance lists.
import { expect, test, type Page } from "@playwright/test";
import { project, shot, signIn } from "./session";

type Cy = import("cytoscape").Core;
const tap = (page: Page, match: string) => page.evaluate((m) => {
  const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
  const n = c.nodes().filter((x) => x.id() === m || x.id().endsWith(m) || x.data("label") === m).first();
  n.emit("tap");
  return n.id();
}, match);
const rect = (page: Page, id: string) => page.evaluate((id) => {
  const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
  const b = (c.container() as HTMLElement).getBoundingClientRect();
  const bb = c.getElementById(id).renderedBoundingBox({});
  return { x1: b.left + bb.x1, x2: b.left + bb.x2, y1: b.top + bb.y1, y2: b.top + bb.y2 };
}, id);

test.beforeEach(async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.evaluate((p) => { localStorage.removeItem(`kodehub.layout.design.${p}`); localStorage.setItem("kodehub.screen", "map"); }, project);
  await page.reload();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __kodehubCy?: Cy }).__kodehubCy?.nodes(".symbol").length ?? 0)).toBeGreaterThan(3);
});

test("a context, container or component lightbox reads 'Type: Name' and offers only its own actions", async ({ page }) => {
  await tap(page, "Authentication");
  const ctx = page.getByTestId("design-node-overlay");
  await expect(ctx.getByTestId("design-node-title")).toHaveText(/^Context: Authentication/);
  await expect(ctx.getByTestId("node-add_child")).toHaveText("Add a container");
  await expect(ctx.getByTestId("node-add_test")).toHaveCount(0);
  await shot(page, "s9-context.png");
  await page.keyboard.press("Escape");
  await tap(page, "credential-verification");
  const cmp = page.getByTestId("design-node-overlay");
  await expect(cmp.getByTestId("design-node-title")).toHaveText(/^Component: credential-verification/);
  await expect(cmp.getByTestId("node-add_code")).toBeVisible();
  await expect(cmp.getByTestId("node-add_test")).toHaveText("Add a test");
  await page.keyboard.press("Escape");
  await tap(page, "auth-service");
  await expect(page.getByTestId("design-node-overlay").getByTestId("node-add_test")).toHaveText("Add an integration test");
});

test("the code lightbox: one close button, 'Code: name', pills with help, a Run button, versions open, 'Code'", async ({ page }) => {
  const id = await tap(page, "verify_credentials");
  const box = page.getByTestId("node-overlay");
  await expect(box.getByTestId("np-name")).toHaveText("verify_credentials");
  // opened while the graph may still be settling: it ends up beside its node, not on it
  await page.waitForTimeout(800);
  const n = await rect(page, id);
  const b0 = (await box.boundingBox())!;
  expect(b0.x + b0.width <= n.x1 || n.x2 <= b0.x || b0.y + b0.height <= n.y1 || n.y2 <= b0.y).toBe(true);
  await expect(box.locator(".lb-title")).toContainText("Code: verify_credentials");
  await expect(box.getByRole("button", { name: /close/i })).toHaveCount(1);
  await expect(box.getByTestId("np-env")).toContainText("env: dev");
  await expect(box.getByTestId("run-now")).toBeVisible();
  await expect(box.getByText("Text view")).toHaveCount(0);
  await expect(box.locator(".section-title", { hasText: /^Code/ })).toHaveCount(1);
  // what the health word means
  await box.getByTestId("np-health").hover();
  await expect(page.locator(".hover-help").last()).toContainText(/test/i);
  // a version opens to show its code
  await box.getByTestId("np-version-0").click();
  await expect(box.getByTestId("np-version-body-0")).not.toBeEmpty();
  await shot(page, "s9-code.png");
  // the lightbox moves by its title
  const before = (await box.boundingBox())!;
  const head = (await box.locator(".np-head").boundingBox())!;
  await page.mouse.move(head.x + 10, head.y + head.height - 6);
  await page.mouse.down();
  await page.mouse.move(head.x - 150, head.y + head.height + 40, { steps: 5 });
  await page.mouse.up();
  const after = (await box.boundingBox())!;
  expect(Math.abs(after.x - before.x) + Math.abs(after.y - before.y)).toBeGreaterThan(40);
});

test("a test opens on top of the code lightbox, quickly, without moving the graph", async ({ page }) => {
  await tap(page, "verify_credentials");
  const code = page.getByTestId("node-overlay");
  const first = code.locator("[data-testid^=np-test-]").first();
  await expect(first).toBeVisible();
  const view = await page.evaluate(() => { const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy; return { z: c.zoom(), p: c.pan() }; });
  const t0 = Date.now();
  await first.click();
  const tb = page.getByTestId("test-lightbox");
  await expect(tb.getByTestId("np-name")).toBeVisible();
  expect(Date.now() - t0).toBeLessThan(1500);
  await expect(tb.locator(".lb-title")).toContainText("Test:");
  await shot(page, "s9-test-on-code.png");
  await page.keyboard.press("Escape");
  await expect(tb).toHaveCount(0);
  await expect(code).toBeVisible();
  const still = await page.evaluate(() => { const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy; return { z: c.zoom(), p: c.pan() }; });
  expect(still).toEqual(view);
});

test("a dependency opens beside its node, never on top of it", async ({ page }) => {
  await tap(page, "verify_credentials");
  const box = page.getByTestId("node-overlay");
  await box.locator(".link-item", { hasText: "UserStore::find_user" }).first().click();
  await expect(box.getByTestId("np-name")).toHaveText("UserStore::find_user");
  await page.waitForTimeout(500);
  const id = await page.evaluate(() => (window as unknown as { __kodehubCy: Cy }).__kodehubCy.nodes().filter((n) => n.data("label") === "UserStore::find_user").first().id());
  const n = await rect(page, id);
  const b = (await box.boundingBox())!;
  const overlap = !(b.x + b.width <= n.x1 || n.x2 <= b.x || b.y + b.height <= n.y1 || n.y2 <= b.y);
  expect(overlap).toBe(false);
});

test("a dependency followed: the node it came from, the line between them and the dependency all light up", async ({ page }) => {
  await tap(page, "verify_credentials");
  await page.getByTestId("node-overlay").locator(".link-item", { hasText: "UserStore::find_user" }).first().click();
  const lit = () => page.evaluate(() => {
    const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
    return { to: c.nodes(".focus").map((n) => n.data("label")), from: c.nodes(".focus-from").map((n) => n.data("label")),
      line: c.edges(".focus").map((e) => `${e.source().data("label")}>${e.target().data("label")}`) };
  });
  await expect.poll(lit, { timeout: 7000, intervals: [100] }).toEqual({ to: ["UserStore::find_user"], from: ["verify_credentials"], line: ["verify_credentials>UserStore::find_user"] });
  await shot(page, "s9-dependency-lit.png");
  // and it all goes quiet after a few seconds
  await expect.poll(lit, { timeout: 12000, intervals: [500] }).toEqual({ to: [], from: [], line: [] });
});

test("Requirements: merge candidates open, list every piece, and offer which to keep; the panel is titled", async ({ page }) => {
  await page.getByTestId("tab-requirements").click();
  const merge = page.getByTestId("insight-merge");
  await merge.locator(".insight-head").click();
  const group = merge.locator("[data-testid^=merge-]").filter({ has: page.locator("[data-testid^=merge-keep-]") }).first();
  await expect(group.locator("[data-testid^=merge-keep-]")).toHaveCount(2);
  await expect(group.locator("[data-testid^=insight-show-]")).toHaveCount(2);
  await shot(page, "s10-merge.png");
  await group.locator("[data-testid^=insight-open-]").first().click();
  await expect(page.getByTestId("code-lightbox").getByTestId("np-name")).toBeVisible();
  await page.keyboard.press("Escape");
  // a requirement chosen: the right-hand panel says which
  await page.locator("[data-testid^=attach-]").first().click();
  await expect(page.getByTestId("req-detail-head")).toContainText("Requirement:");
  await shot(page, "s10-req-panel.png");
});
