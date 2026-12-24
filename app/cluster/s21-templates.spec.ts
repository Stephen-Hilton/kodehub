// UI review 18.5 (D-184, D-185): templates. Save one from a lightbox; find templates by words and
// by idea; add several to another project at once, by link and by copy; what is linked is part of
// that project's release, is built and tested with it, and brings its test results along; move the
// link to a newer version; turn it into a copy; delete the template. Leaves nothing behind.
import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

type Cy = import("cytoscape").Core;
type Counts = { total: number; passed: number; last_run: string | null };
type N = { id: string; label: string; level: string; parent: string | null; health: string; misplaced?: boolean; from_template?: string;
  test_counts?: { total: Counts }; linked?: { link: string; root: boolean; version: string; newer: string | null } };
type T = { _key: string; title: string; versions: { label: string; release: string }[] };

const CONSUMER = "s21 template consumer";
const TITLES = ["Password hashing", "Hash a password"];
let consumer = "";
const as = (p: string) => ({ authorization: `Bearer ${token}`, "x-kodehub-project": p });
const mapNodes = async (r: APIRequestContext, p: string) => (await (await r.get("/api/map", { headers: as(p) })).json()).nodes as N[];
const templates = async (r: APIRequestContext) => (await (await r.get("/api/templates?limit=100", { headers: as(project) })).json()) as T[];
const tapId = (page: Page, id: string) => page.evaluate((m) => { (window as unknown as { __kodehubCy: Cy }).__kodehubCy.getElementById(m).emit("tap"); }, id);

/** The project and the templates this file makes, and nothing else. */
async function cleanup(r: APIRequestContext) {
  const ps = (await (await r.get("/api/projects", { headers: as(project) })).json()) as { id: string; name: string }[];
  for (const p of ps.filter((x) => x.name === CONSUMER)) expect((await r.delete(`/api/projects/${p.id}`, { headers: as(project) })).ok()).toBe(true);
  for (const t of (await templates(r)).filter((x) => TITLES.includes(x.title))) {
    const d = await r.delete(`/api/templates/${t._key}`, { headers: as(project) });
    expect(d.ok(), await d.text()).toBe(true);
  }
}
async function testNow(r: APIRequestContext, p: string, target: string, done: () => Promise<boolean>) {
  expect((await r.post("/api/test-now", { headers: as(p), data: { target } })).ok()).toBe(true);
  await expect.poll(done, { timeout: 100000, intervals: [2000] }).toBe(true);
}
async function open(page: Page, p: string) {
  await signIn(page);
  await page.addInitScript((id) => { localStorage.setItem("kodehub.project", id); localStorage.setItem("kodehub.screen", "map"); }, p);
  await page.goto("/");
  await expect(page.getByTestId("map-templates")).toBeVisible({ timeout: 15000 });
}

test.describe.configure({ mode: "serial" });

test.beforeAll(async ({ request }) => {
  test.setTimeout(130000);
  await cleanup(request);
  const r = await request.post("/api/projects", { headers: as(project), data: { name: CONSUMER, description: "made by s21-templates" } });
  expect(r.ok(), await r.text()).toBe(true);
  consumer = (await r.json()).id;
  // the template's own tests have a result to bring along
  const own = async () => (await mapNodes(request, project)).find((n) => n.label === "test_hashes_are_salted_argon2id")?.test_counts?.total;
  if (!(await own())?.passed) await testNow(request, project, `components/${project}.password-hashing`, async () => !!(await own())?.passed);
});
test.afterAll(async ({ request }) => { await cleanup(request); });

test("a component is saved as a template from its lightbox; code too", async ({ page }) => {
  await open(page, project);
  const comp = (await mapNodes(page.request, project)).find((n) => n.label === "password-hashing" && n.level === "component")!;
  await expect.poll(() => page.evaluate((id) => (window as unknown as { __kodehubCy?: Cy }).__kodehubCy?.getElementById(id).length ?? 0, comp.id)).toBe(1);
  await tapId(page, comp.id);
  const box = page.getByTestId("design-node-overlay");
  await box.getByTestId("template-save-open").click();
  const form = box.getByTestId("template-save-form");
  await form.getByTestId("template-title").fill("Password hashing");
  await form.getByTestId("template-description").fill("Argon2id hashing and verification of passwords, salted per user.");
  await expect(form.getByTestId("template-owner")).toContainText("My template");
  await form.getByTestId("template-save-go").click();
  await expect(page.locator(".toast", { hasText: 'Saved as template "Password hashing"' })).toBeVisible({ timeout: 30000 });
  const hp = (await mapNodes(page.request, project)).find((n) => n.label === "hash_password")!;
  const r = await page.request.post("/api/templates", { headers: as(project), data: { node: hp.id, title: "Hash a password", description: "One function: hash a password with Argon2id.", owner: "me", allow_link: true, allow_clone: true } });
  expect(r.ok(), await r.text()).toBe(true);
});

test("another project finds them by words and by idea, and adds one by link and one by copy", async ({ page }) => {
  await open(page, consumer);
  await page.getByTestId("map-templates").click();
  const pk = page.getByTestId("template-picker");
  await pk.getByTestId("template-mode").selectOption("words");
  await pk.getByTestId("template-search").fill("argon2id");
  await expect(pk.getByTestId("template-results")).toContainText("Password hashing");
  await pk.getByTestId("template-mode").selectOption("ideas");
  await pk.getByTestId("template-search").fill("keep the credentials of users safe");
  await expect(pk.getByTestId("template-results")).toContainText("Password hashing", { timeout: 15000 });
  await pk.getByTestId("template-search").fill("");
  await pk.getByTestId("template-mode").selectOption("both");
  await pk.getByTestId("template-level-code").click();
  await expect(pk.getByTestId("template-results")).not.toContainText("Password hashing");
  await pk.getByTestId("template-level-all").click();
  const comp = pk.locator("[data-testid^=template-row-]", { hasText: "Password hashing" }).first();
  const code = pk.locator("[data-testid^=template-row-]", { hasText: "Hash a password" }).first();
  await comp.click();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __kodehubTemplatePreview?: Cy }).__kodehubTemplatePreview?.nodes().length ?? 0)).toBeGreaterThanOrEqual(4);
  await comp.locator("input[type=checkbox]").check();
  await code.locator("input[type=checkbox]").check();
  const compKey = (await comp.getAttribute("data-testid"))!.replace("template-row-", "");
  const codeKey = (await code.getAttribute("data-testid"))!.replace("template-row-", "");
  // a link is the default; the newest version says so
  await expect(pk.getByTestId(`template-link-${compKey}`)).toBeChecked();
  await expect(pk.getByTestId(`template-pin-${compKey}`).locator("option").first()).toHaveText("v0.1.0 (current stable)");
  await expect(pk.getByTestId("template-duplicate").first()).toContainText('"Hash a password" is already inside "Password hashing"');
  // both hold hash_password, and linked code keeps its name: one of them has to be a copy
  await expect(pk.getByTestId("template-problem")).toContainText("hash_password");
  await expect(pk.getByTestId("template-import")).toBeDisabled();
  await pk.getByTestId(`template-clone-${codeKey}`).check();
  await expect(pk.getByTestId("template-problem")).toHaveCount(0);
  await expect(pk.getByTestId("template-link-warning")).toContainText("cannot change it");
  await shot(page, "s21-picker.png");
  await pk.getByTestId("template-import").click();
  await expect(page.locator(".toast", { hasText: "Brought in 2 templates" })).toBeVisible({ timeout: 30000 });

  const nodes = await mapNodes(page.request, consumer);
  const root = nodes.find((n) => n.linked?.root)!;
  expect(root.misplaced).toBe(true);
  expect(root.linked!.version).toBe("0.1.0");
  const copy = nodes.find((n) => n.label === "hash_password_2")!;
  expect(copy.linked).toBeUndefined();
  expect(copy.from_template).toBe(`templates/${codeKey}`);
  // the template's own test result came along, with the time it ran there
  const there = (await mapNodes(page.request, project)).find((n) => n.label === "test_hashes_are_salted_argon2id")!;
  const here = nodes.find((n) => n.label === "test_hashes_are_salted_argon2id")!;
  expect(here.linked).toBeTruthy();
  expect(here.test_counts!.total.passed).toBe(1);
  expect(here.test_counts!.total.last_run).toBe(there.test_counts!.total.last_run);
  // and it cannot be changed here
  const no = await page.request.post("/api/design/nodes/expire", { headers: as(consumer), data: { id: nodes.find((n) => n.linked && n.label === "hash_password")!.id } });
  expect(no.ok()).toBe(false);
  expect(await no.text()).toContain("linked from a template");
});

test("linked code goes out in the project's release, and is built and tested there", async ({ page }) => {
  test.setTimeout(130000);
  const r = page.request;
  const add = async (level: string, name: string, parent?: string) => {
    const x = await r.post("/api/design/nodes", { headers: as(consumer), data: { level, name, parent, description: name } });
    expect(x.ok(), await x.text()).toBe(true);
    return (await mapNodes(r, consumer)).find((n) => n.label === name && n.level === level)!.id;
  };
  const move = async (id: string, parent: string) => {
    const x = await r.post("/api/design/nodes/move", { headers: as(consumer), data: { id, parent } });
    expect(x.ok(), await x.text()).toBe(true);
  };
  const ctx = await add("context", "Accounts"), box = await add("container", "accounts-service", ctx), mine = await add("component", "sign-up", box);
  let nodes = await mapNodes(r, consumer);
  const root = nodes.find((n) => n.linked?.root)!;
  const releases = async () => (await (await r.get("/api/releases", { headers: as(consumer) })).json()) as { _key: string; _id: string; state: string; label: string }[];
  const rel = (await releases()).find((x) => x.state === "open")!;
  // unplaced, it keeps the release from going out
  const early = await r.post(`/api/releases/${rel._key}/freeze`, { headers: as(consumer), data: {} });
  expect(early.ok()).toBe(false);
  await move(root.id, box);
  await move(nodes.find((n) => n.label === "hash_password_2")!.id, mine);
  // a run asked for by a person builds and tests everything, linked code included
  const t0 = new Date().toISOString();
  const linkedTest = async () => (await mapNodes(r, consumer)).find((n) => n.label === "test_hashes_are_salted_argon2id")!.test_counts!.total;
  await testNow(r, consumer, "project", async () => ((await linkedTest()).last_run ?? "") > t0);
  expect((await linkedTest()).passed).toBe(1);

  await open(page, consumer);
  await expect(page.locator("[data-testid^=badge-linked-]").first()).toHaveAttribute("title", /Linked from the template Password hashing, v0\.1\.0/);
  await page.waitForTimeout(800);
  await shot(page, "s21-linked.png");

  const f = await r.post(`/api/releases/${rel._key}/freeze`, { headers: as(consumer), data: {} });
  expect(f.ok(), await f.text()).toBe(true);
  expect((await f.json()).templates).toEqual([expect.objectContaining({ title: "Password hashing", version: "0.1.0" })]);
  const v = await (await r.get(`/api/releases/${rel._key}/verify`, { headers: as(consumer) })).json();
  expect(v.ok, JSON.stringify(v.mismatches)).toBe(true);
  nodes = (await (await r.get(`/api/map?at=${encodeURIComponent(rel._id)}`, { headers: as(consumer) })).json()).nodes;
  expect(nodes.filter((n) => ["password-hashing", "hash_password", "verify_password"].includes(n.label)).length).toBe(3);
});

test("a link moves to a newer version, holds its template, and becomes a copy", async ({ page }) => {
  const r = page.request;
  const comp = (await mapNodes(r, project)).find((n) => n.label === "password-hashing" && n.level === "component")!;
  const saved = await r.post("/api/templates", { headers: as(project), data: { node: comp.id, title: "Password hashing", description: "Argon2id hashing and verification of passwords, salted per user.", owner: "me", allow_link: true, allow_clone: true } });
  expect((await saved.json()).versions.length).toBe(2);
  // nothing moved by itself
  const before = (await mapNodes(r, consumer)).find((n) => n.linked?.root)!;
  expect(before.linked).toMatchObject({ version: "0.1.0", newer: "0.1.1" });

  await open(page, consumer);
  const ready = (id: string) => expect.poll(() => page.evaluate((i) => (window as unknown as { __kodehubCy?: Cy }).__kodehubCy?.getElementById(i).length ?? 0, id)).toBe(1);
  await ready(before.id);
  await tapId(page, before.id);
  const lb = page.getByTestId("linked-node-overlay");
  await expect(lb).toContainText("v0.1.1 is available");
  await lb.getByTestId("linked-version").selectOption({ label: "v0.1.1 (current stable)" });
  await shot(page, "s21-version.png");
  await lb.getByTestId("linked-relink").click();
  await expect.poll(async () => (await mapNodes(r, consumer)).find((n) => n.linked?.root)?.linked?.version, { timeout: 20000 }).toBe("0.1.1");
  const after = (await mapNodes(r, consumer)).find((n) => n.linked?.root)!;
  expect(after.id).toBe(before.id); // the same node: what uses it stays connected
  expect(after.parent).toBe(before.parent);

  // the template is held while it is linked
  await page.getByTestId("map-templates").click();
  const pk = page.getByTestId("template-picker");
  await pk.locator("[data-testid^=template-row-]", { hasText: "Password hashing" }).first().click();
  await pk.getByTestId("template-delete").click();
  await pk.getByTestId("template-delete-go").click();
  await expect(page.locator(".toast", { hasText: `is linked by 1 project (${CONSUMER})` })).toBeVisible();
  await pk.getByTestId("template-picker-close").click().catch(() => page.keyboard.press("Escape"));

  await tapId(page, before.id);
  await page.getByTestId("linked-node-overlay").getByTestId("linked-clone").click();
  await expect.poll(async () => (await mapNodes(r, consumer)).filter((n) => n.linked).length, { timeout: 20000 }).toBe(0);
  expect((await mapNodes(r, consumer)).some((n) => n.id === before.id)).toBe(true);

  await page.getByTestId("map-templates").click();
  await pk.locator("[data-testid^=template-row-]", { hasText: "Password hashing" }).first().click();
  await pk.getByTestId("template-delete").click();
  await pk.getByTestId("template-delete-go").click();
  await expect(page.locator(".toast", { hasText: 'Template "Password hashing" deleted' })).toBeVisible({ timeout: 20000 });
  expect((await templates(r)).some((t) => t.title === "Password hashing")).toBe(false);
  // what the project took from it is still there
  expect((await mapNodes(r, consumer)).some((n) => n.label === "verify_password")).toBe(true);
});
