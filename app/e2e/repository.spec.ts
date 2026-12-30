// New project → From a Git repository (D-191): read, look over the layout, change it, create.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { sessionToken } from "./auth";

test("a repository becomes a project with the layout the person agreed to", async ({ page, request }) => {
  test.setTimeout(60_000);
  const dir = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "kh-repo-")), "usb-maker");
  const w = (f: string, s: string) => { fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true }); fs.writeFileSync(path.join(dir, f), s); };
  w("README.md", "# USB maker\n\nMakes a **boot drive**.\n");
  w("package.json", "{\"name\": \"usb\"}");
  w("index.html", "<p>hi</p>");
  w("src/main.js", "export const go = 1;\n");
  w("native/Cargo.toml", "[package]\nname = \"native\"\nversion = \"0.1.0\"\n");
  w("native/src/lib.rs", "pub fn start() -> u32 { 1 }\n");
  w("native/src/disk.rs", "//! Lists the drives.\npub fn drives() -> u32 { 2 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn some() { assert_eq!(super::drives(), 2); }\n}\n");
  fs.symlinkSync("/etc/hosts", path.join(dir, "leak.js"));
  const git = (...a: string[]) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.invalid", ...a], { cwd: dir });
  git("init", "-q", "-b", "main"); git("add", "."); git("commit", "-qm", "x");

  const token = await sessionToken(request);
  await page.addInitScript((t) => localStorage.setItem("kodehub.session", t), token);
  await page.goto("/");
  await page.getByTestId("project-switch").selectOption("__all");
  await expect(page.getByTestId("projects-screen")).toBeVisible();
  await page.getByTestId("new-project").click();
  await page.getByTestId("new-from-git").click();
  await page.getByTestId("repo-url").fill("http://example.com/a/b");
  await page.getByTestId("repo-read").click();
  await expect(page.getByTestId("repo-error")).toContainText("https");
  await page.getByTestId("repo-url").fill(`file://${dir}`);
  await page.getByTestId("repo-read").click();

  const review = page.getByTestId("repo-review");
  await expect(review.getByTestId("repo-description")).toHaveValue("Makes a boot drive.");
  await expect(review).toContainText("1 test");
  await expect(review.getByTestId("repo-component-disk").getByLabel("What disk is")).toHaveValue("Lists the drives.");
  await page.screenshot({ path: "../.kode/e2e/shots/repo-review.png", fullPage: true });
  await review.getByTestId("repo-name").fill(`USB maker ${Date.now()}`);
  // a name used twice stops it; then join, rename and put in another context
  await review.getByTestId("repo-component-disk").getByLabel("Component name").fill("Native");
  await expect(page.getByTestId("repo-create")).toBeDisabled();
  await review.getByTestId("repo-component-Native").getByLabel("Component name").fill("drives");
  await review.getByLabel("Move or join native configuration").selectOption({ label: "usb-maker configuration" });
  await expect(review.getByTestId("repo-component-native configuration")).toHaveCount(0);
  await review.getByLabel("Context of native").fill("Engine");
  await page.getByTestId("repo-create").click();
  await expect(page.getByTestId("repo-review")).toHaveCount(0);

  const id = (await page.evaluate(() => localStorage.getItem("kodehub.project")))!;
  const H = { authorization: `Bearer ${token}`, origin: "http://localhost:1431", "x-kodehub-project": id };
  const map = JSON.stringify(await (await request.get("/api/map", { headers: H })).json());
  for (const n of ["drives", "Engine", "usb-maker configuration", "native"]) expect(map).toContain(`"${n}"`);
  expect(map).not.toContain("unmapped imported code");
  expect(map).not.toContain("localhost");
  const set = await (await request.get(`/api/scopes/project:${id}/settings`, { headers: H })).json();
  expect(set.resolved.hub_runs.value).toEqual({ testing: false, build_release: false, agent_roles: [] });
  // what was read is used once
  expect((await request.delete(`/api/projects/${id}`, { headers: H })).ok()).toBe(true);
});
