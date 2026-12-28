// UI improvements, section 19: Configuration in boxes, and the Admin tab.
import { expect, test, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

type Cy = import("cytoscape").Core;
const nodes = (page: Page) => page.evaluate(() => {
  const c = (window as unknown as { __kodehubConfigCy?: Cy }).__kodehubConfigCy;
  return c ? c.nodes().map((n) => ({ id: n.id(), parent: n.parent().nonempty() ? n.parent().first().id() : null })) : [];
});
const auth = { authorization: `Bearer ${token}`, "x-kodehub-project": project };

test("Configuration: six boxes, who has access, no releases; an environment links to the Releases tab", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("tab-configuration").click();
  await expect.poll(async () => (await nodes(page)).some((n) => n.id.startsWith("user:"))).toBe(true);
  await expect.poll(async () => (await nodes(page)).some((n) => n.id === "ctr:rust")).toBe(true);
  const at = Object.fromEntries((await nodes(page)).map((n) => [n.id, n.parent]));
  expect(at).toMatchObject({ "agent:coding": "agents", mcp: "agents", "ctr:rust": "ephemeral", git: "data", backup: "data", storage: "data", "env:dev": "environments" });
  expect(Object.keys(at).some((i) => i.startsWith("releases"))).toBe(false);
  await shot(page, "s23-boxes.png");
  await page.getByTestId("cfg-env:dev").dispatchEvent("click");
  await expect(page.getByTestId("deployer-kind").first()).toBeVisible();
  await page.getByTestId("env-to-releases").click();
  await page.getByTestId("releases-env-open-dev").click();
  await expect(page.getByTestId("env-lightbox")).toContainText("DEV");
  await shot(page, "s23-env.png");
});

test("Admin: a default of my own reaches my projects, and says where it comes from", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  const me = (await (await page.request.get("/api/me", { headers: auth })).json()).user.key as string;
  const url = `/api/scopes/user:${me}/settings/db_backup_hours`;
  await page.request.delete(url, { headers: auth });
  try {
    await page.getByTestId("tab-admin").click();
    await expect(page.getByTestId("defaults-screen")).toBeVisible();
    await expect.poll(async () => (await nodes(page)).map((n) => n.id)).toContain("backup");
    expect((await nodes(page)).map((n) => n.id)).not.toContain("users");
    await shot(page, "s23-admin.png");
    expect((await page.request.put(url, { headers: auth, data: { value: 7 } })).ok()).toBe(true);
    const got = (await (await page.request.get(`/api/scopes/project:${project}/settings`, { headers: auth })).json()).resolved.db_backup_hours;
    expect(got).toMatchObject({ value: 7, source: `user:${me}` });
  } finally { await page.request.delete(url, { headers: auth }); }
  await page.getByTestId("admin-orgs").click();
  await expect(page.getByTestId("org-create")).toBeVisible();
});
