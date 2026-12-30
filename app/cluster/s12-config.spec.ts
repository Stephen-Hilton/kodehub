// UI improvements, sections 12 and 14: the Configuration graph, and test schedules in each
// node's own lightbox.
import { expect, test, type Locator, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

type Cy = import("cytoscape").Core;
const cfg = (page: Page) => page.evaluate(() => {
  const c = (window as unknown as { __kodehubConfigCy?: Cy }).__kodehubConfigCy;
  if (!c) return [];
  return c.nodes().map((n) => ({ id: n.id(), x: Math.round(n.position().x), y: Math.round(n.position().y) }));
});
const open = (page: Page, id: string) => page.getByTestId(`cfg-${id}`).dispatchEvent("click");

/** Nothing in a lightbox head sits on anything else. */
async function headClear(box: Locator) {
  const parts = box.locator(".pop-head > *:visible");
  const n = await parts.count();
  const rs = [];
  for (let i = 0; i < n; i++) rs.push(await parts.nth(i).boundingBox());
  for (let i = 0; i < rs.length; i++) for (let j = i + 1; j < rs.length; j++) {
    const a = rs[i]!, b = rs[j]!;
    const overlap = a.x < b.x + b.width - 1 && b.x < a.x + a.width - 1 && a.y < b.y + b.height - 1 && b.y < a.y + a.height - 1;
    expect(overlap, `head parts ${i} and ${j}`).toBe(false);
  }
}

test.beforeEach(async ({ page }) => {
  // the default chain (dev, test, qa, preprod, prod), whatever an earlier run left behind
  for (const k of ["environments", "test_node_schedules", "test_on_update"]) {
    await page.request.delete(`/api/scopes/project:${project}/settings/${k}`, { headers: { authorization: `Bearer ${token}`, "x-kodehub-project": project } });
  }
  await signIn(page);
  await page.goto("/");
  await page.evaluate((p) => { localStorage.removeItem(`kodehub.layout.config.${p}.boxes`); localStorage.setItem("kodehub.screen", "configuration"); }, project);
  await page.reload();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  await expect.poll(async () => (await cfg(page)).length).toBeGreaterThan(10);
  await expect.poll(async () => (await cfg(page)).map((n) => n.id)).toContain("env:preprod");
});

test("the graph: project by name, Agents and Ephemeral containers parents, no test schedule node, a full legend", async ({ page }) => {
  await expect.poll(async () => (await cfg(page)).map((n) => n.id)).toContain("ctr:rust");
  const ids = (await cfg(page)).map((n) => n.id);
  expect(ids).toContain("agents");
  expect(ids).toContain("ephemeral");
  expect(ids).toContain("ctr:rust");
  expect(ids).toContain("ctr:build");
  for (const g of ["environments", "data", "users", "credentials"]) expect(ids).toContain(g);
  expect(ids.some((i) => i.startsWith("releases"))).toBe(false);
  expect(ids.some((i) => i === "schedules" || i.startsWith("sched"))).toBe(false);
  await expect(page.getByTestId("cfg-project")).toHaveText("Project");
  const legend = page.getByTestId("config-legend");
  for (const t of ["project", "agents", "ephemeral containers", "external agents", "environments", "data storage", "users", "credentials"]) await expect(legend).toContainText(t);
  expect(await legend.evaluate((e) => parseFloat(getComputedStyle(e).fontSize))).toBeGreaterThanOrEqual(12);
  await shot(page, "s12-graph.png");
});

test("every lightbox names its type with an icon, and nothing in it overlaps", async ({ page }) => {
  for (const [id, title] of [["git", "Data storage: Git sync"], ["backup", "Data storage: Backups"], ["storage", "Data storage: Object store"], ["mcp", "Agents: External agents"],
    ["credentials", "Credentials"], ["users", "Users"], ["environments", "Environments"], ["ctr:rust", "Ephemeral container: rust"], ["env:dev", "Environment: DEV"], ["project", "Project: "]] as const) {
    await open(page, id);
    const box = page.locator(".popover").last();
    await expect(box.getByTestId("cfg-title")).toContainText(title);
    await expect(box.getByTestId("cfg-title").locator("svg")).toHaveCount(1);
    await headClear(box);
    if (id === "git") {
      // the select sits beside or below its label, never on it
      const row = box.getByTestId("setting-git_sync_granularity");
      const label = (await row.locator(".setting-label").boundingBox())!;
      const sel = (await row.locator("select").boundingBox())!;
      const overlap = label.x < sel.x + sel.width && sel.x < label.x + label.width && label.y < sel.y + sel.height && sel.y < label.y + label.height;
      expect(overlap).toBe(false);
      await shot(page, "s12-git.png");
    }
    if (id === "env:dev") {
      await expect(box.getByTestId("env-fields")).toContainText("Running now");
      await expect(box.getByTestId("env-fields")).toContainText("Promotes to");
      await expect(box.getByTestId("env-fields")).toContainText("TEST");
      await shot(page, "s12-env.png");
    }
    if (id === "ctr:rust") await shot(page, "s12-container.png");
    await page.keyboard.press("Escape");
  }
});

test("the environment chain can lose pre-prod and get it back", async ({ page }) => {
  await open(page, "env:preprod");
  page.once("dialog", (d) => d.accept());
  await page.getByTestId("env-remove").click();
  await expect.poll(async () => (await cfg(page)).map((n) => n.id)).not.toContain("env:preprod");
  await page.keyboard.press("Escape");
  await open(page, "environments");
  await page.getByTestId("env-add-name").fill("preprod");
  await page.getByTestId("env-add-last").click();
  await page.getByTestId("env-up-preprod").click();
  await expect(page.getByTestId("env-row-prod")).toContainText("from PREPROD");
  await expect.poll(async () => (await cfg(page)).map((n) => n.id)).toContain("env:preprod");
  const envs = (await cfg(page)).filter((n) => n.id.startsWith("env:")).map((n) => n.id);
  expect(envs).toEqual(["env:dev", "env:test", "env:qa", "env:preprod", "env:prod"]);
});

test("the layout is a star: the project in the middle, every box around it, and nothing overlaps (D-192)", async ({ page }) => {
  await page.getByTestId("cfg-layout-menu").click();
  await expect(page.getByTestId("cfg-layout-star")).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("cfg-layout-menu").click();
  const look = () => page.evaluate(() => {
    const c = (window as unknown as { __kodehubConfigCy: Cy }).__kodehubConfigCy;
    const box = (n: import("cytoscape").NodeSingular) => { const b = n.renderedBoundingBox({ includeOverlays: false }); return { id: n.id(), x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2 }; };
    return { w: c.width(), h: c.height(), tops: c.nodes().filter((n) => n.parent().empty()).map((n) => box(n as never)) };
  });
  const star = async () => {
    const { w, h, tops } = await look();
    const p = tops.find((t) => t.id === "project")!, mid = { x: (p.x1 + p.x2) / 2, y: (p.y1 + p.y2) / 2 };
    // in the middle of the canvas, give or take
    expect(Math.abs(mid.x - w / 2)).toBeLessThan(w * 0.15); expect(Math.abs(mid.y - h / 2)).toBeLessThan(h * 0.15);
    const at = tops.filter((t) => t.id !== "project").map((t) => ({ x: (t.x1 + t.x2) / 2 - mid.x, y: (t.y1 + t.y2) / 2 - mid.y }));
    expect(at.some((a) => a.x < 0) && at.some((a) => a.x > 0) && at.some((a) => a.y < 0) && at.some((a) => a.y > 0)).toBe(true);
    for (const a of tops) for (const b of tops) if (a.id < b.id) expect(a.x2 <= b.x1 || b.x2 <= a.x1 || a.y2 <= b.y1 || b.y2 <= a.y1, `${a.id} ${b.id}`).toBe(true);
  };
  await star();
  // no box is under the buttons at the top right
  const tools = (await page.locator(".config-tools").boundingBox())!, canvas = (await page.locator(".config-canvas").boundingBox())!;
  for (const t of (await look()).tops) expect(canvas.x + t.x2 <= tools.x || canvas.y + t.y1 >= tools.y + tools.height, t.id).toBe(true);
  await shot(page, "s12-star.png");
  // another layout and back
  await page.getByTestId("cfg-layout-menu").click();
  await page.getByTestId("cfg-layout-td").click();
  await page.waitForTimeout(800);
  expect((await cfg(page)).find((n) => n.id === "agents")!.y).toBeGreaterThan((await cfg(page)).find((n) => n.id === "project")!.y);
  await page.getByTestId("cfg-layout-star").click();
  await page.waitForTimeout(800);
  await star();
});

test("layout: left to right, a moved node keeps its place after a change, saved positions come back", async ({ page }) => {
  await page.getByTestId("cfg-layout-menu").click();
  await page.getByTestId("cfg-layout-lr").click();
  await page.waitForTimeout(500);
  const lr = await cfg(page);
  const p = lr.find((n) => n.id === "project")!, a = lr.find((n) => n.id === "agents")!;
  expect(a.x).toBeGreaterThan(p.x);
  await page.getByTestId("cfg-layout-menu").click();
  await page.getByTestId("cfg-layout-save").locator("input").check();
  // move a node, as a drag would, and save it
  await page.evaluate(() => {
    const c = (window as unknown as { __kodehubConfigCy: Cy }).__kodehubConfigCy;
    const n = c.getElementById("git"); n.position({ x: n.position().x + 140, y: n.position().y + 90 }); n.emit("dragfree");
  });
  const moved = (await cfg(page)).find((n) => n.id === "git")!;
  // a change to the graph (a new environment) does not reset it
  await open(page, "environments");
  await page.getByTestId("env-add-name").fill("dr");
  await page.getByTestId("env-add-last").click();
  await expect.poll(async () => (await cfg(page)).map((n) => n.id)).toContain("env:dr");
  expect((await cfg(page)).find((n) => n.id === "git")).toEqual(moved);
  await shot(page, "s12-layout.png");
  // and it comes back after a reload
  await page.reload();
  await expect.poll(async () => (await cfg(page)).find((n) => n.id === "git")).toEqual(moved);
  // tidy up: the extra environment goes again
  await open(page, "env:dr");
  page.once("dialog", (d) => d.accept());
  await page.getByTestId("env-remove").click();
  await expect.poll(async () => (await cfg(page)).map((n) => n.id)).not.toContain("env:dr");
});

test("test schedules live in each node's lightbox: project levels, a container's own timer, test on update", async ({ page }) => {
  await page.getByTestId("project-home").click();
  const pl = page.getByTestId("project-lightbox");
  const sec = pl.getByTestId("test-schedule");
  await expect(sec).toBeVisible();
  await expect(sec.getByTestId("test-schedule-mode").locator("option:checked")).toHaveText(/Project default · every 1 day/);
  await expect(sec.getByTestId("test-level-defaults")).toContainText("Containers");
  await expect(sec.getByTestId("test-parent-counts")).toBeChecked();
  // plain level names, no "from default", no single-option level pickers
  await expect(pl).not.toContainText("from default");
  await sec.scrollIntoViewIfNeeded();
  await shot(page, "s14-project.png");
  await page.keyboard.press("Escape");
  // a container: its own timer, saved and cleared again
  await page.getByTestId("tab-map").click();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __kodehubCy?: Cy }).__kodehubCy?.nodes().length ?? 0)).toBeGreaterThan(3);
  await page.evaluate(() => {
    const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
    c.nodes().filter((n) => n.id().startsWith("containers/")).first().emit("tap");
  });
  const box = page.getByTestId("design-node-overlay");
  const ts = box.getByTestId("test-schedule");
  await expect(ts.getByTestId("test-schedule-mode").locator("option:checked")).toHaveText(/Containers default · every 4 hours/);
  await ts.getByTestId("test-schedule-mode").selectOption("every");
  await ts.getByTestId("test-schedule-every").fill("2");
  await ts.getByTestId("test-schedule-unit").selectOption("weeks");
  await ts.getByTestId("test-schedule-save").click();
  await expect(ts.getByTestId("test-schedule-save")).toHaveCount(0);
  await ts.getByTestId("test-on-update").check();
  await expect(ts.getByTestId("test-on-update")).toBeChecked();
  await shot(page, "s14-container.png");
  await ts.getByTestId("test-on-update").uncheck();
  await ts.getByTestId("test-schedule-mode").selectOption("default");
  await ts.getByTestId("test-schedule-save").click();
  await expect(ts.getByTestId("test-schedule-save")).toHaveCount(0);
});
