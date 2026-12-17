// Shared building blocks of the interface (UI improvements, section 1): the person's display
// preferences, hover-help, pills and the title of a lightbox. Every lightbox, pill and piece of
// help is made from these, so they look and behave the same everywhere.
import { HEALTH_TIP, healthOf } from "../lib/health";
import { createContext, useCallback, useContext, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { NodeIcon, X } from "./icons";

// ------------------------------------------------------------------ preferences

/** How the interface explains itself to the signed-in person (1.2, 3.3). `delay` is what they
 *  chose, in milliseconds (-1: never); null means they chose nothing. */
export interface Prefs { tutorial: boolean; delay: number | null }
export const DEFAULT_DELAY = 2000;
export const TUTORIAL_DELAY = 250;
/** The stops of the hover-help delay slider (3.3), in milliseconds; -1 is never. */
export const DELAY_STOPS: { ms: number; label: string }[] = [
  { ms: 0, label: "instant" }, { ms: 250, label: "0.25s" }, { ms: 500, label: "0.5s" }, { ms: 1000, label: "1s" },
  { ms: 2000, label: "2s" }, { ms: 3000, label: "3s" }, { ms: 4000, label: "4s" }, { ms: 5000, label: "5s" },
  { ms: 10000, label: "10s" }, { ms: -1, label: "never" },
];

/** How long the pointer rests before help appears: the person's own choice, else 2 seconds,
 *  or a quarter of a second in tutorial mode. -1: help never appears on hover. */
export function effectiveDelay(p: Prefs): number {
  if (p.delay !== null && p.delay !== undefined) return p.delay;
  return p.tutorial ? TUTORIAL_DELAY : DEFAULT_DELAY;
}

const PrefsContext = createContext<{ prefs: Prefs; setPrefs: (p: Partial<Prefs>) => void }>({
  prefs: { tutorial: false, delay: null }, setPrefs: () => {},
});
export const usePrefs = () => useContext(PrefsContext);

export function PrefsProvider({ initial, children }: { initial: Prefs; children: React.ReactNode }) {
  const [prefs, set] = useState<Prefs>(initial);
  const setPrefs = useCallback((p: Partial<Prefs>) => set((o) => ({ ...o, ...p })), []);
  useEffect(() => { document.body.classList.toggle("tutorial", prefs.tutorial); }, [prefs.tutorial]);
  return <PrefsContext.Provider value={{ prefs, setPrefs }}>{children}</PrefsContext.Provider>;
}

/** The preferences in the answer of `GET /api/me`. */
export function prefsFromMe(me: { ui?: { tutorial_mode?: { value?: unknown }; hover_help_delay?: { value?: unknown } } } | null): Prefs {
  const d = me?.ui?.hover_help_delay?.value;
  return { tutorial: me?.ui?.tutorial_mode?.value === true, delay: typeof d === "number" ? d : null };
}

// ------------------------------------------------------------------ hover-help

/** Where a floating box goes next to its anchor: below it when there is room, else above, and
 *  always inside the window. Pure, so it is tested. */
export function placeFloating(anchor: { left: number; right: number; top: number; bottom: number }, box: { width: number; height: number },
  view: { width: number; height: number }, gap = 8): { left: number; top: number; above: boolean } {
  const below = anchor.bottom + gap;
  const above = anchor.top - gap - box.height;
  const fitsBelow = below + box.height <= view.height - 8;
  const top = fitsBelow || above < 8 ? Math.min(below, Math.max(8, view.height - 8 - box.height)) : above;
  const left = Math.max(8, Math.min(anchor.left, view.width - 8 - box.width));
  return { left, top, above: !fitsBelow && above >= 8 };
}

/** A box that floats above everything (a portal on the page's body), next to `anchor`. It
 *  never takes room in the layout and is never clipped by a scrolling parent. */
function Floating({ anchor, children, wide, testid, id }: { anchor: HTMLElement; children: React.ReactNode; wide?: boolean; testid?: string; id: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const a = anchor.getBoundingClientRect();
    const r = el.getBoundingClientRect();
    setPos(placeFloating(a, { width: r.width, height: r.height }, { width: window.innerWidth, height: window.innerHeight }));
  }, [anchor]);
  return createPortal(
    <div ref={ref} id={id} role="tooltip" className={`hover-help ${wide ? "wide" : ""}`} data-testid={testid}
      style={{ left: pos?.left ?? -9999, top: pos?.top ?? -9999 }}>
      {children}
    </div>,
    document.body,
  );
}

/** Help that appears when the pointer rests on its anchor (or the anchor has keyboard focus),
 *  after the person's delay, and goes the moment the pointer leaves (1.1). */
function useHover(delay: number) {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const timer = useRef<number | undefined>(undefined);
  const show = (el: HTMLElement) => {
    window.clearTimeout(timer.current);
    if (delay < 0) return;
    timer.current = window.setTimeout(() => setAnchor(el), delay);
  };
  const hide = () => { window.clearTimeout(timer.current); setAnchor(null); };
  useEffect(() => () => window.clearTimeout(timer.current), []);
  // a scroll or an Escape takes it away too
  useEffect(() => {
    if (!anchor) return;
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") hide(); };
    window.addEventListener("keydown", key, true);
    window.addEventListener("scroll", hide, true);
    return () => { window.removeEventListener("keydown", key, true); window.removeEventListener("scroll", hide, true); };
  }, [anchor]);
  return { anchor, show, hide };
}

/** A term with an explanation (1.1, 1.2): `<Hint tip="…">at risk</Hint>`. In tutorial mode the
 *  term is marked as explained (a dotted underline); otherwise it looks like the text around it. */
export function Hint({ tip, children, testid, wide, as = "span", className }: {
  tip: React.ReactNode; children: React.ReactNode; testid?: string; wide?: boolean; as?: "span" | "div"; className?: string;
}) {
  const { prefs } = usePrefs();
  const { anchor, show, hide } = useHover(effectiveDelay(prefs));
  const id = useId();
  const Tag = as;
  return (
    <Tag className={`hint ${className ?? ""}`} tabIndex={0} aria-describedby={anchor ? id : undefined} data-testid={testid}
      onMouseEnter={(e) => show(e.currentTarget)} onMouseLeave={hide} onFocus={(e) => show(e.currentTarget)} onBlur={hide}>
      {children}
      {anchor && <Floating anchor={anchor} wide={wide} id={id} testid={testid ? `${testid}-text` : undefined}>{tip}</Floating>}
    </Tag>
  );
}

/** Help with nothing to hang it on: a small, quiet "i" on the same line as what it explains.
 *  It shows its text on hover or focus, never on a click, and takes no room when shown. */
export function Help({ children, testid, wide }: { children: React.ReactNode; testid?: string; wide?: boolean }) {
  const { prefs } = usePrefs();
  const { anchor, show, hide } = useHover(effectiveDelay(prefs));
  const id = useId();
  return (
    <span className="help-i" tabIndex={0} role="note" aria-label="More about this" aria-describedby={anchor ? id : undefined} data-testid={testid}
      onMouseEnter={(e) => show(e.currentTarget)} onMouseLeave={hide} onFocus={(e) => show(e.currentTarget)} onBlur={hide}
      onClick={(e) => e.stopPropagation()}>
      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
        <circle cx="12" cy="12" r="9" /><path d="M12 11v5.5M12 7.5v.01" />
      </svg>
      {anchor && <Floating anchor={anchor} wide={wide} id={id} testid={testid ? `${testid}-text` : undefined}>{children}</Floating>}
    </span>
  );
}

// ------------------------------------------------------------------ pills and titles

export type Tone = "pass" | "risk" | "fail" | "neutral" | "accent" | "ghost" | "teal";

/** A small value: a state, a kind, a language (1.4). With `tip`, it explains itself on hover. */
export function Pill({ tone = "neutral", children, tip, testid, title }: { tone?: Tone; children: React.ReactNode; tip?: React.ReactNode; testid?: string; title?: string }) {
  const pill = <span className={`pill ${tone}`} data-testid={tip ? undefined : testid} title={title}>{children}</span>;
  return tip ? <Hint tip={tip} testid={testid} className="pill-hint">{pill}</Hint> : pill;
}

/** The title of every lightbox (1.4, 1.5, 9.1): the type's icon, "Type: Name", and the small
 *  values as pills at the right. The close button is the lightbox's own, never a second one. */
export function LbTitle({ icon, type, name, pills, sub, testid }: {
  icon?: string; type?: string; name: React.ReactNode; pills?: React.ReactNode; sub?: React.ReactNode; testid?: string;
}) {
  return (
    <div className="lb-title" data-testid={testid}>
      <div className="lb-title-row">
        {icon && <NodeIcon type={icon} size={16} />}
        <h3 className="lb-name">{type && <span className="lb-type">{type}: </span>}{name}</h3>
      </div>
      {pills && <div className="lb-pills">{pills}</div>}
      {sub && <div className="lb-sub">{sub}</div>}
    </div>
  );
}

/** A health word as a pill, with what it means on hover (9.5). */
export function HealthPill({ status, testid }: { status: string; testid?: string }) {
  const h = healthOf(status);
  const tone: Tone = status === "pass" ? "pass" : status === "fail" ? "fail" : status === "orphan" ? "neutral" : status === "ghost" ? "ghost" : "risk";
  return <Pill tone={tone} tip={HEALTH_TIP[status] ?? h.label} testid={testid}>{h.label}</Pill>;
}

/** What a tag is (9.8), for every place one is shown. */
export const TAG_TIP = "A tag: a short label that groups requirements about the same thing. Code serves a tag's requirements when it serves any of them. On the Requirements tab, requirements are listed under their tags.";

// ------------------------------------------------------------------ modal lightbox

/** A lightbox in the middle of the window, over a dimmed page (1.7): one close button, Escape
 *  closes it, and a lightbox opened from it stacks on top and returns to it when closed. */
export function Modal({ title, onClose, children, width = 520, testid, foot }: {
  title: React.ReactNode; onClose: () => void; children: React.ReactNode; width?: number; testid?: string; foot?: React.ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      // only the top lightbox closes
      if (e.key !== "Escape") return;
      const all = document.querySelectorAll(".modal");
      if (all[all.length - 1] === ref.current) { e.stopPropagation(); onClose(); }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [onClose]);
  return createPortal(
    <div className="modal-backdrop" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <div className="modal glass" ref={ref} role="dialog" aria-modal="true" style={{ width: `min(${width}px, calc(100vw - 32px))` }} data-testid={testid}>
        <button className="btn icon ghost-btn popover-close" aria-label="Close" onClick={onClose} data-testid={testid ? `${testid}-close` : undefined}><X size={13} /></button>
        {title}
        <div className="modal-body">{children}</div>
        {foot && <div className="modal-foot">{foot}</div>}
      </div>
    </div>,
    document.body,
  );
}
