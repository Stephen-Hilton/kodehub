// The Configuration graph in boxes, environments as setup only, and the Admin tab with the
// defaults projects inherit (D-187).
import { expect, test, type Page } from "@playwright/test";
import { sessionToken } from "./auth";

type Cy = import("cytoscape").Core;
const SHOTS = "../.kode/e2e/shots";
const graph = (page: Page) => page.evaluate(() => {
  const c = (window as unknown as { __kodehubConfigCy?: Cy }).__kodehubConfigCy;
  return c ? c.nodes().map((n) => ({ id: n.id(), parent: n.parent().nonempty() ? n.parent().first().id() : null, box: n.isParent(), bb: n.boundingBox({ includeOverlays: false }) })) : [];
});
const ids = async (page: Page) => (await graph(page)).map((n) => n.id);
const uses = (page: Page) => page.evaluate(() => (window as unknown as { __kodehubConfigCy: Cy }).__kodehubConfigCy.edges(".e-uses").map((e) => `${e.source().id()}>${e.target().id()}`));
/** A real click on a node drawn on the canvas; for a box, on its title. */
async function click(page: Page, id: string) {
  await page.keyboard.press("Escape");
  const at = await page.evaluate((i) => {
    const c = (window as unknown as { __kodehubConfigCy: Cy }).__kodehubConfigCy;
    const n = c.getElementById(i), r = c.container()!.getBoundingClientRect(), b = n.renderedBoundingBox({ includeOverlays: false });
    return { x: r.left + (b.x1 + b.x2) / 2, y: r.top + (n.isParent() ? b.y1 + 10 * c.zoom() : (b.y1 + b.y2) / 2) };
  }, id);
  await page.mouse.click(at.x, at.y);
}

test("boxes, people, credentials and environments; then defaults a project inherits", async ({ page, request }) => {
  const token = await sessionToken(request);
  const a = { token, headers: { authorization: `Bearer ${token}`, origin: "http://localhost:1431" } };
  const stamp = Date.now();
  const made = await (await request.post("/api/projects", { headers: a.headers, data: { name: `Boxes ${stamp}`, description: "x" } })).json();
  const H = { ...a.headers, "x-kodehub-project": made.id };
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); if (!sessionStorage.getItem("set")) { sessionStorage.setItem("set", "1"); localStorage.setItem("kodehub.project", p); localStorage.setItem("kodehub.screen", "configuration"); } }, [a.token, made.id]);
  await page.setViewportSize({ width: 1500, height: 950 });
  await page.goto("/");
  await expect.poll(() => ids(page)).toContain("ctr:rust");
  await expect.poll(() => ids(page)).toContain("env:prod");
  await expect.poll(() => ids(page)).toContain("agent:coding");
  await expect.poll(async () => (await ids(page)).some((i) => i.startsWith("user:"))).toBe(true);

  await test.step("everything sits in its box; no release is drawn; no boxes overlap", async () => {
    const g = await graph(page);
    const parent = Object.fromEntries(g.map((n) => [n.id, n.parent]));
    expect(parent).toMatchObject({ "agent:coding": "agents", mcp: "agents", "ctr:rust": "ephemeral", storage: "data", backup: "data", git: "data", "env:dev": "environments", "env:prod": "environments" });
    expect(g.some((n) => n.id.startsWith("releases"))).toBe(false);
    const top = g.filter((n) => !n.parent);
    for (const x of top) for (const y of top) if (x.id < y.id)
      expect(x.bb.x2 <= y.bb.x1 || y.bb.x2 <= x.bb.x1 || x.bb.y2 <= y.bb.y1 || y.bb.y2 <= x.bb.y1, `${x.id} and ${y.id}`).toBe(true);
    await page.screenshot({ path: `${SHOTS}/config-boxes.png` });
  });

  await test.step("every node opens beside itself, explains itself, and has no field a password manager would fill", async () => {
    for (const n of await graph(page)) {
      await click(page, n.id);
      const o = page.locator('[data-testid^="cfg-overlay-"]');
      await expect(o, n.id).toBeVisible();
      expect(await o.locator(".help-i").count(), `${n.id} explains itself`).toBeGreaterThan(0);
      const bad = await o.locator('input:not([type="checkbox"]):not([type="radio"]), textarea').evaluateAll((els) => els.filter((e) => !/^(off|new-password)$/.test(e.getAttribute("autocomplete") ?? "") || !/^kh-/.test(e.getAttribute("name") ?? "")).map((e) => e.outerHTML));
      expect(bad, n.id).toEqual([]);
      // a panel grows while it loads, and is then moved to fit
      await expect.poll(async () => { const b = (await o.boundingBox())!; return b.x >= 0 && b.y >= 0 && b.x + b.width <= 1500 && b.y + b.height <= 950; }, { message: `${n.id} is inside the window`, timeout: 3000 }).toBe(true);
      await page.keyboard.press("Escape");
      await expect(o).toHaveCount(0);
    }
  });

  await test.step("a credential is a node, with a line to who uses it", async () => {
    await click(page, "credentials");
    const c = page.getByTestId("cfg-overlay-credentials");
    await c.getByTestId("credential-name").fill("Client A");
    await c.getByTestId("credential-secret").fill("sk-ant-api03-not-a-real-key-for-ui-test");
    await c.getByRole("button", { name: "Store" }).click();
    await expect.poll(async () => (await uses(page)).some((e) => e.endsWith(">agents"))).toBe(true);
    await click(page, "agent:coding");
    await page.getByTestId("agent-login").selectOption("Client A");
    await expect.poll(async () => (await uses(page)).filter((e) => e.endsWith(">agent:coding")).length).toBe(1);
  });

  await test.step("environments are added, ordered and taken out; what runs there is on Releases", async () => {
    await click(page, "environments");
    const box = page.getByTestId("environments-body");
    page.on("dialog", (d) => d.accept());
    for (const e of ["preprod", "prod"]) { await box.getByTestId(`env-remove-${e}`).click(); await expect(box.getByTestId(`env-row-${e}`)).toHaveCount(0); }
    for (const e of ["blue", "green"]) { await box.getByTestId("env-add-name").fill(e); await box.getByTestId("env-add-last").click(); await expect(box.getByTestId(`env-row-${e}`)).toBeVisible(); }
    await box.getByTestId("env-up-green").click();
    await expect(box.getByTestId("env-row-blue")).toContainText("from GREEN");
    await expect.poll(async () => (await ids(page)).filter((i) => i.startsWith("env:"))).toEqual(["env:dev", "env:test", "env:qa", "env:green", "env:blue"]);
    await click(page, "env:green");
    await expect(page.getByTestId("env-fields")).toContainText("BLUE");
    await expect(page.getByTestId("deployer-kind").first()).toHaveValue("k8s_namespace");
    await page.getByTestId("env-max").fill("1"); await page.getByTestId("env-max-save").click();
    await expect.poll(async () => (await (await request.get("/api/environments", { headers: H })).json()).find((e: { name: string }) => e.name === "green").max_releases).toBe(1);
    await page.screenshot({ path: `${SHOTS}/config-env.png` });
    await page.getByTestId("env-to-releases").click();
    await expect(page.getByTestId("releases-env-green")).toBeVisible();
    await page.locator("[data-testid^=releases-row-]").first().click();
    await expect(page.getByTestId("release-lightbox").locator("[data-testid^=deploy-]")).toBeVisible();
    await expect(page.getByTestId("release-lightbox").locator("[data-testid^=freeze-]")).toBeVisible();
    await page.screenshot({ path: `${SHOTS}/config-release.png` });
    await page.keyboard.press("Escape");
    await page.getByTestId("releases-env-open-dev").click();
    await expect(page.getByTestId("env-lightbox")).toContainText("DEV");
    await page.keyboard.press("Escape");
  });

  await test.step("Admin: add a person; they can then be given access to the project", async () => {
    await page.getByTestId("tab-admin").click();
    await page.getByTestId("admin-people").click();
    await page.getByTestId("account-username").fill(`ann${stamp}`);
    await page.getByTestId("account-name").fill("Ann Example");
    await page.getByTestId("account-password").fill("password123");
    await page.getByTestId("account-add-go").click();
    await expect(page.getByTestId(`account-ann${stamp}`)).toContainText("Ann Example");
    await page.screenshot({ path: `${SHOTS}/admin-people.png` });
    await page.getByTestId("tab-configuration").click();
    await expect.poll(() => ids(page)).toContain("users");
    await expect.poll(async () => (await ids(page)).some((i) => i.startsWith("user:"))).toBe(true);
    await click(page, "users");
    await page.getByTestId("person-add-who").selectOption(`users/ann${stamp}`);
    await page.getByTestId("person-add-permission").selectOption("read");
    await page.getByTestId("person-add").click();
    await expect.poll(() => ids(page)).toContain(`user:users/ann${stamp}`);
    await page.keyboard.press("Escape");
  });

  await test.step("defaults of an organization: a project of it starts from them, and says so", async () => {
    const org = await (await request.post("/api/orgs", { headers: a.headers, data: { name: `Acme ${stamp}` } })).json();
    await page.reload();
    await page.getByTestId("tab-admin").click();
    await page.getByTestId(`defaults-org:${org._key}`).click();
    await expect.poll(() => ids(page)).toEqual(expect.arrayContaining(["environments", "env:prod", "backup", "git", "agents", "credentials"]));
    expect(await ids(page)).not.toContain("users");
    await click(page, "env:qa");
    await page.getByTestId("env-remove").click();
    await expect.poll(() => ids(page)).not.toContain("env:qa");
    await click(page, "agents");
    await expect(page.getByTestId("all-agents")).toContainText("every project of this owner");
    await page.keyboard.press("Escape");
    await page.screenshot({ path: `${SHOTS}/admin-defaults.png` });
    const p = await (await request.post("/api/projects", { headers: a.headers, data: { name: `Acme shop ${stamp}`, description: "x", org: org._key } })).json();
    await page.evaluate((id) => { localStorage.setItem("kodehub.project", id); localStorage.setItem("kodehub.screen", "configuration"); }, p.id);
    await page.reload();
    await expect.poll(async () => (await ids(page)).filter((i) => i.startsWith("env:"))).toEqual(["env:dev", "env:test", "env:preprod", "env:prod"]);
    await expect.poll(async () => (await ids(page)).some((i) => i.startsWith("user:"))).toBe(true);
    await click(page, "environments");
    await expect(page.getByTestId("cfg-overlay-environments")).toContainText(`default of Acme ${stamp}`);
  });
});

test("an agent's prompt is built in layers: unchanged, wrapped, adjusted, replaced; the default is always shown", async ({ page, request, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: "http://localhost:1431" });
  const token = await sessionToken(request);
  const headers = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const id = (await (await request.post("/api/projects", { headers, data: { name: `Prompts ${Date.now()}`, description: "x" } })).json()).id as string;
  const layer = async (scope: string) => (await request.get(`/api/scopes/${scope}/agent-types/coding`, { headers })).json();
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [token, id]);
  await page.setViewportSize({ width: 1500, height: 950 });
  await page.goto("/");
  try {
    // my own default for every project of mine, on the Admin tab
    await page.getByTestId("tab-admin").click();
    await expect.poll(() => ids(page)).toContain("agent:coding");
    await click(page, "agent:coding");
    const ed = page.getByTestId("prompt-editor");
    await expect(ed.getByTestId("prompt-from")).toHaveText("Kodehub's own");
    await expect(ed.getByTestId("agent-builtin-prompt")).toContainText("Role:");
    await ed.getByTestId("prompt-mode-wrap").click();
    await ed.getByTestId("prompt-suffix").fill("House rule: never use unwrap.");
    await ed.getByTestId("prompt-save").click();
    await expect.poll(async () => (await layer("user:demo")).own?.mode).toBe("wrap");
    await page.getByTestId("agent-model-input").fill("claude-of-mine");
    await page.getByTestId("agent-model-save").click();
    await expect.poll(async () => (await layer(`project:${id}`)).runs_on.model?.value).toBe("claude-of-mine");

    // the project inherits both, and says where from
    await page.keyboard.press("Escape");
    await page.getByTestId("tab-configuration").click();
    await expect.poll(() => ids(page)).toContain("agent:coding");
    await expect.poll(async () => (await ids(page)).some((i) => i.startsWith("user:"))).toBe(true);
    await click(page, "agent:coding");
    await expect(ed.getByTestId("prompt-from")).toContainText("wrapped by the default of demo");
    await expect(ed.getByTestId("agent-builtin-prompt")).toContainText("never use unwrap");
    await expect(page.getByTestId("agent-model-input")).toHaveAttribute("placeholder", /Inherited · claude-of-mine/);
    await ed.getByTestId("prompt-copy").click();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe((await layer(`project:${id}`)).inherited);

    // an exact adjustment says whether its text is there
    await ed.getByTestId("prompt-mode-adjust").click();
    await ed.getByTestId("prompt-find-0").fill("never use unwrap");
    await expect(ed.getByTestId("prompt-found-0")).toHaveText("found 1 time");
    await ed.getByTestId("prompt-replace-0").fill("unwrap only in tests");
    await ed.getByTestId("prompt-edit-add").click();
    await ed.getByTestId("prompt-find-1").fill("text that is nowhere");
    await expect(ed.getByTestId("prompt-found-1")).toContainText("not in the current default");
    await ed.getByTestId("prompt-result-toggle").click();
    await expect(ed.getByTestId("prompt-result")).toContainText("unwrap only in tests");
    await page.screenshot({ path: `${SHOTS}/prompt-adjust.png` });
    await ed.getByTestId("prompt-save").click();
    await expect.poll(async () => (await layer(`project:${id}`)).full).toContain("unwrap only in tests");
    await expect.poll(() => page.evaluate(() => (window as unknown as { __kodehubConfigCy: Cy }).__kodehubConfigCy.getElementById("agent:coding").data("text"))).toContain("no longer fits");

    // replaced entirely, then back to the default
    await ed.getByTestId("prompt-mode-replace").click();
    await expect(ed.getByTestId("prompt-save")).toBeDisabled();
    await ed.getByTestId("prompt-text").fill("Only this.");
    await expect(ed.getByTestId("agent-builtin-prompt")).toBeVisible();
    await ed.getByTestId("prompt-save").click();
    await expect.poll(async () => (await layer(`project:${id}`)).full).toBe("Only this.");
    await ed.getByTestId("prompt-mode-none").click();
    await ed.getByTestId("prompt-save").click();
    await expect.poll(async () => (await layer(`project:${id}`)).own).toBeNull();
  } finally {
    await request.put("/api/scopes/user:demo/agent-types/coding", { headers, data: { prompt: null, model: null } });
  }
});

test("an external agent's access token is a node, tied to its person and its agent; its value is never shown", async ({ page, request }) => {
  const token = await sessionToken(request);
  const headers = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const id = (await (await request.post("/api/projects", { headers, data: { name: `Tokens ${Date.now()}`, description: "x" } })).json()).id as string;
  const agent = await (await request.post("/api/agent-users", { headers, data: { name: `Laptop ${Date.now()}` } })).json();
  const key = agent.key ?? agent.user?.key;
  const made = await (await request.post("/api/tokens", { headers, data: { agent: key, name: "laptop", projects: [id], permission: "write" } })).json();
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); localStorage.setItem("kodehub.screen", "configuration"); }, [token, id]);
  await page.setViewportSize({ width: 1500, height: 950 });
  await page.goto("/");
  await expect.poll(async () => (await ids(page)).some((i) => i.startsWith("token:"))).toBe(true);
  await expect.poll(() => uses(page)).toContainEqual(expect.stringMatching(new RegExp(`^token:.*>external:${key}$`)));
  const node = (await ids(page)).find((i) => i.startsWith("token:"))!;
  const owned = () => page.evaluate(() => (window as unknown as { __kodehubConfigCy: Cy }).__kodehubConfigCy.edges(".e-owns").map((e) => `${e.source().id()}>${e.target().id()}`));
  await expect.poll(owned).toContain(`user:users/demo>${node}`);
  await page.screenshot({ path: `${SHOTS}/config-token.png` });
  await click(page, node);
  await expect(page.getByTestId("token-body")).toContainText("Laptop");
  expect(await page.content()).not.toContain(made.token);
  page.once("dialog", (d) => d.accept());
  await page.getByTestId("token-revoke").click();
  await expect.poll(() => ids(page)).not.toContain(node);
});
