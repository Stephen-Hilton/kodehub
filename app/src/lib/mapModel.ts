// Turns map data into Cytoscape elements with semantic zoom (doc 05): levels
// Context → Container → Component → Symbol. Pure (unit tested).
import type { MapData, MapNode } from "./api";

export const LEVELS = ["context", "container", "component", "symbol"] as const;
export type Level = (typeof LEVELS)[number];

/** The short name of a language under a code node: Rust and Python as before (`rs`, `py`),
 *  the languages kept as whole files (an imported module) by a short name of their own. */
export function languageShort(language: string): string {
  const short: Record<string, string> = { rust: "rs", python: "py", typescript: "ts", javascript: "js", shell: "sh", yaml: "yaml", dockerfile: "docker", makefile: "make" };
  return short[language] ?? language;
}

export function levelIndex(l: string): number {
  return LEVELS.indexOf(l as Level);
}

/** Depth to show for a zoom factor (auto semantic zoom). */
export function depthForZoom(zoom: number): number {
  if (zoom < 0.45) return 1;
  if (zoom < 0.7) return 2;
  if (zoom < 0.95) return 3;
  return 4;
}

/** A node is visible if its level is within `depth`, or its parent is visible and expanded.
 *  A use case shows wherever the children of the node it exercises show. */
export function isVisible(n: MapNode, byId: Map<string, MapNode>, depth: number, expanded: Set<string>): boolean {
  if (n.level === "use_case") {
    const p = n.parent ? byId.get(n.parent) : undefined;
    if (!p) return true;
    return isVisible(p, byId, depth, expanded) && (levelIndex(p.level) + 1 < depth || expanded.has(p.id));
  }
  if (levelIndex(n.level) < depth) return true;
  const p = n.parent ? byId.get(n.parent) : undefined;
  if (!p) return false;
  return expanded.has(p.id) && isVisible(p, byId, depth, expanded);
}

/** Tests and planted fixtures are hidden unless toggled on; proposals (ghosts) always show. */
export function shownOnMap(n: MapNode, showTests: boolean): boolean {
  if (n.ghost) return true;
  if (showTests) return true;
  return n.kind !== "test" && !(n.tags ?? []).includes("fixture");
}

/** Code nodes beyond which a map is "large": an imported repository has thousands. */
export const LARGE_MAP = 400;

/** A large map opens folded to its containers and is laid out from what is shown, so it fits
 *  the screen and unfolds where the reader looks. A small map keeps every node's place whether
 *  shown or not, as before. */
export function isLargeMap(data: MapData, showTests: boolean): boolean {
  let n = 0;
  for (const x of data.nodes) if (x.level === "symbol" && shownOnMap(x, showTests) && ++n > LARGE_MAP) return true;
  return false;
}

/** The ids of the nodes shown at `depth` with `expanded` unfolded. */
export function visibleIds(data: MapData, depth: number, expanded: Set<string>, showTests: boolean): Set<string> {
  const byId = new Map(data.nodes.map((n) => [n.id, n]));
  const out = new Set<string>();
  for (const n of data.nodes) if (shownOnMap(n, showTests) && isVisible(n, byId, depth, expanded)) out.add(n.id);
  return out;
}

/** The project itself as the top node of the Design graph (UI improvements 6.3): free-floating
 *  above its contexts, one line to each. Its health is the worst of its contexts'. */
export function withProjectNode(data: MapData, project: { id: string; name: string } | null): MapData {
  if (!project || data.nodes.some((n) => n.id === project.id)) return data;
  const contexts = data.nodes.filter((n) => n.level === "context" && !n.parent && !n.ghost);
  const order = ["fail", "at_risk", "uncovered", "orphan", "pass"];
  const worst = contexts.map((c) => c.health).sort((a, b) => order.indexOf(a) - order.indexOf(b))[0] ?? "uncovered";
  const node: MapNode = { id: project.id, key: project.id.replace(/^projects\//, ""), level: "project", label: project.name, parent: null, health: worst as MapNode["health"] };
  return {
    ...data,
    nodes: [node, ...data.nodes],
    edges: [...data.edges, ...contexts.map((c) => ({ id: `__project:${c.id}`, source: project.id, target: c.id, kind: "project_context" }))] as MapData["edges"],
  };
}

export interface ElementsOptions {
  showTests: boolean;
  highlight?: Set<string> | null;
  selected?: string | null;
}

export function childCount(nodes: MapNode[]): Map<string, number> {
  const m = new Map<string, number>();
  for (const n of nodes) if (n.parent) m.set(n.parent, (m.get(n.parent) ?? 0) + 1);
  return m;
}

/** Cytoscape element definitions. Hidden levels are kept (display:none) so layouts stay stable. */
export function buildElements(data: MapData, opts: ElementsOptions) {
  const nodes = data.nodes.filter((n) => shownOnMap(n, opts.showTests));
  const ids = new Set(nodes.map((n) => n.id));
  const counts = childCount(nodes);
  const els: { group: "nodes" | "edges"; data: Record<string, unknown>; classes: string }[] = [];
  for (const n of nodes) {
    const parent = n.parent && ids.has(n.parent) ? n.parent : undefined;
    const classes = [
      n.level,
      `h-${n.health}`,
      n.kind ? `k-${n.kind}` : "",
      n.language ? `l-${n.language}` : "",
      n.ghost ? "ghost" : "",
      n.proposed_in?.length ? "proposed" : "",
      n.changed_since ? "changed" : "",
      n.level === "use_case" ? `uc-${n.use_case_state ?? "draft"}` : "",
      opts.highlight ? (opts.highlight.has(n.id) ? "hl" : "dim") : "",
      opts.selected === n.id ? "sel" : "",
    ]
      .filter(Boolean)
      .join(" ");
    const kids = counts.get(n.id) ?? 0;
    els.push({
      group: "nodes",
      data: {
        id: n.id,
        parent,
        label: n.proposed_in?.length ? `Δ ${n.label}` : n.label,
        level: n.level,
        health: n.health,
        kind: n.kind ?? n.level,
        language: n.language ?? "",
        kids,
        // a colour set on the node or inherited from above (N-5); absent when there is none
        ...(n.color && n.level !== "symbol" && n.level !== "use_case" ? { color: n.color } : {}),
        sub: n.level === "symbol" ? `${n.kind ?? ""}${n.language ? " · " + languageShort(n.language) : ""}`
          : n.level === "use_case" ? `use case · ${n.use_case_state ?? "draft"}`
          : n.level === "project" ? "project" : `${kids} inside`,
      },
      classes,
    });
  }
  for (const e of data.edges) {
    if (!ids.has(e.source) || !ids.has(e.target)) continue;
    if (e.kind === "member_of") continue; // shown by nesting/naming
    // a use case is drawn inside the first node it exercises: that edge is the nesting itself
    if (e.kind === "exercises" && nodes.find((n) => n.id === e.source)?.parent === e.target) continue;
    els.push({
      group: "edges",
      data: { id: e.id, source: e.source, target: e.target, kind: e.kind, label: e.label ?? "" },
      classes: `e-${e.kind}` + (opts.highlight ? (opts.highlight.has(e.source) && opts.highlight.has(e.target) ? " hl" : " dim") : ""),
    });
  }
  return els;
}

export interface Pos { x: number; y: number }

export function nodeWidth(label: string): number {
  // room for the type icon at the left (UI improvements 1.5)
  return Math.max(130, label.length * 7.9 + 58);
}

const ROW = 60;
const COL_GAP = 46;
const BOX_GAP = 90;

/**
 * Deterministic architecture layout (doc 05 map). Leaves get positions; compounds size
 * themselves around their children.
 * - inside a component: layered columns by dependency depth (callers/tests left, types right)
 * - components of a container side by side (callers first), containers stacked, contexts side by side
 */
export function computeLayout(data: MapData, showTests: boolean, aspect = 1.6, visible?: Set<string>): Map<string, Pos> {
  // a large map is laid out folded: only what is shown takes room (see `isLargeMap`)
  const nodes = data.nodes.filter((n) => shownOnMap(n, showTests) && (!visible || visible.has(n.id)));
  const ids = new Set(nodes.map((n) => n.id));
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const children = new Map<string, MapNode[]>();
  const roots: MapNode[] = [];
  for (const n of nodes) {
    if (n.parent && ids.has(n.parent)) {
      const arr = children.get(n.parent) ?? [];
      arr.push(n);
      children.set(n.parent, arr);
    } else roots.push(n);
  }
  const edges = data.edges.filter((e) => ids.has(e.source) && ids.has(e.target) && e.kind !== "tested_with" && e.kind !== "project_context");
  const out = new Map<string, Pos>();

  // size of a laid-out box, positions relative to its top-left
  type Box = { w: number; h: number; place: (x: number, y: number) => void };

  const leafBox = (leaves: MapNode[]): Box => {
    const set = new Set(leaves.map((l) => l.id));
    const rank = new Map<string, number>(leaves.map((l) => [l.id, l.kind === "test" ? 0 : 1]));
    const local = edges.filter((e) => set.has(e.source) && set.has(e.target) && e.source !== e.target);
    for (let i = 0; i < leaves.length + 1; i++) {
      let changed = false;
      for (const e of local) {
        const r = (rank.get(e.source) ?? 0) + 1;
        if (r > (rank.get(e.target) ?? 0) && r < leaves.length + 2) { rank.set(e.target, r); changed = true; }
      }
      if (!changed) break;
    }
    // types to the far right, ghosts in their own trailing column
    const maxR = Math.max(1, ...[...rank.values()]);
    for (const l of leaves) {
      if (["class", "enum", "trait"].includes(l.kind ?? "") && !l.ghost) rank.set(l.id, Math.max(rank.get(l.id)!, maxR));
      if (l.ghost) rank.set(l.id, maxR + 1);
    }
    const cols = new Map<number, MapNode[]>();
    for (const l of leaves) {
      const r = rank.get(l.id)!;
      cols.set(r, [...(cols.get(r) ?? []), l]);
    }
    const order = [...cols.keys()].sort((a, b) => a - b);
    const widths = order.map((r) => Math.max(...cols.get(r)!.map((l) => nodeWidth(l.label))));
    const w = widths.reduce((a, b) => a + b, 0) + COL_GAP * Math.max(0, order.length - 1);
    const h = Math.max(...order.map((r) => cols.get(r)!.length)) * ROW;
    return {
      w, h,
      place: (x0, y0) => {
        let x = x0;
        order.forEach((r, i) => {
          const col = cols.get(r)!.sort((a, b) => a.label.localeCompare(b.label));
          const colH = col.length * ROW;
          col.forEach((l, j) => out.set(l.id, { x: x + widths[i] / 2, y: y0 + (h - colH) / 2 + j * ROW + ROW / 2 }));
          x += widths[i] + COL_GAP;
        });
      },
    };
  };

  // leaves side by side in one row (use cases)
  const rowBox = (items: MapNode[]): Box => {
    const sorted = [...items].sort((a, b) => a.label.localeCompare(b.label));
    const ws = sorted.map((i) => nodeWidth(i.label));
    return {
      w: ws.reduce((a, b) => a + b, 0) + COL_GAP * (sorted.length - 1), h: ROW,
      place: (x, y) => { let cx = x; sorted.forEach((it, i) => { out.set(it.id, { x: cx + ws[i] / 2, y: y + ROW / 2 }); cx += ws[i] + COL_GAP; }); },
    };
  };

  const PAD = 34;
  const boxFor = (n: MapNode): Box => {
    const kids = children.get(n.id) ?? [];
    if (kids.length === 0) {
      const leaf = n.level === "symbol" || n.level === "use_case" || n.level === "project";
      // a folded box (large map) is drawn 180 by 70 with its name inside
      const lw = leaf ? nodeWidth(n.label) : visible ? Math.max(200, n.label.length * 9.5 + 40) : 160;
      const lh = !leaf && visible ? 96 : ROW;
      return { w: lw, h: lh, place: (x, y) => out.set(n.id, { x: x + lw / 2, y: y + lh / 2 }) };
    }
    const leaves = kids.filter((k) => k.level === "symbol");
    const useCases = kids.filter((k) => k.level === "use_case");
    const compounds = kids.filter((k) => k.level !== "symbol" && k.level !== "use_case");
    const parts: Box[] = [];
    const gaps: number[] = [];
    // use cases first, in a row along the top of the box they exercise
    if (useCases.length) { parts.push(rowBox(useCases)); gaps.push(ROW * 0.4); }
    // one band per language (Rust above Python) so each reads as its own call graph
    const langs = [...new Set(leaves.map((l) => l.language ?? ""))].sort((a, b) => (a === "rust" ? -1 : b === "rust" ? 1 : a.localeCompare(b)));
    langs.forEach((lang, i) => { parts.push(leafBox(leaves.filter((l) => (l.language ?? "") === lang))); gaps.push(i < langs.length - 1 ? ROW * 0.4 : BOX_GAP); });
    // order compounds: those with more outgoing cross edges first (callers left)
    const score = (c: MapNode) => {
      const inside = new Set<string>();
      const walk = (x: MapNode) => { inside.add(x.id); (children.get(x.id) ?? []).forEach(walk); };
      walk(c);
      let s = 0;
      for (const e of edges) {
        if (inside.has(e.source) && !inside.has(e.target)) s -= 1;
        if (inside.has(e.target) && !inside.has(e.source)) s += 1;
      }
      return s;
    };
    const sorted = [...compounds].sort((a, b) => score(a) - score(b) || a.label.localeCompare(b.label));
    const sub = sorted.map(boxFor);
    // contexts stack containers vertically; a container lays its components out across or down,
    // whichever fits the map's aspect ratio better (keeps labels legible at fit zoom)
    const fit = (w: number, h: number) => Math.min(aspect / (w / Math.max(h, 1)), (w / Math.max(h, 1)) / aspect);
    const across = { w: sub.reduce((a, b) => a + b.w, 0) + BOX_GAP * (sub.length - 1), h: Math.max(0, ...sub.map((b) => b.h)) };
    const down = { w: Math.max(0, ...sub.map((b) => b.w)), h: sub.reduce((a, b) => a + b.h, 0) + BOX_GAP * (sub.length - 1) };
    const horizontal = n.level !== "context" && (sub.length < 2 || fit(across.w, across.h) >= fit(down.w, down.h));
    if (visible && sub.length > 4) {
      // a folded map: many boxes wrap into rows, as many across as suits the map's shape
      const GAP = 46;
      const rowsFor = (cols: number) => {
        const rows: Box[][] = [];
        for (let i = 0; i < sub.length; i += cols) rows.push(sub.slice(i, i + cols));
        const w = Math.max(...rows.map((r) => r.reduce((a, b) => a + b.w, 0) + GAP * (r.length - 1)));
        const h = rows.reduce((a, r) => a + Math.max(...r.map((b) => b.h)), 0) + GAP * (rows.length - 1);
        return { rows, w, h };
      };
      let best = rowsFor(1);
      for (let cols = 2; cols <= sub.length; cols++) {
        const g = rowsFor(cols);
        if (fit(g.w, g.h) > fit(best.w, best.h)) best = g;
      }
      parts.push({
        w: best.w, h: best.h,
        place: (x, y) => {
          let cy = y;
          for (const r of best.rows) {
            const rh = Math.max(...r.map((b) => b.h));
            let cx = x;
            for (const b of r) { b.place(cx, cy + (rh - b.h) / 2); cx += b.w + GAP; }
            cy += rh + GAP;
          }
        },
      });
    } else if (sub.length) {
      const w = horizontal ? sub.reduce((a, b) => a + b.w, 0) + BOX_GAP * (sub.length - 1) : Math.max(...sub.map((b) => b.w));
      const h = horizontal ? Math.max(...sub.map((b) => b.h)) : sub.reduce((a, b) => a + b.h, 0) + BOX_GAP * (sub.length - 1);
      parts.push({
        w, h,
        place: (x, y) => {
          let cx = x, cy = y;
          sub.forEach((b) => {
            b.place(horizontal ? cx : x + (w - b.w) / 2, horizontal ? y + (h - b.h) / 2 : cy);
            if (horizontal) cx += b.w + BOX_GAP; else cy += b.h + BOX_GAP;
          });
        },
      });
    }
    const w = Math.max(...parts.map((p) => p.w)) + PAD * 2;
    const h = parts.reduce((a, p) => a + p.h, 0) + gaps.slice(0, parts.length - 1).reduce((a, b) => a + b, 0) + PAD * 2;
    return {
      w, h,
      place: (x, y) => {
        let cy = y + PAD;
        parts.forEach((p, i) => {
          p.place(x + PAD + (w - PAD * 2 - p.w) / 2, cy);
          cy += p.h + (gaps[i] ?? BOX_GAP);
        });
      },
    };
  };

  let x = 0;
  const rootBoxes = roots.sort((a, b) => levelIndex(a.level) - levelIndex(b.level) || a.label.localeCompare(b.label));
  const loose = rootBoxes.filter((r) => r.level === "symbol");
  const looseUseCases = rootBoxes.filter((r) => r.level === "use_case");
  if (looseUseCases.length) {
    // use cases not attached to any node: a row above the contexts
    const b = rowBox(looseUseCases);
    b.place(0, -ROW * 2);
  }
  const top = rootBoxes.filter((r) => r.level === "project");
  for (const r of rootBoxes.filter((r) => r.level !== "symbol" && r.level !== "use_case" && r.level !== "project")) {
    const b = boxFor(r);
    b.place(x, 0);
    x += b.w + BOX_GAP * 1.5;
  }
  if (loose.length) {
    // symbols outside any component (orphans): their own block to the right
    const b = leafBox(loose);
    b.place(x, 0);
  }
  // the project: centred above everything, clear of the row of loose use cases
  const span = Math.max(0, x - BOX_GAP * 1.5);
  for (const p of top) out.set(p.id, { x: span / 2, y: -ROW * (looseUseCases.length ? 4 : 2.2) });
  void byId;
  return out;
}
