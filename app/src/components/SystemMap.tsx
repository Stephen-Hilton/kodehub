import cytoscape, { type Core, type StylesheetJson } from "cytoscape";
import fcose from "cytoscape-fcose";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { localKey, type MapData, type MapNode } from "../lib/api";
import { HEALTH } from "../lib/health";
import { buildElements, CODE_H, depthForZoom, dropInGrid, gridKey, isLargeMap, isVisible, layoutGraph, LEVELS, minimizeCrossings, nodeWidth, shownOnMap, visibleIds, type Grid, type LayoutMode } from "../lib/mapModel";
import { loadArrangement, saveArrangement, type Arrangement } from "../lib/arrangement";
import { useToast } from "./Toasts";
import { Hint } from "./ui";
import { Fit, Layers, nodeIconUrl, Search } from "./icons";

cytoscape.use(fcose);

/** A node type's icon drawn at the left of a code, test or use-case node (UI improvements 1.5). */
const icon = (type: string, color: string, size = 14, left = 11) => ({
  "background-image": nodeIconUrl(type, color), "background-width": size, "background-height": size, "background-fit": "none",
  "background-position-x": left, "background-position-y": "50%", "background-clip": "none", "background-image-containment": "over",
}) as unknown as Record<string, never>;

/** The zoom and pan that fit `eles` in view, kept clear of the toolbar floating over the top of
 *  the canvas (UI improvements 1.3: nothing sits on top of anything). */
const TOOLBAR_CLEAR = 64;
function fitView(c: Core, eles: { boundingBox(o: object): cytoscape.BoundingBox12 & cytoscape.BoundingBoxWH }, pad: number): { zoom: number; pan: cytoscape.Position } {
  const bb = eles.boundingBox({});
  const top = Math.max(pad, TOOLBAR_CLEAR);
  const w = Math.max(1, c.width() - pad * 2);
  const h = Math.max(1, c.height() - pad - top);
  const zoom = Math.min(c.maxZoom(), Math.max(c.minZoom(), Math.min(w / Math.max(bb.w, 1), h / Math.max(bb.h, 1))));
  return { zoom, pan: { x: (c.width() - zoom * (bb.x1 + bb.x2)) / 2, y: top + (h - zoom * bb.h) / 2 - zoom * bb.y1 } };
}

/** The look of each level, shared by the graph and its legend (UI improvements 7.1). */
export const LEVEL_STYLE = {
  context: { fill: "#10152e", line: "rgba(139,155,255,0.6)", text: "#c3cbff", label: "context" },
  container: { fill: "#0c1b1e", line: "rgba(94,234,212,0.5)", text: "#a7f3e4", label: "container" },
  component: { fill: "#1a1430", line: "rgba(192,132,252,0.5)", text: "#e9d5ff", label: "component" },
  code: { fill: "#152036", line: "#64748b", text: "#e7eaf3", label: "code" },
  test: { fill: "#23272f", line: "#94a3b8", text: "#cbd5e1", label: "test" },
} as const;

function style(): StylesheetJson {
  const s: StylesheetJson = [
    {
      selector: "node",
      style: {
        "font-family": "-apple-system, BlinkMacSystemFont, 'SF Pro Text', Inter, sans-serif",
        color: "#e7eaf3",
        "font-size": 11,
        "text-wrap": "wrap",
        "transition-property": "opacity, border-color, background-color, underlay-opacity",
        "transition-duration": 180,
      },
    },
    {
      selector: "node.context, node.container, node.component",
      style: {
        shape: "round-rectangle",
        "background-color": "#0f1522",
        "background-opacity": 0.55,
        "border-width": 1,
        "border-color": "rgba(148,163,184,0.22)",
        label: "data(label)",
        "text-valign": "top",
        "text-halign": "center",
        "text-margin-y": -8,
        "font-weight": 650,
        "font-size": 15,
        padding: "26px",
        "corner-radius": "14px",
        color: "#c7cee0",
      },
    },
    // one look per level (UI improvements 7.1): contexts indigo, containers teal and dashed,
    // components violet; health is told by the pills inside, not the border
    { selector: "node.context", style: { "background-color": LEVEL_STYLE.context.fill, "border-color": LEVEL_STYLE.context.line, "border-width": 1.6, "font-size": 18, padding: "30px", color: LEVEL_STYLE.context.text } },
    { selector: "node.container", style: { "background-color": LEVEL_STYLE.container.fill, "border-style": "dashed", "border-width": 1.4, "border-color": LEVEL_STYLE.container.line, color: LEVEL_STYLE.container.text } },
    { selector: "node.component", style: { "background-color": LEVEL_STYLE.component.fill, "border-color": LEVEL_STYLE.component.line, "border-width": 1.4, color: LEVEL_STYLE.component.text } },
    // a context, container or component with a colour (its own or inherited: N-5) is tinted
    // with it; one without keeps the fixed look above, and health stays on the border
    { selector: "node.context[color], node.container[color], node.component[color]", style: { "background-color": "data(color)", "background-opacity": 0.22 } },
    // the project: the one node above everything, larger and in the accent colour (6.3)
    {
      selector: "node.project",
      style: {
        shape: "round-rectangle",
        "corner-radius": "16px",
        width: (e: cytoscape.NodeSingular) => Math.max(220, String(e.data("label")).length * 11 + 90),
        height: 64,
        "background-color": "#1a2140",
        "background-opacity": 1,
        "border-width": 2,
        "border-color": "#8b9bff",
        label: (e: cytoscape.NodeSingular) => `${e.data("label")}\nproject`,
        "text-valign": "center",
        "text-halign": "center",
        "font-size": 17,
        "font-weight": 700,
        "line-height": 1.35,
        color: "#dfe4ff",
        "text-margin-x": 12,
        ...icon("project", "#b9c3ff", 22, 18),
      },
    },
    {
      selector: "node.collapsed",
      style: {
        label: (e: cytoscape.NodeSingular) => `${e.data("label")}\n${e.data("kids")} inside · double-click`,
        "text-valign": "center",
        "text-margin-y": 0,
        width: 180,
        height: 70,
        "line-height": 1.5,
      },
    },
    {
      selector: "node.symbol",
      style: {
        shape: "round-rectangle",
        "corner-radius": "9px",
        width: (e: cytoscape.NodeSingular) => nodeWidth(String(e.data("label"))),
        height: CODE_H,
        "background-color": LEVEL_STYLE.code.fill,
        "border-width": 1.6,
        "border-color": "#64748b",
        label: (e: cytoscape.NodeSingular) => `${e.data("label")}\n${e.data("sub")}`,
        ...icon("code", "#8b9bff"),
        // the pills sit inside along the top edge; the name below them (7.4)
        "text-margin-y": 9,
        "background-position-y": 37,
        "text-valign": "center",
        "text-halign": "center",
        "font-family": "'SF Mono', 'JetBrains Mono', Menlo, monospace",
        "font-size": 12.5,
        "line-height": 1.4,
        "text-max-width": "260px",
        "min-zoomed-font-size": 6,
      },
    },
    {
      // use cases (UI review 2.4): pills beside the node they exercise
      selector: "node.use_case",
      style: {
        shape: "round-rectangle", "corner-radius": "20px", width: (e: cytoscape.NodeSingular) => nodeWidth(String(e.data("label"))), height: 40,
        "background-color": "#211a0c", "border-width": 1.6, "border-color": "#fbbf24", "border-style": "dashed", color: "#fde68a",
        label: (e: cytoscape.NodeSingular) => `${e.data("label")}\n${e.data("sub")}`, "text-valign": "center", "text-halign": "center",
        ...icon("use_case", "#fbbf24"),
        "font-size": 11.5, "line-height": 1.35, "text-max-width": "260px",
      },
    },
    { selector: "node.use_case.uc-live", style: { "border-style": "solid", "border-color": "#2fbf8a", "background-color": "#0f2219", color: "#bbf7d0" } },
    // tests: light grey and dashed, not part of the application proper (7.1)
    { selector: "node.symbol.k-test", style: { "font-size": 11, "background-color": LEVEL_STYLE.test.fill, "border-style": "dashed", color: LEVEL_STYLE.test.text, ...icon("test", "#cbd5e1"), "background-position-y": 37 } },
    { selector: "node.symbol.k-class, node.symbol.k-enum, node.symbol.k-trait", style: { "corner-radius": "4px" } },
  ];
  for (const [k, v] of Object.entries(HEALTH)) {
    // code keeps its health on its border; its fill stays the code colour
    s.push({ selector: `node.symbol.h-${k}`, style: { "border-color": v.color } });
  }
  s.push(
    { selector: "node.symbol.h-pass", style: { "border-color": "#2fbf8a" } },
    { selector: "node.ghost", style: { "border-style": "dashed", "border-width": 2, "border-color": "#a78bfa", "background-color": "#16132a", "background-opacity": 0.7, color: "#d8ccff" } },
    { selector: "node.proposed", style: { "border-style": "dashed", "border-color": "#a78bfa", "border-width": 2.4, "underlay-color": "#a78bfa", "underlay-opacity": 0.18, "underlay-padding": 6, "underlay-shape": "round-rectangle" } as never },
    { selector: "node.symbol.h-uncovered", style: { "border-style": "dotted" } },
    { selector: "node.symbol.k-test", style: { "border-color": "#94a3b8", "border-style": "dashed", "background-color": LEVEL_STYLE.test.fill } },
    { selector: "node.symbol.h-history", style: { "border-color": "#56607a", "background-color": "#121826", color: "#c3c9d8" } },
    { selector: "node.h-history", style: { "border-color": "rgba(148,163,184,0.3)" } },
    // outside its C4 parent (D-183): orange until placed
    { selector: "node.misplaced", style: { "border-color": "#fb923c", "border-width": 3, "border-style": "solid", "underlay-color": "#fb923c", "underlay-opacity": 0.28, "underlay-padding": 8, "underlay-shape": "round-rectangle" } as never },
    // linked from a template (D-184): read-only, teal and dashed
    { selector: "node.linked", style: { "border-style": "dashed", "border-color": "#2dd4bf", "border-width": 2 } as never },
    { selector: "node.linked.misplaced", style: { "border-color": "#fb923c", "border-width": 3 } as never },
    // the node being given a new parent
    { selector: "node.reparenting", style: { "border-color": "#fbbf24", "border-width": 3, "border-style": "dashed" } as never },
    { selector: "node.drop-target", style: { "border-color": "#fbbf24", "border-width": 4, "background-opacity": 0.5 } as never },
    { selector: "node.changed", style: { "underlay-color": "#5eead4", "underlay-opacity": 0.25, "underlay-padding": 7, "underlay-shape": "round-rectangle" } as never },
    { selector: "node.focus", style: { "border-color": "#fbbf24", "border-width": 4, "underlay-color": "#fbbf24", "underlay-opacity": 0.6, "underlay-padding": 16, "underlay-shape": "round-rectangle" } as never },
    { selector: "node.focus.focus-dim", style: { "underlay-opacity": 0.12 } as never },
    { selector: "node.sel", style: { "underlay-color": "#8b9bff", "underlay-opacity": 0.35, "underlay-padding": 8, "underlay-shape": "round-rectangle", "border-width": 2.4 } as never },
    { selector: "node.hl", style: { "border-width": 2.4 } },
    { selector: ".dim", style: { opacity: 0.16 } },
    { selector: ".hidden", style: { display: "none" } },
    {
      selector: "edge",
      style: {
        width: 1.3,
        "curve-style": "bezier",
        "line-color": "rgba(139,155,255,0.38)",
        "target-arrow-color": "rgba(139,155,255,0.6)",
        "target-arrow-shape": "triangle",
        "arrow-scale": 0.75,
        opacity: 0.85,
      },
    },
    { selector: "edge.e-depends_on", style: { "line-style": "dashed", "line-color": "rgba(148,163,184,0.35)", "target-arrow-color": "rgba(148,163,184,0.55)" } },
    { selector: "edge.e-tested_with", style: { "line-style": "dotted", "line-color": "rgba(94,234,212,0.35)", "target-arrow-color": "rgba(94,234,212,0.55)" } },
    { selector: "edge.e-binds_to", style: { "line-color": "rgba(251,146,60,0.6)", "target-arrow-color": "rgba(251,146,60,0.8)", width: 2 } },
    {
      selector: "edge.e-interacts_with",
      style: { width: 1.8, "line-color": "rgba(199,206,224,0.55)", "target-arrow-color": "rgba(199,206,224,0.8)", label: "data(label)", "font-size": 10,
        color: "#c7cee0", "text-background-color": "#0b0f19", "text-background-opacity": 0.85, "text-background-padding": "2px", "text-rotation": "autorotate" },
    },
    // the project to its contexts (UI improvements 6.3): a quiet line, no arrow
    { selector: "edge.e-project_context", style: { "line-color": "rgba(139,155,255,0.28)", width: 1.4, "target-arrow-shape": "none", "curve-style": "straight", "target-distance-from-node": 34 } },
    { selector: "edge.e-exercises", style: { "line-style": "dotted", "line-color": "rgba(251,191,36,0.55)", "target-arrow-color": "rgba(251,191,36,0.8)" } },
    { selector: "edge.hl", style: { width: 2.2, opacity: 1 } },
    { selector: "edge.e-misplaced", style: { "line-color": "#fb923c", "target-arrow-color": "#fb923c", "line-style": "dashed", opacity: 0.95,
      label: "⚠ misplaced", "font-size": 9, color: "#fdba74", "text-background-color": "#0b0f19", "text-background-opacity": 0.85, "text-background-padding": "2px", "text-rotation": "autorotate" } as never },
    // Show in graph from a dependency: the line between the two pulses with them
    { selector: "edge.focus", style: { width: 4, opacity: 1, "line-color": "#fbbf24", "target-arrow-color": "#fbbf24", "line-style": "solid", "z-index": 99, "underlay-color": "#fbbf24", "underlay-opacity": 0.35, "underlay-padding": 5 } as never },
    { selector: "edge.focus.focus-dim", style: { "underlay-opacity": 0.05, width: 2.5 } as never },
    // ... and so does the node it was asked from, a little quieter
    { selector: "node.focus-from", style: { "border-color": "#fbbf24", "border-width": 3, "underlay-color": "#fbbf24", "underlay-opacity": 0.35, "underlay-padding": 10, "underlay-shape": "round-rectangle" } as never },
    { selector: "node.focus-from.focus-dim", style: { "underlay-opacity": 0.08 } as never },
  );
  return s;
}

const DEPTH_LABELS = ["Contexts", "Containers", "Components", "Code"];

export function SystemMap({ data, selected, highlight, onSelect, showTests, setShowTests, historyMode, children, onCy, layoutKey, focus, onFocused, reparent, onReparent, onTemplates }: {
  /** Open the template picker (D-184). */
  onTemplates?: () => void;
  /** A node being given a new parent (D-183): its next drag moves it between boxes. */
  reparent?: string | null;
  /** Where it was let go: a box of its natural parent level, or none (out of every box); `undefined` cancels. */
  onReparent?: (id: string, parent: string | null | undefined) => void;
  /** A node to show a person (Show in graph): its boxes unfold, the view moves to it, and it
   *  pulses until they look at it. `n` changes on every request. */
  focus?: { id: string; n: number; from?: string } | null;
  /** The focused node is on screen: where to put its lightbox can now be measured. */
  onFocused?: (id: string) => void;
  data: MapData | null; selected: string | null; highlight: Set<string> | null; onSelect: (id: string | null, node?: MapNode) => void;
  showTests: boolean; setShowTests: (b: boolean) => void; historyMode: boolean; children?: React.ReactNode;
  /** Where the person's arrangement of this graph is kept (the project's id). */
  layoutKey?: string;
  /** The Cytoscape instance, for layers drawn over the graph (in-node badges). */
  onCy?: (c: Core) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const cy = useRef<Core | null>(null);
  /** The node and edge ids last built into the canvas ("" for an empty canvas). */
  const lastIds = useRef("");
  const fitZoom = useRef(1);
  // programmatic fits/pans must not drive semantic zoom (only the user's zooming does)
  const auto = useRef(false);
  const [depthMode, setDepthMode] = useState<number | "auto">("auto");
  const [zoomDepth, setZoomDepth] = useState(4);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [q, setQ] = useState("");
  const [qOpen, setQOpen] = useState(false);
  const [qIdx, setQIdx] = useState(0);
  const onSelectRef = useRef(onSelect);
  onSelectRef.current = onSelect;
  const onCyRef = useRef(onCy);
  onCyRef.current = onCy;
  const depth = depthMode === "auto" ? zoomDepth : depthMode;
  const toast = useToast();
  // the person's arrangement: layout mode and the cells they dropped nodes in (8.2–8.4)
  const [arr, setArr] = useState<Arrangement>(() => loadArrangement(layoutKey));
  useEffect(() => { setArr(loadArrangement(layoutKey)); }, [layoutKey]);
  const arrRef = useRef(arr);
  arrRef.current = arr;
  // every change lays the graph out again, also one that leaves the cells as they were (a node
  // dropped where it was snaps back into its cell)
  const [rev, setRev] = useState(0);
  const changeArr = useCallback((next: Arrangement) => {
    relayoutBy.current = "arrangement";
    arrRef.current = next;
    setRev((r) => r + 1);
    setArr(next);
    saveArrangement(layoutKey, next);
  }, [layoutKey]);
  /** Where the node being dragged was picked up. */
  const grabbedAt = useRef<{ id: string; x: number; y: number } | null>(null);
  /** A node let go on a sibling trades places with it (8.2); let go anywhere else, it stays
   *  where it was put. Both are kept in the person's arrangement. */
  const dropRef = useRef<(n: cytoscape.NodeSingular) => void>(() => {});
  useEffect(() => {
    const c = cy.current;
    if (!c) return;
    c.nodes(".reparenting").removeClass("reparenting");
    if (reparent) c.getElementById(reparent).addClass("reparenting");
    if (!reparent) return;
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") onReparentRef.current?.(reparent, undefined); };
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, [reparent]);
  /** Change parent (D-183): the boxes of the moving node's natural parent level, measured
   *  when it was picked up (a box grows around a child being dragged, so it is measured before). */
  const reparentRef = useRef(reparent);
  reparentRef.current = reparent;
  const onReparentRef = useRef(onReparent);
  onReparentRef.current = onReparent;
  const boxesAt = useRef<{ id: string; depth: number; x1: number; y1: number; x2: number; y2: number }[] | null>(null);
  const NATURAL: Record<string, string> = { symbol: "component", component: "container", container: "context" };
  const boxesFor = (el: cytoscape.NodeSingular) => {
    const node = el.data("__node") as MapNode | undefined;
    const want = node ? NATURAL[node.level] : undefined;
    const c = cy.current;
    if (!want || !c) return [];
    const inside = new Set(el.descendants().map((d) => d.id()));
    return c.nodes().filter((n) => n.visible() && n.id() !== el.id() && !inside.has(n.id()) && (n.data("__node") as MapNode | undefined)?.level === want)
      .map((n) => ({ id: n.id(), depth: (n as cytoscape.NodeSingular).ancestors().length, ...n.boundingBox({}) }));
  };
  const targetAt = (p: { x: number; y: number }) => {
    const hit = (boxesAt.current ?? []).filter((b) => p.x > b.x1 && p.x < b.x2 && p.y > b.y1 && p.y < b.y2);
    hit.sort((a, b) => b.depth - a.depth);
    return hit[0]?.id ?? null;
  };
  dropRef.current = (el) => {
    const node = el.data("__node") as MapNode | undefined;
    const a = arrRef.current;
    const from = grabbedAt.current;
    // a box carries what it holds, and Cytoscape reports each of those as let go too: only the
    // node the person picked up is a drop
    if (!from || from.id !== el.id()) return;
    grabbedAt.current = null;
    if (node && reparentRef.current === node.id && boxesAt.current) {
      const to = targetAt(el.position());
      cy.current?.nodes(".drop-target").removeClass("drop-target");
      boxesAt.current = null;
      // where it lands is laid out afresh: no offset carried into the new box
      const offsets = { ...a.offsets };
      delete offsets[node.id];
      changeArr({ ...a, offsets });
      onReparentRef.current?.(node.id, to === node.parent ? undefined : to);
      return;
    }
    if (!node || node.level === "project") { changeArr({ ...a }); return; }
    const key = gridKey(node.parent && !byId.get(node.parent) ? { ...node, parent: null } : node);
    const g = grids.current.get(key);
    const p = el.position();
    const cells = g ? dropInGrid(g, node.id, p.x, p.y) : null;
    const to = cells?.[node.id];
    const traded = !!(g && to && Object.entries(g.cells).some(([id, c]) => id !== node.id && c.r === to.r && c.c === to.c));
    if (cells && traded) {
      // onto a sibling: the two trade cells, and both sit in their cells again
      const offsets = { ...a.offsets };
      for (const [id, c] of Object.entries(g!.cells)) if (c.r === to!.r && c.c === to!.c) delete offsets[id];
      delete offsets[node.id];
      changeArr({ ...a, cells: { ...a.cells, [key]: cells }, offsets });
      return;
    }
    const dx = p.x - from.x, dy = p.y - from.y;
    if (Math.hypot(dx, dy) < 2) { changeArr({ ...a }); return; }
    const was = a.offsets[node.id] ?? { x: 0, y: 0 };
    changeArr({ ...a, offsets: { ...a.offsets, [node.id]: { x: was.x + dx, y: was.y + dy } } });
  };
  const [layoutOpen, setLayoutOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const setMode = (mode: LayoutMode) => changeArr({ ...arr, mode, cells: {}, offsets: {} });
  const untangle = () => {
    if (!data) return;
    setBusy(true);
    // let the menu show it is working before the search takes the main thread
    window.setTimeout(() => {
      const c = cy.current;
      const r = minimizeCrossings(data, showTests, { aspect: c ? Math.max(0.6, c.width() / Math.max(c.height(), 1)) : 1.6, visible: shown ?? undefined, mode: arr.mode, cells: arr.cells, offsets: arr.offsets });
      setBusy(false);
      if (r.after < r.before) {
        changeArr({ ...arr, cells: { ...arr.cells, ...r.cells }, offsets: r.offsets });
        toast("success", `Lines crossed or hidden under nodes: ${r.before} → ${r.after}`);
      } else toast("info", r.before === 0 ? "No lines cross or run under a node." : `No better arrangement found (${r.before} lines crossed or under nodes).`);
    }, 30);
  };
  const arrKey = useMemo(() => JSON.stringify([arr.mode, arr.cells, arr.offsets]), [arr]);
  /** The grids of the last layout, to snap a dropped node into a cell. */
  const grids = useRef<Map<string, Grid>>(new Map());
  /** Why the next layout runs: a drop or a new arrangement animates and keeps the view. */
  const relayoutBy = useRef<"arrangement" | null>(null);
  // A large map (an imported repository) opens folded to its containers. Every map draws and
  // lays out only what is shown, so a folded level sits close together and an unfolded one
  // pushes its neighbours apart (UI improvements 8.1); a double-click unfolds a box.
  const large = useMemo(() => !!data && isLargeMap(data, showTests), [data, showTests]);
  const largeRef = useRef(false);
  largeRef.current = large;
  useEffect(() => {
    if (large) setDepthMode((d) => (d === "auto" ? 2 : d));
    // the whole of a large map at code depth is far wider than a small one: let it fit
    cy.current?.minZoom(large ? 0.02 : 0.12);
  }, [large]);
  const shown = useMemo(() => (data ? visibleIds(data, depth, expanded, showTests) : null), [data, depth, expanded, showTests]);
  /** What the last folded view showed, to tell an unfolded node from a change of depth. */
  const lastShown = useRef<{ depth: number; expanded: Set<string> } | null>(null);

  // create once
  useEffect(() => {
    if (!ref.current) return;
    const c = cytoscape({ container: ref.current, style: style(), wheelSensitivity: 0.25, minZoom: 0.12, maxZoom: 3, boxSelectionEnabled: false });
    cy.current = c;
    c.on("tap", "node", (e) => {
      // control-click is a right-click (the Design menu), not a selection
      if ((e.originalEvent as MouseEvent | undefined)?.ctrlKey) return;
      const id = e.target.id();
      onSelectRef.current(id, e.target.data("__node"));
    });
    c.on("tap", (e) => { if (e.target === c) onSelectRef.current(null); });
    c.on("grab", "node", (e) => {
      const p = e.target.position();
      grabbedAt.current = { id: e.target.id(), x: p.x, y: p.y };
      boxesAt.current = reparentRef.current === e.target.id() ? boxesFor(e.target) : null;
    });
    c.on("drag", "node", (e) => {
      if (!boxesAt.current || reparentRef.current !== e.target.id()) return;
      const t = targetAt(e.target.position());
      c.nodes(".drop-target").removeClass("drop-target");
      if (t) c.getElementById(t).addClass("drop-target");
    });
    c.on("dragfree", "node", (e) => dropRef.current(e.target));
    c.on("dbltap", "node", (e) => {
      const id = e.target.id();
      // a double-click on a node that holds others folds or unfolds it; it is not a request to
      // edit it, so the overlay its first click opened goes away. (Cytoscape reports any two
      // clicks within 250ms as a double-click, also on two different nodes: code and use cases
      // have nothing to fold, and stay selected.)
      if (["context", "container", "component"].includes(String(e.target.data("level")))) onSelectRef.current(null);
      setExpanded((s) => { const n = new Set(s); if (n.has(id)) n.delete(id); else n.add(id); return n; });
    });
    c.on("zoom", () => { if (!auto.current) setZoomDepth(depthForZoom(c.zoom() / (fitZoom.current || 1))); });
    (window as unknown as { __kodehubCy: Core }).__kodehubCy = c;
    onCyRef.current?.(c);
    let fitTimer: number | undefined;
    const ro = new ResizeObserver(() => {
      c.resize();
      // pane resized (node panel docked, terminal opened…): refit if content no longer fits
      window.clearTimeout(fitTimer);
      fitTimer = window.setTimeout(() => {
        const vis = c.nodes(":visible");
        if (vis.empty()) return;
        const bb = vis.boundingBox();
        const ext = c.extent();
        if (bb.x1 < ext.x1 || bb.x2 > ext.x2 || bb.y1 < ext.y1 + TOOLBAR_CLEAR / c.zoom() || bb.y2 > ext.y2) {
          auto.current = true;
          c.animate(fitView(c, vis, 40) as never, { duration: 250, complete: () => { fitZoom.current = c.zoom(); auto.current = false; } } as never);
        }
      }, 120);
    });
    if (ref.current) ro.observe(ref.current);
    // a new canvas starts empty: the elements effect below must build it again, also when the
    // data was already here at mount (the graph is first shown after the project page)
    return () => { ro.disconnect(); c.destroy(); lastIds.current = ""; };
  }, []);

  // Pinch and ⌘/Ctrl-scroll anywhere over the map zoom the map, never the browser page. Over the
  // canvas Cytoscape handles it; over the HTML laid on top (badges, labels, the grid) the event
  // never reaches Cytoscape, so the browser used to zoom the whole page instead.
  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      const target = e.target as HTMLElement;
      if (ref.current?.contains(target)) return; // Cytoscape's own handler
      const zoomGesture = e.ctrlKey || e.metaKey;
      if (zoomGesture) e.preventDefault();
      const c = cy.current;
      const overMap = target === el || !!target.closest(".badge-layer, .map-grid");
      if (!c || !overMap) return;
      e.preventDefault();
      const rect = (c.container() as HTMLElement).getBoundingClientRect();
      // a pinch gives small deltas with ctrlKey set; a mouse wheel gives large ones
      const factor = Math.pow(2, -e.deltaY * (zoomGesture ? 0.01 : 0.002));
      c.zoom({ level: c.zoom() * factor, renderedPosition: { x: e.clientX - rect.left, y: e.clientY - rect.top } });
    };
    // Safari reports pinches as gesture events
    const stop = (e: Event) => e.preventDefault();
    el.addEventListener("wheel", onWheel, { passive: false });
    el.addEventListener("gesturestart", stop);
    el.addEventListener("gesturechange", stop);
    return () => {
      el.removeEventListener("wheel", onWheel);
      el.removeEventListener("gesturestart", stop);
      el.removeEventListener("gesturechange", stop);
    };
  }, []);

  const byId = useMemo(() => new Map((data?.nodes ?? []).map((n) => [n.id, n])), [data]);
  // nodes and edges: a new relationship drawn on the Design graph must reach Cytoscape too
  // a node's parent is part of the structure: a node given a new parent (D-183) is drawn afresh
  const idsKey = useMemo(() => (data?.nodes ?? []).filter((n) => shownOnMap(n, showTests)).map((n) => `${n.id}<${n.parent ?? ""}`).sort().join("|")
    + "#" + (data?.edges ?? []).map((e) => e.id).sort().join("|") + `|t${showTests}`
    // only what is shown is drawn: folding and unfolding change what is drawn, and so does a
    // new arrangement
    + `|d${depth}|${[...expanded].sort().join(",")}|${arrKey}|r${rev}`, [data, showTests, depth, expanded, arrKey, rev]);

  // (re)build elements when the node set changes; otherwise patch classes in place
  useEffect(() => {
    const c = cy.current;
    if (!c || !data) return;
    const els = buildElements(data, { showTests, highlight, selected })
      .filter((e) => !shown || (e.group === "nodes" ? shown.has(e.data.id as string) : shown.has(e.data.source as string) && shown.has(e.data.target as string)))
      // a folded box is drawn as a box of its own, not around code that is not drawn
      .map((e) => (shown && e.group === "nodes" && e.data.parent && !shown.has(e.data.parent as string) ? { ...e, data: { ...e.data, parent: undefined } } : e));
    if (lastIds.current !== idsKey) {
      const positions = new Map<string, cytoscape.Position>();
      c.nodes().forEach((n) => { positions.set(n.id(), { ...n.position() }); });
      const firstLayout = lastIds.current === "";
      lastIds.current = idsKey;
      const before = lastShown.current;
      const by = relayoutBy.current;
      relayoutBy.current = null;
      // a change of depth by zooming keeps the box under the middle of the view where it was
      const zooming = !firstLayout && !by && depthMode === "auto" && !!before && before.depth !== depth && before.expanded === expanded;
      let anchor: { id: string; x: number; y: number } | null = null;
      if (zooming) {
        const mid = { x: c.width() / 2, y: c.height() / 2 };
        let best = Infinity;
        c.nodes(":visible").forEach((n) => {
          if (!shown?.has(n.id())) return;
          const bb = n.renderedBoundingBox({});
          const d = Math.hypot((bb.x1 + bb.x2) / 2 - mid.x, (bb.y1 + bb.y2) / 2 - mid.y) - (bb.w * bb.h > 0 && mid.x > bb.x1 && mid.x < bb.x2 && mid.y > bb.y1 && mid.y < bb.y2 ? 1e6 / Math.sqrt(bb.w * bb.h) : 0);
          if (d < best) { best = d; anchor = { id: n.id(), x: bb.x1, y: bb.y1 }; }
        });
      }
      c.elements().remove();
      c.add(els.map((e) => ({ ...e, data: { ...e.data, __node: byId.get(e.data.id as string) } })) as never);
      applyVisibility();
      // a node drawn again starts where it was; a new one where its nearest drawn parent was
      c.nodes().forEach((n) => {
        let id: string | null | undefined = n.id();
        while (id && !positions.has(id)) id = byId.get(id)?.parent;
        const p = id ? positions.get(id) : undefined;
        if (p) n.position(p);
      });
      const r = layoutGraph(data, showTests, { aspect: Math.max(0.6, c.width() / Math.max(c.height(), 1)), visible: shown ?? undefined, mode: arr.mode, cells: arr.cells });
      grids.current = r.grids;
      // where a person moved a node, it stays: a box's move carries everything inside it
      const pos = new Map(r.pos);
      const moved = arr.offsets;
      if (Object.keys(moved).length) {
        for (const [id, p] of r.pos) {
          let x = p.x, y = p.y;
          for (let a: string | null | undefined = id; a; a = byId.get(a)?.parent) {
            const o = moved[a];
            if (o) { x += o.x; y += o.y; }
          }
          pos.set(id, { x, y });
        }
      }
      // what was unfolded since the last folded view (none after a change of depth)
      lastShown.current = shown ? { depth, expanded } : null;
      const opened = shown && before && before.depth === depth ? [...expanded].filter((id) => !before.expanded.has(id)) : [];
      const layout = c.layout({
        name: "preset",
        positions: (n: cytoscape.NodeSingular) => pos.get(n.id()) ?? n.position(),
        animate: !firstLayout && !zooming, animationDuration: 320, fit: false, padding: 40,
      } as never);
      layout.one("layoutstop", () => {
        if (firstLayout) {
          auto.current = true;
          c.viewport(fitView(c, c.nodes(":visible"), 46));
          fitZoom.current = c.zoom();
          auto.current = false;
          if (depthMode === "auto") setZoomDepth(4);
          return;
        }
        if (zooming && anchor) {
          const a: { id: string; x: number; y: number } = anchor;
          const n = c.getElementById(a.id);
          if (n.nonempty()) { const bb = n.renderedBoundingBox({}); auto.current = true; c.panBy({ x: a.x - bb.x1, y: a.y - bb.y1 }); auto.current = false; }
          return;
        }
        if (shown && !by) {
          // the same view with new data (a node was added): the reader keeps their place
          if (before && before.depth === depth && before.expanded === expanded) return;
          // a folded view was redrawn: show what was unfolded, else the whole map
          const target = opened.length ? c.getElementById(opened[opened.length - 1]) : c.nodes();
          if (target.empty()) return;
          auto.current = true;
          c.animate(fitView(c, target, 46) as never, { duration: 250, complete: () => { if (!opened.length) fitZoom.current = c.zoom(); auto.current = false; } } as never);
          return;
        }
        // new nodes pushed content out of view → refit (keeps the map whole after merges)
        const bb = c.nodes(":visible").boundingBox();
        const ext = c.extent();
        if (bb.x1 < ext.x1 || bb.x2 > ext.x2 || bb.y1 < ext.y1 + TOOLBAR_CLEAR / c.zoom() || bb.y2 > ext.y2) {
          auto.current = true;
          c.animate(fitView(c, c.nodes(":visible"), 46) as never, {
            duration: 300,
            complete: () => { fitZoom.current = c.zoom(); auto.current = false; },
          } as never);
        }
      });
      layout.run();
    } else {
      c.batch(() => {
        for (const e of els) {
          const el = c.getElementById(e.data.id as string);
          if (!el.nonempty()) continue;
          const hidden = el.hasClass("hidden");
          const collapsed = el.hasClass("collapsed");
          // a node being shown (Show in graph) keeps pulsing through a change of selection
          const focused = (el.hasClass("focus") ? " focus" : "") + (el.hasClass("focus-from") ? " focus-from" : "") + (el.hasClass("focus-dim") ? " focus-dim" : "");
          el.data({ ...e.data, __node: byId.get(e.data.id as string) });
          // a colour that was cleared is taken off the drawn node too (data() only adds)
          if (e.data.color === undefined && el.data("color") !== undefined) el.removeData("color");
          el.classes(e.classes + (hidden ? " hidden" : "") + (collapsed ? " collapsed" : "") + focused + (reparentRef.current === e.data.id ? " reparenting" : ""));
        }
      });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [data, idsKey, highlight, selected]);

  function applyVisibility() {
    const c = cy.current;
    if (!c) return;
    c.batch(() => {
      c.nodes().forEach((n) => {
        const node = byId.get(n.id());
        if (!node) return;
        if (shown) {
          // a large map draws only what is shown; a box whose contents are not drawn is folded
          n.removeClass("hidden");
          n.toggleClass("collapsed", Number(n.data("kids")) > 0 && n.children().empty());
          return;
        }
        const vis = isVisible(node, byId, depth, expanded);
        n.toggleClass("hidden", !vis);
        const kids = n.children().toArray();
        const kidVisible = kids.map((k) => { const kn = byId.get(k.id()); return kn ? isVisible(kn, byId, depth, expanded) : false; });
        n.toggleClass("collapsed", vis && kids.length > 0 && kidVisible.every((v) => !v));
      });
    });
  }

  useEffect(() => {
    applyVisibility();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [depth, expanded, idsKey]);

  // centre on selection
  useEffect(() => {
    const c = cy.current;
    if (!c || !selected) return;
    const n = c.getElementById(selected);
    if (n.nonempty() && !n.hasClass("hidden") && n.data("level") === "symbol") {
      // the node panel docks beside the map (the canvas resizes): re-centre once it has
      window.setTimeout(() => {
        c.resize();
        const rp = n.renderedPosition();
        if (rp.x > c.width() - 80 || rp.x < 80 || rp.y < 70 || rp.y > c.height() - 50) {
          const z = c.zoom();
          const p = n.position();
          c.animate({ pan: { x: c.width() / 2 - p.x * z, y: c.height() / 2 - p.y * z } } as never, { duration: 300 });
        }
      }, 60);
    }
  }, [selected]);

  // Show in graph: unfold the boxes around the node, bring it into view and make it pulse
  const onFocusedRef = useRef(onFocused);
  onFocusedRef.current = onFocused;
  useEffect(() => {
    if (!focus || !data) return;
    const target = byId.get(focus.id);
    const from = focus.from && focus.from !== focus.id ? byId.get(focus.from) : undefined;
    const around: string[] = [];
    for (let p = target?.parent; p; p = byId.get(p)?.parent) around.push(p);
    for (let p = from?.parent; p; p = byId.get(p)?.parent) around.push(p);
    const folded = around.some((a) => !expanded.has(a));
    if (folded) setExpanded((s) => { const n = new Set(s); around.forEach((a) => n.add(a)); return n; });
    // tests and planted fixtures are drawn only with tests shown
    const needTests = (!!target && !shownOnMap(target, showTests)) || (!!from && !shownOnMap(from, showTests));
    if (needTests) setShowTests(true);
    let stop = false, tries = 0;
    const timers: number[] = [];
    const later = (f: () => void, ms: number) => { timers.push(window.setTimeout(f, ms)); };
    const go = () => {
      if (stop) return;
      const c = cy.current;
      const n = c?.getElementById(focus.id);
      if (!c || !n || n.empty() || !n.visible()) {
        if (tries++ < 30) later(go, 100); else onFocusedRef.current?.(focus.id);
        return;
      }
      // the node goes to the left third of the view, so its lightbox has room beside it
      const src = from ? c.getElementById(from.id) : undefined;
      const both = src && src.nonempty() && src.visible() ? src : undefined;
      // the line between them, either way round
      const line = both ? n.edgesWith(both) : undefined;
      let z = Math.max(c.zoom(), 1);
      let p = n.position();
      if (both) {
        // both ends in view when they fit, the target still left of the middle
        const a = both.position();
        const span = Math.max(Math.abs(a.x - p.x) / (c.width() * 0.55), Math.abs(a.y - p.y) / (c.height() * 0.7), 1e-6);
        z = Math.max(0.35, Math.min(z, 1 / span));
        p = { x: (a.x + p.x) / 2, y: (a.y + p.y) / 2 };
      }
      auto.current = true;
      let done = false;
      const arrived = () => {
          if (done) return;
          done = true;
          auto.current = false;
          if (stop) return;
          onFocusedRef.current?.(focus.id);
          c.elements(".focus, .focus-from").removeClass("focus focus-from focus-dim");
          n.addClass("focus");
          both?.addClass("focus-from");
          line?.addClass("focus");
          const all = n.union(both ?? c.collection()).union(line ?? c.collection());
          for (let i = 1; i <= 8; i++) later(() => all.toggleClass("focus-dim", i % 2 === 1), i * 380);
          later(() => all.removeClass("focus focus-from focus-dim"), 8000);
      };
      // another animation of the view may cut this one short: the pulse starts regardless
      c.animate({ zoom: z, pan: { x: c.width() * 0.3 - p.x * z, y: c.height() * 0.45 - p.y * z } } as never, { duration: 300, complete: arrived } as never);
      later(arrived, 450);
    };
    // a box that unfolds lays the graph out again first
    later(go, folded || needTests ? 750 : 80);
    return () => { stop = true; timers.forEach((t) => window.clearTimeout(t)); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus?.n]);

  const matches = useMemo(() => {
    const t = q.trim().toLowerCase();
    if (!t || !data) return [];
    return data.nodes.filter((n) => n.label.toLowerCase().includes(t)).slice(0, 12);
  }, [q, data]);

  const choose = (n: MapNode) => {
    setQ(""); setQOpen(false);
    // make sure it's visible
    let p = n.parent ? byId.get(n.parent) : undefined;
    const ex = new Set(expanded);
    while (p) { ex.add(p.id); p = p.parent ? byId.get(p.parent) : undefined; }
    setExpanded(ex);
    if (n.kind === "test" && !showTests) setShowTests(true);
    onSelect(n.id, n);
    const c = cy.current;
    window.setTimeout(() => {
      const el = c?.getElementById(n.id);
      if (!c || !el?.nonempty()) return;
      const z = Math.max(c.zoom(), fitZoom.current);
      const visibleW = c.width();
      const p = el.position();
      c.animate({ zoom: z, pan: { x: visibleW / 2 - p.x * z, y: c.height() / 2 - p.y * z } } as never, { duration: 350 });
    }, 60);
  };

  const setDepth = (d: number | "auto") => {
    setDepthMode(d);
    setExpanded(new Set());
    const c = cy.current;
    if (c && d !== "auto" && !largeRef.current) window.setTimeout(() => c.animate(fitView(c, c.nodes(":visible"), 50) as never, { duration: 300 }), 30);
    if (c && d === "auto") window.setTimeout(() => { c.viewport(fitView(c, c.nodes(":visible"), 50)); fitZoom.current = c.zoom(); setZoomDepth(4); }, 30);
  };

  return (
    <div className="map-wrap" data-testid="system-map" ref={wrapRef}>
      <div className="map-grid" />
      <div className="map-canvas" ref={ref} />
      <div className="map-toolbar">
        <div className="glass search" style={{ position: "relative" }}>
          <Search size={14} />
          <input
            placeholder="Find a node…  ⌘K"
            value={q}
            id="map-search"
            data-testid="map-search"
            onChange={(e) => { setQ(e.target.value); setQOpen(true); setQIdx(0); }}
            onFocus={() => setQOpen(true)}
            onBlur={() => window.setTimeout(() => setQOpen(false), 150)}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") { setQIdx((i) => Math.min(i + 1, matches.length - 1)); e.preventDefault(); }
              if (e.key === "ArrowUp") { setQIdx((i) => Math.max(i - 1, 0)); e.preventDefault(); }
              if (e.key === "Enter" && matches[qIdx]) choose(matches[qIdx]);
              if (e.key === "Escape") { setQ(""); (e.target as HTMLInputElement).blur(); }
            }}
          />
          {qOpen && matches.length > 0 && (
            <div className="search-results glass">
              {matches.map((m, i) => (
                <div key={m.id} className={`search-item ${i === qIdx ? "on" : ""}`} onMouseDown={() => choose(m)} data-testid={`search-result-${localKey(m.key)}`}>
                  <span className="dot" style={{ background: HEALTH[m.health]?.color ?? "#64748b" }} />
                  <span className="mono" style={{ flex: 1 }}>{m.label}</span>
                  <span className="faint" style={{ fontSize: 11 }}>{m.level === "symbol" ? `${m.kind} · ${m.language}` : m.level}</span>
                </div>
              ))}
            </div>
          )}
        </div>
        <div className="glass seg" role="group" aria-label="Zoom level">
          <button className={depthMode === "auto" ? "on" : ""} onClick={() => setDepth("auto")} title="Semantic zoom follows the zoom level"><Layers size={12} /> Auto</button>
          {DEPTH_LABELS.map((l, i) => (
            <button key={l} className={depthMode === i + 1 ? "on" : ""} onClick={() => setDepth(i + 1)} data-testid={`depth-${LEVELS[i]}`} title={l}>
              <span className="lbl-long">{l}</span><span className="lbl-short">{["Ctx", "Ctr", "Cmp", "Code"][i]}</span>
            </button>
          ))}
        </div>
        <div className="glass seg">
          <button className={showTests ? "on" : ""} onClick={() => setShowTests(!showTests)} data-testid="toggle-tests" title="Show test symbols and planted fixtures">Tests</button>
        </div>
        {onTemplates && !historyMode && (
          <div className="glass seg">
            <Hint tip="Bring in contexts, containers, components or code saved as templates, by link or by copy.">
              <button onClick={onTemplates} data-testid="map-templates">Templates</button>
            </Hint>
          </div>
        )}
        <div className="layout-menu-wrap">
          <div className="glass seg">
            <button className={layoutOpen ? "on" : ""} onClick={() => setLayoutOpen((o) => !o)} data-testid="layout-menu" aria-haspopup="menu" aria-expanded={layoutOpen}>Layout</button>
          </div>
          {layoutOpen && (
            <div className="menu glass layout-menu" role="menu" data-testid="layout-menu-list" onMouseLeave={() => setLayoutOpen(false)}>
              <div className="menu-label">Arrange</div>
              {([
                ["auto", "Automatic", "Callers left of what they call; containers stacked, components side by side or below, whichever fits the screen."],
                ["star", "Star", "The project in the middle, everything else around it. Inside a box, the part with the most connections is in the middle."],
                ["lr", "Left to right", "Every set of siblings in one row."],
                ["td", "Top down", "Every set of siblings in one column; code flows downwards."],
                ["grid", "Best fit", "Siblings wrap into a grid shaped like the screen."],
              ] as [LayoutMode, string, string][]).map(([m, label, tip]) => (
                <Hint key={m} tip={tip} as="div">
                  <button className={`menu-item ${arr.mode === m ? "on" : ""}`} role="menuitemradio" aria-checked={arr.mode === m} onClick={() => setMode(m)} data-testid={`layout-${m}`}>
                    <span className="menu-check">{arr.mode === m ? "●" : ""}</span>{label}
                  </button>
                </Hint>
              ))}
              <div className="menu-sep" />
              <div className="menu-label">Adjust</div>
              <Hint tip="Moves siblings between their cells, and nudges code a little, while that lowers the number of lines that cross or run underneath a node, ideally to none. Your arrangement is kept where it does not add crossings." as="div">
                <button className="menu-item" role="menuitem" onClick={untangle} disabled={busy} data-testid="layout-untangle">{busy ? <span className="spin" /> : <span className="menu-check" />}Minimize line crossings</button>
              </Hint>
              <button className="menu-item" role="menuitem" onClick={() => changeArr({ ...arr, cells: {}, offsets: {} })} disabled={!Object.keys(arr.cells).length && !Object.keys(arr.offsets).length} data-testid="layout-reset">
                <span className="menu-check" />Forget where I placed nodes
              </button>
              <div className="menu-sep" />
              <label className="menu-item menu-toggle" data-testid="layout-save">
                <input type="checkbox" checked={arr.save} onChange={(e) => changeArr({ ...arr, save: e.target.checked })} />
                Save positions I place nodes in
              </label>
              <div className="menu-note">Drag a node to move it: it stays where you let go.{arr.mode === "star" ? "" : " Drop it on a sibling and the two trade places."}</div>
            </div>
          )}
        </div>
        <span className="spacer" />
        {depthMode === "auto" && depth < 4 && <div className="glass seg"><button className="on" style={{ cursor: "default" }} title="Semantic zoom level">Showing {DEPTH_LABELS[depth - 1].toLowerCase()}</button></div>}
      </div>
      {children}
      {reparent && (
        <div className="connect-banner glass" data-testid="reparent-banner">
          <span>Drag <b>{byId.get(reparent)?.label ?? "the node"}</b> into its new {({ symbol: "component", component: "container", container: "context" } as Record<string, string>)[byId.get(reparent)?.level ?? ""] ?? "parent"}, or outside every box to leave it unplaced for now.</span>
          <button className="btn sm" onClick={() => onReparent?.(reparent, undefined)} data-testid="reparent-cancel">Cancel</button>
        </div>
      )}
      <div className="map-legend glass" data-testid="map-legend">
        <div className="legend-row">
          {(["context", "container", "component", "code", "test"] as const).map((k) => (
            <span key={k}><i className={`swatch ${k === "container" || k === "test" ? "dashed" : ""}`} style={{ background: LEVEL_STYLE[k].fill, borderColor: LEVEL_STYLE[k].line }} />{LEVEL_STYLE[k].label}</span>
          ))}
        </div>
        <div className="legend-row">
        <span><i className="dot" style={{ background: "var(--pass)" }} />passing</span>
        <span><i className="dot" style={{ background: "var(--risk)" }} />at risk</span>
        <span><i className="untested-dot" />untested</span>
        <span><i className="dot" style={{ background: "var(--fail)" }} />failing</span>
        <span><i className="dot" style={{ background: "var(--orphan)" }} />orphan</span>
        <span><i className="dot" style={{ background: "#fb923c" }} />misplaced</span>
        <span><i className="dot" style={{ background: "#2dd4bf" }} />linked</span>
        <span><i className="ghost-dot" />new · Δ changed</span>
        {historyMode && <span><i className="dot" style={{ background: "var(--teal)" }} />changed since then</span>}
        </div>
      </div>
      <div className="map-zoom glass">
        <button aria-label="Zoom in" onClick={() => cy.current?.zoom({ level: cy.current.zoom() * 1.25, renderedPosition: { x: cy.current.width() / 2, y: cy.current.height() / 2 } })}>+</button>
        <button aria-label="Zoom out" onClick={() => cy.current?.zoom({ level: cy.current.zoom() / 1.25, renderedPosition: { x: cy.current.width() / 2, y: cy.current.height() / 2 } })}>−</button>
        <button aria-label="Fit" onClick={() => { const c = cy.current; if (c) c.animate(fitView(c, c.nodes(":visible"), 50) as never, { duration: 300 }); }}><Fit size={14} /></button>
      </div>
    </div>
  );
}
