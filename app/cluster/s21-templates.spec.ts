// UI review 18.5 (D-184): templates. Save one from a lightbox; find templates by words and by
// idea; see what one holds; bring several in at once, by link and by copy, told about duplicates.
import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

type Cy = import("cytoscape").Core;
const auth = { authorization: `Bearer ${token}`, "x-kodehub-project": project };
type N = { id: string; label: string; level: string; parent: string | null; health: string; misplaced?: boolean; from_template?: string; linked?: { link: string; root: boolean } };
const mapNodes = async (r: APIRequestContext) => (await (await r.get("/api/map", { headers: auth })).json()).nodes as N[];
const tapId = (page: Page, id: string) => page.evaluate((m) => { const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy; c.getElementById(m).emit("tap"); }, id);
const tapLabel = (page: Page, label: string) => page.evaluate((m) => {
  const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
  c.nodes().filter((x) => x.data("label") === m && !x.hasClass("linked")).first().emit("tap");
}, label);

/** Take out whatever an earlier run brought in: links, and copies (deepest first). */
async function cleanup(r: APIRequestContext) {
  for (const l of (await (await r.get("/api/templates/links", { headers: auth })).json()) as { _key: string }[]) {
    await r.delete(`/api/templates/links/${encodeURIComponent(l._key)}`, { headers: auth });
  }
  const nodes = (await mapNodes(r)).filter((n) => n.from_template);
  const depth = (n: N): number => { let d = 0; for (let p = n.parent; p; p = nodes.find((x) => x.id === p)?.parent ?? null) d++; return d; };
  for (const n of nodes.sort((a, b) => depth(b) - depth(a))) {
    await r.post("/api/design/nodes/delete", { headers: auth, data: { id: n.id, confirm: n.label } });
  }
}

test.beforeAll(async ({ request }) => { await cleanup(request); });
test.afterAll(async ({ request }) => { await cleanup(request); });

test.beforeEach(async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.evaluate((p) => { localStorage.removeItem(`kodehub.layout.design.${p}`); localStorage.setItem("kodehub.screen", "map"); }, project);
  await page.reload();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __kodehubCy?: Cy }).__kodehubCy?.nodes(".symbol").length ?? 0)).toBeGreaterThan(3);
});

test("a component is saved as a template from its lightbox; code too", async ({ page }) => {
  await tapLabel(page, "password-hashing");
  const box = page.getByTestId("design-node-overlay");
  await box.getByTestId("template-save-open").click();
  const form = box.getByTestId("template-save-form");
  await form.getByTestId("template-title").fill("Password hashing");
  await form.getByTestId("template-description").fill("Argon2id hashing and verification of passwords, salted per user.");
  await expect(form.getByTestId("template-owner")).toContainText("My template");
  await expect(form.getByTestId("template-allow-link")).toBeChecked();
  await expect(form.getByTestId("template-allow-clone")).toBeChecked();
  await shot(page, "s21-save.png");
  await form.getByTestId("template-save-go").click();
  await expect(page.locator(".toast", { hasText: 'Saved as template "Password hashing"' })).toBeVisible({ timeout: 30000 });
  // a code template, the quick way
  const hp = (await mapNodes(page.request)).find((n) => n.label === "hash_password" && !n.linked)!;
  const r = await page.request.post("/api/templates", { headers: auth, data: { node: hp.id, title: "Hash a password", description: "One function: hash a password with Argon2id.", owner: "me", allow_link: true, allow_clone: true } });
  expect(r.ok()).toBe(true);
});

test("the picker finds templates by words and by idea, shows one, and brings two in: a link and a copy, told about the overlap", async ({ page }) => {
  await page.getByTestId("map-templates").click();
  const pk = page.getByTestId("template-picker");
  await expect(pk).toBeVisible();
  // words
  await pk.getByTestId("template-mode").selectOption("words");
  await pk.getByTestId("template-search").fill("argon2id");
  await expect(pk.getByTestId("template-results")).toContainText("Password hashing");
  // ideas: other words, same meaning
  await pk.getByTestId("template-mode").selectOption("ideas");
  await pk.getByTestId("template-search").fill("keep the credentials of users safe");
  await expect(pk.getByTestId("template-results")).toContainText("Password hashing", { timeout: 15000 });
  // by type
  await pk.getByTestId("template-search").fill("");
  await pk.getByTestId("template-mode").selectOption("both");
  await pk.getByTestId("template-level-code").click();
  await expect(pk.getByTestId("template-results")).toContainText("Hash a password");
  await expect(pk.getByTestId("template-results")).not.toContainText("Password hashing");
  await pk.getByTestId("template-level-all").click();
  const comp = pk.locator("[data-testid^=template-row-]", { hasText: "Password hashing" }).first();
  const code = pk.locator("[data-testid^=template-row-]", { hasText: "Hash a password" }).first();
  await comp.click();
  // a small design graph of what it holds
  await expect.poll(() => page.evaluate(() => (window as unknown as { __kodehubTemplatePreview?: Cy }).__kodehubTemplatePreview?.nodes().length ?? 0)).toBeGreaterThanOrEqual(4);
  await comp.locator("input[type=checkbox]").check();
  await code.locator("input[type=checkbox]").check();
  const compKey = (await comp.getAttribute("data-testid"))!.replace("template-row-", "");
  const codeKey = (await code.getAttribute("data-testid"))!.replace("template-row-", "");
  // the code is inside the component: flagged, not prevented
  await expect(pk.getByTestId("template-duplicate").first()).toContainText('"Hash a password" is already inside "Password hashing"');
  // the component by link, at its current version; the code by copy (renamed: the name is taken here)
  await pk.getByTestId(`template-link-${compKey}`).check();
  await expect(pk.getByTestId("template-link-warning")).toContainText("cannot change it");
  await expect(pk.getByTestId(`template-pin-${compKey}`).locator("option")).toContainText(["Link to current version"]);
  expect(await pk.getByTestId(`template-pin-${compKey}`).locator("option").count()).toBeGreaterThan(1);
  await pk.getByTestId(`template-clone-${codeKey}`).check();
  await expect(pk.getByTestId("template-duplicate").filter({ hasText: "hash_password_2" })).toBeVisible();
  await shot(page, "s21-picker.png");
  await pk.getByTestId("template-import").click();
  await expect(pk).toHaveCount(0);
  await expect(page.locator(".toast", { hasText: "Brought in 2 templates" })).toBeVisible();
  // in the design: the linked component, read-only and unplaced; the copy, the project's own and unplaced
  await expect.poll(async () => (await mapNodes(page.request)).filter((n) => n.linked).length, { timeout: 10000 }).toBeGreaterThanOrEqual(4);
  const nodes = await mapNodes(page.request);
  const root = nodes.find((n) => n.linked?.root)!;
  expect(root.misplaced).toBe(true);
  const copy = nodes.find((n) => n.label === "hash_password_2")!;
  expect(copy.from_template).toBe(`templates/${codeKey}`);
  expect(copy.misplaced).toBe(true);
  await page.waitForTimeout(800);
  await shot(page, "s21-brought-in.png");
  // the linked root's lightbox: read-only, and it can become a copy
  await tapId(page, root.id);
  const lb = page.getByTestId("linked-node-overlay");
  await expect(lb).toContainText("cannot be changed here");
  await lb.getByTestId("linked-clone").click();
  await expect.poll(async () => (await mapNodes(page.request)).filter((n) => n.linked).length, { timeout: 10000 }).toBe(0);
  expect((await mapNodes(page.request)).some((n) => n.from_template === `templates/${compKey}` && n.level === "component")).toBe(true);
});
