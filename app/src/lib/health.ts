// Health vocabulary shared by the map, badges and legends.
export const HEALTH: Record<string, { label: string; color: string; tint: string }> = {
  pass: { label: "Passing", color: "#34d399", tint: "rgba(52, 211, 153, 0.14)" },
  at_risk: { label: "At risk", color: "#fbbf24", tint: "rgba(251, 191, 36, 0.14)" },
  uncovered: { label: "Untested", color: "#fbbf24", tint: "rgba(251, 191, 36, 0.10)" },
  fail: { label: "Failing", color: "#f87171", tint: "rgba(248, 113, 113, 0.16)" },
  orphan: { label: "Orphan", color: "#64748b", tint: "rgba(100, 116, 139, 0.16)" },
  ghost: { label: "Proposed", color: "#a78bfa", tint: "rgba(167, 139, 250, 0.10)" },
  not_run: { label: "Not run", color: "#fbbf24", tint: "rgba(251, 191, 36, 0.10)" },
  misplaced: { label: "Misplaced", color: "#fb923c", tint: "rgba(251, 146, 60, 0.16)" },
  linked: { label: "Linked", color: "#2dd4bf", tint: "rgba(45, 212, 191, 0.14)" },
};

/** What each health word means, the one explanation shown wherever it appears (UI improvements 9.5). */
export const HEALTH_TIP: Record<string, string> = {
  pass: "Passing: every test that reaches this code ran at its current version and passed.",
  at_risk: "At risk: not yet proven. A test is missing, has not run since the code changed, or is not built yet. Nothing is known to be broken; run the tests to settle it.",
  uncovered: "Untested: no test reaches this code yet. Add one, or let the test-writing agent do it.",
  fail: "Failing: at least one test that reaches this code fails at its current version.",
  orphan: "Orphan: no requirement reaches this code. Link it to a requirement, or expire it if nothing needs it.",
  ghost: "Proposed: an agent's proposal adds this; it becomes real when the proposal is accepted.",
  not_run: "Not run: the test exists but has not run at the current version of the code it checks.",
  linked: "Linked: it comes from a template and is used as it is; it cannot be changed here. Its root's lightbox turns the link into a copy.",
  misplaced: "Misplaced: it sits outside its C4 parent (code outside a component, a component outside a container, a container outside a context). It is left out of scheduled test runs, and no release goes out until it is placed: right-click it and choose Change parent.",
};

export function healthOf(status: string | undefined) {
  return HEALTH[status ?? "uncovered"] ?? HEALTH.uncovered;
}

/** Overall status for a set of statuses (worst wins). */
export function worst(statuses: string[]): string {
  const rank: Record<string, number> = { misplaced: 5, fail: 4, at_risk: 3, not_run: 3, uncovered: 2, orphan: 1, pass: 0 };
  let best = "pass";
  for (const s of statuses) if ((rank[s] ?? 0) > (rank[best] ?? 0)) best = s;
  return statuses.length ? best : "uncovered";
}

export const STATE_ORDER = ["draft", "planned", "approved", "building", "reviewing", "testing", "ready", "accepted"];

export function stateIndex(state: string): number {
  return STATE_ORDER.indexOf(state);
}

export function relTime(iso?: string | null, now = Date.now()): string {
  if (!iso) return "";
  const s = Math.round((now - new Date(iso).getTime()) / 1000);
  if (s < 5) return "just now";
  if (s < 60) return `${s}s ago`;
  const m = Math.round(s / 60);
  if (m < 60) return `${m}m ago`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h}h ago`;
  return `${Math.round(h / 24)}d ago`;
}

// ---- exact times in the signed-in user's time zone (build spec N-5, N-17) ----
// The zone is the user's inherited `time_zone`: their own, else their hub chain's, else the
// cluster's. With none anywhere (or one this browser does not know) the browser's zone is used.
let zone: string | undefined;

/** True for a time zone name this browser can format in, such as Europe/Paris or UTC. */
export function validTimeZone(tz: string): boolean {
  try { new Intl.DateTimeFormat("en-GB", { timeZone: tz }); return true; } catch { return false; }
}

export function setTimeZone(tz: string | null | undefined) {
  zone = tz && validTimeZone(tz) ? tz : undefined;
}

export function timeZone(): string {
  return zone ?? Intl.DateTimeFormat().resolvedOptions().timeZone;
}

/** An exact time, for a tooltip next to a relative one: `2026-01-01 09:05 Europe/Paris`. */
export function exactTime(iso?: string | null, tz: string = timeZone()): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const use = validTimeZone(tz) ? tz : "UTC";
  const parts = new Intl.DateTimeFormat("en-GB", { timeZone: use, year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).formatToParts(d);
  const get = (t: string) => parts.find((x) => x.type === t)?.value ?? "";
  return `${get("year")}-${get("month")}-${get("day")} ${get("hour")}:${get("minute")} ${use}`;
}
