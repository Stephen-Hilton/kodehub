// v0.1 UI: projects (create with a template), in-node badges and overlays, the screens that
// replaced the sidebars, the Design graph (menu, use cases), work, and the Configuration graph.
import { expect, test } from "@playwright/test";
import { signIn } from "./auth";

test.describe.configure({ mode: "serial" });

test("create a project, design it, start the build, configure it, add a use case", async ({ page, request }) => {
  const headers = await signIn(page, request);
  await page.goto("/");
  await expect(page.getByTestId("topnav")).toBeVisible();

  // projects: create one from the master template, with a philosophy and an extra context
  await page.getByTestId("project-switch").selectOption("__all");
  await expect(page.getByTestId("projects-screen")).toBeVisible();
  await page.getByTestId("new-project").click();
  await page.getByTestId("project-name").fill("Shop");
  // a long philosophy: the banner shows it on one line and must not widen the page (it once
  // stretched the map canvas to 30,000px, which made the map lag and its nodes drift off-screen)
  await page.getByTestId("project-philosophy").fill(
    "Checkout is fast and never loses an order. " + "Every principle is written out in full here. ".repeat(80));
  await page.getByTestId("project-template").selectOption("master");
  await page.getByTestId("create-project-submit").click();
  // the new project opens on its map: planned contexts with lifecycle and requirement badges
  await expect(page.getByTestId("mission-banner")).toContainText("never loses an order", { timeout: 30_000 });
  await page.getByTestId("tab-map").click();
  await expect(page.getByTestId("badge-life-contexts/data-platform")).toBeVisible({ timeout: 30_000 });
  await expect(page.getByTestId("badge-reqs-contexts/data-platform")).toContainText("B");
  const canvasFits = () => page.evaluate(() => {
    const c = (window as unknown as { __kodehubCy: import("cytoscape").Core }).__kodehubCy;
    const inView = c.nodes(":visible").filter((n) => { const r = n.renderedPosition(); return r.x > 0 && r.x < c.width() && r.y > 0 && r.y < c.height(); });
    return { fits: c.width() <= window.innerWidth, inView: inView.length, visible: c.nodes(":visible").length };
  });
  expect(await canvasFits()).toEqual(expect.objectContaining({ fits: true }));
  // switching zoom levels keeps every context on screen
  await page.getByTestId("depth-context").click();
  await page.waitForTimeout(500);
  await page.locator('[aria-label="Zoom level"] button').first().click();
  await page.waitForTimeout(500);
  const after = await canvasFits();
  expect(after.fits).toBe(true);
  expect(after.inView).toBe(after.visible);

  // a context with nothing inside it says so
  await expect(page.getByTestId("empty-contexts/data-platform")).toHaveText("empty");

  // pinch (ctrl+wheel) over a badge zooms the map and is kept from the browser's page zoom;
  // over the canvas Cytoscape does the same
  const pinch = (sel: string) => page.evaluate((sel) => {
    const c = (window as unknown as { __kodehubCy: import("cytoscape").Core }).__kodehubCy;
    const el = sel === "canvas" ? c.container()!.querySelector("canvas:last-of-type")! : document.querySelector(sel)!;
    const r = el.getBoundingClientRect();
    const before = c.zoom();
    const ev = new WheelEvent("wheel", { deltaY: -40, ctrlKey: true, cancelable: true, bubbles: true, clientX: r.left + 4, clientY: r.top + 4 });
    const notPrevented = el.dispatchEvent(ev);
    return { prevented: !notPrevented, zoomed: c.zoom() > before };
  }, sel);
  expect(await pinch('[data-testid="badge-life-contexts/data-platform"]')).toEqual({ prevented: true, zoomed: true });
  expect(await pinch("canvas")).toEqual(expect.objectContaining({ prevented: true }));

  // zoomed right in, the badges stay inside the box's rounded corner
  const inside = await page.evaluate(() => {
    const c = (window as unknown as { __kodehubCy: import("cytoscape").Core }).__kodehubCy;
    const n = c.nodes().filter((x) => x.id().endsWith(".data-platform"))[0];
    c.zoom({ level: 3, renderedPosition: n.renderedPosition() });
    return new Promise<{ dx: number; dy: number; r: number }>((res) => requestAnimationFrame(() => requestAnimationFrame(() => {
      const bb = n.renderedBoundingBox({ includeLabels: false, includeOverlays: false });
      const host = c.container()!.getBoundingClientRect();
      const b = document.querySelector('[data-testid="badges-contexts/data-platform"]')!.getBoundingClientRect();
      res({ dx: b.left - host.left - bb.x1, dy: b.top - host.top - bb.y1, r: 14 * c.zoom() });
    })));
  });
  // a point (d, d) in from the corner is inside the arc when d ≥ r·(1 − 1/√2) ≈ 0.29·r
  expect(Math.min(inside.dx, inside.dy)).toBeGreaterThanOrEqual(0.29 * inside.r - 2);
  await page.getByTestId("depth-context").click();
  await page.locator('[aria-label="Zoom level"] button').first().click();
  await page.getByTestId("badge-life-contexts/data-platform").click();
  await expect(page.getByTestId("overlay-lifecycle")).toContainText("Planned");
  await page.keyboard.press("Escape");
  await page.getByTestId("badge-reqs-contexts/data-platform").click();
  await expect(page.getByTestId("cascade")).toContainText("Secrets are encrypted at rest");
  await page.keyboard.press("Escape");

  // there are no side panels for ordinary detail: requirements live on their own screen
  await expect(page.getByTestId("requirements-panel")).toHaveCount(0);
  await page.getByTestId("tab-requirements").click();
  await expect(page.getByTestId("requirements-screen")).toBeVisible();
  await expect(page.getByTestId("philosophy-text")).toHaveValue(/never loses an order/);

  // creating a project starts no agents (UI review 1.7): the build starts when a person says so
  await page.getByTestId("tab-map").click();
  await expect(page.getByTestId("tab-map")).toHaveText("Design");
  await expect(page.getByTestId("start-build")).toBeVisible();
  await page.getByTestId("tab-work").click();
  await expect(page.getByTestId("work-screen")).toBeVisible();
  await page.getByRole("button", { name: "all" }).click();
  await expect(page.locator(".queue-row")).toHaveCount(0);

  // the Design graph (UI review 3.1): right-click a context → add a container
  await page.getByTestId("tab-map").click();
  const rightClick = async (match: string) => {
    await page.waitForTimeout(700); // the map re-fits after it is shown again
    const at = await page.evaluate((m) => {
      const c = (window as unknown as { __kodehubCy: import("cytoscape").Core }).__kodehubCy;
      const n = c.nodes().filter((x) => x.id().endsWith(m))[0];
      const box = c.container()!.getBoundingClientRect();
      const bb = n.renderedBoundingBox({ includeLabels: false });
      return { x: box.left + (bb.x1 + bb.x2) / 2, y: box.top + bb.y2 - 12 };
    }, match);
    await page.mouse.click(at.x, at.y, { button: "right" });
  };
  await rightClick(".data-platform");
  await expect(page.getByTestId("design-menu")).toContainText("Add a container");
  await page.getByTestId("menu-add_child").click();
  await page.getByTestId("design-name").fill("Warehouse");
  await page.getByTestId("design-submit").click();
  await expect.poll(() => page.evaluate(() => (window as any).__kodehubCy.nodes().filter((n: any) => n.id().endsWith(".warehouse")).length), { timeout: 20_000 }).toBe(1);
  // the context is no longer empty; the new container is
  await expect(page.getByTestId("empty-contexts/data-platform")).toHaveCount(0);
  await expect(page.getByTestId("empty-containers/warehouse")).toHaveText("empty");
  // connect the container to another context: a design relationship with a label
  await rightClick(".warehouse");
  await page.getByTestId("menu-connect").click();
  await page.getByTestId("connect-label").fill("stores orders for");
  await page.waitForTimeout(500);
  const web = await page.evaluate(() => {
    const c = (window as any).__kodehubCy;
    const n = c.nodes().filter((x: any) => x.id().endsWith(".web-system"))[0];
    const box = c.container().getBoundingClientRect();
    const bb = n.renderedBoundingBox({ includeLabels: false });
    return { x: box.left + (bb.x1 + bb.x2) / 2, y: box.top + bb.y2 - 12 };
  });
  await page.mouse.click(web.x, web.y);
  await expect.poll(() => page.evaluate(() => (window as any).__kodehubCy.edges(".e-interacts_with").map((e: any) => e.data("label"))), { timeout: 20_000 })
    .toEqual(["stores orders for"]);

  // the requirement pill offers "add requirement"; the philosophy is a link, not printed
  await page.getByTestId("badge-reqs-contexts/data-platform").click();
  await expect(page.getByTestId("cascade")).not.toContainText("never loses an order");
  await expect(page.getByTestId("philosophy-link")).toBeVisible();
  // it opens next to the node, not at its left edge
  const pop = await page.getByTestId("overlay-requirements").boundingBox();
  const nodeRight = await page.evaluate(() => {
    const c = (window as any).__kodehubCy;
    const n = c.nodes().filter((x: any) => x.id().endsWith(".data-platform"))[0];
    return c.container().getBoundingClientRect().left + n.renderedBoundingBox({}).x2;
  });
  expect(pop!.x).toBeGreaterThanOrEqual(Math.min(nodeRight, 1600 - pop!.width - 8) - 1);
  await page.getByTestId("add-requirement-here").click();
  await page.getByTestId("req-kind-technical").click();
  await page.getByTestId("req-title").fill("Stock counts never go negative");
  await page.getByTestId("req-statement").fill("A sale that would take stock below zero is refused.");
  await page.getByTestId("req-add").click();
  await expect(page.getByTestId("cascade")).toContainText("Stock counts never go negative");
  await page.keyboard.press("Escape");

  // start the build
  await page.getByTestId("start-build").click();
  await expect(page.getByTestId("start-build")).toHaveCount(0);
  await page.getByTestId("tab-work").click();
  await page.getByRole("button", { name: "all" }).click();
  await expect(page.locator(".queue-row").first()).toBeVisible({ timeout: 30_000 });

  // configuration (UI review §2): a graph; each node opens an overlay next to it
  const shop = (await (await request.get("/api/projects", { headers })).json()).find((p: { name: string }) => p.name === "Shop");
  const openCfg = async (id: string) => { await page.getByTestId(`cfg-${id}`).focus(); await page.keyboard.press("Enter"); };
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  await expect.poll(() => page.evaluate(() => (window as any).__kodehubConfigCy?.nodes().length ?? 0)).toBeGreaterThan(10);
  await openCfg("project");
  const proj = page.getByTestId("cfg-overlay-project");
  await expect(proj.getByTestId("setting-retry_limit")).toContainText("Rework cycles before escalating to an architect agent");
  await expect(proj.getByTestId("setting-kickoff")).toBeVisible();
  await expect(page.getByTestId("setting-human_engagement")).toHaveCount(0);
  // every setting explains itself
  await proj.getByTestId("help-blind_review").click();
  await expect(proj.getByTestId("help-blind_review-text")).toContainText("without seeing the coder's reasoning");
  await proj.getByTestId("help-agent_backend").click();
  await expect(proj.getByTestId("help-agent_backend-text")).toContainText("Recorded calls no model at all");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  // agent caps live on the agent type
  await openCfg("agent:coding");
  await page.getByTestId("agent-cap-input").fill("4");
  await page.getByTestId("agent-cap-save").click();
  await expect.poll(async () => (await (await request.get(`/api/scopes/project:${shop.id}/settings`, { headers })).json()).resolved.agent_caps.value.coding).toBe(4);
  await page.keyboard.press("Escape");
  // the test cadence is rows, validated
  await openCfg("schedules");
  await page.getByTestId("cadence-component-every").fill("0");
  await expect(page.getByTestId("cadence-error")).toContainText("above 0");
  await expect(page.getByTestId("cadence-save")).toBeDisabled();
  await page.getByTestId("cadence-component-every").fill("3");
  await page.getByTestId("cadence-component-unit").selectOption("hours");
  await page.getByTestId("cadence-save").click();
  await expect.poll(async () => (await (await request.get(`/api/scopes/project:${shop.id}/settings`, { headers })).json()).resolved.test_cadence.value.component_hours).toBe(3);
  await page.keyboard.press("Escape");
  // credentials: no password field (no password-manager prompt) and the subscription warning
  await openCfg("credentials");
  await expect(page.locator('input[type="password"]')).toHaveCount(0);
  await page.getByTestId("credentials").locator("select").first().selectOption("subscription_token");
  await expect(page.getByTestId("subscription-warning")).toContainText("not for production or for organizations");
  await page.keyboard.press("Escape");

  // use cases live on the Design graph (in the seeded demo project): add one from a node's menu
  const projects = await (await request.get("/api/projects", { headers })).json();
  const demo = projects.find((p: { name: string }) => p.name !== "Shop");
  await request.put(`/api/scopes/project:${demo.id}/settings/use_case_check`, { headers: { ...headers, "x-kodehub-project": demo.id }, data: { value: false } });
  await page.getByTestId("project-switch").selectOption(demo.id);
  await page.getByTestId("tab-map").click();
  await page.getByTestId("depth-context").click();
  await page.waitForTimeout(500);
  await rightClick(".authentication");
  await page.getByTestId("menu-add_use_case").click();
  await page.getByTestId("design-name").fill("signs in with the right password");
  await page.getByTestId("design-text").fill("to see their account");
  await page.getByTestId("design-submit").click();
  await expect.poll(() => page.evaluate(() => (window as any).__kodehubCy.nodes(".use_case").length), { timeout: 20_000 }).toBe(1);
  await page.getByTestId("depth-container").click();
  await page.waitForTimeout(500);
  await page.evaluate(() => { const c = (window as any).__kodehubCy; c.nodes(".use_case")[0].emit("tap"); });
  const uc = page.locator('[data-testid^="uc-signs-in"]').first();
  await expect(uc).toContainText("draft");
  await uc.locator("select").selectOption({ label: "test_valid_login_succeeds" });
  await uc.getByRole("button", { name: "Link" }).click();
  await uc.getByRole("button", { name: "Go live" }).click();
  await expect(uc).toContainText("live");
});
