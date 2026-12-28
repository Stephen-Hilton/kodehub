// One agent type's settings, and the settings of all agents together (UI review 11.5, 11.6,
// 13.1–13.3). Defined once: the configuration graph's agent nodes and the Work queue's agent
// team open the same lightbox body.
import { PromptEditor } from "./PromptEditor";
import { sourceText } from "../lib/configGraph";
import { useCallback, useEffect, useState } from "react";
import { api, type AgentLayer, type Json } from "../lib/api";
import { capError, hubRoleOf, hubRunsAgent, withCap, withCompute, withHubRole, COMPUTE_LEVELS } from "../lib/settingsMeta";
import { useToast } from "./Toasts";
import { CONFIGURATION_LABEL } from "../lib/labels";
import { Help, Hint, LbTitle, Modal, Pill } from "./ui";

/** The agent type each role of the agent team runs as (11.5). */
export const ROLE_TYPE: Record<string, string> = {
  coder: "coding", reviewer: "review", tester: "test_author", orchestrator: "planning", documentation: "documentation",
};

/** What `auto` compute gives a type (D-174): agents that build and run code get medium. */
export const autoCompute = (type: string) => (["coding", "test_author", "import"].includes(type) ? "medium" : "small");

const BACKENDS = [
  { value: "claude_code", label: "Claude Code (subscription or API key)" },
  { value: "api", label: "Anthropic API (API key)" },
  { value: "recorded", label: "Recorded answers (demo, tests)" },
];
const backendName = (b?: string) => BACKENDS.find((x) => x.value === b)?.label.replace(/ \(.*/, "") ?? b ?? "";

/** A project's settings and agent types, with the calls that change them. */
export function useAgentSettings(project: string, me: Json, shared?: string) {
  const toast = useToast();
  // `shared`: the settings an owner's projects inherit, instead of one project's (D-187)
  const scope = shared ?? `project:${project}`;
  const [s, setS] = useState<Json>(null);
  const [agents, setAgents] = useState<Json[]>([]);
  const [catalogue, setCatalogue] = useState<{ name: string; description: string }[]>([]);
  const [logins, setLogins] = useState<Json[]>([]);
  const loadSettings = useCallback(() => api.scopeSettings(scope).then(setS).catch(() => {}), [scope]);
  const loadAgents = useCallback(() => api.agentTypes().then((r) => { setAgents(r.agents); setCatalogue(r.permissions); }).catch(() => {}), []);
  const loadLogins = useCallback(() => {
    const user = me?.user?.key;
    if (scope === "app") return;
    Promise.all([api.credentials(scope).catch(() => []), user && !scope.startsWith("org:") && scope !== `user:${user}` ? api.credentials(`user:${user}`).catch(() => []) : Promise.resolve([])])
      .then(([a, b]) => setLogins([...a, ...b].filter((c: Json) => c.provider === "anthropic")));
  }, [scope, me]);
  useEffect(() => { loadSettings(); loadLogins(); if (!shared) loadAgents(); }, [loadSettings, loadAgents, loadLogins, shared]);
  const set = (key: string, value: Json) =>
    api.setSetting(scope, key, value).then((v) => { setS(v); toast("success", "Saved"); }).catch((e) => toast("error", e.message));
  const clear = (key: string) => api.clearSetting(scope, key).then(setS).catch((e) => toast("error", e.message));
  return { scope, shared: !!shared, s, setS, set, clear, agents, catalogue, logins, loadAgents, loadSettings, loadLogins, editable: !!s?.can_edit };
}
export type AgentSettings = ReturnType<typeof useAgentSettings>;

/** One agent type: what it is, how many run and on how much, what it runs on, its prompt and
 *  its permissions. */
export function AgentBody({ a, st }: { a: Json; st: AgentSettings }) {
  const toast = useToast();
  const { s, set, clear, editable, catalogue, logins } = st;
  const caps: Record<string, number> = s?.resolved?.agent_caps?.value ?? {};
  const cap = caps[a.name];
  const computeAll: Record<string, Json> = s?.resolved?.agent_compute?.value ?? {};
  const compute = computeAll[a.name];
  const [draft, setDraft] = useState<{ prompt: string; permissions: string[] }>({ prompt: a.prompt ?? "", permissions: [...(a.permissions ?? [])] });
  const [capDraft, setCapDraft] = useState(String(cap ?? 1));
  const [model, setModel] = useState<string>("");
  const [layer, setLayer] = useState<AgentLayer | null>(null);
  const loadLayer = () => a.builtin ? api.agentLayer(st.scope, a.name).then(setLayer).catch((e) => toast("error", e.message)) : Promise.resolve();
  useEffect(() => { loadLayer(); }, [st.scope, a.name]); // eslint-disable-line react-hooks/exhaustive-deps
  // what this scope sets itself, and what it gets from above when it sets nothing
  const own = (k: "model" | "backend" | "credential"): string => (a.builtin ? (layer?.runs_on[k]?.source === st.scope ? layer.runs_on[k]!.value : "") : a[k] ?? "");
  const given = (k: "model" | "backend" | "credential") => { const r = layer?.runs_on[k]; return r && r.source !== st.scope ? r : null; };
  const from = (k: "model" | "backend" | "credential", show: (v: string) => string, otherwise: string) => { const r = given(k); return r ? `Inherited · ${show(r.value)} (${sourceText(r.source)})` : otherwise; };
  const savedJson = JSON.stringify({ prompt: a.prompt ?? "", permissions: a.permissions ?? [] });
  useEffect(() => { setDraft(JSON.parse(savedJson)); }, [savedJson]);
  useEffect(() => { setCapDraft(String(cap ?? 1)); }, [cap]);
  useEffect(() => { setModel(own("model")); }, [own("model")]); // eslint-disable-line react-hooks/exhaustive-deps
  const err = capError(capDraft);
  const name = String(a.name).replace(/^custom:/, "");
  const defBackend = s?.resolved?.agent_backend?.value;
  const defModel = s?.resolved?.agent_model?.value;
  const patch = (p: Json, what: string) => (a.builtin ? api.putAgentLayer(st.scope, a.name, p).then(setLayer) : api.putAgentType(a.name, p)).then(() => { toast("success", `${what} saved`); if (st.shared) st.loadSettings(); else st.loadAgents(); }).catch((e) => toast("error", e.message));
  const computeValue = typeof compute === "string" ? compute : compute ? "__exact" : "";
  return (
    <div className="agent-body" data-testid={`agent-type-${a.name}`}>
      <LbTitle icon="agent" type="Agent type" name={name} testid="agent-title"
        pills={<>{a.builtin ? <Pill tip="A built-in agent type: its role prompt comes with Kodehub; you can add to it.">built-in</Pill> : <Pill tone="accent" tip="An agent type this project added.">custom</Pill>}
          <Pill tip="How many of this type may work at the same time." testid="agent-cap-pill">{cap ?? 1} at once</Pill></>}
        sub={a.description} />

      <div className="cfg-section-title">How many, and how big</div>
      <div className="cfg-pair" data-testid="agent-cap">
        <div className="cfg-field">
          <label className="cfg-label">At most this many at once <Help testid="help-agent-cap">
            <span className="help-p">How many agents of this type may work on this project at the same time. Work beyond the cap waits in the queue. Raise it to finish more in parallel (more spend at once); 0 stops this type.</span>
            <span className="help-p">The cap on all agents together (All agents, on the Work queue) also applies. Near a budget the orchestration agent lowers caps and puts them back when there is room; a person's limit always wins.</span>
          </Help></label>
          <div className="row">
            <input className={`input ${err ? "invalid" : ""}`} inputMode="numeric" style={{ width: 64 }} value={capDraft} disabled={!editable}
              onChange={(e) => setCapDraft(e.target.value)} data-testid="agent-cap-input" name="kh-agent-cap" autoComplete="off" />
            <button className="btn sm" disabled={!editable || !!err || Number(capDraft) === cap} onClick={() => set("agent_caps", withCap(caps, a.name, Number(capDraft)))} data-testid="agent-cap-save">Save</button>
            {cap !== undefined && <Hint tip="Take the cap off this type: it runs one at a time."><button className="btn sm ghost-btn" disabled={!editable} onClick={() => set("agent_caps", withCap(caps, a.name, null))} data-testid="agent-cap-remove">Reset</button></Hint>}
          </div>
          <div className="faint small" data-testid="agent-cap-state">{cap === undefined ? "No cap set: one at a time" : `Cap: ${cap} at once`}</div>
          {err && <div className="field-error" data-testid="agent-cap-error">{err}</div>}
        </div>
        <div className="cfg-field" data-testid="agent-compute">
          <label className="cfg-label">Compute, each <Help testid="help-agent-compute">
            <span className="help-p">Processor and memory each agent of this type gets when this installation runs it in a container. Together with the number at once, it is what this type can take from the cluster.</span>
            <span className="help-p">Automatic (the default) sizes it from what the type does: agents that build and run code (coding, test author, import) get Medium, the others Small. Choose a size to override it.</span>
          </Help></label>
          <select className="input" disabled={!editable} value={computeValue} data-testid="agent-compute-select" name="kh-agent-compute" autoComplete="off"
            onChange={(e) => {
              if (e.target.value === "__exact") return;
              const all = withCompute(computeAll, a.name, e.target.value || null);
              return Object.keys(all).length ? set("agent_compute", all) : clear("agent_compute");
            }}>
            <option value="">Automatic · now {autoCompute(a.name)}</option>
            {COMPUTE_LEVELS.map((l) => <option key={l.value} value={l.value}>{l.label} · {l.cpu} cpu · {l.memory}</option>)}
            {compute && typeof compute !== "string" && <option value="__exact">Exact · {String(compute.cpu)} cpu · {String(compute.memory)}</option>}
          </select>
        </div>
      </div>

      <div className="cfg-section-title">What it runs on</div>
      <div className="cfg-pair">
        <div className="cfg-field">
          <label className="cfg-label">Backend <Help testid="help-agent-backend"><span className="help-p">The program that runs this agent: Claude Code (a subscription or an API key), the Anthropic API (an API key), or recorded answers for demos and tests. Agent default: what All agents says ({backendName(defBackend)}).</span></Help></label>
          <select className="input" disabled={!editable} value={own("backend")} data-testid="agent-backend" name="kh-agent-backend" autoComplete="off"
            onChange={(e) => patch({ backend: e.target.value || null }, "Backend")}>
            <option value="">{from("backend", backendName, `Agent default · ${backendName(defBackend)}`)}</option>
            {BACKENDS.map((b) => <option key={b.value} value={b.value}>{b.label}</option>)}
          </select>
        </div>
        <div className="cfg-field">
          <label className="cfg-label">Login <Help testid="help-agent-login"><span className="help-p">Which stored model credential this type uses, by its name. Name credentials when you store them ({CONFIGURATION_LABEL}, Credentials), for example one subscription per client. Agent default: the unnamed one, else the newest.</span></Help></label>
          <select className="input" disabled={!editable} value={own("credential")} data-testid="agent-login" name="kh-agent-login" autoComplete="off"
            onChange={(e) => patch({ credential: e.target.value || null }, "Login")}>
            <option value="">{from("credential", String, "Agent default")}</option>
            {logins.filter((c) => c.label).map((c) => <option key={c.id} value={c.label}>{c.label} · {c.kind === "subscription_token" ? "subscription" : "API key"}</option>)}
            {own("credential") && !logins.some((c) => c.label === own("credential")) && <option value={own("credential")}>{own("credential")} (not stored here)</option>}
          </select>
        </div>
      </div>
      <div className="cfg-field" data-testid="agent-model">
        <label className="cfg-label">Model <Help testid="help-agent-model"><span className="help-p">The model this type runs on, such as claude-sonnet-5-5. Empty: the agent default ({String(defModel ?? "the built-in choice")}).</span></Help></label>
        <div className="row">
          <input className="input mono" style={{ flex: 1 }} value={model} placeholder={from("model", String, `Agent default · ${defModel ?? ""}`)} disabled={!editable}
            onChange={(e) => setModel(e.target.value)} name="kh-agent-model" autoComplete="off" data-testid="agent-model-input" />
          <button className="btn sm" disabled={!editable || model === own("model")} onClick={() => patch({ model: model.trim() || null }, "Model")} data-testid="agent-model-save">Save</button>
        </div>
      </div>
      {hubRoleOf(a.name) && (
        <div className="cfg-field" data-testid="agent-runs">
          <label className="cfg-label">Who does this work <Help testid="help-agent-runs">
            <span className="help-p">This hub's own agents take queued work of this type within seconds and run it with the credentials stored here. Your own agents: the work waits for agents you start with the Kodehub CLI (kodehub agent start); the hub still reviews and tests what they hand in.</span>
            <span className="help-p">{hubRoleOf(a.name) === a.name ? "It changes this agent type only." : `This type goes with the ${hubRoleOf(a.name)} role: changing it here changes it for planning, the import agent and every custom type.`}</span>
          </Help></label>
          <select className="input" disabled={!editable} value={hubRunsAgent(s?.resolved?.hub_runs?.value, a.name) ? "hub" : "own"}
            onChange={(e) => set("hub_runs", withHubRole(s?.resolved?.hub_runs?.value, a.name, e.target.value === "hub"))} data-testid="agent-runs-select" name="kh-agent-runs" autoComplete="off">
            <option value="hub">This hub's own agents</option>
            <option value="own">My own agents, through the Kodehub CLI</option>
          </select>
        </div>
      )}

      {a.builtin ? layer && <PromptEditor layer={layer} editable={editable} onSave={(c) => patch({ prompt: c }, "Prompt")} /> : (
        <>
          <div className="cfg-section-title">Start-up prompt <Help testid="help-agent-prompt"><span className="help-p">The role of this agent type: every agent of it reads this before a task. A custom type belongs to this project, so there is no default to start from.</span></Help></div>
          <textarea className="textarea" value={draft.prompt} disabled={!editable} placeholder="The role of this agent type"
            onChange={(e) => setDraft({ ...draft, prompt: e.target.value })} name="kh-agent-prompt" autoComplete="off" data-testid="agent-prompt" />
        </>
      )}
      {!st.shared && <>
      <div className="cfg-section-title">Permissions <Help testid="help-agent-permissions"><span className="help-p">What this agent type may do in this project. Whatever is allowed, an agent never reviews its own work, and review and test writing stay with their own agents.</span></Help></div>
      <div className="perm-grid">
        {catalogue.map((p) => (
          <Hint key={p.name} tip={p.description} as="div">
            <label className="row" style={{ fontSize: 12, gap: 6 }}>
              <input type="checkbox" disabled={!editable} checked={draft.permissions.includes(p.name)}
                onChange={(e) => setDraft({ ...draft, permissions: e.target.checked ? [...draft.permissions, p.name] : draft.permissions.filter((x) => x !== p.name) })} />
              <span className="mono">{p.name}</span>
            </label>
          </Hint>
        ))}
      </div>
      {editable && (
        <div className="row" style={{ marginTop: 10 }}><span className="spacer" />
          <button className="btn sm primary" data-testid={`save-agent-${a.name}`} disabled={JSON.stringify(draft) === savedJson}
            onClick={() => api.putAgentType(a.name, a.builtin ? { permissions: draft.permissions } : draft).then(() => { toast("success", "Saved"); st.loadAgents(); }).catch((e) => toast("error", e.message))}>{a.builtin ? "Save permissions" : "Save prompt and permissions"}</button>
        </div>
      )}
      </>}
    </div>
  );
}

/** Every agent together (11.6): how many of each type, a cap on all of them at once, and the
 *  defaults a type uses when it has no setting of its own. */
export function AllAgentsBody({ st, shared }: { st: AgentSettings; shared?: boolean }) {
  const { s, set, clear, editable, agents } = st;
  const caps: Record<string, number> = s?.resolved?.agent_caps?.value ?? {};
  const hard = s?.resolved?.agent_caps_hard_limit?.value;
  const [draft, setDraft] = useState<Record<string, string>>({});
  const [hardDraft, setHardDraft] = useState<string>(hard == null ? "" : String(hard));
  const [model, setModel] = useState<string>(s?.resolved?.agent_model?.value ?? "");
  useEffect(() => { setDraft(Object.fromEntries(agents.map((a) => [a.name, String(caps[a.name] ?? 1)]))); }, [JSON.stringify(caps), agents.length]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { setHardDraft(hard == null ? "" : String(hard)); }, [hard]);
  useEffect(() => { setModel(s?.resolved?.agent_model?.value ?? ""); }, [s?.resolved?.agent_model?.value]);
  const bad = Object.values(draft).some((v) => capError(v)) || (hardDraft.trim() !== "" && !!capError(hardDraft));
  const changed = agents.some((a) => draft[a.name] !== String(caps[a.name] ?? 1));
  const total = agents.reduce((n, a) => n + Number(draft[a.name] ?? 0), 0);
  const defCompute = (s?.resolved?.agent_compute?.value ?? {}).default;
  return (
    <div className="agent-body" data-testid="all-agents">
      <LbTitle icon="agent" type="Agent team" name="All agents" pills={<Pill tip="The sum of every type's cap: the most that could run if nothing else limited it.">{total} by type</Pill>}
        sub={shared ? "What every project of this owner starts from. A project, or one of its agent types, that sets its own value keeps it." : "Settings for every agent of this project. A type's own setting wins over the default here; the cap on all agents applies on top of the caps per type."} />
      <div className="cfg-section-title">At most, at once</div>
      <div className="cap-table" data-testid="all-agents-caps">
        {agents.map((a) => (
          <label key={a.name} className="cap-row" data-testid={`all-cap-${a.name}`}>
            <span>{String(a.name).replace(/^custom:/, "")}</span>
            <input className={`input ${capError(draft[a.name] ?? "") ? "invalid" : ""}`} inputMode="numeric" style={{ width: 56 }} disabled={!editable}
              value={draft[a.name] ?? ""} onChange={(e) => setDraft({ ...draft, [a.name]: e.target.value })} name={`kh-cap-${a.name}`} autoComplete="off" />
          </label>
        ))}
      </div>
      <div className="cfg-field" data-testid="all-agents-hard">
        <label className="cfg-label">All agents together, at most <Help testid="help-hard-limit"><span className="help-p">A cap on how many agents of any type work on this project at the same time. With it, the caps per type can stay generous: for example 3 coders, 2 reviewers and 2 test authors, but never more than 5 agents at once. Empty: no cap on the total.</span></Help></label>
        <input className={`input ${hardDraft.trim() !== "" && capError(hardDraft) ? "invalid" : ""}`} inputMode="numeric" style={{ width: 80 }} disabled={!editable} placeholder="no cap"
          value={hardDraft} onChange={(e) => setHardDraft(e.target.value)} name="kh-hard-limit" autoComplete="off" data-testid="all-agents-hard-input" />
      </div>
      {editable && (
        <div className="row"><span className="spacer" />
          <button className="btn sm primary" disabled={bad || (!changed && hardDraft === (hard == null ? "" : String(hard)))} data-testid="all-agents-save"
            onClick={async () => {
              if (changed) await set("agent_caps", Object.fromEntries(agents.map((a) => [a.name, Number(draft[a.name])])));
              if (hardDraft !== (hard == null ? "" : String(hard))) await (hardDraft.trim() === "" ? clear("agent_caps_hard_limit") : set("agent_caps_hard_limit", Number(hardDraft)));
            }}>Save limits</button>
        </div>
      )}
      <div className="cfg-section-title">Agent defaults</div>
      <div className="cfg-pair">
        <div className="cfg-field">
          <label className="cfg-label">Backend <Help testid="help-default-backend"><span className="help-p">What runs an agent whose type does not choose its own.</span></Help></label>
          <select className="input" disabled={!editable} value={s?.resolved?.agent_backend?.value ?? "claude_code"} data-testid="default-backend" name="kh-default-backend" autoComplete="off"
            onChange={(e) => set("agent_backend", e.target.value)}>
            {BACKENDS.map((b) => <option key={b.value} value={b.value}>{b.label}</option>)}
          </select>
        </div>
        <div className="cfg-field">
          <label className="cfg-label">Compute, each <Help testid="help-default-compute"><span className="help-p">The size of an agent whose type does not choose its own. Automatic sizes it from what the type does.</span></Help></label>
          <select className="input" disabled={!editable} value={typeof defCompute === "string" ? defCompute : ""} data-testid="default-compute" name="kh-default-compute" autoComplete="off"
            onChange={(e) => {
              const all = withCompute(s?.resolved?.agent_compute?.value ?? {}, "default", e.target.value || null);
              return Object.keys(all).length ? set("agent_compute", all) : clear("agent_compute");
            }}>
            <option value="">Automatic</option>
            {COMPUTE_LEVELS.map((l) => <option key={l.value} value={l.value}>{l.label} · {l.cpu} cpu · {l.memory}</option>)}
          </select>
        </div>
      </div>
      <div className="cfg-field">
        <label className="cfg-label">Model <Help testid="help-default-model"><span className="help-p">The model of an agent whose type does not choose its own.</span></Help></label>
        <div className="row">
          <input className="input mono" style={{ flex: 1 }} value={model} disabled={!editable} onChange={(e) => setModel(e.target.value)} name="kh-default-model" autoComplete="off" data-testid="default-model" />
          <button className="btn sm" disabled={!editable || !model.trim() || model === (s?.resolved?.agent_model?.value ?? "")} onClick={() => set("agent_model", model.trim())} data-testid="default-model-save">Save</button>
        </div>
      </div>
      {!shared && <p className="faint small">These settings belong to this project. Another project that has an agent type of the same name has its own settings for it.</p>}
    </div>
  );
}

/** The agent lightbox opened from the Work queue's agent team (11.5, 11.6). */
export function AgentLightbox({ project, me, type, onClose }: { project: string; me: Json; type: string; onClose: () => void }) {
  const st = useAgentSettings(project, me);
  const a = st.agents.find((x) => x.name === type);
  return (
    <Modal title={null} onClose={onClose} width={620} testid="agent-lightbox">
      {type === "__all" ? <AllAgentsBody st={st} /> : a ? <AgentBody a={a} st={st} /> : <div className="empty">Loading…</div>}
    </Modal>
  );
}
