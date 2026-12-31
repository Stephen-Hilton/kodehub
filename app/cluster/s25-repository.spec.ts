// New project → From a Git repository (D-191), on the deployed hub: a container of the cluster
// reads a real, public repository.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { shot, signIn, token } from "./session";

test("a public repository on GitHub becomes a project", async ({ page }) => {
  test.setTimeout(300_000);
  const auth = { authorization: `Bearer ${token}` };
  const name = `Import check ${Date.now()}`;
  const made = async () => ((await (await page.request.get("/api/projects", { headers: auth })).json()) as { id: string; name: string }[]).find((p) => p.name === name)?.id;
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("project-switch").selectOption("__all");
  await page.getByTestId("new-project").click();
  await page.getByTestId("new-from-git").click();
  await page.getByTestId("repo-url").fill("github.com/Stephen-Hilton/etchy");
  await page.getByTestId("repo-read").click();
  const review = page.getByTestId("repo-review");
  await expect(review).toBeVisible({ timeout: 180_000 });
  await expect(review.getByTestId("repo-component-engine")).toBeVisible();
  await shot(page, "s25-review.png");
  await review.getByTestId("repo-name").fill(name);
  try {
    await page.getByTestId("repo-create").click();
    // the form closes once the project is complete, and the page opens it
    await expect(review).toHaveCount(0, { timeout: 120_000 });
    const id = (await made())!;
    expect(id).toBeTruthy();
    // signIn puts the test project back at every load: this one, from here on
    await page.addInitScript((p) => localStorage.setItem("kodehub.project", p), id);
    await page.goto("/");
    await expect(page.getByTestId("project-switch").locator("option:checked")).toHaveText(name);
    const map = JSON.stringify(await (await page.request.get("/api/map", { headers: { ...auth, "x-kodehub-project": id } })).json());
    for (const n of ["engine", "catalog", "ptable"]) expect(map).toContain(`"${n}"`);
    expect(map).not.toContain("unmapped imported code");
    for (const n of ["README.md", "LICENSE", "src-tauri/Cargo.lock"]) expect(map).toContain(`"${n}"`);
    // the files Kodehub writes out are GitHub's: the same Git tree, so every path, mode and byte
    const H = { ...auth, "x-kodehub-project": id };
    const check = await (await page.request.get("/api/releases/current/source?check=true", { headers: H })).json();
    expect(check).toMatchObject({ changed: [], problems: [] });
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "kh-src-"));
    try {
      const git = (cwd: string, ...a: string[]) => execFileSync("git", ["-c", "core.autocrlf=false", "-c", "core.excludesFile=/dev/null", ...a], { cwd }).toString().trim();
      const out = path.join(dir, "out");
      fs.mkdirSync(out);
      fs.writeFileSync(path.join(dir, "src.tar"), await (await page.request.get("/api/releases/current/source", { headers: H })).body());
      execFileSync("tar", ["-xf", "../src.tar"], { cwd: out });
      git(dir, "clone", "--depth", "1", "-q", "https://github.com/Stephen-Hilton/etchy", "hub");
      git(out, "init", "-q", `--object-format=${git(path.join(dir, "hub"), "rev-parse", "--show-object-format")}`);
      git(out, "add", "-A", "-f");
      expect(git(out, "write-tree")).toBe(git(path.join(dir, "hub"), "rev-parse", "HEAD^{tree}"));
    } finally { fs.rmSync(dir, { recursive: true, force: true }); }
    await page.waitForTimeout(2500);
    await shot(page, "s25-design.png");
  } finally {
    const id = await made();
    if (id) await page.request.delete(`/api/projects/${id}`, { headers: auth });
  }
});
