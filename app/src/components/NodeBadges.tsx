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
  /** Too small for badges (the "empty" label still shows). */
  tiny: boolean;
  /** Centre of an empty C4 box (no children), where its "empty" label goes. */
  empty?: { x: number; y: number };
}

/** Corner radius of C4 boxes in model units (matches `corner-radius` in SystemMap's style). */
const BOX_RADIUS = 14;

export const LIFECYCLE_LABEL: Record<string, string> = {
  planned: "Planned",
  in_build: "In build",
  ready_for_test: "Ready for test",
  live: "Live",
};

function testTone(t?: { passed: number; failed: number; total: number }): string {
  if (!t || t.total === 0) return "none";
  if (t.failed > 0) return "fail";
  if (t.passed < t.total) return "risk";
  return "pass";
}

export function NodeBadges({ cy, onOpen, docs }: {
  cy: Core | null; onOpen: (c: BadgeClick) => void;
  /** Documentation state per node id; a node without an entry cannot have a document. */
  docs?: Record<string, DocStatus>;
}) {
  const [placed, setPlaced] = useState<Placed[]>([]);
  const frame = useRef<number | null>(null);
  useEffect(() => {
    if (!cy) return;
    const update = () => {
      frame.current = null;
      const out: Placed[] = [];
      cy.nodes(":visible").forEach((n: NodeSingular) => {
        const node = n.data("__node") as MapNode | undefined;
        if (!node || node.ghost || node.level === "use_case") return;
        const bb = n.renderedBoundingBox({ includeLabels: false, includeOverlays: false });
        const w = bb.x2 - bb.x1;
        if (w < 36 || bb.y2 < 0 || bb.x2 < 0) return;
        const compound = n.isParent() || ["context", "container", "component"].includes(node.level);
        // the corners are rounded in model units, so they grow with zoom: keep the badges inside
        // the curve (a point 0.3·r in from both edges of the corner lies inside the arc)
        const inset = compound ? Math.max(6, 0.3 * BOX_RADIUS * cy.zoom()) : 6;
        // a context, container or component with no children (and no tests) is empty; use cases
        // drawn inside it are not children of the design
        const kids = n.children().filter((k) => k.data("level") !== "use_case");
        const empty = compound && kids.empty() && !(node.test_counts?.total?.total ?? 0) && !n.hasClass("collapsed");
        out.push({
          id: node.id,
          node,
          left: bb.x1 + inset,
          // inside the top edge of boxes; just above code nodes, so their labels stay readable
          top: compound ? bb.y1 + Math.max(4, inset - 2) : bb.y1 - 19,
          width: w - 2 * inset,
          compact: w < 150,
          tiny: w < 70,
          empty: empty ? { x: (bb.x1 + bb.x2) / 2, y: (bb.y1 + bb.y2) / 2 } : undefined,
        });
      });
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
          {!p.tiny && <div className={`node-badges ${p.compact ? "compact" : ""}`}
            style={{ left: p.left, top: p.top, maxWidth: p.width }} data-testid={`badges-${localId(n.id)}`}>
            <button className={`nb life ${life}`} title={`Lifecycle: ${LIFECYCLE_LABEL[life] ?? life}`}
              onClick={(e) => click(e, n, "lifecycle")} data-testid={`badge-life-${localId(n.id)}`}>
              <i /> {!p.compact && <span>{LIFECYCLE_LABEL[life]}</span>}
            </button>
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
            {docs?.[n.id] && <DocButton state={docs[n.id].state} onClick={(e) => click(e, n, "doc")} testid={`badge-doc-${localId(n.id)}`} />}
            {(n.candidates ?? 0) > 0 && <span className="nb cand" title="A candidate version is waiting for its gates">◆</span>}
            {t && t.total > 0 && (
              <span className={`nb build ${t.built === t.total ? "ok" : t.built > 0 ? "part" : "none"}`}
                title={t.built === t.total ? "Built" : t.built > 0 ? `${t.built}/${t.total} tests built` : "Not built yet"} />
            )}
          </div>}
          </div>
        );
      })}
    </div>
  );
}
