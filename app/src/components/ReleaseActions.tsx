// The actions on a release and on an environment, on the Releases tab (D-187): what runs where is
// data, so it is here; how an environment is set up is on the Configuration graph.
import { useCallback, useEffect, useState } from "react";
import { api, releaseKey, type Json, type Release } from "../lib/api";
import { relTime } from "../lib/health";
import { envName, envsOf } from "../lib/envs";
import { Help } from "./Help";
import { useToast } from "./Toasts";

function useAct(onChanged?: () => void) {
  const toast = useToast();
  const [busy, setBusy] = useState<string | null>(null);
  const act = async (key: string, f: () => Promise<void>) => {
    setBusy(key);
    try { await f(); } catch (e) { toast("error", String((e as Error).message)); } finally { setBusy(null); onChanged?.(); }
  };
  return { busy, act, toast };
}

/** What a deployment that did not simply succeed came to, in words. */
function outcome(r: Json, name: string): string {
  if (r.waiting_for_machine) return `Ready: its scripts run on your own machine (kodehub deploy-here "${name}")`;
  if (r.waiting) return `Under way in ${name}: a part of it waits`;
  if (r.script) return `The ${r.script} script failed in ${name}`;
  if (r.gate?.ok) return `The deployment into ${name} failed`;
  return `Gate for ${name} failed`;
}
const STATE: Record<string, string> = { pending: "about to start", awaiting_approval: "waits for sign-off", waiting_for_machine: "waits for your machine", running: "running", succeeded: "deployed", failed: "failed" };

/** One deployment: its state, what can be done about it, its log, and in a group its parts. */
function DeploymentRow({ d, nameOf, busy, onAct, label }: { d: Json; nameOf: (id: string) => string; busy: boolean; onAct: (what: "approve" | "retry" | "cancel", d: Json) => void; label?: string }) {
  const [full, setFull] = useState<Json | null>(null);
  const [open, setOpen] = useState(!!d.group && d.state !== "succeeded");
  useEffect(() => { let on = true; if (open) api.deployment(d._key).then((v) => { if (on) setFull(v); }).catch(() => {}); return () => { on = false; }; }, [open, d._key, d.state, d.updated_at]);
  const parts: Json[] = full?.parts ?? [];
  const spared: string[] = (full?.plan ?? []).filter((n: string) => !parts.some((p) => p.environment === n));
  const live = !["succeeded", "failed"].includes(d.state);
  const values = (full?.logs ?? []).flatMap((l: Json) => Object.entries({ ...(l.detail?.reported ?? {}), ...(l.detail?.values ?? {}), ...Object.assign({}, ...(l.detail?.steps ?? []).map((s: Json) => s.reported ?? {})) }));
  return (
    <div className="deployment" data-testid={`deployment-${d.environment}`} data-state={d.state}>
      <div className="row">
        <button type="button" className="link-btn" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? "▾" : "▸"} <b>{label ?? nameOf(d.release)}</b></button>
        <span className={d.state === "failed" ? "field-error" : "faint"}>{STATE[d.state] ?? d.state}</span><span className="faint">{relTime(d.finished_at ?? d.updated_at ?? d.created_at)}</span>
        <span className="spacer" />
        {d.state === "awaiting_approval" && <button className="btn sm primary" disabled={busy} data-testid={`approve-${d.environment}`} onClick={() => onAct("approve", d)}>Approve</button>}
        {d.state === "failed" && <button className="btn sm" disabled={busy} data-testid={`retry-${d.environment}`} onClick={() => onAct("retry", d)}>Retry</button>}
        {live && <button className="btn sm ghost-btn" disabled={busy} data-testid={`cancel-${d.environment}`} title="Stop waiting for it: it counts as failed, and can be retried. What a script already did stays done." onClick={() => onAct("cancel", d)}>Give up</button>}
      </div>
      {open && full && (
        <div className="deployment-in">
          {parts.map((p) => <DeploymentRow key={p._key} d={p} nameOf={nameOf} busy={busy} onAct={onAct} label={envName(p.environment)} />)}
          {spared.map((n) => <div key={n} className="faint">{envName(n)} · {live ? "not yet" : "not deployed to"}</div>)}
          {d.state === "waiting_for_machine" && <p className="small">On that machine: <code>kodehub deploy-here "{d.environment}"</code></p>}
          {!d.group && (full.logs ?? []).filter((l: Json) => l.detail?.output || l.detail?.error || l.detail?.steps || l.status === "failed").map((l: Json) => (
            <div key={l._key}><span className={l.status === "failed" ? "field-error" : "faint"}>{l.step}{l.detail?.exit_code ? ` · ended with ${l.detail.exit_code}` : ""}</span>
              {(l.detail?.output || l.detail?.error) && <pre className="prompt-view">{l.detail.output || l.detail.error}</pre>}
              {(l.detail?.steps ?? []).map((s: Json, i: number) => <pre key={i} className="prompt-view">{s.output || s.error || `${s.step}: no output`}</pre>)}</div>
          ))}
          {values.length > 0 && <dl className="env-fields" data-testid="deployment-values">{values.map(([k, v]: [string, unknown], i: number) => <div key={i} style={{ display: "contents" }}><dt>{k}</dt><dd>{String(v)}</dd></div>)}</dl>}
        </div>
      )}
    </div>
  );
}

function GateReport({ gate }: { gate: Json }) {
  if (!gate) return null;
  return (
    <div className="gate" data-testid="gate-report">
      <b>Gate · {gate.environment}</b> — {gate.ok ? <span style={{ color: "var(--pass)" }}>passed</span> : <span style={{ color: "var(--fail)" }}>failed</span>}
      {(gate.checks ?? []).map((c: Json, i: number) => (
        <div className="gate-check" key={i}><span>{c.ok ? "✓" : "✗"}</span><span>{c.check}</span>
          {c.total !== undefined && <span className="faint">({c.total - (c.failed?.length ?? 0)}/{c.total})</span>}</div>
      ))}
      {gate.error && <div className="faint">{gate.error}</div>}
    </div>
  );
}

/** What a person can do with one release: deploy, freeze, hotfix, relabel, compare, verify and
 *  download it (moved here from the Configuration graph, D-187). */
export function ReleaseActions({ v, versions, envs, onChanged }: { v: Release; versions: Release[]; envs: Json[]; onChanged?: () => void }) {
  const { busy, act, toast } = useAct(onChanged);
  const [gate, setGate] = useState<Json>(null);
  const [diff, setDiff] = useState<Json>(null);
  const [detail, setDetail] = useState<Release | null>(null);
  const live = versions.find((x) => x._key === v._key) ?? v;
  // candidate / complete are computed for one release at a time
  useEffect(() => { let on = true; api.release(live._id).then((d) => { if (on) setDetail(d); }).catch(() => {}); return () => { on = false; }; }, [live._id, live.state, live.root_hash]);
  // where releases start: an environment or group nothing is promoted into
  const first = envs.find((e) => e.entry && !e.in)?.name;
  const cur = versions.find((x) => x.current);
  const notPassed = detail?.tests_not_passed?.length ?? 0;
  const [relabel, setRelabel] = useState<string | null>(null);
  useEffect(() => { setRelabel(null); }, [live._key]);
  return (
    <div data-testid={`release-${live.label}`}>
        {detail && (
          <div style={{ marginTop: 6 }} data-testid="release-status">
            {detail.tests_passed ? `All ${detail.tests ?? 0} tests passed` : `${notPassed} of ${detail.tests ?? 0} tests have not passed`}
            {detail.use_cases_passed ? "" : " · a live use case has not passed"}
            {(detail.build_targets?.length ?? 0) > 0 && <> · build targets {detail.build_targets!.filter((t: Json) => t.ok).length}/{detail.build_targets!.length}</>}
            {" · "}<b>{detail.complete ? "complete" : "not complete"}</b>
          </div>
        )}
        {!!live.templates?.length && (
          <div className="faint" style={{ marginTop: 4 }} data-testid="release-templates">Includes the linked templates {live.templates.map((t) => `${t.title} v${t.version}`).join(", ")}</div>
        )}
        {live.state === "open" && relabel !== null && (
          <form className="row" style={{ marginTop: 8 }} data-testid="relabel-form" onSubmit={(e) => {
            e.preventDefault();
            const to = relabel.trim();
            if (!to || to === live.label) { setRelabel(null); return; }
            act("relabel", async () => { const r = await api.relabelRelease(live._id, to); toast("success", `Release ${live.label} is now ${r.label}`); setRelabel(null); });
          }}>
            <input className="input mono" style={{ flex: 1 }} autoFocus value={relabel} onChange={(e) => setRelabel(e.target.value)} placeholder="1.2.3, 1.2.3-beta.1+win64 or 1.2.3a"
              data-testid="relabel-input" name="kh-release-relabel" autoComplete="off" />
            <button className="btn sm primary" disabled={!!busy || !relabel.trim()} data-testid="relabel-save">Save label</button>
            <Help testid="help-relabel"><span className="help-p">The whole label of this release: major.minor.patch, with an optional pre-release suffix after a hyphen and build metadata after a plus sign, such as 1.2.3-beta.1+win64. The short 1.2.3a is read as 1.2.3-a. Only an open release can be relabelled, and a label is used once in a project. A frozen release keeps its label for good.</span></Help>
          </form>
        )}
        <GateReport gate={gate} />
        {diff && (
          <div className="diff-list" style={{ marginTop: 8 }} data-testid="release-diff">
            {diff.changed.map((c: Json) => <div className="chg" key={c.id}>~ {c.name} <span className="faint">{c.level}</span></div>)}
            {diff.added.map((c: Json) => <div className="add" key={c.id}>+ {c.name} <span className="faint">{c.level}</span></div>)}
            {diff.removed.map((c: Json) => <div className="rem" key={c.id}>− {c.name} <span className="faint">{c.level}</span></div>)}
            {!diff.changed.length && !diff.added.length && !diff.removed.length && <div className="faint">identical</div>}
          </div>
        )}
      <div className="row wrap release-buttons" style={{ gap: 6, marginTop: 12 }}>
        {live.state === "open" && first && !live.running_in?.includes(first) && (
          <button className="btn sm primary" disabled={!!busy} data-testid={`deploy-${live.label}`} onClick={() => act(first, async () => {
            const r = await api.deploy(live._id, first);
            if (r.gate) setGate({ ...r.gate, environment: r.gate.environment ?? first });
            toast(r.deployed ? "success" : r.awaiting_approval || r.waiting || r.waiting_for_machine ? "info" : "error", r.deployed ? `Deployed into ${first}` : r.awaiting_approval ? `Waiting for approval in ${first}` : outcome(r, first));
          })}>Deploy to {/^[a-z0-9]+$/.test(first) ? first : envName(first)}</button>
        )}
        {live.state === "open" && !live.current && <button className="btn sm ghost-btn" disabled={!!busy} onClick={() => act("cur", async () => { await api.makeCurrent(live._id); toast("success", `New work goes into ${live.label}`); })}>Make current</button>}
        {live.state === "open" && relabel === null && <button className="btn sm ghost-btn" disabled={!!busy} data-testid={`relabel-${live.label}`} title="Change this open release's label, pre-release suffix or build metadata" onClick={() => setRelabel(live.label)}>Relabel</button>}
        {live.state === "open" && <button className="btn sm ghost-btn" disabled={!!busy} data-testid={`freeze-${live.label}`} onClick={() => act("freeze", async () => { await api.freezeRelease(live._id, "frozen by hand"); toast("success", `${live.label} is frozen`); })}>Freeze</button>}
        {live.state === "frozen" && <button className="btn sm ghost-btn" disabled={!!busy} data-testid={`hotfix-${live.label}`} onClick={() => act("hotfix", async () => { const r = await api.hotfix(live._id); toast("success", `Opened hotfix ${r.label} from ${live.label}`); })}>Hotfix</button>}
        <button className="btn sm ghost-btn" disabled={!!busy} data-testid={`verify-${live.label}`} title="Recompute the root hash from everything in the release and compare"
          onClick={() => act("verify", async () => { const r = await api.verifyRelease(live._id); toast(r.ok ? "success" : "error", r.ok ? `Root hash of ${live.label} verified (${r.versions} versions)` : `Root hash of ${live.label} does not match its content`); })}>Verify</button>
        {cur && cur._id !== live._id && <button className="btn sm ghost-btn" onClick={async () => setDiff(await api.diff(live._id, cur._id))}>Diff with {cur.label}</button>}
        <button className="btn sm ghost-btn" disabled={!!busy} data-testid={`download-${live.label}`} title="Everything of this release in one archive: the release, the project as files, and its built artifacts"
          onClick={() => act("download", async () => {
            const { name, blob } = await api.downloadRelease(live._id);
            const url = URL.createObjectURL(blob);
            const a = document.createElement("a");
            a.href = url; a.download = name;
            document.body.appendChild(a); a.click(); a.remove();
            setTimeout(() => URL.revokeObjectURL(url), 10_000);
            toast("success", `Downloaded ${name}`);
          })}>Download</button>
      </div>
    </div>
  );
}

/** What runs in one environment, and the deployments into it: promote, approve, retry, roll back. */
export function EnvDeployments({ env, envs, versions, onChanged }: { env: Json; envs: Json[]; versions: Release[]; onChanged?: () => void }) {
  const { busy, act, toast } = useAct(onChanged);
  const [gate, setGate] = useState<Json>(null);
  const [deployments, setDeployments] = useState<Json[]>([]);
  const load = useCallback(() => api.deployments(env.name).then(setDeployments).catch(() => setDeployments([])), [env.name]);
  useEffect(() => { load(); }, [load, versions]);
  const live = envs.find((e) => e.name === env.name) ?? env;
  const from: string[] = (live.from ?? []).map((p: Json) => p.from);
  const to = envsOf(envs).filter((e) => e.from.some((p) => p.from === env.name));
  const running: Json[] = live.running ?? [];
  const nameOf = (id: string) => versions.find((x) => x._id === id)?.label ?? releaseKey(id);
  const under = deployments.filter((d) => !["succeeded", "failed"].includes(d.state));
  // what can be promoted: it runs everywhere this is promoted from, and not here
  const at = (n: string): Json[] => envs.find((e) => e.name === n)?.running ?? [];
  const below = from.length ? at(from[0]).find((d) => !running.some((c) => c.release === d.release) && from.every((f) => at(f).some((x) => x.release === d.release)) && !under.some((u) => u.release === d.release)) : null;
  const waiting = deployments.filter((d) => d.state === "awaiting_approval");
  const failed = deployments.filter((d) => d.state === "failed");
  // the last ones, and any that has not ended; parts show inside their group's
  const shown = deployments.filter((d, i) => i < 4 || !["succeeded", "failed"].includes(d.state));
  const onAct = (what: "approve" | "retry" | "cancel", d: Json) => act(`${what}-${d._key}`, async () => {
    const into = envName(d.environment);
    if (what === "approve" && !window.confirm(`Approve deploying ${nameOf(d.release)} into ${into}? This is your human sign-off.`)) return;
    if (what === "cancel" && !window.confirm(`Give up on deploying ${nameOf(d.release)} into ${into}? It counts as failed. What a script already did stays done.`)) return;
    if (what === "cancel") { await api.cancelDeployment(d._key); load(); return; }
    report(what === "approve" ? await api.approveDeployment(d._key) : await api.retryDeployment(d._key));
  });
  const report = (r: Json) => {
    if (r.gate) setGate({ ...r.gate, environment: r.gate.environment ?? env.name });
    if (r.awaiting_approval) toast("info", `Waiting for your approval to deploy into ${env.name}`);
    else toast(r.deployed ? "success" : r.waiting || r.waiting_for_machine ? "info" : "error", r.deployed ? `Deployed into ${env.name}` : outcome(r, env.name));
    load();
  };
  return (
    <>
      <div data-testid={`env-${env.name}`}>
        {/* every field shows, even before anything is deployed (12.8) */}
        <dl className="env-fields" data-testid="env-fields">
          <dt>Running</dt><dd><b data-testid={`env-${env.name}-release`}>{running.length ? running.map((d) => nameOf(d.release)).join(", ") : "—"}</b></dd>
          <dt>Status</dt><dd>{waiting.length ? "waiting for sign-off" : under.length ? "a deployment is under way" : failed.length && !running.length ? "last deployment failed" : running.length ? "running" : "nothing deployed yet"}</dd>
          <dt>Last deployed</dt><dd>{running[0]?.finished_at ? relTime(running[0].finished_at) : "never"}</dd>
          <dt>Comes from</dt><dd>{from.length ? from.map(envName).join(", ") : live.in ? `${envName(live.in)}, its group` : "any release: releases can start here"}</dd>
          <dt>Promotes to</dt><dd>{to.length ? to.map((e) => envName(e.name)).join(", ") : "nothing further"}</dd>
          {!live.group && <><dt>Holds</dt><dd>{live.max_releases ? `at most ${live.max_releases} release${live.max_releases === 1 ? "" : "s"}` : "any number of releases"}</dd></>}
          <dt>Sign-off</dt><dd>{live.requires_human_approval ? "a person approves each deployment" : "not needed"}</dd>
        </dl>
        {shown.length > 0 && <div className="cfg-section-title">Deployments</div>}
        {shown.map((d) => <DeploymentRow key={d._key} d={d} nameOf={nameOf} busy={!!busy} onAct={onAct} />)}
        <GateReport gate={gate} />
      </div>
      <div className="row wrap" style={{ gap: 6, marginTop: 12 }}>
        {below && (
          <button className="btn sm primary" disabled={!!busy} data-testid={`promote-${env.name}`} onClick={() => act(env.name, async () => {
            if (live.requires_human_approval && !window.confirm(`Deploy ${nameOf(below.release)} into ${envName(env.name)}? It waits for your sign-off before it runs.`)) return;
            report(await api.deploy(below.release, env.name));
          })}>Deploy {nameOf(below.release)} from {from.map(envName).join(", ")}</button>
        )}
        {running.length > 0 && deployments.some((d) => d.state === "succeeded" && d.superseded_by && !d.rolled_back) && (
          <button className="btn sm" disabled={!!busy} data-testid={`rollback-${env.name}`} onClick={() => act(env.name, async () => {
            if (live.requires_human_approval && !window.confirm(`Roll ${envName(env.name)} back to the release it ran before? It waits for your sign-off.`)) return;
            const r = await api.rollback(env.name);
            if (r.gate) setGate({ ...r.gate, environment: env.name });
            toast(r.deployed ? "success" : r.awaiting_approval ? "info" : "error", r.deployed ? `${env.name} rolled back to ${nameOf(r.rolled_back_to)}` : r.awaiting_approval ? "Rollback waits for your approval" : `Gate for ${env.name} failed`);
          })}>Rollback</button>
        )}
      </div>
    </>
  );
}
