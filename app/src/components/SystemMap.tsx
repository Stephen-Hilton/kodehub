import cytoscape, { type Core, type StylesheetJson } from "cytoscape";
import fcose from "cytoscape-fcose";
import { useEffect, useMemo, useRef, useState } from "react";
import { localKey, type MapData, type MapNode } from "../lib/api";
import { HEALTH } from "../lib/health";
import { buildElements, computeLayout, depthForZoom, isLargeMap, isVisible, LEVELS, nodeWidth, shownOnMap, visibleIds } from "../lib/mapModel";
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
    { selector: "node.context", style: { "background-color": "#0d1220", "border-color": "rgba(139,155,255,0.35)", "font-size": 18, padding: "30px", color: "#b9c3ff" } },
    { selector: "node.container", style: { "background-color": "#111829", "border-style": "dashed", "border-color": "rgba(148,163,184,0.25)" } },
    { selector: "node.component", style: { "background-color": "#141c2e", "border-color": "rgba(148,163,184,0.28)", color: "#d6dcea" } },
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
        height: 44,
        "background-color": "#121a29",
        "border-width": 1.6,
        "border-color": "#64748b",
        label: (e: cytoscape.NodeSingular) => `${e.data("label")}\n${e.data("sub")}`,
        ...icon("code", "#8b9bff"),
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
    { selector: "node.symbol.k-test", style: { height: 38, "font-size": 11, "background-color": "#0f1522", color: "#aab3c7", ...icon("test", "#94a3b8") } },
    { selector: "node.symbol.k-class, node.symbol.k-enum, node.symbol.k-trait", style: { "corner-radius": "4px" } },
  ];
  for (const [k, v] of Object.entries(HEALTH)) {
    s.push({ selector: `node.symbol.h-${k}`, style: { "border-color": v.color, "background-color": blend(v.color) } });
    s.push({ selector: `node.component.h-${k}, node.container.h-${k}, node.context.h-${k}`, style: { "border-color": v.color, "border-opacity": 0.55 } as never });
  }
  s.push(
    { selector: "node.symbol.h-pass", style: { "border-color": "#2fbf8a" } },
    { selector: "node.ghost", style: { "border-style": "dashed", "border-width": 2, "border-color": "#a78bfa", "background-color": "#16132a", "background-opacity": 0.7, color: "#d8ccff" } },
    { selector: "node.proposed", style: { "border-style": "dashed", "border-color": "#a78bfa", "border-width": 2.4, "underlay-color": "#a78bfa", "underlay-opacity": 0.18, "underlay-padding": 6, "underlay-shape": "round-rectangle" } as never },
    { selector: "node.symbol.h-uncovered", style: { "border-style": "dotted", "background-color": "#121a29" } },
    { selector: "node.symbol.h-history", style: { "border-color": "#56607a", "background-color": "#121826", color: "#c3c9d8" } },
    { selector: "node.h-history", style: { "border-color": "rgba(148,163,184,0.3)" } },
    { selector: "node.changed", style: { "underlay-color": "#5eead4", "underlay-opacity": 0.25, "underlay-padding": 7, "underlay-shape": "round-rectangle" } as never },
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
  );
  return s;
}

function blend(hex: string): string {
  // darken a health colour into a tinted node background
  const n = parseInt(hex.slice(1), 16);
  const r = (n >> 16) & 255, g = (n >> 8) & 255, b = n & 255;
  const mix = (c: number, base: number) => Math.round(base + (c - base) * 0.13);
  return `rgb(${mix(r, 18)}, ${mix(g, 26)}, ${mix(b, 41)})`;
}

const DEPTH_LABELS = ["Contexts", "Containers", "Components", "Code"];

export function SystemMap({ data, selected, highlight, onSelect, showTests, setShowTests, historyMode, children, onCy }: {
  data: MapData | null; selected: string | null; highlight: Set<string> | null; onSelect: (id: string | null, node?: MapNode) => void;
  showTests: boolean; setShowTests: (b: boolean) => void; historyMode: boolean; children?: React.ReactNode;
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
  // A large map (an imported repository) opens folded to its containers. Only what is shown
  // is drawn and laid out, so it fits the screen; a double-click unfolds a component to its
  // components, and a component to its code. A small map keeps every node drawn (hidden levels keep their place), as before.
  const large = useMemo(() => !!data && isLargeMap(data, showTests), [data, showTests]);
  const largeRef = useRef(false);
  largeRef.current = large;
  useEffect(() => {
    if (large) setDepthMode((d) => (d === "auto" ? 2 : d));
    // the whole of a large map at code depth is far wider than a small one: let it fit
    cy.current?.minZoom(large ? 0.02 : 0.12);
  }, [large]);
  const shown = useMemo(() => (large && data ? visibleIds(data, depth, expanded, showTests) : null), [large, data, depth, expanded, showTests]);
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
  const idsKey = useMemo(() => (data?.nodes ?? []).filter((n) => shownOnMap(n, showTests)).map((n) => n.id).sort().join("|")
    + "#" + (data?.edges ?? []).map((e) => e.id).sort().join("|") + `|t${showTests}`
    // a large map draws only what is shown: folding and unfolding change what is drawn
    + (large ? `|d${depth}|${[...expanded].sort().join(",")}` : ""), [data, showTests, large, depth, expanded]);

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
      c.elements().remove();
      c.add(els.map((e) => ({ ...e, data: { ...e.data, __node: byId.get(e.data.id as string) } })) as never);
      applyVisibility();
      c.nodes().forEach((n) => { const p = positions.get(n.id()); if (p) n.position(p); });
      const pos = computeLayout(data, showTests, Math.max(0.6, c.width() / Math.max(c.height(), 1)), shown ?? undefined);
      // what was unfolded since the last folded view (none after a change of depth)
      const before = lastShown.current;
      lastShown.current = shown ? { depth, expanded } : null;
      const opened = shown && before && before.depth === depth ? [...expanded].filter((id) => !before.expanded.has(id)) : [];
      const layout = c.layout({
        name: "preset",
        positions: (n: cytoscape.NodeSingular) => pos.get(n.id()) ?? n.position(),
        animate: !firstLayout && !shown, animationDuration: 380, fit: false, padding: 40,
      } as never);
      layout.one("layoutstop", () => {
        if (firstLayout) {
          c.viewport(fitView(c, c.nodes(":visible"), 46));
          fitZoom.current = c.zoom();
          if (!shown) setZoomDepth(4);
          return;
        }
        if (shown) {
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
          el.data({ ...e.data, __node: byId.get(e.data.id as string) });
          // a colour that was cleared is taken off the drawn node too (data() only adds)
          if (e.data.color === undefined && el.data("color") !== undefined) el.removeData("color");
          el.classes(e.classes + (hidden ? " hidden" : "") + (collapsed ? " collapsed" : ""));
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
        <span className="spacer" />
        {depthMode === "auto" && depth < 4 && <div className="glass seg"><button className="on" style={{ cursor: "default" }} title="Semantic zoom level">Showing {DEPTH_LABELS[depth - 1].toLowerCase()}</button></div>}
      </div>
      {children}
      <div className="map-legend glass">
        <span><i className="dot" style={{ background: "var(--pass)" }} />passing</span>
        <span><i className="dot" style={{ background: "var(--risk)" }} />at risk</span>
        <span><i className="untested-dot" />untested</span>
        <span><i className="dot" style={{ background: "var(--fail)" }} />failing</span>
        <span><i className="dot" style={{ background: "var(--orphan)" }} />orphan</span>
        <span><i className="ghost-dot" />new · Δ changed</span>
        {historyMode && <span><i className="dot" style={{ background: "var(--teal)" }} />changed since then</span>}
      </div>
      <div className="map-zoom glass">
        <button aria-label="Zoom in" onClick={() => cy.current?.zoom({ level: cy.current.zoom() * 1.25, renderedPosition: { x: cy.current.width() / 2, y: cy.current.height() / 2 } })}>+</button>
        <button aria-label="Zoom out" onClick={() => cy.current?.zoom({ level: cy.current.zoom() / 1.25, renderedPosition: { x: cy.current.width() / 2, y: cy.current.height() / 2 } })}>−</button>
        <button aria-label="Fit" onClick={() => { const c = cy.current; if (c) c.animate(fitView(c, c.nodes(":visible"), 50) as never, { duration: 300 }); }}><Fit size={14} /></button>
      </div>
    </div>
  );
}
