import type { Core } from "cytoscape";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import "./theme.css";
import { BugIcon, Eye, Logo, X } from "./components/icons";
import { PastBody, LifecycleSection } from "./components/NodeLifecycle";
import { LinkedBody, LinkedSection, SaveTemplate, TemplatePicker } from "./components/Templates";
import { BugReport } from "./components/BugReport";
import { MissionBanner } from "./components/MissionBanner";
import { AppHeader } from "./components/AppHeader";
import { DesignForm, DesignMenu, DesignNodeBody, UseCaseBody, type FormState } from "./components/DesignMenu";
import { Help } from "./components/Help";
import { Hint, Modal, PrefsProvider, prefsFromMe } from "./components/ui";
import { NodeBadges, type BadgeClick } from "./components/NodeBadges";
import { NodeOverlay, Popover } from "./components/NodeOverlays";
import { NodePanel } from "./components/NodePanel";
import { RequirementEditor, type EditorAnchor } from "./components/RequirementEditor";
import { SignIn } from "./components/SignIn";
import { StatusBar } from "./components/StatusBar";
import { SystemMap } from "./components/SystemMap";
import { TerminalDock } from "./components/TerminalDock";
import { TimeSlider } from "./components/TimeSlider";
import { exactTime } from "./lib/health";
import { isTime } from "./lib/timeline";
import { ToastProvider, useToast } from "./components/Toasts";
import { api, session, type DocStatus, type Json, type MapNode } from "./lib/api";
import { docHash, parseDocHash } from "./lib/docs";
import { When } from "./components/When";
import { onKodehubEvent, useKodehub } from "./lib/useKodehub";
import { CONFIGURATION_LABEL, DESIGN_LABEL, WORK_LABEL } from "./lib/labels";
import { ConfigurationScreen } from "./screens/ConfigurationScreen";
import { ProjectPage } from "./screens/ProjectPage";
import { ProjectLightbox } from "./components/ProjectLightbox";
import { withProjectNode } from "./lib/mapModel";
import { ProjectsScreen } from "./screens/ProjectsScreen";
import { RequirementsScreen } from "./screens/RequirementsScreen";
import { StoryScreen } from "./screens/StoryScreen";
import { AdminScreen } from "./screens/AdminScreen";
import { ReleasesScreen } from "./screens/ReleasesScreen";
import { WorkScreen } from "./screens/WorkScreen";


// Use cases live on the Design graph and releases on the Configuration graph (UI review 2.3–2.4)
// The project page (its README) is the front page of a project, not a tab (build spec C6.1).
type Screen = "page" | "map" | "requirements" | "work" | "releases" | "configuration" | "projects" | "admin" | "story";

/** Where the person was, kept across a reload (UI improvements 5.2): a document page when the
 *  address names one, else the last screen, else the Design graph of the open project. */
const SCREEN_KEY = "kodehub.screen";
function initialScreen(): Screen {
  const last = localStorage.getItem(SCREEN_KEY);
  if (last === "admin" || last === "story") return last;
  if (!session.project()) return "projects";
  if (parseDocHash(window.location.hash)) return "page";
  const kept = localStorage.getItem(SCREEN_KEY);
  return kept && ["map", "requirements", "work", "releases", "configuration", "projects"].includes(kept) ? (kept as Screen) : "map";
}
const TABS: { id: Screen; label: string }[] = [
  { id: "map", label: DESIGN_LABEL },
  { id: "requirements", label: "Requirements" },
  { id: "work", label: WORK_LABEL },
  { id: "releases", label: "Releases" },
  { id: "configuration", label: CONFIGURATION_LABEL },
];

/** The project's own header (UI improvements 2.4, 5.1): which project, its screens, and its
 *  philosophy and figures. On All projects it holds only the project switcher, set to "All
 *  projects", and nothing that belongs to one project. */
function TopNav({ screen, setScreen, projects, project, onProject, attention, status, onProjectBox, onBug }: {
  screen: Screen; setScreen: (s: Screen) => void; projects: Json[]; project: string | null; onProject: (id: string) => void; attention: number;
  status: React.ReactNode; onProjectBox: () => void; onBug: () => void;
}) {
  const all = screen === "projects" || !project;
  return (
    <nav className="topnav" data-testid="topnav">
      {!all && <Hint tip="Project: what this project is, its philosophy, releases, documents and settings."><button className="home-btn" onClick={onProjectBox} data-testid="project-home"
        aria-label="Project"><Logo size={18} /></button></Hint>}
      <select className="input project-switch" value={all ? "__all" : project ?? ""} onChange={(e) => (e.target.value === "__all" ? setScreen("projects") : onProject(e.target.value))}
        data-testid="project-switch" aria-label="Project">
        <option value="__all">All projects</option>
        {projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
      </select>
      {!all && (
        <div className="tabs">
          {TABS.map((t) => (
            <button key={t.id} className={`tab ${screen === t.id ? "on" : ""}`} onClick={() => setScreen(t.id)} data-testid={`tab-${t.id}`}>
              {t.label}{t.id === "work" && attention > 0 && <span className="tab-count">{attention}</span>}
            </button>
          ))}
        </div>
      )}
      {!all && <Hint tip="Report a bug or paste an error message: the test author agent turns it into a test that stays in every later release, and a coding agent fixes it.">
        <button className="btn sm ghost-btn bug-btn" onClick={onBug} data-testid="report-bug"><BugIcon size={14} /> Report a bug</button></Hint>}
      {!all ? status : <span className="spacer" />}
      <Hint tip="Admin: what belongs to no single project. Defaults every project starts from, people and organizations.">
        <button className={`btn sm ghost-btn admin-btn ${screen === "admin" ? "on" : ""}`} onClick={() => setScreen("admin")} data-testid="tab-admin">Admin</button></Hint>
    </nav>
  );
}

function Shell({ me }: { me: Json }) {
  const toast = useToast();
  const [project, setProject] = useState<string | null>(session.project());
  const [projects, setProjects] = useState<Json[]>([]);
  const [screen, setScreen] = useState<Screen>(initialScreen);
  // the page title names the screen (11.1)
  useEffect(() => {
    const t = TABS.find((x) => x.id === screen)?.label ?? (screen === "projects" ? "Projects" : screen === "admin" ? "Admin" : screen === "story" ? "What is Kodehub?" : "");
    document.title = t ? `${t} · Kodehub` : "Kodehub";
  }, [screen]);
  useEffect(() => { if (screen !== "page") localStorage.setItem(SCREEN_KEY, screen); }, [screen]);
  const [projectBox, setProjectBox] = useState(false);
  const [configFocus, setConfigFocus] = useState<string | null>(null);
  // a test opened from a code lightbox, on top of it (UI improvements 9.7)
  const [testBox, setTestBox] = useState<{ key: string; name: string } | null>(null);
  // a code node opened from the Requirements tab's maintenance lists (10.1, 10.2)
  const [codeBox, setCodeBox] = useState<string | null>(null);
  // The project page asks for its document alone; everything else waits until that text is on
  // the page, or until the person goes somewhere else first (C6.4).
  const live = true;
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
  const [bugOpen, setBugOpen] = useState(false);
  const [editor, setEditor] = useState<{ key: string | null; edge: boolean; anchor?: EditorAnchor } | null>(null);
  const [chosenEnv, setEnvironment] = useState("");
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
  const refreshDesign = useCallback(() => data.refresh(["map", "requirements", "timeline"]), [data]);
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

  const toDesign = useCallback(() => setScreen("map"), []);
  const clearFocus = useCallback(() => setConfigFocus(null), []);
  const projectName = projects.find((p) => p.id === project)?.name;
  const mapData = useMemo(() => (data.map && project ? withProjectNode(data.map, { id: `projects/${project}`, name: projectName ?? project }) : data.map),
    [data.map, project, projectName]);

  const openProject = (id: string) => {
    session.setProject(id);
    // a project opens on its Design graph (UI improvements 6.2)
    localStorage.setItem(SCREEN_KEY, "map");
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
    if (node?.level === "project") { setSelected(null); setProjectBox(true); return; }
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
  // linked from a template (D-184): read-only
  const linkedNode = selectedNode && !at && selectedNode.linked && selectedNode.level !== "symbol" ? selectedNode : null;
  const useCaseKey = selectedNode && selectedNode.level === "use_case" ? selectedNode.key : null;
  // a context, container or component a person can edit in place (not while viewing a past release)
  const designNode = selectedNode && !at && !selectedNode.linked && ["context", "container", "component"].includes(selectedNode.level) ? selectedNode : null;
  const contexts = (data.map?.nodes ?? []).filter((n) => n.level === "context" && !n.ghost).length;
  const testsTotal = useMemo(() => (data.map?.nodes ?? []).filter((n) => n.kind === "test" && !n.ghost).length, [data.map]);
  const tests = useMemo(() => (data.map?.nodes ?? []).filter((n) => n.kind === "test" && !n.ghost).map((n) => ({ id: n.id, label: n.label })), [data.map]);
  // `at` is a point in time, or the id of a release, which its line on the timeline names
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
  // when the graph is laid out again (a node appeared, a level unfolded), an open lightbox
  // moves with its node, so it never ends up on top of it (9.6)
  useEffect(() => {
    if (!cy) return;
    // also when the view moves (a fit or pan after the layout): once per frame at most
    let frame = 0;
    const follow = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        setSelected((s) => {
          if (!s) return s;
          const a = anchorRef.current(s.id);
          return a.x === s.x && a.y === s.y && a.nodeLeft === s.nodeLeft ? s : { id: s.id, ...a };
        });
      });
    };
    cy.on("layoutstop viewport", follow);
    return () => { cy.off("layoutstop viewport", follow); if (frame) cancelAnimationFrame(frame); };
  }, [cy]);
  // Show in graph: the map unfolds the boxes around the node, moves it into view and makes it
  // pulse; its lightbox opens once it is on screen (9.6)
  const [focus, setFocus] = useState<{ id: string; n: number; from?: string } | null>(null);
  // Change parent (D-183): the node whose next drag moves it between boxes
  const [reparent, setReparent] = useState<string | null>(null);
  const [picker, setPicker] = useState(false);
  const moveTo = async (id: string, parent: string | null | undefined) => {
    setReparent(null);
    if (parent === undefined) return;
    const name = data.map?.nodes.find((n) => n.id === id)?.label ?? id;
    try {
      const r = await api.moveNode(id, parent);
      const into = parent ? data.map?.nodes.find((n) => n.id === parent)?.label ?? parent : null;
      toast(r.misplaced ? "info" : "success", into ? `${name} moved into ${into}` : `${name} is outside every box: misplaced until you place it`);
    } catch (e) { toast("error", (e as Error).message); }
    refreshDesign();
  };
  /** `from`: the node it was asked from (a dependency), which is highlighted too, with the line. */
  const goToNode = (id: string, from?: string) => {
    setScreen("map");
    setSelected(null);
    setFocus((f) => ({ id, from, n: (f?.n ?? 0) + 1 }));
  };

  // the environment code runs in: the one chosen, while the project has it, else where releases start
  const environment = (data.environments.find((e) => e.name === chosenEnv) ?? data.environments.find((e) => e.entry && !e.group))?.name ?? "dev";

  return (
    <div className="app v01" style={{ gridTemplateRows: terminalOpen ? "auto auto minmax(0,1fr) auto auto auto" : undefined }}>
      <AppHeader me={me} connected={data.connected} story={screen === "story"} onStory={() => { setScreen("story"); setBadge(null); setSelected(null); }}
        onAllProjects={() => { setScreen("projects"); setBadge(null); setSelected(null); }} />
      <TopNav screen={screen} setScreen={(s) => { setScreen(s); setBadge(null); setSelected(null); }} projects={projects}
        project={project} onProject={openProject} attention={attention}
        onProjectBox={() => { setScreen("map"); setProjectBox(true); }} onBug={() => setBugOpen(true)}
        status={<MissionBanner mission={data.map?.mission} requirements={data.requirements}
          openProposals={data.proposals.filter((c) => !["accepted", "rejected"].includes(c.state)).length} testsTotal={testsTotal} loaded={data.loaded} />} />
      <div className="main single">
        {screen === "page" && project && <ProjectPage onDesign={toDesign} />}
        {projectBox && project && (
          <ProjectLightbox project={project} name={projectName} mission={data.map?.mission} onClose={() => setProjectBox(false)}
            onConfiguration={(node) => { setConfigFocus(node ?? null); setScreen("configuration"); }} onOpenPage={openDocPage} />
        )}
        {/* once shown, the map stays mounted (and keeps its layout) while other screens are shown */}
        {mapSeen && (
          <div className="col" style={{ position: "relative", minWidth: 0, display: screen === "map" ? "flex" : "none" }}>
            <SystemMap data={mapData} selected={selected?.id ?? null} highlight={highlight} onSelect={selectNode}
              focus={focus} onFocused={(id) => setSelected({ id, ...anchorRef.current(id) })}
              reparent={at ? null : reparent} onReparent={moveTo} onTemplates={() => { setSelected(null); setPicker(true); }} layoutKey={project ? `design.${project}` : undefined}
              showTests={showTests} setShowTests={setShowTests} historyMode={!!at} onCy={setCy}>
              <NodeBadges cy={cy} docs={at ? undefined : docStatus} locks={at ? undefined : nodeLocks} onOpen={(b) => { setSelected(null); setBadge({ ...b, ...anchorOf(b.node.id) }); }} />
              {!at && <DesignMenu cy={cy} nodes={data.map?.nodes ?? []} disabled={!!at} onChanged={refreshDesign}
                onForm={(f) => { setSelected(null); setBadge(null); if (f.action === "change_parent" && f.node) { setReparent(f.node.id); return; } if (f.action === "add_from_template") { setPicker(true); return; } if (f.action === "open_use_case" && f.node) setSelected({ id: f.node.id, ...anchorOf(f.node.id) }); else setForm(f.node ? { ...f, ...anchorOf(f.node.id) } : f); }}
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
                  {isTime(at)
                    ? <span>Viewing <b data-testid="history-time">{exactTime(at)}</b>{data.map?.moment?.note ? <> · last change: {data.map.moment.note}</> : null}{data.map?.moment?.approximate ? <span className="faint" title="Worked out from when versions were written: this was before Kodehub saved every change."> · approximate</span> : null}</span>
                    : <span>Viewing release <b>{data.map?.release?.label ?? atLabel?.label ?? at}</b>{atLabel?.at ? <> · <When at={atLabel.at} /></> : null}</span>}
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
                <div className="pop-body"><SaveTemplate node={designNode} /><LifecycleSection node={designNode} onChanged={refreshDesign} onGone={() => setSelected(null)} /></div>
              </Popover>
            )}
            {linkedNode && selected && screen === "map" && (
              <Popover x={selected.x} y={selected.y} nodeLeft={selected.nodeLeft} width={420} onClose={() => setSelected(null)} testid="linked-node-overlay">
                <LinkedBody node={linkedNode} onChanged={() => { setSelected(null); refreshDesign(); }} />
              </Popover>
            )}
            {picker && <TemplatePicker onClose={() => setPicker(false)} onDone={refreshDesign} projectNodes={data.map?.nodes ?? []} />}
            {at && selectedNode && selected && screen === "map" && selectedNode.level !== "use_case" && (
              <Popover x={selected.x} y={selected.y} nodeLeft={selected.nodeLeft} width={440} onClose={() => setSelected(null)} testid="past-node-overlay">
                <PastBody node={selectedNode} at={at} onChanged={() => { setSelected(null); refreshDesign(); }} />
              </Popover>
            )}
            {symbolKey && selected && screen === "map" && (
              <Popover x={selected.x} y={selected.y} nodeLeft={selected.nodeLeft} width={460} onClose={() => setSelected(null)} testid="node-overlay">
                <NodePanel symbolKey={symbolKey} environment={environment} readOnly={!!selectedNode?.linked} onClose={() => setSelected(null)}
                  onNavigate={(id) => goToNode(id, selected.id)} onOpenTest={(key, name) => setTestBox({ key, name })} onOpenRequirement={(k) => setEditor({ key: k, edge: false, anchor: { x: selected.x, y: selected.y, nodeLeft: selected.nodeLeft } })} requirements={data.requirements} />
                {selectedNode && <div className="pop-body">{selectedNode.linked ? <LinkedSection node={selectedNode} onChanged={() => { setSelected(null); refreshDesign(); }} />
                  : <><SaveTemplate node={selectedNode} /><LifecycleSection node={selectedNode} onChanged={refreshDesign} onGone={() => setSelected(null)} /></>}</div>}
              </Popover>
            )}
            {testBox && screen === "map" && (
              <Modal onClose={() => setTestBox(null)} testid="test-lightbox" width={560}
                title={<span className="faint" style={{ fontSize: 12 }}>Opened from the code lightbox; closing returns to it.</span>}>
                <NodePanel symbolKey={testBox.key} environment={environment} onNavigate={(id) => { setTestBox(null); goToNode(id); }}
                  onOpenRequirement={(k) => setEditor({ key: k, edge: false })} requirements={data.requirements} />
              </Modal>
            )}
          </div>
        )}
        {screen === "requirements" && (
          <RequirementsScreen requirements={data.requirements} tags={data.tags} onOpen={(k) => setEditor({ key: k, edge: false })}
            onAddEdgeCase={(k) => setEditor({ key: k, edge: true })} onNew={() => setEditor({ key: null, edge: false })}
            onRunTests={runAll} running={testsRunning} onSelectNode={goToNode}
            selected={selectedReq} setSelected={setSelectedReq} onOpenCode={(key) => setCodeBox(key)} />
        )}
        {codeBox && screen === "requirements" && (
          <Modal onClose={() => setCodeBox(null)} testid="code-lightbox" width={560} title={<span className="faint" style={{ fontSize: 12 }}>Opened from the Requirements tab</span>}>
            <NodePanel symbolKey={codeBox} environment={environment} onNavigate={(id) => { setCodeBox(null); goToNode(id); }}
              onOpenRequirement={(k) => setEditor({ key: k, edge: false })} requirements={data.requirements} />
          </Modal>
        )}
        {screen === "work" && project && <WorkScreen project={project} me={me} agents={data.agents} proposals={data.proposals} reqTitle={reqTitle} />}
        {screen === "configuration" && project && <ConfigurationScreen project={project} projectName={projectName} me={me} versions={data.versions} environments={data.environments}
          onReleasesChanged={() => data.refresh(["versions", "environments", "timeline"])} onOpenDocPage={openDocPage}
          focus={configFocus} onFocused={clearFocus} onReleases={() => setScreen("releases")} />}
        {screen === "releases" && project && <ReleasesScreen onOpenDocPage={openDocPage} versions={data.versions} environments={data.environments} me={me}
          onChanged={() => data.refresh(["versions", "environments", "timeline"])} />}
        {screen === "story" && <StoryScreen />}
        {screen === "admin" && <AdminScreen me={me} />}
        {screen === "projects" && <ProjectsScreen current={project} onOpen={openProject} />}
      </div>
      {screen !== "projects" && screen !== "admin" && screen !== "story" && project && data.loaded.timeline && <TimeSlider events={data.timeline} history={data.history} at={at} compareAt={compareAt}
        onPick={(t, cmp) => {
          const current = data.versions.find((v) => v.current)?._id;
          if (cmp && at) setCompareAt(t);
          else { setAt(t === current ? null : t); setCompareAt(null); setSelected(null); setScreen("map"); }
        }}
        onLive={() => { setAt(null); setCompareAt(null); }} />}
      <StatusBar environment={environment} setEnvironment={setEnvironment} environments={data.environments} settings={data.settings} health={health}
        onSetToken={(t) => api.patchAgents({ token_env: t }).then(() => toast("success", t ? `New agent work will use ${t}` : "Agents will use the claude CLI login")).catch((e) => toast("error", e.message))}
        project={screen === "projects" ? null : project} admin={!!me?.principal?.is_admin} onConfigure={() => setScreen("configuration")}
        onReleases={() => setScreen("releases")} onTerminal={() => setTerminalOpen((t) => !t)} terminalOpen={terminalOpen} />
      {terminalOpen && <TerminalDock onClose={() => setTerminalOpen(false)} resizer={null} />}
      {bugOpen && <BugReport node={selected?.id && /^(contexts|containers|components|code)\//.test(selected.id) ? selected.id : null} onClose={() => setBugOpen(false)} />}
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
  return <PrefsProvider initial={prefsFromMe(me)}><Shell me={me} /></PrefsProvider>;
}

export function App() {
  return (
    <ToastProvider>
      <AuthGate />
    </ToastProvider>
  );
}
