import { useEffect, useState } from "react";
import { api, localKey, type Json } from "../lib/api";
import { relTime } from "../lib/health";
import { CONFIGURATION_LABEL } from "../lib/labels";
import { PROJECT_SETTINGS } from "../lib/settingsMeta";
import { Help, Hint } from "./Help";
import { Bot, Rocket, TerminalIcon } from "./icons";

/** When this hub's worker last asked for work (D-193), and, while no new work is claimed, why:
 *  paused by the setting, or stopped at the budget. */
function ClaimingBadge() {
  const [st, setSt] = useState<Json>(null);
  useEffect(() => {
    let live = true;
    const look = () => api.opsStatus().then((v) => { if (live) setSt(v); }).catch(() => {});
    // the first look waits for a tick: opening a page asks for nothing it does not show (C6.4)
    const t = setInterval(look, 2000);
    return () => { live = false; clearInterval(t); };
  }, []);
  const paused = st?.paused?.app || st?.project?.paused;
  const stopped = st?.project?.claiming === "stopped";
  const checked = st?.worker_checked_at as string | undefined;
  return (<>
    {checked && <Hint tip="The last time this hub's worker asked whether there are tests to run. It asks every few seconds, except while it is running some. Only a check that finds work is written to the audit log.">
      <span className="faint" style={{ fontSize: 11.5 }} data-testid="worker-checked">Worker checked {relTime(checked)}</span></Hint>}
    {(paused || stopped) && <span className="badge risk" data-testid="work-paused" title={st?.project?.why ?? "No new work is claimed until the setting Pause all work is cleared"}>
      {paused ? "Work paused" : "No new work: budget reached"}
    </span>}
  </>);
}

/** The agent backend new work in this project runs on, as the engine decides it: the
 *  project's layered `agent_backend` setting when one is set at any layer, otherwise the
 *  hub-wide default. It is shown here and changed in one place only, the project node of the
 *  second graph (the one named by CONFIGURATION_LABEL), so the two can never disagree (C1.3). */
export function effectiveBackend(resolved: Json, hubDefault: string | undefined): { value: string; source: string } {
  const r = resolved?.agent_backend;
  if (r && r.source && r.source !== "default" && typeof r.value === "string") return { value: r.value, source: String(r.source) };
  return { value: hubDefault ?? r?.value ?? "claude_code", source: "the installation's default" };
}

/** The same names the second graph uses for the backends. */
export const backendLabel = (value: string) =>
  PROJECT_SETTINGS.find((d) => d.key === "agent_backend")?.options?.find((o) => o.value === value)?.label ?? value;

/** The project's layered settings. Asked for only once the rest of the application's data has
 *  arrived (`ready`), so the project page still shows its text after three calls (DOC-2). */
function useProjectSettings(project: string | null, ready: boolean): Json {
  const [resolved, setResolved] = useState<Json>(null);
  useEffect(() => {
    setResolved(null);
    if (!project || !ready) return;
    let live = true;
    const look = () => api.scopeSettings(`project:${project}`).then((v) => { if (live) setResolved(v?.resolved ?? null); }).catch(() => {});
    look();
    const t = setInterval(look, 3000);
    return () => { live = false; clearInterval(t); };
  }, [project, ready]);
  return resolved;
}

export function StatusBar({ environment, setEnvironment, environments, settings, project, admin, onSetToken, onConfigure, onReleases, onTerminal, terminalOpen, health }: {
  environment: string; setEnvironment: (e: string) => void; environments: Json[]; settings: Json; project: string | null; admin: boolean;
  onSetToken: (name: string) => void; onConfigure: () => void; onReleases: () => void; onTerminal: () => void; terminalOpen: boolean; health: Json;
}) {
  const ag = settings?.agents ?? {};
  const vars: string[] = ag.available_token_vars ?? [];
  const resolved = useProjectSettings(project, !!settings);
  const backend = effectiveBackend(resolved, ag.backend);
  const model = resolved?.agent_model?.value ?? ag.model;
  // On All projects nothing that belongs to one project is shown (UI improvements 4.1)
  const inProject = !!project;
  return (
    <footer className="statusbar" data-testid="status-bar">
      {inProject && <>
      <div className="status-item">
        <Hint tip="Which environment the code lightboxes run against: where releases start, it is the open release as it is now; the others show the release deployed there, so Run now uses that release's code. Promoting a release is done on the release itself."><span className="faint">Environment</span></Hint>
        <select className="select" value={environment} onChange={(e) => setEnvironment(e.target.value)} data-testid="env-select">
          {(environments.length ? environments.filter((e) => !e.group) : [{ name: environment, entry: true }]).map((e: Json) => (
            <option key={e.name} value={e.name}>
              {e.name}{e.entry ? " · working state" : e.running?.length ? ` · ${e.running.map((d: Json) => d.release_label ?? localKey(d.release)).join(", ")}` : " · nothing deployed"}
            </option>
          ))}
        </select>
      </div>
      <div className="status-item" data-testid="backend-status">
        <Bot size={13} />
        <span className="faint">Agent backend</span>
        <button className="btn sm ghost-btn" onClick={onConfigure} data-testid="backend-effective" data-backend={backend.value}
          title={`Change it on the project node of the ${CONFIGURATION_LABEL} graph`}>{backendLabel(backend.value)}</button>
        <Help testid="help-backend-status">
          <span className="help-p">How this project's agents reach a model right now: {backendLabel(backend.value)}, from {backend.source}.</span>
          <span className="help-p">Claude Code runs the official claude CLI. API calls the Anthropic Messages API with an API key from Credentials. Recorded calls no model at all: agents replay saved answers (the demo and the automated tests use it), so no real work is done.</span>
          <span className="help-p">This only shows the value. Change it in {CONFIGURATION_LABEL}, on the project node, under Agent backend; that setting is the one the agents follow.</span>
        </Help>
      </div>
      {admin && backend.value === "claude_code" && (
        <div className="status-item" title="Long-lived Claude Code token for headless agents, for the whole installation — Kodehub stores only the variable name. Only the system admin can change it.">
          <span className="faint">Agent login</span>
          <select className="select" value={ag.token_env ?? ""} onChange={(e) => onSetToken(e.target.value)} data-testid="token-select">
            <option value="">claude login (default)</option>
            {vars.map((v) => <option key={v} value={v}>{v}</option>)}
          </select>
        </div>
      )}
      <span className="faint mono" style={{ fontSize: 11 }} data-testid="model-effective">{model}</span>
      <ClaimingBadge />
      </>}
      <span className="spacer" />
      <span className="faint" style={{ fontSize: 11.5 }}>ArangoDB {health?.db?.version ?? "…"} · {health?.db?.database}</span>
      {inProject && <button className="btn sm" onClick={onReleases} data-testid="open-releases"><Rocket size={12} /> Releases</button>}
      <button className={`btn sm ${terminalOpen ? "primary" : ""}`} onClick={onTerminal} data-testid="toggle-terminal" title="Terminal (⌃`)"><TerminalIcon size={12} /> Terminal</button>
    </footer>
  );
}
