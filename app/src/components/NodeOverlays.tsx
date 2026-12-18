// Overlays opened from in-node badges (spec §8.3): next to the element, closable, never a side
// panel. Tests (runs, history, Test now), requirements (own + inherited, with the cascade),
// lifecycle (state, versions) and the work on the node.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, localKey, type Json, type MapNode } from "../lib/api";
import { relTime } from "../lib/health";
import { X } from "./icons";
import { When } from "./When";
import { AddRequirement } from "./DesignMenu";
import { DocBody, type OpenPage } from "./DocView";
import { LIFECYCLE_LABEL, type BadgeKind } from "./NodeBadges";
import { useToast } from "./Toasts";

/** A floating card anchored at a viewport point, kept on screen. `x` is just right of the node
 *  it belongs to; when there is no room on that side and `nodeLeft` (the node's left edge) is
 *  given, the card goes to the node's left instead, so it stays next to the node and never
 *  covers it (build spec C2.5). */
export function Popover({ x, y, onClose, children, width = 380, testid, nodeLeft }: {
  x: number; y: number; onClose: () => void; children: React.ReactNode; width?: number; testid?: string; nodeLeft?: number;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: x, top: y });
  // a person may move the lightbox by its title, out of the way of what it covers (9.6)
  const drag = useRef<{ dx: number; dy: number } | null>(null);
  const onPointerDown = (e: React.PointerEvent) => {
    const t = e.target as HTMLElement;
    if (e.button !== 0 || t.closest("button, a, input, textarea, select, label, [role=button], .hint, .pill") || !t.closest(".pop-head, .lb-title, .np-head")) return;
    drag.current = { dx: e.clientX - pos.left, dy: e.clientY - pos.top };
    moved.current = true;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    e.preventDefault();
  };
  const onPointerMove = (e: React.PointerEvent) => {
    if (!drag.current) return;
    const r = ref.current?.getBoundingClientRect();
    const w = r?.width ?? width;
    setPos({ left: Math.max(0, Math.min(window.innerWidth - w, e.clientX - drag.current.dx)), top: Math.max(0, Math.min(window.innerHeight - 40, e.clientY - drag.current.dy)) });
  };
  const onPointerUp = () => { drag.current = null; };
  // placed again when its size changes (its content arrives after it opens), unless moved by hand
  const [size, setSize] = useState({ w: 0, h: 0 });
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => { const r = el.getBoundingClientRect(); setSize((s) => (Math.abs(s.w - r.width) + Math.abs(s.h - r.height) > 4 ? { w: r.width, h: r.height } : s)); });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const moved = useRef(false);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || moved.current) return;
    const r = el.getBoundingClientRect();
    const fits = x + r.width <= window.innerWidth - 8;
    const flipped = nodeLeft !== undefined ? nodeLeft - 10 - r.width : -1;
    // Whichever side it goes, the card stays inside the viewport: a node that is itself off
    // screen (still animating into view, or panned away) must not drag its card off with it.
    const maxLeft = window.innerWidth - r.width - 8;
    const left = Math.max(8, Math.min(!fits && flipped >= 8 ? flipped : x, maxLeft));
    const above = y + r.height > window.innerHeight - 8 ? y - r.height - 24 : y;
    // and inside it vertically too, whatever the node's own place
    const top = Math.max(8, Math.min(above, window.innerHeight - r.height - 8));
    setPos({ left, top });
  }, [x, y, nodeLeft, size]);
  useEffect(() => { moved.current = false; }, [x, y, nodeLeft]);
  useEffect(() => {
    // a lightbox stacked on top (a modal) takes Escape first
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape" && !document.querySelector(".modal-backdrop")) onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return (
    <div className="popover glass" ref={ref} style={{ left: pos.left, top: pos.top, width }} role="dialog" data-testid={testid}
      onPointerDown={onPointerDown} onPointerMove={onPointerMove} onPointerUp={onPointerUp}>
      <button className="btn icon ghost-btn popover-close" aria-label="Close" onClick={onClose}><X size={13} /></button>
      {children}
    </div>
  );
}

const STATUS_CLASS: Record<string, string> = { pass: "pass", fail: "fail", not_run: "", error: "fail" };

function TestsBody({ node }: { node: MapNode }) {
  const toast = useToast();
  const [tests, setTests] = useState<Json[] | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => { api.nodeTests(node.id).then(setTests).catch(() => setTests([])); }, [node.id]);
  const t = node.test_counts;
  return (
    <>
      <div className="pop-head">
        <b>Tests · {node.label}</b>
        <span className="faint">{t ? `${t.total.passed}/${t.total.total} pass${node.level !== "symbol" ? ` · ${t.own.total} directly here` : ""}` : ""}</span>
      </div>
      <div className="pop-body">
        {tests === null && <div className="faint">Loading…</div>}
        {tests?.length === 0 && <div className="faint">No tests cover this node yet.</div>}
        {tests?.map((x) => (
          <div key={x.key} className="pop-row">
            <button className="pop-row-main" onClick={() => setOpen(open === x.key ? null : x.key)}>
              <span className={`badge ${STATUS_CLASS[x.status] ?? ""}`}>{x.status === "not_run" ? "not run" : x.status}</span>
              <span className="mono">{x.name}</span>
              <span className="faint">{x.runs?.[0]?.ran_at ? relTime(x.runs[0].ran_at) : ""}</span>
            </button>
            {open === x.key && (
              <div className="pop-history">
                {(x.runs ?? []).map((r: Json, i: number) => (
                  <div key={i} className="faint">
                    <span className={`dot ${r.status === "pass" ? "ok" : "bad"}`} /> {r.status} · {r.formal ? "formal" : "informal"}{r.current ? "" : " · older version"} · {relTime(r.ran_at)}
                    {r.status !== "pass" && r.output && <pre className="code-block">{r.output}</pre>}
                  </div>
                ))}
              </div>
            )}
          </div>
        ))}
      </div>
      <div className="pop-foot">
        <button className="btn sm primary" disabled={busy} data-testid="test-now" onClick={async () => {
          setBusy(true);
          try { await api.testNow(node.level === "symbol" ? node.id : node.id); toast("success", `Test run queued for ${node.label}`); }
          catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); }
        }}>Test now</button>
        <span className="faint">Runs in test containers; no LLM is involved.</span>
      </div>
    </>
  );
}

/** The requirements on a node and inherited from above (UI review 3.2): the philosophy is not
 *  printed here, only linked, and a requirement can be added in place. */
function RequirementsBody({ node, nodes, onOpenRequirement, onChanged, onPhilosophy }: {
  node: MapNode; nodes?: MapNode[]; onOpenRequirement: (k: string) => void; onChanged?: () => void; onPhilosophy: (text: string) => void;
}) {
  // a level is named as the graph names it ("the context Shop"), never by its raw id
  const levelName = (id: string) => {
    const n = nodes?.find((m) => m.id === id);
    const kind = (n?.level ?? id.split("/")[0].replace(/s$/, "")).replace("symbol", "code");
    const tail = localKey(id.split("/")[1] ?? id);
    return `the ${kind} ${n?.label ?? tail}`;
  };
  const [c, setC] = useState<Json>(null);
  const [mode, setMode] = useState<"list" | "add">("list");
  const load = () => api.cascade(node.id).then(setC).catch(() => setC({ requirements: [], chain: [] }));
  useEffect(() => { load(); }, [node.id]); // eslint-disable-line react-hooks/exhaustive-deps
  const rq = node.requirements;
  const levels: string[] = c?.chain ?? [];
  if (mode === "add") {
    return <AddRequirement inline node={node} x={0} y={0} onClose={() => setMode("list")}
      onDone={() => { load(); onChanged?.(); setMode("list"); }} onOpenRequirement={onOpenRequirement} />;
  }
  return (
    <>
      <div className="pop-head">
        <b>Requirements · {node.label}</b>
        {rq && <span className="faint">business {rq.own.business}·{rq.total.business} · technical {rq.own.technical}·{rq.total.technical}</span>}
      </div>
      <div className="pop-body" data-testid="cascade">
        {c === null && <div className="faint">Loading…</div>}
        {c && c.requirements.length === 0 && <div className="faint">No requirements apply here yet.</div>}
        {levels.map((lvl: string) => {
          const here = (c?.requirements ?? []).filter((r: Json) => r.attached_to === lvl);
          if (!here.length) return null;
          return (
            <div key={lvl} className="cascade-level" data-level={lvl}>
              <div className="cascade-label">{lvl === node.id ? "On this node" : lvl.startsWith("projects/") ? "Inherited from the project" : `Inherited from ${levelName(lvl)}`}</div>
              {here.map((r: Json) => (
                <button key={r.id} className="pop-row-main" onClick={() => onOpenRequirement(r.key)}>
                  <span className={`chip kind-${r.kind}`}>{r.kind === "business" ? "B" : r.kind === "technical" ? "T" : r.kind}</span>
                  <span>{r.title ?? r.statement}</span>
                </button>
              ))}
            </div>
          );
        })}
      </div>
      <div className="pop-foot">
        {c?.philosophy && <button className="link-btn" onClick={() => onPhilosophy(c.philosophy)} data-testid="philosophy-link">Philosophy (used as tiebreaker)</button>}
        <span className="spacer" />
        <button className="btn sm primary" onClick={() => setMode("add")} data-testid="add-requirement-here">+ Add requirement</button>
      </div>
    </>
  );
}

function LifecycleBody({ node }: { node: MapNode }) {
  const [versions, setVersions] = useState<Json[] | null>(null);
  const [work, setWork] = useState<Json[]>([]);
  useEffect(() => {
    api.nodeVersions(node.id).then(setVersions).catch(() => setVersions([]));
    api.workItems().then((w) => setWork(w.filter((x: Json) => x.target === node.id))).catch(() => {});
  }, [node.id]);
  const life = node.lifecycle ?? "planned";
  const explain: Record<string, string> = {
    planned: "Exists in the architecture; nothing is built yet.",
    in_build: "Work is active, a candidate is pending, or it is only partly built.",
    ready_for_test: "Built, and its tests exist; formal tests have not all passed.",
    live: "A version passed formal tests and was promoted (for parents: everything beneath is live).",
  };
  return (
    <>
      <div className="pop-head"><b>{LIFECYCLE_LABEL[life]} · {node.label}</b></div>
      <div className="pop-body">
        <p className="faint" style={{ marginTop: 0 }}>{explain[life]}</p>
        <div className="cascade-label">Versions</div>
        {versions?.length === 0 && <div className="faint">No versions yet.</div>}
        {versions?.slice(0, 8).map((v) => (
          <div key={`${v.seq}-${v.version}`} className="pop-row-main static">
            <span className={`badge ${v.current ? "pass" : v.state === "candidate" ? "risk" : ""}`}>{v.current ? "current" : v.state === "accepted" ? "earlier" : v.state}</span>
            <span className="mono">v{v.seq ?? "?"} · {localKey(String(v.version)).slice(0, 10)}</span>
            <span className="faint">{v.releases?.length ? v.releases.map((p: Json) => p.label).join(", ") : relTime(v.created_at)}</span>
          </div>
        ))}
        {work.length > 0 && <div className="cascade-label">Work on this node</div>}
        {work.map((w) => <WorkRow key={w._key} w={w} />)}
      </div>
    </>
  );
}

export function WorkRow({ w }: { w: Json }) {
  const tone = w.state === "done" ? "pass" : w.state === "failed" || w.state === "blocked" ? "fail" : w.state === "claimed" ? "risk" : "";
  return (
    <div className="pop-row-main static" data-testid={`work-${w._key}`}>
      <span className={`badge ${tone}`}>{w.state}</span>
      <span>{w.agent_type} · {w.kind || "work"}</span>
      {w.priority >= 100 && <span className="chip">high</span>}
      <span className="faint"><When at={w.updated_at ?? w.created_at} /></span>
    </div>
  );
}

function WorkBody({ node }: { node: MapNode }) {
  const [work, setWork] = useState<Json[] | null>(null);
  useEffect(() => { api.workItems().then((w) => setWork(w.filter((x: Json) => x.target === node.id))).catch(() => setWork([])); }, [node.id]);
  return (
    <>
      <div className="pop-head"><b>Work in progress · {node.label}</b></div>
      <div className="pop-body">
        {work === null && <div className="faint">Loading…</div>}
        {work?.map((w) => <WorkRow key={w._key} w={w} />)}
      </div>
    </>
  );
}

/** Where a second card goes when it opens from a first one: beside the first, on the side away
 *  from the node, so it covers neither (C2.5). `card` is the first card's box, `nodeLeft` and
 *  `nodeRight` the node's edges. Falls back to under the first card when no side has room. */
export function besideCard(card: { left: number; right: number; top: number; bottom: number }, nodeLeft: number, nodeRight: number, width: number, vw: number): { x: number; y: number } {
  const gap = 12;
  const clear = (left: number) => left >= 8 && left + width <= vw - 8 && (left + width <= nodeLeft || left >= nodeRight);
  const right = card.right + gap;
  const left = card.left - gap - width;
  // away from the node first: the card is right of the node when it starts at or past it
  const order = card.left >= nodeRight ? [right, left] : [left, right];
  for (const c of order) if (clear(c)) return { x: c, y: card.top };
  // the other side of the node
  for (const c of [nodeRight + 10, nodeLeft - 10 - width]) if (clear(c) && (c + width <= card.left || c >= card.right)) return { x: c, y: card.top };
  return { x: Math.max(8, Math.min(card.left, vw - width - 8)), y: card.bottom + 8 };
}

export function NodeOverlay({ node, nodes, kind, x, y, nodeLeft, onClose, onOpenRequirement, onChanged, onOpenDocPage, onDocChanged }: {
  node: MapNode; nodes?: MapNode[]; kind: BadgeKind; x: number; y: number; nodeLeft?: number; onClose: () => void; onOpenRequirement: (k: string) => void; onChanged?: () => void;
  onOpenDocPage?: OpenPage; onDocChanged?: () => void;
}) {
  // the philosophy opens in its own overlay beside the requirements, never inside them (C3.2)
  const [philosophy, setPhilosophy] = useState<string | null>(null);
  const [beside, setBeside] = useState<{ x: number; y: number }>({ x, y });
  useLayoutEffect(() => {
    if (philosophy === null) return;
    const r = document.querySelector(`[data-testid="overlay-${kind}"]`)?.getBoundingClientRect();
    if (r) setBeside(besideCard(r, nodeLeft ?? x - 10, x - 10, 420, window.innerWidth));
  }, [philosophy, kind, x, nodeLeft]);
  return (
    <>
      <Popover x={x} y={y} nodeLeft={nodeLeft} onClose={onClose} testid={`overlay-${kind}`} width={kind === "doc" ? 480 : 380}>
        {/* the node's document, next to the node like its requirements (C6.3) */}
        {kind === "doc" && <DocBody node={node.id} heading onOpenPage={onOpenDocPage} onChanged={onDocChanged} />}
        {kind === "tests" && <TestsBody node={node} />}
        {kind === "requirements" && <RequirementsBody node={node} nodes={nodes} onOpenRequirement={onOpenRequirement} onChanged={onChanged} onPhilosophy={setPhilosophy} />}
        {kind === "lifecycle" && <LifecycleBody node={node} />}
        {kind === "work" && <WorkBody node={node} />}
      </Popover>
      {philosophy !== null && (
        <Popover x={beside.x} y={beside.y} width={420} onClose={() => setPhilosophy(null)} testid="philosophy-popup">
          <div className="pop-head"><b>Philosophy</b><span className="faint">the tiebreaker when requirements pull apart</span></div>
          <div className="pop-body philosophy-text" data-testid="philosophy-popup-text">{philosophy || "No philosophy yet."}</div>
        </Popover>
      )}
    </>
  );
}
