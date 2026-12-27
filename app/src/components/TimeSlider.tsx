// The timeline (D-186): the project from its creation to now. Any point on it can be shown; the
// yellow lines are releases, the ticks single changes.
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import type { Json } from "../lib/api";
import { exactTime, relTime } from "../lib/health";
import { isTime, offered, posOf, releaseWeight, span, step, ticks, timeOf, type History } from "../lib/timeline";
import { Help } from "./Help";
import { Clock } from "./icons";

/** A pause this long while dragging shows the time under the pointer. */
const SETTLE_MS = 250;
/** This close to the right end is "now". */
const NOW_AT = 99.6;

export function TimeSlider({ events, history, at, compareAt, onPick, onLive }: {
  events: Json[]; history: History; at: string | null; compareAt: string | null;
  /** `target` is a point in time, or the id of a frozen release. */
  onPick: (target: string, compare: boolean) => void; onLive: () => void;
}) {
  const track = useRef<HTMLDivElement>(null);
  const [range, setRange] = useState("all");
  const [now, setNow] = useState(() => Date.now() + history.skew);
  // the right end is now, so it moves
  useEffect(() => {
    const tick = () => setNow(Date.now() + history.skew);
    tick();
    const t = window.setInterval(tick, 15_000);
    return () => window.clearInterval(t);
  }, [history]);
  const [drag, setDrag] = useState<number | null>(null);
  const settle = useRef<number | undefined>(undefined);
  /** Where the pointer went down on a mark, while it has not moved. */
  const pressed = useRef<number | null>(null);
  useEffect(() => () => window.clearTimeout(settle.current), []);

  const s = useMemo(() => span(history.start, now, range), [history.start, now, range]);
  const marks = useMemo(() => ticks(history.moments, events, s), [history.moments, events, s]);
  const ranges = offered(history.start, now);
  /** A release shown by its id stands where it was frozen. */
  const timeAt = (x: string | null): number | null => {
    if (!x) return null;
    if (isTime(x)) return Date.parse(x);
    const e = events.find((v) => v.release === x && v.kind === "frozen") ?? events.find((v) => v.release === x);
    return e ? Date.parse(e.at) : null;
  };
  const shown = timeAt(at);
  const thumb = drag ?? (shown === null ? 100 : Math.min(100, Math.max(0, posOf(shown, s))));
  const cmp = timeAt(compareAt);

  const place = (e: PointerEvent) => {
    const b = track.current!.getBoundingClientRect();
    return Math.min(100, Math.max(0, ((e.clientX - b.left) / Math.max(1, b.width)) * 100));
  };
  const show = (pos: number, compare = false) => {
    window.clearTimeout(settle.current);
    if (pos >= NOW_AT && !compare) onLive();
    else onPick(new Date(timeOf(pos, s)).toISOString(), compare);
  };
  const down = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    // on a mark: a click goes to it, a drag moves the thumb that may sit on top of it
    if ((e.target as HTMLElement).closest(".stop, .tick")) { pressed.current = e.clientX; return; }
    e.preventDefault();
    track.current!.focus({ preventScroll: true });
    e.currentTarget.setPointerCapture(e.pointerId);
    setDrag(place(e));
  };
  const move = (e: PointerEvent<HTMLDivElement>) => {
    if (drag === null) {
      if (pressed.current === null || Math.abs(e.clientX - pressed.current) < 4) return;
      pressed.current = null;
      e.currentTarget.setPointerCapture(e.pointerId);
    }
    const p = place(e);
    setDrag(p);
    window.clearTimeout(settle.current);
    if (!e.shiftKey) settle.current = window.setTimeout(() => show(p), SETTLE_MS);
  };
  const up = (e: PointerEvent<HTMLDivElement>) => {
    pressed.current = null;
    if (drag === null) return;
    show(place(e), e.shiftKey);
    setDrag(null);
  };
  const go = (dir: -1 | 1) => {
    const t = step(shown ?? now, dir, history.moments, events);
    if (t) onPick(t, false);
    else if (dir > 0) onLive();
  };
  const key = (e: KeyboardEvent) => {
    if (e.key === "ArrowLeft") { e.preventDefault(); go(-1); }
    if (e.key === "ArrowRight") { e.preventDefault(); go(1); }
    if (e.key === "End") { e.preventDefault(); onLive(); }
  };
  const inView = (t: number) => t >= s.from && t <= s.to;
  const bubble = drag !== null ? new Date(timeOf(drag, s)).toISOString() : null;
  // the newest release's label wins where labels would run into each other
  const labelled = new Set<string>();
  let edge = 101;
  for (const e of [...events].reverse()) {
    if (e.kind !== "frozen") continue;
    const p = posOf(Date.parse(e.at), s);
    if (p >= 0 && edge - p > 4) { labelled.add(e.id); edge = p; }
  }
  return (
    <div className="timebar" data-testid="time-slider">
      <span className="row muted" style={{ fontSize: 12, gap: 6 }}><Clock size={13} /> Time
        <Help testid="help-timeline"><span className="help-p">The project from its creation to now. Drag, or click anywhere, to see the design and code exactly as they were at that moment; click a node there to put it back.</span>
          <span className="help-p">Yellow lines are releases (bright for major and minor, faint for patches). The small ticks are single changes. Shift-click compares with a second point in time.</span>
          <span className="help-p">Requirements, test results and badges are always shown as they are today. What was deleted for good is gone from the past too.</span></Help>
      </span>
      {ranges.length > 1 && <select className="input sm time-range" value={ranges.some((r) => r.id === range) ? range : "all"} onChange={(e) => setRange(e.target.value)} aria-label="How far back" data-testid="time-range">
        {ranges.map((r) => <option key={r.id} value={r.id}>{r.label}</option>)}
      </select>}
      <button type="button" className="btn sm icon" onClick={() => go(-1)} aria-label="Previous change" title="Previous change" data-testid="time-prev">‹</button>
      <div className="track" ref={track} role="slider" tabIndex={0} aria-label="Point in time" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(thumb)}
        aria-valuetext={shown === null ? "now" : exactTime(new Date(shown).toISOString())} data-testid="time-track"
        onPointerLeave={() => { pressed.current = null; }} onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={() => { window.clearTimeout(settle.current); setDrag(null); }} onKeyDown={key}>
        <div className="track-line" />
        <div className="track-fill" style={{ width: `${thumb}%` }} />
        {marks.map((t) => (
          <button type="button" tabIndex={-1} key={t.at} className={`tick ${t.approximate ? "approx" : ""} ${t.start ? "start" : ""}`} style={{ left: `${t.pos}%` }} data-testid="time-tick" data-at={t.at}
            aria-label={t.notes[t.notes.length - 1]} onClick={(ev) => onPick(t.at, ev.shiftKey)}>
            <span className="tip">{t.count > t.notes.length && <>{t.count} changes, the last:<br /></>}{t.notes.map((n, i) => <span key={i}>{n}<br /></span>)}
              <span className="faint">{exactTime(t.at)}{t.approximate ? " · from version dates, approximate" : ""}</span></span>
          </button>
        ))}
        {events.map((e, i) => {
          const t = Date.parse(e.at);
          if (!inView(t)) return null;
          const frozen = e.kind === "frozen";
          return (
            <button type="button" tabIndex={-1} key={e.id + e.at} style={{ left: `${posOf(t, s)}%` }} data-testid={`time-stop-${i}`}
              className={`stop ${e.kind} ${frozen ? releaseWeight(String(e.label)) : ""} ${frozen ? (at === e.release ? "on" : "") : at === e.at ? "on" : ""}`}
              aria-label={`${frozen ? "Release " : ""}${e.label}`} onClick={(ev) => onPick(frozen ? e.release : e.at, ev.shiftKey)}>
              {frozen && labelled.has(e.id) && <span className="stop-label">{e.label}</span>}
              <span className="tip">{frozen ? "Release " : e.kind === "release" ? "Opened release " : e.kind === "accept" ? "⇢ " : e.kind === "rollback" ? "↩ " : ""}{e.label}{e.rolled_back ? " (rolled back)" : ""} · {relTime(e.at)}<br />
                <span className="faint">{exactTime(e.at)}</span></span>
            </button>
          );
        })}
        {cmp !== null && inView(cmp) && <span className="track-cmp" style={{ left: `${posOf(cmp, s)}%` }} data-testid="time-compare" />}
        <span className={`track-thumb ${at || drag !== null ? "past" : ""}`} style={{ left: `${thumb}%` }} data-testid="time-thumb">
          {bubble && <span className="tip shown" data-testid="time-bubble">{drag! >= NOW_AT ? "Now" : exactTime(bubble)}</span>}
        </span>
      </div>
      <button type="button" className="btn sm icon" onClick={() => go(1)} disabled={!at} aria-label="Next change" title="Next change" data-testid="time-next">›</button>
      <button type="button" className={`btn sm ${at ? "primary" : ""}`} onClick={onLive} data-testid="time-live">{at ? "Back to live" : "● Live"}</button>
    </div>
  );
}
