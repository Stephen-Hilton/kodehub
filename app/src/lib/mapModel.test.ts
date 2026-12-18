import { describe, expect, it } from "vitest";
import type { MapData, MapNode } from "./api";
import { buildElements, depthForZoom, isVisible } from "./mapModel";

const n = (id: string, level: MapNode["level"], parent: string | null, extra: Partial<MapNode> = {}): MapNode => ({
  id, key: id, level, label: id, parent, health: "pass", ...extra,
});
const nodes = [
  n("ctx", "context", null),
  n("con", "container", "ctx"),
  n("cmp", "component", "con"),
  n("sym", "symbol", "cmp", { kind: "function", language: "rust" }),
  n("t", "symbol", "cmp", { kind: "test", language: "rust" }),
];
const byId = new Map(nodes.map((x) => [x.id, x]));

describe("semantic zoom", () => {
  it("maps zoom to depth", () => {
    expect(depthForZoom(0.2)).toBe(1);
    expect(depthForZoom(0.6)).toBe(2);
    expect(depthForZoom(0.8)).toBe(3);
    expect(depthForZoom(1.5)).toBe(4);
  });
  it("shows levels up to depth, and children of expanded nodes", () => {
    const vis = (id: string, d: number, ex: string[] = []) => isVisible(byId.get(id)!, byId, d, new Set(ex));
    expect(vis("ctx", 1)).toBe(true);
    expect(vis("con", 1)).toBe(false);
    expect(vis("con", 1, ["ctx"])).toBe(true);
    expect(vis("sym", 3)).toBe(false);
    expect(vis("sym", 3, ["cmp"])).toBe(true);
    expect(vis("sym", 4)).toBe(true);
  });
  it("builds elements with health, ghost and highlight classes", () => {
    const data: MapData = {
      mission: null, at: null,
      nodes: [...nodes, n("g", "symbol", "cmp", { ghost: true, health: "ghost", kind: "test" })],
      edges: [{ id: "e1", source: "t", target: "sym", kind: "calls" }, { id: "e2", source: "sym", target: "cmp", kind: "member_of" }],
    };
    const els = buildElements(data, { showTests: true, highlight: new Set(["sym", "t"]) });
    const sym = els.find((e) => e.data.id === "sym")!;
    expect(sym.classes).toContain("h-pass");
    expect(sym.classes).toContain("hl");
    expect(els.find((e) => e.data.id === "ctx")!.classes).toContain("dim");
    expect(els.find((e) => e.data.id === "g")!.classes).toContain("ghost");
    expect(els.filter((e) => e.group === "edges")).toHaveLength(1);
    const noTests = buildElements(data, { showTests: false });
    expect(noTests.find((e) => e.data.id === "t")).toBeUndefined();
  });
});

import { computeLayout } from "./mapModel";
describe("architecture layout", () => {
  it("places callers left of callees and every leaf exactly once", () => {
    const data: MapData = {
      mission: null, at: null,
      nodes: [
        n("ctx", "context", null), n("con", "container", "ctx"), n("cmp", "component", "con"),
        n("caller", "symbol", "cmp", { kind: "function" }), n("callee", "symbol", "cmp", { kind: "function" }),
        n("T", "symbol", "cmp", { kind: "class" }), n("test", "symbol", "cmp", { kind: "test" }),
        n("lonely", "symbol", null, { kind: "function" }),
      ],
      edges: [
        { id: "1", source: "caller", target: "callee", kind: "calls" },
        { id: "2", source: "test", target: "caller", kind: "calls" },
        { id: "3", source: "callee", target: "T", kind: "depends_on" },
      ],
    };
    const p = computeLayout(data, true);
    expect(p.get("test")!.x).toBeLessThan(p.get("caller")!.x);
    expect(p.get("caller")!.x).toBeLessThan(p.get("callee")!.x);
    expect(p.get("callee")!.x).toBeLessThan(p.get("T")!.x);
    expect(p.has("lonely")).toBe(true);
    expect(p.has("cmp")).toBe(false); // compounds size themselves
    expect(computeLayout(data, false).has("test")).toBe(false);
  });
});

import { languageShort } from "./mapModel";
describe("imported modules on the map", () => {
  it("names every language under a code node, not only Rust and Python", () => {
    expect(languageShort("rust")).toBe("rs");
    expect(languageShort("python")).toBe("py");
    expect(languageShort("typescript")).toBe("ts");
    expect(languageShort("shell")).toBe("sh");
    expect(languageShort("toml")).toBe("toml");
    const data: MapData = { mission: null, at: null, edges: [], nodes: [
      n("cmp", "component", null),
      n("app/src/App.tsx", "symbol", "cmp", { kind: "module", language: "typescript" }),
      n("f", "symbol", "cmp", { kind: "function", language: "python" }),
    ] };
    const els = buildElements(data, { showTests: true });
    const sub = (id: string) => els.find((e) => e.data.id === id)?.data.sub;
    expect(sub("app/src/App.tsx")).toBe("module · ts");
    expect(sub("f")).toBe("function · py");
    expect(els.find((e) => e.data.id === "app/src/App.tsx")?.classes).toContain("k-module");
  });
});

import { isLargeMap, LARGE_MAP, visibleIds } from "./mapModel";
describe("a large map (an imported repository)", () => {
  const big: MapData = { mission: null, at: null, edges: [], nodes: [
    n("ctx", "context", null), n("con", "container", "ctx"), n("a", "component", "con"), n("b", "component", "con"),
    ...Array.from({ length: LARGE_MAP + 1 }, (_, i) => n(`a${i}`, "symbol", "a", { kind: "function", language: "rust" })),
    n("b0", "symbol", "b", { kind: "function", language: "rust" }),
  ] };
  it("is large beyond the threshold, and the demo is not", () => {
    expect(isLargeMap(big, true)).toBe(true);
    expect(isLargeMap({ mission: null, at: null, edges: [], nodes }, true)).toBe(false);
  });
  it("shows components folded, and the code of the one that is unfolded", () => {
    expect([...visibleIds(big, 3, new Set(), true)].sort()).toEqual(["a", "b", "con", "ctx"]);
    expect(visibleIds(big, 3, new Set(["b"]), true).has("b0")).toBe(true);
    expect(visibleIds(big, 3, new Set(["b"]), true).has("a0")).toBe(false);
  });
  it("is laid out from what is shown: folded components take a box each, not their code's room", () => {
    const all = computeLayout(big, true, 1.6);
    const folded = computeLayout(big, true, 1.6, visibleIds(big, 3, new Set(), true));
    expect(folded.has("a") && folded.has("b")).toBe(true);
    expect(folded.has("a0")).toBe(false);
    // side by side or stacked, the two boxes are a few hundred pixels apart; unfolded, the
    // first component alone is tens of thousands tall
    const span = (m: Map<string, { x: number; y: number }>) => { const ys = [...m.values()].map((p) => p.y); return Math.max(...ys) - Math.min(...ys); };
    expect(span(folded)).toBeLessThan(600);
    expect(span(all)).toBeGreaterThan(10_000);
    // many folded components wrap into rows instead of one long line
    const many: MapData = { mission: null, at: null, edges: [], nodes: [
      n("ctx", "context", null), n("con", "container", "ctx"),
      ...Array.from({ length: 60 }, (_, i) => n(`c${i}`, "component", "con")),
      ...Array.from({ length: LARGE_MAP + 1 }, (_, i) => n(`s${i}`, "symbol", `c${i % 60}`, { kind: "function", language: "rust" })),
    ] };
    const wrapped = computeLayout(many, true, 1.6, visibleIds(many, 3, new Set(), true));
    const xs = [...wrapped.values()].map((p) => p.x), ys = [...wrapped.values()].map((p) => p.y);
    const [w, h] = [Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)];
    expect(new Set(ys.map((y) => Math.round(y))).size).toBeGreaterThan(3);
    expect(w / h).toBeGreaterThan(0.8);
    expect(w / h).toBeLessThan(3.2);
    // unfolding one component gives its code places again
    expect(computeLayout(big, true, 1.6, visibleIds(big, 3, new Set(["b"]), true)).has("b0")).toBe(true);
  });
});

import { withProjectNode } from "./mapModel";
describe("the project node (UI improvements 6.3)", () => {
  const data: MapData = {
    mission: null, at: null,
    nodes: [
      n("a", "context", null), n("b", "context", null), n("con", "container", "a"),
      n("f", "symbol", "con", { kind: "function" }), n("g", "symbol", "con", { kind: "function", health: "fail" }),
      { ...n("ghost", "context", null), ghost: true },
    ],
    edges: [],
  };
  it("sits above its contexts with one line to each top context, and is never inside anything", () => {
    const d = withProjectNode(data, { id: "projects/p", name: "P" });
    const p = d.nodes.find((x) => x.id === "projects/p")!;
    expect(p.level).toBe("project");
    expect(p.parent).toBeNull();
    expect(d.edges.filter((e) => e.kind === "project_context").map((e) => e.target).sort()).toEqual(["a", "b"]);
    const pos = computeLayout(d, false);
    const top = pos.get("projects/p")!;
    expect(top.y).toBeLessThan(Math.min(pos.get("f")!.y, pos.get("g")!.y));
    expect(isVisible(p, new Map(d.nodes.map((x) => [x.id, x])), 1, new Set())).toBe(true);
    expect(buildElements(d, { showTests: false }).find((e) => e.data.id === "projects/p")!.classes).toContain("project");
  });
  it("is added once, and not without a project", () => {
    const once = withProjectNode(data, { id: "projects/p", name: "P" });
    expect(withProjectNode(once, { id: "projects/p", name: "P" })).toBe(once);
    expect(withProjectNode(data, null)).toBe(data);
  });
});

import { countBlocked, countCrossings, dropInGrid, layoutGraph, minimizeCrossings, withOffsets } from "./mapModel";
describe("grids of cells (UI improvements 8.1–8.4)", () => {
  const two: MapData = {
    mission: null, at: null, edges: [],
    nodes: [
      n("ctx", "context", null), n("con", "container", "ctx"),
      n("A", "component", "con"), n("B", "component", "con"),
      n("a1", "symbol", "A", { kind: "function" }), n("a2", "symbol", "A", { kind: "function" }), n("a3", "symbol", "A", { kind: "function" }),
      n("b1", "symbol", "B", { kind: "function" }),
    ],
  };
  const boxOf = (pos: Map<string, { x: number; y: number }>, ids: string[]) => {
    const ps = ids.map((i) => pos.get(i)!);
    return { x1: Math.min(...ps.map((p) => p.x)) - 70, x2: Math.max(...ps.map((p) => p.x)) + 70, y1: Math.min(...ps.map((p) => p.y)) - 31, y2: Math.max(...ps.map((p) => p.y)) + 31 };
  };
  const apart = (a: { x1: number; x2: number; y1: number; y2: number }, b: typeof a) => a.x2 < b.x1 || b.x2 < a.x1 || a.y2 < b.y1 || b.y2 < a.y1;

  it("a person's arrangement holds at every depth, and nothing overlaps when unfolded", () => {
    // B dropped beside A, in the same row
    const cells = { con: { A: { r: 0, c: 0 }, B: { r: 0, c: 1 } } };
    const open = layoutGraph(two, false, { cells }).pos;
    expect(apart(boxOf(open, ["a1", "a2", "a3"]), boxOf(open, ["b1"]))).toBe(true);
    const folded = layoutGraph(two, false, { cells, visible: new Set(["ctx", "con", "A", "B"]) }).pos;
    // folded, the two boxes keep their arrangement: side by side
    expect(folded.get("A")!.y).toBe(folded.get("B")!.y);
    expect(folded.get("A")!.x).toBeLessThan(folded.get("B")!.x);
  });
  it("modes: left to right puts siblings in a row, top-down in a column", () => {
    const lr = layoutGraph(two, false, { mode: "lr", visible: new Set(["ctx", "con", "A", "B"]) }).pos;
    expect(lr.get("A")!.y).toBe(lr.get("B")!.y);
    const td = layoutGraph(two, false, { mode: "td", visible: new Set(["ctx", "con", "A", "B"]) }).pos;
    expect(td.get("A")!.x).toBe(td.get("B")!.x);
  });
  it("a drop snaps into the cell under it, trading places; past the end makes a new column", () => {
    const { grids } = layoutGraph(two, false, { mode: "lr", visible: new Set(["ctx", "con", "A", "B"]) });
    const g = grids.get("con")!;
    const right = g.x[1] + g.w[1] / 2;
    expect(dropInGrid(g, "A", right, g.y[0] + 10)).toEqual({ A: { r: 0, c: 1 }, B: { r: 0, c: 0 } });
    expect(dropInGrid(g, "A", g.x[1] + g.w[1] + 400, g.y[0] + 10)).toEqual({ A: { r: 0, c: 2 }, B: { r: 0, c: 1 } });
    expect(dropInGrid(g, "A", g.x[0] + 5, g.y[0] + 5)).toBeNull();
  });
  it("counts crossings, and minimizing them never makes more", () => {
    const pos = new Map([["a", { x: 0, y: 0 }], ["b", { x: 10, y: 10 }], ["c", { x: 0, y: 10 }], ["d", { x: 10, y: 0 }]]);
    expect(countCrossings(pos, [{ source: "a", target: "b" }, { source: "c", target: "d" }])).toBe(1);
    expect(countCrossings(pos, [{ source: "a", target: "b" }, { source: "a", target: "d" }])).toBe(0);
    const crossed: MapData = {
      mission: null, at: null,
      nodes: [n("ctx", "context", null), n("con", "container", "ctx"), n("P", "component", "con"), n("Q", "component", "con"),
        n("p1", "symbol", "P", { kind: "function" }), n("p2", "symbol", "P", { kind: "function" }),
        n("q1", "symbol", "Q", { kind: "function" }), n("q2", "symbol", "Q", { kind: "function" })],
      edges: [{ id: "1", source: "p1", target: "q2", kind: "calls" }, { id: "2", source: "p2", target: "q1", kind: "calls" }],
    };
    const r = minimizeCrossings(crossed, false, { mode: "td" });
    expect(r.after).toBeLessThanOrEqual(r.before);
  });
  it("a line drawn underneath another node counts like a crossing, and code is nudged until it runs clear", () => {
    // three calls in one column: the line from the top to the bottom runs under the middle one
    const row: MapData = {
      mission: null, at: null,
      nodes: [n("ctx", "context", null), n("con", "container", "ctx"), n("C", "component", "con"),
        n("top", "symbol", "C", { kind: "function" }), n("mid", "symbol", "C", { kind: "function" }), n("bot", "symbol", "C", { kind: "function" })],
      edges: [{ id: "1", source: "top", target: "bot", kind: "calls" }],
    };
    const cells = { "C#code": { top: { r: 0, c: 0 }, mid: { r: 1, c: 0 }, bot: { r: 2, c: 0 } } };
    const edges = row.edges;
    const laid = layoutGraph(row, false, { cells }).pos;
    expect(countBlocked(row, laid, edges)).toBe(1);
    const r = minimizeCrossings(row, false, { cells });
    expect(r.before).toBe(1);
    expect(r.after).toBe(0);
    const after = withOffsets(row, layoutGraph(row, false, { cells: { ...cells, ...r.cells } }).pos, r.offsets);
    expect(countBlocked(row, after, edges)).toBe(0);
  });
});
