// Work queue and agent activity (spec §8.4): what needs a human (approvals, external blockers),
// the queue, spend, and the agents' live activity and proposals.
import { useEffect, useState } from "react";
import { AgentsPanel } from "../components/AgentsPanel";
import { WorkRow } from "../components/NodeOverlays";
import { useToast } from "../components/Toasts";
import { api, localId, type Json, type Proposal } from "../lib/api";
import { Help } from "../components/Help";
import { When } from "../components/When";
import { AgentLightbox } from "../components/AgentSettings";
import { Hint, Pill } from "../components/ui";
import { CONFIGURATION_LABEL, WORK_LABEL } from "../lib/labels";

/** A subscription's usage window as the agent runtime reports it (11.4): `utilization` is a
 *  share used (0–1, or a percentage). */
export function limitText(l: Json): string | null {
  const kind = String(l?.rateLimitType ?? "");
  const name = kind === "five_hour" ? "5-hour" : kind === "seven_day" ? "7-day" : kind.startsWith("seven_day") ? `7-day ${kind.replace("seven_day_", "")}` : kind.replace(/_/g, " ");
  if (!name) return null;
  const u = typeof l.utilization === "number" ? (l.utilization <= 1 ? l.utilization * 100 : l.utilization) : null;
  if (u == null) return l.status && l.status !== "allowed" ? `${name} limit: ${String(l.status).replace(/_/g, " ")}` : `${name} limit: within`;
  return `${Math.round(u)}% of ${name} limit used`;
}

export function WorkScreen({ project, me, agents, proposals, reqTitle }: { project: string; me: Json; agents: Json; proposals: Proposal[]; reqTitle: (k: string) => string }) {
  const toast = useToast();
  const [agentBox, setAgentBox] = useState<string | null>(null);
  const [items, setItems] = useState<Json[]>([]);
  const [stats, setStats] = useState<Json>(null);
  const [approvals, setApprovals] = useState<Json[]>([]);
  const [notes, setNotes] = useState<Json[]>([]);
  const [filter, setFilter] = useState<string>("open");
  // agents the Kodehub CLI wraps: who is alive, which nodes they hold, what they negotiate
  const [sessions, setSessions] = useState<Json[]>([]);
  const [locks, setLocks] = useState<Json[]>([]);
  const [talks, setTalks] = useState<Json[]>([]);
  const load = () => {
    api.agentSessions().then(setSessions).catch(() => {});
    api.locks().then(setLocks).catch(() => {});
    api.negotiations().then(setTalks).catch(() => {});
    api.workItems().then(setItems).catch(() => {});
    api.queueStats().then(setStats).catch(() => {});
    api.approvals().then(setApprovals).catch(() => {});
    api.notifications().then(setNotes).catch(() => {});
  };
  useEffect(() => { load(); const t = window.setInterval(load, 4000); return () => window.clearInterval(t); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const shown = items.filter((w) => filter === "all" || (filter === "open" ? ["queued", "claimed", "waiting_human", "blocked"].includes(w.state) : w.state === filter));
  const count = (st: string) => (stats?.counts ?? []).filter((c: Json) => c.state === st).reduce((a: number, c: Json) => a + c.n, 0);
  return (
    <div className="screen work-screen" data-testid="work-screen">
      <div className="screen-head">
        <h2>{WORK_LABEL}</h2>
        <span className="chip">{count("queued")} queued</span>
        <span className="chip">{count("claimed")} running</span>
        <span className="chip">{count("blocked")} blocked</span>
        <span className="chip">${(stats?.spend?.cost_usd ?? 0).toFixed(2)} spent{stats?.at_budget ? " · at budget" : ""}</span>
        <Login stats={stats} />
      </div>
      {agentBox && <AgentLightbox project={project} me={me} type={agentBox} onClose={() => setAgentBox(null)} />}
      {notes.length > 0 && (
        <div className="card attention" data-testid="blockers">
          <b>Needs you — external blockers (not code problems)</b>
          {notes.map((n) => (
            <div key={n._key} className="row">
              <span className="badge fail">blocked</span><span>{n.message}</span><span className="spacer" />
              <button className="btn sm" onClick={() => api.readNotification(n._key).then(load)}>Dismiss</button>
            </div>
          ))}
          <div className="row"><span className="spacer" />
            <button className="btn sm primary" onClick={() => api.unblock().then((r) => { toast("success", `${r.requeued} item(s) back in the queue`); load(); })}>I fixed it — retry blocked work</button>
          </div>
        </div>
      )}
      {approvals.length > 0 && (
        <div className="card attention" data-testid="approvals">
          <b>Needs your approval</b>
          {approvals.map((a) => (
            <div key={a._key} className="approval">
              <span className="chip">{a.kind.replace("_", " ")}</span>
              <span>{a.proposal?.requirement_doc?.title ?? a.proposal?.name ?? a.proposal?.requirement ?? "proposal"}</span>
              <span className="faint">{a.rationale}</span>
              <span className="spacer" />
              <button className="btn sm" onClick={() => api.decide(a._key, false).then(load).catch((e) => toast("error", e.message))}>Reject</button>
              <button className="btn sm primary" data-testid={`approve-${a._key}`} onClick={() => api.decide(a._key, true).then(load).catch((e) => toast("error", e.message))}>Approve</button>
            </div>
          ))}
        </div>
      )}
      <LiveAgents sessions={sessions} locks={locks} talks={talks} />
      <div className="work-grid">
        <div className="card">
          <div className="section-head">
            <span className="section-title">Queue</span>
            <span className="spacer" />
            <div className="seg">{["open", "done", "failed", "all"].map((f) => <button key={f} className={filter === f ? "on" : ""} onClick={() => setFilter(f)}>{f}</button>)}</div>
          </div>
          <div className="queue">
            {shown.length === 0 && <div className="empty">Nothing here.</div>}
            {shown.map((w) => (
              <div key={w._key} className="queue-row">
                <WorkRow w={w} />
                <span className="faint mono">{w.target}</span>
                {["queued", "blocked"].includes(w.state) && <button className="btn sm ghost-btn" onClick={() => api.cancelWork(w._key).then(load)}>Cancel</button>}
              </div>
            ))}
          </div>
        </div>
        <div className="activity-col">
          <AgentsPanel agents={agents} proposals={proposals} requirementsTitle={reqTitle} selectedNode={null} onClearRef={() => {}} onOpenAgent={setAgentBox} />
        </div>
      </div>
    </div>
  );
}

/** The login the agents use by default (11.4): its name as a pill, so it is clear at once which
 *  subscription or key is spending, and for a subscription its last reported usage limits. */
function Login({ stats }: { stats: Json }) {
  const l = stats?.login;
  if (!stats) return null;
  if (!l) {
    return stats.backend === "recorded" ? <Pill tip="Agents replay recorded answers: no model is called and nothing is spent." testid="work-login">recorded answers</Pill>
      : <Pill tone="risk" tip={`No model credential is stored for this project or its owner: the hub's agents cannot start. Store one in ${CONFIGURATION_LABEL}, Credentials.`} testid="work-login">no login stored</Pill>;
  }
  const sub = l.kind === "subscription_token";
  const limits = (Array.isArray(l.limits) ? l.limits : []).map(limitText).filter(Boolean) as string[];
  return (
    <>
      <Pill tone="accent" testid="work-login" tip={<>{sub ? "The Claude subscription" : "The Anthropic API key"} agents use by default{l.label ? ` (named ${l.label})` : ""}, kept on {String(l.scope).replace(":", " ")}, ending …{l.fingerprint}. An agent type can use another login by its name.</>}>
        ● {l.label || (sub ? "subscription" : "API key")}
      </Pill>
      {sub && (limits.length > 0
        ? limits.map((t) => <span key={t} className="chip" data-testid="work-limit">{t}</span>)
        : <Hint tip="A subscription's 5-hour and 7-day limits are shown after the first agent run reports them."><span className="chip faint" data-testid="work-limit">limits: not reported yet</span></Hint>)}
    </>
  );
}

/** Agents the Kodehub CLI wraps (build spec H-8, H-10, H-11, C-24): which are alive, which
 *  nodes each holds, and what they are negotiating. A lock is also drawn on its node in the
 *  Design graph; sessions and negotiations are about agents, not about one node, so they are
 *  listed here with the work they are doing. */
function LiveAgents({ sessions, locks, talks }: { sessions: Json[]; locks: Json[]; talks: Json[] }) {
  const [ended, setEnded] = useState(false);
  const live = sessions.filter((s) => s.live);
  const shown = ended ? sessions : live;
  const openTalks = talks.filter((t) => t.state === "open");
  const nameOf = (session: string) => {
    const s = sessions.find((x) => `agent_sessions/${x._key}` === session || x._key === session);
    return s ? (s.name || s.display_name || s._key) : session;
  };
  return (
    <div className="card live-agents" data-testid="live-agents">
      <div className="section-head">
        <span className="section-title">Agents at work</span>
        <Help testid="help-live-agents">
          <span className="help-p">Agents started with the Kodehub CLI (kodehub agent start). The CLI sends a heartbeat while the agent's process is alive; after three missed heartbeats the session has ended, its work goes back to the queue and its locks are released.</span>
          <span className="help-p">A lock says which agent is changing a node; nobody else can change it meanwhile. When an agent needs a node another one holds, the two negotiate, and the record is listed here.</span>
        </Help>
        <span className="chip" data-testid="live-agents-count">{live.length} alive</span>
        <span className="chip" data-testid="locks-count">{locks.length} {locks.length === 1 ? "lock" : "locks"}</span>
        <span className="chip" data-testid="negotiations-count">{openTalks.length} open {openTalks.length === 1 ? "negotiation" : "negotiations"}</span>
        <span className="spacer" />
        <label className="faint" style={{ fontSize: 12 }}><input type="checkbox" checked={ended} onChange={(e) => setEnded(e.target.checked)} data-testid="live-agents-ended" /> show ended sessions</label>
      </div>
      {shown.length === 0 && locks.length === 0 && talks.length === 0 && <div className="empty" data-testid="live-agents-empty">
        No agent of your own is connected. This lists agents you run yourself with the Kodehub CLI (<span className="mono">kodehub agent start</span>), on your machine or your own models: each one, the nodes it holds locked, and what it is negotiating with other agents. The hub's own agents are in the agent team below.</div>}
      {shown.map((s) => (
        <div key={s._key} className="live-row" data-testid={`agent-session-${s._key}`} data-live={s.live ? "true" : "false"}>
          <span className={`badge ${s.live ? "pass" : "neutral"}`} data-testid={`agent-session-state-${s._key}`}>{s.live ? "alive" : s.state === "active" ? "silent" : s.state}</span>
          <b>{s.name || s.display_name || s._key}</b>
          <span className="faint">{[s.program, s.host && `on ${s.host}`, s.pid != null && `pid ${s.pid}`].filter(Boolean).join(" · ")}</span>
          <span className="spacer" />
          <span className="faint">last heartbeat <When at={s.last_heartbeat} /></span>
        </div>
      ))}
      {locks.map((l) => (
        <div key={l.node} className="live-row" data-testid={`lock-${localId(l.node)}`}>
          <span className="badge at_risk">locked</span>
          <span className="mono">{localId(l.node)}</span>
          <span className="faint">held by <b>{nameOf(l.holder) === l.holder ? (l.agent_name || l.holder) : nameOf(l.holder)}</b>{l.work_item ? ` for ${l.work_item}` : ""}</span>
          <span className="spacer" />
          <span className="faint">until <When at={l.lease_expires} /></span>
        </div>
      ))}
      {talks.map((t) => (
        <div key={t._key} className="live-row" data-testid={`negotiation-${t._key}`}>
          <span className={`badge ${t.state === "open" ? "at_risk" : "neutral"}`}>{t.state === "open" ? "negotiating" : t.state}</span>
          <span>{t.title}</span>
          <span className="spacer" />
          {(t.outcome || t.recommended) && <span className="faint">{t.outcome ? `outcome: ${String(t.outcome).replace(/_/g, " ")}` : `recommended: ${String(t.recommended).replace(/_/g, " ")}`}</span>}
        </div>
      ))}
    </div>
  );
}
