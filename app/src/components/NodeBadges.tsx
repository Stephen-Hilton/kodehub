// In-node badges (spec §8.3): small, tight elements drawn over each Cytoscape node — tests
// passed/total (rolled up), business/technical requirement counts (own · with children), the
// lifecycle state, work in progress, a candidate marker and the build dot. The graph itself is
// drawn by Cytoscape exactly as before; this is a positioned HTML layer on top that follows
// pan, zoom and layout. Clicking a badge opens an overlay next to the node.
import type { Core, NodeSingular } from "cytoscape";
import { useEffect, useRef, useState } from "react";
import { localId, type DocStatus, type MapNode } from "../lib/api";
import { DocIcon } from "./icons";

export type BadgeKind = "tests" | "requirements" | "lifecycle" | "work" | "doc";

const DOC_TITLE: Record<string, string> = {
  current: "Documentation",
  stale: "Documentation: stale (the node changed since it was written)",
  none: "Documentation: none yet",
};

/** The documentation button on a node (build spec C6.8): quiet when the document is current,
 *  a stale marker when it is stale, greyed when there is none. One click opens it. */
export function DocButton({ state, onClick, testid, style }: {
  state: "current" | "stale" | "none"; onClick: (e: React.MouseEvent) => void; testid: string; style?: React.CSSProperties;
}) {
  return (
    <button className={`nb doc ${state}`} title={DOC_TITLE[state]} aria-label={DOC_TITLE[state]} data-doc-state={state} onClick={onClick} data-testid={testid} style={style}>
      <DocIcon size={11} />{state === "stale" && <span className="doc-mark" data-testid={`${testid}-stale`} />}
    </button>
  );
}

/** A small padlock, drawn like the other icons of the badges. */
function LockIcon() {
  return (
    <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <rect x="4" y="11" width="16" height="10" rx="2" /><path d="M8 11V7a4 4 0 0 1 8 0v4" />
    </svg>
  );
}

export interface BadgeClick {
  node: MapNode;
  kind: BadgeKind;
  /** Viewport position to anchor the overlay at. */
  x: number;
  y: number;
  /** Viewport x of the node's left edge (the overlay goes there when the right has no room). */
  nodeLeft?: number;
}

interface Placed {
  id: string;
  node: MapNode;
  left: number;
  top: number;
  width: number;
  compact: boolean;
  /** Narrower than a full badge row: the row is drawn in its shortest form and may reach past
   *  the node's edge, so the node still has its documentation button and requirement pill
   *  (build spec C6.8, C3.1, C6.9). */
  tiny: boolean;
  /** The badges shrink with the graph once it is zoomed out, so they keep their place on
   *  their own node and do not cover the labels of its neighbours. */
  scale: number;
  /** Centre of an empty C4 box (no children), where its "empty" label goes. */
  empty?: { x: number; y: number };
  /** The row sits on the box's top edge (half above it), because inside the box it would
   *  cover the badges of a node at the top of the box. */
  onEdge?: boolean;
}

/** Height of a badge row, and the most room one takes, before scaling. */
const ROW_H = 17;
const ROW_W = { box: 210, node: 130 };

/** How far the badges shrink when the graph is zoomed out (they never grow past their size). */
export const MIN_BADGE_SCALE = 0.55;
export const badgeScale = (zoom: number) => Math.max(MIN_BADGE_SCALE, Math.min(1, zoom));

/** Corner radius of C4 boxes in model units (matches `corner-radius` in SystemMap's style). */
const BOX_RADIUS = 14;

export const LIFECYCLE_LABEL: Record<string, string> = {
  planned: "Planned",
  in_build: "In build",
  ready_for_test: "Test ready",
  live: "Live",
};

function testTone(t?: { passed: number; failed: number; total: number }): string {
  if (!t || t.total === 0) return "none";
  if (t.failed > 0) return "fail";
  if (t.passed < t.total) return "risk";
  return "pass";
}

export function NodeBadges({ cy, onOpen, docs, locks }: {
  cy: Core | null; onOpen: (c: BadgeClick) => void;
  /** Documentation state per node id; a node without an entry cannot have a document. */
  docs?: Record<string, DocStatus>;
  /** Live locks by node id (build spec H-8): who is changing the node now. */
  locks?: Record<string, { agent_name?: string; holder?: string; work_item?: string | null; lease_expires?: string }>;
}) {
  const [placed, setPlaced] = useState<Placed[]>([]);
  const frame = useRef<number | null>(null);
  useEffect(() => {
    if (!cy) return;
    const update = () => {
      frame.current = null;
      const out: Placed[] = [];
      const byId = new Map<string, Placed>();
      const boxes: { p: Placed; top: number; kids: string[] }[] = [];
      cy.nodes(":visible").forEach((n: NodeSingular) => {
        const node = n.data("__node") as MapNode | undefined;
        if (!node || node.ghost || node.level === "use_case" || node.level === "project") return;
        const bb = n.renderedBoundingBox({ includeLabels: false, includeOverlays: false });
        const w = bb.x2 - bb.x1;
        if (w < 36 || bb.y2 < 0 || bb.x2 < 0) return;
        const scale = badgeScale(cy.zoom());
        const compound = n.isParent() || ["context", "container", "component"].includes(node.level);
        // the corners are rounded in model units, so they grow with zoom: keep the badges inside
        // the curve (a point 0.3·r in from both edges of the corner lies inside the arc)
        // (with a margin, so a pill never touches the edge at any zoom: 7.2)
        const inset = compound ? Math.max(8, 0.45 * BOX_RADIUS * cy.zoom() + 2) : Math.max(5, 0.35 * 9 * cy.zoom() + 2);
        // a context, container or component with no children (and no tests) is empty; use cases
        // drawn inside it are not children of the design
        const kids = n.children().filter((k) => k.data("level") !== "use_case");
        const empty = compound && kids.empty() && !(node.test_counts?.total?.total ?? 0) && !n.hasClass("collapsed");
        const placed: Placed = {
          id: node.id,
          node,
          left: bb.x1 + inset,
          // inside the top edge, at every level (7.4); a code node keeps its name below them
          top: compound ? bb.y1 + Math.max(4, inset - 2) : bb.y1 + Math.max(3, 4 * cy.zoom()),
          width: w - 2 * inset,
          // pills never wrap or spill out (7.3): narrower nodes drop the words first
          compact: w < 205 * scale,
          tiny: w < 110 * scale,
          scale,
          empty: empty ? { x: (bb.x1 + bb.x2) / 2, y: (bb.y1 + bb.y2) / 2 } : undefined,
        };
        out.push(placed);
        byId.set(n.id(), placed);
        if (compound) boxes.push({ p: placed, top: bb.y1, kids: kids.filter((k) => !(k as NodeSingular).isParent()).map((k) => k.id()) });
      });
      // A box's row is inside its top edge, and the row of a node at the top of the box is
      // just above that node: when the two would cover each other, the box's row moves onto
      // the box's top edge, where nothing else is drawn.
      for (const b of boxes) {
        const s = b.p.scale;
        const hits = b.kids.some((id) => {
          const k = byId.get(id);
          return !!k && k.top < b.p.top + ROW_H * s + 1 && k.top + ROW_H * s > b.p.top - 1
            && k.left < b.p.left + Math.min(b.p.width, ROW_W.box * s) && k.left + ROW_W.node * s > b.p.left;
        });
        if (hits) { b.p.top = b.top - (ROW_H * s) / 2; b.p.onEdge = true; }
      }
      setPlaced(out);
    };
    const schedule = () => {
      if (frame.current == null) frame.current = requestAnimationFrame(update);
    };
    cy.on("render pan zoom position add remove layoutstop", schedule);
    schedule();
    return () => {
      cy.off("render pan zoom position add remove layoutstop", schedule);
      if (frame.current != null) { cancelAnimationFrame(frame.current); frame.current = null; }
    };
  }, [cy]);

  const click = (e: React.MouseEvent, node: MapNode, kind: BadgeKind) => {
    e.stopPropagation();
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    onOpen({ node, kind, x: r.left, y: r.bottom + 6 });
  };

  return (
    <div className="badge-layer" aria-hidden={false}>
      {placed.map((p) => {
        const n = p.node;
        const t = n.test_counts?.total;
        const own = n.test_counts?.own;
        const rq = n.requirements;
        const life = n.lifecycle ?? "planned";
        return (
          <div key={p.id} style={{ display: "contents" }}>
          {p.empty && <span className="node-empty" style={{ left: p.empty.x, top: p.empty.y }} data-testid={`empty-${localId(n.id)}`}>empty</span>}
          <div className={`node-badges ${p.compact ? "compact" : ""} ${p.tiny ? "tiny" : ""}`}
            style={{ left: p.left, top: p.top, maxWidth: p.tiny ? undefined : p.width / p.scale, transform: p.scale < 1 ? `scale(${p.scale})` : undefined }}
            data-badge-scale={p.scale.toFixed(3)} data-on-edge={p.onEdge ? "true" : undefined} data-testid={`badges-${localId(n.id)}`}>
            {n.linked ? (
              <button className="nb life linked" title={`Linked from the template ${n.linked.title}, v${n.linked.version}${n.linked.newer ? ` (v${n.linked.newer} is available)` : ""}`}
                onClick={(e) => click(e, n, "lifecycle")} data-testid={`badge-linked-${localId(n.id)}`}>
                <i /> {!p.compact && <span>{n.linked.version ? `Linked v${n.linked.version}` : "Linked"}</span>}
              </button>
            ) : <button className={`nb life ${life}`} title={`Lifecycle: ${LIFECYCLE_LABEL[life] ?? life}`}
              onClick={(e) => click(e, n, "lifecycle")} data-testid={`badge-life-${localId(n.id)}`}>
              <i /> {!p.compact && <span>{LIFECYCLE_LABEL[life]}</span>}
            </button>}
            {t && t.total > 0 && (
              <button className={`nb tests ${testTone(t)}`} onClick={(e) => click(e, n, "tests")}
                title={`Tests: ${t.passed}/${t.total} pass (own ${own?.passed ?? 0}/${own?.total ?? 0})`} data-testid={`badge-tests-${localId(n.id)}`}>
                {t.passed}/{t.total}
              </button>
            )}
            {rq && (rq.total.business > 0 || rq.total.technical > 0) && (
              <button className="nb reqs" onClick={(e) => click(e, n, "requirements")}
                title={`Business ${rq.own.business} on this · ${rq.total.business} with children — Technical ${rq.own.technical} · ${rq.total.technical}`}
                data-testid={`badge-reqs-${localId(n.id)}`}>
                <span className="k">B</span>{rq.own.business}{n.level !== "symbol" && <small>·{rq.total.business}</small>}
                <span className="k">T</span>{rq.own.technical}{n.level !== "symbol" && <small>·{rq.total.technical}</small>}
              </button>
            )}
            {(n.in_progress ?? 0) > 0 && (
              <button className="nb work" onClick={(e) => click(e, n, "work")} title={`${n.in_progress} work item(s) on this node`}
                data-testid={`badge-work-${localId(n.id)}`}>⚙{n.in_progress}</button>
            )}
            {locks?.[n.id] && (
              <span className="nb lock" data-testid={`badge-lock-${localId(n.id)}`}
                title={`Locked by ${locks[n.id].agent_name || locks[n.id].holder || "an agent"}${locks[n.id].work_item ? ` for ${locks[n.id].work_item}` : ""}: it is changing this node now`}>
                <LockIcon />
              </span>
            )}
            {docs?.[n.id] && <DocButton state={docs[n.id].state} onClick={(e) => click(e, n, "doc")} testid={`badge-doc-${localId(n.id)}`} />}
            {(n.candidates ?? 0) > 0 && <span className="nb cand" title="A candidate version is waiting for its gates">◆</span>}
            {t && t.total > 0 && (
              <span className={`nb build ${t.built === t.total ? "ok" : t.built > 0 ? "part" : "none"}`}
                title={t.built === t.total ? "Built" : t.built > 0 ? `${t.built}/${t.total} tests built` : "Not built yet"} />
            )}
          </div>
          </div>
        );
      })}
    </div>
  );
}
