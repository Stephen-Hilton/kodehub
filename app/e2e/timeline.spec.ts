// The timeline (D-186): a brand-new project, one open release. Expire, drag back, restore.
import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { sessionToken } from "./auth";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
interface Ctx { token: string; project: string; headers: Record<string, string> }

async function newProject(request: APIRequestContext, name: string): Promise<Ctx> {
  const token = await sessionToken(request);
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const created = await request.post("/api/projects", { headers, data: { name: `${name} ${Date.now()}` } });
  expect(created.ok(), await created.text()).toBeTruthy();
  const project: string = (await created.json()).id;
  headers["x-kodehub-project"] = project;
  const seeded = await request.post("/api/seed", { headers, data: { path: path.join(repo, "examples/auth-poc") } });
  expect(seeded.ok(), await seeded.text()).toBeTruthy();
  return { token, project, headers };
}
async function openApp(page: Page, c: Ctx) {
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [c.token, c.project]);
  await page.goto("/");
  await expect(page.getByTestId("topnav")).toBeVisible();
}

type Cy = import("cytoscape").Core;
const labels = (page: Page) => page.evaluate(() => (window as unknown as { __kodehubCy: Cy }).__kodehubCy.nodes().map((n) => n.data("label") as string));
const tap = (page: Page, label: string) => page.evaluate((m) => {
  (window as unknown as { __kodehubCy: Cy }).__kodehubCy.nodes().filter((x) => x.data("label") === m).first().emit("tap");
}, label);

/** Drag the thumb from now to a time, given the times the track runs between. */
async function dragTo(page: Page, share: number) {
  const b = (await page.getByTestId("time-track").boundingBox())!;
  await page.mouse.move(b.x + b.width - 1, b.y + 15);
  await page.mouse.down();
  await page.mouse.move(b.x + b.width * 0.8, b.y + 15, { steps: 4 });
  await expect(page.getByTestId("time-bubble")).toBeVisible();
  await page.mouse.move(b.x + b.width * share, b.y + 15, { steps: 6 });
  await page.mouse.up();
}

test("a node expired in a new project's only release is found on the timeline and restored", async ({ page, request }) => {
  const c = await newProject(request, "Timeline one release");
  const get = async (p: string) => (await (await request.get(p, { headers: c.headers })).json());
  expect((await get("/api/releases")).length).toBe(1);
  await openApp(page, c);
  await page.getByTestId("tab-map").click();
  await expect.poll(() => labels(page)).toContain("hash_password");
  // the timeline is there from the first release on
  await expect(page.getByTestId("time-slider")).toBeVisible();
  expect((await page.getByTestId("time-track").boundingBox())!.width).toBeGreaterThan(900);
  // a little life before the expiry, so that the drag has somewhere to land
  await page.waitForTimeout(4000);

  for (const label of ["hash_password", "password-hashing"]) {
    await tap(page, label);
    const box = page.getByTestId(label === "hash_password" ? "node-overlay" : "design-node-overlay");
    await box.getByTestId("lifecycle-expire").click();
    await expect(box.getByTestId("lifecycle-expire-form")).toContainText("drag the timeline");
    await box.getByTestId("lifecycle-expire-go").click();
    await expect.poll(() => labels(page)).not.toContain(label);
    // the panel that was open on it does not complain that it is gone
    await expect(page.locator(".toast", { hasText: "unknown symbol" })).toHaveCount(0);

    // the last change is the expiry; one step before it, the node is there
    await page.getByTestId("time-prev").click();
    await expect(page.getByTestId("history-banner")).toContainText(`Expired ${label}`);
    await page.getByTestId("time-prev").click();
    await expect.poll(() => labels(page)).toContain(label);
    await tap(page, label);
    const past = page.getByTestId("past-node-overlay");
    await expect(past.getByTestId("past-state")).toContainText("It expired");
    if (label === "hash_password") await expect(past.getByTestId("past-code")).toContainText("hash");
    await past.getByTestId("past-restore").click();
    await expect(page.locator(".toast", { hasText: `${label} is back in the design` })).toBeVisible();
    await page.getByTestId("time-live").click();
    await expect(page.getByTestId("history-banner")).toHaveCount(0);
    await expect.poll(() => labels(page)).toContain(label);
    await expect.poll(() => labels(page)).toContain("hash_password");
  }

  // dragging: to a moment between the seed and the first expiry, then to before anything
  const line = await get("/api/timeline");
  const first = Date.parse(line.moments.find((m: { note: string }) => m.note === "Expired hash_password").at);
  const start = Date.parse(line.start);
  await dragTo(page, (first - 1500 - start) / (Date.now() - start));
  await expect(page.getByTestId("history-time")).toBeVisible();
  await expect.poll(() => labels(page)).toContain("hash_password");
  await page.screenshot({ path: path.join(repo, ".kode/e2e/shots/timeline-past.png") });
  await dragTo(page, 0);
  await expect.poll(() => labels(page)).not.toContain("hash_password");
  // the keyboard steps through changes, and End is now
  await page.getByTestId("time-track").focus();
  await page.keyboard.press("End");
  await expect(page.getByTestId("history-banner")).toHaveCount(0);
  await expect.poll(() => labels(page)).toContain("hash_password");

  // a second release: the first is a yellow line, and clicking it shows that release
  const r = await request.post("/api/releases", { headers: c.headers, data: { minor: 2 } });
  expect(r.ok(), await r.text()).toBeTruthy();
  const yellow = page.locator(".stop.frozen");
  await expect(yellow).toHaveCount(1);
  await page.screenshot({ path: path.join(repo, ".kode/e2e/shots/timeline-release.png") });
  await yellow.click();
  await expect(page.getByTestId("history-banner")).toContainText("Viewing release 0.1.0");
  await page.getByTestId("time-live").click();
});

test("the map toolbar covers nothing when a project opens, at the size of a laptop or a tall window", async ({ page, request }) => {
  const c = await newProject(request, "Timeline toolbar");
  for (const size of [{ width: 1440, height: 1160 }, { width: 1440, height: 900 }]) {
    await page.setViewportSize(size);
    await openApp(page, c);
    await page.getByTestId("tab-map").click();
    await expect.poll(() => labels(page)).toContain("hash_password");
    const clear = () => page.evaluate(() => {
      const cy = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
      const box = cy.container()!.getBoundingClientRect();
      const bar = document.querySelector(".map-toolbar")!.getBoundingClientRect();
      return Math.round(box.top + cy.nodes(":visible").renderedBoundingBox({}).y1 - bar.bottom);
    });
    await expect.poll(clear).toBeGreaterThanOrEqual(0);
    await page.waitForTimeout(1500);
    expect(await clear(), JSON.stringify(size)).toBeGreaterThanOrEqual(0);
  }
});
