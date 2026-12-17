// Build spec A4.2 to A4.4 in the web application: the Git sync node. The sync itself is run
// by the Kodehub CLI (the rules are tested in Rust, crates/kodehub-server/tests/s8_git_sync.rs);
// these tests are what a person sees and sets: the one granularity setting with its six
// levels, the 15-minute timer with its "not recommended" warning, the repository, and what the
// CLI last pushed and pulled.
import { expect, test, type APIRequestContext, type Locator, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { sessionToken } from "./auth";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(__dirname, "../..");
const HUB = "http://127.0.0.1:7989";

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any;
interface Ctx { token: string; project: string; headers: Record<string, string> }

async function newProject(request: APIRequestContext, name: string, seed: boolean): Promise<Ctx> {
  const token = await sessionToken(request);
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const created = await request.post("/api/projects", { headers, data: { name: `${name} ${Date.now()}`, contexts: seed ? [] : ["Web System"] } });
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

const settings = async (request: APIRequestContext, c: Ctx): Promise<Json> => {
  const r = await request.get(`/api/scopes/project:${c.project}/settings`, { headers: c.headers });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).resolved;
};

const G = "__kodehubConfigCy";

async function openConfiguration(page: Page) {
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  await expect.poll(() => page.evaluate((g) => ((window as Json)[g]?.nodes(".k-agent").length ?? 0) as number, G)).toBeGreaterThanOrEqual(8);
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

test("C-9, C-11, C-12 one granularity setting, six levels, and a warning on the timer", async ({ page, request }) => {
  const c = await newProject(request, "S8 sync", false);
  await openApp(page, c);
  await openConfiguration(page);
  const git = await openConfigNode(page, "git");
  await expect(git).toContainText("Git sync");

  // the explanation: who runs it, one commit per sync, complete first, pull makes a work item
  await git.getByTestId("help-git").hover();
  const help = page.getByTestId("help-git-text");
  await expect(help).toContainText("Kodehub's servers never reach into Git");
  await expect(help).toContainText("one sync is one Git commit");
  await expect(help).toContainText("tagged with the release label");
  await expect(help).toContainText("Default: every release, patches included");
  await expect(help).toContainText("becomes a work item");
  await expect(help).toContainText("kodehub sync run");
  await page.keyboard.press("Escape");

  // the default is every release; the six levels are offered and nothing finer than the timer
  const level = git.getByTestId("input-git_sync_granularity");
  await expect(level).toHaveValue("release");
  const offered = await level.locator("option").evaluateAll((os) => os.map((o) => (o as HTMLOptionElement).value));
  expect(offered).toEqual(["major_release", "minor_release", "release", "context", "container", "timer"]);
  await expect(git).not.toContainText(/every change/i);
  // no warning, and no interval, unless the timer is chosen
  await expect(git.getByTestId("git-sync-timer-warning")).toHaveCount(0);
  await expect(git.getByTestId("input-git_sync_timer_minutes")).toHaveCount(0);

  for (const v of ["major_release", "context"]) {
    await level.selectOption(v);
    await expect.poll(async () => (await settings(request, c)).git_sync_granularity.value).toBe(v);
    await expect(git.getByTestId("git-sync-timer-warning")).toHaveCount(0);
  }

  // the timer: the UI warns that it is not recommended
  await level.selectOption("timer");
  await expect.poll(async () => (await settings(request, c)).git_sync_granularity.value).toBe("timer");
  const warning = git.getByTestId("git-sync-timer-warning");
  await expect(warning).toBeVisible();
  await expect(warning).toContainText("Not recommended");
  await expect(warning).toContainText("not named releases or features");

  // 15-minute steps, 15 the minimum: 10 and 20 cannot be saved, 30 can
  const minutes = git.getByTestId("input-git_sync_timer_minutes");
  const save = git.getByTestId("save-git_sync_timer_minutes");
  await expect(minutes).toHaveValue("15");
  for (const bad of ["10", "20", "0", "22.5"]) {
    await minutes.fill(bad);
    await expect(git.getByTestId("git-sync-timer-error")).toContainText("15 is the minimum");
    await expect(save).toBeDisabled();
  }
  // the server refuses them as well, whatever the page does
  for (const bad of [10, 20]) {
    const r = await request.put(`/api/scopes/project:${c.project}/settings/git_sync_timer_minutes`, { headers: c.headers, data: { value: bad } });
    expect(r.status(), `${bad} minutes`).toBe(400);
  }
  await minutes.fill("30");
  await expect(git.getByTestId("git-sync-timer-error")).toHaveCount(0);
  await save.click();
  await expect.poll(async () => (await settings(request, c)).git_sync_timer_minutes.value).toBe(30);

  // the repository: an address and a branch, and never a password
  // …nor a token: the token-only form GitHub accepts is refused like user:password
  const withCredential = ["https://someone:hunter2@example.invalid/a/b.git", "https://ghp_FAKEFAKEFAKEFAKE1234@example.invalid/a/b.git"];
  for (const bad of withCredential) {
    await git.getByTestId("input-git_sync_remote").fill(bad);
    await expect(git.getByTestId("git-sync-remote-error")).toContainText("must not carry a password or token");
    await expect(git.getByTestId("save-git_sync_remote")).toBeDisabled();
  }
  // the server refuses them as well, whatever the page does, and keeps nothing
  for (const bad of withCredential) {
    const r = await request.put(`/api/scopes/project:${c.project}/settings/git_sync_remote`, { headers: c.headers, data: { value: { repo_url: bad, branch: "main" } } });
    expect(r.status(), bad).toBe(400);
    expect((await r.text())).toMatch(/must not carry a password or token/);
  }
  expect((await settings(request, c)).git_sync_remote.value).toBeNull();
  const planned = await request.get(`/api/sync/plan?project=${c.project}`, { headers: c.headers });
  expect(planned.status()).toBe(200);
  expect(await planned.text()).not.toContain("ghp_FAKE");
  await git.getByTestId("input-git_sync_remote").fill("https://example.invalid/a/b.git");
  await expect(git.getByTestId("git-sync-remote-error")).toHaveCount(0);
  await git.getByTestId("input-git_sync_branch").fill("trunk");
  await git.getByTestId("save-git_sync_remote").click();
  await expect.poll(async () => (await settings(request, c)).git_sync_remote.value).toEqual({ repo_url: "https://example.invalid/a/b.git", branch: "trunk" });

  // leaving the timer takes the warning away
  await level.selectOption("release");
  await expect(git.getByTestId("git-sync-timer-warning")).toHaveCount(0);
  await expect(git.getByTestId("git-sync-last-push")).toHaveText("never");
});

test("C-19, C-20 what the CLI pushed and what came back from Git show on the Git sync node", async ({ page, request }) => {
  const c = await newProject(request, "S8 cli", true);
  // a token for the CLI, as a customer makes one
  const agent = await (await request.post("/api/agent-users", { headers: c.headers, data: { name: `sync-${Date.now()}` } })).json();
  const tok = await (await request.post("/api/tokens", { headers: c.headers, data: { agent: agent.key, name: "sync", permission: "write" } })).json();
  expect(tok.token, JSON.stringify(tok)).toBeTruthy();
  const set = await request.put(`/api/scopes/project:${c.project}/settings/git_sync_granularity`, { headers: c.headers, data: { value: "timer" } });
  expect(set.ok(), await set.text()).toBeTruthy();

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "kodehub-sync-"));
  const bare = path.join(tmp, "remote.git");
  const work = path.join(tmp, "work");
  fs.mkdirSync(bare);
  fs.mkdirSync(work);
  const git = (cwd: string, ...args: string[]) =>
    execFileSync("git", ["-c", "user.name=Dev", "-c", "user.email=dev@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8" });
  git(bare, "init", "-q", "--bare", "-b", "main");
  const env: Record<string, string> = {
    PATH: process.env.PATH ?? "", HOME: process.env.HOME ?? "",
    KODEHUB_HOME: path.join(tmp, "home"), KODEHUB_WORKDIR: work,
    KODEHUB_SERVER_URL: HUB, KODEHUB_TOKEN: tok.token, KODEHUB_PROJECT: c.project,
  };
  const kodehub = (...args: string[]) => execFileSync(path.join(repo, "target/debug/kodehub"), args, { cwd: work, env, encoding: "utf8" });

  try {
    // the CLI pushes: one commit in the repository
    const pushed = kodehub("sync", "push", "--remote", bare);
    expect(pushed).toContain("push: timer run -> commit");
    expect(git(bare, "rev-list", "--count", "refs/heads/main").trim()).toBe("1");
    const files = git(bare, "ls-tree", "-r", "--name-only", "refs/heads/main").split("\n");
    expect(files).toContain("README.md");
    expect(files).toContain("src/authentication/auth-service/password-hashing/hash_password.rs");
    const head = git(bare, "rev-parse", "refs/heads/main").trim();

    // a developer commits to the repository; the CLI carries it to Kodehub
    git(tmp, "clone", "-q", bare, "dev");
    const dev = path.join(tmp, "dev");
    const file = path.join(dev, "src/authentication/auth-service/password-hashing/hash_password.rs");
    fs.writeFileSync(file, fs.readFileSync(file, "utf8").replace("{\n", "{\n    // written on GitHub\n"));
    git(dev, "commit", "-q", "-am", "Explain the hasher");
    git(dev, "push", "-q", "origin", "HEAD:main");
    const devHead = git(dev, "rev-parse", "HEAD").trim();
    const pulled = kodehub("sync", "pull", "--remote", bare);
    expect(pulled).toMatch(/-> work item wi-[0-9a-f]+, against release 0\.1\.0/);

    // the Git sync node shows both
    await openApp(page, c);
    await openConfiguration(page);
    const node = await openConfigNode(page, "git");
    await expect(node.getByTestId("input-git_sync_granularity")).toHaveValue("timer");
    await expect(node.getByTestId("git-sync-timer-warning")).toBeVisible();
    await expect(node.getByTestId("git-sync-last-push")).toContainText(`timer run, commit ${head.slice(0, 8)}`);
    await expect(node.getByTestId("git-sync-last-pull")).toContainText(`commit ${devHead.slice(0, 8)} against release 0.1.0, work item wi-`);
    await expect(node.getByTestId("git-sync-status")).toContainText("Waiting");

    // the change from Git is a work item; the code in Kodehub is what it was
    const items: Json[] = await (await request.get("/api/work-items", { headers: c.headers })).json();
    const item = items.find((w) => w.kind === "git_change");
    expect(item, JSON.stringify(items.map((w) => w.kind))).toBeTruthy();
    expect(item.based_on_release).toBe("0.1.0");
    expect(item.title).toContain("Explain the hasher");
    const sym = await (await request.get("/api/symbols/hash_password", { headers: c.headers })).json();
    expect(sym.version.body).not.toContain("written on GitHub");
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
