// The test account's session and project on the deployed hub, and screenshots of what it shows.
import { expect, type Page } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const dir = path.resolve(here, "../../.kode/cluster-ui");
export const token = fs.readFileSync(path.join(dir, "session"), "utf8").trim();
export const project = fs.readFileSync(path.join(dir, "project"), "utf8").trim();
export const shots = path.resolve(here, "../../.kode/cluster-ui/shots");

/** Sign the page in, on the test project, before the application loads. */
export async function signIn(page: Page, opts: { project?: boolean } = {}) {
  await page.addInitScript(([t, p]) => {
    localStorage.setItem("kodehub.session", t);
    if (p) localStorage.setItem("kodehub.project", p);
  }, [token, opts.project === false ? "" : project]);
}

/** A screenshot once nothing on the page is still moving. */
export async function shot(page: Page, name: string) {
  fs.mkdirSync(shots, { recursive: true });
  await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => {
    const t = a.effect?.getComputedTiming();
    return t && t.iterations !== Infinity;
  }).map((a) => a.finished.catch(() => undefined))));
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(shots, name) });
}

export const api = (page: Page, p: string) =>
  page.request.get(p, { headers: { authorization: `Bearer ${token}`, "x-kodehub-project": project } });
export { expect };

/** The test account's password (for the password-change check, which puts it back). */
export const password = fs.readFileSync(path.join(dir, "password"), "utf8").trim();
