// One environment, or one group of them: its rules, how a release gets in, and the scripts that
// deploy (D-190). What runs there, and deploying, is on the Releases tab.
import { useEffect, useState } from "react";
import { api, session, type Json, type Release } from "../lib/api";
import { CHECKS, addEnv, depthOf, envKey, envName, envsOf, inherited, insideOf, membersOf, moveEnv, nameError, patchEnv, removeEnv, STEPS, treeOf, type Env, type Promotion, type Step } from "../lib/envs";
import { DeployerRow } from "./ConfigPanels";
import { Help } from "./Help";
import { useToast } from "./Toasts";

type Save = (next: Json[], what: string) => Promise<unknown>;

/** Every environment and group: add, order, take out. */
export function EnvironmentsBody({ envs, editable, own, onSave, onInherit, onOpen }: { envs: Json[]; editable: boolean; own: boolean; onSave: Save; onInherit: () => void; onOpen: (name: string) => void }) {
  const [name, setName] = useState("");
  const [group, setGroup] = useState(false);
  const [into, setInto] = useState("");
  const l = envsOf(envs);
  const n = name.trim();
  const bad = n ? nameError(l, n) : null;
  const remove = (e: Env) => {
    const inside = insideOf(l, e.name).length;
    const runs = envs.find((x) => x.name === e.name)?.running?.length ? " A release runs there now: taking it out of the list does not stop it." : "";
    if (window.confirm(`Take ${envName(e.name)} out${inside ? `, with the ${inside} in it` : ""}?${runs}`)) onSave(removeEnv(l, e.name), `${e.name} taken out`);
  };
  return (
    <div className="pop-body" data-testid="environments-body">
      <p className="faint" style={{ marginTop: 0 }}>Where releases are deployed. Name them as you like, and have as few as one. Put several in a group to give them one order, one rule for success and shared scripts.</p>
      {treeOf(l).map((e) => {
        const near = membersOf(l, e.in), i = near.indexOf(e);
        return (
          <div key={e.name} className="row" style={{ paddingLeft: depthOf(l, e) * 20 }} data-testid={`env-row-${e.name}`}>
            <button type="button" className="link-btn" onClick={() => onOpen(e.name)}><b>{envName(e.name)}</b></button>
            {e.group && <span className="chip">group</span>}
            {e.from.length > 0 && <span className="faint">from {e.from.map((p) => envName(p.from)).join(", ")}</span>}
            {(e.requires_human_approval || e.from.some((p) => p.requires_human_approval)) && <span className="chip">needs sign-off</span>}
            <span className="spacer" />
            {editable && <>
              <button className="btn sm ghost-btn" disabled={i === 0} onClick={() => onSave(moveEnv(l, e.name, -1), "Saved")} aria-label={`Move ${e.name} earlier`} data-testid={`env-up-${e.name}`}>↑</button>
              <button className="btn sm ghost-btn" disabled={i === near.length - 1} onClick={() => onSave(moveEnv(l, e.name, 1), "Saved")} aria-label={`Move ${e.name} later`} data-testid={`env-down-${e.name}`}>↓</button>
              <button className="btn sm ghost-btn" disabled={!removeEnv(l, e.name).some((x) => !x.group)} onClick={() => remove(e)} data-testid={`env-remove-${e.name}`}>Remove</button>
            </>}
          </div>
        );
      })}
      {editable && (
        <form style={{ marginTop: 12 }} autoComplete="off" onSubmit={(e) => { e.preventDefault(); if (n && !bad) { onSave(addEnv(l, n, group, into || undefined), `${n} added`); setName(""); } }}>
          <div className="row">
            <input className="input" style={{ flex: 1 }} placeholder="a name, e.g. My laptop" value={name} onChange={(e) => setName(e.target.value)} name="kh-env-add" autoComplete="off" data-testid="env-add-name" />
            <select className="input" style={{ width: "auto" }} value={group ? "group" : "one"} onChange={(e) => setGroup(e.target.value === "group")} aria-label="What to add" name="kh-env-add-kind" autoComplete="off" data-testid="env-add-kind"><option value="one">Environment</option><option value="group">Group</option></select>
            {l.some((e) => e.group) && <select className="input" style={{ width: "auto" }} value={into} onChange={(e) => setInto(e.target.value)} aria-label="In which group" name="kh-env-add-into" autoComplete="off" data-testid="env-add-into"><option value="">in no group</option>{l.filter((e) => e.group).map((e) => <option key={e.name} value={e.name}>in {envName(e.name)}</option>)}</select>}
            <button className="btn sm primary" disabled={!n || !!bad} data-testid="env-add-last">Add</button>
          </div>
        </form>
      )}
      {bad && <div className="field-error">{bad}</div>}
      {own && editable && <button className="btn sm ghost-btn" style={{ marginTop: 8 }} onClick={onInherit} data-testid="env-inherit">Use the inherited list again</button>}
    </div>
  );
}

export function EnvPanel({ name, envs, versions, editable, shared, onSave, onChanged, onReleases }: {
  name: string; envs: Json[]; versions: Release[]; editable: boolean; shared: boolean; onSave: Save; onChanged?: () => void; onReleases?: () => void;
}) {
  const l = envsOf(envs);
  const e = l.find((x) => x.name === name);
  const live = envs.find((x) => x.name === name);
  const [max, setMax] = useState("");
  useEffect(() => { setMax(e?.max_releases ? String(e.max_releases) : ""); }, [name, e?.max_releases]);
  if (!e || !live) return <div className="pop-body faint">It was taken out.</div>;
  const set = (p: Partial<Env>, what = "Saved") => onSave(patchEnv(l, name, p), what);
  const badMax = max.trim() !== "" && !/^[1-9]\d*$/.test(max.trim());
  const running = (live.running ?? []).map((d: Json) => versions.find((x) => x._id === d.release)?.label).filter(Boolean);
  const to = l.filter((x) => x.from.some((p) => p.from === name));
  const names = (x: string[]) => x.map(envName).join(", ");
  const script = inherited(l, e, (x) => x.scripts?.deploy);
  return (
    <div className="pop-body" data-testid={`env-${name}`}>
      <dl className="env-fields" data-testid="env-fields">
        {e.in && <><dt>In</dt><dd>{envName(e.in)}</dd></>}
        <dt>Comes from</dt><dd>{e.from.length ? names(e.from.map((p) => p.from)) : e.in ? `${envName(e.in)}, when a release is deployed to it` : "nowhere: releases can start here"}</dd>
        <dt>Promotes to</dt><dd>{to.length ? names(to.map((x) => x.name)) : "nothing further"}</dd>
        {!shared && <><dt>Running now</dt><dd>{running.length ? running.join(", ") : "nothing yet"} · <button type="button" className="link-btn" onClick={onReleases} data-testid="env-to-releases">open Releases</button></dd></>}
      </dl>
      {e.group ? <GroupRules e={e} l={l} editable={editable} set={set} /> : (
        <>
          {!script && (live.deployers ?? []).map((d: Json) => <DeployerRow key={d._key} d={d} editable={editable} onChanged={() => onChanged?.()} />)}
          <div className="cfg-field">
            <label className="cfg-label">Releases at once, at most <Help testid="help-env-max"><span className="help-p">How many releases this environment may hold at the same time. Empty: no limit. A new release still replaces the one before it on the same target.</span></Help></label>
            <div className="row">
              <input className={`input ${badMax ? "invalid" : ""}`} style={{ width: 80 }} inputMode="numeric" placeholder="no limit" value={max} disabled={!editable} onChange={(x) => setMax(x.target.value)} name="kh-env-max" autoComplete="off" data-testid="env-max" />
              <button className="btn sm" disabled={!editable || badMax || max.trim() === (e.max_releases ? String(e.max_releases) : "")} data-testid="env-max-save" onClick={() => set({ max_releases: max.trim() ? Number(max) : undefined })}>Save</button>
            </div>
          </div>
        </>
      )}
      <Promotions e={e} l={l} editable={editable} set={set} />
      <Scripts key={name} e={e} l={l} live={live} editable={editable} shared={shared} set={set} onChanged={onChanged} />
      {editable && removeEnv(l, name).some((x) => !x.group) && (
        <div className="row" style={{ marginTop: 14 }}><span className="spacer" />
          <button type="button" className="btn sm ghost-btn" data-testid="env-remove" onClick={() => window.confirm(`Take ${envName(name)} out${e.group ? ", with everything in it" : ""}?${to.length ? ` ${names(to.map((x) => x.name))} is then promoted from ${e.from.length ? names(e.from.map((p) => p.from)) : "nowhere"}.` : ""}`) && onSave(removeEnv(l, name), `${name} taken out`)}>Take {envName(name)} out</button></div>
      )}
    </div>
  );
}

/** A group's order, how many get each release, and what must succeed. */
function GroupRules({ e, l, editable, set }: { e: Env; l: Env[]; editable: boolean; set: (p: Partial<Env>, what?: string) => void }) {
  const members = membersOf(l, e.name), inside = insideOf(l, e.name), count = inside.filter((x) => !x.group).length;
  const kind = Array.isArray(e.required) ? "names" : e.required ? "count" : "all";
  const chosen = Array.isArray(e.required) ? e.required : [];
  return (
    <>
      <div className="cfg-section-title">How a release goes out <Help testid="help-group"><span className="help-p">Deploying to this group deploys to what is in it. For blue/green: two environments, taking turns, one at a time. For a rollout in rings: groups in order, each with its environments.</span><span className="help-p">When an environment needs a sign-off, the rollout waits there. When what must succeed no longer can, it stops and the rest is left as it was. Kodehub does not move live traffic: your scripts do.</span></Help></div>
      {!members.length && <p className="faint">Nothing is in this group yet. Add environments to it from the Environments box.</p>}
      <div className="cfg-field"><label className="cfg-label">Order</label>
        <select className="input" value={e.sequence ?? "listed"} disabled={!editable} onChange={(x) => set({ sequence: x.target.value === "listed" ? undefined : x.target.value as Env["sequence"] })} name="kh-group-order" autoComplete="off" data-testid="group-order">
          <option value="listed">As listed, one after another: {members.map((m) => envName(m.name)).join(", ")}</option><option value="rotate">Taking turns: the one deployed to longest ago goes first</option><option value="together">All at the same time</option></select></div>
      <div className="cfg-field"><label className="cfg-label">Each release goes to</label>
        <select className="input" value={e.reach ?? ""} disabled={!editable || !members.length} onChange={(x) => set({ reach: x.target.value ? Number(x.target.value) : undefined, ...(x.target.value && kind === "names" ? { required: undefined } : {}) })} name="kh-group-reach" autoComplete="off" data-testid="group-reach">
          <option value="">everything in it</option>{members.slice(0, -1).map((_, i) => <option key={i} value={i + 1}>{i + 1} of the {members.length} in it</option>)}</select></div>
      <div className="cfg-field"><label className="cfg-label">It is a success when</label>
        <div className="row wrap">
          <select className="input" style={{ width: "auto" }} value={kind} disabled={!editable || !count} name="kh-group-required" autoComplete="off" data-testid="group-required"
            onChange={(x) => set({ required: x.target.value === "all" ? undefined : x.target.value === "count" ? 1 : inside.filter((m) => !m.group).slice(0, 1).map((m) => m.name) })}>
            <option value="all">everything it goes to succeeds</option><option value="count">enough environments succeed</option>{!e.reach && <option value="names">the ones I choose succeed</option>}</select>
          {kind === "count" && <><select className="input" style={{ width: "auto" }} aria-label="How many must succeed" value={String(e.required)} disabled={!editable} onChange={(x) => set({ required: Number(x.target.value) })} name="kh-group-count" autoComplete="off" data-testid="group-required-count">{Array.from({ length: count }, (_, i) => <option key={i} value={i + 1}>{i + 1}</option>)}</select><span className="faint">of {count}</span></>}
        </div>
        {kind === "names" && <div className="row wrap">{inside.map((m) => <label key={m.name} className="row" style={{ gap: 5 }}><input type="checkbox" checked={chosen.includes(m.name)} disabled={!editable || (chosen.length === 1 && chosen[0] === m.name)} name={`kh-required-${envKey(m.name)}`} data-testid={`group-required-${m.name}`}
          onChange={(x) => set({ required: x.target.checked ? [...chosen, m.name] : chosen.filter((c) => c !== m.name) })} />{envName(m.name)}</label>)}</div>}</div>
    </>
  );
}

/** The promotion edges into it, with their checks, and the sign-off. */
function Promotions({ e, l, editable, set }: { e: Env; l: Env[]; editable: boolean; set: (p: Partial<Env>, what?: string) => void }) {
  const free = membersOf(l, e.in).filter((x) => x.name !== e.name && !e.from.some((p) => p.from === x.name));
  const edit = (i: number, p: Partial<Promotion>) => set({ from: e.from.map((x, j) => (j === i ? { ...x, ...p } : x)) });
  return (
    <div data-testid="env-chain">
      <div className="cfg-section-title">Promotion <Help testid="help-env-chain"><span className="help-p">A release is promoted here once it runs where it comes from and passes these checks. With several, it must run in all of them. The checks also hold for a hotfix or a rollback, which may come from anywhere.</span></Help></div>
      {e.from.map((p, i) => (
        <div key={p.from} className="row wrap" data-testid={`promotion-${p.from}`}>
          <span>from <b>{envName(p.from)}</b> when it</span>
          {CHECKS.map((c) => <label key={c.id} className="row" style={{ gap: 5 }} title={c.what}><input type="checkbox" checked={p.checks.includes(c.id)} disabled={!editable} name={`kh-check-${c.id}`} data-testid={`check-${p.from}-${c.id}`}
            onChange={(x) => edit(i, { checks: CHECKS.map((k) => k.id).filter((k) => (k === c.id ? x.target.checked : p.checks.includes(k))) })} />{c.label}</label>)}
          <span className="spacer" />{editable && <button type="button" className="btn sm ghost-btn" onClick={() => set({ from: e.from.filter((_, j) => j !== i) })} data-testid={`promotion-remove-${p.from}`}>Remove</button>}
        </div>
      ))}
      {!e.from.length && <p className="faint small" style={{ margin: "2px 0 6px" }}>{e.in ? "It takes no promotion of its own: its group's rules decide." : "No promotion leads here, so any release can be deployed here directly."}</p>}
      {editable && free.length > 0 && <select className="input" style={{ width: "auto" }} value="" aria-label="Add a promotion" name="kh-promote-from" autoComplete="off" data-testid="promotion-add" onChange={(x) => x.target.value && set({ from: [...e.from, { from: x.target.value, checks: ["tests"] }] })}><option value="">Promote from…</option>{free.map((f) => <option key={f.name} value={f.name}>{envName(f.name)}</option>)}</select>}
      <label className="row" style={{ gap: 6, marginTop: 8 }}><input type="checkbox" checked={!!e.requires_human_approval} disabled={!editable} data-testid="env-signoff" name="kh-env-signoff"
        onChange={(x) => set({ requires_human_approval: x.target.checked || undefined }, x.target.checked ? "Sign-off needed" : "No sign-off")} />A person signs off each deployment</label>
    </div>
  );
}

/** The scripts that deploy: this one's own, or its group's; and what an agent has proposed. */
function Scripts({ e, l, live, editable, shared, set, onChanged }: { e: Env; l: Env[]; live: Json; editable: boolean; shared: boolean; set: (p: Partial<Env>, what?: string) => void; onChanged?: () => void }) {
  const [draft, setDraft] = useState<Partial<Record<Step, string>>>(e.scripts ?? {});
  const saved = JSON.stringify(e.scripts ?? {});
  useEffect(() => { setDraft(JSON.parse(saved)); }, [saved]);
  const [open, setOpen] = useState(false);
  const above = l.find((x) => x.name === e.in);
  const on = inherited(l, e, (x) => x.run_on);
  const upper = above && inherited(l, above, (x) => x.run_on);
  const where = { container: "in a throwaway container of Kodehub", own_machine: "on my own machine" };
  const clean = Object.fromEntries(Object.entries(draft).filter(([, v]) => v?.trim()));
  const proposed = Object.entries((live.proposed_scripts ?? {}) as Record<string, Json>).filter(([, v]) => v?.text);
  const any = STEPS.some((s) => inherited(l, e, (x) => x.scripts?.[s.id]));
  const discard = (step: string) => api.discardScript(e.name, step).then(() => onChanged?.()).catch(() => {});
  return (
    <div data-testid="env-scripts">
      <div className="cfg-section-title">Scripts <Help testid="help-scripts"><span className="help-p">Your own scripts deploy the release. Each starts in a folder with the release's files, and gets KODEHUB_ENVIRONMENT, KODEHUB_RELEASE, KODEHUB_PREVIOUS_RELEASE and KODEHUB_REASON (promote, hotfix or rollback); in a group also KODEHUB_GROUP, KODEHUB_PART and KODEHUB_PARTS. A script that ends with an error fails the deployment. A line such as "kodehub: traffic=20%" is kept with it.</span><span className="help-p">In Kodehub's container, a deploy key stored for this environment or its group is KODEHUB_DEPLOY_CREDENTIAL. Never write a password in a script. On your own machine, your own logins are used and nothing stored here is sent.</span></Help>
        <span className="spacer" /><button type="button" className="btn sm ghost-btn" onClick={() => setOpen(!open)} aria-expanded={open} data-testid="scripts-toggle">{open ? "Hide" : any ? "Show and edit" : "Write one"}</button></div>
      <p className="faint small" style={{ margin: "2px 0 6px" }}>{any ? `${STEPS.filter((s) => inherited(l, e, (x) => x.scripts?.[s.id])).map((s) => s.label).join(", ")} · run ${where[on?.value ?? "container"]}` : e.group ? "None. A script here is shared by everything in the group." : "None: Kodehub's own way of deploying is used."}</p>
      {proposed.map(([step, p]) => (
        <div key={step} className="warn" data-testid={`script-proposed-${step}`}>
          <div className="row"><b>An agent wrote a “{step}” script</b><span className="faint">{String(p.by ?? "").split("/").pop()}</span></div>
          <pre className="prompt-view">{p.text}</pre>
          {editable && <div className="row"><span className="faint">Read it first: it runs with your deploy key or your logins.</span><span className="spacer" />
            <button type="button" className="btn sm ghost-btn" onClick={() => discard(step)} data-testid={`script-discard-${step}`}>Discard</button>
            <button type="button" className="btn sm primary" onClick={() => { set({ scripts: { ...e.scripts, [step]: p.text } }, "The script is in use"); discard(step); }} data-testid={`script-use-${step}`}>Use it</button></div>}
        </div>
      ))}
      {open && (
        <>
          <select className="input" value={e.run_on ?? ""} disabled={!editable} onChange={(x) => set({ run_on: (x.target.value || undefined) as Env["run_on"] })} aria-label="Where scripts run" name="kh-run-on" autoComplete="off" data-testid="run-on">
            <option value="">{upper ? `As ${envName(upper.by)}: ${where[upper.value]}` : `Run them ${where.container} (default)`}</option>
            {upper && <option value="container">Run them {where.container}</option>}<option value="own_machine">Run them {where.own_machine}</option>
          </select>
          {STEPS.map((s) => {
            const from = above && inherited(l, above, (x) => x.scripts?.[s.id]);
            return (
              <label key={s.id} className="prompt-part"><span className="cfg-label">{s.label} <span className="faint">{from && !draft[s.id]?.trim() ? `from ${envName(from.by)}; write here to use another` : s.what}</span></span>
                <textarea className="textarea mono" rows={s.id === "deploy" ? 6 : 2} value={draft[s.id] ?? ""} placeholder={from?.value} disabled={!editable} spellCheck={false} onChange={(x) => setDraft({ ...draft, [s.id]: x.target.value })} name={`kh-script-${s.id}`} autoComplete="off" data-testid={`script-${s.id}`} /></label>
            );
          })}
          {editable && <div className="row"><span className="spacer" /><button type="button" className="btn sm primary" disabled={JSON.stringify(clean) === saved} onClick={() => set({ scripts: Object.keys(clean).length ? clean : undefined }, "Scripts saved")} data-testid="scripts-save">Save scripts</button></div>}
        </>
      )}
      {!shared && (on?.value ?? "container") === "container" && (any || open || live.deployers?.some((d: Json) => d.kind === "customer_target")) && <DeployKey e={e} editable={editable} onChanged={onChanged} />}
      {on?.value === "own_machine" && !e.group && !shared && <p className="small">On that machine: <code data-testid="deploy-here">kodehub deploy-here "{e.name}" --watch</code></p>}
    </div>
  );
}

/** The key deployments here use: stored encrypted on the project, never shown again. */
function DeployKey({ e, editable, onChanged }: { e: Env; editable: boolean; onChanged?: () => void }) {
  const toast = useToast();
  const scope = `project:${session.project()}`, provider = `deploy:${envKey(e.name)}-default`;
  const [stored, setStored] = useState<Json | null>(null);
  const [secret, setSecret] = useState("");
  const load = () => api.credentials(scope).then((all) => setStored(all.find((c) => c.provider === provider) ?? null)).catch(() => {});
  useEffect(() => { load(); }, [provider]); // eslint-disable-line react-hooks/exhaustive-deps
  const done = (what: string) => { setSecret(""); toast("success", what); load(); onChanged?.(); };
  const fail = (x: unknown) => toast("error", (x as Error).message);
  return (
    <form className="cfg-field" autoComplete="off" onSubmit={(x) => { x.preventDefault(); if (secret.trim()) api.putCredential({ scope, provider, kind: "deploy_key", secret: secret.trim() }).then(() => done("Stored encrypted")).catch(fail); }} data-testid="deploy-key">
      <label className="cfg-label">Deploy key <Help testid="help-deploy-key"><span className="help-p">What your target needs to let the scripts in: a token, a key, or a short piece of JSON with several. It is given to the deploy container only while it runs, as KODEHUB_DEPLOY_CREDENTIAL. {e.group ? "Everything in this group uses it, unless an environment has its own." : "Without one here, its group's is used."}</span></Help></label>
      <div className="row">
        {stored && <span className="faint" data-testid="deploy-key-stored">stored · …{stored.fingerprint}</span>}
        {editable && <><input className="input secret" style={{ flex: 1 }} type="text" name="kh-deploy-key" autoComplete="off" autoCorrect="off" autoCapitalize="off" spellCheck={false} data-1p-ignore="true" data-lpignore="true" data-form-type="other" placeholder={stored ? "Paste another to replace it" : "Paste the key"} value={secret} onChange={(x) => setSecret(x.target.value)} data-testid="deploy-key-secret" />
          <button className="btn sm" disabled={!secret.trim()} data-testid="deploy-key-store">Store</button>
          {stored && <button type="button" className="btn sm ghost-btn" onClick={() => api.deleteCredential(stored.id).then(() => done("Removed")).catch(fail)}>Remove</button>}</>}
      </div>
    </form>
  );
}
