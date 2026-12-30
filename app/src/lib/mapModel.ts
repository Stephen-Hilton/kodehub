// Turns map data into Cytoscape elements with semantic zoom (doc 05): levels
// Context → Container → Component → Symbol. Pure (unit tested).
import { star } from "./star";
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
      n.misplaced ? "misplaced" : "",
      n.linked ? "linked" : "",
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
  const stray = new Set(nodes.filter((n) => n.misplaced).map((n) => n.id));
  for (const e of data.edges) {
    if (!ids.has(e.source) || !ids.has(e.target)) continue;
    if (e.kind === "member_of") continue; // shown by nesting/naming
    // a use case is drawn inside the first node it exercises: that edge is the nesting itself
    if (e.kind === "exercises" && nodes.find((n) => n.id === e.source)?.parent === e.target) continue;
    els.push({
      group: "edges",
      data: { id: e.id, source: e.source, target: e.target, kind: e.kind, label: e.label ?? "" },
      // a call into or out of something misplaced still works, with a warning (D-183)
      classes: `e-${e.kind}` + (stray.has(e.source) || stray.has(e.target) ? " e-misplaced" : "") + (opts.highlight ? (opts.highlight.has(e.source) && opts.highlight.has(e.target) ? " hl" : " dim") : ""),
    });
  }
  return els;
}

export interface Pos { x: number; y: number }

export function nodeWidth(label: string): number {
  // room for the type icon at the left (UI improvements 1.5)
  return Math.max(130, label.length * 7.9 + 58);
}

/** Height of a code node: a row of status pills inside its top edge, then its name and kind
 *  (UI improvements 7.4: pills inside the node at every level). */
export const CODE_H = 62;
const ROW = 84;
const COL_GAP = 46;
const BOX_GAP = 90;

/** How siblings are arranged (UI improvements 8.4). */
export type LayoutMode = "auto" | "lr" | "td" | "grid" | "star";
/** A sibling's place in its parent's grid (8.2: nodes snap to cells, never overlap). */
export interface Cell { r: number; c: number }
/** Cells by grid: a parent's id (or `ROOT`) for its boxes, with `#code` for its code. */
export type Cells = Record<string, Record<string, Cell>>;
export const ROOT = "__root";
/** A laid-out grid in model units: where its columns and rows are, and who sits where. */
export interface Grid { x: number[]; w: number[]; y: number[]; h: number[]; gapX: number; gapY: number; cells: Record<string, Cell> }
export interface LayoutResult { pos: Map<string, Pos>; grids: Map<string, Grid> }
export interface LayoutOptions { aspect?: number; visible?: Set<string>; mode?: LayoutMode; cells?: Cells }

/** The grid a node is arranged in. */
export function gridKey(n: { level: string; parent: string | null }): string {
  return n.level === "symbol" ? `${n.parent ?? ROOT}#code` : n.parent ?? ROOT;
}

/**
 * Deterministic architecture layout (doc 05 map). Leaves get positions; compounds size
 * themselves around their children.
 * - inside a component: layered columns by dependency depth (callers/tests left, types right)
 * - components of a container side by side (callers first), containers stacked, contexts side by side
 * Every set of siblings is a grid of cells: saved cells (a person's arrangement) win over the
 * computed ones, so an arrangement holds at every depth and nothing overlaps (UI improvements
 * 8.1–8.3). Only what is shown takes room, so folded levels sit close together.
 */
export function computeLayout(data: MapData, showTests: boolean, aspect = 1.6, visible?: Set<string>): Map<string, Pos> {
  return layoutGraph(data, showTests, { aspect, visible }).pos;
}

export function layoutGraph(data: MapData, showTests: boolean, opts: LayoutOptions = {}): LayoutResult {
  const aspect = opts.aspect ?? 1.6;
  const visible = opts.visible;
  const mode = opts.mode ?? "auto";
  const saved = opts.cells ?? {};
  // a large map is laid out folded: only what is shown takes room (see `isLargeMap`)
  const nodes = data.nodes.filter((n) => shownOnMap(n, showTests) && (!visible || visible.has(n.id)));
  const ids = new Set(nodes.map((n) => n.id));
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
  const grids = new Map<string, Grid>();

  // size of a laid-out box, positions relative to its top-left
  type Box = { w: number; h: number; place: (x: number, y: number) => void };
  const fit = (w: number, h: number) => Math.min(aspect / (w / Math.max(h, 1)), (w / Math.max(h, 1)) / aspect);

  /** Saved cells for this grid where there are any; the computed ones for the rest, in the
   *  first free cell from where they would have been. */
  const merge = (key: string, items: { id: string }[], computed: Record<string, Cell>): Record<string, Cell> => {
    const mine = saved[key];
    if (!mine) return computed;
    const cells: Record<string, Cell> = {};
    const taken = new Set<string>();
    for (const it of items) {
      const c = mine[it.id];
      if (c && !taken.has(`${c.r},${c.c}`)) { cells[it.id] = c; taken.add(`${c.r},${c.c}`); }
    }
    for (const it of items) {
      if (cells[it.id]) continue;
      const want = computed[it.id] ?? { r: 0, c: 0 };
      let c = want.c, r = want.r;
      while (taken.has(`${r},${c}`)) { c++; if (c > want.c + 40) { c = want.c; r++; } }
      cells[it.id] = { r, c };
      taken.add(`${r},${c}`);
    }
    return cells;
  };

  /** Items in their cells: columns as wide as their widest, rows as tall as their tallest; empty
   *  rows and columns take no room. */
  const gridBox = (key: string, items: { id: string; box: Box }[], cells: Record<string, Cell>, gapX: number, gapY: number): Box => {
    const cols = [...new Set(items.map((i) => cells[i.id].c))].sort((a, b) => a - b);
    const rows = [...new Set(items.map((i) => cells[i.id].r))].sort((a, b) => a - b);
    const ci = new Map(cols.map((c, i) => [c, i]));
    const ri = new Map(rows.map((r, i) => [r, i]));
    const cw = cols.map(() => 0), rh = rows.map(() => 0);
    for (const it of items) {
      const c = ci.get(cells[it.id].c)!, r = ri.get(cells[it.id].r)!;
      cw[c] = Math.max(cw[c], it.box.w);
      rh[r] = Math.max(rh[r], it.box.h);
    }
    const w = cw.reduce((a, b) => a + b, 0) + gapX * Math.max(0, cols.length - 1);
    const h = rh.reduce((a, b) => a + b, 0) + gapY * Math.max(0, rows.length - 1);
    return {
      w, h,
      place: (x0, y0) => {
        const xs: number[] = [], ys: number[] = [];
        let x = x0; for (const v of cw) { xs.push(x); x += v + gapX; }
        let y = y0; for (const v of rh) { ys.push(y); y += v + gapY; }
        // the grid is kept with indices compacted, as drawn
        const compact: Record<string, Cell> = {};
        for (const it of items) {
          const c = ci.get(cells[it.id].c)!, r = ri.get(cells[it.id].r)!;
          compact[it.id] = { r, c };
          it.box.place(xs[c] + (cw[c] - it.box.w) / 2, ys[r] + (rh[r] - it.box.h) / 2);
        }
        grids.set(key, { x: xs, w: cw, y: ys, h: rh, gapX, gapY, cells: compact });
      },
    };
  };

  /** Star (D-192): the middle one, and the rest around it in their order. It has no cells: a node
   *  a person moves stays where it is put. That is kept as a distance from here, so the star does
   *  not follow the canvas: its shape is the same in a window of any size. */
  const starBox = (centre: { id: string; box: Box }, around: { id: string; box: Box }[], gap: number): Box => {
    const s = star(centre.box, around.map((a) => a.box), 1.6, gap);
    const all = [{ box: centre.box, at: { x: 0, y: 0 } }, ...around.map((a, i) => ({ box: a.box, at: s.at[i] }))];
    const x1 = Math.min(...all.map((a) => a.at.x - a.box.w / 2)), x2 = Math.max(...all.map((a) => a.at.x + a.box.w / 2));
    const y1 = Math.min(...all.map((a) => a.at.y - a.box.h / 2)), y2 = Math.max(...all.map((a) => a.at.y + a.box.h / 2));
    return { w: x2 - x1, h: y2 - y1, place: (x, y) => all.forEach((a) => a.box.place(x + a.at.x - x1 - a.box.w / 2, y + a.at.y - y1 - a.box.h / 2)) };
  };
  /** Siblings as a star: the one most lines go to or come from is the middle, then what it is
   *  connected to, then what those are. */
  const siblings = (items: { id: string; box: Box }[], gap: number): Box => {
    const owner = new Map<string, string>();
    const walk = (id: string, top: string) => { owner.set(id, top); (children.get(id) ?? []).forEach((k) => walk(k.id, top)); };
    items.forEach((i) => walk(i.id, i.id));
    const near = new Map(items.map((i) => [i.id, new Set<string>()]));
    for (const e of edges) {
      const a = owner.get(e.source), b = owner.get(e.target);
      if (a && b && a !== b) { near.get(a)!.add(b); near.get(b)!.add(a); }
    }
    // equals by name: the data comes in no particular order, and the picture must not change with it
    const by = [...items].sort((a, b) => near.get(b.id)!.size - near.get(a.id)!.size || a.id.localeCompare(b.id));
    const order: string[] = [], seen = new Set<string>();
    for (const start of by) {
      if (seen.has(start.id)) continue;
      seen.add(start.id); order.push(start.id);
      for (let i = order.length - 1; i < order.length; i++) for (const o of by) if (!seen.has(o.id) && near.get(order[i])!.has(o.id)) { seen.add(o.id); order.push(o.id); }
    }
    const box = new Map(items.map((i) => [i.id, i]));
    return starBox(box.get(order[0])!, order.slice(1).map((id) => box.get(id)!), gap);
  };

  /** Code of one parent: a column per dependency depth (callers left, types right), one band of
   *  rows per language (Rust above Python); top-down turns columns into rows. */
  const codeCells = (leaves: MapNode[]): Record<string, Cell> => {
    const cells: Record<string, Cell> = {};
    const langs = [...new Set(leaves.map((l) => l.language ?? ""))].sort((a, b) => (a === "rust" ? -1 : b === "rust" ? 1 : a.localeCompare(b)));
    let offset = 0;
    for (const lang of langs) {
      const band = leaves.filter((l) => (l.language ?? "") === lang);
      const set = new Set(band.map((l) => l.id));
      const rank = new Map<string, number>(band.map((l) => [l.id, l.kind === "test" ? 0 : 1]));
      const local = edges.filter((e) => set.has(e.source) && set.has(e.target) && e.source !== e.target);
      for (let i = 0; i < band.length + 1; i++) {
        let changed = false;
        for (const e of local) {
          const r = (rank.get(e.source) ?? 0) + 1;
          if (r > (rank.get(e.target) ?? 0) && r < band.length + 2) { rank.set(e.target, r); changed = true; }
        }
        if (!changed) break;
      }
      // types to the far right, ghosts in their own trailing column
      const maxR = Math.max(1, ...[...rank.values()]);
      for (const l of band) {
        if (["class", "enum", "trait"].includes(l.kind ?? "") && !l.ghost) rank.set(l.id, Math.max(rank.get(l.id)!, maxR));
        if (l.ghost) rank.set(l.id, maxR + 1);
      }
      const order = [...new Set(rank.values())].sort((a, b) => a - b);
      let tallest = 0;
      order.forEach((r, c) => {
        const col = band.filter((l) => rank.get(l.id) === r).sort((a, b) => a.label.localeCompare(b.label));
        col.forEach((l, j) => { cells[l.id] = mode === "td" ? { r: c, c: offset + j } : { r: offset + j, c }; });
        tallest = Math.max(tallest, col.length);
      });
      offset += tallest;
    }
    return cells;
  };

  /** Boxes of one parent, by the layout mode. */
  const boxCells = (sub: { id: string; box: Box }[], level: string | null): Record<string, Cell> => {
    const cells: Record<string, Cell> = {};
    const row = () => sub.forEach((s, i) => { cells[s.id] = { r: 0, c: i }; });
    const col = () => sub.forEach((s, i) => { cells[s.id] = { r: i, c: 0 }; });
    const wrap = (gap: number) => {
      const rowsFor = (cols: number) => {
        const rows: typeof sub[] = [];
        for (let i = 0; i < sub.length; i += cols) rows.push(sub.slice(i, i + cols));
        const w = Math.max(...rows.map((r) => r.reduce((a, b) => a + b.box.w, 0) + gap * (r.length - 1)));
        const h = rows.reduce((a, r) => a + Math.max(...r.map((b) => b.box.h)), 0) + gap * (rows.length - 1);
        return { cols, w, h };
      };
      let best = rowsFor(1);
      for (let cols = 2; cols <= sub.length; cols++) { const g = rowsFor(cols); if (fit(g.w, g.h) > fit(best.w, best.h)) best = g; }
      sub.forEach((s, i) => { cells[s.id] = { r: Math.floor(i / best.cols), c: i % best.cols }; });
    };
    if (mode === "lr") row();
    else if (mode === "td") col();
    else if (mode === "grid") wrap(BOX_GAP);
    else if (level === null) row(); // contexts side by side
    else if (visible && sub.length > 4) wrap(46); // a folded map: many boxes wrap into rows
    else {
      // contexts stack containers vertically; a container lays its components out across or
      // down, whichever fits the map's aspect ratio better (keeps labels legible at fit zoom)
      const across = { w: sub.reduce((a, b) => a + b.box.w, 0) + BOX_GAP * (sub.length - 1), h: Math.max(0, ...sub.map((b) => b.box.h)) };
      const down = { w: Math.max(0, ...sub.map((b) => b.box.w)), h: sub.reduce((a, b) => a + b.box.h, 0) + BOX_GAP * (sub.length - 1) };
      if (level !== "context" && (sub.length < 2 || fit(across.w, across.h) >= fit(down.w, down.h))) row(); else col();
    }
    return cells;
  };

  const leafSize = (n: MapNode) => ({ w: nodeWidth(n.label), h: n.level === "symbol" ? CODE_H : 44 });
  const leafBox = (n: MapNode): Box => {
    const { w, h } = leafSize(n);
    return { w, h, place: (x, y) => out.set(n.id, { x: x + w / 2, y: y + h / 2 }) };
  };

  // leaves side by side in one row (use cases)
  const rowBox = (items: MapNode[]): Box => {
    const sorted = [...items].sort((a, b) => a.label.localeCompare(b.label));
    const ws = sorted.map((i) => nodeWidth(i.label));
    return {
      w: ws.reduce((a, b) => a + b, 0) + COL_GAP * (sorted.length - 1), h: 44,
      place: (x, y) => { let cx = x; sorted.forEach((it, i) => { out.set(it.id, { x: cx + ws[i] / 2, y: y + 22 }); cx += ws[i] + COL_GAP; }); },
    };
  };

  /** The code of a parent as one grid. */
  const codeGrid = (key: string, leaves: MapNode[]): Box => {
    const items = leaves.map((l) => ({ id: l.id, box: leafBox(l) }));
    if (mode === "star") return siblings(items, COL_GAP);
    return gridBox(key, items, merge(key, items, codeCells(leaves)), COL_GAP, ROW - CODE_H);
  };

  const PAD = 34;
  const boxFor = (n: MapNode): Box => {
    const kids = children.get(n.id) ?? [];
    if (kids.length === 0) {
      const leaf = n.level === "symbol" || n.level === "use_case" || n.level === "project";
      if (leaf) return leafBox(n);
      // a folded box is drawn with its name inside
      const lw = visible ? Math.max(200, n.label.length * 9.5 + 40) : 160;
      const lh = visible ? 96 : 60;
      return { w: lw, h: lh, place: (x, y) => out.set(n.id, { x: x + lw / 2, y: y + lh / 2 }) };
    }
    const leaves = kids.filter((k) => k.level === "symbol");
    const useCases = kids.filter((k) => k.level === "use_case");
    const compounds = kids.filter((k) => k.level !== "symbol" && k.level !== "use_case");
    const parts: Box[] = [];
    const gaps: number[] = [];
    // use cases first, in a row along the top of the box they exercise
    if (useCases.length) { parts.push(rowBox(useCases)); gaps.push(ROW * 0.4); }
    if (leaves.length) { parts.push(codeGrid(`${n.id}#code`, leaves)); gaps.push(BOX_GAP); }
    if (compounds.length) {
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
      const sub = sorted.map((c) => ({ id: c.id, box: boxFor(c) }));
      const gap = visible && sub.length > 4 && mode === "auto" ? 46 : BOX_GAP;
      parts.push(mode === "star" ? siblings(sub, BOX_GAP) : gridBox(n.id, sub, merge(n.id, sub, boxCells(sub, n.level)), gap, gap));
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

  const rootBoxes = roots.sort((a, b) => levelIndex(a.level) - levelIndex(b.level) || a.label.localeCompare(b.label));
  const loose = rootBoxes.filter((r) => r.level === "symbol");
  const looseUseCases = rootBoxes.filter((r) => r.level === "use_case");
  const top = rootBoxes.filter((r) => r.level === "project");
  const boxes = rootBoxes.filter((r) => r.level !== "symbol" && r.level !== "use_case" && r.level !== "project");
  const sub = boxes.map((b) => ({ id: b.id, box: boxFor(b) }));
  // a star has the project itself in the middle
  const middle = mode === "star" && sub.length && top.length === 1 ? top[0] : null;
  const main = middle ? starBox({ id: middle.id, box: leafBox(middle) }, sub, BOX_GAP) : sub.length && mode === "star" ? siblings(sub, BOX_GAP) : sub.length ? gridBox(ROOT, sub, merge(ROOT, sub, boxCells(sub, null)), BOX_GAP * 1.5, BOX_GAP) : null;
  // symbols outside any component (orphans): their own block to the right
  const orphans = loose.length ? codeGrid(`${ROOT}#code`, loose) : null;
  if (main) main.place(0, 0);
  if (orphans) orphans.place((main ? main.w + BOX_GAP * 1.5 : 0), 0);
  // use cases not attached to any node: a row above the contexts
  const above = looseUseCases.length ? rowBox(looseUseCases) : null;
  if (above) above.place(0, -ROW * 2);
  // the project: centred above everything, clear of the row of loose use cases
  const span = (main?.w ?? 0);
  for (const p of top) if (p !== middle) out.set(p.id, { x: span / 2, y: -ROW * (above ? 3.4 : 1.8) });
  return { pos: out, grids };
}

/** The cells of a grid after `id` is dropped at model point (x, y): into the cell under the
 *  point, trading places with whoever was there; past the last row or column, a new one
 *  (UI improvements 8.2). Returns null when nothing changes. */
export function dropInGrid(grid: Grid, id: string, x: number, y: number): Record<string, Cell> | null {
  const from = grid.cells[id];
  if (!from) return null;
  const slot = (starts: number[], sizes: number[], gap: number, v: number) => {
    for (let i = 0; i < starts.length; i++) if (v < starts[i] + sizes[i] + gap / 2) return i;
    return starts.length;
  };
  const to: Cell = { r: slot(grid.y, grid.h, grid.gapY, y), c: slot(grid.x, grid.w, grid.gapX, x) };
  if (to.r === from.r && to.c === from.c) return null;
  const cells: Record<string, Cell> = { ...grid.cells };
  const there = Object.keys(cells).find((k) => k !== id && cells[k].r === to.r && cells[k].c === to.c);
  if (there) cells[there] = from;
  cells[id] = to;
  return cells;
}

/** Straight-line crossings between edges drawn from node to node (shared ends do not count). */
export function countCrossings(pos: Map<string, Pos>, edges: { source: string; target: string }[]): number {
  const segs = edges.map((e) => [pos.get(e.source), pos.get(e.target), e.source, e.target] as const)
    .filter((s): s is readonly [Pos, Pos, string, string] => !!s[0] && !!s[1] && s[2] !== s[3]);
  const cross = (a: Pos, b: Pos, c: Pos, d: Pos) => {
    const o = (p: Pos, q: Pos, r: Pos) => Math.sign((q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x));
    return o(a, b, c) * o(a, b, d) < 0 && o(c, d, a) * o(c, d, b) < 0;
  };
  let n = 0;
  for (let i = 0; i < segs.length; i++) {
    for (let j = i + 1; j < segs.length; j++) {
      const [a, b, s1, t1] = segs[i], [c, d, s2, t2] = segs[j];
      if (s1 === s2 || s1 === t2 || t1 === s2 || t1 === t2) continue;
      if (cross(a, b, c, d)) n++;
    }
  }
  return n;
}

/** Positions of every drawn node for counting crossings: the laid-out ones, and each box at the
 *  centre of what it holds. */
function centres(data: MapData, pos: Map<string, Pos>): Map<string, Pos> {
  const all = new Map(pos);
  const kids = new Map<string, string[]>();
  for (const n of data.nodes) if (n.parent) kids.set(n.parent, [...(kids.get(n.parent) ?? []), n.id]);
  const at = (id: string): Pos | undefined => {
    if (all.has(id)) return all.get(id);
    const ps = (kids.get(id) ?? []).map(at).filter((p): p is Pos => !!p);
    if (!ps.length) return undefined;
    const p = { x: ps.reduce((a, q) => a + q.x, 0) / ps.length, y: ps.reduce((a, q) => a + q.y, 0) / ps.length };
    all.set(id, p);
    return p;
  };
  for (const n of data.nodes) at(n.id);
  return all;
}

/** Where every node is drawn once a person's moves are added: a box's move carries what it holds. */
export function withOffsets(data: MapData, pos: Map<string, Pos>, offsets: Record<string, Pos> = {}): Map<string, Pos> {
  if (!Object.keys(offsets).length) return pos;
  const parent = new Map(data.nodes.map((n) => [n.id, n.parent]));
  const out = new Map<string, Pos>();
  for (const [id, p] of pos) {
    let x = p.x, y = p.y;
    for (let a: string | null | undefined = id; a; a = parent.get(a)) {
      const o = offsets[a];
      if (o) { x += o.x; y += o.y; }
    }
    out.set(id, { x, y });
  }
  return out;
}

interface Rect { id: string; x1: number; y1: number; x2: number; y2: number }
/** The drawn rectangle of every laid-out leaf (code, use cases, folded boxes). */
function leafRects(data: MapData, pos: Map<string, Pos>): Rect[] {
  const hasKids = new Set(data.nodes.filter((n) => n.parent && pos.has(n.id)).map((n) => n.parent!));
  const out: Rect[] = [];
  for (const n of data.nodes) {
    const p = pos.get(n.id);
    if (!p || hasKids.has(n.id) || n.level !== "symbol") continue;
    const w = nodeWidth(n.label), h = CODE_H;
    out.push({ id: n.id, x1: p.x - w / 2, y1: p.y - h / 2, x2: p.x + w / 2, y2: p.y + h / 2 });
  }
  return out;
}

/** Does the segment a-b pass through the rectangle (shrunk a little, so grazing a corner does not count)? */
function segmentHitsRect(a: Pos, b: Pos, r: Rect, inset = 3): boolean {
  const x1 = r.x1 + inset, y1 = r.y1 + inset, x2 = r.x2 - inset, y2 = r.y2 - inset;
  let t0 = 0, t1 = 1;
  const dx = b.x - a.x, dy = b.y - a.y;
  const clip = (p: number, q: number) => {
    if (p === 0) return q >= 0;
    const t = q / p;
    if (p < 0) { if (t > t1) return false; if (t > t0) t0 = t; } else { if (t < t0) return false; if (t < t1) t1 = t; }
    return true;
  };
  return clip(-dx, a.x - x1) && clip(dx, x2 - a.x) && clip(-dy, a.y - y1) && clip(dy, y2 - a.y) && t0 <= t1;
}

/** Lines drawn underneath a node they do not belong to: each line counts once per node it passes
 *  under (a node is treated like one more line to keep clear of, 8.4). */
export function countBlocked(data: MapData, pos: Map<string, Pos>, edges: { source: string; target: string }[]): number {
  const all = centres(data, pos);
  const rects = leafRects(data, pos);
  let n = 0;
  for (const e of edges) {
    const a = all.get(e.source), b = all.get(e.target);
    if (!a || !b || e.source === e.target) continue;
    for (const r of rects) if (r.id !== e.source && r.id !== e.target && segmentHitsRect(a, b, r)) n++;
  }
  return n;
}

/** Move siblings between cells while that lowers the number of crossing lines (8.4): each
 *  pair of siblings in each grid is tried swapped, kept when it helps, until a pass changes
 *  nothing or the time is up. A line passing under a node counts as a crossing. Then code that
 *  still sits on a line, or whose line runs under another node, is nudged a little (offsets) where
 *  that clears it without landing on anything. Returns the cells of every grid, the nudges, and
 *  the score (crossings plus lines under nodes) before and after. */
export function minimizeCrossings(data: MapData, showTests: boolean, opts: LayoutOptions & { offsets?: Record<string, Pos> }, budgetMs = 2000): { cells: Cells; offsets: Record<string, Pos>; before: number; after: number; blocked: number } {
  const edges = data.edges.filter((e) => e.kind !== "tested_with" && e.kind !== "project_context" && e.kind !== "member_of");
  const kept = opts.offsets ?? {};
  const measure = (pos: Map<string, Pos>) => {
    const c = countCrossings(centres(data, pos), edges), b = countBlocked(data, pos, edges);
    return { n: c + b, blocked: b };
  };
  const score = (cells: Cells) => {
    const r = layoutGraph(data, showTests, { ...opts, cells });
    return { ...measure(withOffsets(data, r.pos, kept)), pos: r.pos };
  };
  const first = layoutGraph(data, showTests, opts);
  let cells: Cells = Object.fromEntries([...first.grids].map(([k, g]) => [k, g.cells]));
  let best = score(cells).n;
  const before = best;
  const end = Date.now() + budgetMs;
  for (let pass = 0; pass < 6 && best > 0 && Date.now() < end; pass++) {
    let improved = false;
    for (const key of Object.keys(cells)) {
      const ids = Object.keys(cells[key]);
      for (let i = 0; i < ids.length && best > 0; i++) {
        for (let j = i + 1; j < ids.length && best > 0; j++) {
          if (Date.now() > end) break;
          const g = { ...cells[key], [ids[i]]: cells[key][ids[j]], [ids[j]]: cells[key][ids[i]] };
          const trial = { ...cells, [key]: g };
          const n = score(trial).n;
          if (n < best) { best = n; cells = trial; improved = true; }
        }
      }
    }
    if (!improved) break;
  }
  // nudges: small moves of single code nodes that clear a line without covering anything
  const base = layoutGraph(data, showTests, { ...opts, cells }).pos;
  const offsets: Record<string, Pos> = { ...kept };
  let cur = measure(withOffsets(data, base, offsets));
  const parentOf = new Map(data.nodes.map((n) => [n.id, n.parent]));
  const steps: Pos[] = [];
  for (const d of [14, 28, 42, 60]) steps.push({ x: 0, y: -d }, { x: 0, y: d });
  for (const d of [30, 60]) steps.push({ x: -d, y: 0 }, { x: d, y: 0 });
  const clear = (pos: Map<string, Pos>, id: string) => {
    const rs = leafRects(data, pos);
    const me = rs.find((r) => r.id === id);
    if (!me) return false;
    // stays clear of every other node, by a small margin
    if (rs.some((r) => r.id !== id && me.x1 < r.x2 + 8 && r.x1 < me.x2 + 8 && me.y1 < r.y2 + 8 && r.y1 < me.y2 + 8)) return false;
    // and inside the area its siblings already take, so its box does not grow into a neighbour
    const sib = rs.filter((r) => parentOf.get(r.id) === parentOf.get(id) && r.id !== id);
    if (sib.length) {
      const x1 = Math.min(...sib.map((r) => r.x1)) - 30, x2 = Math.max(...sib.map((r) => r.x2)) + 30;
      const y1 = Math.min(...sib.map((r) => r.y1)) - 30, y2 = Math.max(...sib.map((r) => r.y2)) + 30;
      if (me.x1 < x1 || me.x2 > x2 || me.y1 < y1 || me.y2 > y2) return false;
    }
    return true;
  };
  for (let round = 0; round < 3 && cur.blocked > 0 && Date.now() < end + budgetMs; round++) {
    let moved = false;
    const all = centres(data, withOffsets(data, base, offsets));
    const rects = leafRects(data, withOffsets(data, base, offsets));
    // the nodes worth moving: each node a line runs under, and the two ends of that line
    const suspects = new Set<string>();
    for (const e of edges) {
      const a = all.get(e.source), b = all.get(e.target);
      if (!a || !b) continue;
      for (const r of rects) if (r.id !== e.source && r.id !== e.target && segmentHitsRect(a, b, r)) { suspects.add(r.id); suspects.add(e.source); suspects.add(e.target); }
    }
    for (const id of suspects) {
      if (!base.has(id) || !rects.some((r) => r.id === id)) continue;
      let pick: { o: Record<string, Pos>; m: { n: number; blocked: number } } | null = null;
      for (const st of steps) {
        const was = offsets[id] ?? { x: 0, y: 0 };
        const o = { ...offsets, [id]: { x: was.x + st.x, y: was.y + st.y } };
        const pos = withOffsets(data, base, o);
        if (!clear(pos, id)) continue;
        const m = measure(pos);
        if (m.n < (pick?.m.n ?? cur.n)) pick = { o, m };
      }
      if (pick) { Object.assign(offsets, pick.o); cur = pick.m; moved = true; }
    }
    if (!moved) break;
  }
  const nudged: Record<string, Pos> = {};
  for (const [k, v] of Object.entries(offsets)) if (v.x || v.y) nudged[k] = v;
  return { cells, offsets: nudged, before, after: cur.n, blocked: cur.blocked };
}
