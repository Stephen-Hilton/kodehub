import type { Core } from "cytoscape";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import "./theme.css";
import { Eye, Logo, X } from "./components/icons";
import { MissionBanner } from "./components/MissionBanner";
import { DesignForm, DesignMenu, DesignNodeBody, UseCaseBody, type FormState } from "./components/DesignMenu";
import { Help } from "./components/Help";
import { NodeBadges, type BadgeClick } from "./components/NodeBadges";
import { NodeOverlay, Popover } from "./components/NodeOverlays";
import { NodePanel } from "./components/NodePanel";
import { RequirementEditor, type EditorAnchor } from "./components/RequirementEditor";
import { SignIn } from "./components/SignIn";
import { StatusBar } from "./components/StatusBar";
import { SystemMap } from "./components/SystemMap";
import { TerminalDock } from "./components/TerminalDock";
import { TimeSlider } from "./components/TimeSlider";
import { ToastProvider, useToast } from "./components/Toasts";
import { api, session, type DocStatus, type Json, type MapNode } from "./lib/api";
import { docHash } from "./lib/docs";
import { setTimeZone, timeZone, validTimeZone } from "./lib/health";
import { When } from "./components/When";
import { onKodehubEvent, useKodehub } from "./lib/useKodehub";
import { CONFIGURATION_LABEL, DESIGN_LABEL } from "./lib/labels";
import { ConfigurationScreen } from "./screens/ConfigurationScreen";
import { ProjectPage } from "./screens/ProjectPage";
import { ProjectsScreen } from "./screens/ProjectsScreen";
import { RequirementsScreen } from "./screens/RequirementsScreen";
import { WorkScreen } from "./screens/WorkScreen";


// Use cases live on the Design graph and releases on the Configuration graph (UI review 2.3–2.4)
// The project page (its README) is the front page of a project, not a tab (build spec C6.1).
type Screen = "page" | "map" | "requirements" | "work" | "configuration" | "projects";
const TABS: { id: Screen; label: string }[] = [
  { id: "map", label: DESIGN_LABEL },
  { id: "requirements", label: "Requirements" },
  { id: "work", label: "Work" },
  { id: "configuration", label: CONFIGURATION_LABEL },
];

/** The signed-in user, and the one thing about them the application itself uses: the time zone
 *  exact times are shown in. It is an inherited property (build spec N-5, N-17): the user's
 *  own value, else their hub's, else the cluster's. The user is not a node of either graph,
 *  so this lives on their name. */
function Account({ me }: { me: Json }) {
  const toast = useToast();
  const [open, setOpen] = useState(false);
  const [tz, setTz] = useState<Json>(me?.time_zone ?? null);
  const [draft, setDraft] = useState("");
  const ref = useRef<HTMLSpanElement>(null);
  // set while rendering, so this popover and every time drawn after it use the new zone at once
  setTimeZone(tz?.value);
  useEffect(() => {
    if (!open) return;
    setDraft(tz && !tz.inherited && typeof tz.value === "string" ? tz.value : "");
    const away = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  const id = me?.principal?.user ? `users/${me.principal.user}` : null;
  const own = !!tz && tz.value != null && !tz.inherited;
  const bad = !!draft.trim() && !validTimeZone(draft.trim());
  const save = (value?: string) => {
    if (!id) return;
    api.setAccountInherited(id, "time_zone", value).then((r) => { setTz(r); toast("success", value ? `Times are shown in ${value}` : "Your time zone is inherited again"); })
      .catch((e) => toast("error", (e as Error).message));
  };
  return (
    <span className="account" ref={ref}>
      <button className="btn sm ghost-btn" data-testid="me" title="Your account" onClick={() => setOpen((o) => !o)}>{me?.user?.display_name}</button>
      {open && (
        <span className="account-pop glass" role="dialog" aria-label="Your account" data-testid="account-pop">
          <b>Time zone</b>
          <span className="faint" data-testid="me-time-zone-now">Exact times are shown in <span className="mono">{timeZone()}</span>{tz?.value == null ? " (this browser's; none is set)" : own ? " (set on your account)" : ` (inherited from ${tz.via === "cluster" ? "the installation" : `the hub ${String(tz.source ?? "").replace("hubs/", "")}`})`}.</span>
          <form className="row" autoComplete="off" onSubmit={(e) => { e.preventDefault(); if (!bad && draft.trim()) save(draft.trim()); }}>
            <input className={`input ${bad ? "invalid" : ""}`} style={{ flex: 1 }} placeholder="Europe/Paris, America/New_York, UTC" value={draft} onChange={(e) => setDraft(e.target.value)} data-testid="me-time-zone" name="kh-time-zone" />
            <button className="btn sm primary" disabled={bad || !draft.trim()} data-testid="me-time-zone-save">Save</button>
            <button type="button" className="btn sm ghost-btn" disabled={!own} data-testid="me-time-zone-clear" title="Remove your own time zone and inherit it again" onClick={() => save(undefined)}>Clear</button>
          </form>
          <span className="faint">Default: none of your own, so your hub's or the installation's applies. Set one when you work in another zone than your team. Hover a time such as “5m ago” to see it exactly.</span>
        </span>
      )}
    </span>
  );
}

/** Project switcher, screens and the signed-in user (spec §8.4). */
function TopNav({ screen, setScreen, me, projects, project, onProject, attention }: {
  screen: Screen; setScreen: (s: Screen) => void; me: Json; projects: Json[]; project: string | null; onProject: (id: string) => void; attention: number;
}) {
  return (
    <nav className="topnav" data-testid="topnav">
      <button className={`btn sm ghost-btn home-btn ${screen === "page" ? "on" : ""}`} onClick={() => { if (window.location.hash) window.location.hash = ""; setScreen("page"); }} data-testid="project-home"
        title="The project page: what this project is, its releases and its documents" aria-label="Project page"><Logo size={16} /></button>
      <select className="input project-switch" value={project ?? ""} onChange={(e) => (e.target.value === "__all" ? setScreen("projects") : onProject(e.target.value))}
        data-testid="project-switch" aria-label="Project">
        {projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
        <option value="__all">All projects…</option>
      </select>
      <div className="tabs">
        {TABS.map((t) => (
          <button key={t.id} className={`tab ${screen === t.id ? "on" : ""}`} onClick={() => setScreen(t.id)} data-testid={`tab-${t.id}`}>
            {t.label}{t.id === "work" && attention > 0 && <span className="tab-count">{attention}</span>}
          </button>
        ))}
      </div>
      <span className="spacer" />
      <Account me={me} />
      <button className="btn sm ghost-btn" data-testid="sign-out" onClick={() => api.logout().finally(() => { session.set(null); session.setProject(null); window.location.reload(); })}>Sign out</button>
    </nav>
  );
}

function Shell({ me }: { me: Json }) {
  const toast = useToast();
  const [project, setProject] = useState<string | null>(session.project());
  const [projects, setProjects] = useState<Json[]>([]);
  const [screen, setScreen] = useState<Screen>(session.project() ? "page" : "projects");
  // The project page asks for its document alone; everything else waits until that text is on
  // the page, or until the person goes somewhere else first (C6.4).
  const [pageRendered, setPageRendered] = useState(false);
  const live = screen !== "page" || pageRendered;
  // the Design graph is created the first time it is shown (a hidden canvas has no size to
  // lay out in), then stays mounted and keeps its layout
  const [mapSeen, setMapSeen] = useState(false);
  useEffect(() => { if (screen === "map") setMapSeen(true); }, [screen]);
  const [docStatus, setDocStatus] = useState<Record<string, DocStatus>>({});
  const [at, setAt] = useState<string | null>(null);
  const [compareAt, setCompareAt] = useState<string | null>(null);
  const [compare, setCompare] = useState<{ names: string[] } | null>(null);
  const data = useKodehub(at, live);
  const [selected, setSelected] = useState<{ id: string; x: number; y: number; nodeLeft?: number } | null>(null);
  const [highlight, setHighlight] = useState<Set<string> | null>(null);
  const [selectedReq, setSelectedReq] = useState<string | null>(null);
  const [editor, setEditor] = useState<{ key: string | null; edge: boolean; anchor?: EditorAnchor } | null>(null);
  const [environment, setEnvironment] = useState("dev");
  const [showTests, setShowTests] = useState(false);
  const [terminalOpen, setTerminalOpen] = useState(false);
  const [testsRunning, setTestsRunning] = useState(false);
  const [health, setHealth] = useState<Json>(null);
  const [cy, setCy] = useState<Core | null>(null);
  const [badge, setBadge] = useState<BadgeClick | null>(null);
  const [attention, setAttention] = useState(0);
  const [form, setForm] = useState<FormState | null>(null);
  const [connecting, setConnecting] = useState(false);
  // has a person started the build (the kickoff chain)? `null` while unknown
  const [started, setStarted] = useState<boolean | null>(null);
  const [starting, setStarting] = useState(false);

  const loadProjects = useCallback(() => api.projects().then(setProjects).catch(() => {}), []);
  useEffect(() => {
    if (!project || !live) return;
    api.workItems().then((w) => setStarted(w.some((x: Json) => x.task?.kickoff))).catch(() => setStarted(null));
  }, [project, live]);
  const startBuild = async () => {
    if (!project) return;
    setStarting(true);
    try {
      const r = await api.kickoff(project);
      setStarted(true);
      toast("success", `Build started: an architect agent, then a planner for each of ${r.contexts.length} context${r.contexts.length === 1 ? "" : "s"}`);
    } catch (e) {
      const m = (e as Error).message;
      if (/already started/.test(m)) setStarted(true);
      toast("error", m);
    } finally { setStarting(false); }
  };
  const refreshDesign = useCallback(() => data.refresh(["map", "requirements"]), [data]);
  useEffect(() => { loadProjects(); }, [loadProjects]);
  useEffect(() => { if (live) api.health().then(setHealth).catch(() => {}); }, [live]);
  // which nodes have a document, and whether it is stale: the buttons on the Design graph
  const loadDocStatus = useCallback(() => api.documentStatus().then(setDocStatus).catch(() => {}), []);
  useEffect(() => { if (mapSeen && project) loadDocStatus(); }, [mapSeen, project, data.map, loadDocStatus]);
  useEffect(() => onKodehubEvent((e) => { if (e.type === "document.changed" && mapSeen) loadDocStatus(); }), [mapSeen, loadDocStatus]);
  // live locks, drawn on the nodes they are on (H-8): read while the Design graph is shown
  const [nodeLocks, setNodeLocks] = useState<Record<string, Json>>({});
  useEffect(() => {
    if (!project || screen !== "map") return;
    const load = () => api.locks().then((ls) => setNodeLocks(Object.fromEntries(ls.map((l: Json) => [l.node, l])))).catch(() => {});
    load();
    const t = window.setInterval(load, 5000);
    return () => window.clearInterval(t);
  }, [project, screen]);
  const openDocPage = useCallback((node: string, release?: string | null) => {
    setBadge(null); setSelected(null);
    window.location.hash = docHash(node, release);
    setScreen("page");
  }, []);
  useEffect(() => {
    if (!live) return;
    const poll = () => Promise.all([api.approvals().catch(() => []), api.notifications().catch(() => [])])
      .then(([a, n]) => setAttention(a.length + n.length));
    poll();
    const t = window.setInterval(poll, 8000);
    return () => window.clearInterval(t);
  }, [project, live]);

  const openProject = (id: string) => {
    session.setProject(id);
    api.openProject(id).catch(() => {});
    setProject(id);
    // a document page of the project being left is not a page of the new one
    if (window.location.hash) window.history.replaceState(null, "", window.location.pathname + window.location.search);
    // every view re-reads for the new project
    window.location.reload();
  };

  // requirement path highlight
  useEffect(() => {
    if (!selectedReq) { setHighlight(null); return; }
    api.requirement(selectedReq).then((r) => {
      const p = r.path ?? {};
      const ids = new Set<string>([...(p.applies_to ?? []), ...(p.beneath ?? []), ...(p.tests ?? [])]);
      const byId = new Map((data.map?.nodes ?? []).map((n) => [n.id, n]));
      for (const id of [...ids]) {
        let n = byId.get(id);
        while (n?.parent) { ids.add(n.parent); n = byId.get(n.parent); }
      }
      setHighlight(ids);
    }).catch(() => setHighlight(null));
  }, [selectedReq, data.map, data.requirements]);

  useEffect(() => {
    if (!at || !compareAt) { setCompare(null); return; }
    Promise.all([api.map(at), api.map(compareAt)]).then(([a, b]) => {
      // the version of each code node in either release (the live map has no version_at)
      const ver = (n: MapNode) => n.version_at ?? n.version ?? null;
      const va = new Map(a.nodes.filter((n) => n.level === "symbol" && !n.ghost).map((n) => [n.id, ver(n)]));
      const names = b.nodes.filter((n) => n.level === "symbol" && !n.ghost && va.get(n.id) !== ver(n)).map((n) => n.label);
      setCompare({ names });
    });
  }, [at, compareAt]);

  /** Anchor point (viewport) next to a node on the map. */
  const anchorOf = useCallback((id: string) => {
    const n = cy?.getElementById(id);
    const box = cy?.container()?.getBoundingClientRect();
    if (!n || n.empty() || !box) return { x: window.innerWidth / 2, y: 120 };
    const bb = n.renderedBoundingBox({});
    return { x: box.left + bb.x2 + 10, y: box.top + Math.max(bb.y1, 0), nodeLeft: box.left + bb.x1 };
  }, [cy]);

  const selectNode = useCallback((id: string | null, node?: MapNode) => {
    if (connecting) return; // the click picks the other end of a new relationship
    setBadge(null);
    if (!id) { setSelected(null); return; }
    if (node?.ghost) { toast("info", `${node.label} is proposed by work item ${node.work_item} — it becomes real when its proposal is accepted.`); return; }
    setSelected({ id, ...anchorOf(id) });
  }, [toast, anchorOf, connecting]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") { e.preventDefault(); setScreen("map"); window.setTimeout(() => document.getElementById("map-search")?.focus(), 80); }
      if (e.ctrlKey && e.key === "`") { e.preventDefault(); setTerminalOpen((t) => !t); }
      if (e.key === "Escape" && !editor) { setSelected(null); setBadge(null); setSelectedReq(null); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [editor]);

  const reqTitle = useCallback((k: string) => data.requirements.find((r) => r._key === k)?.title?.split("—")[0].trim() ?? k, [data.requirements]);
  const selectedNode = selected && data.map?.nodes.find((n) => n.id === selected.id);
  const symbolKey = selectedNode && selectedNode.level === "symbol" && !at ? selectedNode.key : null;
  const useCaseKey = selectedNode && selectedNode.level === "use_case" ? selectedNode.key : null;
  // a context, container or component a person can edit in place (not while viewing a past release)
  const designNode = selectedNode && !at && ["context", "container", "component"].includes(selectedNode.level) ? selectedNode : null;
  const contexts = (data.map?.nodes ?? []).filter((n) => n.level === "context" && !n.ghost).length;
  const testsTotal = useMemo(() => (data.map?.nodes ?? []).filter((n) => n.kind === "test" && !n.ghost).length, [data.map]);
  const tests = useMemo(() => (data.map?.nodes ?? []).filter((n) => n.kind === "test" && !n.ghost).map((n) => ({ id: n.id, label: n.label })), [data.map]);
  // `at` is a release id; its stop on the time slider names it
  const atLabel = data.timeline.find((e) => e.release === at && e.kind !== "accept")
    ?? data.timeline.find((e) => e.release === at);

  const runAll = async () => {
    setTestsRunning(true);
    try {
      const r = await api.runTests();
      toast(r.summary.failed ? "error" : "success", `${r.summary.passed}/${r.summary.total} tests pass (${r.summary.cached} cached)`);
    } catch (e) { toast("error", String((e as Error).message)); } finally { setTestsRunning(false); }
  };

  const cyRef = useRef<Core | null>(null);
  cyRef.current = cy;
  const anchorRef = useRef(anchorOf);
  anchorRef.current = anchorOf;
  const goToNode = (id: string) => {
    setScreen("map");
    // the graph may be shown for the first time by this very click: wait until the node is drawn
    let tries = 0;
    const go = () => {
      const c = cyRef.current;
      const n = c?.getElementById(id);
      if (c && n && !n.empty()) {
        c.animate({ center: { eles: n }, zoom: Math.max(c.zoom(), 1) } as never, { duration: 250 });
        setSelected({ id, ...anchorRef.current(id) });
      } else if (tries++ < 40) window.setTimeout(go, 75);
      else setSelected({ id, ...anchorRef.current(id) });
    };
    window.setTimeout(go, 50);
  };

  return (
    <div className="app v01" style={{ gridTemplateRows: terminalOpen ? "auto auto minmax(0,1fr) auto auto auto" : undefined }}>
      <MissionBanner mission={data.map?.mission} requirements={data.requirements} connected={data.connected}
        openProposals={data.proposals.filter((c) => !["accepted", "rejected"].includes(c.state)).length} testsTotal={testsTotal} loaded={data.loaded} />
      <TopNav screen={screen} setScreen={(s) => { setScreen(s); setBadge(null); setSelected(null); }} me={me} projects={projects}
        project={project} onProject={openProject} attention={attention} />
      <div className="main single">
        {screen === "page" && project && (
          <ProjectPage project={project} name={projects.find((p) => p.id === project)?.name} onRendered={() => setPageRendered(true)}
            onDesign={() => setScreen("map")} onConfiguration={() => setScreen("configuration")} />
        )}
        {/* once shown, the map stays mounted (and keeps its layout) while other screens are shown */}
        {mapSeen && (
          <div className="col" style={{ position: "relative", minWidth: 0, display: screen === "map" ? "flex" : "none" }}>
            <SystemMap data={data.map} selected={selected?.id ?? null} highlight={highlight} onSelect={selectNode}
              showTests={showTests} setShowTests={setShowTests} historyMode={!!at} onCy={setCy}>
              <NodeBadges cy={cy} docs={at ? undefined : docStatus} locks={at ? undefined : nodeLocks} onOpen={(b) => { setSelected(null); setBadge({ ...b, ...anchorOf(b.node.id) }); }} />
              {!at && <DesignMenu cy={cy} nodes={data.map?.nodes ?? []} disabled={!!at} onChanged={refreshDesign}
                onForm={(f) => { setSelected(null); setBadge(null); if (f.action === "open_use_case" && f.node) setSelected({ id: f.node.id, ...anchorOf(f.node.id) }); else setForm(f.node ? { ...f, ...anchorOf(f.node.id) } : f); }}
                onConnectChange={setConnecting} />}
              {!at && started === false && contexts > 0 && (
                <div className="start-build glass" data-testid="start-build-bar">
                  <span>Nothing is being built yet. When the {DESIGN_LABEL} graph says what you want, start the agents.</span>
                  <Help testid="help-start-build"><span className="help-p">Starts the kickoff chain: an architect agent evaluates the requirements (and tidies a spoken philosophy), then one planning agent per context plans its containers and components. The planners queue test writers, and the test writers queue coders. Creating a project never starts agents on its own.</span></Help>
                  <button className="btn sm primary" disabled={starting} onClick={startBuild} data-testid="start-build">{starting ? <span className="spin" /> : null} Start the build</button>
                </div>
              )}
              {at && (
                <div className="history-banner glass" data-testid="history-banner">
                  <Eye size={14} />
                  <span>Viewing release <b>{data.map?.release?.label ?? atLabel?.label ?? at}</b>{atLabel?.at ? <> · <When at={atLabel.at} /></> : null}</span>
                  {compare && <span className="badge ghost">{compare.names.length} changed between points{compare.names.length ? `: ${compare.names.slice(0, 4).join(", ")}${compare.names.length > 4 ? "…" : ""}` : ""}</span>}
                  <button className="btn sm" onClick={() => { setAt(null); setCompareAt(null); }}>Back to live</button>
                </div>
              )}
              {selectedReq && !at && (
                <div className="req-highlight-banner glass" data-testid="path-pill"
                  title="The path of this requirement: the nodes it applies to, everything beneath them, and the tests that verify it are lit; everything else is dimmed. × clears it.">
                  <span className="dot" style={{ background: "var(--accent)" }} />
                  Path of <b>{reqTitle(selectedReq)}</b>
                  <Help testid="help-path"><span className="help-p">This lights the path of one requirement on the graph: the nodes it applies to, everything beneath them, and the tests that verify it. Everything else is dimmed.</span>
                    <span className="help-p">It appears when you select or open a requirement, and stays until you clear it with ×, press Escape, or choose another requirement.</span></Help>
                  <button className="btn sm icon ghost-btn" aria-label="Clear highlight" onClick={() => setSelectedReq(null)}><X size={12} /></button>
                </div>
              )}
            </SystemMap>
            {data.error && !data.map && <div className="empty" style={{ position: "absolute", top: "40%", left: 0, right: 0 }}>Cannot reach kodehub-server: {data.error}</div>}
            {data.map && data.map.nodes.length === 0 && !data.loading && (
              <div className="welcome glass" data-testid="welcome">
                <Logo size={44} />
                <h2>Nothing built yet</h2>
                <p className="muted">Agents plan contexts into containers and components, write tests first, then the code. Right-click the empty graph to add a context, start from the proof-of-concept project, write a requirement, or import a repository with the CLI (kodehub import; see {CONFIGURATION_LABEL} → Git sync).</p>
                <div className="row" style={{ justifyContent: "center", marginTop: 14 }}>
                  <button className="btn primary" data-testid="load-example" onClick={async () => {
                    try { await api.seed("examples/auth-poc"); toast("success", "Loaded the auth-poc example"); data.refresh(); } catch (e) { toast("error", String((e as Error).message)); }
                  }}>Load the auth example</button>
                  <button className="btn" onClick={() => setEditor({ key: null, edge: false })}>Write a requirement</button>
                </div>
              </div>
            )}
            {badge && screen === "map" && <NodeOverlay node={badge.node} kind={badge.kind} nodes={data.map?.nodes} x={badge.x} y={badge.y} nodeLeft={badge.nodeLeft} onClose={() => setBadge(null)}
              onOpenRequirement={(k) => setEditor({ key: k, edge: false, anchor: { x: badge.x, y: badge.y, nodeLeft: badge.nodeLeft } })} onChanged={refreshDesign} onOpenDocPage={openDocPage} onDocChanged={loadDocStatus} />}
            {form && screen === "map" && <DesignForm f={form} onClose={() => setForm(null)} onDone={refreshDesign}
              onOpenRequirement={(k) => { const at = { x: form.x, y: form.y, nodeLeft: form.nodeLeft }; setForm(null); setEditor({ key: k, edge: false, anchor: at }); }} />}
            {useCaseKey && selected && screen === "map" && (
              <Popover x={selected.x} y={selected.y} nodeLeft={selected.nodeLeft} width={420} onClose={() => setSelected(null)} testid="use-case-overlay">
                <UseCaseBody ucKey={useCaseKey} tests={tests} onChanged={refreshDesign} />
              </Popover>
            )}
            {designNode && selected && screen === "map" && (
              <Popover x={selected.x} y={selected.y} nodeLeft={selected.nodeLeft} width={400} onClose={() => setSelected(null)} testid="design-node-overlay">
                <DesignNodeBody node={designNode} onChanged={refreshDesign}
                  onAction={(action) => { const { x, y, nodeLeft } = selected; setSelected(null); setForm({ action, node: designNode, x, y, nodeLeft }); }} />
              </Popover>
            )}
            {symbolKey && selected && screen === "map" && (
              <Popover x={selected.x} y={selected.y} nodeLeft={selected.nodeLeft} width={460} onClose={() => setSelected(null)} testid="node-overlay">
                <NodePanel symbolKey={symbolKey} environment={environment} onClose={() => setSelected(null)}
                  onNavigate={(id) => goToNode(id)} onOpenRequirement={(k) => setEditor({ key: k, edge: false, anchor: { x: selected.x, y: selected.y, nodeLeft: selected.nodeLeft } })} requirements={data.requirements} />
              </Popover>
            )}
          </div>
        )}
        {screen === "requirements" && (
          <RequirementsScreen requirements={data.requirements} tags={data.tags} onOpen={(k) => setEditor({ key: k, edge: false })}
            onAddEdgeCase={(k) => setEditor({ key: k, edge: true })} onNew={() => setEditor({ key: null, edge: false })}
            onRunTests={runAll} running={testsRunning} onSelectNode={goToNode}
            selected={selectedReq} setSelected={setSelectedReq} />
        )}
        {screen === "work" && <WorkScreen agents={data.agents} proposals={data.proposals} reqTitle={reqTitle} />}
        {screen === "configuration" && project && <ConfigurationScreen project={project} me={me} versions={data.versions} environments={data.environments}
          onReleasesChanged={() => data.refresh(["versions", "environments", "timeline"])} onOpenDocPage={openDocPage} />}
        {screen === "projects" && <ProjectsScreen current={project} onOpen={openProject} />}
      </div>
      <TimeSlider events={data.timeline} at={at} compareAt={compareAt}
        onPick={(t, cmp) => {
          const current = data.versions.find((v) => v.current)?._id;
          if (cmp && at) setCompareAt(t);
          else { setAt(t === current ? null : t); setCompareAt(null); setSelected(null); setScreen("map"); }
        }}
        onLive={() => { setAt(null); setCompareAt(null); }} />
      <StatusBar environment={environment} setEnvironment={setEnvironment} environments={data.environments} settings={data.settings} health={health}
        onSetToken={(t) => api.patchAgents({ token_env: t }).then(() => toast("success", t ? `New agent work will use ${t}` : "Agents will use the claude CLI login")).catch((e) => toast("error", e.message))}
        project={project} admin={!!me?.principal?.is_admin} onConfigure={() => setScreen("configuration")}
        onReleases={() => setScreen("configuration")} onTerminal={() => setTerminalOpen((t) => !t)} terminalOpen={terminalOpen} />
      {terminalOpen && <TerminalDock onClose={() => setTerminalOpen(false)} resizer={null} />}
      {editor && editor.key && <ReqHighlight k={editor.key} set={setSelectedReq} />}
      {editor && <RequirementEditor reqKey={editor.key} tags={data.tags} focusEdgeCase={editor.edge} anchor={editor.anchor} onClose={() => setEditor(null)} />}
    </div>
  );
}

/** When a requirement is opened in the editor, light its path on the map: once, when it opens.
 *  Clearing the pill (×, Escape) while the editor stays open leaves it cleared (C3.3); opening
 *  another requirement lights that one. */
function ReqHighlight({ k, set }: { k: string; set: (k: string) => void }) {
  useEffect(() => { set(k); }, [k, set]);
  return null;
}

/** Shows the sign-in screen until a valid session exists, then the app. */
function AuthGate() {
  const [state, setState] = useState<"checking" | "signed-out" | "ready">("checking");
  const [me, setMe] = useState<Json>(null);
  const check = useCallback(() => {
    if (!session.token()) { setState("signed-out"); return; }
    api.me()
      .then(async (m) => {
        setMe(m);
        const ps = await api.projects().catch(() => []);
        const cur = session.project();
        if (!cur || !ps.some((p: Json) => p.id === cur)) session.setProject(ps.length ? ps[0].id : null);
        setState("ready");
      })
      .catch(() => setState("signed-out"));
  }, []);
  useEffect(() => {
    check();
    const out = () => setState("signed-out");
    window.addEventListener("kodehub:signed-out", out);
    return () => window.removeEventListener("kodehub:signed-out", out);
  }, [check]);
  if (state === "checking") return null;
  if (state === "signed-out") return <SignIn onSignedIn={check} />;
  return <Shell me={me} />;
}

export function App() {
  return (
    <ToastProvider>
      <AuthGate />
    </ToastProvider>
  );
}
