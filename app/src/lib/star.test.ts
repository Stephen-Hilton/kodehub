import { describe, expect, it } from "vitest";
import { star, type Size } from "./star";
import { CODE_H, layoutGraph, nodeWidth } from "./mapModel";

const clear = (at: { x: number; y: number }[], s: Size[]) => at.every((a, i) => at.every((b, j) => i >= j
  || Math.abs(a.x - b.x) >= (s[i].w + s[j].w) / 2 || Math.abs(a.y - b.y) >= (s[i].h + s[j].h) / 2));
/** Sizes that look random and are the same every time. */
const sizes = (n: number) => Array.from({ length: n }, (_, i) => ({ w: 120 + ((i * 7919) % 900), h: 60 + ((i * 104729) % 500) }));

describe("the Star layout (D-192)", () => {
  it("nothing covers anything, for any number and size, and it is the same every time", () => {
    const c = { w: 230, h: 60 };
    for (const n of [0, 1, 2, 3, 6, 8, 9, 10, 11, 25, 60]) for (const aspect of [0.6, 1.6, 2.4]) {
      const s = star(c, sizes(n), aspect);
      expect(clear([{ x: 0, y: 0 }, ...s.at], [c, ...sizes(n)]), `${n} at ${aspect}`).toBe(true);
      expect(star(c, sizes(n), aspect)).toEqual(s);
    }
  });
  it("equal boxes go all the way round", () => {
    const s = star({ w: 200, h: 60 }, Array.from({ length: 6 }, () => ({ w: 200, h: 100 })));
    const t = s.at.map((p) => Math.atan2(p.y, p.x)).sort((a, b) => a - b);
    expect(Math.max(...t.map((v, i) => (i ? v - t[i - 1] : v + 2 * Math.PI - t[t.length - 1])))).toBeLessThan(Math.PI);
  });
  it("a single box is below or to the right, never above", () => {
    for (const aspect of [0.6, 1.6, 3]) { const { at: [p] } = star({ w: 200, h: 60 }, [{ w: 900, h: 500 }], aspect); expect(p.x >= -1 && p.y >= -1).toBe(true); }
  });
  it("many boxes stay quick", () => {
    const from = performance.now();
    star({ w: 200, h: 60 }, sizes(400));
    expect(performance.now() - from).toBeLessThan(1500);
  });
  it("Design graph: the project in the middle; in a component, the code most lines go to", () => {
    const n = (id: string, level: string, parent: string | null) => ({ id, level, parent, label: id, kind: level === "symbol" ? "function" : level });
    const code = ["a", "b", "hub", "c", "d", "e"];
    const data = { nodes: [n("p", "project", null), ...["x", "y", "z", "w"].map((c) => n(c, "context", null)), n("con", "container", "x"), n("cmp", "component", "con"), ...code.map((c) => n(c, "symbol", "cmp"))],
      edges: code.filter((c) => c !== "hub").map((c) => ({ id: c, source: c, target: "hub", kind: "calls" })) } as never;
    const { pos, grids } = layoutGraph(data, true, { mode: "star" });
    const others = ["y", "z", "w"].map((k) => pos.get(k)!);
    for (const p of others) expect(p).toBeDefined();
    const all = [...pos].filter(([k]) => k !== "p").map(([, p]) => p), at = pos.get("p")!;
    expect(all.some((p) => p.x < at.x) && all.some((p) => p.x > at.x) && all.some((p) => p.y < at.y) && all.some((p) => p.y > at.y)).toBe(true);
    const hub = pos.get("hub")!, leaves = code.map((c) => pos.get(c)!);
    expect(leaves.some((p) => p.x < hub.x) && leaves.some((p) => p.x > hub.x) && leaves.some((p) => p.y < hub.y) && leaves.some((p) => p.y > hub.y)).toBe(true);
    expect(clear(leaves, code.map((c) => ({ w: nodeWidth(c), h: CODE_H })))).toBe(true);
    expect(grids.size).toBe(0);
    // the same picture in any window, and in whatever order the data comes
    const back = { nodes: [...(data as { nodes: object[] }).nodes].reverse(), edges: [...(data as { edges: object[] }).edges].reverse() } as never;
    expect(Object.fromEntries(layoutGraph(back, true, { mode: "star", aspect: 0.7 }).pos)).toEqual(Object.fromEntries(pos));
  });
});
