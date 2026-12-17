// Plan step S10: one person's whole journey in the browser, against the real server, across
// the screens and flows the build spec added. Each of them has its own detailed spec
// (docs.spec.ts, s3_ui.spec.ts, releases.spec.ts, s7_ops.spec.ts, git_sync.spec.ts,
// s9_hosted.spec.ts, object-store.spec.ts, ontology.spec.ts); this one checks that they work
// together for a new account that starts with nothing:
//
// sign up in the form, create a project in the app (no agent starts), read the project page,
// build the Design graph by hand from the context menu, add a requirement, see code arrive
// under its component, read the document the documentation agent wrote for it, rewrite it in
// the overlay, see it marked stale when the code
// under it changes, see the release with its label, root hash and status on the Configuration
// graph, deploy it up one environment (frozen), open a hotfix, open the agent types, the test
// schedule and the backups, find a help icon on every Configuration overlay, sign out and
// sign in again.
//
// What the browser cannot do is done through the API as the same person, and said so below:
// code is never typed into the app (agents write it), so the two code changes are proposals
// made and accepted with that person's session.
import { expect, test, type APIRequestContext, type Locator, type Page } from "@playwright/test";
import { sessionToken } from "./auth";

type Json = any; // eslint-disable-line @typescript-eslint/no-explicit-any
type Graph = "__kodehubCy" | "__kodehubConfigCy";

const nodeIds = (page: Page, g: Graph, selector = "") => page.evaluate(([g, sel]) => {
  const c = (window as Json)[g];
  return c ? (c.nodes(sel) as Json).map((n: Json) => n.id() as string) : [];
}, [g, selector]);

/** The graph has finished drawing and moving. */
async function settled(page: Page, g: Graph) {
  await expect.poll(() => page.evaluate((g) => ((window as Json)[g]?.nodes().length ?? 0) as number, g)).toBeGreaterThan(0);
  let last = "";
  await expect.poll(async () => {
    const now = await page.evaluate((g) => { const c = (window as Json)[g]; return JSON.stringify([c.zoom(), c.pan(), c.nodes().length]); }, g);
    const same = now === last;
    last = now;
    return same;
  }, { intervals: [350] }).toBe(true);
}

/** A real mouse click on a point of the node that nothing else covers. */
async function clickNode(page: Page, g: Graph, match: string, button: "left" | "right" = "left") {
  const at = await page.evaluate(([g, m]) => {
    const cy = (window as Json)[g];
    const n = cy.nodes().filter((x: Json) => x.id() === m || x.id().endsWith(m))[0];
    if (!n) throw new Error(`no node ${m} on the graph`);
    const box = cy.container().getBoundingClientRect();
    const bb = n.renderedBoundingBox({ includeLabels: false, includeOverlays: false });
    const above = n.ancestors();
    const others = cy.nodes(":visible").filter((o: Json) => o.id() !== n.id() && !above.contains(o))
      .map((o: Json) => o.renderedBoundingBox({ includeLabels: false, includeOverlays: false }));
    for (let iy = 1; iy < 12; iy++) for (const fx of [0.5, 0.35, 0.65, 0.2, 0.8, 0.08, 0.92]) {
      const x = bb.x1 + (bb.x2 - bb.x1) * fx, y = bb.y2 - ((bb.y2 - bb.y1) * iy) / 12;
      if (others.some((b: Json) => x >= b.x1 - 2 && x <= b.x2 + 2 && y >= b.y1 - 2 && y <= b.y2 + 2)) continue;
      const el = document.elementFromPoint(box.left + x, box.top + y);
      if (el && el.tagName === "CANVAS" && cy.container().contains(el)) return { x: box.left + x, y: box.top + y };
    }
    return null;
  }, [g, match]);
  expect(at, `a free point on node ${match}`).not.toBeNull();
  await page.mouse.click(at!.x, at!.y, { button });
}

async function designAt(page: Page, level: "context" | "container" | "component" | "symbol") {
  await page.getByTestId("tab-map").click();
  await page.getByTestId(`depth-${level}`).click();
  await settled(page, "__kodehubCy");
}

/** Open a Configuration node from the keyboard index (the list a screen reader walks). */
async function openCfg(page: Page, name: string): Promise<Locator> {
  await page.keyboard.press("Escape");
  await expect(page.locator('[data-testid^="cfg-overlay-"]')).toHaveCount(0);
  await page.locator(".config-index button", { hasText: new RegExp(`^${name.replace(/[.()]/g, "\\$&")}$`) }).first().focus();
  await page.keyboard.press("Enter");
  const overlay = page.locator('[data-testid^="cfg-overlay-"]');
  await expect(overlay).toBeVisible();
  return overlay;
}

/** A change to the code of a component, made and accepted by hand through the API: the
 *  proposal a person can drive (plan, code and test, review in the app, tests, accept). */
async function acceptByHand(request: APIRequestContext, headers: Record<string, string>, title: string, versions: Json[]) {
  const post = async (url: string, data?: Json) => {
    const r = await request.post(url, { headers, data });
    expect(r.ok(), `${url}: ${await r.text()}`).toBeTruthy();
    return r.json();
  };
  const opened = await post("/api/proposals", { title, intent: title });
  const p = (step: string) => `/api/work-items/${opened._key}/proposal/${step}`;
  await post(p("plan"), { plan: { summary: title, changes: [] } });
  for (const to of ["approved", "building"]) await post(p("transition"), { to });
  for (const v of versions) await post(p("versions"), v);
  await post(p("transition"), { to: "reviewing" });
  await post(p("reviews"), { findings: [], summary: "read in the app", by: "human" });
  const tested = await post(p("test"));
  expect(tested.state, JSON.stringify(tested)).toBe("ready");
  const accepted = await post(p("accept"));
  expect(accepted.accepted).toBe(true);
}

test("a new person signs up and follows a project from nothing to a frozen release and a hotfix", async ({ page, request }) => {
  // the hub already has its first account (the system admin), so this person is an ordinary one
  await sessionToken(request);
  const stamp = Date.now();
  const user = { username: `s10u${stamp}`, password: "a-long-passphrase-1", display: "Sam Tester" };
  const projectName = `Journey ${stamp}`;

  // ---------------------------------------------------------------- sign up in the form
  await page.goto("/");
  await expect(page.getByTestId("signin")).toBeVisible();
  await page.getByRole("button", { name: "Create an account" }).click();
  await expect(page.getByRole("heading", { name: "Create an account" })).toBeVisible();
  await page.getByTestId("signin-username").fill(user.username);
  await page.getByTestId("signin-display").fill(user.display);
  await page.getByTestId("signin-password").fill(user.password);
  await page.getByTestId("signin-submit").click();
  await expect(page.getByTestId("topnav")).toBeVisible();
  await expect(page.getByTestId("me")).toContainText(user.display);
  const token = await page.evaluate(() => localStorage.getItem("kodehub.session"));
  expect(token, "the session is kept by the app").toBeTruthy();
  const base: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  // a new account sees no one else's projects
  expect(await (await request.get("/api/projects", { headers: base })).json()).toEqual([]);

  // ---------------------------------------------------------------- create a project in the app
  if (!(await page.getByTestId("new-project").count())) await page.getByTestId("project-switch").selectOption("__all");
  await page.getByTestId("new-project").click();
  await page.getByTestId("project-name").fill(projectName);
  await page.getByTestId("project-philosophy").fill("Money is never lost and every sum is exact.");
  await page.getByTestId("ctx-Web System").check();
  await page.getByTestId("create-project-submit").click();
  await expect(page.getByTestId("mission-banner")).toContainText("every sum is exact", { timeout: 30_000 });
  const project: string = (await (await request.get("/api/projects", { headers: base })).json()).find((p: Json) => p.name === projectName).id;
  const headers = { ...base, "x-kodehub-project": project };
  const get = async (url: string): Promise<Json> => {
    const r = await request.get(url, { headers });
    expect(r.ok(), `${url}: ${await r.text()}`).toBeTruthy();
    return r.json();
  };
  // nothing started: no work, no proposals
  expect(await get("/api/work-items")).toEqual([]);
  expect(await get("/api/proposals")).toEqual([]);

  // ---------------------------------------------------------------- the project's lightbox
  await page.getByTestId("project-home").click();
  await expect(page.getByTestId("project-lightbox")).toBeVisible();
  await expect(page.getByTestId("project-doc").locator("h1")).toHaveText(projectName);
  await expect(page.getByTestId("project-doc")).toContainText("every sum is exact");
  await expect(page.getByTestId("page-releases")).toContainText("0.1.0");

  // ---------------------------------------------------------------- the Design graph, by hand
  await page.getByTestId("project-lightbox-close").click();
  await designAt(page, "context");
  await expect(page.getByTestId("start-build-bar")).toContainText("Nothing is being built yet");
  const menu = page.getByTestId("design-menu");
  const map = () => get("/api/map");
  const byName = async (level: string, label: string) => (await map()).nodes.find((n: Json) => n.level === level && n.label === label);
  await clickNode(page, "__kodehubCy", ".web-system", "right");
  await expect(menu.locator(".ctx-title")).toHaveText("Web System");
  await menu.getByTestId("menu-add_child").click();
  await page.getByTestId("design-name").fill("Ledger");
  await page.getByTestId("design-submit").click();
  await expect.poll(async () => (await byName("container", "Ledger"))?.id, { timeout: 20_000 }).toBeTruthy();
  const ledger = (await byName("container", "Ledger")).id as string;
  await designAt(page, "container");
  await clickNode(page, "__kodehubCy", ledger, "right");
  await menu.getByTestId("menu-add_child").click();
  await page.getByTestId("design-name").fill("Arithmetic");
  await page.getByTestId("design-submit").click();
  await expect.poll(async () => (await byName("component", "Arithmetic"))?.parent, { timeout: 20_000 }).toBe(ledger);
  const arithmetic = (await byName("component", "Arithmetic")).id as string;
  expect(arithmetic).toBe(`components/${project}.arithmetic`);
  // a requirement on the component, from the same menu
  await designAt(page, "component");
  await clickNode(page, "__kodehubCy", arithmetic, "right");
  await menu.getByTestId("menu-add_requirement").click();
  const form = page.getByTestId("form-add_requirement");
  await form.getByTestId("req-kind-technical").click();
  await form.getByTestId("req-title").fill("Sums are exact");
  await form.getByTestId("req-statement").fill("Adding two amounts gives their exact sum.");
  await form.getByTestId("req-add").click();
  await expect(form).toHaveCount(0);
  const requirement = async () => (await get("/api/requirements")).requirements.find((r: Json) => r.title === "Sums are exact");
  await expect.poll(async () => (await requirement())?.applies_to).toEqual([arithmetic]);
  const reqKey: string = (await requirement())._key;
  // a person placed all of it: nothing waits for approval and still no agent has started
  expect(await get("/api/approvals")).toEqual([]);
  expect(await get("/api/work-items")).toEqual([]);
  // the node's overlay opens beside it when it is clicked
  await clickNode(page, "__kodehubCy", arithmetic);
  await expect(page.getByTestId("design-node-overlay")).toBeVisible();
  await expect(page.getByTestId("design-node-overlay")).toContainText("Arithmetic");
  await page.keyboard.press("Escape");

  // ---------------------------------------------------------------- code arrives (API, by hand)
  await acceptByHand(request, headers, "First code", [
    { display_name: "add", kind: "function", language: "rust", signature: "(a: i64, b: i64) -> i64", body: "a + b", component: "arithmetic" },
    { display_name: "add_gives_the_exact_sum", kind: "test", language: "rust", signature: "", body: "assert_eq!(add(2, 3), 5);", verifies: [reqKey], tests_for: ["add"], component: "arithmetic" },
  ]);
  await designAt(page, "symbol");
  await expect.poll(() => nodeIds(page, "__kodehubCy", ".symbol"), { timeout: 30_000 }).toEqual(expect.arrayContaining([`code/${project}.add`]));
  await page.getByTestId("tab-requirements").click();
  await expect(page.getByTestId("requirements-screen")).toContainText("Sums are exact");
  await expect(page.getByTestId("requirements-screen")).toContainText("Passing");

  // ---------------------------------------------------------------- a document, written in the overlay
  await designAt(page, "component");
  const docButton = page.getByTestId("badge-doc-components/arithmetic");
  // the accepted work made the component's document due, and the documentation agent (recorded
  // mode: no model is called) writes it without being asked
  await expect(docButton).toHaveAttribute("data-doc-state", "current", { timeout: 120_000 });
  await docButton.click();
  const overlay = page.getByTestId("overlay-doc");
  await expect(overlay).toBeVisible();
  await expect(overlay.getByTestId("doc-author")).toContainText("the documentation agent");
  // the person rewrites it
  await overlay.getByTestId("doc-edit").click();
  await overlay.getByTestId("doc-editor-text").fill("## Arithmetic\n\nAdds two amounts. The sum is **exact**.");
  await overlay.getByTestId("doc-preview-toggle").click();
  await expect(overlay.getByTestId("doc-preview").locator("strong")).toHaveText("exact");
  await overlay.getByTestId("doc-preview-toggle").click();
  await overlay.getByTestId("doc-save").click();
  await expect(overlay.getByTestId("doc-html").locator("h2")).toHaveText("Arithmetic");
  await expect(overlay.getByTestId("doc-author")).toContainText(`written by ${user.username}`);
  await expect(overlay.getByTestId("doc-stale")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(docButton).toHaveAttribute("data-doc-state", "current");

  // ---------------------------------------------------------------- the code changes: the document is stale
  const rootBefore: string = (await get("/api/releases"))[0].root_hash;
  await acceptByHand(request, headers, "Refuse overflow", [
    { symbol: "add", signature: "(a: i64, b: i64) -> i64", body: 'a.checked_add(b).expect("the sum fits in an i64")' },
  ]);
  const rootAfter: string = (await get("/api/releases"))[0].root_hash;
  expect(rootAfter).not.toBe(rootBefore);
  await expect(docButton).toHaveAttribute("data-doc-state", "stale", { timeout: 30_000 });
  await expect(page.getByTestId("badge-doc-components/arithmetic-stale")).toBeVisible();
  await docButton.click();
  await expect(overlay.getByTestId("doc-stale")).toBeVisible();
  const against = await overlay.getByTestId("doc-written-against").textContent();
  const current = await overlay.getByTestId("doc-current-version").textContent();
  expect(against).not.toBe(current);
  // the person's text is still the document
  await expect(overlay.getByTestId("doc-html")).toContainText("The sum is exact.");
  await page.keyboard.press("Escape");

  // ---------------------------------------------------------------- the Configuration graph
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  await settled(page, "__kodehubConfigCy");
  // nine agent types (the documentation agent among them), the five environments, the release
  const ids = await nodeIds(page, "__kodehubConfigCy");
  expect(ids.filter((i) => i.startsWith("agent:")).sort()).toEqual(["agent:architect", "agent:coding", "agent:design", "agent:documentation", "agent:import",
    "agent:planning", "agent:review", "agent:security", "agent:test_author"]);
  expect(ids.filter((i) => i.startsWith("env:"))).toEqual(["env:dev", "env:test", "env:qa", "env:preprod", "env:prod"]);
  expect(ids).toEqual(expect.arrayContaining(["project", "schedules", "backup", "storage", "git", "credentials", "mcp", "releases", `releases/${project}.r1`]));
  // every node's overlay explains itself: at least one help icon, and it opens
  const names = await page.locator(".config-index button").allTextContents();
  expect(names.length).toBe(ids.length);
  for (const name of names) {
    const o = await openCfg(page, name);
    const help = o.locator('[data-testid^="help-"]:not([data-testid$="-text"])');
    expect(await help.count(), `a help icon on the overlay of ${name}`).toBeGreaterThan(0);
  }
  const project_o = await openCfg(page, "Project");
  await project_o.getByTestId("help-kickoff").hover();
  await expect(page.getByTestId("help-kickoff-text")).toContainText("Creating a project starts no agents");
  await page.keyboard.press("Escape");

  // the release: label, state, status and root hash, as the server has them
  const rel = await openCfg(page, "0.1.0");
  await expect(rel.getByTestId("release-state-0.1.0")).toHaveText("open");
  await expect(rel.getByTestId("release-status")).toContainText("All 1 tests passed");
  await expect(rel.getByTestId("release-status")).toContainText("complete");
  // (the hash moves while the release is open: the documentation agent's documents are part of it)
  const rootOf = async (label: string): Promise<string> => (await get("/api/releases")).find((r: Json) => r.label === label).root_hash;
  await expect.poll(async () => (await rel.getByTestId("release-root-hash").getAttribute("title")) === (await rootOf("0.1.0"))).toBe(true);
  await rel.getByTestId("verify-0.1.0").click();
  await expect(page.locator(".toast", { hasText: "Root hash of 0.1.0 verified" })).toBeVisible();
  // into the lowest environment: still open
  await rel.getByTestId("deploy-0.1.0").click();
  await expect(page.locator(".toast", { hasText: "Deployed into dev" })).toBeVisible({ timeout: 60_000 });
  const dev = await openCfg(page, "DEV");
  await expect(dev.getByTestId("env-dev-release")).toHaveText("0.1.0", { timeout: 60_000 });
  expect((await get("/api/releases")).find((r: Json) => r.label === "0.1.0").state).toBe("open");
  // one environment up: through the gate, and frozen for good
  const testEnv = await openCfg(page, "TEST");
  await testEnv.getByTestId("promote-test").click();
  await expect(testEnv.getByTestId("env-test-release")).toHaveText("0.1.0", { timeout: 120_000 });
  await expect(page.getByTestId("gate-report")).toContainText("passed");
  const frozen = await openCfg(page, "0.1.0");
  await expect(frozen.getByTestId("release-state-0.1.0")).toHaveText("frozen");
  await expect(frozen.getByTestId("deploy-0.1.0")).toHaveCount(0);
  await expect(frozen.getByTestId("freeze-0.1.0")).toHaveCount(0);
  const frozenRoot = await rootOf("0.1.0");
  expect(await frozen.getByTestId("release-root-hash").getAttribute("title")).toBe(frozenRoot);
  // the next release opened from the same tree and takes the new work
  const releaseLabels = () => page.evaluate(() => {
    const c = (window as Json).__kodehubConfigCy;
    return (c.nodes(".k-release") as Json).map((n: Json) => String(n.data("text")).replace(/\n/g, " | ")).sort();
  });
  await expect.poll(releaseLabels, { timeout: 20_000 }).toEqual(["0.1.0 | frozen", "0.1.1 | open · current"]);
  // a fix to what is frozen is a hotfix: a new release based on it
  await frozen.getByTestId("hotfix-0.1.0").click();
  await expect(page.locator(".toast", { hasText: "Opened hotfix 0.1.2 from 0.1.0" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await releaseLabels()).map((t: string) => t.split(" | ")[0]), { timeout: 20_000 }).toEqual(["0.1.0", "0.1.1", "0.1.2"]);
  const server: Json[] = await get("/api/releases");
  const hot = server.find((r) => r.label === "0.1.2");
  expect(hot.hotfix_of).toBe(server.find((r) => r.label === "0.1.0")._id);
  expect(hot.root_hash, "the hotfix starts as the frozen release").toBe(frozenRoot);
  expect(await rootOf("0.1.0"), "a frozen release does not change").toBe(frozenRoot);
  // the Releases node lists them newest first and names the next label
  const list = await openCfg(page, "Releases");
  const listed = await list.locator('[data-testid^="release-state-"]').evaluateAll((els) => els.map((e) => `${e.getAttribute("data-testid")!.replace("release-state-", "")} ${e.textContent}`));
  expect(listed).toEqual(["0.1.2 open", "0.1.1 open", "0.1.0 frozen"]);
  await expect(page.getByTestId("next-release-label")).toHaveText("0.1.3");

  // an agent type: its start-up prompt is a field with its own help
  const agent = await openCfg(page, "documentation");
  await expect(agent.getByTestId("agent-prompt")).toBeVisible();
  await agent.getByTestId("help-agent-prompt").hover();
  await expect(page.getByTestId("help-agent-prompt-text")).toBeVisible();
  await page.keyboard.press("Escape");
  // the test schedule: planned on request, one node per schedule
  const sched = await openCfg(page, "Test schedule");
  await sched.getByTestId("replan-schedules").click();
  await expect.poll(async () => (await nodeIds(page, "__kodehubConfigCy", ".k-schedule")).length, { timeout: 30_000 }).toBeGreaterThan(0);
  // backups: shown to everyone, changed only by the system admin (this person is not one)
  const backups = await openCfg(page, "Backups");
  await expect(backups.getByTestId("backup-destination-admin-only")).toBeVisible();
  await page.keyboard.press("Escape");

  // ---------------------------------------------------------------- the project's lightbox again
  await page.getByTestId("project-home").click();
  await expect(page.getByTestId("project-lightbox")).toBeVisible();
  await expect(page.getByTestId("page-releases")).toContainText("0.1.2");
  await expect(page.getByTestId("page-releases")).toContainText("frozen");
  await page.keyboard.press("Escape");

  // ---------------------------------------------------------------- sign out, sign in again
  await page.getByTestId("me").click();
  await page.getByTestId("sign-out").click();
  await expect(page.getByTestId("signin")).toBeVisible();
  expect(await page.evaluate(() => localStorage.getItem("kodehub.session"))).toBeNull();
  // the old session is over at the server too
  expect((await request.get("/api/me", { headers: base })).status()).toBe(401);
  // a wrong password is refused, in words
  await page.getByTestId("signin-username").fill(user.username);
  await page.getByTestId("signin-password").fill("not-the-passphrase");
  await page.getByTestId("signin-submit").click();
  await expect(page.getByTestId("signin")).toBeVisible();
  await expect(page.getByTestId("topnav")).toHaveCount(0);
  await page.getByTestId("signin-password").fill(user.password);
  await page.getByTestId("signin-submit").click();
  await expect(page.getByTestId("topnav")).toBeVisible();
  await expect(page.getByTestId("me")).toContainText(user.display);
  // everything is as it was left: the project, its document, the stale marker
  if (await page.getByTestId("projects-screen").count()) await page.locator(".project-card, [data-testid^='project-card']", { hasText: projectName }).first().click();
  await page.getByTestId("project-home").click();
  await expect(page.getByTestId("project-doc").locator("h1")).toHaveText(projectName);
  await page.keyboard.press("Escape");
  await designAt(page, "component");
  await expect(page.getByTestId("badge-doc-components/arithmetic")).toHaveAttribute("data-doc-state", "stale");
});
