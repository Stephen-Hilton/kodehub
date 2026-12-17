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
