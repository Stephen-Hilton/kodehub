// The timeline (D-186): the marks on it, and turning a time into a place on the track and back.
import type { Json } from "./api";

/** What /api/timeline says beside its events. */
export interface History { start: string | null; now: string | null; moments: Moment[]; /** Server clock minus this browser's, in ms. */ skew: number }
export interface Moment { id: string; at: string; by?: string; note?: string; kind: string; work_item?: string; approximate?: boolean }

/** A tick: one change, or several too close together to tell apart on the track. */
export interface Tick { at: string; pos: number; notes: string[]; count: number; approximate: boolean; start: boolean }

export interface Span { from: number; to: number }

export const RANGES: { id: string; label: string; ms: number | null }[] = [
  { id: "all", label: "All", ms: null },
  { id: "30d", label: "30 days", ms: 30 * 86400_000 },
  { id: "7d", label: "7 days", ms: 7 * 86400_000 },
  { id: "24h", label: "24 hours", ms: 86400_000 },
  { id: "1h", label: "1 hour", ms: 3600_000 },
  { id: "10m", label: "10 minutes", ms: 600_000 },
];

/** Is `at` a point in time (and not a release id)? */
export const isTime = (at: string | null | undefined): at is string => !!at && /^\d{4}-\d\d-\d\dT/.test(at);

/** The stretch of time the track shows: up to now, back to the start or as far as the range goes. */
export function span(start: string | null, now: number, range: string): Span {
  const ms = RANGES.find((r) => r.id === range)?.ms ?? null;
  const from = start ? Date.parse(start) : now - 60_000;
  // a project seconds old still gets a track with some width
  const first = Math.min(from, now - 1000);
  return { from: ms === null ? first : Math.max(first, now - ms), to: now };
}

/** Where a time sits on the track, in percent (below 0: before what is shown). */
export const posOf = (at: number, s: Span) => ((at - s.from) / (s.to - s.from)) * 100;
/** The time at a place on the track. */
export const timeOf = (pos: number, s: Span) => s.from + (Math.min(100, Math.max(0, pos)) / 100) * (s.to - s.from);

/** The ranges worth offering: shorter than the project is old. */
export const offered = (start: string | null, now: number) =>
  RANGES.filter((r) => r.ms === null || (start !== null && now - Date.parse(start) > r.ms));

/** Ticks for the changes no event on the timeline stands for, those closer than `gap` percent joined. */
export function ticks(moments: Moment[], events: Json[], s: Span, gap = 0.35): Tick[] {
  const named = new Set(events.filter((e) => e.kind === "accept").map((e) => e.key));
  const out: Tick[] = [];
  for (const m of moments) {
    if (m.work_item && named.has(m.work_item)) continue;
    const pos = posOf(Date.parse(m.at), s);
    if (pos < 0 || pos > 100) continue;
    const last = out[out.length - 1];
    if (last && pos - last.pos < gap) {
      // the newest of them is where a click goes: everything the tick names has happened by then
      last.at = m.at; last.count += 1; last.notes = [...last.notes, m.note ?? "A change"].slice(-3);
      last.approximate = last.approximate && !!m.approximate; last.start ||= m.kind === "start";
    } else out.push({ at: m.at, pos, notes: [m.note ?? "A change"], count: 1, approximate: !!m.approximate, start: m.kind === "start" });
  }
  return out;
}

/** The next change before (-1) or after (1) a time; null when there is none. */
export function step(at: number, dir: -1 | 1, moments: Moment[], events: Json[]): string | null {
  const all = [...moments.map((m) => m.at), ...events.map((e) => String(e.at ?? ""))].filter(Boolean)
    .map((t) => ({ t, n: Date.parse(t) })).sort((a, b) => a.n - b.n);
  if (dir > 0) return all.find((x) => x.n > at)?.t ?? null;
  return all.reverse().find((x) => x.n < at)?.t ?? null;
}

/** The weight of a release's line: a patch is fainter than a major or minor release. */
export function releaseWeight(label: string): "major" | "minor" | "patch" {
  const m = /^(\d+)\.(\d+)\.(\d+)/.exec(label);
  if (!m || m[3] !== "0") return "patch";
  return m[2] === "0" ? "major" : "minor";
}
