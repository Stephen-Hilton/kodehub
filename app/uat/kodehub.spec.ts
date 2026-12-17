// Kodehub in Kodehub, driven in the web application as its owner would (UAT step S12).
// Reads only: the project page and its document, the releases, the Design graph from the
// contexts down to the code, a node's document and requirements, and the Configuration
// graph. Screenshots go to docs/img/uat/.
import { expect, test, type Page } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const shots = path.resolve(here, "../../docs/img/uat");
const token = fs.readFileSync(process.env.KODEHUB_SESSION_FILE!, "utf8").trim();
const project = process.env.KODEHUB_PROJECT!;
/** A screenshot of a page at rest: the header shows the project's own figures (never its
 *  loading state), and nothing on the page is still fading or sliding in. */
async function shot(page: Page, name: string) {
  await expect(page.getByTestId("mission-banner")).toHaveAttribute("data-loaded", "true", { timeout: 180_000 });
  await expect(page.getByTestId("mission-text")).not.toHaveText("Loading the project…");
  await expect(page.getByTestId("kpi-tests")).toHaveText(/^[1-9]\d*$/);
  await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => {
    const t = a.effect?.getComputedTiming();
    return t && t.iterations !== Infinity;
  }).map((a) => a.finished.catch(() => undefined))));
  await page.waitForTimeout(250);
  await page.screenshot({ path: path.join(shots, name) });
}

type Cy = import("cytoscape").Core;
const labels = (page: Page, selector: string) => page.evaluate((s) => { const c = (window as unknown as { __kodehubCy?: Cy }).__kodehubCy; return c ? c.nodes(s).map((n) => String(n.data("label"))).sort() : []; }, selector);

/** Double-click the folded node with this label, once the layout has come to rest: it unfolds. */
async function unfold(page: Page, label: string) {
  const where = () => page.evaluate((l) => {
    const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
    const n = c.nodes().filter((x) => x.data("label") === l)[0];
    const p = n.renderedPosition();
    const r = (c.container() as HTMLElement).getBoundingClientRect();
    return { x: Math.round(p.x + r.left), y: Math.round(p.y + r.top) };
  }, label);
  let at = await where();
  await expect.poll(async () => { const before = at; await page.waitForTimeout(300); at = await where(); return before.x === at.x && before.y === at.y; }).toBe(true);
  await page.mouse.dblclick(at.x, at.y);
}

test.beforeEach(async ({ page }) => {
  fs.mkdirSync(shots, { recursive: true });
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [token, project]);
});

test("the project's lightbox shows the project document and the release", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
  await page.getByTestId("project-home").click();
  await expect(page.getByTestId("project-lightbox")).toBeVisible();
  await expect(page.getByTestId("project-switch")).toHaveValue(project);
  await expect(page.getByTestId("project-switch").locator("option:checked")).toHaveText("KodeHub");
  // the project document is the README
  const doc = page.getByTestId("project-doc");
  await expect(doc).toContainText("Kodehub");
  await expect(doc.locator("h1, h2").first()).toBeVisible();
  await expect(page.getByTestId("project-doc-error")).toHaveCount(0);
  // the releases, with the first one's label and state
  const releases = page.getByTestId("page-releases");
  await expect(releases).toContainText("0.1.0");
  await expect(page.getByTestId("page-release-state-0.1.0")).toBeVisible();
  await shot(page, "01-project-lightbox.png");
  // "Explore the code" lists the contexts from the graph
  await page.getByTestId("explore-code").click();
  await expect(page.getByTestId("doc-children")).toContainText("Core hub");
  await expect(page.getByTestId("doc-children")).toContainText("Customer side");
  await page.getByTestId("explore-code").scrollIntoViewIfNeeded();
  await shot(page, "02-explore-the-code.png");
  // the release's own document opens under it
  await releases.scrollIntoViewIfNeeded();
  await releases.locator("summary, button").first().click();
  await expect(releases).toContainText("Root hash");
  await shot(page, "03-release-document.png");
});

test("the Design graph goes from contexts and containers down to components and code", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByTestId("system-map")).toBeVisible();
  // a large project opens folded to its containers
  await expect.poll(() => labels(page, "node.context"), { timeout: 180_000 }).toEqual(["Core hub", "Customer side", "Delivery", "Hosted service"]);
  await expect.poll(() => labels(page, "node.container")).toEqual(["checks", "core-gateway", "core-orchestrator", "core-scheduler", "core-storage", "core-web", "core-worker", "deploy", "examples", "hosted-agent", "hosted-ops", "kodehub-cli", "kodehub-core", "kodehub-desktop"]);
  expect(await labels(page, "node.symbol")).toEqual([]);
  await page.waitForTimeout(1200);
  await shot(page, "04-design-containers.png");

  // every component
  await page.getByTestId("depth-component").click();
  await expect.poll(async () => (await labels(page, "node.component")).length).toBeGreaterThan(150);
  await page.waitForTimeout(1200);
  await shot(page, "05-design-components.png");

  // one container, then one component, down to the code
  await page.getByTestId("depth-container").click();
  await expect.poll(async () => (await labels(page, "node.component")).length).toBe(0);
  await unfold(page, "kodehub-cli");
  await expect.poll(() => labels(page, "node.component")).toContain("cli-agent");
  await page.waitForTimeout(800);
  await shot(page, "06-design-container-unfolded.png");
  await unfold(page, "cli-agent");
  await expect.poll(async () => (await labels(page, "node.symbol")).length).toBeGreaterThan(10);
  expect(await labels(page, "node.symbol")).toContain("kodehub_cli::agent::start");
  await page.waitForTimeout(800);
  await shot(page, "07-design-code.png");

  // a code node: its panel with the source
  await page.getByTestId("map-search").fill("kodehub_cli::agent::start");
  await page.locator(".search-item").first().dispatchEvent("mousedown");
  await expect(page.getByTestId("node-panel")).toBeVisible();
  await expect(page.getByTestId("np-name")).toContainText("start");
  await page.waitForTimeout(800);
  await shot(page, "08-code-node.png");
});

test("a node's document and its requirements open on the Design graph", async ({ page }) => {
  await page.goto("/");
  await expect.poll(() => labels(page, "node.container"), { timeout: 180_000 }).toContain("core-gateway");
  // the document of a container
  await page.getByTestId("badge-doc-containers/core-gateway").click();
  const doc = page.getByTestId("overlay-doc");
  await expect(doc).toBeVisible();
  await expect(doc).toContainText("core-gateway");
  await expect(doc).toContainText("one way in");
  await shot(page, "09-node-document.png");
  await page.keyboard.press("Escape");
  await page.mouse.click(5, 300);
  // its requirements: the ones attached to it carry their ids
  await page.getByTestId("badge-reqs-containers/core-gateway").click();
  const reqs = page.getByTestId("overlay-requirements");
  await expect(reqs).toBeVisible();
  await expect(reqs).toContainText("O-5");
  await expect(reqs).toContainText("H-21");
  await shot(page, "10-node-requirements.png");
});

test("the Configuration graph shows agents, schedules, backups and releases", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  for (const id of ["cfg-project", "cfg-schedules", "cfg-backup", "cfg-releases", "cfg-git", "cfg-storage"]) await expect(page.getByTestId(id)).toHaveCount(1);
  // the agent types of the project are nodes of the graph
  const names = () => page.locator(".config-index button").allInnerTexts();
  for (const want of ["Releases", "Backups", "Test schedule", "coding", "review", "documentation", "0.1.0"]) await expect.poll(names).toContain(want);
  await page.waitForTimeout(1500);
  await shot(page, "11-configuration-graph.png");
  // releases: the open release with its label and root hash
  await page.getByTestId("cfg-releases").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("releases-drawer")).toBeVisible();
  await expect(page.getByTestId("releases-drawer")).toContainText("0.1.0");
  await shot(page, "12-configuration-releases.png");
  await page.keyboard.press("Escape");
  // the release itself: its state and its root hash
  await page.getByTestId(`cfg-releases/${project}.r1`).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("release-root-hash")).toBeVisible();
  await shot(page, "13-configuration-release.png");
  await page.keyboard.press("Escape");
  // backups
  await page.getByTestId("cfg-backup").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("last-hub-backup")).toBeVisible();
  await shot(page, "14-configuration-backups.png");
});
