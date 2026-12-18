// The test schedule of one node, in its own lightbox (UI review 14.1–14.4): off, its level's
// default, or every so often; tested every time it is updated; and, on the project, the default
// of each level and whether a parent's run counts for its children. Defined once, used by the
// project, context, container, component and code lightboxes.
import { useCallback, useEffect, useState } from "react";
import { api, session, type Json } from "../lib/api";
import { relTime } from "../lib/health";
import { useToast } from "./Toasts";
import { Help, Hint } from "./ui";

export type TestLevel = "project" | "context" | "container" | "component" | "code";

/** The level of a node id: `project`, `contexts/…`, `containers/…`, `components/…`, `code/…`. */
export function levelOf(id: string): TestLevel {
  if (id === "project" || id.startsWith("projects/")) return "project";
  if (id.startsWith("contexts/")) return "context";
  if (id.startsWith("containers/")) return "container";
  if (id.startsWith("components/")) return "component";
  return "code";
}

const LEVEL_KEY: Record<TestLevel, string> = { project: "project_hours", context: "context_hours", container: "container_hours", component: "component_hours", code: "code" };
const DEFAULT: Record<TestLevel, number | string> = { project: 24, context: 12, container: 4, component: 2, code: "on_landing" };
const LEVELS: TestLevel[] = ["project", "context", "container", "component", "code"];
const LEVEL_NAME: Record<TestLevel, string> = { project: "Project", context: "Contexts", container: "Containers", component: "Components", code: "Code" };

export const UNITS = [
  { value: "hours", label: "hours", hours: 1 },
  { value: "days", label: "days", hours: 24 },
  { value: "weeks", label: "weeks", hours: 168 },
] as const;

/** Hours as the largest whole unit: 48 → {2, days}. */
export function splitHours(h: number): { every: string; unit: string } {
  for (const u of [...UNITS].reverse()) if (h >= u.hours && Math.abs(h / u.hours - Math.round(h / u.hours)) < 1e-9) return { every: String(Math.round(h / u.hours)), unit: u.value };
  return { every: String(h), unit: "hours" };
}

/** "every 4 h", "every 2 days", "off", "when it lands". */
export function cadenceText(v: unknown): string {
  if (v === "off") return "off";
  if (v === "on_landing") return "when it lands";
  const h = Number(v);
  if (!Number.isFinite(h) || h <= 0) return "—";
  const { every, unit } = splitHours(h);
  return `every ${every} ${Number(every) === 1 ? unit.replace(/s$/, "") : unit}`;
}

/** "in 3h", "in 2d", "due now". */
export function untilText(iso?: string | null, now = Date.now()): string {
  if (!iso) return "not planned";
  const m = Math.round((new Date(iso).getTime() - now) / 60000);
  if (m <= 0) return "due now";
  if (m < 60) return `in ${m}m`;
  const h = Math.round(m / 60);
  return h < 48 ? `in ${h}h` : `in ${Math.round(h / 24)}d`;
}

/** Hours from a draft, or an error. */
export function draftHours(every: string, unit: string): { hours?: number; error?: string } {
  const n = Number(every);
  if (!every.trim() || !Number.isFinite(n) || n <= 0) return { error: "enter a number above 0" };
  const h = n * (UNITS.find((u) => u.value === unit)?.hours ?? 1);
  if (h * 3600 < 60) return { error: "at most once a minute" };
  return { hours: h };
}

function useTestSettings() {
  const toast = useToast();
  const project = session.project();
  const scope = `project:${project}`;
  const [s, setS] = useState<Json>(null);
  const [schedules, setSchedules] = useState<Json[]>([]);
  const load = useCallback(() => {
    if (!project) return;
    api.scopeSettings(scope).then(setS).catch(() => {});
    api.schedules().then(setSchedules).catch(() => {});
  }, [project, scope]);
  useEffect(() => { load(); }, [load]);
  const set = async (key: string, value: Json) => {
    try {
      setS(await api.setSetting(scope, key, value));
      // the plan of timers follows the settings at once
      await api.replanSchedules().then(setSchedules).catch(() => api.schedules().then(setSchedules));
      toast("success", "Test schedule saved");
    } catch (e) { toast("error", (e as Error).message); }
  };
  return { s, schedules, set, editable: !!s?.can_edit };
}

/** One node's test schedule. On the project it also holds every level's default (14.2) and
 *  whether a parent's run counts for its children (14.3). */
export function TestScheduleSection({ node }: { node: string }) {
  const { s, schedules, set, editable } = useTestSettings();
  const level = levelOf(node);
  const key = level === "project" ? "project" : node;
  const cadence: Record<string, unknown> = s?.resolved?.test_cadence?.value ?? {};
  const levelValue = cadence[LEVEL_KEY[level]] ?? DEFAULT[level];
  const ownAll: Record<string, unknown> = s?.resolved?.test_node_schedules?.value ?? {};
  const own = ownAll[key];
  const updAll: Record<string, boolean> = s?.resolved?.test_on_update?.value ?? {};
  // shown at once when changed; the saved value follows when the server answers
  const [onUpdate, setOnUpdate] = useState<boolean>(updAll[key] ?? level === "code");
  useEffect(() => { setOnUpdate(updAll[key] ?? level === "code"); }, [updAll[key], level]); // eslint-disable-line react-hooks/exhaustive-deps
  const mode = own === "off" ? "off" : typeof own === "number" ? "every" : "default";
  const [draftMode, setDraftMode] = useState(mode);
  const [draft, setDraft] = useState(() => splitHours(typeof own === "number" ? own : 24));
  useEffect(() => { setDraftMode(mode); if (typeof own === "number") setDraft(splitHours(own)); }, [mode, own]);
  const sched = schedules.find((x) => x.target === key && (x.action ?? "test_run") === "test_run");
  const { hours, error } = draftHours(draft.every, draft.unit);
  const saveOwn = (v: unknown) => {
    const next = { ...ownAll };
    if (v === undefined) delete next[key]; else next[key] = v;
    return set("test_node_schedules", next);
  };
  const dirty = draftMode !== mode || (draftMode === "every" && hours !== own);
  return (
    <div className="test-schedule" data-testid="test-schedule">
      <div className="cfg-section-title">Test schedule <Help testid="help-test-schedule">
        <span className="help-p">How often this {level === "project" ? "project's" : level} formal tests run again on their own, as well as when a change lands. Its level's default applies unless you choose otherwise here.</span>
        <span className="help-p">Only nodes that are ready for test or live are scheduled. {level === "project" ? "The full project runs at least once a day: it cannot be turned off." : "Off: this node has no timer of its own (a run of what contains it still tests it)."}</span>
      </Help></div>
      <div className="cfg-field">
        <label className="cfg-label">Run on a timer</label>
        {/* the choice, its interval and its Save on one line (never under a lightbox's footer) */}
        <div className="row wrap" style={{ gap: 6 }}>
          <select className="input" style={{ flex: "1 1 200px", minWidth: 0 }} disabled={!editable} value={draftMode} onChange={(e) => setDraftMode(e.target.value as typeof mode)} data-testid="test-schedule-mode" name="kh-test-mode" autoComplete="off">
            <option value="default">{LEVEL_NAME[level]} default · {cadenceText(levelValue)}</option>
            {level !== "project" && <option value="off">Off</option>}
            <option value="every">Every…</option>
          </select>
          {draftMode === "every" && (
            <>
              <input className={`input ${error ? "invalid" : ""}`} inputMode="decimal" style={{ width: 64 }} value={draft.every} disabled={!editable} aria-label="Every"
                onChange={(e) => setDraft({ ...draft, every: e.target.value })} data-testid="test-schedule-every" name="kh-test-every" autoComplete="off" />
              <select className="input" style={{ width: 96 }} value={draft.unit} disabled={!editable} onChange={(e) => setDraft({ ...draft, unit: e.target.value })} data-testid="test-schedule-unit" name="kh-test-unit" autoComplete="off" aria-label="Unit">
                {UNITS.map((u) => <option key={u.value} value={u.value}>{u.label}</option>)}
              </select>
            </>
          )}
          {editable && dirty && (
            <button type="button" className="btn sm primary" data-testid="test-schedule-save"
              disabled={draftMode === "every" && (!!error || (level === "project" && (hours ?? 0) > 24))}
              onClick={() => saveOwn(draftMode === "default" ? undefined : draftMode === "off" ? "off" : hours)}>Save</button>
          )}
        </div>
        {draftMode === "every" && error && <div className="field-error">{error}</div>}
        {level === "project" && draftMode === "every" && hours !== undefined && hours > 24 && <div className="field-error">the full project runs at least daily</div>}
      </div>
      <div className="row">
        <Hint tip={level === "code" ? "Code is tested as each change to it lands. Turn it off to test this code only on its timer and with what contains it." : `Run this ${level}'s tests whenever a change anywhere inside it lands, as well as on its timer.`}>
          <label className="row" style={{ gap: 6, fontSize: 12.5 }}>
            <input type="checkbox" checked={onUpdate} disabled={!editable} data-testid="test-on-update" name="kh-test-on-update"
              onChange={(e) => { setOnUpdate(e.target.checked); set("test_on_update", { ...updAll, [key]: e.target.checked }); }} />
            Test every time it is updated
          </label>
        </Hint>
      </div>
      <div className="faint small" data-testid="test-schedule-state">
        {sched ? (sched.enabled
          ? <>Next run {untilText(sched.next_due)}
            {sched.last_run ? <> · last run {relTime(sched.last_run)}{sched.credited_by ? " (counted from a run of what contains it)" : ""}</> : null}</>
          : <>No timer: {sched.disabled_reason ?? "paused"}</>)
          : level === "code" ? (onUpdate ? "Tested when a change to it lands." : "No timer, and not tested on landing.") : "No timer yet: it is scheduled once it is ready for test."}
      </div>
      {level === "project" && <LevelDefaults s={s} set={set} editable={editable} />}
    </div>
  );
}

/** The default of each level (14.2): plain level names, each off or every so often. */
function LevelDefaults({ s, set, editable }: { s: Json; set: (k: string, v: Json) => Promise<void>; editable: boolean }) {
  const cadence: Record<string, unknown> = s?.resolved?.test_cadence?.value ?? {};
  const parentCounts = s?.resolved?.test_parent_runs_count?.value !== false;
  return (
    <div className="level-defaults" data-testid="test-level-defaults">
      <div className="cfg-section-title">Default for each level <Help testid="help-level-defaults">
        <span className="help-p">How often each level is tested when a node does not choose its own schedule. Defaults: code when it lands, components every 2 hours, containers every 4 hours, contexts every 12 hours, the full project every day.</span>
        <span className="help-p">Shorter intervals catch problems sooner but use more of the cluster.</span>
      </Help></div>
      {LEVELS.map((l) => <LevelRow key={l} level={l} value={cadence[LEVEL_KEY[l]] ?? DEFAULT[l]} editable={editable}
        onSave={(v) => set("test_cadence", { ...cadence, [LEVEL_KEY[l]]: v })} />)}
      <Hint tip="When a parent's test run passes, it has tested everything inside it: their next scheduled run is counted from it. Without this, a project tested daily with containers every 6 hours runs some container tests twice in a row." as="div">
        <label className="row" style={{ gap: 6, fontSize: 12.5, marginTop: 6 }}>
          <input type="checkbox" checked={parentCounts} disabled={!editable} data-testid="test-parent-counts" name="kh-parent-counts"
            onChange={(e) => set("test_parent_runs_count", e.target.checked)} />
          Parent test runs count: a passing run of a parent resets its children's timers
        </label>
      </Hint>
    </div>
  );
}

function LevelRow({ level, value, editable, onSave }: { level: TestLevel; value: unknown; editable: boolean; onSave: (v: unknown) => void }) {
  const mode = value === "off" ? "off" : value === "on_landing" ? "landing" : "every";
  const [m, setM] = useState(mode);
  const [d, setD] = useState(() => splitHours(typeof value === "number" ? value : 24));
  useEffect(() => { setM(mode); if (typeof value === "number") setD(splitHours(value)); }, [mode, value]);
  const { hours, error } = draftHours(d.every, d.unit);
  const tooRare = level === "project" && (hours ?? 0) > 24;
  const next = m === "off" ? "off" : m === "landing" ? "on_landing" : hours;
  const dirty = next !== value;
  return (
    <div className="level-row" data-testid={`test-level-${level}`}>
      <span className="level-name">{LEVEL_NAME[level]}</span>
      <select className="input" style={{ width: 130 }} value={m} disabled={!editable} onChange={(e) => setM(e.target.value as typeof mode)} name={`kh-level-${level}`} autoComplete="off" data-testid={`test-level-${level}-mode`}>
        {level === "code" && <option value="landing">When it lands</option>}
        {level !== "project" && level !== "code" && <option value="off">Off</option>}
        <option value="every">Every…</option>
      </select>
      {m === "every" ? (
        <>
          <input className={`input ${error || tooRare ? "invalid" : ""}`} inputMode="decimal" style={{ width: 60 }} value={d.every} disabled={!editable}
            onChange={(e) => setD({ ...d, every: e.target.value })} name={`kh-level-${level}-every`} autoComplete="off" data-testid={`test-level-${level}-every`} />
          <select className="input" style={{ width: 92 }} value={d.unit} disabled={!editable} onChange={(e) => setD({ ...d, unit: e.target.value })} name={`kh-level-${level}-unit`} autoComplete="off">
            {UNITS.map((u) => <option key={u.value} value={u.value}>{u.label}</option>)}
          </select>
        </>
      ) : <span className="spacer" />}
      {editable && dirty && <button type="button" className="btn sm" disabled={m === "every" && (!!error || tooRare)} onClick={() => onSave(next)} data-testid={`test-level-${level}-save`}>Save</button>}
      {tooRare && <span className="field-error">at least daily</span>}
    </div>
  );
}
