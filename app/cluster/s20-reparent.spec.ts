// UI review 19.4 (D-183): change a node's parent by dragging it; outside every box it is misplaced.
import { expect, test, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

type Cy = import("cytoscape").Core;
const auth = { authorization: `Bearer ${token}`, "x-kodehub-project": project };
type N = { id: string; label: string; level: string; parent: string | null; health: string; misplaced?: boolean };
const mapNodes = async (page: Page) => (await (await page.request.get("/api/map", { headers: auth })).json()).nodes as N[];
const cyEval = <T,>(page: Page, f: string) => page.evaluate(`(() => { const c = window.__kodehubCy; ${f} })()`) as Promise<T>;
let home = "";

test.beforeEach(async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.evaluate((p) => { localStorage.removeItem(`kodehub.layout.design.${p}`); localStorage.setItem("kodehub.screen", "map"); }, project);
  await page.reload();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __kodehubCy?: Cy }).__kodehubCy?.nodes(".symbol").length ?? 0)).toBeGreaterThan(3);
});

test.afterAll(async ({ request }) => {
  // demo_users goes back where it lives
  const nodes = (await (await request.get("/api/map", { headers: auth })).json()).nodes as N[];
  const d = nodes.find((n) => n.label === "demo_users");
  if (d && home && d.parent !== home) await request.post("/api/design/nodes/move", { headers: auth, data: { id: d.id, parent: home } });
});

/** Open the node's right-click menu and choose Change parent. */
async function changeParent(page: Page, label: string) {
  // a real right-click on the node, where it is drawn
  const at = await cyEval<{ x: number; y: number }>(page, `const n = c.nodes().filter((x) => x.data("label") === ${JSON.stringify(label)}).first();
    const b = c.container().getBoundingClientRect(); const p = n.renderedPosition(); return { x: b.left + p.x, y: b.top + p.y };`);
  await page.mouse.click(at.x, at.y, { button: "right" });
  await page.getByTestId("menu-change_parent").click();
  await expect(page.getByTestId("reparent-banner")).toBeVisible();
}
/** Drag the node to a model point (or into the middle of a node). */
async function dragTo(page: Page, label: string, to: { x: number; y: number } | string) {
  await cyEval(page, `
    const n = c.nodes().filter((x) => x.data("label") === ${JSON.stringify(label)}).first();
    let p = ${JSON.stringify(to)};
    if (typeof p === "string") p = c.nodes().filter((x) => x.data("label") === p).first().position();
    n.emit("grab"); n.position(p); n.emit("drag"); n.emit("free"); n.emit("dragfree"); return 1;`);
}

test("Change parent: dragged out of every box it is misplaced (orange, release refused); dragged into a component it is placed", async ({ page }) => {
  const before = (await mapNodes(page)).find((n) => n.label === "demo_users")!;
  home = before.parent!;
  // out of every box
  await changeParent(page, "demo_users");
  await shot(page, "s20-reparent-banner.png");
  const far = await cyEval<{ x: number; y: number }>(page, `const b = c.elements().boundingBox(); return { x: b.x2 + 400, y: b.y1 - 300 };`);
  await dragTo(page, "demo_users", far);
  await expect(page.getByTestId("reparent-banner")).toHaveCount(0);
  await expect.poll(async () => (await mapNodes(page)).find((n) => n.label === "demo_users")?.misplaced, { timeout: 10000 }).toBe(true);
  const m = (await mapNodes(page)).find((n) => n.label === "demo_users")!;
  expect(m.parent).toBeNull();
  expect(m.health).toBe("misplaced");
  await expect.poll(() => cyEval<boolean>(page, `return c.nodes().filter((x) => x.data("label") === "demo_users").first().hasClass("misplaced");`), { timeout: 10000 }).toBe(true);
  // drawn outside every box, too
  await expect.poll(() => cyEval<number>(page, `return c.nodes().filter((x) => x.data("label") === "demo_users").first().parent().length;`), { timeout: 10000 }).toBe(0);
  // a call into it still draws, with a warning
  expect(await cyEval<number>(page, `return c.edges(".e-misplaced").length;`)).toBeGreaterThan(0);
  await page.waitForTimeout(700);
  await shot(page, "s20-misplaced.png");
  // no release goes out while it is misplaced
  const rel = (await (await page.request.get("/api/releases", { headers: auth })).json()) as { _key: string; state: string }[];
  const open = (Array.isArray(rel) ? rel : (rel as unknown as { releases: { _key: string; state: string }[] }).releases).find((r) => r.state === "open")!;
  const fr = await page.request.post(`/api/releases/${open._key.split(".").pop()}/freeze`, { headers: auth, data: { reason: "check" } });
  expect(fr.status()).toBe(400);
  expect(await fr.text()).toContain("outside their C4 parent");
  // into a component: placed again
  const into = (await mapNodes(page)).find((n) => n.level === "component" && n.id !== home)!;
  await changeParent(page, "demo_users");
  await dragTo(page, "demo_users", into.label);
  await expect.poll(async () => (await mapNodes(page)).find((n) => n.label === "demo_users")?.parent, { timeout: 10000 }).toBe(into.id);
  const placed = (await mapNodes(page)).find((n) => n.label === "demo_users")!;
  expect(placed.misplaced).toBeFalsy();
  expect(placed.health).not.toBe("misplaced");
  await expect.poll(() => cyEval<string>(page, `return c.nodes().filter((x) => x.data("label") === "demo_users").first().parent().id();`), { timeout: 10000 }).toBe(into.id);
  // only a box of its own level takes it: a component cannot go into a component
  const r = await page.request.post("/api/design/nodes/move", { headers: auth, data: { id: into.id, parent: home } });
  expect(r.status()).toBe(400);
  // and back home
  expect((await page.request.post("/api/design/nodes/move", { headers: auth, data: { id: placed.id, parent: home } })).ok()).toBe(true);
});
