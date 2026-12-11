// Build spec step S7 in the web application: where whole-hub backups go (H-30), workers,
// platforms and the required worker (O-7, O-8), agent guardrails (H-23), and rolling work back
// (H-19, H-20). The rules themselves are tested in Rust (crates/kodehub-store/tests/s7_*.rs,
// crates/kodehub-server/tests/s7_*.rs); these tests are what a person sees and does.
import { expect, test, type APIRequestContext, type Locator, type Page } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { PROJECT_SETTINGS } from "../src/lib/settingsMeta";
import { sessionToken } from "./auth";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(__dirname, "../..");

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any;
interface Ctx { token: string; project: string; headers: Record<string, string> }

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

const G = "__kodehubConfigCy";
const nodeCount = (page: Page, selector: string) => page.evaluate(([g, sel]) => ((window as Json)[g]?.nodes(sel).length ?? 0) as number, [G, selector]);

async function openConfiguration(page: Page) {
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  await expect.poll(() => nodeCount(page, ".k-agent")).toBeGreaterThanOrEqual(8);
  let last = "";
  await expect.poll(async () => {
    const now = await page.evaluate((g) => { const c = (window as Json)[g]; return JSON.stringify([c.zoom(), c.pan(), c.nodes().length]); }, G);
    const same = now === last;
    last = now;
    return same;
  }, { intervals: [350] }).toBe(true);
}

/** Open the overlay of a Configuration node by clicking the node on the canvas. */
async function openConfigNode(page: Page, id: string): Promise<Locator> {
  await page.keyboard.press("Escape");
  await expect(page.locator('[data-testid^="cfg-overlay-"]')).toHaveCount(0);
  const at = await page.evaluate(([g, m]) => {
    const cy = (window as Json)[g];
    const n = cy.nodes().filter((x: Json) => x.id() === m)[0];
    if (!n) throw new Error(`no node ${m} on the graph`);
    const box = cy.container().getBoundingClientRect();
    const bb = n.renderedBoundingBox({ includeLabels: false, includeOverlays: false });
    return { x: box.left + (bb.x1 + bb.x2) / 2, y: box.top + (bb.y1 + bb.y2) / 2 };
  }, [G, id]);
  await page.mouse.click(at.x, at.y);
  const overlay = page.locator('[data-testid^="cfg-overlay-"]');
  await expect(overlay).toBeVisible();
  return overlay;
}

test("H-30 the Backups node says where whole-hub backups go, and backs the hub up", async ({ page, request }) => {
  const c = await newProject(request, "S7 backup", { contexts: ["Web System"] });
  const folder = path.join(process.env.KODEHUB_E2E_OBJECTS!, `hub-backups-${Date.now()}`);
  const appSetting = (value: Json) => request.put("/api/scopes/app/settings/backup_destination", { headers: c.headers, data: { value } });
  try {
    await openApp(page, c);
    await openConfiguration(page);
    const backup = await openConfigNode(page, "backup");
    // the explanation: what a whole-hub backup is, its default, who sets it
    await backup.getByTestId("help-backup_destination").click();
    const help = backup.getByTestId("help-backup_destination-text");
    await expect(help).toContainText("the entire database and every stored object");
    await expect(help).toContainText("kodehub restore");
    await expect(help).toContainText("Default: none");
    await expect(help).toContainText("stored encrypted and never shown again");
    await page.keyboard.press("Escape");
    // nothing chosen yet: no whole-hub backup can be asked for
    await expect(backup.getByTestId("backup-destination-kind")).toHaveValue("storage");
    await expect(backup.getByTestId("hub-backup-now")).toHaveCount(0);

    // an S3 destination asks for its keys; a folder for an absolute path
    await backup.getByTestId("backup-destination-kind").selectOption("s3");
    await expect(backup.getByTestId("backup-destination-endpoint")).toBeVisible();
    await expect(backup.getByTestId("backup-destination-secret")).toBeVisible();
    await expect(backup.getByTestId("save-backup_destination")).toBeDisabled();
    await expect(page.locator('input[type="password"]')).toHaveCount(0);
    await backup.getByTestId("backup-destination-kind").selectOption("folder");
    await backup.getByTestId("backup-destination-path").fill("relative/path");
    await expect(backup.getByTestId("save-backup_destination")).toBeDisabled();
    await backup.getByTestId("backup-destination-path").fill(folder);
    await backup.getByTestId("save-backup_destination").click();
    await expect.poll(async () => (await get(request, c, "/api/backups")).destination).toEqual({ kind: "folder", path: folder });

    // back the whole hub up now: a dated folder with a manifest, every collection and the objects
    await expect(backup.getByTestId("last-hub-backup")).toContainText("No whole-hub backup has been made yet");
    await backup.getByTestId("hub-backup-now").click();
    await expect(backup.getByTestId("last-hub-backup")).toContainText("Last whole-hub backup", { timeout: 120_000 });
    await expect(backup.getByTestId("last-hub-backup")).toContainText(folder);
    const runs = fs.readdirSync(folder).filter((d) => d.startsWith("hub-"));
    expect(runs.length).toBe(1);
    const manifest = JSON.parse(fs.readFileSync(path.join(folder, runs[0], "manifest.json"), "utf8"));
    expect(manifest.collections.length).toBeGreaterThan(20);
    expect(manifest.collections.map((x: Json) => x.name)).toEqual(expect.arrayContaining(["projects", "users", "settings", "schedules"]));
    for (const col of manifest.collections.slice(0, 5)) expect(fs.existsSync(path.join(folder, runs[0], "db", `${col.name}.json`)), col.name).toBe(true);
    const status = await get(request, c, "/api/backups");
    expect(status.last_hub_backup.collections).toBe(manifest.collections.length);

    // the schedule of kind backup drives it: the node's interval is that schedule's
    await backup.getByTestId("input-db_backup_hours").fill("6");
    await backup.getByTestId("save-db_backup_hours").click();
    await expect.poll(async () => (await settings(request, c)).db_backup_hours.value).toBe(6);

    // a secret is sealed when stored, and no reader of the settings is shown it
    const s3 = await appSetting({ kind: "s3", endpoint: "http://127.0.0.1:9", bucket: "b", access_key: "AK", secret_key: "do-not-show-this" });
    expect(s3.ok(), await s3.text()).toBeTruthy();
    for (const url of ["/api/scopes/app/settings", `/api/scopes/project:${c.project}/settings`, "/api/backups"]) {
      const text = JSON.stringify(await get(request, c, url));
      expect(text, url).not.toContain("do-not-show-this");
      expect(text, url).not.toContain("ciphertext");
    }
    expect((await get(request, c, "/api/backups")).destination).toEqual({ kind: "s3", endpoint: "http://127.0.0.1:9", bucket: "b", access_key: "AK", has_secret: true });
  } finally {
    // other tests run with the default: no whole-hub backups
    const reset = await appSetting({ kind: "storage" });
    expect(reset.ok(), await reset.text()).toBeTruthy();
  }
});

test("O-7 O-8 workers, platforms and the required worker are set and explained on the External agents node", async ({ page, request }) => {
  const c = await newProject(request, "S7 workers", { contexts: ["Web System"] });
  await openApp(page, c);
  await openConfiguration(page);
  const mcp = await openConfigNode(page, "mcp");
  // the limits of what can run where are said in the UI
  await expect(mcp.getByTestId("platform-limits")).toContainText("This cluster (Kind) runs Linux containers only");
  await expect(mcp.getByTestId("platform-limits")).toContainText("Windows tests need a Windows node");
  await expect(mcp.getByTestId("platform-limits")).toContainText("macOS results are reported from outside");
  await mcp.getByTestId("help-workers").click();
  const help = mcp.getByTestId("help-workers-text");
  await expect(help).toContainText("holds no database or storage credential");
  await expect(help).toContainText("a release target passes only with a passing result from its own platform");
  await expect(help).toContainText("complete only after a passing result from each");
  await expect(help).toContainText("who reported it, the platform and the hash of what was built");
  await page.keyboard.press("Escape");

  // a new agent user is made a worker, and can then be the required worker
  const name = `CI on a Mac ${Date.now()}`;
  await mcp.getByTestId("external-agent-name").fill(name);
  await mcp.getByRole("button", { name: "Add", exact: true }).click();
  let agent: Json;
  await expect.poll(async () => {
    agent = (await get(request, c, "/api/agent-users")).find((a: Json) => a.display_name === name);
    return !!agent;
  }).toBe(true);
  const required = mcp.getByTestId("input-required_worker");
  await expect(required.locator("option", { hasText: name })).toHaveCount(0);
  await mcp.getByTestId(`agent-worker-${agent.key}`).click();
  await expect.poll(async () => (await get(request, c, "/api/agent-users")).find((a: Json) => a.key === agent.key).worker).toBe(true);
  await expect(required.locator("option", { hasText: name })).toHaveCount(1);
  await mcp.getByTestId("help-required_worker").click();
  await expect(mcp.getByTestId("help-required_worker-text")).toContainText("only when every test in it has a passing result reported by that worker");
  await expect(mcp.getByTestId("help-required_worker-text")).toContainText("Default: none");
  await page.keyboard.press("Escape");
  await required.selectOption({ label: name });
  await expect.poll(async () => (await settings(request, c)).required_worker).toEqual(expect.objectContaining({ value: `remote_agents/${agent.key}`, source: `project:${c.project}` }));
  await expect(required).toHaveValue(`remote_agents/${agent.key}`);

  // an agent with nothing accepted: rolling its work back says so and changes nothing
  await mcp.getByTestId(`agent-rollback-${agent.key}`).click();
  await expect(page.locator(".toast", { hasText: "Nothing to roll back" })).toBeVisible();
  expect((await get(request, c, "/api/rollbacks")).rollbacks).toEqual([]);
  await expect(mcp.getByTestId(`agent-suspended-${agent.key}`)).toHaveCount(0);

  // back to none
  await required.selectOption("");
  await expect.poll(async () => (await settings(request, c)).required_worker.value).toBe("");
});

test("H-23 H-13 the guardrail settings are on the project node, with the limits the server enforces", async ({ page, request }) => {
  const c = await newProject(request, "S7 guardrails", { contexts: ["Web System"] });
  const limits = (await get(request, c, "/api/guardrails")).limits;
  expect(limits).toEqual(expect.objectContaining({ agent_rate_limit: 600, agent_write_quota: 2000, circuit_breaker_failures: 3, circuit_breaker_window_minutes: 60, rollback_mode: "flag", negotiation_rounds: 2 }));
  await openApp(page, c);
  await openConfiguration(page);
  const proj = await openConfigNode(page, "project");
  for (const key of ["agent_rate_limit", "agent_write_quota", "circuit_breaker_failures", "circuit_breaker_window_minutes", "rollback_mode", "negotiation_rounds"]) {
    const row = proj.getByTestId(`setting-${key}`);
    await expect(row, key).toBeVisible();
    expect(PROJECT_SETTINGS.find((d) => d.key === key)!.advanced, key).toBe(true);
  }
  // negotiation: two rounds at most, then priority decides; no model
  const rounds = proj.getByTestId("setting-negotiation_rounds");
  await expect(rounds).toContainText("before the higher-priority work item goes first");
  await rounds.getByTestId("help-negotiation_rounds").click();
  await expect(rounds.getByTestId("help-negotiation_rounds-text")).toContainText("No model is asked");
  await page.keyboard.press("Escape");
  await rounds.getByTestId("input-negotiation_rounds").fill("3");
  await expect(rounds.getByTestId("error-negotiation_rounds")).toHaveText("at most 2");
  await expect(rounds.getByTestId("save-negotiation_rounds")).toBeDisabled();
  await rounds.getByTestId("input-negotiation_rounds").fill("1");
  await rounds.getByTestId("save-negotiation_rounds").click();
  await expect.poll(async () => (await settings(request, c)).negotiation_rounds.value).toBe(1);
  // rollback: keep and retest (default) or put back too
  const mode = proj.getByTestId("setting-rollback_mode");
  await expect(mode.locator("option")).toHaveText(["Keep later changes, flag and retest them", "Put later changes back too"]);
  await expect(mode.getByTestId("input-rollback_mode")).toHaveValue("flag");
  await mode.getByTestId("input-rollback_mode").selectOption("revert");
  await expect.poll(async () => (await settings(request, c)).rollback_mode.value).toBe("revert");
  // the circuit breaker
  const breaker = proj.getByTestId("setting-circuit_breaker_failures");
  await breaker.getByTestId("input-circuit_breaker_failures").fill("5");
  await breaker.getByTestId("save-circuit_breaker_failures").click();
  await expect.poll(async () => (await get(request, c, "/api/guardrails")).limits.circuit_breaker_failures).toBe(5);
});

test("H-19 H-20 accepted work is rolled back from its card, and the rollback is a stop on the time slider", async ({ page, request }) => {
  const c = await newProject(request, "S7 rollback", {}, true);
  // a requirement edit: the recorded agents plan, write, review and test it, and it is accepted
  const reqs: Json = await get(request, c, "/api/requirements");
  const r1 = reqs.requirements.find((r: Json) => /generic-failure/.test(r._key));
  const edge = await request.post(`/api/requirements/${r1._key}/edge_cases`, { headers: c.headers, data: {
    description: "A locked account must also return invalid_credentials",
    input: { username: "alice", password: "correct horse", locked: true }, expected: "invalid_credentials",
  } });
  expect(edge.ok(), await edge.text()).toBeTruthy();
  let item = "";
  await expect.poll(async () => {
    const all: Json[] = await get(request, c, "/api/proposals");
    const planned = all.find((p) => p.state === "planned");
    if (planned) await request.post(`/api/work-items/${planned._key}/proposal/approve`, { headers: c.headers, data: { by: "human" } });
    const done = all.find((p) => p.state === "accepted" && Object.keys(p.accepted_versions ?? {}).length > 0);
    item = done?._key ?? "";
    return !!done;
  }, { timeout: 280_000, intervals: [2000] }).toBe(true);
  const before = (await get(request, c, "/api/timeline")).events as Json[];
  expect(before.some((e) => e.kind === "rollback")).toBe(false);

  await openApp(page, c);
  await page.getByTestId("tab-map").click();
  await page.getByTestId("tab-work").click();
  const card = page.getByTestId(`proposal-${item}`);
  await expect(card).toHaveAttribute("data-state", "accepted");
  await expect(card.getByTestId("cs-rolled-back")).toHaveCount(0);
  await card.getByTestId("cs-rollback").click();
  await expect(card.getByTestId("cs-rolled-back")).toBeVisible({ timeout: 60_000 });
  await expect(card.getByTestId("cs-rollback")).toHaveCount(0);

  // what happened: recorded, with who did it and what was flagged for retest
  const list = await get(request, c, "/api/rollbacks");
  expect(list.rollbacks.length).toBe(1);
  const rb = list.rollbacks[0];
  expect(rb.work_items).toEqual([item]);
  expect(rb.mode).toBe("flag");
  expect(rb.by).toMatch(/^users\//);
  expect(rb.reverted.length + rb.removed.length).toBeGreaterThan(0);
  // it is a stop on the time slider, after the change it undid
  const events = (await get(request, c, "/api/timeline")).events as Json[];
  const accept = events.findIndex((e) => e.kind === "accept" && e.key === item);
  const stop = events.findIndex((e) => e.kind === "rollback");
  expect(events[accept].rolled_back).toBe(true);
  expect(stop).toBeGreaterThan(accept);
  const slider = page.getByTestId("time-slider");
  await expect(slider.locator(".stop.rollback")).toHaveCount(1);
  await expect(slider.getByTestId(`time-stop-${stop}`)).toHaveClass(/rollback/);
  await expect(slider.getByTestId(`time-stop-${stop}`).locator(".tip")).toContainText("Rollback");
  await expect(slider.getByTestId(`time-stop-${accept}`).locator(".tip")).toContainText("(rolled back)");
  // and it is listed on the External agents node
  await openConfiguration(page);
  const mcp = await openConfigNode(page, "mcp");
  await expect(mcp.getByTestId("rollback-row")).toHaveCount(1);
  await expect(mcp.getByTestId("rollback-row")).toContainText("dependants flagged");
});
