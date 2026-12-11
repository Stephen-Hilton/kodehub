// Build spec A7 in the UI (plan step S5, criterion 4): the object store is chosen on the
// Configuration graph, by the system admin, and the running storage service follows at once.
// The e2e hub runs as deployed: every call in this file (and every other spec) goes through
// core-gateway, and objects go to a storage service with an "object store in the cluster"
// beside it (app/playwright.config.ts).
import { expect, test, type Page } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";
import { sessionToken } from "./auth";

const objects = process.env.KODEHUB_E2E_OBJECTS!;
const ORCHESTRATOR = "http://127.0.0.1:7988";

const openCfg = async (page: Page, label: string) => {
  await page.locator(".config-index button", { hasText: new RegExp(`^${label}$`) }).first().focus();
  await page.keyboard.press("Enter");
};

/** Every file under a directory (relative paths). */
function files(dir: string): string[] {
  if (!fs.existsSync(dir)) return [];
  return fs.readdirSync(dir, { recursive: true, withFileTypes: true }).filter((e) => e.isFile()).map((e) => path.relative(dir, path.join(e.parentPath, e.name)));
}

const nodeText = (page: Page) => page.evaluate(() => {
  const c = (window as unknown as { __kodehubConfigCy?: import("cytoscape").Core }).__kodehubConfigCy;
  return c ? String(c.getElementById("storage").data("text") ?? "") : "";
});

test("the hub is reached only through its gateway", async ({ request }) => {
  const token = await sessionToken(request);
  // through the gateway: signed in
  const me = await request.get("/api/me", { headers: { authorization: `Bearer ${token}` } });
  expect(me.ok(), await me.text()).toBeTruthy();
  // straight to the orchestrator: refused, valid session or not
  const direct = await request.get(`${ORCHESTRATOR}/api/me`, { headers: { authorization: `Bearer ${token}` } });
  expect(direct.status()).toBe(401);
  expect((await direct.json()).kind).toBe("gateway_required");
  // and without a credential the gateway itself says no
  const anon = await request.get("/api/map");
  expect(anon.status()).toBe(401);
  expect((await anon.json()).kind).toBe("unauthorized");
});

test("the system admin chooses the object store on the Configuration graph", async ({ page, request }) => {
  const token = await sessionToken(request);
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const created = await request.post("/api/projects", { headers, data: { name: `Object store ${Date.now()}` } });
  expect(created.ok(), await created.text()).toBeTruthy();
  const project: string = (await created.json()).id;
  headers["x-kodehub-project"] = project;
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [token, project]);
  // start from the default, whatever an earlier run of this spec left
  await request.put("/api/object-store", { headers, data: { store: "local" } });

  await page.goto("/");
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();

  // a node on the graph says where objects are kept
  await expect.poll(() => nodeText(page)).toContain("Object store");
  await expect.poll(() => nodeText(page)).toContain("this hub's disk");
  await openCfg(page, "Object store");
  const body = page.getByTestId("object-store");
  await expect(body).toBeVisible();
  await expect(page.getByTestId("object-store-live")).toContainText("this hub's disk");
  const select = page.getByTestId("object-store-select");
  await expect(select).toHaveValue("local");
  await expect(select).toBeEnabled();
  await expect(select.locator("option")).toHaveText(["This hub's own disk", "The object store in this cluster (SeaweedFS)", "Your own S3 bucket"]);
  // the setting explains itself (C1.5)
  await page.getByTestId("help-object_store").click();
  await expect(page.getByText("The change takes effect at once, with no restart.", { exact: false })).toBeVisible();
  await page.keyboard.press("Escape");
  await openCfg(page, "Object store");

  // a backup now lands on the storage service's own disk
  const backup = async () => { const r = await request.post("/api/backups", { headers }); expect(r.ok(), await r.text()).toBeTruthy(); };
  const of = (where: string) => files(path.join(objects, where)).filter((f) => f.includes(project));
  await backup();
  expect(of("disk").length).toBeGreaterThan(0);
  expect(of("cluster")).toEqual([]);
  const onDisk = of("disk").length;

  // choose the object store in the cluster: no restart, the next object goes there
  await select.selectOption("seaweedfs");
  await expect(page.getByTestId("object-store-s3")).toHaveCount(0);
  await page.getByTestId("object-store-save").click();
  await expect(page.getByTestId("object-store-live")).toContainText("in this cluster");
  await expect.poll(() => nodeText(page)).toContain("in this cluster");
  await backup();
  expect(of("cluster").length).toBeGreaterThan(0);
  expect(of("disk").length, "nothing new on the disk").toBe(onDisk);

  // your own S3 bucket: its fields appear; the secret is masked text, never a password field
  await select.selectOption("s3");
  await expect(page.getByTestId("object-store-s3")).toBeVisible();
  await expect(page.getByTestId("object-store-save")).toBeDisabled();
  const secret = page.getByTestId("object-store-secret");
  await expect(secret).toHaveAttribute("type", "text");
  await expect(secret).toHaveAttribute("autocomplete", "off");
  expect(await secret.evaluate((e) => getComputedStyle(e).getPropertyValue("-webkit-text-security"))).toBe("disc");
  await page.getByTestId("object-store-url").fill("http://127.0.0.1:9");
  await page.getByTestId("object-store-bucket").fill("acme-kodehub");
  await page.getByTestId("object-store-access-key").fill("AKIAEXAMPLE");
  await secret.fill("s3-very-secret");
  await expect(page.getByTestId("object-store-save")).toBeEnabled();
  // a bucket that cannot be reached is refused, in words, and nothing changes
  await page.getByTestId("object-store-save").click();
  await expect(page.getByTestId("object-store-error")).toContainText("object store");
  await expect(page.getByTestId("object-store-error")).not.toContainText("s3-very-secret");
  await expect(page.getByTestId("object-store-live")).toContainText("in this cluster");
  const now = await (await request.get("/api/object-store", { headers })).json();
  expect(now.chosen.store).toBe("seaweedfs");
  expect(now.live.store).toBe("seaweedfs");
  expect(JSON.stringify(now)).not.toContain("s3-very-secret");

  // back to the disk, also at once; what went to the cluster's store is still there
  await select.selectOption("local");
  await page.getByTestId("object-store-save").click();
  await expect(page.getByTestId("object-store-live")).toContainText("this hub's disk");
  await expect.poll(() => nodeText(page)).toContain("this hub's disk");
  await backup();
  expect(of("disk").length).toBeGreaterThan(onDisk);
  expect(of("cluster").length).toBeGreaterThan(0);
});

test("someone who is not the system admin sees the object store but cannot change it", async ({ page, request }) => {
  await sessionToken(request); // the first account (the system admin) exists
  const user = { username: `viewer${Date.now()}`, password: "password123", display_name: "Viewer" };
  const reg = await request.post("/api/auth/register", { data: user });
  expect(reg.ok(), await reg.text()).toBeTruthy();
  const token: string = (await reg.json()).token;
  const headers = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const created = await request.post("/api/projects", { headers, data: { name: `Viewer ${Date.now()}` } });
  expect(created.ok(), await created.text()).toBeTruthy();
  const project: string = (await created.json()).id;
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [token, project]);
  await page.goto("/");
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  await expect.poll(() => nodeText(page)).toContain("this hub's disk");
  // (the overlay opens once the graph has drawn the node; retry the keyboard open until it has)
  await expect(async () => {
    await openCfg(page, "Object store");
    await expect(page.getByTestId("object-store")).toBeVisible({ timeout: 2000 });
  }).toPass();
  await expect(page.getByTestId("object-store-live")).toContainText("this hub's disk");
  await expect(page.getByTestId("object-store-select")).toBeDisabled();
  await expect(page.getByTestId("object-store-save")).toBeDisabled();
  await expect(page.getByTestId("object-store-readonly")).toBeVisible();
  // and the API refuses them too
  const put = await request.put("/api/object-store", { headers, data: { store: "seaweedfs" } });
  expect(put.status()).toBe(400);
  expect((await put.json()).error).toContain("system admin");
});
