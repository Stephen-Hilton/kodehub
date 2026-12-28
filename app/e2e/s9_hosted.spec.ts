// Build step S9 (build spec O-12, F-6): "pause all work" set in the web application stops new
// claims and clearing it resumes them, with the orchestration agent acting on the setting;
// and a release is downloaded from its node.
import { expect, test, type Page } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { sessionToken } from "./auth";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

// Open a node of the Configuration graph from the node list. The graph draws after the
// screen appears, so the first press can come too early: press until its overlay is open.
const openCfg = async (page: Page, label: string) => {
  await page.keyboard.press("Escape");
  await expect(page.locator('[data-testid^="cfg-overlay-"]')).toHaveCount(0);
  const chip = page.locator(".config-index button", { hasText: new RegExp(`^${label.replace(/[.+]/g, "\\$&")}$`) }).first();
  await expect(async () => {
    await chip.focus();
    await page.keyboard.press("Enter");
    await expect(page.locator('[data-testid^="cfg-overlay-"]')).toBeVisible({ timeout: 1500 });
  }).toPass({ timeout: 30_000 });
};

test("pause all work stops new claims, clearing it resumes; a release is downloaded", async ({ page, request }) => {
  const token = await sessionToken(request);
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const created = await request.post("/api/projects", { headers, data: { name: `Hosted ${Date.now()}` } });
  expect(created.ok(), await created.text()).toBeTruthy();
  const project: string = (await created.json()).id;
  headers["x-kodehub-project"] = project;
  const seeded = await request.post("/api/seed", { headers, data: { path: path.join(repo, "examples/auth-poc") } });
  expect(seeded.ok(), await seeded.text()).toBeTruthy();
  // work waiting in the queue (no agent of the hub takes it: the e2e hub has no cap for it)
  await request.put(`/api/scopes/project:${project}/settings/agent_caps`, { headers, data: { value: { coding: 0 } } });
  const queued = await request.post("/api/work-items", { headers, data: { agent_type: "coding", kind: "implement", target: "code/s0" } });
  expect(queued.ok(), await queued.text()).toBeTruthy();
  const next = async () => (await (await request.get("/api/workflow/next?agent_type=coding", { headers })).json()).work_item;
  const status = async () => (await request.get(`/api/ops/status?project=${project}`, { headers })).json();
  expect(await next(), "work can be claimed before the pause").not.toBeNull();

  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [token, project]);
  await page.goto("/");
  await expect(page.getByTestId("topnav")).toBeVisible();
  await expect(page.getByTestId("work-paused")).toHaveCount(0);
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();

  // the setting, on the project node, with its explanation
  await openCfg(page, "Project");
  const row = page.getByTestId("setting-pause_all_work");
  await expect(row).toContainText("Pause all work");
  await row.getByTestId("help-pause_all_work").hover();
  await expect(page.getByTestId("help-pause_all_work-text")).toContainText("work already under way finishes");
  await row.getByTestId("help-pause_all_work").hover();
  const box = row.getByTestId("input-pause_all_work");
  await expect(box).not.toBeChecked();

  // a person turns it on: the orchestration agent sees the change and pauses claiming
  // (the box is redrawn from the saved value, so click and then wait for it)
  await box.click();
  await expect(box).toBeChecked();
  await expect(page.getByTestId("work-paused")).toBeVisible();
  await expect(page.getByTestId("work-paused")).toHaveText("Work paused");
  await expect.poll(async () => (await status()).project.paused).toBe(true);
  expect(await next(), "no new work is claimed while paused").toBeNull();
  const log = await (await request.get("/api/ops/actions", { headers })).json();
  const paused = log.find((a: { action: string; params: { scope: string; claiming: string } }) =>
    a.action === "set_claiming" && a.params.scope === `project:${project}` && a.params.claiming === "paused");
  expect(paused, "the action is in the orchestration agent's log").toBeTruthy();
  expect(paused.by).toBe("internal/orchestration-agent");
  // the setting survives a reload, and so does the notice
  await page.reload();
  await expect(page.getByTestId("work-paused")).toBeVisible();

  // cleared: claiming resumes
  await page.getByTestId("tab-configuration").click();
  await openCfg(page, "Project");
  const again = page.getByTestId("input-pause_all_work");
  await expect(again).toBeChecked();
  await again.click();
  await expect(again).not.toBeChecked();
  await expect(page.getByTestId("work-paused")).toHaveCount(0);
  await expect.poll(async () => (await status()).project.claiming).toBe("open");
  expect(await next(), "work is claimed again").not.toBeNull();
  const after = await (await request.get("/api/ops/actions", { headers })).json();
  expect(after.some((a: { action: string; params: { scope: string; claiming: string } }) =>
    a.action === "set_claiming" && a.params.scope === `project:${project}` && a.params.claiming === "resumed")).toBeTruthy();

  // a release is handed back as a download, from its node
  await page.keyboard.press("Escape");
  await page.getByTestId("tab-releases").click();
  await page.getByTestId("releases-row-0.1.0").click();
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.getByTestId("download-0.1.0").click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/-0\.1\.0\.tar$/);
  const file = await download.path();
  const bytes = fs.readFileSync(file);
  expect(bytes.length).toBeGreaterThan(2048);
  const text = bytes.toString("latin1");
  expect(text).toContain("/manifest.json");
  expect(text).toContain("/release.json");
  expect(text).toContain("/source/");
  await expect(page.locator(".toast", { hasText: /Downloaded .*0\.1\.0\.tar/ })).toBeVisible();
});
