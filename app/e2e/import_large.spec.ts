// An imported repository on the Design graph (UAT step S12): a project with hundreds of
// code nodes opens folded to its containers and fits the screen; a double-click unfolds a
// container to its components and a component to its code; a file in another language is a
// `module` node with its own short language name. The small demo keeps opening as before
// (every other spec).
import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { sessionToken } from "./auth";

interface Ctx { token: string; project: string; headers: Record<string, string> }

const COMPONENTS = 12;
const PER_COMPONENT = 40; // 480 functions: beyond the 400 a map draws in full
const mods = (from: number, to: number) => Array.from({ length: to - from }, (_, i) => `mod${from + i}`).sort();

/** What `kodehub import` sends: the units of a repository, and where the importer puts them. */
function repository() {
  const units: Record<string, unknown>[] = [];
  const components: Record<string, unknown>[] = [];
  for (let c = 0; c < COMPONENTS; c++) {
    const module = `mod${c}`;
    for (let i = 0; i < PER_COMPONENT; i++) {
      const name = `big::${module}::f${i}`;
      units.push({
        id: name, name, language: "rust", kind: "function", package: "big", module, file: `src/${module}.rs`, decomposed: true,
        // each function calls one of an earlier few: a call tree four levels deep
        signature: "() -> u32", body: i > 0 ? `f${Math.floor((i - 1) / 4)}() + 1` : "1", visibility: "public", references: i > 0 ? [`f${Math.floor((i - 1) / 4)}`] : [],
      });
    }
    // one test a module: a component with tested code is ready for test, and is scheduled
    units.push({
      id: `big::${module}::tests::f0_is_one`, name: `big::${module}::tests::f0_is_one`, language: "rust", kind: "test", package: "big", module: `${module}::tests`, file: `src/${module}.rs`, decomposed: true,
      signature: "()", body: "assert_eq!(f0(), 1);", visibility: "private", references: ["f0"],
    });
    components.push({ name: module, parent: c < COMPONENTS / 2 ? "engine" : "tools", description: `Module ${c}.`, units: [`src/${module}.rs`] });
  }
  units.push({ id: "web/app.ts", name: "web/app.ts", language: "typescript", kind: "module", file: "web/app.ts", decomposed: false, signature: "", body: "export const app = 1;\n", references: [] });
  components.push({ name: "web-app", parent: "tools", description: "The page.", units: ["web/app.ts"] });
  return {
    repo_url: "file:///tmp/big", commit: "0".repeat(40), units,
    mapping: {
      contexts: [{ name: "Big system", description: "A system with many functions." }],
      containers: [{ name: "engine", parent: "Big system" }, { name: "tools", parent: "Big system" }],
      components,
    },
  };
}

async function imported(request: APIRequestContext): Promise<Ctx> {
  const token = await sessionToken(request);
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const created = await request.post("/api/projects", { headers, data: { name: `Imported ${Date.now()}` } });
  expect(created.ok(), await created.text()).toBeTruthy();
  const project: string = (await created.json()).id;
  headers["x-kodehub-project"] = project;
  const done = await request.post("/api/git/import", { headers, data: repository(), timeout: 240_000 });
  expect(done.ok(), await done.text()).toBeTruthy();
  const result = await done.json();
  expect(result.state).toBe("done");
  expect(result.applied.imported).toBe(COMPONENTS * (PER_COMPONENT + 1));
  expect(result.applied.opaque).toBe(1);
  return { token, project, headers };
}

type Cy = import("cytoscape").Core;
const cyEval = <T>(page: Page, fn: (c: Cy) => T) => page.evaluate(`(${fn.toString()})(window.__kodehubCy)`) as Promise<T>;
const drawn = (page: Page, selector: string) => page.evaluate((s) => (window as unknown as { __kodehubCy: Cy }).__kodehubCy.nodes(s).map((n) => String(n.data("label"))).sort(), selector);

/** Double-click the folded node with this label, once the layout has come to rest: it unfolds. */
async function unfold(page: Page, label: string) {
  const where = () => page.evaluate((l) => {
    const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
    const n = c.nodes().filter((x) => x.data("label") === l)[0];
    const p = n.renderedPosition();
    const r = (c.container() as HTMLElement).getBoundingClientRect();
    return { x: Math.round(p.x + r.left), y: Math.round(p.y + r.top) };
  }, label);
  let at = await where();
  await expect.poll(async () => { const before = at; await page.waitForTimeout(250); at = await where(); return before.x === at.x && before.y === at.y; }).toBe(true);
  await page.mouse.dblclick(at.x, at.y);
}

test("an imported repository opens folded, fits the screen and unfolds down to its code", async ({ page, request }) => {
  const c = await imported(request);
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [c.token, c.project]);
  await page.goto("/");
  await expect(page.getByTestId("project-page")).toBeVisible();
  await page.getByTestId("page-open-design").click();
  await expect(page.getByTestId("system-map")).toBeVisible();

  // folded to its containers: the context and its two containers are drawn, and nothing else
  await expect.poll(() => drawn(page, "node"), { timeout: 60_000 }).toEqual(["Big system", "engine", "tools"]);
  await expect(page.getByTestId("depth-container")).toHaveClass(/on/);
  // the folded containers say what they hold
  expect(await cyEval(page, (cy) => cy.nodes(".container.collapsed").map((n) => Number(n.data("kids"))).sort())).toEqual([COMPONENTS / 2, COMPONENTS / 2 + 1]);
  // the whole map is on the screen
  const fits = () => cyEval(page, (cy) => { const b = cy.nodes().renderedBoundingBox(); return b.x1 >= 0 && b.y1 >= 0 && b.x2 <= cy.width() && b.y2 <= cy.height(); });
  await expect.poll(fits).toBe(true);

  // a double-click unfolds a container to its components
  await unfold(page, "tools");
  await expect.poll(() => drawn(page, "node.component")).toEqual([...mods(COMPONENTS / 2, COMPONENTS), "web-app"].sort());
  expect(await drawn(page, "node.symbol")).toEqual([]);
  // and a component to its code: the file in another language is a module, named as one
  await unfold(page, "web-app");
  await expect.poll(() => drawn(page, "node.symbol")).toEqual(["web/app.ts"]);
  expect(await cyEval(page, (cy) => { const n = cy.nodes(".symbol")[0]; return [n.data("kind"), n.data("sub"), n.hasClass("k-module")]; })).toEqual(["module", "module · ts", true]);
  // the Components level shows every component folded, still on the screen
  await page.getByTestId("depth-component").click();
  await expect.poll(() => drawn(page, "node.component")).toEqual([...mods(0, COMPONENTS), "web-app"].sort());
  expect(await drawn(page, "node.symbol")).toEqual([]);
  await expect.poll(fits).toBe(true);

  // the search finds a function inside a folded component, unfolds its way to it and selects it
  await page.getByTestId("map-search").fill("big::mod1::f7");
  await page.locator(".search-item").first().dispatchEvent("mousedown");
  await expect.poll(() => drawn(page, "node.symbol.sel")).toEqual(["big::mod1::f7"]);
  // its component is unfolded: all of its functions are drawn, with the calls between them
  await expect.poll(async () => (await drawn(page, "node.symbol")).filter((n) => n.startsWith("big::mod1::")).length).toBe(PER_COMPONENT);
  expect(await cyEval(page, (cy) => cy.edges().filter((e) => String(e.source().data("label")).startsWith("big::mod1::") && String(e.target().data("label")).startsWith("big::mod1::")).length)).toBe(PER_COMPONENT - 1);
});

test("the Configuration graph of a project with many schedules draws one node per level", async ({ page, request }) => {
  const c = await imported(request);
  // the default cadence gives every component that is ready for test its own schedule
  const planned = await request.post("/api/schedules/replan", { headers: c.headers, data: {} });
  expect(planned.ok(), await planned.text()).toBeTruthy();
  const schedules: { level: string; action?: string; enabled: boolean }[] = await (await request.get("/api/schedules", { headers: c.headers })).json();
  const components = schedules.filter((x) => x.level === "component");
  expect(schedules.length).toBeGreaterThan(12);
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [c.token, c.project]);
  await page.goto("/");
  await page.getByTestId("page-open-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  // one node for the component runs, saying how many there are; none per schedule
  await expect(page.getByTestId("cfg-schedgroup:component")).toHaveText("component runs");
  await expect(page.locator('[data-testid^="cfg-sched:"]')).toHaveCount(0);
  const text = await page.evaluate(() => {
    const cy = (window as unknown as { __kodehubConfigCy?: import("cytoscape").Core }).__kodehubConfigCy;
    return cy ? String(cy.getElementById("schedgroup:component").data("text") ?? "") : "";
  });
  expect(text).toBe(`component runs\n${components.length} schedules · ${components.filter((x) => x.enabled).length} active`);
  // it opens the list: every schedule of the level, each with its own pause
  await page.getByTestId("cfg-schedgroup:component").focus();
  await page.keyboard.press("Enter");
  const list = page.getByTestId("sched-group-component");
  await expect(list).toBeVisible();
  await expect(list.locator('[data-testid^="sched-components/"]')).toHaveCount(components.length);
  await list.getByRole("button", { name: "Pause" }).first().click();
  await expect.poll(async () => ((await (await request.get("/api/schedules", { headers: c.headers })).json()) as { level: string; enabled: boolean }[]).filter((x) => x.level === "component" && !x.enabled).length).toBe(1);
});
