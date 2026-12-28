// The Releases tab (UI review 15, D-176): every release, the environments it runs in, and a
// guided way to open the next one. A release is open while work lands in it; after its
// promotion rule (N passing runs of the whole project in a row) it is a release candidate;
// once its approver approves it, it is released (and frozen).
import { useEffect, useMemo, useState } from "react";
import { api, type BugTest, type Json, type Release, type Requirement } from "../lib/api";
import { envName } from "../lib/envs";
import { compareReleases, parseLabel } from "../lib/releases";
import { DocBody, type OpenPage } from "../components/DocView";
import { EnvDeployments, ReleaseActions } from "../components/ReleaseActions";
import { useToast } from "../components/Toasts";
import { Help } from "../components/Help";
import { LbTitle, Modal, Pill, type Tone } from "../components/ui";
import { When } from "../components/When";
import { CONFIGURATION_LABEL, WORK_LABEL } from "../lib/labels";

type Stage = "open" | "candidate" | "released" | "frozen";
type Detail = Release & { stage?: Stage; passing_runs?: number; passing_runs_needed?: number; addresses?: string[]; promotion?: { passing_runs: number; approver?: string }; approved_by?: string; approved_at?: string };
type Filter = "all" | "running" | "upcoming" | "frozen";
type Bump = "major" | "minor" | "patch";

export const STAGE_TONE: Record<Stage, Tone> = { open: "risk", candidate: "accent", released: "pass", frozen: "ghost" };
export const STAGE_TIP: Record<Stage, string> = {
  open: "Open: work still lands in it. It becomes a release candidate after its promotion rule is met.",
  candidate: "Release candidate: its promotion rule is met (enough passing runs in a row). It is released once its approver approves it.",
  released: "Released: approved, and frozen. It never changes again; a fix is a hotfix release based on it.",
  frozen: "Frozen: it never changes again (deployed beyond where releases start, replaced by a newer release, or frozen by hand).",
};
const FILTERS: { id: Filter; label: string; tip: string }[] = [
  { id: "all", label: "All", tip: "Every release, newest first" },
  { id: "running", label: "In an environment", tip: "Releases running in an environment now" },
  { id: "upcoming", label: "Upcoming", tip: "Open releases and release candidates: not released yet" },
  { id: "frozen", label: "Frozen", tip: "Releases that never change again" },
];

/** The stage of a release from the list alone (the list does not carry the run count). */
const listStage = (r: Release & { approved_by?: string }): Stage => (r.approved_by ? "released" : r.state === "frozen" ? "frozen" : "open");

/** The next label of each kind after the newest release (15.2). */
export function bumped(all: { major: number; minor: number; patch: number; prerelease?: string | null }[], kind: Bump): { major: number; minor: number; patch: number } {
  const top = all.reduce<(typeof all)[number] | null>((m, r) => (m && compareReleases(m, r) >= 0 ? m : r), null) ?? { major: 0, minor: 0, patch: 0 };
  if (kind === "major") return { major: top.major + 1, minor: 0, patch: 0 };
  if (kind === "minor") return { major: top.major, minor: top.minor + 1, patch: 0 };
  return { major: top.major, minor: top.minor, patch: top.patch + 1 };
}

export function ReleasesScreen({ versions, environments, me, onChanged, onOpenDocPage }: { versions: Release[]; environments: Json[]; me: Json | null; onChanged: () => void; onOpenDocPage?: OpenPage }) {
  const [filter, setFilter] = useState<Filter>("all");
  const [open, setOpen] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [env, setEnv] = useState<string | null>(null);
  const shown = useMemo(() => {
    const list = [...versions].sort((a, b) => compareReleases(b, a) || b.number - a.number);
    if (filter === "running") return list.filter((r) => r.running_in?.length);
    if (filter === "upcoming") return list.filter((r) => r.state === "open");
    if (filter === "frozen") return list.filter((r) => r.state === "frozen");
    return list;
  }, [versions, filter]);
  const envs = useMemo(() => [...environments].sort((a, b) => (a.order ?? 0) - (b.order ?? 0)), [environments]);
  const openEnv = envs.find((e) => e.name === env);
  return (
    <div className="screen releases-screen" data-testid="releases-screen">
      <div className="screen-head">
        <h2>Releases</h2>
        <span className="faint">snapshots of the whole project, and where each one runs</span>
        <Help testid="help-releases-tab"><span className="help-p">A release is the full snapshot of the project, labelled major.minor.patch. There is one open release at a time: new work lands in it. After its promotion rule is met (for example three passing runs of every test in a row) it is a release candidate; when its approver approves it, it is released and frozen. Deploying a release beyond where releases start also freezes it. A fix to a frozen release is a hotfix: a new release based on it.</span></Help>
        <span style={{ flex: 1 }} />
        <button type="button" className="btn primary" data-testid="release-new" onClick={() => setCreating(true)}>New release</button>
      </div>
      <div className="row releases-filters" role="tablist">
        {FILTERS.map((f) => (
          <button type="button" key={f.id} className={`chip ${filter === f.id ? "on" : ""}`} title={f.tip} data-testid={`releases-filter-${f.id}`} onClick={() => setFilter(f.id)}>{f.label}</button>
        ))}
      </div>
      <div className="releases-envs" data-testid="releases-envs">
        {envs.filter((e) => !e.in).map((e) => <EnvCell key={e.name} e={e} envs={envs} versions={versions} onEnv={setEnv} onRelease={setOpen} />)}
      </div>
      <table className="releases-table" data-testid="releases-table">
        <thead><tr><th>Release</th><th>Name</th><th>State</th><th>Runs in</th><th>Opened</th></tr></thead>
        <tbody>
          {shown.map((r) => {
            const st = listStage(r);
            return (
              <tr key={r._key} className="clickable" onClick={() => setOpen(r._id)} data-testid={`releases-row-${r.label}`}>
                <td><b className="mono">{r.label}</b>{r.current && <span className="faint"> · current</span>}{r.hotfix_of && <span className="faint"> · hotfix</span>}</td>
                <td>{r.name ?? <span className="faint">—</span>}</td>
                <td><Pill tone={STAGE_TONE[st]} title={STAGE_TIP[st]}>{st}</Pill></td>
                <td>{r.running_in?.length ? r.running_in.map((e) => <Pill key={e} tone="teal">{e}</Pill>) : <span className="faint">—</span>}</td>
                <td><When at={r.created_at} /></td>
              </tr>
            );
          })}
          {!shown.length && <tr><td colSpan={5} className="faint" data-testid="releases-empty">No release matches this filter.</td></tr>}
        </tbody>
      </table>
      <BugTests />
      {open && <ReleaseLightbox id={open} me={me} onOpenDocPage={onOpenDocPage} versions={versions} envs={envs} onClose={() => setOpen(null)} onChanged={onChanged} />}
      {openEnv && (
        <Modal onClose={() => setEnv(null)} width={560} testid="env-lightbox" title={<LbTitle icon="environment" type={openEnv.group ? "Environments" : "Environment"} name={envName(env!)}
          sub={`What runs here, and deployments into it. How it is set up is on the ${CONFIGURATION_LABEL} graph.`} />}>
          <EnvDeployments env={openEnv} envs={envs} versions={versions} onChanged={onChanged} />
        </Modal>
      )}
      {creating && <NewReleaseLightbox versions={versions} onClose={() => setCreating(false)} onCreated={(r) => { setCreating(false); onChanged(); setOpen(r._id); }} />}
    </div>
  );
}

/** An environment and the release in it; a group with what is in it. */
function EnvCell({ e, envs, versions, onEnv, onRelease }: { e: Json; envs: Json[]; versions: Release[]; onEnv: (n: string) => void; onRelease: (id: string) => void }) {
  const r = versions.find((v) => v.running_in?.includes(e.name));
  return (
    <div className={`env-cell ${e.group ? "group" : ""}`} data-testid={`releases-env-${e.name}`}>
      <button type="button" className="link-btn" title={`Deployments into ${envName(e.name)}: promote, approve, roll back`} onClick={() => onEnv(e.name)} data-testid={`releases-env-open-${e.name}`}>{envName(e.name)}</button>
      {e.group ? <div className="releases-envs">{envs.filter((x) => x.in === e.name).map((x) => <EnvCell key={x.name} e={x} envs={envs} versions={versions} onEnv={onEnv} onRelease={onRelease} />)}</div>
        : r ? <button type="button" className="link-btn mono" onClick={() => onRelease(r._id)}>{r.label}</button> : <span className="faint">nothing yet</span>}
    </div>
  );
}

/** Tests made from reported bugs (review 17): each stays in every release until a person
 *  retires it; the test review agent says whether each is still valid. */
function BugTests() {
  const toast = useToast();
  const [rows, setRows] = useState<BugTest[] | null>(null);
  const [busy, setBusy] = useState(false);
  const load = () => api.bugTests().then(setRows).catch(() => setRows([]));
  useEffect(() => { load(); }, []);
  const review = async () => {
    setBusy(true);
    try {
      const r = await api.reviewTests();
      toast(r.already_queued ? "info" : "success", r.already_queued ? "A test review is already waiting or running." : `The test review agent will check the tests (work item ${r.queued}).`);
    } catch (e) { toast("error", e instanceof Error ? e.message : String(e)); } finally { setBusy(false); }
  };
  const verdict = (t: BugTest) => {
    if (t.retired_at) return <Pill tone="ghost" title="A person retired it: it left the open release and runs no more.">retired</Pill>;
    const v = t.validity;
    if (!v) return <span className="faint">not reviewed yet</span>;
    if (v.verdict === "obsolete") return <Pill tone={v.approval === "rejected" ? "neutral" : "risk"} title={v.reason}>{v.approval === "rejected" ? "kept by a person" : "obsolete? needs you"}</Pill>;
    return <Pill tone={v.verdict === "valid" ? "pass" : "neutral"} title={v.reason}>{v.verdict}</Pill>;
  };
  return (
    <div className="card bug-tests" data-testid="bug-tests">
      <div className="section-head">
        <span className="section-title">Bug tests</span>
        <Help testid="help-bug-tests"><span className="help-p">Every reported bug becomes a test that reproduces it, placed where the fault lives in the graph. The test stays in every later release: no release becomes a release candidate while it fails. Before each release the test review agent checks that every test still makes sense; a test it calls obsolete waits on the {WORK_LABEL} tab for a person to retire it or keep it.</span></Help>
        <span className="spacer" />
        <button type="button" className="btn sm" disabled={busy} onClick={review} data-testid="bug-tests-review">Review tests now</button>
      </div>
      {rows === null ? <div className="faint">Loading…</div> : !rows.length ? (
        <div className="faint" data-testid="bug-tests-empty">No bug tests yet. Use <b>Report a bug</b> at the top to report one.</div>
      ) : (
        <table className="releases-table" data-testid="bug-tests-table">
          <thead><tr><th>Bug</th><th>Test</th><th>Where</th><th>Now</th><th>Review</th><th>Reported</th></tr></thead>
          <tbody>
            {rows.map((t) => (
              <tr key={t.id} data-testid={`bug-test-${t.key}`}>
                <td title={t.bug?.report}>{t.bug?.title ?? "—"}</td>
                <td className="mono">{t.name}</td>
                <td>{t.placed_name ?? <span className="faint">—</span>}</td>
                <td>{t.retired_at ? <span className="faint">—</span> : <Pill tone={t.status === "pass" ? "pass" : t.status === "fail" ? "fail" : "neutral"}>{t.status === "pass" ? "fixed" : t.status === "fail" ? "failing" : t.status}</Pill>}</td>
                <td>{verdict(t)}</td>
                <td>{t.bug?.reported_at ? <When at={t.bug.reported_at} /> : "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

/** What a release can address: the project's requirements, and its failing tests (its bugs). */
function useAddressable() {
  const [reqs, setReqs] = useState<Requirement[]>([]);
  const [bugs, setBugs] = useState<string[]>([]);
  useEffect(() => {
    api.requirements().then((r) => setReqs(r.requirements)).catch(() => setReqs([]));
    api.releases().then((all) => {
      const cur = all.find((r) => r.current);
      return cur ? api.release(cur._id).then((d) => setBugs(d.tests_not_passed ?? [])) : undefined;
    }).catch(() => setBugs([]));
  }, []);
  return { reqs, bugs };
}

const addrText = (a: string, reqs: Requirement[]) => {
  const k = a.split("/").pop() ?? a;
  if (a.startsWith("requirements/")) return reqs.find((r) => r._key === k)?.title ?? k;
  return `failing test ${k}`;
};

function NewReleaseLightbox({ versions, onClose, onCreated }: { versions: Release[]; onClose: () => void; onCreated: (r: Release) => void }) {
  const toast = useToast();
  const [bump, setBump] = useState<Bump | "other">("minor");
  const [typed, setTyped] = useState("");
  const [name, setName] = useState("");
  const [addr, setAddr] = useState<string[]>([]);
  const [runs, setRuns] = useState(3);
  const [approver, setApprover] = useState("");
  const [users, setUsers] = useState<{ key: string; display_name: string }[]>([]);
  const [busy, setBusy] = useState(false);
  const { reqs, bugs } = useAddressable();
  useEffect(() => { api.users().then(setUsers).catch(() => setUsers([])); }, []);
  const own = bump === "other" ? parseLabel(typed) : null;
  const n = bump === "other" ? own ?? bumped(versions, "minor") : bumped(versions, bump);
  const label = bump === "other" ? (own ? typed.trim() : "…") : `${n.major}.${n.minor}.${n.patch}`;
  const taken = versions.some((v) => v.label.split("+")[0] === label.split("+")[0]);
  const cur = versions.find((v) => v.current && v.state === "open");
  const toggle = (a: string) => setAddr((l) => (l.includes(a) ? l.filter((x) => x !== a) : [...l, a]));
  const create = async () => {
    setBusy(true);
    try {
      const r = await api.newRelease({ ...n, name: name.trim() || undefined, addresses: addr, promotion: { passing_runs: runs, approver: approver || undefined } });
      toast("success", `Opened release ${r.label}${cur ? `. ${cur.label} is frozen; its unfinished work moved into ${r.label}` : ""}`);
      onCreated(r);
    } catch (e) {
      toast("error", e instanceof Error ? e.message : String(e));
    } finally { setBusy(false); }
  };
  return (
    <Modal onClose={onClose} width={720} testid="release-create" title={<LbTitle icon="release" type="New release" name={<span className="mono" data-testid="release-create-label">{label}</span>} />}
      foot={<><span className="faint" style={{ flex: 1 }}>Opening it freezes {cur ? cur.label : "the open release"} and moves its unfinished work into {label}.</span>
        <button type="button" className="btn" onClick={onClose}>Cancel</button>
        <button type="button" className="btn primary" disabled={busy || taken || (bump === "other" && !own)} data-testid="release-create-go" onClick={create}>Open {label}</button></>}>
      <div className="release-steps">
        <section>
          <div className="cfg-section-title">1 · What kind of release</div>
          <div className="row" style={{ gap: 8 }}>
            {(["major", "minor", "patch"] as Bump[]).map((k) => {
              const x = bumped(versions, k);
              return (
                <label key={k} className={`choice ${bump === k ? "on" : ""}`} data-testid={`release-bump-${k}`}>
                  <input type="radio" name="kh-release-bump" checked={bump === k} onChange={() => setBump(k)} />
                  <span><b>{k[0].toUpperCase() + k.slice(1)}</b> <span className="mono">{x.major}.{x.minor}.{x.patch}</span><br />
                    <span className="faint">{k === "major" ? "changes that break what came before" : k === "minor" ? "new features that keep what came before" : "fixes only"}</span></span>
                </label>
              );
            })}
          </div>
          <label className="check-row" style={{ marginTop: 8 }}><input type="radio" name="kh-release-bump" checked={bump === "other"} onChange={() => setBump("other")} data-testid="release-bump-other" />
            <span>Another number, such as a pre-release</span></label>
          {bump === "other" && (
            <div className="row" style={{ marginTop: 6 }}>
              <input className={`input mono ${typed && (!own || taken) ? "invalid" : ""}`} style={{ width: 240 }} autoFocus placeholder="1.2.3 or 1.2.3-beta.1" value={typed} onChange={(e) => setTyped(e.target.value)} data-testid="release-create-other" name="kh-release-other" autoComplete="off" />
              {typed && (!own || taken) && <span className="field-error" data-testid="release-other-error">{taken ? "already used" : "major.minor.patch, then optionally -beta.1 and +build"}</span>}
            </div>
          )}
        </section>
        <section>
          <div className="cfg-section-title">2 · Name <span className="faint">(optional)</span></div>
          <input className="input" style={{ width: "100%" }} placeholder="such as Winter login" value={name} onChange={(e) => setName(e.target.value)} data-testid="release-create-name" name="kh-release-name" autoComplete="off" />
        </section>
        <section>
          <div className="cfg-section-title">3 · What it is to address <span className="faint">({addr.length} chosen)</span></div>
          <p className="faint" style={{ margin: "0 0 6px" }}>The requirements and bugs (failing tests) that must be done for this to become the release. Add new requirements on the Requirements tab first.</p>
          <div className="addr-list" data-testid="release-addresses">
            {reqs.map((r) => (
              <label key={r._id} className="check-row"><input type="checkbox" checked={addr.includes(r._id)} onChange={() => toggle(r._id)} data-testid={`release-addr-${r._key}`} /> <span>{r.title}</span></label>
            ))}
            {bugs.map((t) => (
              <label key={t} className="check-row"><input type="checkbox" checked={addr.includes(t)} onChange={() => toggle(t)} data-testid={`release-addr-${t.split("/").pop()}`} /> <span>failing test <span className="mono">{t.split("/").pop()}</span></span></label>
            ))}
            {!reqs.length && !bugs.length && <span className="faint">No requirements or failing tests yet.</span>}
          </div>
        </section>
        <section>
          <div className="cfg-section-title">4 · When it is released</div>
          <div className="row" style={{ gap: 8, flexWrap: "wrap" }}>
            <span>After</span>
            <input className="input" type="number" min={1} max={50} style={{ width: 70 }} value={runs} onChange={(e) => setRuns(Math.max(1, Math.min(50, Number(e.target.value) || 1)))} data-testid="release-create-runs" name="kh-release-runs" />
            <span>runs in a row with every test passing it becomes a <b>release candidate</b>; then</span>
            <select className="input" value={approver} onChange={(e) => setApprover(e.target.value)} data-testid="release-create-approver" name="kh-release-approver">
              <option value="">any project admin</option>
              {users.map((u) => <option key={u.key} value={u.key}>{u.display_name}</option>)}
            </select>
            <span>approves it and it is <b>released</b>.</span>
          </div>
        </section>
        <div className="release-flow" data-testid="release-flow">
          <Pill tone="risk">open</Pill><span>→ {runs} passing run{runs === 1 ? "" : "s"} →</span><Pill tone="accent">candidate</Pill><span>→ approval →</span><Pill tone="pass">released</Pill>
        </div>
      </div>
    </Modal>
  );
}

function ReleaseLightbox({ id, me, versions, envs, onClose, onChanged, onOpenDocPage }: { onOpenDocPage?: OpenPage; id: string; me: Json | null; versions: Release[]; envs: Json[]; onClose: () => void; onChanged: () => void }) {
  const toast = useToast();
  const [d, setD] = useState<Detail | null>(null);
  const { reqs } = useAddressable();
  const [busy, setBusy] = useState(false);
  const load = () => api.release(id).then((r) => setD(r as Detail)).catch((e) => toast("error", String(e)));
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => { load(); }, [id]);
  const [docs, setDocs] = useState(false);
  const stage: Stage = d?.stage ?? (d ? listStage(d) : "open");
  const approver = d?.promotion?.approver;
  const mine = !approver || approver === me?._key || approver === me?.key;
  return (
    <Modal onClose={onClose} width={680} testid="release-lightbox"
      title={<LbTitle icon="release" type="Release" name={<span className="mono">{d?.label ?? "…"}</span>} sub={d?.name}
        pills={d && <><Pill tone={STAGE_TONE[stage]} tip={STAGE_TIP[stage]} testid="release-stage">{stage}</Pill>{d.current && <Pill tone="ghost">current</Pill>}</>} />}
      foot={d && stage === "candidate" ? <><span className="faint" style={{ flex: 1 }}>{approver ? `${approver} approves this release` : "Any project admin approves this release"}. Approving freezes it.</span>
        <button type="button" className="btn primary" disabled={busy || !mine} data-testid="release-approve" title={mine ? "Approve it as released" : `Only ${approver} can approve it`}
          onClick={async () => { setBusy(true); try { await api.approveRelease(id); toast("success", `Released ${d.label}`); onChanged(); await load(); } catch (e) { toast("error", e instanceof Error ? e.message : String(e)); } finally { setBusy(false); } }}>Approve as released</button></> : undefined}>
      {!d ? <p className="faint">Loading…</p> : (
        <div className="release-detail">
          <dl className="env-fields">
            <dt>Runs in</dt><dd data-testid="release-runs-in">{d.running_in?.length ? d.running_in.join(", ") : "no environment yet"}</dd>
            <dt>Promotion</dt><dd data-testid="release-progress">{stage === "open" ? `${d.passing_runs ?? 0} of ${d.passing_runs_needed ?? 3} passing runs in a row, then ${approver ?? "a project admin"} approves it` : stage === "candidate" ? `rule met (${d.passing_runs} passing runs in a row): waiting for ${approver ?? "a project admin"}` : stage === "released" ? `approved by ${d.approved_by?.split("/").pop()}` : "frozen: it never changes again"}</dd>
            <dt>Tests</dt><dd>{d.tests ?? 0} · {d.tests_passed ? "all passing" : `${d.tests_not_passed?.length ?? 0} not passing`}</dd>
            <dt>Opened</dt><dd><When at={d.created_at} /></dd>
            {d.frozen_at && <><dt>Frozen</dt><dd><When at={d.frozen_at} /></dd></>}
            <dt>Root hash</dt><dd className="mono faint" title={d.root_hash} data-testid="release-root-hash">{d.root_hash?.slice(0, 16)}…</dd>
          </dl>
          <div className="cfg-section-title" style={{ marginTop: 12 }}>To address</div>
          {d.addresses?.length ? (
            <ul className="addr-done" data-testid="release-addresses-list">
              {d.addresses.map((a) => {
                const failing = d.tests_not_passed?.includes(a);
                return <li key={a}><Pill tone={a.startsWith("requirements/") ? "neutral" : failing ? "fail" : "pass"}>{a.startsWith("requirements/") ? "requirement" : failing ? "still failing" : "fixed"}</Pill> {addrText(a, reqs)}</li>;
              })}
            </ul>
          ) : <p className="faint">Nothing chosen: it is released on its promotion rule alone.</p>}
          {d.state === "open" && <PromotionEdit d={d} onSaved={load} />}
          <ReleaseActions v={d} versions={versions} envs={envs} onChanged={() => { onChanged(); load(); }} />
          <details className="release-doc" onToggle={(e) => setDocs(e.currentTarget.open)}>
            <summary data-testid="release-doc">Document</summary>
            {docs && <DocBody key={id} node={id} heading onOpenPage={onOpenDocPage} />}
          </details>
        </div>
      )}
    </Modal>
  );
}

/** Change the promotion rule of an open release. */
function PromotionEdit({ d, onSaved }: { d: Detail; onSaved: () => void }) {
  const toast = useToast();
  const [runs, setRuns] = useState(d.promotion?.passing_runs ?? 3);
  return (
    <div className="row" style={{ gap: 8, marginTop: 12 }}>
      <span className="faint">Passing runs needed</span>
      <input className="input" type="number" min={1} max={50} style={{ width: 70 }} value={runs} onChange={(e) => setRuns(Math.max(1, Math.min(50, Number(e.target.value) || 1)))} data-testid="release-runs-edit" name="kh-release-runs-edit" />
      <button type="button" className="btn sm" data-testid="release-runs-save" onClick={async () => {
        try { await api.patchRelease(d._id, { promotion: { passing_runs: runs, approver: d.promotion?.approver } }); toast("success", "Promotion rule saved"); onSaved(); } catch (e) { toast("error", e instanceof Error ? e.message : String(e)); }
      }}>Save</button>
    </div>
  );
}
