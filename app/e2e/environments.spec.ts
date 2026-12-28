// Groups of environments (D-190): set up on the Configuration graph, deployed from Releases.
import { expect, test, type Page } from "@playwright/test";
import { sessionToken } from "./auth";

const SHOTS = "../.kode/e2e/shots";
type N = { id: string; parent?: string; x: number; y: number };
const nodes = (page: Page) => page.evaluate(() => {
  const c = (window as unknown as { __kodehubConfigCy?: { nodes: () => { map: <T>(f: (n: { id: () => string; data: (k: string) => string; renderedBoundingBox: () => { x1: number; x2: number; y1: number }; isParent: () => boolean; renderedPosition: () => { x: number; y: number } }) => T) => T[] }; container: () => HTMLElement } }).__kodehubConfigCy;
  if (!c) return [] as N[];
  const b = c.container().getBoundingClientRect();
  return c.nodes().map((n) => { const r = n.renderedBoundingBox(), p = n.renderedPosition(); return { id: n.id(), parent: n.data("parent"), x: b.left + (n.isParent() ? (r.x1 + r.x2) / 2 : p.x), y: b.top + (n.isParent() ? r.y1 + 9 : p.y) }; });
});
async function open(page: Page, id: string) {
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await nodes(page)).some((n) => n.id === id)).toBe(true);
  await page.waitForTimeout(400);
  const n = (await nodes(page)).find((x) => x.id === id)!;
  await page.mouse.click(n.x, n.y);
}

test("groups nest, share scripts, and roll out in their order; one machine of your own is enough too", async ({ page, request }) => {
  const token = await sessionToken(request);
  const headers = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const id = (await (await request.post("/api/projects", { headers, data: { name: `Rollout ${Date.now()}`, description: "x" } })).json()).id as string;
  const H = { ...headers, "x-kodehub-project": id };
  const envs = async () => (await request.get("/api/environments", { headers: H })).json();
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); if (!sessionStorage.getItem("s")) { sessionStorage.setItem("s", "1"); localStorage.setItem("kodehub.screen", "configuration"); } }, [token, id]);
  await page.setViewportSize({ width: 1600, height: 1000 });
  page.on("dialog", (d) => d.accept());
  await page.goto("/");

  await test.step("any names: start again from one place", async () => {
    await open(page, "environments");
    const box = page.getByTestId("environments-body");
    await box.getByTestId("env-add-name").fill("My Laptop Directory");
    await box.getByTestId("env-add-last").click();
    await expect(box.getByTestId("env-row-My Laptop Directory")).toBeVisible();
    for (const e of ["dev", "test", "qa", "preprod", "prod"]) { await box.getByTestId(`env-remove-${e}`).click(); await expect(box.getByTestId(`env-row-${e}`)).toHaveCount(0); }
    await expect(box.getByTestId("env-remove-My Laptop Directory")).toBeDisabled();
    expect((await envs())[0]).toMatchObject({ name: "My Laptop Directory", entry: true });
  });

  await test.step("a group with groups in it", async () => {
    const box = page.getByTestId("environments-body");
    const add = async (name: string, kind: string, into?: string) => {
      await box.getByTestId("env-add-name").fill(name);
      await box.getByTestId("env-add-kind").selectOption(kind);
      if (into) await box.getByTestId("env-add-into").selectOption(into);
      await box.getByTestId("env-add-last").click();
      await expect(box.getByTestId(`env-row-${name}`)).toBeVisible();
    };
    await add("Live", "group");
    await add("P1", "group", "Live"); await add("P2", "group", "Live");
    await add("aws", "one", "P1"); await add("azure", "one", "P1"); await add("office", "one", "P2");
    await page.screenshot({ path: `${SHOTS}/env-list.png` });
    await page.keyboard.press("Escape");
    const at = Object.fromEntries((await nodes(page)).map((n) => [n.id, n.parent]));
    expect(at).toMatchObject({ "env:Live": "environments", "env:P1": "env:Live", "env:aws": "env:P1", "env:office": "env:P2" });
  });

  await test.step("shared scripts, a sign-off, and what must succeed", async () => {
    await open(page, "env:Live");
    await expect(page.getByTestId("check-My Laptop Directory-tests")).toBeChecked();
    await page.getByTestId("check-My Laptop Directory-tests").click();
    await expect(page.getByTestId("check-My Laptop Directory-tests")).not.toBeChecked();
    await page.getByTestId("group-required").selectOption("count");
    await page.getByTestId("group-required-count").selectOption("2");
    await page.getByTestId("scripts-toggle").click();
    await page.getByTestId("script-deploy").fill('test "$KODEHUB_ENVIRONMENT" != azure || exit 5\necho "kodehub: traffic=$KODEHUB_PART/$KODEHUB_PARTS"');
    await page.getByTestId("scripts-save").click();
    await page.getByTestId("deploy-key-secret").fill("not-a-real-deploy-key-42");
    await page.getByTestId("deploy-key-store").click();
    await expect(page.getByTestId("deploy-key-stored")).toBeVisible();
    await expect.poll(async () => (await nodes(page)).some((n) => n.id.startsWith("cred:"))).toBe(true);
    await page.screenshot({ path: `${SHOTS}/env-group.png` });
    await expect.poll(async () => (await envs()).find((e: { name: string }) => e.name === "aws").scripts_in_force).toEqual({ deploy: "Live" });
    await open(page, "env:office");
    await expect(page.getByTestId("env-scripts")).toContainText("Deploy · run in a throwaway container");
    await page.getByTestId("env-signoff").click();
    await expect.poll(async () => (await envs()).find((e: { name: string }) => e.name === "office").requires_human_approval).toBe(true);
    await page.keyboard.press("Escape");
    await page.waitForTimeout(400);
    await page.screenshot({ path: `${SHOTS}/env-graph.png` });
  });

  await test.step("an agent's script waits for a person, who puts it to use", async () => {
    await request.post("/api/environments/Live/scripts", { headers: H, data: { step: "after", script: "echo checked" } });
    await open(page, "env:Live");
    await expect(page.getByTestId("script-proposed-after")).toContainText("echo checked");
    await page.getByTestId("script-use-after").click();
    await expect(page.getByTestId("script-proposed-after")).toHaveCount(0);
    expect((await envs()).find((e: { name: string }) => e.name === "Live").setup.scripts.after).toBe("echo checked");
  });

  await test.step("deploy: the group goes in order, waits for the sign-off, and succeeds without azure", async () => {
    await page.keyboard.press("Escape");
    await page.getByTestId("tab-releases").click();
    await page.locator("[data-testid^=releases-row-]").first().click();
    await page.getByTestId("release-lightbox").locator("[data-testid^=deploy-]").click();
    await expect(page.getByTestId("releases-env-My Laptop Directory")).toContainText("0.1.0");
    await page.keyboard.press("Escape");
    await page.getByTestId("releases-env-open-Live").click();
    const box = page.getByTestId("env-lightbox");
    await box.getByTestId("promote-Live").click();
    await expect(box.getByTestId("deployment-P1")).toHaveAttribute("data-state", "failed", { timeout: 60_000 });
    await expect(box.getByTestId("deployment-office")).toHaveAttribute("data-state", "awaiting_approval");
    await page.screenshot({ path: `${SHOTS}/env-rollout.png` });
    await box.getByTestId("approve-office").click();
    // aws and office: the two it needs
    await expect(box.getByTestId("deployment-Live")).toHaveAttribute("data-state", "succeeded", { timeout: 60_000 });
    await expect(box.getByTestId("env-Live-release")).toHaveText("0.1.0");
    await box.getByTestId("deployment-aws").getByRole("button").first().click();
    await expect(box.getByTestId("deployment-aws").getByTestId("deployment-values")).toContainText("1/2");
    await page.screenshot({ path: `${SHOTS}/env-done.png` });
  });
});
