// UI improvements, sections 7–8: how the Design graph looks and how it is laid out.
import { expect, test, type Page } from "@playwright/test";
import { project, shot, signIn } from "./session";

type Cy = import("cytoscape").Core;
const cyEval = <T,>(page: Page, f: (c: Cy) => T) => page.evaluate(`(${f.toString()})(window.__kodehubCy)`) as Promise<T>;

test.beforeEach(async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.evaluate((p) => { localStorage.removeItem(`kodehub.layout.design.${p}`); localStorage.setItem("kodehub.screen", "map"); }, project);
  await page.reload();
  await expect.poll(() => cyEval(page, (c) => c?.nodes(".symbol").length ?? 0)).toBeGreaterThan(3);
});

test("each level has its own look, tests are grey, and the legend says which is which", async ({ page }) => {
  const fills = await cyEval(page, (c) => Object.fromEntries(["context", "container", "component", "symbol"].map((l) => [l, c.nodes(`.${l}`).first().style("background-color")])));
  expect(new Set(Object.values(fills)).size).toBe(4);
  await page.getByTestId("toggle-tests").click();
  const test = await cyEval(page, (c) => ({ fill: c.nodes(".k-test").first().style("background-color"), border: c.nodes(".k-test").first().style("border-style") }));
  expect(test.border).toBe("dashed");
  expect(test.fill).not.toBe(fills.symbol);
  await expect(page.getByTestId("map-legend")).toContainText("container");
  await expect(page.getByTestId("map-legend")).toContainText("test");
  await shot(page, "s7-levels.png");
});

test("pills sit inside every node, left-aligned on one line, never past its edges, at any zoom", async ({ page }) => {
  for (const zoom of [0.45, 0.8, 1.3, 2.2]) {
    await cyEval(page, new Function("c", `c.zoom(${zoom}); c.center(c.nodes('.component').first());`) as (c: Cy) => void);
    await page.waitForTimeout(250);
    const bad = await page.evaluate(() => {
      const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
      const box = (c.container() as HTMLElement).getBoundingClientRect();
      const out: string[] = [];
      document.querySelectorAll<HTMLElement>("[data-testid^=badges-]").forEach((row) => {
        const id = row.dataset.testid!.replace("badges-", "");
        const n = c.nodes().filter((x) => x.id().endsWith(id) || x.id().endsWith("." + id)).first();
        if (n.empty()) return;
        const bb = n.renderedBoundingBox({ includeLabels: false });
        const r = row.getBoundingClientRect();
        const pills = [...row.children].map((p) => (p as HTMLElement).getBoundingClientRect()).filter((p) => p.width > 0);
        const L = box.left + bb.x1, R = box.left + bb.x2, T = box.top + bb.y1;
        if (row.dataset.onEdge) return;
        if (r.left < L + 2 || pills.some((p) => p.right > R - 1) || r.top < T) out.push(`${id}: outside`);
        if (new Set(pills.map((p) => Math.round(p.top))).size > 1) out.push(`${id}: wraps`);
      });
      return out;
    });
    expect(bad, `zoom ${zoom}`).toEqual([]);
    await shot(page, `s7-pills-${zoom}.png`);
  }
});

test("zooming out folds and packs the boxes; zooming in unfolds them without overlap", async ({ page }) => {
  const overlaps = () => cyEval(page, (c) => {
    const ns = c.nodes(":visible").filter((n) => !n.isParent() || true);
    const bbs = ns.map((n) => ({ id: n.id(), p: n.ancestors().map((a) => a.id()), b: n.boundingBox({ includeLabels: false }) }));
    let n = 0;
    for (let i = 0; i < bbs.length; i++) for (let j = i + 1; j < bbs.length; j++) {
      const a = bbs[i], b = bbs[j];
      if (a.p.includes(b.id) || b.p.includes(a.id)) continue;
      if (a.b.x1 < b.b.x2 && b.b.x1 < a.b.x2 && a.b.y1 < b.b.y2 && b.b.y1 < a.b.y2) n++;
    }
    return n;
  });
  await page.getByTestId("depth-component").click();
  await page.waitForTimeout(600);
  const folded = await cyEval(page, (c) => c.nodes(":visible").boundingBox({}));
  expect(await overlaps()).toBe(0);
  await page.getByTestId("depth-symbol").click();
  await page.waitForTimeout(600);
  const open = await cyEval(page, (c) => c.nodes(":visible").boundingBox({}));
  expect(await overlaps()).toBe(0);
  expect(folded.h).toBeLessThan(open.h);
  await shot(page, "s7-unfolded.png");
});

test("a dragged node snaps into a cell; the arrangement survives a reload; the Layout menu", async ({ page }) => {
  await page.getByTestId("depth-component").click();
  await page.waitForTimeout(600);
  // drag one component onto the other: they trade places
  const before = await cyEval(page, (c) => c.nodes(".component").map((n) => ({ id: n.id(), x: Math.round(n.position("x")), y: Math.round(n.position("y")) })));
  expect(before.length).toBeGreaterThan(1);
  const [a, b] = before;
  await page.evaluate(([a, b]) => {
    const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
    const n = c.getElementById(a.id);
    n.emit("grab");
    n.position({ x: b.x, y: b.y });
    n.emit("dragfree");
  }, [a, b]);
  await page.waitForTimeout(700);
  const after = await cyEval(page, (c) => Object.fromEntries(c.nodes(".component").map((n) => [n.id(), { x: Math.round(n.position("x")), y: Math.round(n.position("y")) }])));
  expect(Math.abs(after[a.id].x - b.x) + Math.abs(after[a.id].y - b.y)).toBeLessThan(Math.abs(after[a.id].x - a.x) + Math.abs(after[a.id].y - a.y));
  await page.reload();
  await page.getByTestId("depth-component").click();
  await page.waitForTimeout(600);
  const kept = await cyEval(page, (c) => Object.fromEntries(c.nodes(".component").map((n) => [n.id(), { x: Math.round(n.position("x")), y: Math.round(n.position("y")) }])));
  expect(Math.sign(kept[a.id].x - kept[b.id].x)).toBe(Math.sign(after[a.id].x - after[b.id].x));
  // the Layout menu: modes, untangle, and the save choice
  await page.getByTestId("layout-menu").click();
  await expect(page.getByTestId("layout-menu-list")).toContainText("Save positions I place nodes in");
  await shot(page, "s7-layout-menu.png");
  await page.getByTestId("layout-td").click();
  await page.waitForTimeout(600);
  const td = await cyEval(page, (c) => c.nodes(".component").map((n) => Math.round(n.position("x"))));
  expect(new Set(td).size).toBeLessThan(td.length);
  await page.getByTestId("layout-menu").click();
  await page.getByTestId("layout-untangle").click();
  await expect(page.locator(".toast, [data-testid^=toast]").first()).toBeVisible();
});

test("Star: the project in the middle, the rest around it, kept after a reload (D-192)", async ({ page }) => {
  const look = () => cyEval(page, (c) => {
    const leaves = c.nodes(":childless").filter((n) => n.visible());
    const box = (n: import("cytoscape").NodeSingular) => { const b = n.boundingBox({ includeLabels: false, includeOverlays: false } as never); return [b.x1, b.y1, b.x2, b.y2]; };
    let hits = 0;
    const bs = leaves.map((n) => box(n as never));
    bs.forEach((a, i) => bs.forEach((b, j) => { if (i < j && a[0] < b[2] - 1 && b[0] < a[2] - 1 && a[1] < b[3] - 1 && b[1] < a[3] - 1) hits++; }));
    return { hits, at: leaves.map((n) => ({ id: n.id(), x: Math.round(n.position("x")), y: Math.round(n.position("y")) })) };
  });
  await page.getByTestId("layout-menu").click();
  await page.getByTestId("layout-star").click();
  await page.waitForTimeout(900);
  await page.getByTestId("layout-menu").click();
  const star = await look();
  expect(star.hits).toBe(0);
  await shot(page, "s7-star.png");
  await page.reload();
  await expect.poll(async () => { try { return (await look()).at; } catch { return null; /* not drawn yet */ } }).toEqual(star.at);
  await page.getByTestId("layout-menu").click();
  await expect(page.getByTestId("layout-star")).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("layout-auto").click();
});

test("Best fit, then Minimize line crossings: no line between code runs underneath other code", async ({ page }) => {
  // every line between two code nodes that passes under a third, as drawn
  const under = () => cyEval(page, (c) => {
    const hits: string[] = [];
    const code = c.nodes(".symbol").filter((n) => n.visible());
    c.edges().filter((e) => e.visible() && e.source().hasClass("symbol") && e.target().hasClass("symbol")).forEach((e) => {
      const a = e.source().position(), b = e.target().position();
      code.forEach((n) => {
        if (n.same(e.source()) || n.same(e.target())) return;
        const r = n.boundingBox({ includeLabels: false } as never);
        // sample along the line (straight enough between neighbours)
        for (let i = 1; i < 40; i++) {
          const x = a.x + ((b.x - a.x) * i) / 40, y = a.y + ((b.y - a.y) * i) / 40;
          if (x > r.x1 + 3 && x < r.x2 - 3 && y > r.y1 + 3 && y < r.y2 - 3) { hits.push(`${e.source().data("label")}>${e.target().data("label")} under ${n.data("label")}`); return; }
        }
      });
    });
    return hits;
  });
  await page.getByTestId("layout-menu").click();
  await page.getByTestId("layout-grid").click();
  await page.waitForTimeout(700);
  const before = await under();
  await page.getByTestId("layout-menu").click();
  await page.getByTestId("layout-untangle").click();
  await expect(page.locator(".toast, [data-testid^=toast]").first()).toBeVisible();
  await page.waitForTimeout(900);
  const after = await under();
  console.log("lines under code, before:", before, "after:", after);
  await shot(page, "s7-untangled.png");
  expect(after).toEqual([]);
});
