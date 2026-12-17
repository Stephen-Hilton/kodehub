// Build spec Part C (plan step S3): the UI review, one test per item. C1 is the settings
// fixes, C2 the two graphs (Design and Configuration), C3 the Design graph. Each test makes its
// own project, so the tests do not depend on each other or on the other spec files.
import { expect, test, type APIRequestContext, type Locator, type Page } from "@playwright/test";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { NOT_SHOWN, PROJECT_SETTINGS, SHOWN_ON_OTHER_NODES } from "../src/lib/settingsMeta";
import { sessionToken } from "./auth";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(__dirname, "../..");
const VIEW = { width: 1600, height: 960 };

interface Ctx { token: string; project: string; headers: Record<string, string> }
type Json = any; // eslint-disable-line @typescript-eslint/no-explicit-any
type Graph = "__kodehubCy" | "__kodehubConfigCy";
interface Rect { x1: number; y1: number; x2: number; y2: number }

/** A new project of its own (optionally with the seed dataset), and headers for API calls. */
async function newProject(request: APIRequestContext, name: string, body: Json = {}, seed = false): Promise<Ctx> {
  const token = await sessionToken(request);
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const created = await request.post("/api/projects", { headers, data: { name: `${name} ${Date.now()}`, ...body } });
  expect(created.ok(), await created.text()).toBeTruthy();
  const p = await created.json();
  headers["x-kodehub-project"] = p.id;
  if (seed) {
    const seeded = await request.post("/api/seed", { headers, data: { path: path.join(repo, "examples/auth-poc") } });
    expect(seeded.ok(), await seeded.text()).toBeTruthy();
  }
  return { token, project: p.id, headers };
}

/** Open the app signed in, on the project. */
async function openApp(page: Page, c: Ctx) {
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [c.token, c.project]);
  await page.goto("/");
  await expect(page.getByTestId("topnav")).toBeVisible();
}

const get = async (request: APIRequestContext, c: Ctx, url: string): Promise<Json> => {
  const r = await request.get(url, { headers: c.headers });
  expect(r.ok(), `${url}: ${await r.text()}`).toBeTruthy();
  return r.json();
};
const settings = async (request: APIRequestContext, c: Ctx) => (await get(request, c, `/api/scopes/project:${c.project}/settings`)).resolved;

/** Ids of the nodes of a graph (optionally of one class). */
const nodeIds = (page: Page, g: Graph, selector = "") => page.evaluate(([g, sel]) => {
  const c = (window as Json)[g];
  return c ? (c.nodes(sel) as Json).map((n: Json) => n.id() as string) : [];
}, [g, selector]);

/** Where a node is drawn, in viewport coordinates. `match` is its id or the end of its id. */
const nodeRect = (page: Page, g: Graph, match: string): Promise<Rect> => page.evaluate(([g, m]) => {
  const c = (window as Json)[g];
  const n = c.nodes().filter((x: Json) => x.id() === m || x.id().endsWith(m))[0];
  if (!n) throw new Error(`no node ${m} on the graph`);
  const box = c.container().getBoundingClientRect();
  const bb = n.renderedBoundingBox({ includeLabels: false, includeOverlays: false });
  return { x1: box.left + bb.x1, y1: box.top + bb.y1, x2: box.left + bb.x2, y2: box.top + bb.y2 };
}, [g, match]);

/** Click a node the way a person does: a real mouse click on a point of the node that nothing
 *  else covers (not a node inside it, a badge, or a bar laid over the graph). */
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

/** Right-click an empty place of the Design graph: a point of the canvas no node covers. */
async function rightClickBackground(page: Page) {
  await page.getByRole("button", { name: "Zoom out" }).click();
  await settled(page, "__kodehubCy");
  const at = await page.evaluate(() => {
    const cy = (window as Json).__kodehubCy;
    const box = cy.container().getBoundingClientRect();
    const taken = cy.nodes(":visible").map((n: Json) => n.renderedBoundingBox({}));
    for (let gy = 1; gy < 12; gy++) for (let gx = 1; gx < 16; gx++) {
      const x = (cy.width() * gx) / 16, y = (cy.height() * gy) / 12;
      if (taken.some((b: Json) => x > b.x1 - 12 && x < b.x2 + 12 && y > b.y1 - 12 && y < b.y2 + 12)) continue;
      const el = document.elementFromPoint(box.left + x, box.top + y);
      if (el && el.tagName === "CANVAS" && cy.container().contains(el)) return { x: box.left + x, y: box.top + y };
    }
    return null;
  });
  expect(at, "an empty place on the Design graph").not.toBeNull();
  await page.mouse.click(at!.x, at!.y, { button: "right" });
}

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

/** The overlay sits next to the node: beside its right edge, or beside its left edge when the
 *  right has no room, within 24px, and level with it. It does not cover the node. */
async function expectBeside(overlay: Locator, node: Rect, what: string) {
  await expect(overlay, what).toBeVisible();
  // the overlay is placed in a layout effect; wait until it has stopped moving
  let prev = "";
  await expect.poll(async () => { const b = JSON.stringify(await overlay.boundingBox()); const same = b === prev; prev = b; return same; }, { intervals: [100] }).toBe(true);
  const o = (await overlay.boundingBox())!;
  const right = o.x >= node.x2 - 1 && o.x <= node.x2 + 24;
  const left = o.x + o.width <= node.x1 + 1 && o.x + o.width >= node.x1 - 24;
  expect(right || left, `${what}: overlay x ${Math.round(o.x)}..${Math.round(o.x + o.width)} is not beside node x ${Math.round(node.x1)}..${Math.round(node.x2)}`).toBe(true);
  const gap = Math.max(node.y1 - (o.y + o.height), o.y - node.y2, 0);
  expect(gap, `${what}: overlay is ${Math.round(gap)}px above or below the node`).toBeLessThanOrEqual(30);
  expect(o.x).toBeGreaterThanOrEqual(0);
  expect(o.x + o.width).toBeLessThanOrEqual(VIEW.width);
}

/** Open the overlay of a Configuration node by clicking the node on the canvas. */
async function openConfigNode(page: Page, id: string): Promise<Locator> {
  await page.keyboard.press("Escape");
  await expect(page.locator('[data-testid^="cfg-overlay-"]')).toHaveCount(0);
  await clickNode(page, "__kodehubConfigCy", id);
  const overlay = page.locator('[data-testid^="cfg-overlay-"]');
  await expect(overlay).toBeVisible();
  return overlay;
}

async function openConfiguration(page: Page) {
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  await expect.poll(async () => (await nodeIds(page, "__kodehubConfigCy", ".k-agent")).length).toBeGreaterThanOrEqual(8);
  await expect.poll(async () => (await nodeIds(page, "__kodehubConfigCy", ".k-release")).length).toBeGreaterThanOrEqual(1);
  await settled(page, "__kodehubConfigCy");
}

/** Plan the schedules from the Test schedule node (in the cluster the scheduler does this on
 *  its own; the e2e server runs without one), and wait for their nodes. */
async function planSchedules(page: Page) {
  const s = await openConfigNode(page, "schedules");
  await s.getByTestId("replan-schedules").click();
  await expect.poll(async () => (await nodeIds(page, "__kodehubConfigCy", ".k-schedule")).length).toBeGreaterThan(0);
  await page.keyboard.press("Escape");
  await settled(page, "__kodehubConfigCy");
}

/** Show the Design graph at one level, and wait for it to settle. */
async function designAt(page: Page, level: "context" | "container" | "component" | "symbol") {
  await page.getByTestId("tab-map").click();
  await page.getByTestId(`depth-${level}`).click();
  await settled(page, "__kodehubCy");
}

const TABS = ["Design", "Requirements", "Work", "Configuration"];

// ------------------------------------------------------------------------------------- C1

test("C1.1 no field invites the browser's password manager", async ({ page, request }) => {
  // the sign-in form is the one real password form, and says so to the browser
  await page.goto("/");
  await expect(page.getByTestId("signin")).toBeVisible();
  await expect(page.getByTestId("signin-username")).toHaveAttribute("autocomplete", "username");
  await expect(page.getByTestId("signin-password")).toHaveAttribute("type", "password");
  await expect(page.getByTestId("signin-password")).toHaveAttribute("autocomplete", /^(current-password|new-password)$/);
  if (await page.getByRole("button", { name: "I have an account" }).count()) await page.getByRole("button", { name: "I have an account" }).click();
  if (await page.getByRole("heading", { name: "Sign in" }).count()) await expect(page.getByTestId("signin-password")).toHaveAttribute("autocomplete", "current-password");

  const c = await newProject(request, "C11", { contexts: ["Web System"] });
  await openApp(page, c);
  await openConfiguration(page);
  // opening Configuration shows nothing that looks like a sign-in
  await expect(page.locator('input[type="password"]')).toHaveCount(0);

  // every node's overlay: no password field; every field a person types in is marked as not
  // a credential for the password manager, and has its own name
  const seen: string[] = [];
  for (const id of await nodeIds(page, "__kodehubConfigCy")) {
    const overlay = await openConfigNode(page, id);
    await expect(page.locator('input[type="password"]'), id).toHaveCount(0);
    const fields = await overlay.locator('input:not([type="checkbox"]), textarea').evaluateAll((els) => els.map((e) => ({
      name: e.getAttribute("name") ?? "", autocomplete: e.getAttribute("autocomplete") ?? "", type: e.getAttribute("type") ?? "text",
    })));
    for (const f of fields) {
      expect(["off", "new-password"], `${id}: field "${f.name}" autocomplete`).toContain(f.autocomplete);
      expect(f.name, `${id}: a field without a name`).toMatch(/^kh-/);
      expect(f.name, `${id}: a field named like a sign-in field`).not.toMatch(/user(name)?$|pass(word)?|email|login/i);
    }
    const names = fields.map((f) => f.name);
    expect(new Set(names).size, `${id}: field names ${names.join(", ")} are distinct`).toBe(names.length);
    seen.push(...names);
  }
  expect(seen.length).toBeGreaterThan(10);

  // the secret itself is a masked text field with its own name
  const creds = await openConfigNode(page, "credentials");
  const secret = creds.getByTestId("credential-secret");
  await expect(secret).toHaveAttribute("type", "text");
  await expect(secret).toHaveAttribute("autocomplete", "off");
  await expect(secret).toHaveAttribute("name", "kh-credential-secret");
  await secret.fill("sk-not-a-real-secret");
  expect(await secret.evaluate((e) => getComputedStyle(e).getPropertyValue("-webkit-text-security"))).toBe("disc");
  for (const kind of ["api_key", "subscription_token", "git_token"]) {
    await creds.locator('select[name="kh-cred-kind"]').selectOption(kind);
    await expect(page.locator('input[type="password"]')).toHaveCount(0);
  }
  // the token an external agent is given is typed nowhere: no password field there either
  await openConfigNode(page, "mcp");
  await expect(page.locator('input[type="password"]')).toHaveCount(0);
});

test("C1.2 the engagement selector is gone; what no person defined is planned by agents", async ({ page, request }) => {
  const c = await newProject(request, "C12", {}, true);
  // nothing reads or returns the setting
  const resolved = await settings(request, c);
  expect(Object.keys(resolved)).not.toContain("human_engagement");
  expect(Object.keys(resolved).filter((k) => /engag/i.test(k))).toEqual([]);
  const refused = await request.put(`/api/scopes/project:${c.project}/settings/human_engagement`, { headers: c.headers, data: { value: "none" } });
  expect(refused.ok(), "the removed setting cannot be set").toBeFalsy();

  await openApp(page, c);
  await openConfiguration(page);
  const proj = await openConfigNode(page, "project");
  await expect(proj.getByTestId("setting-retry_limit")).toBeVisible();
  await expect(page.getByTestId("setting-human_engagement")).toHaveCount(0);
  await expect(page.locator("body")).not.toContainText(/how engaged/i);
  for (const option of ["context", "container", "plan", "plans", "none"]) {
    await expect(proj.locator("option", { hasText: new RegExp(`^${option}$`, "i") }), `an engagement option "${option}"`).toHaveCount(0);
  }
  await page.keyboard.press("Escape");

  // a person changes a requirement and defines nothing else; an agent plans the nodes for it
  const reqs: Json = await get(request, c, "/api/requirements");
  const r1 = reqs.requirements.find((r: Json) => /generic-failure/.test(r._key));
  expect(r1, "the seed has requirement R1").toBeTruthy();
  const before: Json = await get(request, c, "/api/map");
  const edge = await request.post(`/api/requirements/${r1._key}/edge_cases`, { headers: c.headers, data: {
    description: "A locked account must also return invalid_credentials",
    input: { username: "alice", password: "correct horse", locked: true }, expected: "invalid_credentials",
  } });
  expect(edge.ok(), await edge.text()).toBeTruthy();
  let ghosts: Json[] = [];
  await expect.poll(async () => {
    const map: Json = await get(request, c, "/api/map");
    ghosts = map.nodes.filter((n: Json) => n.ghost);
    return ghosts.length;
  }, { timeout: 90_000, intervals: [1000] }).toBeGreaterThan(0);
  const known = new Set(before.nodes.map((n: Json) => n.id));
  for (const g of ghosts) {
    expect(known.has(g.id), `${g.label} is new: no person defined it`).toBe(false);
    expect(g.work_item, `${g.label} is planned by an agent's work item`).toBeTruthy();
  }
  const work: Json[] = await get(request, c, "/api/work-items");
  const planner = work.find((w) => ghosts.some((g) => g.work_item === w._key));
  expect(planner, "the work item that planned the new nodes").toBeTruthy();
  // and they are drawn on the Design graph as proposed nodes
  await page.getByTestId("tab-map").click();
  await expect.poll(async () => (await nodeIds(page, "__kodehubCy", ".ghost")).length, { timeout: 30_000 }).toBeGreaterThan(0);
});

test("C1.3 the Recorded backend is explained", async ({ page, request }) => {
  const c = await newProject(request, "C13", { contexts: ["Web System"] });
  await openApp(page, c);
  await openConfiguration(page);
  const proj = await openConfigNode(page, "project");
  const row = proj.getByTestId("setting-agent_backend");
  await expect(row.locator("option")).toHaveText(["Claude Code", "API", "Recorded (demo and tests)"]);
  await row.getByTestId("help-agent_backend").hover();
  const help = page.getByTestId("help-agent_backend-text");
  await expect(help).toContainText("Recorded calls no model at all");
  await expect(help).toContainText("replay answers saved in a recording");
  await expect(help).toContainText("needs no credentials");
  await expect(help).toContainText("Default: Claude Code");
  // closing and reopening the explanation works
  await page.keyboard.press("Escape");
  await expect(help).toHaveCount(0);
  await expect(proj).toBeVisible();
  // choosing it is saved as the value the server knows
  await row.getByTestId("input-agent_backend").selectOption("recorded");
  await expect.poll(async () => (await settings(request, c)).agent_backend).toEqual(expect.objectContaining({ value: "recorded", source: `project:${c.project}` }));
});

test("C1.4 the rework setting has the reviewed label", async ({ page, request }) => {
  const c = await newProject(request, "C14", { contexts: ["Web System"] });
  await openApp(page, c);
  await openConfiguration(page);
  const proj = await openConfigNode(page, "project");
  const row = proj.getByTestId("setting-retry_limit");
  await expect(row.locator(".setting-label")).toHaveText(/^Rework cycles before escalating to an architect agent\s*\?$/);
  await expect(proj).not.toContainText(/retry limit/i);
  // it is the retry_limit setting: saving it changes that value
  await row.getByTestId("input-retry_limit").fill("5");
  await row.getByTestId("save-retry_limit").click();
  await expect.poll(async () => (await settings(request, c)).retry_limit.value).toBe(5);
});

test("C1.5 every setting has a help icon that explains it", async ({ page, request }) => {
  const c = await newProject(request, "C15", { contexts: ["Web System"] });
  // every setting the server has is shown with help, edited on another node, or listed as not shown
  const resolved = await settings(request, c);
  const rows = PROJECT_SETTINGS.map((d) => d.key);
  for (const key of Object.keys(resolved)) {
    const where = [rows.includes(key), key in SHOWN_ON_OTHER_NODES, key in NOT_SHOWN].filter(Boolean).length;
    expect(where, `setting ${key} is shown with help, shown on another node, or listed as not shown`).toBe(1);
  }
  for (const key of [...rows, ...Object.keys(SHOWN_ON_OTHER_NODES), ...Object.keys(NOT_SHOWN)]) expect(Object.keys(resolved), key).toContain(key);

  await openApp(page, c);
  await openConfiguration(page);
  await planSchedules(page);

  // the project node: one row per setting, each with a help icon whose text states the default
  const proj = await openConfigNode(page, "project");
  const shownHere = rows.filter((k) => k !== "test_budget_pct");
  await expect(proj.locator('[data-testid^="setting-"]')).toHaveCount(shownHere.length);
  for (const key of shownHere) {
    const row = proj.getByTestId(`setting-${key}`);
    await expect(row.locator(".help-i"), key).toHaveCount(1);
    await row.getByTestId(`help-${key}`).hover();
    const text = (await page.getByTestId(`help-${key}-text`).innerText()).trim();
    expect(text, key).toMatch(/Default: /);
    expect(text.length, `${key}: "${text}"`).toBeGreaterThan(120);
    expect(text, key).toBe(PROJECT_SETTINGS.find((d) => d.key === key)!.help.join("\n"));
    await page.mouse.move(1, 1);
    await expect(page.getByTestId(`help-${key}-text`)).toHaveCount(0);
  }
  // the example from the review: seven words are not enough to decide
  await proj.getByTestId("help-blind_review").hover();
  const blind = page.getByTestId("help-blind_review-text");
  await expect(blind).toContainText("a separate review agent checks it without seeing the coder's reasoning");
  await expect(blind).toContainText("costs one more agent run per change");
  await expect(blind).toContainText("Off: changes promote as soon as their tests pass");
  await page.keyboard.press("Escape");

  // every other node: each help icon has a test id and opens a real explanation
  const explained: string[] = [];
  for (const id of await nodeIds(page, "__kodehubConfigCy")) {
    if (id === "project") continue;
    const overlay = await openConfigNode(page, id);
    const icons = overlay.locator(".help-i");
    const n = await icons.count();
    expect(n, `the ${id} node explains itself`).toBeGreaterThan(0);
    for (let i = 0; i < n; i++) {
      const testid = await icons.nth(i).getAttribute("data-testid");
      expect(testid, `a help icon on ${id} has no test id`).toMatch(/^help-/);
      await icons.nth(i).hover();
      const text = (await page.getByTestId(`${testid}-text`).innerText()).trim();
      expect(text.length, `${id} ${testid}: "${text}"`).toBeGreaterThan(80);
      await page.mouse.move(1, 1);
      explained.push(testid!);
    }
  }
  // the settings edited on other nodes state their defaults there
  for (const [id, testid, expected] of [
    ["agent:coding", "help-agent-cap", /Default: 3/], ["schedules", "help-test_cadence", /Defaults: code when it lands, components every 2 h/],
    ["schedules", "help-test_budget_pct", /Default: 30%/], ["backup", "help-db_backup_hours", /Default: every 24 hours/], ["env:prod", "help-env", /Default order: dev, test, qa, preprod, prod/],
  ] as const) {
    const overlay = await openConfigNode(page, id);
    await overlay.getByTestId(testid).hover();
    await expect(page.getByTestId(`${testid}-text`)).toContainText(expected);
    await page.keyboard.press("Escape");
  }
  expect(explained).toEqual(expect.arrayContaining(["help-agent-cap", "help-agent-prompt", "help-agent-permissions", "help-test_cadence", "help-test_budget_pct",
    "help-schedule", "help-db_backup_hours", "help-git", "help-credentials", "help-mcp", "help-releases", "help-release", "help-env"]));
});

test("C1.6 agent caps and the test cadence are rows to add, change and remove", async ({ page, request }) => {
  const c = await newProject(request, "C16", { contexts: ["Web System"] });
  const caps = async () => (await settings(request, c)).agent_caps.value as Record<string, number>;
  const cadence = async () => (await settings(request, c)).test_cadence.value as Record<string, unknown>;
  const defaults = await caps();
  expect(defaults.coding).toBe(3);
  await openApp(page, c);
  await openConfiguration(page);

  // --- a built-in agent type: change, validate, remove, add again
  let a = await openConfigNode(page, "agent:coding");
  await expect(a.getByTestId("agent-cap-state")).toHaveText("Cap: 3 at once");
  await expect(a.locator("textarea, input").filter({ hasText: /\{/ })).toHaveCount(0); // no JSON to edit
  for (const bad of ["-1", "1.5", "many", ""]) {
    await a.getByTestId("agent-cap-input").fill(bad);
    await expect(a.getByTestId("agent-cap-error"), `"${bad}"`).toBeVisible();
    await expect(a.getByTestId("agent-cap-save"), `"${bad}"`).toBeDisabled();
  }
  await a.getByTestId("agent-cap-input").fill("4");
  await expect(a.getByTestId("agent-cap-error")).toHaveCount(0);
  await a.getByTestId("agent-cap-save").click();
  await expect.poll(caps).toEqual({ ...defaults, coding: 4 });
  await expect(a.getByTestId("agent-cap-state")).toHaveText("Cap: 4 at once");
  await a.getByTestId("agent-cap-remove").click();
  await expect.poll(caps).toEqual(Object.fromEntries(Object.entries(defaults).filter(([k]) => k !== "coding")));
  await expect(a.getByTestId("agent-cap-state")).toHaveText("No cap set: one at a time");
  await expect(a.getByTestId("agent-cap-remove")).toHaveCount(0);
  await expect(a.getByTestId("agent-cap-save")).toHaveText("Add cap");
  await a.getByTestId("agent-cap-input").fill("2");
  await a.getByTestId("agent-cap-save").click();
  await expect.poll(caps).toEqual({ ...defaults, coding: 2 });
  await expect(a.getByTestId("agent-cap-state")).toHaveText("Cap: 2 at once");
  await page.keyboard.press("Escape");

  // --- a custom agent type is a node of its own, and takes a cap the same way
  await page.getByTestId("add-agent-type").click();
  await page.getByTestId("agent-type-name").fill("policy");
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await expect.poll(() => nodeIds(page, "__kodehubConfigCy", ".k-agent")).toContain("agent:custom:policy");
  await settled(page, "__kodehubConfigCy");
  a = await openConfigNode(page, "agent:custom:policy");
  await expect(a.getByTestId("agent-cap-state")).toHaveText("No cap set: one at a time");
  await a.getByTestId("agent-cap-input").fill("3");
  await a.getByTestId("agent-cap-save").click();
  await expect.poll(caps).toEqual({ ...defaults, coding: 2, "custom:policy": 3 });
  await expect(a.getByTestId("agent-cap-state")).toHaveText("Cap: 3 at once");
  await a.getByTestId("agent-cap-input").fill("5");
  await a.getByTestId("agent-cap-save").click();
  await expect.poll(caps).toEqual({ ...defaults, coding: 2, "custom:policy": 5 });
  await expect(a.getByTestId("agent-cap-state")).toHaveText("Cap: 5 at once");
  await a.getByTestId("agent-cap-remove").click();
  await expect.poll(caps).toEqual({ ...defaults, coding: 2 });
  await expect(a.getByTestId("agent-cap-state")).toHaveText("No cap set: one at a time");
  await page.keyboard.press("Escape");
  // the stored shape is what it always was: a map of agent type to a whole number
  for (const [type, n] of Object.entries(await caps())) { expect(typeof type).toBe("string"); expect(Number.isInteger(n) && n >= 0, `${type}: ${n}`).toBe(true); }

  // --- the test cadence: rows of level + interval + unit
  const stored = await cadence();
  expect(stored).toEqual({ code: "on_landing", component_hours: 2, container_hours: 4, context_hours: 12, project_hours: 24 });
  const s = await openConfigNode(page, "schedules");
  const rows = s.getByTestId("cadence-rows").locator('[data-testid^="cadence-"][data-testid$="-remove"]');
  await expect(rows).toHaveCount(5);
  await expect(s.getByTestId("cadence-add")).toHaveCount(0); // every level has its row
  // remove two rows, save: their keys are gone and nothing else changed
  await s.getByTestId("cadence-container-remove").click();
  await s.getByTestId("cadence-context-remove").click();
  await expect(rows).toHaveCount(3);
  await s.getByTestId("cadence-save").click();
  await expect.poll(cadence).toEqual({ code: "on_landing", component_hours: 2, project_hours: 24 });
  // add one back, with a unit; a bad interval is refused before it is sent
  await s.getByTestId("cadence-add").click();
  await expect(rows).toHaveCount(4);
  await s.getByTestId("cadence-container-every").fill("0");
  await expect(s.getByTestId("cadence-error")).toContainText("container: enter an interval above 0");
  await expect(s.getByTestId("cadence-save")).toBeDisabled();
  await s.getByTestId("cadence-container-every").fill("abc");
  await expect(s.getByTestId("cadence-save")).toBeDisabled();
  await s.getByTestId("cadence-container-every").fill("30");
  await s.getByTestId("cadence-container-unit").selectOption("minutes");
  await expect(s.getByTestId("cadence-error")).toHaveCount(0);
  await s.getByTestId("cadence-save").click();
  await expect.poll(cadence).toEqual({ code: "on_landing", component_hours: 2, container_hours: 0.5, project_hours: 24 });
  // days are stored as hours; the full run may not be rarer than daily
  await s.getByTestId("cadence-add").click();
  await s.getByTestId("cadence-context-every").fill("2");
  await s.getByTestId("cadence-context-unit").selectOption("days");
  await s.getByTestId("cadence-project-every").fill("3");
  await expect(s.getByTestId("cadence-error")).toContainText("at least daily");
  await s.getByTestId("cadence-project-every").fill("1");
  await s.getByTestId("cadence-save").click();
  await expect.poll(cadence).toEqual({ code: "on_landing", component_hours: 2, container_hours: 0.5, context_hours: 48, project_hours: 24 });
  // reopened, the rows show what was stored
  await page.keyboard.press("Escape");
  const again = await openConfigNode(page, "schedules");
  await expect(again.getByTestId("cadence-container-every")).toHaveValue("30");
  await expect(again.getByTestId("cadence-container-unit")).toHaveValue("minutes");
  await expect(again.getByTestId("cadence-context-every")).toHaveValue("2");
  await expect(again.getByTestId("cadence-context-unit")).toHaveValue("days");
});

test("C1.7 creating a project starts nothing; a person starts the build", async ({ page, request }) => {
  // created in the app, as a person does
  const token = await sessionToken(request);
  await page.addInitScript((t) => localStorage.setItem("kodehub.session", t), token);
  await page.goto("/");
  await expect(page.getByTestId("topnav")).toBeVisible();
  await page.getByTestId("project-switch").selectOption("__all");
  await page.getByTestId("new-project").click();
  const name = `C17 ${Date.now()}`;
  await page.getByTestId("project-name").fill(name);
  await page.getByTestId("project-philosophy").fill("Orders are never lost.");
  await page.getByTestId("ctx-Web System").check();
  await page.getByTestId("create-project-submit").click();
  await expect(page.getByTestId("mission-banner")).toContainText("Orders are never lost", { timeout: 30_000 });
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const project: string = (await (await request.get("/api/projects", { headers })).json()).find((p: Json) => p.name === name).id;
  const c: Ctx = { token, project, headers: { ...headers, "x-kodehub-project": project } };

  // nothing was queued and no agent started
  expect((await settings(request, c)).kickoff).toEqual(expect.objectContaining({ value: false, source: "default" }));
  expect(await get(request, c, "/api/work-items")).toEqual([]);
  expect(await get(request, c, "/api/proposals")).toEqual([]);
  const stats: Json = await get(request, c, "/api/queue/stats");
  expect(JSON.stringify(stats)).not.toMatch(/"(claimed|queued|running)":\s*[1-9]/);
  await page.getByTestId("tab-work").click();
  await page.getByRole("button", { name: "all" }).click();
  await expect(page.locator(".queue-row")).toHaveCount(0);

  // the setting is off, and its help says exactly what the chain does
  await openConfiguration(page);
  const proj = await openConfigNode(page, "project");
  const row = proj.getByTestId("setting-kickoff");
  await expect(row.getByTestId("input-kickoff")).not.toBeChecked();
  await expect(row).toContainText("from default");
  await row.getByTestId("help-kickoff").hover();
  const help = page.getByTestId("help-kickoff-text");
  await expect(help).toContainText("an architect agent tidies a spoken philosophy and evaluates the requirements, then one planning agent per context plans its containers and components");
  await expect(help).toContainText("the planners queue the test writers, and the test writers the coders");
  await expect(help).toContainText("Default: off. Creating a project starts no agents");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");

  // still nothing after looking around; then the person starts it
  expect(await get(request, c, "/api/work-items")).toEqual([]);
  await page.getByTestId("tab-map").click();
  await expect(page.getByTestId("start-build-bar")).toContainText("Nothing is being built yet");
  await page.getByTestId("help-start-build").hover();
  await expect(page.getByTestId("help-start-build-text")).toContainText("Creating a project never starts agents on its own");
  await page.keyboard.press("Escape");
  await page.getByTestId("start-build").click();
  await expect(page.getByTestId("start-build-bar")).toHaveCount(0);
  const work: Json[] = await get(request, c, "/api/work-items");
  const chain = work.filter((w) => w.task?.kickoff);
  expect(chain.length).toBeGreaterThanOrEqual(2);
  expect(chain.map((w) => w.agent_type)).toEqual(expect.arrayContaining(["architect", "planning"]));
  // it starts once: the bar stays away after a reload, and a second start is refused
  await page.reload();
  await expect(page.getByTestId("topnav")).toBeVisible();
  // the app opens on the project page (build spec C6.1); the bar lives on the Design graph
  await page.getByTestId("tab-map").click();
  await expect(page.getByTestId("badge-life-contexts/web-system")).toBeVisible({ timeout: 30_000 });
  await expect(page.getByTestId("start-build-bar")).toHaveCount(0);
  const second = await request.post(`/api/projects/${project}/kickoff`, { headers: c.headers });
  expect(second.status()).toBe(409);
});

// ------------------------------------------------------------------------------------- C2

test("C2.1 C2.2 Configuration is a labeled property graph around the project node", async ({ page, request }) => {
  const c = await newProject(request, "C21", {}, true);
  await openApp(page, c);
  // the tab is called Configuration (not Settings), and there is no settings page
  await expect(page.getByTestId("tab-configuration")).toHaveText("Configuration");
  await expect(page.getByTestId("topnav").getByRole("button", { name: /settings/i })).toHaveCount(0);
  await openConfiguration(page);
  await expect(page.getByTestId("configuration-screen").locator("h2")).toHaveText("Configuration");
  await planSchedules(page);

  const graph = await page.evaluate(() => {
    const cy = (window as Json).__kodehubConfigCy;
    return {
      nodes: cy.nodes().map((n: Json) => ({ id: n.id() as string, kind: n.data("kind") as string, text: n.data("text") as string })),
      edges: cy.edges().map((e: Json) => ({ source: e.source().id() as string, target: e.target().id() as string, label: e.data("label") as string })),
    };
  });
  const kind = (k: string) => graph.nodes.filter((n: Json) => n.kind === k);
  const edge = (s: string, t: string) => graph.edges.find((e: Json) => e.source === s && e.target === t);

  // one project node; everything hangs off it
  expect(kind("project").map((n: Json) => n.id)).toEqual(["project"]);
  // agent type nodes, each carrying its cap (C2.2), attached to the project by a labeled edge
  const caps = (await settings(request, c)).agent_caps.value as Record<string, number>;
  const agentTypes: Json = await get(request, c, "/api/agent-types");
  expect(kind("agent").map((n: Json) => n.id).sort()).toEqual(agentTypes.agents.map((a: Json) => `agent:${a.name}`).sort());
  for (const a of agentTypes.agents) {
    const n = graph.nodes.find((x: Json) => x.id === `agent:${a.name}`)!;
    expect(n.text, a.name).toBe(`${a.name}\ncap ${caps[a.name]}`);
    expect(edge("project", n.id)?.label, a.name).toBe("agent type");
  }
  // the test schedule, its schedules, and the test containers its runs happen in
  expect(kind("schedules").length).toBe(1);
  expect(edge("project", "schedules")?.label).toBe("tests on");
  const schedules: Json[] = await get(request, c, "/api/schedules");
  expect(schedules.length).toBeGreaterThan(0);
  expect(kind("schedule").map((n: Json) => n.id).sort()).toEqual(schedules.map((x) => `sched:${x._key}`).sort());
  for (const n of kind("schedule")) { expect(edge("schedules", n.id), n.id).toBeTruthy(); expect(n.text).toMatch(/\n(every|paused ·) /); }
  const containerTypes: Json[] = await get(request, c, "/api/test-container-types");
  expect(containerTypes.length).toBeGreaterThan(0);
  const drawn = [...kind("container"), ...kind("containers")];
  if (containerTypes.length <= 4) expect(kind("container").map((n: Json) => n.id).sort()).toEqual(containerTypes.map((t) => `ctr:${t.name}`).sort());
  else expect(kind("containers").map((n: Json) => n.text)).toEqual([`Test containers\n${containerTypes.length} types`]);
  for (const n of drawn) expect(edge("schedules", n.id)?.label, n.id).toBe("runs in");
  // the backup node
  expect(kind("backup").map((n: Json) => n.text)).toEqual(["Backups\nevery 24 h"]);
  expect(edge("project", "backup")).toBeTruthy();
  // every node is reachable from the project
  const reach = new Set(["project"]);
  for (let grew = true; grew;) { grew = false; for (const e of graph.edges) if (reach.has(e.source) && !reach.has(e.target)) { reach.add(e.target); grew = true; } }
  expect(graph.nodes.filter((n: Json) => !reach.has(n.id)).map((n: Json) => n.id)).toEqual([]);

  // the cap is a property of the agent type: changed on its node, shown on its node
  const a = await openConfigNode(page, "agent:review");
  await expect(a.getByTestId("agent-type-review")).toBeVisible();
  await a.getByTestId("agent-cap-input").fill("6");
  await a.getByTestId("agent-cap-save").click();
  await expect.poll(() => page.evaluate(() => (window as Json).__kodehubConfigCy.getElementById("agent:review").data("text"))).toBe("review\ncap 6");
  await page.keyboard.press("Escape");
  // caps are nowhere on the project node
  const proj = await openConfigNode(page, "project");
  await expect(proj.getByTestId("setting-agent_caps")).toHaveCount(0);
  await expect(proj).not.toContainText(/concurrency cap/i);
  await page.keyboard.press("Escape");

  // a test container's node shows what it is made of
  const ctr = await openConfigNode(page, drawn[0].id);
  await expect(ctr).toContainText(containerTypes[0].name);
  await page.keyboard.press("Escape");
  // the backup node changes the backup interval
  const b = await openConfigNode(page, "backup");
  await b.getByTestId("input-db_backup_hours").fill("6");
  await b.getByTestId("save-db_backup_hours").click();
  await expect.poll(async () => (await settings(request, c)).db_backup_hours.value).toBe(6);
  await expect.poll(() => page.evaluate(() => (window as Json).__kodehubConfigCy.getElementById("backup").data("text"))).toBe("Backups\nevery 6 h");
});

test("C2.3 releases are nodes on the Configuration graph; there is no Releases tab", async ({ page, request }) => {
  const c = await newProject(request, "C23", {}, true);
  await openApp(page, c);
  await expect(page.locator(".tabs .tab")).toHaveText(TABS);
  await expect(page.getByTestId("tab-releases")).toHaveCount(0);
  await openConfiguration(page);
  const releaseTexts = () => page.evaluate(() => ((window as Json).__kodehubConfigCy.nodes(".k-release") as Json).map((n: Json) => n.data("text") as string).sort());
  expect(await releaseTexts()).toEqual(["0.1.0\nopen · current"]);
  // a second and a third release, made on the graph: one project has many releases
  const rel = await openConfigNode(page, "releases");
  await expect(rel.getByTestId("next-release-label")).toHaveText("0.1.1");
  await rel.getByTestId("cut-release").click();
  // (one stream: the release before the new one is frozen, D-142)
  await expect.poll(releaseTexts).toEqual(["0.1.0\nfrozen", "0.1.1\nopen · current"]);
  await rel.getByTestId("release-minor").fill("2");
  await rel.getByTestId("release-patch").fill("0");
  await expect(rel.getByTestId("next-release-label")).toHaveText("0.2.0");
  await rel.getByTestId("cut-release").click();
  await expect.poll(releaseTexts).toEqual(["0.1.0\nfrozen", "0.1.1\nfrozen", "0.2.0\nopen · current"]);
  await page.keyboard.press("Escape");
  // they are the server's releases, by label, each attached under the Releases node of the project
  const releases: Json[] = await get(request, c, "/api/releases");
  expect(releases.map((r) => r.label).sort()).toEqual(["0.1.0", "0.1.1", "0.2.0"]);
  const tree = await page.evaluate(() => {
    const cy = (window as Json).__kodehubConfigCy;
    const up = (id: string): string[] => { const e = cy.edges().filter((x: Json) => x.target().id() === id && x.data("label") !== "runs in")[0]; return e ? [e.source().id(), ...up(e.source().id())] : []; };
    return { ofReleases: cy.edges().filter((x: Json) => x.source().id() === "project" && x.target().id() === "releases").length,
      chains: (cy.nodes(".k-release") as Json).map((n: Json) => up(n.id())) as string[][] };
  });
  expect(tree.ofReleases).toBe(1);
  for (const chain of tree.chains) expect(chain.slice(-2)).toEqual(["releases", "project"]);
  // a release node opens that release, with its root hash (Part B)
  await settled(page, "__kodehubConfigCy");
  const one = await openConfigNode(page, releases.find((r) => r.label === "0.1.1")!._id);
  await expect(one.getByTestId("release-state-0.1.1")).toHaveText("frozen");
  await expect(one.getByTestId("release-root-hash")).toHaveText(/^[0-9a-f]{16}…$/);
  await page.keyboard.press("Escape");
  // the status bar's Releases button leads to the graph, not to a tab of its own
  await page.getByTestId("tab-map").click();
  await page.getByTestId("open-releases").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  await expect(page.locator(".tabs .tab.on")).toHaveText("Configuration");
});

test("C2.4 use cases are nodes on the Design graph; there is no Use Cases tab", async ({ page, request }) => {
  const c = await newProject(request, "C24", {}, true);
  await request.put(`/api/scopes/project:${c.project}/settings/use_case_check`, { headers: c.headers, data: { value: false } });
  await openApp(page, c);
  await expect(page.locator(".tabs .tab")).toHaveText(TABS);
  await expect(page.getByTestId("tab-use-cases")).toHaveCount(0);
  await expect(page.getByTestId("topnav")).not.toContainText(/use cases/i);
  await designAt(page, "context");
  expect(await nodeIds(page, "__kodehubCy", ".use_case")).toEqual([]);

  // added from a node's menu, it appears on the graph as a node of its own type
  await clickNode(page, "__kodehubCy", ".authentication", "right");
  await page.getByTestId("menu-add_use_case").click();
  await page.getByTestId("design-name").fill("signs in with the right password");
  await page.getByTestId("design-text").fill("their account page");
  await page.getByTestId("design-submit").click();
  await expect.poll(async () => (await nodeIds(page, "__kodehubCy", ".use_case")).length, { timeout: 20_000 }).toBe(1);
  const ucs: Json[] = await get(request, c, "/api/use-cases");
  expect(ucs.map((u) => [u.name, u.state])).toEqual([["signs in with the right password", "draft"]]);
  const map: Json = await get(request, c, "/api/map");
  const node = map.nodes.find((n: Json) => n.level === "use_case");
  expect(node.label).toContain("signs in with the right password");
  const authentication = map.nodes.find((n: Json) => n.level === "context" && n.id.endsWith(".authentication"));
  expect(map.edges.some((e: Json) => e.kind === "exercises" && e.source === node.id && e.target === authentication.id), "an exercises edge to the node it was added on").toBe(true);

  // it opens next to itself, and goes live from there once it has an expected-outcome test
  await designAt(page, "container");
  const ucId = (await nodeIds(page, "__kodehubCy", ".use_case"))[0];
  await clickNode(page, "__kodehubCy", ucId);
  const overlay = page.getByTestId("use-case-overlay");
  await expect(overlay).toContainText("signs in with the right password");
  await expect(overlay).toContainText("draft");
  await overlay.locator('select[name="kh-uc-test"]').selectOption({ label: "test_valid_login_succeeds" });
  await overlay.getByRole("button", { name: "Link" }).click();
  await overlay.getByRole("button", { name: "Go live" }).click();
  await expect(overlay).toContainText("live");
  await expect.poll(async () => (await nodeIds(page, "__kodehubCy", ".use_case.uc-live")).length).toBe(1);
});

test("C2.5 every node of both graphs is edited in an overlay next to it", async ({ page, request }) => {
  const c = await newProject(request, "C25", {}, true);
  const seedMap: Json = await get(request, c, "/api/map");
  const container = seedMap.nodes.find((n: Json) => n.level === "container").id as string;
  const uc = await request.post("/api/use-cases", { headers: c.headers, data: { name: "signs in", description: "their account", nodes: [container] } });
  expect(uc.ok(), await uc.text()).toBeTruthy();
  await openApp(page, c);

  // --- the Configuration graph: every node
  await openConfiguration(page);
  await planSchedules(page);
  const cfgIds = await nodeIds(page, "__kodehubConfigCy");
  const kinds = new Set<string>();
  for (const id of cfgIds) {
    const overlay = await openConfigNode(page, id);
    await expectBeside(overlay, await nodeRect(page, "__kodehubConfigCy", id), `Configuration node ${id}`);
    await expect(overlay).toHaveAttribute("role", "dialog");
    kinds.add((await overlay.getAttribute("data-testid"))!.replace("cfg-overlay-", ""));
    await overlay.getByRole("button", { name: "Close" }).click();
    await expect(overlay).toHaveCount(0);
  }
  expect([...kinds].sort()).toEqual(expect.arrayContaining(["agent", "backup", "credentials", "env", "git", "mcp", "project", "release", "releases", "schedule", "schedules"]));
  expect(await nodeIds(page, "__kodehubConfigCy"), "opening overlays changed the Configuration graph").toEqual(cfgIds);
  // no side panel, anywhere (`.drawer` was the class of the one the app used to have)
  await expect(page.locator("aside, .sidebar, .side-panel, .drawer, .drawer-backdrop")).toHaveCount(0);

  // --- the Design graph: a context, a container, a component, a piece of code, a use case
  await designAt(page, "symbol");
  const before = await nodeIds(page, "__kodehubCy");
  expect(before.length).toBeGreaterThan(10);
  const map: Json = await get(request, c, "/api/map");
  const level = (l: string, kind?: string) => map.nodes.find((n: Json) => n.level === l && !n.ghost && (!kind || n.kind === kind)).id as string;
  const cases: [string, string, "context" | "container" | "component" | "symbol"][] = [
    [level("context"), "design-node-overlay", "context"], [level("container"), "design-node-overlay", "container"],
    [level("component"), "design-node-overlay", "component"], [level("symbol", "function"), "node-overlay", "symbol"],
  ];
  for (const [id, testid, depth] of cases) {
    await designAt(page, depth);
    await clickNode(page, "__kodehubCy", id);
    const overlay = page.getByTestId(testid);
    await expectBeside(overlay, await nodeRect(page, "__kodehubCy", id), `Design ${depth} ${id}`);
    await expect(overlay).toHaveAttribute("role", "dialog");
    await page.keyboard.press("Escape");
    await expect(overlay).toHaveCount(0);
  }
  // the code detail is an overlay too: the code, its tests and Run now, not a docked panel
  await designAt(page, "symbol");
  await clickNode(page, "__kodehubCy", level("symbol", "function"));
  const detail = page.getByTestId("node-overlay");
  await expect(detail.getByTestId("node-panel")).toBeVisible();
  await expect(detail.getByTestId("np-name")).not.toBeEmpty();
  expect(await detail.evaluate((e) => getComputedStyle(e).position)).toBe("fixed");
  await page.keyboard.press("Escape");
  // a use case
  const ucId = (await nodeIds(page, "__kodehubCy", ".use_case"))[0];
  expect(ucId, "the use case is on the Design graph").toBeTruthy();
  await clickNode(page, "__kodehubCy", ucId);
  await expectBeside(page.getByTestId("use-case-overlay"), await nodeRect(page, "__kodehubCy", ucId), "use case");
  await page.keyboard.press("Escape");

  // editing happens in the overlay: a context's description is saved from it
  await designAt(page, "context");
  const ctxId = level("context");
  await clickNode(page, "__kodehubCy", ctxId);
  const edit = page.getByTestId("design-node-overlay");
  await expect(edit.getByTestId("design-node-save")).toBeDisabled();
  await edit.getByTestId("design-node-description").fill("Who may sign in, and how we know it is them.");
  await edit.getByTestId("design-node-save").click();
  await expect.poll(async () => ((await get(request, c, "/api/map")) as Json).nodes.find((n: Json) => n.id === ctxId).description).toBe("Who may sign in, and how we know it is them.");
  await page.keyboard.press("Escape");
  await expect(edit).toHaveCount(0);
  // (two clicks on a node within a quarter of a second are a double-click, which folds it)
  await settled(page, "__kodehubCy");
  await clickNode(page, "__kodehubCy", ctxId);
  await expect(page.getByTestId("design-node-description")).toHaveValue("Who may sign in, and how we know it is them.");
  await page.keyboard.press("Escape");

  // the graph rendering and the time slider are still there, with the same nodes
  await expect(page.getByTestId("system-map").locator("canvas").first()).toBeVisible();
  await expect(page.getByTestId("time-slider")).toBeVisible();
  await designAt(page, "symbol");
  expect((await nodeIds(page, "__kodehubCy")).sort(), "opening overlays changed the Design graph").toEqual([...before].sort());
});

test("C2.5 an overlay stays inside the window when its node is off screen", async ({ page, request }) => {
  const c = await newProject(request, "C25off", {}, true);
  const seedMap: Json = await get(request, c, "/api/map");
  const container = seedMap.nodes.find((n: Json) => n.level === "container" && !n.ghost).id as string;
  const uc = await request.post("/api/use-cases", { headers: c.headers, data: { name: "signs in", description: "their account", nodes: [container] } });
  expect(uc.ok(), await uc.text()).toBeTruthy();
  await openApp(page, c);
  await designAt(page, "container");
  const ucId = (await nodeIds(page, "__kodehubCy", ".use_case"))[0];
  expect(ucId, "the use case is on the Design graph").toBeTruthy();

  /** Move the graph so the node's left edge is at viewport x `to`, then select the node (the
   *  node is not on screen, so it cannot be clicked: this is the graph's own tap, as when a
   *  node is selected while the graph is still moving it into view). */
  const selectAt = async (id: string, to: number) => {
    await page.keyboard.press("Escape");
    await page.evaluate(([id, to]) => {
      const cy = (window as Json).__kodehubCy;
      const n = cy.getElementById(id);
      const box = cy.container().getBoundingClientRect();
      cy.panBy({ x: (to as number) - (box.left + n.renderedBoundingBox({}).x1), y: 0 });
      n.emit("tap");
    }, [id, to] as [string, number]);
  };
  const expectInside = async (overlay: Locator, what: string) => {
    await expect(overlay, what).toBeVisible();
    let prev = "";
    await expect.poll(async () => { const b = JSON.stringify(await overlay.boundingBox()); const same = b === prev; prev = b; return same; }, { intervals: [100] }).toBe(true);
    const o = (await overlay.boundingBox())!;
    expect(o.x, `${what}: left edge`).toBeGreaterThanOrEqual(0);
    expect(o.x + o.width, `${what}: right edge`).toBeLessThanOrEqual(VIEW.width);
    expect(o.y, `${what}: top edge`).toBeGreaterThanOrEqual(0);
  };

  // off screen to the right by a little, by a lot, and off screen to the left
  for (const to of [VIEW.width + 83, VIEW.width + 900, -2500]) {
    await selectAt(ucId, to);
    const overlay = page.getByTestId("use-case-overlay");
    await expectInside(overlay, `use case with its node at x ${to}`);
    // its controls can be reached: a real click, which Playwright refuses outside the viewport
    await overlay.getByRole("button", { name: "Close" }).click({ timeout: 5000 });
    await expect(overlay).toHaveCount(0);

    await selectAt(container, to);
    const edit = page.getByTestId("design-node-overlay");
    await expectInside(edit, `container with its node at x ${to}`);
    await edit.getByRole("button", { name: "Close" }).click({ timeout: 5000 });
    await expect(edit).toHaveCount(0);
  }
});

test("C2.6 the graph of what is built is called Design",async ({ page, request }) => {
  const c = await newProject(request, "C26", { contexts: ["Web System"] });
  await openApp(page, c);
  await expect(page.getByTestId("tab-map")).toHaveText("Design");
  await expect(page.locator(".tabs .tab")).toHaveText(TABS);
  await expect(page.locator(".tabs")).not.toContainText(/\bMap\b/);
  await expect(page.locator(".tabs")).not.toContainText(/\bSettings\b/);
  // the same word where the app speaks about the graph (the app opens on the project page,
  // build spec C6.1; the bar is on the graph)
  await page.getByTestId("tab-map").click();
  await expect(page.getByTestId("start-build-bar")).toContainText("When the Design graph says what you want");
  await designAt(page, "context");
  await rightClickBackground(page);
  await expect(page.getByTestId("design-menu").locator(".ctx-title")).toHaveText("Design");
});

// ------------------------------------------------------------------------------------- C3

test("C3.1 the context menu creates children, tests, requirements, use cases and edges", async ({ page, request }) => {
  const c = await newProject(request, "C31", { contexts: ["Web System", "Payments"] });
  await openApp(page, c);
  await designAt(page, "context");
  const map = (): Promise<Json> => get(request, c, "/api/map");
  const menu = page.getByTestId("design-menu");
  const items = () => menu.locator('[role="menuitem"]').evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")));
  const byName = async (level: string, label: string) => (await map()).nodes.find((n: Json) => n.level === level && n.label === label);

  // --- a context: its child is a container
  await clickNode(page, "__kodehubCy", ".payments", "right");
  await expect(menu.locator(".ctx-title")).toHaveText("Payments");
  expect(await items()).toEqual(["menu-add_child", "menu-add_test", "menu-add_requirement", "menu-add_use_case", "menu-connect"]);
  await expect(menu.getByTestId("menu-add_child")).toContainText("Add a container");
  await menu.getByTestId("menu-add_child").click();
  await page.getByTestId("design-name").fill("Ledger");
  await page.getByTestId("design-submit").click();
  await expect.poll(async () => (await byName("container", "Ledger"))?.parent, { timeout: 20_000 }).toMatch(/^contexts\/.*\.payments$/);
  const payments = (await map()).nodes.find((n: Json) => n.level === "context" && n.id.endsWith(".payments")).id as string;
  const ledger = (await byName("container", "Ledger")).id as string;

  // --- a container: its child is a component. Control-click opens the same menu as right-click.
  await designAt(page, "container");
  await page.keyboard.down("Control");
  await clickNode(page, "__kodehubCy", ledger);
  await page.keyboard.up("Control");
  await expect(menu.locator(".ctx-title")).toHaveText("Ledger");
  await expect(page.getByTestId("design-node-overlay"), "control-click is the menu, not a selection").toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await clickNode(page, "__kodehubCy", ledger, "right");
  await expect(menu.locator(".ctx-title")).toHaveText("Ledger");
  expect(await items()).toEqual(["menu-add_child", "menu-add_test", "menu-add_requirement", "menu-add_use_case", "menu-connect"]);
  await expect(menu.getByTestId("menu-add_child")).toContainText("Add a component");
  await menu.getByTestId("menu-add_child").click();
  await page.getByTestId("design-name").fill("Postings");
  await page.getByTestId("design-submit").click();
  await expect.poll(async () => (await byName("component", "Postings"))?.parent, { timeout: 20_000 }).toBe(ledger);
  const postings = (await byName("component", "Postings")).id as string;

  // --- a component: its child is code, which an agent writes (queued, never typed here)
  await designAt(page, "component");
  await clickNode(page, "__kodehubCy", postings, "right");
  await expect(menu.locator(".ctx-title")).toHaveText("Postings");
  expect(await items()).toEqual(["menu-add_code", "menu-add_test", "menu-add_requirement", "menu-add_use_case", "menu-connect"]);
  await menu.getByTestId("menu-add_code").click();
  await page.getByTestId("design-text").fill("a function that posts a debit and a credit together");
  await page.getByTestId("design-submit").click();
  const work = (): Promise<Json[]> => get(request, c, "/api/work-items");
  await expect.poll(async () => (await work()).filter((w) => w.kind === "add_code").map((w) => [w.agent_type, w.target, w.task.description]))
    .toEqual([["coding", postings, "a function that posts a debit and a credit together"]]);

  // --- add a test: queued for the test author agent, on that node
  await clickNode(page, "__kodehubCy", postings, "right");
  await menu.getByTestId("menu-add_test").click();
  await page.getByTestId("design-text").fill("a posting that does not balance is refused");
  await page.getByTestId("design-submit").click();
  await expect.poll(async () => (await work()).filter((w) => w.kind === "write_test").map((w) => [w.agent_type, w.target, w.task.description]))
    .toEqual([["test_author", postings, "a posting that does not balance is refused"]]);

  // --- add a requirement, technical, from the menu
  await designAt(page, "container");
  await clickNode(page, "__kodehubCy", ledger, "right");
  await menu.getByTestId("menu-add_requirement").click();
  const form = page.getByTestId("form-add_requirement");
  await expect(form.getByTestId("req-kind-business")).toHaveAttribute("aria-pressed", "true");
  await form.getByTestId("req-kind-technical").click();
  await form.getByTestId("req-title").fill("Postings are append-only");
  await form.getByTestId("req-statement").fill("A posting is never changed or deleted; a correction is a new posting.");
  await form.getByTestId("req-add").click();
  await expect(form).toHaveCount(0);
  const reqs = async (): Promise<Json[]> => (await get(request, c, "/api/requirements")).requirements;
  await expect.poll(async () => (await reqs()).filter((r) => r.title === "Postings are append-only").map((r) => [r.kind, r.applies_to]))
    .toEqual([["technical", [ledger]]]);

  // --- the requirement pill does the same job: it offers "add requirement" (business here)
  await page.getByTestId("badge-reqs-containers/ledger").click();
  const pill = page.getByTestId("overlay-requirements");
  await expect(pill.getByTestId("cascade")).toContainText("Postings are append-only");
  await pill.getByTestId("add-requirement-here").click();
  await expect(pill.getByTestId("req-kind-business")).toHaveAttribute("aria-pressed", "true");
  await pill.getByTestId("req-title").fill("Every payment has a receipt");
  await pill.getByTestId("req-statement").fill("A customer can always get a receipt for a payment they made.");
  await pill.getByTestId("req-add").click();
  await expect(pill.getByTestId("cascade")).toContainText("Every payment has a receipt");
  await expect.poll(async () => (await reqs()).filter((r) => r.title === "Every payment has a receipt").map((r) => [r.kind, r.applies_to]))
    .toEqual([["business", [ledger]]]);
  await expect(page.getByTestId("badge-reqs-containers/ledger")).toContainText("B");
  await expect(page.getByTestId("badge-reqs-containers/ledger")).toContainText("T");
  await page.keyboard.press("Escape");

  // --- add a use case
  await clickNode(page, "__kodehubCy", ledger, "right");
  await menu.getByTestId("menu-add_use_case").click();
  await page.getByTestId("design-name").fill("pays for a basket");
  await page.getByTestId("design-text").fill("a receipt");
  await page.getByTestId("design-submit").click();
  await expect.poll(async () => (await get(request, c, "/api/use-cases") as Json[]).map((u) => [u.name, u.nodes]), { timeout: 20_000 }).toEqual([["pays for a basket", [ledger]]]);
  await expect.poll(async () => (await nodeIds(page, "__kodehubCy", ".use_case")).length, { timeout: 20_000 }).toBe(1);

  // --- create an edge to another node, with a label
  await designAt(page, "container");
  await clickNode(page, "__kodehubCy", ledger, "right");
  await menu.getByTestId("menu-connect").click();
  await expect(page.getByTestId("connect-banner")).toContainText("Click the node to connect Ledger to");
  await page.getByTestId("connect-label").fill("records payments for");
  const web = (await map()).nodes.find((n: Json) => n.level === "context" && n.id.endsWith(".web-system")).id as string;
  await clickNode(page, "__kodehubCy", web);
  await expect.poll(async () => (await map()).edges.filter((e: Json) => e.kind === "interacts_with").map((e: Json) => [e.source, e.target, e.label]), { timeout: 20_000 })
    .toEqual([[ledger, web, "records payments for"]]);
  await expect(page.getByTestId("connect-banner")).toHaveCount(0);
  // picking the other end of an edge does not also open that node
  await expect(page.getByTestId("design-node-overlay")).toHaveCount(0);

  // --- the empty background adds a context; everything a person added is in place, unapproved
  await designAt(page, "context");
  await rightClickBackground(page);
  expect(await items()).toEqual(["menu-add_context"]);
  await menu.getByTestId("menu-add_context").click();
  await page.getByTestId("design-name").fill("Reporting");
  await page.getByTestId("design-submit").click();
  await expect.poll(async () => (await byName("context", "Reporting"))?.id, { timeout: 20_000 }).toBeTruthy();
  expect(await get(request, c, "/api/approvals")).toEqual([]);
  expect(payments).toBeTruthy();
});

test("C3.2 requirements open next to the node, with a link to the philosophy instead of its text", async ({ page, request }) => {
  const philosophy = "Checkout is fast and never loses an order. Customers are told the truth about stock.";
  const c = await newProject(request, "C32", { contexts: ["Web System", "Payments", "Catalog", "Shipping"], philosophy });
  const map: Json = await get(request, c, "/api/map");
  const ctx = map.nodes.find((n: Json) => n.level === "context" && n.id.endsWith(".payments")).id as string;
  const made = await request.post("/api/requirements", { headers: c.headers, data: { title: "Orders are never lost", statement: "A confirmed order survives the loss of a machine.", kind: "business", applies_to: [ctx] } });
  expect(made.ok(), await made.text()).toBeTruthy();
  await openApp(page, c);
  await designAt(page, "context");

  await page.getByTestId("badge-reqs-contexts/payments").click();
  const overlay = page.getByTestId("overlay-requirements");
  await expect(overlay.getByTestId("cascade")).toContainText("Orders are never lost");
  // next to the node (not at the left edge of the window, not a side panel)
  await expectBeside(overlay, await nodeRect(page, "__kodehubCy", ctx), "requirements overlay");
  expect(await overlay.evaluate((e) => getComputedStyle(e).position)).toBe("fixed");
  // the philosophy text is not printed in it
  await expect(overlay).not.toContainText("never loses an order");
  await expect(overlay).not.toContainText("told the truth about stock");
  await expect(overlay.locator(".philosophy-text")).toHaveCount(0);
  // a link opens it separately, and the requirements stay as they were
  const link = overlay.getByTestId("philosophy-link");
  await expect(link).toHaveText("Philosophy (used as tiebreaker)");
  await expect(page.getByTestId("philosophy-popup")).toHaveCount(0);
  await link.click();
  const popup = page.getByTestId("philosophy-popup");
  await expect(popup.getByTestId("philosophy-popup-text")).toHaveText(philosophy);
  await expect(overlay.getByTestId("cascade")).toContainText("Orders are never lost");
  await expect(overlay).not.toContainText("never loses an order");
  expect(await popup.evaluate((e, o) => !o!.contains(e), await overlay.elementHandle()), "the philosophy is its own overlay").toBe(true);
  const [a, b] = [(await overlay.boundingBox())!, (await popup.boundingBox())!];
  expect(b.x >= a.x + a.width || b.x + b.width <= a.x, "the two overlays do not cover each other").toBe(true);
  // closing the philosophy leaves the requirements open
  await popup.getByRole("button", { name: "Close" }).click();
  await expect(popup).toHaveCount(0);
  await expect(overlay.getByTestId("cascade")).toBeVisible();
});

test("C3.3 the \"path of\" pill explains itself and closes and reopens the same way", async ({ page, request }) => {
  const c = await newProject(request, "C33", {}, true);
  await openApp(page, c);
  const pill = page.getByTestId("path-pill");
  const lit = () => page.evaluate(() => { const cy = (window as Json).__kodehubCy; return { hl: cy.nodes(".hl").length as number, dim: cy.nodes(".dim").length as number }; });
  await page.getByTestId("tab-map").click();
  await settled(page, "__kodehubCy");
  await expect(pill).toHaveCount(0);
  expect(await lit()).toEqual({ hl: 0, dim: 0 });

  const choose = async () => {
    await page.getByTestId("tab-requirements").click();
    await page.getByTestId("req-r1-generic-failure").click();
    await page.getByTestId("tab-map").click();
  };
  await choose();
  await expect(pill).toContainText(/^Path of R1/);
  // the tooltip says what the pill means
  const tip = await pill.getAttribute("title");
  expect(tip).toContain("The path of this requirement: the nodes it applies to, everything beneath them, and the tests that verify it are lit");
  expect(tip).toContain("× clears it");
  // and the help icon says the same at more length, including how it goes away
  await pill.getByTestId("help-path").hover();
  await expect(page.getByTestId("help-path-text")).toContainText("It appears when you select or open a requirement, and stays until you clear it with ×, press Escape, or choose another requirement");
  await page.mouse.move(2, 2);
  await expect.poll(async () => (await lit()).hl).toBeGreaterThan(3);
  const first = { text: await pill.innerText(), ...(await lit()) };

  // close with ×: the pill and the highlight both go
  await pill.getByRole("button", { name: "Clear highlight" }).click();
  await expect(pill).toHaveCount(0);
  await expect.poll(lit).toEqual({ hl: 0, dim: 0 });
  // reopen: exactly the same pill and the same path
  await choose();
  await expect(pill).toBeVisible();
  await expect.poll(async () => ({ text: await pill.innerText(), ...(await lit()) })).toEqual(first);
  // close with Escape, reopen: the same again
  await page.keyboard.press("Escape");
  await expect(pill).toHaveCount(0);
  await expect.poll(lit).toEqual({ hl: 0, dim: 0 });
  await choose();
  await expect.poll(async () => ({ text: await pill.innerText(), ...(await lit()) })).toEqual(first);
  // it survives a visit to another tab, and choosing the requirement again clears it
  await page.getByTestId("tab-work").click();
  await page.getByTestId("tab-map").click();
  await expect(pill).toBeVisible();
  await choose();
  await expect(pill).toHaveCount(0);
  await expect.poll(lit).toEqual({ hl: 0, dim: 0 });
});

test("C3.4 C3.5 find, layout, time slider, status bar and terminal are kept; people define the top, agents plan below", async ({ page, request }) => {
  const c = await newProject(request, "C34", {}, true);
  const second = await request.post("/api/releases", { headers: c.headers, data: {} });
  expect(second.ok(), await second.text()).toBeTruthy();
  await openApp(page, c);
  await designAt(page, "symbol");

  // find: type, pick, the node is selected and opened
  await page.getByTestId("map-search").fill("hash_pass");
  await page.getByTestId("search-result-hash_password").click();
  await expect(page.getByTestId("node-overlay").getByTestId("np-name")).toHaveText("hash_password");
  expect(await page.evaluate(() => ((window as Json).__kodehubCy.nodes(".sel") as Json).map((n: Json) => n.data("label")))).toEqual(["hash_password"]);
  await page.keyboard.press("Escape");
  // ⌘K / Ctrl-K goes to the search box
  await page.keyboard.press("Control+k");
  await expect(page.getByTestId("map-search")).toBeFocused();
  await page.keyboard.press("Escape");

  // auto layout by context and container: every node is drawn inside its parent, contexts apart
  await settled(page, "__kodehubCy");
  const layout = await page.evaluate(() => {
    const cy = (window as Json).__kodehubCy;
    const bb = (n: Json) => n.boundingBox({ includeLabels: false, includeOverlays: false });
    const outside: string[] = [];
    cy.nodes(":visible").forEach((n: Json) => {
      const p = n.parent();
      if (p.empty()) return;
      const a = bb(n), b = bb(p);
      if (a.x1 < b.x1 - 1 || a.x2 > b.x2 + 1 || a.y1 < b.y1 - 1 || a.y2 > b.y2 + 1) outside.push(n.id());
    });
    const ctx = cy.nodes(".context:visible").map((n: Json) => bb(n));
    let overlap = 0;
    for (let i = 0; i < ctx.length; i++) for (let j = i + 1; j < ctx.length; j++) {
      if (ctx[i].x1 < ctx[j].x2 && ctx[j].x1 < ctx[i].x2 && ctx[i].y1 < ctx[j].y2 && ctx[j].y1 < ctx[i].y2) overlap++;
    }
    return { outside, overlap, contexts: ctx.length, inParents: cy.nodes(":visible").filter((n: Json) => n.parent().nonempty()).length };
  });
  expect(layout.outside).toEqual([]);
  expect(layout.overlap).toBe(0);
  expect(layout.inParents).toBeGreaterThan(10);
  // the zoom levels still fold the graph
  await designAt(page, "context");
  expect((await nodeIds(page, "__kodehubCy", ".symbol:visible")).length).toBe(0);
  await designAt(page, "symbol");
  expect((await nodeIds(page, "__kodehubCy", ".symbol:visible")).length).toBeGreaterThan(5);

  // the time slider: a stop shows that release, Live comes back
  await expect(page.getByTestId("time-slider")).toBeVisible();
  await page.getByTestId("time-stop-0").click();
  await expect(page.getByTestId("history-banner")).toContainText("Viewing release 0.1.0");
  await page.getByTestId("time-live").click();
  await expect(page.getByTestId("history-banner")).toHaveCount(0);

  // the status bar: environment, agent backend, releases, terminal
  const bar = page.getByTestId("status-bar");
  await expect(bar.getByTestId("env-select")).toHaveValue("dev");
  await bar.getByTestId("env-select").selectOption("test");
  await expect(bar.getByTestId("env-select")).toHaveValue("test");
  // the backend is shown, not chosen, here: one place sets it (the project node of the
  // Configuration graph), and the bar uses the same names
  await expect(bar.getByTestId("backend-select")).toHaveCount(0);
  await expect(bar.getByTestId("backend-effective")).toHaveAttribute("data-backend", "recorded");
  await expect(bar.getByTestId("backend-effective")).toHaveText("Recorded (demo and tests)");
  await expect(bar.getByTestId("open-releases")).toBeVisible();
  // the terminal opens from the bar and runs a command
  await bar.getByTestId("toggle-terminal").click();
  await expect(page.getByTestId("terminal")).toBeVisible();
  await page.locator(".xterm").click();
  await page.waitForTimeout(800);
  await page.keyboard.type("echo s3-$((20+3))\n");
  await expect(page.locator(".xterm-rows")).toContainText("s3-23", { timeout: 15_000 });
  await bar.getByTestId("toggle-terminal").click();
  await expect(page.getByTestId("terminal")).toHaveCount(0);

  // --- C3.5: a person defines contexts and containers; they are placed at once
  const d = await newProject(request, "C35", { contexts: ["Web System"] });
  await page.evaluate((p) => localStorage.setItem("kodehub.project", p), d.project);
  await page.addInitScript((p) => localStorage.setItem("kodehub.project", p), d.project);
  await page.reload();
  await expect(page.getByTestId("topnav")).toBeVisible();
  await designAt(page, "context");
  const menu = page.getByTestId("design-menu");
  await rightClickBackground(page);
  await menu.getByTestId("menu-add_context").click();
  await page.getByTestId("design-name").fill("Payments");
  await page.getByTestId("design-submit").click();
  const dmap = (): Promise<Json> => get(request, d, "/api/map");
  await expect.poll(async () => (await dmap()).nodes.filter((n: Json) => n.level === "context").length, { timeout: 20_000 }).toBe(2);
  await expect.poll(async () => (await nodeIds(page, "__kodehubCy", ".context")).length).toBe(2);
  await settled(page, "__kodehubCy");
  await clickNode(page, "__kodehubCy", ".payments", "right");
  await menu.getByTestId("menu-add_child").click();
  await page.getByTestId("design-name").fill("Ledger");
  await page.getByTestId("design-submit").click();
  await expect.poll(async () => (await dmap()).nodes.filter((n: Json) => n.level === "container").map((n: Json) => n.label), { timeout: 20_000 }).toEqual(["Ledger"]);
  const placed = (await dmap()).nodes.filter((n: Json) => ["context", "container"].includes(n.level));
  const payments = placed.find((n: Json) => n.label === "Payments");
  const ledger = placed.find((n: Json) => n.label === "Ledger");
  expect(ledger.parent).toBe(payments.id);
  for (const n of [payments, ledger]) { expect(n.ghost ?? false, n.label).toBe(false); expect(n.planned ?? false, `${n.label} waits for no approval`).toBe(false); expect(n.lifecycle).toBe("planned"); }
  expect(await get(request, d, "/api/approvals"), "nothing a person placed waits for approval").toEqual([]);
  // defining the design started no agent
  expect(await get(request, d, "/api/work-items")).toEqual([]);

  // the build: one planner per context a person defined, each working below its context
  await page.getByTestId("start-build").click();
  await expect(page.getByTestId("start-build-bar")).toHaveCount(0);
  const work: Json[] = await get(request, d, "/api/work-items");
  const planners = work.filter((w) => w.agent_type === "planning");
  const contexts = placed.filter((n: Json) => n.level === "context").map((n: Json) => n.id).sort();
  expect(planners.map((w) => w.target).sort()).toEqual(contexts);
  // what the person defined is still exactly what is there: agents add below, never beside
  const after = (await dmap()).nodes.filter((n: Json) => n.level === "context" && !n.ghost).map((n: Json) => n.id).sort();
  expect(after).toEqual(contexts);
  expect((await dmap()).nodes.find((n: Json) => n.id === ledger.id).parent).toBe(payments.id);
});

// ------------------------------------------------------------------------------------- gaps
// What the review of the build found missing in the UI (docs/decisions.md D-133 to D-141).

/** Two boxes do not cover each other. */
const apart = (a: { x: number; y: number; width: number; height: number }, n: Rect) =>
  a.x >= n.x2 - 1 || a.x + a.width <= n.x1 + 1 || a.y >= n.y2 - 1 || a.y + a.height <= n.y1 + 1;

/** A box has stopped moving (overlays are placed in a layout effect). */
async function still(l: Locator) {
  await expect(l).toBeVisible();
  let prev = "";
  await expect.poll(async () => { const b = JSON.stringify(await l.boundingBox()); const same = b === prev; prev = b; return same; }, { intervals: [100] }).toBe(true);
  return (await l.boundingBox())!;
}

test("C6.8 with many releases every release node and the project node keep their documentation button", async ({ page, request }) => {
  const c = await newProject(request, "DocButtons", { contexts: ["Web System"] });
  for (let i = 0; i < 11; i++) {
    const r = await request.post("/api/releases", { headers: c.headers, data: {} });
    expect(r.ok(), await r.text()).toBeTruthy();
  }
  const labels: string[] = ((await get(request, c, "/api/releases")) as Json[]).map((r) => r.label);
  expect(labels.length).toBeGreaterThanOrEqual(12);
  await openApp(page, c);
  await openConfiguration(page);
  await expect.poll(async () => (await nodeIds(page, "__kodehubConfigCy", ".k-release")).length).toBe(labels.length);
  await settled(page, "__kodehubConfigCy");
  // one button per release and one for the project, whatever size the nodes are drawn at
  await expect(page.getByTestId("cfg-doc-project")).toHaveCount(1);
  for (const label of labels) await expect(page.getByTestId(`cfg-doc-${label}`), `release ${label}`).toHaveCount(1);
  await expect(page.locator(".cfg-doc-layer .nb")).toHaveCount(labels.length + 1);
  // and each sits on its own node: reading a document is one click from the graph
  for (const label of [labels[0], labels[labels.length - 1]]) {
    const id = ((await get(request, c, "/api/releases")) as Json[]).find((r) => r.label === label)._id as string;
    const node = await nodeRect(page, "__kodehubConfigCy", id);
    const b = (await page.getByTestId(`cfg-doc-${label}`).boundingBox())!;
    // the button ends at the node's top right corner, centred on its top edge
    expect(Math.abs(b.x + b.width - (node.x2 - 4)), `the button of ${label} is at its node's corner`).toBeLessThanOrEqual(3);
    expect(Math.abs(b.y + b.height / 2 - (node.y1 + 2))).toBeLessThanOrEqual(3);
  }
  await page.getByTestId(`cfg-doc-${labels[labels.length - 1]}`).click();
  await expect(page.getByTestId("cfg-overlay-doc").getByTestId("doc-html").locator("h1")).toContainText(labels[labels.length - 1]);
  await page.keyboard.press("Escape");
  await page.getByTestId("cfg-doc-project").click();
  await expect(page.getByTestId("cfg-overlay-doc")).toBeVisible();
});

test("N-5 a colour and build targets are set on a node and inherited by what it contains", async ({ page, request }) => {
  const c = await newProject(request, "Inherit", {}, true);
  const map = (): Promise<Json> => get(request, c, "/api/map");
  const m = await map();
  const container = m.nodes.find((n: Json) => n.level === "container" && !n.ghost);
  const components = m.nodes.filter((n: Json) => n.level === "component" && n.parent === container.id && !n.ghost);
  expect(components.length).toBeGreaterThan(0);
  const inside = components[0].id as string;
  const other = m.nodes.find((n: Json) => n.level === "container" && !n.ghost && n.id !== container.id);
  const drawn = (id: string) => page.evaluate((id) => {
    const n = (window as Json).__kodehubCy.getElementById(id);
    return { color: n.data("color") ?? null, background: n.style("background-color") as string };
  }, id);
  await openApp(page, c);
  await designAt(page, "component");
  expect((await drawn(container.id)).color, "no colour is drawn until one is set").toBeNull();
  const plain = (await drawn(inside)).background;

  // the spec's example: a blue container makes its components blue
  await clickNode(page, "__kodehubCy", container.id);
  const overlay = page.getByTestId("design-node-overlay");
  await expect(overlay.getByTestId("node-color-source")).toHaveText("not set anywhere");
  await expect(overlay.getByTestId("node-color-clear")).toBeDisabled();
  await overlay.getByTestId("node-color-input").fill("#0000ff");
  await overlay.getByTestId("node-color-set").click();
  await expect(overlay.getByTestId("node-color-source")).toHaveText("#0000ff · set on this node");
  await expect(overlay.getByTestId("node-color-swatch")).toHaveAttribute("data-color", "#0000ff");
  await expect.poll(async () => (await drawn(container.id)).color).toBe("#0000ff");
  await expect.poll(async () => (await drawn(inside)).color, "the component inherits it").toBe("#0000ff");
  await expect.poll(async () => (await drawn(inside)).background, "drawn in that colour once the change has faded in").toBe("rgb(0,0,255)");
  expect((await drawn(inside)).background).not.toBe(plain);
  if (other) expect((await drawn(other.id)).color, "a container beside it is untouched").toBeNull();
  // an ordinary read of the component says so too, with where the value comes from
  const read: Json = await get(request, c, `/api/node?id=${encodeURIComponent(inside)}`);
  expect(read.color, "only the container itself was written").toBeUndefined();
  expect(read.inherited.color).toMatchObject({ value: "#0000ff", inherited: true, source: container.id, via: "contains" });
  const onMap = (await map()).nodes.find((n: Json) => n.id === inside);
  expect(onMap).toMatchObject({ color: "#0000ff", color_inherited: true, color_source: container.id });

  // build targets, declared on the container in the same overlay
  await expect(overlay.getByTestId("node-build-targets-source")).toHaveText("none declared");
  await overlay.getByTestId("node-build-target-linux").check();
  await overlay.getByTestId("node-build-target-macos").check();
  await overlay.getByTestId("node-build-targets-save").click();
  await expect(overlay.getByTestId("node-build-targets-source")).toHaveText("linux, macos · set on this node");
  expect((await get(request, c, `/api/build-targets?node=${encodeURIComponent(container.id)}`)).build_targets).toEqual(["linux", "macos"]);
  await page.keyboard.press("Escape");
  await expect(overlay).toHaveCount(0);

  // the component shows what it inherits and from where, and can take a colour of its own
  let compiled: string | null = null;
  for (const comp of components) {
    const t: Json = await get(request, c, `/api/build-targets?node=${encodeURIComponent(comp.id)}`);
    if (t.inherited) { compiled = comp.id; expect(t.build_targets).toEqual(["linux", "macos"]); expect(t.source).toBe(container.id); break; }
    expect(t.source, `${comp.id} is compiled or interpreted`).toBe("interpreted");
  }
  await settled(page, "__kodehubCy");
  await clickNode(page, "__kodehubCy", compiled ?? inside);
  await expect(overlay.getByTestId("node-color-source")).toHaveText(`#0000ff · inherited from the container ${container.key.split(".").pop()}`);
  if (compiled) await expect(overlay.getByTestId("node-build-targets-source")).toHaveText(`linux, macos · inherited from the container ${container.key.split(".").pop()}`);
  else await expect(overlay.getByTestId("node-build-targets-source")).toHaveText("interpreted code: nothing to build");
  await overlay.getByTestId("node-color-input").fill("#ff0000");
  await overlay.getByTestId("node-color-set").click();
  await expect(overlay.getByTestId("node-color-source")).toHaveText("#ff0000 · set on this node");
  await expect.poll(async () => (await drawn(compiled ?? inside)).color).toBe("#ff0000");
  // clearing it restores inheritance
  await overlay.getByTestId("node-color-clear").click();
  await expect(overlay.getByTestId("node-color-source")).toContainText("#0000ff · inherited from the container");
  await expect.poll(async () => (await drawn(compiled ?? inside)).color).toBe("#0000ff");
  await page.keyboard.press("Escape");

  // clearing the container's colour and targets takes them off everything beneath it
  await settled(page, "__kodehubCy");
  await clickNode(page, "__kodehubCy", container.id);
  await overlay.getByTestId("node-color-clear").click();
  await expect(overlay.getByTestId("node-color-source")).toHaveText("not set anywhere");
  await expect.poll(async () => (await drawn(inside)).color).toBeNull();
  await overlay.getByTestId("node-build-targets-clear").click();
  await expect(overlay.getByTestId("node-build-targets-source")).toHaveText("none declared");
  expect((await get(request, c, `/api/build-targets?node=${encodeURIComponent(container.id)}`)).build_targets).toEqual([]);
});

test("N-16 the ontology view shows nested hubs, and the admin manages hubs, defaults and members there", async ({ page, request }) => {
  const c = await newProject(request, "Hubs", { contexts: ["Web System"] });
  const tag = Date.now().toString(36);
  const [sales, emea] = [`Sales ${tag}`, `EMEA ${tag}`];
  const hubs = async (): Promise<Json[]> => (await get(request, c, "/api/hubs")).hubs;
  const byName = async (name: string) => (await hubs()).find((h) => h.name === name);
  const zone = async (): Promise<Json> => get(request, c, `/api/global/inherited?id=${encodeURIComponent("users/demo")}`);
  await openApp(page, c);
  await openConfiguration(page);
  await page.getByTestId("open-ontology").click();
  const view = page.getByTestId("ontology-view");

  // a child hub of users, and a child of that one: both are drawn, each under its parent
  await view.getByTestId("onto-hub-open-users").click();
  const detail = view.getByTestId("onto-hub-detail");
  await expect(detail.getByTestId("onto-hub-detail-key")).toHaveText("users");
  await detail.getByTestId("hub-new-name").fill(sales);
  await detail.getByTestId("hub-new-add").click();
  await expect.poll(async () => (await byName(sales))?._key).toBeTruthy();
  const salesKey: string = (await byName(sales))._key;
  const salesChip = view.getByTestId(`onto-childhub-${salesKey}`);
  await expect(salesChip).toContainText(sales);
  await expect(salesChip).toHaveAttribute("data-parent", "users");
  await salesChip.click();
  await expect(detail.getByTestId("onto-hub-detail-key")).toHaveText(salesKey);
  await expect(detail).toContainText("child of users");
  await detail.getByTestId("hub-new-name").fill(emea);
  await detail.getByTestId("hub-new-add").click();
  await expect.poll(async () => (await byName(emea))?._key).toBeTruthy();
  const emeaKey: string = (await byName(emea))._key;
  expect((await byName(emea)).parent).toBe(`hubs/${salesKey}`);
  const emeaChip = view.getByTestId(`onto-childhub-${emeaKey}`);
  await expect(emeaChip, "a hub nested two levels down is drawn").toContainText(emea);
  await expect(emeaChip).toHaveAttribute("data-parent", salesKey);
  await expect(emeaChip).toContainText("0 members");

  // a default on the middle hub; a member moved into the hub below it inherits it
  await detail.getByTestId("hub-defaults-time_zone").fill("Europe/Paris");
  await detail.getByTestId("hub-defaults-save").click();
  await expect.poll(async () => (await byName(sales)).defaults?.time_zone).toBe("Europe/Paris");
  await view.getByTestId("onto-hub-open-users").click();
  await expect(detail.getByTestId("onto-hub-detail-key")).toHaveText("users");
  await detail.getByTestId("hub-move-users/demo").selectOption(emeaKey);
  await expect(emeaChip).toContainText("1 member");
  await expect(detail.getByTestId("hub-member-users/demo")).toHaveCount(0);
  expect((await zone()).properties.time_zone).toMatchObject({ value: "Europe/Paris", inherited: true, via: "hub", source: `hubs/${salesKey}` });
  await emeaChip.click();
  await expect(detail.getByTestId("hub-member-users/demo")).toBeVisible();
  // a value the type does not accept is refused, and said
  await expect(detail.getByTestId("hub-defaults-color"), "a user has no colour to inherit").toHaveCount(0);
  await detail.getByTestId("hub-defaults-time_zone").fill("42");
  await detail.getByTestId("hub-defaults-save").click();
  await expect(detail.getByTestId("hub-defaults-error")).toContainText("time_zone");
  expect((await byName(emea)).defaults?.time_zone ?? null).toBeNull();
  // the work queue is never listed
  await view.getByTestId("onto-hub-open-work_queue").click();
  await expect(detail.getByTestId("hub-members-note")).toContainText("never listed");
  await expect(detail.getByTestId("hub-new-add")).toHaveCount(0);

  // the cluster holds the last default
  await view.getByTestId("onto-cluster").click();
  const cluster = view.getByTestId("onto-cluster-detail");
  await expect(cluster.getByTestId("cluster-defaults-time_zone")).toBeVisible();
  await expect(cluster.getByTestId("cluster-defaults-rate_limit")).toBeVisible();
  await view.getByTestId("ontology-close").click();

  // the time zone is used: the user's exact times are shown in it, from where it is inherited
  await page.reload();
  await expect(page.getByTestId("topnav")).toBeVisible();
  await page.getByTestId("me").click();
  await page.getByTestId("menu-settings").click();
  const account = page.getByTestId("account-pop");
  await expect(account.getByTestId("me-time-zone-now")).toContainText("Europe/Paris");
  await expect(account.getByTestId("me-time-zone-now")).toContainText(`inherited from the hub ${salesKey}`);
  await expect(account.getByTestId("me-time-zone-clear")).toBeDisabled();
  await account.getByTestId("me-time-zone").fill("Mars/Olympus");
  await expect(account.getByTestId("me-time-zone-save")).toBeDisabled();
  await account.getByTestId("me-time-zone").fill("Asia/Tokyo");
  await account.getByTestId("me-time-zone-save").click();
  await expect(account.getByTestId("me-time-zone-now")).toContainText("Asia/Tokyo (set on your account)");
  expect((await zone()).properties.time_zone).toMatchObject({ value: "Asia/Tokyo", inherited: false });
  await page.keyboard.press("Escape");
  await openConfiguration(page);
  const release: Json = ((await get(request, c, "/api/releases")) as Json[])[0];
  await openConfigNode(page, release._id);
  const when = page.getByTestId("release-when");
  const expected = await page.evaluate((iso) => {
    const p = new Intl.DateTimeFormat("en-GB", { timeZone: "Asia/Tokyo", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).formatToParts(new Date(iso));
    const g = (t: string) => p.find((x) => x.type === t)!.value;
    return `${g("year")}-${g("month")}-${g("day")} ${g("hour")}:${g("minute")} Asia/Tokyo`;
  }, release.frozen_at ?? release.created_at);
  await expect(when).toHaveAttribute("title", expected);
  await page.keyboard.press("Escape");

  // put things back: the user's own zone cleared, the user in the top hub, no default left
  await page.getByTestId("me").click();
  await page.getByTestId("menu-settings").click();
  await account.getByTestId("me-time-zone-clear").click();
  await expect(account.getByTestId("me-time-zone-now")).toContainText("Europe/Paris");
  for (const [method, url, data] of [
    ["put", "/api/hubs/users/members", { member: "users/demo" }], ["patch", `/api/hubs/${salesKey}`, { defaults: {} }],
  ] as const) {
    const r = await request[method](url, { headers: c.headers, data });
    expect(r.ok(), await r.text()).toBeTruthy();
  }
  expect((await zone()).properties.time_zone.value ?? null).toBeNull();
});

test("C3.2 C6.9 a requirement opens in an overlay next to its node, never a side panel, and Escape closes it", async ({ page, request }) => {
  const c = await newProject(request, "ReqOverlay", { contexts: ["Web System", "Payments", "Catalog", "Shipping"], philosophy: "Checkout never loses an order." });
  const map: Json = await get(request, c, "/api/map");
  const ctx = map.nodes.find((n: Json) => n.level === "context" && n.id.endsWith(".payments")).id as string;
  const made = await request.post("/api/requirements", { headers: c.headers, data: { title: "Orders are never lost", statement: "A confirmed order survives the loss of a machine.", kind: "business", applies_to: [ctx] } });
  expect(made.ok(), await made.text()).toBeTruthy();
  await openApp(page, c);
  await designAt(page, "context");
  const node = await nodeRect(page, "__kodehubCy", ctx);
  const editor = page.getByTestId("requirement-editor");
  const nav = (await page.getByTestId("topnav").boundingBox())!;

  /** The editor is a card beside the node: not at the left edge, not full height, not over the top bar. */
  const isOverlay = async (what: string) => {
    const b = await still(editor);
    expect(await editor.evaluate((e) => getComputedStyle(e).position)).toBe("fixed");
    expect(b.height, `${what}: not a full-height panel`).toBeLessThan(VIEW.height - 200);
    expect(b.y, `${what}: the top bar stays free`).toBeGreaterThanOrEqual(nav.y + nav.height - 1);
    expect(b.x + b.width).toBeLessThanOrEqual(VIEW.width);
    expect(b.y + b.height, `${what}: all of it, with its buttons, is inside the window`).toBeLessThanOrEqual(VIEW.height);
    expect(b.x >= node.x2 - 1 || b.x + b.width <= node.x1 + 1, `${what}: editor x ${Math.round(b.x)}..${Math.round(b.x + b.width)} is beside node x ${Math.round(node.x1)}..${Math.round(node.x2)}`).toBe(true);
    await expect(editor).toHaveAttribute("data-anchored", "node");
    // the side-panel form it replaced is gone
    await expect(page.locator(".drawer, .drawer-backdrop, aside, .sidebar, .side-panel")).toHaveCount(0);
  };

  // from the node's requirements overlay
  await page.getByTestId("badge-reqs-contexts/payments").click();
  const reqs = page.getByTestId("overlay-requirements");
  await reqs.getByTestId("cascade").getByRole("button", { name: /Orders are never lost/ }).click();
  await isOverlay("opened from the requirements overlay");
  await expect(editor.getByTestId("req-title")).toHaveValue("Orders are never lost");
  // Escape closes the editor, and only the editor
  await page.keyboard.press("Escape");
  await expect(editor).toHaveCount(0);
  await expect(reqs).toBeVisible();
  // it is still an editor: a change is saved from it
  await reqs.getByTestId("cascade").getByRole("button", { name: /Orders are never lost/ }).click();
  await editor.getByTestId("req-statement").fill("A confirmed order survives the loss of any one machine.");
  await editor.getByTestId("req-save").click();
  await expect(editor).toHaveCount(0);
  await expect.poll(async () => ((await get(request, c, "/api/requirements")).requirements as Json[]).find((r) => r.title === "Orders are never lost")?.statement)
    .toBe("A confirmed order survives the loss of any one machine.");
  await page.keyboard.press("Escape");
  await expect(reqs).toHaveCount(0);

  // from the right-click menu: the form sits beside the node (it does not cover it), and
  // "Save and add detail" opens the editor in the same place
  await settled(page, "__kodehubCy");
  await clickNode(page, "__kodehubCy", ctx, "right");
  await page.getByTestId("design-menu").getByTestId("menu-add_requirement").click();
  const form = page.getByTestId("form-add_requirement");
  await expectBeside(form, node, "the add-requirement form");
  expect(apart(await still(form), node), "the form does not cover the node").toBe(true);
  await form.getByTestId("req-title").fill("Refunds within a day");
  await form.getByTestId("req-statement").fill("A refund reaches the customer within 24 hours.");
  await form.getByRole("button", { name: "Save and add detail" }).click();
  await isOverlay("opened by Save and add detail");
  await expect(editor.getByTestId("req-title")).toHaveValue("Refunds within a day");
  await editor.getByRole("button", { name: "Close" }).click();
  await expect(editor).toHaveCount(0);

  // the other forms of the menu are placed the same way
  await clickNode(page, "__kodehubCy", ctx, "right");
  await page.getByTestId("design-menu").getByTestId("menu-add_use_case").click();
  await expectBeside(page.getByTestId("form-add_use_case"), node, "the add-use-case form");
  await page.getByTestId("form-add_use_case").getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByTestId("form-add_use_case")).toHaveCount(0);

  // the philosophy opens beside the requirements, on the side away from the node
  await page.getByTestId("badge-reqs-contexts/payments").click();
  await reqs.getByTestId("philosophy-link").click();
  const popup = page.getByTestId("philosophy-popup");
  const [pb, rb] = [await still(popup), await still(reqs)];
  expect(apart(pb, node), `the philosophy (x ${Math.round(pb.x)}..${Math.round(pb.x + pb.width)}, y ${Math.round(pb.y)}..${Math.round(pb.y + pb.height)}) does not cover the node`).toBe(true);
  expect(apart(pb, { x1: rb.x, y1: rb.y, x2: rb.x + rb.width, y2: rb.y + rb.height }), "nor the requirements").toBe(true);
  await page.keyboard.press("Escape");
});

test("the requirements overlay names the level a requirement is inherited from", async ({ page, request }) => {
  const c = await newProject(request, "ReqLevels", {}, true);
  const map: Json = await get(request, c, "/api/map");
  const context = map.nodes.find((n: Json) => n.level === "context" && !n.ghost);
  const container = map.nodes.find((n: Json) => n.level === "container" && n.parent === context.id && !n.ghost);
  const made = await request.post("/api/requirements", { headers: c.headers, data: { title: "Every sign-in is logged", statement: "Each sign-in attempt is written to the audit log.", kind: "technical", applies_to: [context.id] } });
  expect(made.ok(), await made.text()).toBeTruthy();
  await openApp(page, c);
  await designAt(page, "container");
  await page.getByTestId(`badge-reqs-containers/${container.key.split(".").pop()}`).click();
  const level = page.getByTestId("overlay-requirements").locator(`[data-level="${context.id}"] .cascade-label`);
  await expect(level).toHaveText(new RegExp(`^Inherited from the context ${context.label}$`, "i"));
  await expect(page.getByTestId("overlay-requirements").locator(".cascade-label", { hasText: "/" }), "no raw node id").toHaveCount(0);
});

test("C1.5 every control of the Git sync, Credentials and Object store nodes has its own help", async ({ page, request }) => {
  const c = await newProject(request, "HelpEach", { contexts: ["Web System"] });
  await openApp(page, c);
  await openConfiguration(page);
  const reads = async (overlay: Locator, testid: string, expected: RegExp) => {
    await overlay.getByTestId(testid).hover();
    const text = (await page.getByTestId(`${testid}-text`).innerText()).trim();
    expect(text.length, `${testid}: "${text}"`).toBeGreaterThan(120);
    expect(text, testid).toMatch(expected);
    await page.mouse.move(1, 1);
  };
  const idOf = async (kind: string) => (await nodeIds(page, "__kodehubConfigCy", `.k-${kind}`))[0];

  const git = await openConfigNode(page, await idOf("git"));
  await reads(git, "help-git_sync_granularity", /Default: every release/);
  await reads(git, "help-git_sync_remote", /Default: empty/);
  await reads(git, "help-git_sync_branch", /Default: main/);
  await git.getByTestId("input-git_sync_granularity").selectOption("timer");
  await expect(git.getByTestId("setting-git_sync_timer_minutes")).toBeVisible();
  await reads(git, "help-git_sync_timer_minutes", /Default: 15/);
  // one help icon for each control, besides the node's own
  expect(await git.locator(".help-i").count()).toBeGreaterThanOrEqual(await git.locator("input:visible, select:visible").count() + 1);

  const cred = await openConfigNode(page, await idOf("credentials"));
  await reads(cred, "help-credential-kind", /Default: API key/);
  await reads(cred, "help-credential-scope", /Default: this project/);
  await reads(cred, "help-credential-secret", /encrypted/);
  expect(await cred.locator(".help-i").count()).toBeGreaterThanOrEqual(await cred.locator("input:visible, select:visible").count() + 1);

  const store = await openConfigNode(page, await idOf("storage"));
  await reads(store, "help-object-store-select", /Default: this hub's own disk/);
  await store.getByTestId("object-store-select").selectOption("s3");
  await expect(store.getByTestId("object-store-s3")).toBeVisible();
  await reads(store, "help-object-store-url", /No default/);
  await reads(store, "help-object-store-bucket", /No default/);
  await reads(store, "help-object-store-region", /Default when left empty: us-east-1/);
  await reads(store, "help-object-store-keys", /encrypted/);
});

test("C1.3 the status bar shows the backend the project's agents follow, with the same name and an explanation", async ({ page, request }) => {
  const c = await newProject(request, "Backend", { contexts: ["Web System"] });
  await openApp(page, c);
  const bar = page.getByTestId("status-bar");
  const shown = bar.getByTestId("backend-effective");
  // nothing set on the project: the installation's default (the e2e hub runs recorded)
  await expect(shown).toHaveAttribute("data-backend", "recorded");
  await expect(bar.getByTestId("backend-select"), "one place sets it").toHaveCount(0);
  await bar.getByTestId("help-backend-status").hover();
  const help = page.getByTestId("help-backend-status-text");
  await expect(help).toContainText("Recorded calls no model at all");
  await expect(help).toContainText("the installation's default");
  await page.keyboard.press("Escape");
  // the project's own setting wins, and the bar follows it
  const put = await request.put(`/api/scopes/project:${c.project}/settings/agent_backend`, { headers: c.headers, data: { value: "claude_code" } });
  expect(put.ok(), await put.text()).toBeTruthy();
  await expect(shown).toHaveAttribute("data-backend", "claude_code", { timeout: 15_000 });
  const label = PROJECT_SETTINGS.find((d) => d.key === "agent_backend")!.options!.find((o) => o.value === "claude_code")!.label;
  await expect(shown).toHaveText(label);
  // the same value, under the same name, on the project node it is changed on
  await shown.click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  const proj = await openConfigNode(page, "project");
  await expect(proj.getByTestId("setting-agent_backend")).toContainText(label);
});

test("H-17 a release takes a pre-release suffix and build metadata in the UI, and an open release is relabelled", async ({ page, request }) => {
  const c = await newProject(request, "Suffix", { contexts: ["Web System"] });
  const labels = async () => ((await get(request, c, "/api/releases")) as Json[]).map((r) => r.label).sort();
  await openApp(page, c);
  await openConfiguration(page);
  const all = await openConfigNode(page, "releases");
  await all.getByTestId("release-major").fill("1");
  await all.getByTestId("release-minor").fill("2");
  await all.getByTestId("release-patch").fill("3");
  await all.getByTestId("release-prerelease").fill("beta 1");
  await expect(all.getByTestId("release-suffix-error")).toBeVisible();
  await expect(all.getByTestId("cut-release")).toBeDisabled();
  await all.getByTestId("release-prerelease").fill("beta.1");
  await all.getByTestId("release-build").fill("win64");
  await expect(all.getByTestId("release-suffix-error")).toHaveCount(0);
  await expect(all.getByTestId("next-release-label")).toHaveText("1.2.3-beta.1+win64");
  await all.getByTestId("cut-release").click();
  await expect(page.locator(".toast", { hasText: "Opened release 1.2.3-beta.1+win64" })).toBeVisible();
  await expect.poll(labels).toContain("1.2.3-beta.1+win64");
  const made: Json = ((await get(request, c, "/api/releases")) as Json[]).find((r) => r.label === "1.2.3-beta.1+win64");
  expect(made).toMatchObject({ major: 1, minor: 2, patch: 3, prerelease: "beta.1", build_metadata: "win64" });
  await page.keyboard.press("Escape");

  // relabel the open release with the short form: 1.2.3a is the pre-release `a`
  await expect.poll(async () => (await nodeIds(page, "__kodehubConfigCy")).includes(made._id)).toBe(true);
  await settled(page, "__kodehubConfigCy");
  const one = await openConfigNode(page, made._id);
  await one.getByTestId("relabel-1.2.3-beta.1+win64").click();
  await expect(one.getByTestId("relabel-input")).toHaveValue("1.2.3-beta.1+win64");
  await one.getByTestId("relabel-input").fill("1.2.3a");
  await one.getByTestId("relabel-save").click();
  await expect(page.locator(".toast", { hasText: "is now 1.2.3-a" })).toBeVisible();
  await expect.poll(labels).toContain("1.2.3-a");
  const after: Json = ((await get(request, c, "/api/releases")) as Json[]).find((r) => r._id === made._id);
  expect(after).toMatchObject({ label: "1.2.3-a", prerelease: "a" });
  expect(after.build_metadata ?? null, "a suffix the new label leaves out is removed").toBeNull();
  // a label that is no label is refused, and said
  await expect(one.getByTestId("relabel-form")).toHaveCount(0);
  await page.getByTestId("relabel-1.2.3-a").click();
  await page.getByTestId("relabel-input").fill("one.two");
  await page.getByTestId("relabel-save").click();
  await expect(page.locator(".toast.error, .toast", { hasText: /label|version|major/i }).first()).toBeVisible();
  expect(await labels()).toContain("1.2.3-a");
});

test("DOC-11 an image added to a document is kept in object storage and shown to the signed-in reader", async ({ page, request }) => {
  const c = await newProject(request, "DocImage", {}, true);
  const map: Json = await get(request, c, "/api/map");
  const container = map.nodes.find((n: Json) => n.level === "container" && !n.ghost);
  const short = container.key.split(".").pop() as string;
  await openApp(page, c);
  await designAt(page, "container");
  await page.getByTestId(`badge-doc-containers/${short}`).click();
  const overlay = page.getByTestId("overlay-doc");
  await overlay.getByTestId("doc-edit").click();
  await overlay.getByTestId("doc-editor-text").fill("# The service\n\nHow a sign-in travels.");
  // a 1×1 PNG
  const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==", "base64");
  await overlay.getByTestId("doc-image-file").setInputFiles({ name: "sign-in flow.png", mimeType: "image/png", buffer: png });
  await expect(overlay.getByTestId("doc-editor-text")).toHaveValue(/!\[sign-in flow\]\(object:[0-9a-f]{64}\.png\)/);
  const ref = (await overlay.getByTestId("doc-editor-text").inputValue()).match(/object:([0-9a-f]{64}\.png)/)![1];
  await overlay.getByTestId("doc-save").click();
  // the document holds the reference, not the picture
  await expect(overlay.getByTestId("doc-html")).toContainText("How a sign-in travels.");
  const doc: Json = await get(request, c, `/api/documents?node=${encodeURIComponent(container.id)}`);
  const revisions: Json[] = await get(request, c, `/api/documents/revisions?node=${encodeURIComponent(container.id)}`);
  expect(revisions.find((r) => r.current).body).toContain(`](object:${ref})`);
  expect(doc.html).toContain(`src="/api/documents/images/${ref}"`);
  // the reader sees it: loaded with the session, from object storage
  const img = overlay.getByTestId("doc-html").locator("img");
  await expect(img).toHaveAttribute("data-object-image", ref);
  await expect(img).toHaveAttribute("data-loaded", "true");
  await expect(img).toHaveAttribute("alt", "sign-in flow");
  expect(await img.getAttribute("src")).toMatch(/^blob:/);
  await expect.poll(() => img.evaluate((e: HTMLImageElement) => e.naturalWidth)).toBe(1);
  // nobody reads it without signing in
  expect((await request.get(`/api/documents/images/${ref}`)).status()).toBe(401);
  const served = await request.get(`/api/documents/images/${ref}`, { headers: c.headers });
  expect(served.headers()["content-type"]).toBe("image/png");
  expect((await served.body()).equals(png)).toBe(true);
  // something that is not an image is refused in the editor
  await overlay.getByTestId("doc-edit").click();
  await overlay.getByTestId("doc-image-file").setInputFiles({ name: "x.png", mimeType: "image/png", buffer: Buffer.from("<svg onload=alert(1)>") });
  await expect(page.locator(".toast", { hasText: /not an image/ })).toBeVisible();
});

test("the new-project form calls the graph by its name", async ({ page, request }) => {
  const token = await sessionToken(request);
  await page.addInitScript((t) => { localStorage.setItem("kodehub.session", t); }, token);
  await page.goto("/");
  await expect(page.getByTestId("topnav")).toBeVisible();
  await page.getByTestId("project-switch").selectOption("__all");
  await page.getByTestId("new-project").click();
  const hint = page.locator(".form-field", { hasText: "Starting contexts" });
  await expect(hint).toContainText("the top level of the Design graph");
  await expect(hint).not.toContainText("the map");
});

test("F-3 the compute level of an agent type is chosen on its node", async ({ page, request }) => {
  const c = await newProject(request, "Compute", { contexts: ["Web System"] });
  const stored = async () => (await get(request, c, `/api/scopes/project:${c.project}/settings`)).stored?.agent_compute ?? null;
  await openApp(page, c);
  await openConfiguration(page);
  const coding = await openConfigNode(page, "agent:coding");
  const select = coding.getByTestId("agent-compute-select");
  await expect(select).toHaveValue("");
  await coding.getByTestId("help-agent-compute").hover();
  await expect(page.getByTestId("help-agent-compute-text")).toContainText("Default: the small default every job gets");
  await expect(page.getByTestId("help-agent-compute-text")).toContainText("Large: cpu 2, memory 4Gi");
  await coding.getByTestId("help-agent-compute").hover();
  await select.selectOption("large");
  await expect.poll(stored).toEqual({ coding: "large" });
  await expect(select).toHaveValue("large");
  // another type keeps its own; exact amounts set elsewhere are shown, not lost
  const put = await request.put(`/api/scopes/project:${c.project}/settings/agent_compute`, { headers: c.headers, data: { value: { coding: "large", review: { cpu: "3", memory: "6Gi" } } } });
  expect(put.ok(), await put.text()).toBeTruthy();
  await page.reload();
  await expect(page.getByTestId("topnav")).toBeVisible();
  await openConfiguration(page);
  const review = await openConfigNode(page, "agent:review");
  await expect(review.getByTestId("agent-compute-select")).toHaveValue("__exact");
  await expect(review.getByTestId("agent-compute-select").locator("option:checked")).toHaveText("Exact · 3 cpu · 6Gi");
  const again = await openConfigNode(page, "agent:coding");
  await again.getByTestId("agent-compute-select").selectOption("");
  await expect.poll(stored).toEqual({ review: { cpu: "3", memory: "6Gi" } });
  // a level that does not exist is refused by the hub
  const bad = await request.put(`/api/scopes/project:${c.project}/settings/agent_compute`, { headers: c.headers, data: { value: { coding: "enormous" } } });
  expect(bad.status()).toBe(400);
});

// ------------------------------------------------------------------------------ gaps, pass 2
// What the second review found (docs/decisions.md D-142 to D-150).

test("C3.1 C6.8 small nodes keep their badges and documentation button, drawn no smaller than legible", async ({ page, request }) => {
  const c = await newProject(request, "SmallNodes", {}, true);
  const map: Json = await get(request, c, "/api/map");
  const docs: Json = await get(request, c, "/api/documents/status");
  await openApp(page, c);
  await designAt(page, "symbol");
  const shown = (await nodeIds(page, "__kodehubCy")).filter((id) => map.nodes.some((n: Json) => n.id === id));
  expect(shown.length).toBeGreaterThan(10);
  const counts = async () => ({
    rows: await page.locator(".badge-layer .node-badges").count(),
    life: await page.locator('.badge-layer [data-testid^="badge-life-"]').count(),
    doc: await page.locator('.badge-layer [data-testid^="badge-doc-"]').count(),
    reqs: await page.locator('.badge-layer [data-testid^="badge-reqs-"]').count(),
  });
  await expect.poll(async () => (await counts()).rows).toBe(shown.length);
  const atFit = await counts();
  expect(atFit.life).toBe(shown.length);
  expect(atFit.doc).toBe(shown.filter((id) => docs[id]).length);
  expect(atFit.doc).toBeGreaterThan(0);
  expect(atFit.reqs).toBeGreaterThan(0);

  // at the fitted size no box's badges cover the badges of a node inside it: a box whose row
  // would is drawn with the row on its top edge
  const covered = await page.evaluate(() => {
    const rows = [...document.querySelectorAll<HTMLElement>(".badge-layer .node-badges")].map((e) => ({ id: e.dataset.testid!, r: e.getBoundingClientRect() }));
    const isBox = (id: string) => /^badges-(contexts|containers|components)\//.test(id);
    const out: string[] = [];
    for (const a of rows.filter((x) => isBox(x.id))) for (const b of rows.filter((x) => !isBox(x.id))) {
      if (a.r.width && b.r.width && a.r.left < b.r.right && b.r.left < a.r.right && a.r.top < b.r.bottom && b.r.top < a.r.bottom) out.push(`${a.id} covers ${b.id}`);
    }
    return out;
  });
  expect(covered).toEqual([]);
  expect(await page.locator('.badge-layer .node-badges[data-on-edge="true"]').count(), "a box with a node at its top carries its row on the edge").toBeGreaterThan(0);
  // so the badge of a box is hit by a real click, not one covered by a neighbour's
  await page.getByTestId("badge-tests-components/credential-verification").click();
  await expect(page.getByTestId("overlay-tests")).toBeVisible();
  await page.keyboard.press("Escape");

  // zoom far out: every node is small now, and none of them loses a badge
  const code = map.nodes.find((n: Json) => n.label === "hash_password").id as string;
  await page.evaluate((id) => {
    const cy = (window as Json).__kodehubCy;
    const n = cy.getElementById(id);
    cy.zoom({ level: 0.3, position: n.position() });
  }, code);
  await settled(page, "__kodehubCy");
  const small = await nodeRect(page, "__kodehubCy", code);
  expect(small.x2 - small.x1, "the node is drawn small").toBeLessThan(70);
  await expect.poll(counts).toEqual(atFit);
  // the badges shrink with the graph, but never below the legible size
  const row = page.getByTestId("badges-code/hash_password");
  await expect(row).toHaveAttribute("data-badge-scale", "0.550");
  await expect(row).toHaveClass(/compact|tiny/);
  const life = (await page.getByTestId("badge-life-code/hash_password").boundingBox())!;
  expect(life.height, "a badge on a small node is still big enough to read and hit").toBeGreaterThanOrEqual(7);
  const fontPx = await page.getByTestId("badge-life-code/hash_password").evaluate((e) => parseFloat(getComputedStyle(e).fontSize) * 0.55);
  expect(fontPx).toBeGreaterThanOrEqual(5);
  // and they stay on their node
  expect(Math.abs(life.x - small.x1)).toBeLessThanOrEqual(12);
  expect(life.y + life.height).toBeLessThanOrEqual(small.y1 + 3);
  expect(life.y).toBeGreaterThanOrEqual(small.y1 - 19);
  // the documentation button of a small node works: the document is one click away
  const documented = shown.find((id) => docs[id] && id.startsWith("components/") && id.endsWith(".password-hashing"))!;
  expect(documented, "the component password-hashing can have a document").toBeTruthy();
  const box = await nodeRect(page, "__kodehubCy", documented);
  expect(box.x2 - box.x1, "the component is drawn small too").toBeLessThan(150);
  const doc = page.getByTestId("badge-doc-components/password-hashing");
  await expect(doc).toHaveCount(1);
  await doc.evaluate((e) => (e as HTMLElement).click());
  await expect(page.getByTestId("overlay-doc")).toBeVisible();
  await page.keyboard.press("Escape");

  // zoomed in, the badges are at their full size and no bigger
  await page.evaluate((id) => {
    const cy = (window as Json).__kodehubCy;
    cy.zoom({ level: 1.6, position: cy.getElementById(id).position() });
    cy.center(cy.getElementById(id));
  }, code);
  await settled(page, "__kodehubCy");
  await expect(row).toHaveAttribute("data-badge-scale", "1.000");
  await expect(row).not.toHaveClass(/tiny/);
});

test("C3 the Start the build bar does not cover the graph", async ({ page, request }) => {
  const c = await newProject(request, "BarClear", { contexts: ["Web System", "Payments", "Catalog", "Shipping", "Accounts", "Search"] });
  await openApp(page, c);
  await designAt(page, "context");
  const bar = await still(page.getByTestId("start-build-bar"));
  const ids = await nodeIds(page, "__kodehubCy", ".k-context, [level = 'context']");
  const all = ids.length ? ids : await nodeIds(page, "__kodehubCy");
  expect(all.length).toBeGreaterThanOrEqual(6);
  for (const id of all) {
    const n = await nodeRect(page, "__kodehubCy", id);
    expect(apart(bar, n), `the bar covers ${id}: bar y ${Math.round(bar.y)}..${Math.round(bar.y + bar.height)}, node y ${Math.round(n.y1)}..${Math.round(n.y2)}`).toBe(true);
  }
  // the canvas itself ends above the bar, so a fit can never put a node under it
  const canvas = (await page.locator(".map-wrap .map-canvas").boundingBox())!;
  expect(canvas.y + canvas.height).toBeLessThanOrEqual(bar.y + 1);
});

test("C3.3 the path pill is cleared with × while the requirement's editor is open, and stays cleared", async ({ page, request }) => {
  const c = await newProject(request, "PillEditor", { contexts: ["Web System", "Payments"] });
  const map: Json = await get(request, c, "/api/map");
  const ctx = map.nodes.find((n: Json) => n.level === "context" && n.id.endsWith(".payments")).id as string;
  const made = await request.post("/api/requirements", { headers: c.headers, data: { title: "Orders are never lost", statement: "A confirmed order survives the loss of a machine.", kind: "business", applies_to: [ctx] } });
  expect(made.ok(), await made.text()).toBeTruthy();
  await openApp(page, c);
  await designAt(page, "context");
  const pill = page.getByTestId("path-pill");
  const editor = page.getByTestId("requirement-editor");
  const lit = () => page.evaluate(() => { const cy = (window as Json).__kodehubCy; return { hl: cy.nodes(".hl").length as number, dim: cy.nodes(".dim").length as number }; });
  const openIt = async () => {
    await page.getByTestId("badge-reqs-contexts/payments").click();
    await page.getByTestId("overlay-requirements").getByTestId("cascade").getByRole("button", { name: /Orders are never lost/ }).click();
    await expect(editor).toBeVisible();
  };
  await openIt();
  await expect(pill).toContainText("Path of Orders are never lost");
  await expect.poll(async () => (await lit()).hl).toBeGreaterThan(0);

  // × with the editor still open: the pill and the highlight go, and do not come back
  await pill.getByRole("button", { name: "Clear highlight" }).click();
  await expect(pill).toHaveCount(0);
  await expect.poll(lit).toEqual({ hl: 0, dim: 0 });
  // typing in the editor re-renders the app: still cleared
  await editor.getByTestId("req-statement").fill("A confirmed order survives the loss of any one machine.");
  await page.waitForTimeout(600);
  await expect(pill).toHaveCount(0);
  expect(await lit()).toEqual({ hl: 0, dim: 0 });
  await expect(editor).toBeVisible();
  await expect(editor.getByTestId("req-statement")).toHaveValue("A confirmed order survives the loss of any one machine.");

  // closing and opening the requirement again lights its path again
  await page.keyboard.press("Escape");
  await expect(editor).toHaveCount(0);
  await page.keyboard.press("Escape");
  await openIt();
  await expect(pill).toContainText("Path of Orders are never lost");
});

test("C1.6 C2.1 a new agent type's name is checked in the form before anything is sent", async ({ page, request }) => {
  const c = await newProject(request, "AgentName", { contexts: ["Web System"] });
  await openApp(page, c);
  await openConfiguration(page);
  const sent: string[] = [];
  const failed: string[] = [];
  page.on("request", (r) => { if (r.method() === "PUT" && r.url().includes("/api/agent-types/")) sent.push(decodeURIComponent(new URL(r.url()).pathname)); });
  page.on("response", (r) => { if (r.status() >= 500) failed.push(`${r.status()} ${r.url()}`); });
  await page.getByTestId("add-agent-type").click();
  const name = page.getByTestId("agent-type-name");
  const add = page.getByTestId("agent-type-add");
  const error = page.getByTestId("agent-type-error");
  await expect(add).toBeDisabled();
  for (const [bad, says] of [
    ["perf tuner", "Use letters, digits, - and _ only (no spaces)"],
    ["a.b", "Use letters, digits, - and _ only"],
    ["-x", "starting with a letter or digit"],
    ["x".repeat(41), "at most 40 characters"],
    ["coding", "There is already an agent type named coding"],
  ] as const) {
    await name.fill(bad);
    await expect(error, bad).toContainText(says);
    await expect(add, bad).toBeDisabled();
    await expect(name).toHaveAttribute("aria-invalid", "true");
    await name.press("Enter");
  }
  expect(sent, "nothing was sent for a refused name").toEqual([]);
  // a good name: no error, and the type is made
  await name.fill("perf-tuner");
  await expect(error).toHaveCount(0);
  await expect(add).toBeEnabled();
  await add.click();
  await expect.poll(async () => await nodeIds(page, "__kodehubConfigCy", ".k-agent")).toContain("agent:custom:perf-tuner");
  expect(sent).toEqual(["/api/agent-types/custom:perf-tuner"]);
  // the same name again is refused in the form
  await settled(page, "__kodehubConfigCy");
  await page.getByTestId("add-agent-type").click();
  await name.fill("Perf-Tuner");
  await expect(error).toContainText("There is already an agent type named Perf-Tuner");
  await expect(add).toBeDisabled();
  expect(failed, "no call failed with a server error").toEqual([]);
  // the hub refuses the same names by itself, with a sentence, never a database error
  const direct = await request.put(`/api/agent-types/${encodeURIComponent("custom:perf tuner")}`, { headers: c.headers, data: { prompt: "x", permissions: [] } });
  expect(direct.status()).toBe(400);
  expect((await direct.json()).error).toContain("letters, digits");
});

test("H-8 H-10 H-11 the Work tab shows the agents connected through the CLI, their locks and negotiations; a lock is drawn on its node", async ({ page, request }) => {
  const c = await newProject(request, "LiveAgents", {}, true);
  // the project's own agents take coding work (the hub's do not)
  const mine = await request.put(`/api/scopes/project:${c.project}/settings/hub_runs`, { headers: c.headers, data: { value: { agent_roles: [] } } });
  expect(mine.ok(), await mine.text()).toBeTruthy();
  const post = async (url: string, data: Json, token = c.token) => {
    const r = await request.post(url, { headers: { ...c.headers, authorization: `Bearer ${token}` }, data });
    expect(r.ok(), `${url}: ${await r.text()}`).toBeTruthy();
    return r.json();
  };
  await openApp(page, c);
  await page.getByTestId("tab-work").click();
  const panel = page.getByTestId("live-agents");
  await expect(panel).toBeVisible();
  await expect(panel.getByTestId("live-agents-empty")).toHaveText("No agent is connected through the CLI.");
  await expect(panel.getByTestId("live-agents-count")).toHaveText("0 alive");
  await panel.getByTestId("help-live-agents").hover();
  await expect(page.getByTestId("help-live-agents-text")).toContainText("after three missed heartbeats the session has ended, its work goes back to the queue and its locks are released");
  await panel.getByTestId("help-live-agents").hover();

  // two wrapped agents; the first claims work and locks the node it changes. The first one's
  // heartbeat is 3 s (its lease is three of them), so the test can let it die later
  const b = await post("/api/agent-sessions", { pid: 4102, host: "laptop", command: "codex", name: "bob" });
  const beat = await request.put(`/api/scopes/project:${c.project}/settings/agent_heartbeat_secs`, { headers: c.headers, data: { value: 3 } });
  expect(beat.ok(), await beat.text()).toBeTruthy();
  const a = await post("/api/agent-sessions", { pid: 4101, host: "laptop", command: "claude --dangerously-skip", name: "ada" });
  const alive = () => post(`/api/agent-sessions/${a.session}/heartbeat`, {}, a.token);
  const keep = setInterval(() => { void alive().catch(() => {}); }, 1500);
  const wa = await post("/api/work-items", { agent_type: "coding", kind: "implement", target: "code/hash_password" });
  const wb = await post("/api/work-items", { agent_type: "coding", kind: "implement", target: "code/hash_password", task: { instructions: "second change" } });
  await post("/api/workflow/claim", { work_item: wa._key }, a.token);
  await post("/api/workflow/claim", { work_item: wb._key }, b.token);
  await post("/api/workflow/locks", { nodes: ["code/hash_password"], work_item: wa._key }, a.token);

  await expect(panel.getByTestId("live-agents-count")).toHaveText("2 alive");
  const rowA = panel.getByTestId(`agent-session-${a.session}`);
  await expect(rowA).toContainText("ada");
  await expect(rowA).toContainText("claude · on laptop · pid 4101");
  await expect(rowA).not.toContainText("dangerously");
  await expect(panel.getByTestId(`agent-session-state-${a.session}`)).toHaveText("alive");
  await expect(panel.getByTestId(`agent-session-${b.session}`)).toContainText("bob");
  await expect(panel.getByTestId("locks-count")).toHaveText("1 lock");
  const lock = panel.getByTestId("lock-code/hash_password");
  await expect(lock).toContainText("held by ada");
  await expect(lock).toContainText(`for ${wa._key}`);

  // the second agent needs the same node: the lock is refused and a negotiation is opened
  const refused = await request.post("/api/workflow/locks", { headers: { ...c.headers, authorization: `Bearer ${b.token}` }, data: { nodes: ["code/hash_password"], work_item: wb._key } });
  expect(refused.status()).toBe(409);
  await post("/api/workflow/negotiations", { node: "code/hash_password", work_item: wb._key }, b.token);
  const talk = (await get(request, c, "/api/workflow/negotiations")).negotiations[0];
  await expect(panel.getByTestId("negotiations-count")).toHaveText("1 open negotiation");
  await expect(panel.getByTestId(`negotiation-${talk._key}`)).toContainText("hash_password");
  await expect(panel.getByTestId(`negotiation-${talk._key}`)).toContainText("negotiating");

  // on the Design graph the locked node carries a padlock that says who holds it
  await designAt(page, "symbol");
  const padlock = page.getByTestId("badge-lock-code/hash_password");
  await expect(padlock).toHaveCount(1);
  await expect(padlock).toHaveAttribute("title", new RegExp(`^Locked by .* for ${wa._key}`));
  await expect(page.locator('.badge-layer [data-testid^="badge-lock-"]')).toHaveCount(1);

  // the first agent's process dies: no heartbeat comes. Three intervals later its lock is
  // gone from the node, its row is gone, and its work is queued again
  clearInterval(keep);
  await expect(padlock).toHaveCount(0, { timeout: 30_000 });
  await page.getByTestId("tab-work").click();
  await expect(panel.getByTestId("live-agents-count")).toHaveText("1 alive");
  await expect(panel.getByTestId(`agent-session-${a.session}`)).toHaveCount(0);
  await expect(panel.getByTestId("locks-count")).toHaveText("0 locks");
  const item = ((await get(request, c, "/api/work-items")) as Json[]).find((w) => w._key === wa._key);
  expect(item.state).toBe("queued");
  expect(item.owner ?? null).toBeNull();
  // ended sessions are shown on request, with how they ended
  await panel.getByTestId("live-agents-ended").check();
  await expect(panel.getByTestId(`agent-session-${a.session}`)).toHaveAttribute("data-live", "false");
  await expect(panel.getByTestId(`agent-session-state-${a.session}`)).toHaveText("expired");
});

test("A5.5 who does an agent type's work is chosen on its node", async ({ page, request }) => {
  const c = await newProject(request, "WhoRuns", { contexts: ["Web System"] });
  const stored = async () => (await get(request, c, `/api/scopes/project:${c.project}/settings`)).resolved.hub_runs.value;
  const ALL = ["planning", "architect", "coding", "test_author", "design", "documentation", "review", "security"];
  await openApp(page, c);
  await openConfiguration(page);
  const coding = await openConfigNode(page, "agent:coding");
  const select = coding.getByTestId("agent-runs-select");
  await expect(select).toHaveValue("hub");
  await coding.getByTestId("help-agent-runs").hover();
  const help = page.getByTestId("help-agent-runs-text");
  await expect(help).toContainText("Default: this hub's own agents");
  await expect(help).toContainText("the hub leaves this type's work in the queue for agents you start with the Kodehub CLI");
  await expect(help).toContainText("It changes this agent type only.");
  await coding.getByTestId("help-agent-runs").hover();
  await select.selectOption("own");
  await expect.poll(async () => (await stored()).agent_roles).toEqual(ALL.filter((r) => r !== "coding"));
  await expect(select).toHaveValue("own");
  // another type is not changed by it, and says so after a reload
  await page.reload();
  await expect(page.getByTestId("topnav")).toBeVisible();
  await openConfiguration(page);
  await expect((await openConfigNode(page, "agent:review")).getByTestId("agent-runs-select")).toHaveValue("hub");
  const again = await openConfigNode(page, "agent:coding");
  await expect(again.getByTestId("agent-runs-select")).toHaveValue("own");
  // back: all eight roles is the default, stored as such
  await again.getByTestId("agent-runs-select").selectOption("hub");
  await expect.poll(async () => (await stored()).agent_roles ?? null).toBeNull();
  // an agent type that is no role of its own (sysadmin) has no such choice
  const types: Json = await get(request, c, "/api/agent-types");
  if (types.agents.some((a: Json) => a.name === "sysadmin")) {
    await expect((await openConfigNode(page, "agent:sysadmin")).getByTestId("agent-runs")).toHaveCount(0);
  }
});

// UAT S12: while the project's figures are still on their way, the banner says so. It never
// shows "0 tests" or "No philosophy document yet" for a project that has both.
test("the banner shows a loading state, never zeros, until the project's figures arrive", async ({ page, request }) => {
  const c = await newProject(request, "Banner", {}, true);
  // hold the three reads the banner is made from until the test lets them through
  let release!: () => void;
  const held = new Promise<void>((r) => { release = r; });
  for (const url of ["**/api/map*", "**/api/requirements", "**/api/proposals*"]) await page.route(url, async (route) => { await held; await route.continue(); });
  await openApp(page, c);
  const banner = page.getByTestId("mission-banner");
  // the project page has rendered (the other reads start after it), and the banner is waiting
  await expect(page.getByTestId("project-page")).toBeVisible();
  await expect(banner).toHaveAttribute("data-loaded", "false");
  await expect(page.getByTestId("mission-text")).toHaveText("Loading the project…");
  for (const kpi of ["kpi-passing", "kpi-tests", "kpi-proposals"]) await expect(page.getByTestId(kpi)).toHaveText("…");
  await page.waitForTimeout(1500);
  await expect(banner).not.toContainText("No philosophy document yet");
  await expect(banner).not.toContainText("0 tests");
  await expect(banner).not.toContainText("0/0");
  await expect(banner).not.toContainText("0 open proposals");
  // the figures arrive: the philosophy and the real counts
  release();
  await expect(banner).toHaveAttribute("data-loaded", "true");
  await expect(page.getByTestId("mission-text")).toContainText("never leaks information");
  const tests = (await get(request, c, "/api/nodes/tests?limit=1000") as Json[]).length;
  expect(tests).toBeGreaterThan(0);
  await expect(page.getByTestId("kpi-tests")).toHaveText(String(tests));
  await expect(page.getByTestId("kpi-passing")).toHaveText(/^\d+\/[1-9]\d*$/);
  await expect(page.getByTestId("kpi-proposals")).toHaveText("0");

  // a project that really has no philosophy says so, once that is known
  const empty = await newProject(request, "Bare");
  await page.addInitScript((p) => localStorage.setItem("kodehub.project", p), empty.project);
  await page.goto("/");
  await expect(banner).toHaveAttribute("data-loaded", "true");
  await expect(page.getByTestId("mission-text")).toHaveText("No philosophy document yet");
  await expect(page.getByTestId("kpi-tests")).toHaveText("0");
});

// UAT S12 (D-163): a level between code and the project can be turned off; the project run cannot.
test("a level of the test cadence is turned off and on again in Configuration", async ({ page, request }) => {
  const c = await newProject(request, "CadenceOff", { contexts: ["Web System"] });
  const cadence = async () => (await settings(request, c)).test_cadence.value as Record<string, unknown>;
  await openApp(page, c);
  await openConfiguration(page);
  const s = await openConfigNode(page, "schedules");
  // only the three levels between code and the project have the switch
  for (const level of ["component", "container", "context"]) await expect(s.getByTestId(`cadence-${level}-off`)).toHaveCount(1);
  for (const level of ["code", "project"]) await expect(s.getByTestId(`cadence-${level}-off`)).toHaveCount(0);
  await s.getByTestId("cadence-component-off").check();
  await s.getByTestId("cadence-context-off").check();
  // a level that is off has no interval to fill in, and is not an error
  await expect(s.getByTestId("cadence-component-every")).toHaveCount(0);
  await expect(s.getByTestId("cadence-error")).toHaveCount(0);
  await s.getByTestId("cadence-save").click();
  await expect.poll(cadence).toEqual({ code: "on_landing", component_hours: "off", container_hours: 4, context_hours: "off", project_hours: 24 });
  // reopened, the rows show it; turned on again, the level needs its interval
  await page.keyboard.press("Escape");
  const again = await openConfigNode(page, "schedules");
  await expect(again.getByTestId("cadence-component-off")).toBeChecked();
  await expect(again.getByTestId("cadence-container-off")).not.toBeChecked();
  await again.getByTestId("cadence-component-off").uncheck();
  await expect(again.getByTestId("cadence-error")).toContainText("component: enter an interval above 0");
  await expect(again.getByTestId("cadence-save")).toBeDisabled();
  await again.getByTestId("cadence-component-every").fill("3");
  await again.getByTestId("cadence-save").click();
  await expect.poll(cadence).toEqual({ code: "on_landing", component_hours: 3, container_hours: 4, context_hours: "off", project_hours: 24 });
});
