// Configuration (UI review §2): how we are building — a labeled property graph instead of a
// long page of settings. The project is a node; attached to it are the agent types (each with
// its concurrency cap), the test schedule with its schedules and test containers, backups, the
// Git sync, credentials, external agents, and the releases with the
// environments they run in. Every node is edited in an overlay next to it. Values are layered:
// each shows where it comes from (app default, user / org, project).
import cytoscape, { type Core, type StylesheetJson } from "cytoscape";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Help } from "../components/Help";
import { When } from "../components/When";
import { OntologyView } from "../components/OntologyView";
import { DocBody, type OpenPage } from "../components/DocView";
import { DocButton } from "../components/NodeBadges";
import { Popover } from "../components/NodeOverlays";
import { onKodehubEvent } from "../lib/useKodehub";
import { useToast } from "../components/Toasts";
import { api, releaseKey, type DocStatus, type Json, type Release } from "../lib/api";
import { agentTypeNameError, CONFIGURATION_LABEL } from "../lib/labels";
import { nextLabel } from "../lib/releases";
import { relTime } from "../lib/health";
import { cadenceRows, cadenceValue, canBeOff, scheduleGroups, scheduleLevel, MANY_SCHEDULES, capError, gitRemoteProblem, hubRoleOf, hubRunsAgent, numberError, withCap, withCompute, withHubRole, CADENCE_LEVELS, COMPUTE_LEVELS, PROJECT_SETTINGS, UNITS, type CadenceRow, type SettingMeta } from "../lib/settingsMeta";


type Kind = "project" | "agent" | "schedules" | "schedule" | "schedule_group" | "containers" | "container" | "backup" | "storage" | "git" | "credentials" | "mcp" | "releases" | "release" | "env";
interface CNode { id: string; kind: Kind; label: string; sub?: string; ref?: Json }
interface CEdge { source: string; target: string; label?: string; kind?: string }

const COLOR: Record<Kind, string> = {
  project: "#8b9bff", agent: "#a78bfa", schedules: "#5eead4", schedule: "#5eead4", schedule_group: "#5eead4", containers: "#38bdf8", container: "#38bdf8",
  backup: "#fbbf24", storage: "#fcd34d", git: "#fb923c", credentials: "#f472b6", mcp: "#c084fc", releases: "#34d399", release: "#34d399", env: "#94a3b8",
};

/** What can run where (build spec O-7): said in the documents and here. */
export const PLATFORM_LIMITS = "This cluster (Kind) runs Linux containers only. Windows tests need a Windows node in the cluster. macOS results are reported from outside, by a worker or CI job on a Mac.";
const PLATFORM_HELP = [
  "Every test result carries the platform it ran on, and a release target passes only with a passing result from its own platform: a release for Linux and macOS is complete only after a passing result from each.",
  PLATFORM_LIMITS,
  "A worker or CI job outside the cluster reports its results with its own token (External agents node, Worker). Each result records who reported it, the platform and the hash of what was built.",
];

const hours = (secs: number) => { const h = secs / 3600; return h >= 24 && h % 24 === 0 ? `${h / 24} d` : h < 1 ? `${Math.round(h * 60)} min` : `${Math.round(h * 10) / 10} h`; };

function style(): StylesheetJson {
  return [
    {
      selector: "node",
      style: {
        shape: "round-rectangle", "corner-radius": "10px", "background-color": "#121a29", "border-width": 1.6,
        "border-color": "data(color)", label: "data(text)", color: "#e7eaf3", "font-size": 11.5, "text-wrap": "wrap",
        "text-valign": "center", "text-halign": "center", "text-max-width": "170px", "line-height": 1.35,
        width: "data(w)", height: "data(h)", "font-family": "-apple-system, BlinkMacSystemFont, 'SF Pro Text', Inter, sans-serif",
      },
    },
    { selector: "node.k-project", style: { "font-size": 14, "font-weight": 700, "border-width": 2.4, "background-color": "#161d33" } },
    { selector: "node.k-releases, node.k-schedules, node.k-containers", style: { "font-weight": 650 } },
    { selector: "node.k-release.frozen", style: { "border-style": "double", "border-width": 3 } },
    { selector: "node.k-release.current", style: { "underlay-color": "#34d399", "underlay-opacity": 0.18, "underlay-padding": 6, "underlay-shape": "round-rectangle" } as never },
    { selector: "node.k-env.live", style: { "border-color": "#2fbf8a" } },
    { selector: "node.sel", style: { "underlay-color": "#8b9bff", "underlay-opacity": 0.35, "underlay-padding": 8, "underlay-shape": "round-rectangle" } as never },
    {
      selector: "edge",
      style: {
        width: 1.2, "curve-style": "bezier", "line-color": "rgba(148,163,184,0.4)", "target-arrow-color": "rgba(148,163,184,0.6)",
        "target-arrow-shape": "triangle", "arrow-scale": 0.7, label: "data(label)", "font-size": 9.5, color: "#8a93a8",
        "text-background-color": "#0b0f19", "text-background-opacity": 0.85, "text-background-padding": "2px", "text-rotation": "autorotate",
      },
    },
    { selector: "edge.e-runs_in", style: { "line-style": "dashed", "line-color": "rgba(52,211,153,0.55)", "target-arrow-color": "rgba(52,211,153,0.8)" } },
    { selector: "edge.e-next", style: { "line-color": "rgba(148,163,184,0.25)" } },
  ];
}

/** Documentation buttons over the nodes that can have a document on this graph: the project
 *  and each release (build spec C6.8). The nodes are canvas-drawn, so the buttons are an HTML
 *  layer that follows pan, zoom and layout, like the badges on the Design graph. */
function DocButtons({ cy, targets, status, onOpen }: {
  cy: Core | null; targets: { id: string; node: string; name: string }[]; status: Record<string, DocStatus>;
  onOpen: (t: { node: string; x: number; y: number; nodeLeft: number }) => void;
}) {
  const [placed, setPlaced] = useState<{ id: string; node: string; name: string; left: number; top: number }[]>([]);
  const frame = useRef<number | null>(null);
  const key = targets.map((t) => t.id).join("|");
  useEffect(() => {
    if (!cy) return;
    const update = () => {
      frame.current = null;
      const out: typeof placed = [];
      for (const t of targets) {
        const n = cy.getElementById(t.id);
        if (n.empty()) continue;
        // every node keeps its button, however small it is drawn (with many releases the
        // fitted graph is small): the document is one click from the graph (C6.8, DOC-9)
        const bb = n.renderedBoundingBox({ includeLabels: false, includeOverlays: false });
        out.push({ ...t, left: bb.x2 - 4, top: bb.y1 + 2 });
      }
      setPlaced(out);
    };
    const schedule = () => { if (frame.current == null) frame.current = requestAnimationFrame(update); };
    cy.on("render pan zoom position add remove layoutstop", schedule);
    schedule();
    return () => { cy.off("render pan zoom position add remove layoutstop", schedule); if (frame.current != null) { cancelAnimationFrame(frame.current); frame.current = null; } };
  }, [cy, key]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div className="cfg-doc-layer">
      {placed.map((p) => (
        <DocButton key={p.id} state={status[p.node]?.state ?? "none"} testid={`cfg-doc-${p.name}`} style={{ left: p.left, top: p.top }}
          onClick={(e) => {
            e.stopPropagation();
            const n = cy!.getElementById(p.id);
            const bb = n.renderedBoundingBox({});
            const box = (cy!.container() as HTMLElement).getBoundingClientRect();
            onOpen({ node: p.node, x: box.left + bb.x2 + 10, y: box.top + Math.max(bb.y1, 0), nodeLeft: box.left + bb.x1 });
          }} />
      ))}
    </div>
  );
}

export function ConfigurationScreen({ project, me, versions, environments, onReleasesChanged, onOpenDocPage, focus, onFocused }: {
  project: string; me: Json; versions: Release[]; environments: Json[]; onReleasesChanged?: () => void; onOpenDocPage?: OpenPage;
  /** A node to open once the graph is drawn (from the project's lightbox). */
  focus?: string | null; onFocused?: () => void;
}) {
  const toast = useToast();
  const scope = `project:${project}`;
  const [s, setS] = useState<Json>(null);
  const [agents, setAgents] = useState<Json[]>([]);
  const [catalogue, setCatalogue] = useState<{ name: string; description: string }[]>([]);
  const [schedules, setSchedules] = useState<Json[]>([]);
  const [containers, setContainers] = useState<Json[]>([]);
  const [creds, setCreds] = useState<number>(0);
  const [objects, setObjects] = useState<{ chosen: Json; live: Json } | null>(null);
  const loadObjects = useCallback(() => api.objectStore().then(setObjects).catch(() => {}), []);
  const [mcp, setMcp] = useState<number>(0);
  const [open, setOpen] = useState<{ id: string; x: number; y: number; nodeLeft: number } | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  const cy = useRef<Core | null>(null);
  const [graph, setGraph] = useState<Core | null>(null);
  // documents of the project and its releases: a button on each node, the document beside it
  const [docStatus, setDocStatus] = useState<Record<string, DocStatus>>({});
  const [docOpen, setDocOpen] = useState<{ node: string; x: number; y: number; nodeLeft: number } | null>(null);
  const loadDocStatus = useCallback(() => api.documentStatus().then(setDocStatus).catch(() => {}), []);
  useEffect(() => { loadDocStatus(); }, [loadDocStatus, versions]);
  useEffect(() => onKodehubEvent((e) => { if (e.type === "document.changed") loadDocStatus(); }), [loadDocStatus]);
  const docTargets = useMemo(() => [
    { id: "project", node: `projects/${project}`, name: "project" },
    ...versions.map((v) => ({ id: v._id, node: v._id, name: v.label })),
  ], [project, versions]);

  const loadSettings = useCallback(() => api.scopeSettings(scope).then(setS).catch((e) => toast("error", e.message)), [scope, toast]);
  const loadAgents = useCallback(() => api.agentTypes().then((r) => { setAgents(r.agents); setCatalogue(r.permissions); }).catch(() => {}), []);
  const loadSchedules = useCallback(() => api.schedules().then(setSchedules).catch(() => {}), []);
  const loadCounts = useCallback(() => {
    const user = me?.user?.key;
    Promise.all([api.credentials(scope).catch(() => []), user ? api.credentials(`user:${user}`).catch(() => []) : Promise.resolve([])])
      .then(([a, b]) => setCreds(a.length + b.length));
    api.agentUsers().then((a) => setMcp(a.length)).catch(() => {});
  }, [scope, me]);
  useEffect(() => {
    loadSettings(); loadAgents(); loadSchedules(); loadCounts(); loadObjects();
    api.testContainerTypes().then(setContainers).catch(() => {});
  }, [loadSettings, loadAgents, loadSchedules, loadCounts, loadObjects]);

  const caps: Record<string, number> = s?.resolved?.agent_caps?.value ?? {};
  const backupH = s?.resolved?.db_backup_hours?.value;
  const envs = useMemo(() => [...environments].sort((a, b) => (a.order ?? 0) - (b.order ?? 0)), [environments]);

  // the graph
  const { nodes, edges } = useMemo(() => {
    const nodes: CNode[] = [];
    const edges: CEdge[] = [];
    const add = (n: CNode, from?: string, label?: string, kind?: string) => { nodes.push(n); if (from) edges.push({ source: from, target: n.id, label, kind }); };
    add({ id: "project", kind: "project", label: "Project", sub: s ? `${PROJECT_SETTINGS.filter((d) => d.key !== "test_budget_pct").length} settings` : "" });
    for (const a of agents) {
      const cap = caps[a.name] ?? (a.name.startsWith("custom:") ? 1 : undefined);
      add({ id: `agent:${a.name}`, kind: "agent", label: a.name.replace(/^custom:/, ""), sub: `${a.builtin ? "" : "custom · "}cap ${cap ?? 1}`, ref: a }, "project", "agent type");
    }
    add({ id: "schedules", kind: "schedules", label: "Test schedule", sub: `${schedules.filter((x) => x.enabled).length} active` }, "project", "tests on");
    if (schedules.length <= MANY_SCHEDULES) {
      for (const x of schedules) {
        add({ id: `sched:${x._key}`, kind: "schedule", label: x.action && x.action !== "test_run" ? x.action : String(x.target).split("/").pop()!.replace(/^[^.]*\./, ""),
          sub: `${x.enabled ? "every" : "paused ·"} ${hours(x.interval_secs)}`, ref: x }, "schedules");
      }
    } else {
      // a project of many components has a schedule for each: one node per level, which
      // opens the list of its schedules, keeps the graph readable
      for (const [level, group] of scheduleGroups(schedules)) {
        add({ id: `schedgroup:${level}`, kind: "schedule_group", label: `${level} runs`,
          sub: `${group.length} schedule${group.length === 1 ? "" : "s"} · ${group.filter((x) => x.enabled).length} active`, ref: { level } }, "schedules");
      }
    }
    if (containers.length > 0 && containers.length <= 4) {
      for (const c of containers) add({ id: `ctr:${c.name}`, kind: "container", label: c.name, sub: "test container", ref: c }, "schedules", "runs in");
    } else if (containers.length > 4) {
      add({ id: "containers", kind: "containers", label: "Test containers", sub: `${containers.length} types` }, "schedules", "runs in");
    }
    add({ id: "backup", kind: "backup", label: "Backups", sub: backupH ? `every ${backupH} h` : "on demand" }, "project");
    add({ id: "storage", kind: "storage", label: "Object store", sub: objectStoreName(objects?.live?.store ?? objects?.chosen?.store) }, "project");
    add({ id: "git", kind: "git", label: "Git sync", sub: "push · pull" }, "project");
    add({ id: "credentials", kind: "credentials", label: "Credentials", sub: `${creds} stored` }, "project");
    add({ id: "mcp", kind: "mcp", label: "External agents", sub: `${mcp} (MCP)` }, "project");
    add({ id: "releases", kind: "releases", label: "Releases", sub: `${versions.length} release${versions.length === 1 ? "" : "s"}` }, "project");
    const vids = new Set(versions.map((v) => v._id));
    for (const v of [...versions].reverse()) {
      const parent = v.hotfix_of && vids.has(v.hotfix_of) ? v.hotfix_of : v.based_on && vids.has(v.based_on) ? v.based_on : null;
      add({ id: v._id, kind: "release", label: v.label, sub: `${v.name ? `${v.name} · ` : ""}${v.state}${v.current ? " · current" : ""}`, ref: v },
        parent ?? "releases", parent ? (v.hotfix_of ? "hotfix" : "next") : undefined);
    }
    envs.forEach((e, i) => {
      add({ id: `env:${e.name}`, kind: "env", label: e.name.toUpperCase(), sub: e.requires_human_approval ? "needs sign-off" : "environment", ref: e },
        i === 0 ? "releases" : `env:${envs[i - 1].name}`, i === 0 ? "deploys to" : undefined, "next");
    });
    for (const v of versions) for (const env of v.running_in ?? []) edges.push({ source: v._id, target: `env:${env}`, label: "runs in", kind: "runs_in" });
    return { nodes, edges };
  }, [s, agents, caps, schedules, containers, backupH, creds, mcp, versions, envs, objects]);

  // create once; rebuild elements when the graph changes
  useEffect(() => {
    if (!ref.current) return;
    const c = cytoscape({ container: ref.current, style: style(), wheelSensitivity: 0.25, minZoom: 0.2, maxZoom: 2.5, boxSelectionEnabled: false });
    cy.current = c;
    setGraph(c);
    (window as unknown as { __kodehubConfigCy: Core }).__kodehubConfigCy = c;
    const ro = new ResizeObserver(() => c.resize());
    ro.observe(ref.current);
    return () => { ro.disconnect(); setGraph(null); c.destroy(); };
  }, []);
  const shape = useMemo(() => nodes.map((n) => n.id).join("|") + "#" + edges.map((e) => `${e.source}>${e.target}`).join("|"), [nodes, edges]);
  const lastShape = useRef("");
  useEffect(() => {
    const c = cy.current;
    if (!c) return;
    const els = [
      ...nodes.map((n) => {
        const text = n.sub ? `${n.label}\n${n.sub}` : n.label;
        const w = Math.max(110, Math.min(190, Math.max(n.label.length, (n.sub ?? "").length) * 7 + 34));
        const v = n.ref as Release | undefined;
        const classes = [`k-${n.kind}`, n.kind === "release" && v?.state === "frozen" ? "frozen" : "", n.kind === "release" && v?.current ? "current" : "",
          n.kind === "env" && versions.some((x) => x.running_in?.includes(n.ref?.name)) ? "live" : "", open?.id === n.id ? "sel" : ""].filter(Boolean).join(" ");
        return { group: "nodes" as const, data: { id: n.id, text, color: COLOR[n.kind], w, h: n.kind === "project" ? 54 : 46, kind: n.kind }, classes };
      }),
      ...edges.map((e, i) => ({ group: "edges" as const, data: { id: `e${i}:${e.source}>${e.target}`, source: e.source, target: e.target, label: e.label ?? "" }, classes: e.kind ? `e-${e.kind}` : "" })),
    ];
    if (lastShape.current === shape) {
      c.batch(() => { for (const e of els) { const el = c.getElementById(e.data.id); if (el.nonempty()) { el.data(e.data); el.classes(e.classes); } } });
      return;
    }
    lastShape.current = shape;
    c.elements().remove();
    c.add(els as never);
    c.layout({ name: "breadthfirst", roots: ["project"], directed: true, spacingFactor: 1.05, padding: 30, animate: false,
      // runs-in and next-environment edges do not shape the tree
      edges: undefined } as never).run();
    c.fit(undefined, 30);
  }, [nodes, edges, shape, open, versions]);

  useEffect(() => {
    const c = cy.current;
    if (!c) return;
    const tap = (e: cytoscape.EventObject) => {
      const n = e.target as cytoscape.NodeSingular;
      const bb = n.renderedBoundingBox({});
      const box = (c.container() as HTMLElement).getBoundingClientRect();
      setDocOpen(null);
      setOpen({ id: n.id(), x: box.left + bb.x2 + 10, y: box.top + Math.max(bb.y1, 0), nodeLeft: box.left + bb.x1 });
    };
    const bg = (e: cytoscape.EventObject) => { if (e.target === c) { setOpen(null); setDocOpen(null); } };
    c.on("tap", "node", tap);
    c.on("tap", bg);
    return () => { c.off("tap", "node", tap); c.off("tap", bg); };
  }, []);

  // open the node asked for from elsewhere, once it is on the canvas
  useEffect(() => {
    if (!focus) return;
    const t = window.setTimeout(() => {
      const c = cy.current; const el = c?.getElementById(focus);
      if (!c || !el?.nonempty()) return;
      const bb = el.renderedBoundingBox({}); const box = (c.container() as HTMLElement).getBoundingClientRect();
      setOpen({ id: focus, x: box.left + bb.x2 + 10, y: box.top + Math.max(bb.y1, 0), nodeLeft: box.left + bb.x1 });
      onFocused?.();
    }, 120);
    return () => window.clearTimeout(t);
  }, [focus, nodes, onFocused]);

  const node = open ? nodes.find((n) => n.id === open.id) : null;
  const set = (key: string, value: Json) =>
    api.setSetting(scope, key, value).then((v) => { setS(v); toast("success", "Saved"); }).catch((e) => toast("error", e.message));
  const clear = (key: string) => api.clearSetting(scope, key).then(setS).catch((e) => toast("error", e.message));
  const editable = !!s?.can_edit;
  const close = () => setOpen(null);
  const [ontology, setOntology] = useState(false);

  return (
    <div className="screen config-screen" data-testid="configuration-screen">
      <div className="screen-head">
        <h2>{CONFIGURATION_LABEL}</h2>
        <span className="faint">how this project is built · click a node to change it · values fall back to the owner, then the app default</span>
        <span style={{ flex: 1 }} />
        <button className="btn sm" onClick={() => setOntology(true)} data-testid="open-ontology" title="Every kind of node and edge Kodehub stores, and how they connect">Ontology</button>
      </div>
      {ontology && <OntologyView admin={!!me?.principal?.is_admin} onClose={() => setOntology(false)} />}
      <div className="config-graph glass" data-testid="config-graph">
        <div className="config-canvas" ref={ref} />
        <DocButtons cy={graph} targets={docTargets} status={docStatus} onOpen={(t) => { setOpen(null); setDocOpen(t); }} />
        {editable && <AddAgentType onAdded={loadAgents} existing={agents.map((a) => String(a.name))} />}
        <div className="config-legend">
          {(["agent", "schedules", "release", "env", "credentials"] as Kind[]).map((k) => (
            <span key={k}><i className="dot" style={{ background: COLOR[k] }} />{{ agent: "agent type", schedules: "tests", release: "release", env: "environment", credentials: "access" }[k as string]}</span>
          ))}
        </div>
      </div>
      {/* testids for the node list (graph nodes are canvas-drawn) */}
      <div className="config-index" aria-label={`${CONFIGURATION_LABEL} nodes`}>
        {nodes.map((n) => (
          <button key={n.id} className="chip" data-testid={`cfg-${n.id}`} onClick={() => {
            const c = cy.current; const el = c?.getElementById(n.id);
            if (!c || !el?.nonempty()) return;
            const bb = el.renderedBoundingBox({}); const box = (c.container() as HTMLElement).getBoundingClientRect();
            setOpen({ id: n.id, x: box.left + bb.x2 + 10, y: box.top + Math.max(bb.y1, 0), nodeLeft: box.left + bb.x1 });
          }}>{n.label}</button>
        ))}
      </div>
      {docOpen && (
        <Popover x={docOpen.x} y={docOpen.y} nodeLeft={docOpen.nodeLeft} width={480} onClose={() => setDocOpen(null)} testid="cfg-overlay-doc">
          <DocBody key={docOpen.node} node={docOpen.node} heading onOpenPage={onOpenDocPage} onChanged={loadDocStatus} />
        </Popover>
      )}
      {open && node && (
        <Popover x={open.x} y={open.y} nodeLeft={open.nodeLeft} width={node.kind === "agent" || node.kind === "project" || node.kind === "schedules" ? 480 : 400} onClose={close} testid={`cfg-overlay-${node.kind}`}>
          {node.kind === "project" && (
            <>
              <div className="pop-head"><b>Project settings</b><span className="faint">{project}</span></div>
              <div className="pop-body">
                {s && PROJECT_SETTINGS.filter((d) => d.key !== "test_budget_pct" && !d.advanced).map((d) => (
                  <SettingRow key={d.key} d={d} v={s.resolved?.[d.key]} editable={editable} onSave={(v) => set(d.key, v)} onClear={() => clear(d.key)} />
                ))}
                <div className="cascade-label" style={{ marginTop: 10 }} data-testid="settings-advanced">Advanced</div>
                {s && PROJECT_SETTINGS.filter((d) => d.advanced).map((d) => (
                  <SettingRow key={d.key} d={d} v={s.resolved?.[d.key]} editable={editable} onSave={(v) => set(d.key, v)} onClear={() => clear(d.key)} />
                ))}
              </div>
            </>
          )}
          {node.kind === "agent" && (
            <AgentBody a={node.ref} catalogue={catalogue} editable={editable} cap={caps[node.ref.name]} caps={caps}
              onCap={(n) => set("agent_caps", withCap(caps, node.ref.name, n))} onSaved={loadAgents}
              runsHere={hubRunsAgent(s?.resolved?.hub_runs?.value, node.ref.name)}
              onRuns={(hub) => set("hub_runs", withHubRole(s?.resolved?.hub_runs?.value, node.ref.name, hub))}
              compute={(s?.resolved?.agent_compute?.value ?? {})[node.ref.name]}
              onCompute={(level) => {
                const all = withCompute(s?.resolved?.agent_compute?.value ?? {}, node.ref.name, level);
                return Object.keys(all).length ? set("agent_compute", all) : clear("agent_compute");
              }} />
          )}
          {node.kind === "schedules" && s && (
            <SchedulesBody s={s} editable={editable} onSave={set} onClear={clear} onReplan={() => api.replanSchedules().then(loadSchedules)} />
          )}
          {node.kind === "schedule" && <ScheduleBody x={node.ref} onChange={loadSchedules} />}
          {node.kind === "schedule_group" && (
            <div className="sched-group" data-testid={`sched-group-${node.ref.level}`} style={{ maxHeight: "60vh", overflowY: "auto" }}>
              {schedules.filter((x) => scheduleLevel(x) === node.ref.level).map((x) => <ScheduleBody key={x._key} x={x} onChange={loadSchedules} />)}
            </div>
          )}
          {(node.kind === "container" || node.kind === "containers") && (
            <>
              <div className="pop-head"><b>{node.kind === "container" ? node.label : "Test containers"}</b>
                <Help testid="help-test-container"><span className="help-p">A test container type is the fixed image a scheduled or formal test runs in, built from the layers listed here. It is shown for reference: test author agents add a type when a test needs one, and nothing here is set by hand.</span></Help>
                <Help testid="help-platforms">{PLATFORM_HELP.map((t, i) => <span key={i} className="help-p">{t}</span>)}</Help></div>
              <div className="pop-body">
                <p className="faint" style={{ marginTop: 0 }}>Tests run in these deterministic containers: no model is called while a test runs. The test author agent adds a type when a test needs one.</p>
                <p className="faint" data-testid="platform-limits">{PLATFORM_LIMITS}</p>
                {(node.kind === "container" ? [node.ref] : containers).map((c: Json) => (
                  <div key={c.name} className="pop-row-main static"><b className="mono">{c.name}</b><span className="faint">{(c.layers ?? []).join(" + ")}</span></div>
                ))}
              </div>
            </>
          )}
          {node.kind === "backup" && s && <BackupBody v={s.resolved?.db_backup_hours} editable={editable} admin={!!me?.principal?.is_admin} onSave={(v) => set("db_backup_hours", v)} />}
          {node.kind === "storage" && <ObjectStoreBody state={objects} admin={!!me?.principal?.is_admin} onChanged={setObjects} />}
          {node.kind === "git" && <GitBody s={s} editable={editable} onSave={set} onClear={clear} />}
          {node.kind === "credentials" && <Credentials project={project} me={me} onChange={loadCounts} />}
          {node.kind === "mcp" && <AgentUsers project={project} onChange={loadCounts} required={s?.resolved?.required_worker} editable={editable} onRequired={(v) => set("required_worker", v)} />}
          {node.kind === "releases" && <ReleasesBody versions={versions} onChanged={onReleasesChanged} />}
          {node.kind === "release" && <ReleaseBody v={node.ref} versions={versions} envs={envs} onChanged={onReleasesChanged} />}
          {node.kind === "env" && <EnvBody env={node.ref} envs={envs} versions={versions} onChanged={onReleasesChanged} />}
        </Popover>
      )}
    </div>
  );
}

/** Further nodes a person adds: a custom agent type (UI review 2.1). New releases are added
 *  from the Releases node. */
function AddAgentType({ onAdded, existing }: { onAdded: () => void; existing: string[] }) {
  const toast = useToast();
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const err = agentTypeNameError(name, existing);
  const add = () => api.putAgentType(`custom:${name.trim()}`, { prompt: `You are the ${name.trim()} agent.`, permissions: ["create_work_items"] })
    .then(() => { toast("success", `Added the ${name.trim()} agent type`); setName(""); setOpen(false); onAdded(); }).catch((e) => toast("error", e.message));
  return (
    <div className="config-toolbar glass">
      {!open ? <button className="btn sm" onClick={() => setOpen(true)} data-testid="add-agent-type">+ Agent type</button> : (
        <form className="row" onSubmit={(e) => { e.preventDefault(); if (name.trim() && !err) add(); }} autoComplete="off">
          <input className="input" autoFocus placeholder="e.g. policy" value={name} onChange={(e) => setName(e.target.value)} name="kh-agent-type" autoComplete="off"
            aria-invalid={!!err} data-testid="agent-type-name" />
          <button className="btn sm primary" disabled={!name.trim() || !!err} data-testid="agent-type-add">Add</button>
          <button type="button" className="btn sm ghost-btn" onClick={() => { setOpen(false); setName(""); }}>Cancel</button>
          <Help testid="help-add-agent-type"><span className="help-p">A custom agent type with its own start-up prompt and permissions (it starts with permission to create work items only; open it to change that). Its concurrency cap starts at 1. The name is letters, digits, - and _.</span></Help>
          {err && <div className="field-error" data-testid="agent-type-error" style={{ flexBasis: "100%" }}>{err}</div>}
        </form>
      )}
    </div>
  );
}

function SettingRow({ d, v, editable, onSave, onClear }: { d: SettingMeta; v: Json; editable: boolean; onSave: (v: Json) => void; onClear: () => void }) {
  const value = v?.value;
  const [draft, setDraft] = useState<string>(String(value ?? ""));
  useEffect(() => { setDraft(String(value ?? "")); }, [value]);
  const err = d.kind === "number" ? numberError(d, draft) : null;
  const bad = !!err;
  return (
    <div className="setting-row" data-testid={`setting-${d.key}`}>
      <div>
        <div className="setting-label">{d.label} <Help testid={`help-${d.key}`}>{d.help.map((p, i) => <span key={i} className="help-p">{p}</span>)}</Help></div>
        <div className="faint" style={{ fontSize: 11 }}>from {v?.source ?? "default"}</div>
      </div>
      <div className="row">
        {d.kind === "select" && (
          <select className="input" value={String(value)} disabled={!editable} onChange={(e) => onSave(e.target.value)} name={`kh-${d.key}`} autoComplete="off" data-testid={`input-${d.key}`}>
            {d.options!.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
          </select>
        )}
        {d.kind === "bool" && <input type="checkbox" checked={value === true} disabled={!editable} onChange={(e) => onSave(e.target.checked)} name={`kh-${d.key}`} data-testid={`input-${d.key}`} />}
        {d.kind === "number" && (
          <>
            <input className={`input ${bad ? "invalid" : ""}`} inputMode="decimal" value={draft} disabled={!editable} onChange={(e) => setDraft(e.target.value)}
              style={{ width: 90 }} name={`kh-${d.key}`} autoComplete="off" data-testid={`input-${d.key}`} />
            <button className="btn sm" disabled={!editable || bad || draft === String(value ?? "")} onClick={() => onSave(draft.trim() === "" ? null : Number(draft))} data-testid={`save-${d.key}`}>Save</button>
            {err && <span className="field-error" data-testid={`error-${d.key}`}>{err}</span>}
          </>
        )}
        {String(v?.source ?? "").startsWith("project:") && <button className="btn sm ghost-btn" onClick={onClear} title="Use the inherited value">Reset</button>}
      </div>
    </div>
  );
}

/** An agent type (D-062) with its start-up prompt, its permissions and its concurrency cap. */
function AgentBody({ a, catalogue, editable, cap, onCap, onSaved, compute, onCompute, runsHere, onRuns }: {
  /** This installation's own agents do this type's work (`hub_runs.agent_roles`). */
  runsHere: boolean; onRuns: (hub: boolean) => void;
  a: Json; catalogue: { name: string; description: string }[]; editable: boolean; cap: number | undefined; caps: Record<string, number>;
  /** The compute level chosen for this type (F-3): a level's name, exact amounts, or none. */
  compute?: Json; onCompute: (level: string | null) => void;
  /** Set this type's cap, or remove it (`null`: the type goes back to one at a time). */
  onCap: (n: number | null) => void; onSaved: () => void;
}) {
  const toast = useToast();
  const [draft, setDraft] = useState<{ prompt: string; permissions: string[] }>({ prompt: a.prompt ?? "", permissions: [...(a.permissions ?? [])] });
  const [capDraft, setCapDraft] = useState(String(cap ?? 1));
  const savedJson = JSON.stringify({ prompt: a.prompt ?? "", permissions: a.permissions ?? [] });
  useEffect(() => { setDraft(JSON.parse(savedJson)); }, [savedJson]);
  useEffect(() => { setCapDraft(String(cap ?? 1)); }, [cap]);
  const err = capError(capDraft);
  return (
    <>
      <div className="pop-head"><b>Agent type · {a.name.replace(/^custom:/, "")}</b>{!a.builtin && <span className="chip">custom</span>}</div>
      <div className="pop-body" data-testid={`agent-type-${a.name}`}>
        {a.description && <p className="faint" style={{ marginTop: 0 }}>{a.description}</p>}
        <div className="setting-row" data-testid="agent-cap">
          <div className="setting-label">At most this many at once <Help testid="help-agent-cap">
            <span className="help-p">How many agents of this type may work on this project at the same time. Work beyond the cap waits in the queue. Default: {a.name === "coding" ? 3 : a.name === "test_author" || a.name === "review" || a.name === "planning" ? 2 : 1}.</span>
            <span className="help-p">Raise it to finish more work in parallel (more spend at once, more merge negotiation); lower it to slow spending. 0 stops this type. Near a budget the orchestration agent lowers caps and puts them back when there is room; a person's hard limit always wins.</span>
            <span className="help-p">A type with no cap set runs one at a time. Remove cap takes the cap off this type again.</span>
          </Help></div>
          <div className="row">
            <input className={`input ${err ? "invalid" : ""}`} inputMode="numeric" style={{ width: 70 }} value={capDraft} disabled={!editable}
              onChange={(e) => setCapDraft(e.target.value)} data-testid="agent-cap-input" name="kh-agent-cap" autoComplete="off" />
            <button className="btn sm" disabled={!editable || !!err || Number(capDraft) === cap} onClick={() => onCap(Number(capDraft))} data-testid="agent-cap-save">{cap === undefined ? "Add cap" : "Save"}</button>
            {cap !== undefined && <button className="btn sm ghost-btn" disabled={!editable} onClick={() => onCap(null)} data-testid="agent-cap-remove" title="Take the cap off this agent type: it runs one at a time">Remove cap</button>}
          </div>
        </div>
        <div className="faint" style={{ fontSize: 11 }} data-testid="agent-cap-state">{cap === undefined ? "No cap set: one at a time" : `Cap: ${cap} at once`}</div>
        {err && <div className="field-error" data-testid="agent-cap-error">{err}</div>}
        {hubRoleOf(a.name) && (
          <div className="setting-row" data-testid="agent-runs">
            <div className="setting-label">Who does this work <Help testid="help-agent-runs">
              <span className="help-p">Default: this hub's own agents. The hub takes queued work of this type itself, within seconds, and runs it with the model credentials stored here.</span>
              <span className="help-p">Your own agents: the hub leaves this type's work in the queue for agents you start with the Kodehub CLI (kodehub agent start). They ask for the next work, lock what they change, and hand it in; the hub still reviews and tests it. Choose this when you run the agents on your own machines or models.</span>
              <span className="help-p">{hubRoleOf(a.name) === a.name ? "It changes this agent type only." : `This type goes with the ${hubRoleOf(a.name)} role: changing it here changes it for planning, the import agent and every custom type.`} It applies to work claimed after the change.</span>
            </Help></div>
            <select className="input" style={{ width: 300 }} disabled={!editable} value={runsHere ? "hub" : "own"}
              onChange={(e) => onRuns(e.target.value === "hub")} data-testid="agent-runs-select" name="kh-agent-runs" autoComplete="off">
              <option value="hub">This hub's own agents</option>
              <option value="own">My own agents, through the Kodehub CLI</option>
            </select>
          </div>
        )}
        <div className="setting-row" data-testid="agent-compute">
          <div className="setting-label">Compute <Help testid="help-agent-compute">
            <span className="help-p">How much processor and memory each agent of this type is given when this installation runs it in a container. Default: the small default every job gets (a tenth of a core and 128 MiB requested, no upper limit).</span>
            <span className="help-p">{COMPUTE_LEVELS.map((l) => `${l.label}: cpu ${l.cpu}, memory ${l.memory}`).join(". ")}. A chosen level is both what the agent is promised and the most it may use.</span>
            <span className="help-p">Raise it when agents of this type run out of memory or are slow on large code; lower it to fit more agents on the cluster. Exact amounts (any number of cores and any memory) are set with hosted-ops compute or the agent_compute setting. It applies to agents started after the change.</span>
          </Help></div>
          <select className="input" style={{ width: 210 }} disabled={!editable} value={typeof compute === "string" ? compute : compute ? "__exact" : ""}
            onChange={(e) => { if (e.target.value !== "__exact") onCompute(e.target.value || null); }} data-testid="agent-compute-select" name="kh-agent-compute" autoComplete="off">
            <option value="">Default (small job)</option>
            {COMPUTE_LEVELS.map((l) => <option key={l.value} value={l.value}>{l.label} · {l.cpu} cpu · {l.memory}</option>)}
            {compute && typeof compute !== "string" && <option value="__exact">Exact · {String(compute.cpu)} cpu · {String(compute.memory)}</option>}
          </select>
        </div>
        <label className="label">Start-up prompt{a.builtin ? " (added to the built-in role prompt)" : ""} <Help testid="help-agent-prompt"><span className="help-p">Instructions every agent of this type reads before it starts a task in this project. Default: empty{a.builtin ? " (the built-in role prompt alone)" : ""}. Use it for house rules such as naming, libraries to prefer or things never to do. It never widens what the type is permitted to do.</span></Help></label>
        <textarea className="textarea" value={draft.prompt} disabled={!editable} onChange={(e) => setDraft({ ...draft, prompt: e.target.value })} name="kh-agent-prompt" autoComplete="off" data-testid="agent-prompt" />
        <label className="label">Permissions <Help testid="help-agent-permissions"><span className="help-p">What this agent type may do in this project. Whatever is allowed here, an agent never reviews its own work, and review and test writing stay with their own agents.</span></Help></label>
        <div className="perm-grid">
          {catalogue.map((p) => (
            <label key={p.name} className="row" style={{ fontSize: 12, gap: 6 }} title={p.description}>
              <input type="checkbox" disabled={!editable} checked={draft.permissions.includes(p.name)}
                onChange={(e) => setDraft({ ...draft, permissions: e.target.checked ? [...draft.permissions, p.name] : draft.permissions.filter((x) => x !== p.name) })} />
              <span className="mono">{p.name}</span>
            </label>
          ))}
        </div>
      </div>
      {editable && (
        <div className="pop-foot"><span className="spacer" />
          <button className="btn sm primary" data-testid={`save-agent-${a.name}`} onClick={() => api.putAgentType(a.name, draft)
            .then(() => { toast("success", `${a.name} saved`); onSaved(); }).catch((e) => toast("error", e.message))}>Save prompt and permissions</button>
        </div>
      )}
    </>
  );
}

/** The test cadence as rows (level + interval + unit) instead of a JSON string (UI review 1.6). */
function SchedulesBody({ s, editable, onSave, onClear, onReplan }: {
  s: Json; editable: boolean; onSave: (k: string, v: Json) => Promise<void>; onClear: (k: string) => void; onReplan: () => void;
}) {
  const stored = s.resolved?.test_cadence;
  const [rows, setRows] = useState<CadenceRow[]>(() => cadenceRows(stored?.value));
  // reset the rows only when the stored cadence really changes (any settings reload hands over
  // a new object, and must not throw away an edit in progress)
  const storedJson = JSON.stringify(stored?.value ?? null);
  useEffect(() => { setRows(cadenceRows(JSON.parse(storedJson))); }, [storedJson]);
  const { error } = cadenceValue(rows);
  const unused = CADENCE_LEVELS.filter((l) => !rows.some((r) => r.level === l));
  const upd = (i: number, p: Partial<CadenceRow>) => setRows(rows.map((r, j) => (j === i ? { ...r, ...p } : r)));
  const budget = PROJECT_SETTINGS.find((d) => d.key === "test_budget_pct")!;
  return (
    <>
      <div className="pop-head"><b>Test schedule</b><span className="faint">from {stored?.source ?? "default"}</span></div>
      <div className="pop-body">
        <div className="setting-label" style={{ marginBottom: 6 }}>Test cadence <Help testid="help-test_cadence">
          <span className="help-p">How often the formal tests of each level run again on their own. Only nodes that are ready for test or live are scheduled. Code can run "when it lands" (as each change is accepted).</span>
          <span className="help-p">Defaults: code when it lands, components every 2 h, containers every 4 h, contexts every 12 h, the full project every 24 h. Removing a row returns that level to its default. A component, container or context row can be set to off: that level then has no timer of its own (the full-project run still tests everything beneath it). The daily full-project run is always kept.</span>
          <span className="help-p">Shorter intervals catch regressions sooner but use more of the cluster (see the share below).</span>
        </Help></div>
        <div className="rows-editor" data-testid="cadence-rows">
          {rows.map((r, i) => (
            <div key={r.level} className="row" data-testid={`cadence-${r.level}`}>
              <select className="input" value={r.level} disabled={!editable} onChange={(e) => upd(i, { level: e.target.value as CadenceRow["level"], onLanding: false, off: false })} name={`kh-cad-level-${i}`}>
                {[r.level, ...unused].map((l) => <option key={l} value={l}>{l}</option>)}
              </select>
              {r.level === "code" && (
                <label className="row" style={{ gap: 4, fontSize: 12 }}><input type="checkbox" checked={!!r.onLanding} disabled={!editable} onChange={(e) => upd(i, { onLanding: e.target.checked })} /> when it lands</label>
              )}
              {canBeOff(r.level) && (
                <label className="row" style={{ gap: 4, fontSize: 12 }}><input type="checkbox" checked={!!r.off} disabled={!editable} onChange={(e) => upd(i, { off: e.target.checked })} data-testid={`cadence-${r.level}-off`} /> off</label>
              )}
              {!(r.level === "code" && r.onLanding) && !(r.off && canBeOff(r.level)) && (
                <>
                  <span className="faint">every</span>
                  <input className="input" inputMode="decimal" style={{ width: 70 }} value={r.every} disabled={!editable} onChange={(e) => upd(i, { every: e.target.value })} data-testid={`cadence-${r.level}-every`} name={`kh-cad-every-${i}`} autoComplete="off" />
                  <select className="input" value={r.unit} disabled={!editable} onChange={(e) => upd(i, { unit: e.target.value })} data-testid={`cadence-${r.level}-unit`} name={`kh-cad-unit-${i}`}>
                    {UNITS.map((u) => <option key={u.value} value={u.value}>{u.value}</option>)}
                  </select>
                </>
              )}
              <span className="spacer" />
              <button className="btn sm ghost-btn" disabled={!editable} onClick={() => setRows(rows.filter((_, j) => j !== i))} aria-label={`Remove ${r.level}`} data-testid={`cadence-${r.level}-remove`}>Remove</button>
            </div>
          ))}
          {error && <div className="field-error" data-testid="cadence-error">{error}</div>}
          <div className="row">
            {unused.length > 0 && <button className="btn sm" disabled={!editable} data-testid="cadence-add"
              onClick={() => setRows([...rows, { level: unused[0], every: "1", unit: "hours", onLanding: unused[0] === "code" }])}>+ Add a level</button>}
            <span className="spacer" />
            {String(stored?.source ?? "").startsWith("project:") && <button className="btn sm ghost-btn" onClick={() => onClear("test_cadence")}>Reset</button>}
            <button className="btn sm primary" disabled={!editable || !!error} data-testid="cadence-save" onClick={() => onSave("test_cadence", cadenceValue(rows).value).then(onReplan)}>Save cadence</button>
          </div>
        </div>
        <SettingRow d={budget} v={s.resolved?.test_budget_pct} editable={editable} onSave={(v) => onSave("test_budget_pct", v)} onClear={() => onClear("test_budget_pct")} />
      </div>
      <div className="pop-foot"><span className="faint">Saving re-plans the schedules.</span><span className="spacer" /><button className="btn sm" onClick={onReplan} data-testid="replan-schedules">Re-plan now</button></div>
    </>
  );
}

function ScheduleBody({ x, onChange }: { x: Json; onChange: () => void }) {
  const toast = useToast();
  return (
    <>
      <div className="pop-head"><b className="mono">{x.target}</b><span className={`badge ${x.enabled ? "pass" : ""}`}>{x.enabled ? "on" : "off"}</span>
        <Help testid="help-schedule"><span className="help-p">One planned, repeating run. The interval comes from the test cadence on the Test schedule node; change it there. Default: on. Pause stops this one schedule until you resume it; the daily full-project run cannot be paused. Test now queues one run at once without changing the schedule.</span></Help></div>
      <div className="pop-body" data-testid={`sched-${x.target}`}>
        <div className="faint">every {hours(x.interval_secs)} · next {x.next_due ? relTime(x.next_due) : "—"}{x.always ? " · always kept" : ""}</div>
        {!x.enabled && x.disabled_reason && <div className="faint" data-testid="sched-off-reason">Off: {x.disabled_reason === "paused" ? "paused by a person" : x.disabled_reason}</div>}
        {x.waiting_since && <div className="field-error" data-testid="sched-waiting">Its last run was queued {relTime(x.waiting_since)} and still waits: nothing has taken it. Where this installation does not run the project's tests, a worker of the project takes the run, or reports a full set of results from outside. No further run is queued while it waits ({x.skipped ?? 0} not queued so far).</div>}
      </div>
      <div className="pop-foot">
        {!x.always && <button className="btn sm ghost-btn" onClick={() => api.setScheduleEnabled(x._key, !x.enabled).then(onChange)}>{x.enabled ? "Pause" : "Resume"}</button>}
        <span className="spacer" />
        {(x.action === "test_run" || !x.action) && <button className="btn sm" onClick={() => api.testNow(x.target).then(() => toast("success", "Test run queued"))}>Test now</button>}
      </div>
    </>
  );
}

/** Backups (H-30): how often, and where a backup of the whole hub (database and object store)
 *  goes. The schedule of kind `backup` drives both; the destination is one choice for the whole
 *  installation, made by the system admin. */
function BackupBody({ v, editable, admin, onSave }: { v: Json; editable: boolean; admin: boolean; onSave: (v: Json) => void }) {
  const toast = useToast();
  const [draft, setDraft] = useState(String(v?.value ?? 24));
  useEffect(() => { setDraft(String(v?.value ?? 24)); }, [v?.value]);
  const n = Number(draft);
  const [status, setStatus] = useState<{ destination: Json; last_hub_backup: Json | null } | null>(null);
  const [kind, setKind] = useState("storage");
  const [path, setPath] = useState("");
  const [endpoint, setEndpoint] = useState("");
  const [bucket, setBucket] = useState("");
  const [prefix, setPrefix] = useState("");
  const [region, setRegion] = useState("");
  const [accessKey, setAccessKey] = useState("");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const show = useCallback((st: { destination: Json; last_hub_backup: Json | null }) => {
    setStatus(st);
    const d = st.destination ?? {};
    setKind(d.kind ?? "storage"); setPath(d.path ?? ""); setEndpoint(d.endpoint ?? ""); setBucket(d.bucket ?? "");
    setPrefix(d.prefix ?? ""); setRegion(d.region ?? ""); setAccessKey(d.access_key ?? ""); setSecret("");
  }, []);
  useEffect(() => { api.backupStatus().then(show).catch(() => {}); }, [show]);
  const value: Json = kind === "folder" ? { kind, path: path.trim() }
    : kind === "s3" ? { kind, endpoint: endpoint.trim(), bucket: bucket.trim(), prefix: prefix.trim(), region: region.trim(), access_key: accessKey.trim(), secret_key: secret }
    : { kind: "storage" };
  const incomplete = kind === "folder" ? !path.trim().startsWith("/") : kind === "s3" ? !endpoint.trim() || !bucket.trim() || !accessKey.trim() || !secret : false;
  const saveDestination = () => {
    setBusy(true);
    api.setSetting("app", "backup_destination", value)
      .then(() => api.backupStatus()).then((st) => { show(st); toast("success", "Saved"); })
      .catch((e) => toast("error", e.message)).finally(() => setBusy(false));
  };
  const last = status?.last_hub_backup;
  const whole = status?.destination?.kind === "folder" || status?.destination?.kind === "s3";
  return (
    <>
      <div className="pop-head"><b>Backups</b><span className="faint">from {v?.source ?? "default"}</span></div>
      <div className="pop-body">
        <div className="setting-row">
          <div className="setting-label">Back up every (hours) <Help testid="help-db_backup_hours"><span className="help-p">How often this project's graph is copied into storage, so it survives the loss of the database. Default: every 24 hours. 0 turns scheduled backups off (you can still back up by hand).</span></Help></div>
          <div className="row">
            <input className="input" inputMode="decimal" style={{ width: 70 }} value={draft} disabled={!editable} onChange={(e) => setDraft(e.target.value)} name="kh-backup" autoComplete="off" data-testid="input-db_backup_hours" />
            <button className="btn sm" disabled={!editable || !(n >= 0) || draft.trim() === ""} onClick={() => onSave(n)} data-testid="save-db_backup_hours">Save</button>
          </div>
        </div>
        <div className="cascade-label" style={{ marginTop: 10 }}>Where whole-hub backups go <Help testid="help-backup_destination">
          <span className="help-p">A whole-hub backup is a copy of the entire database and every stored object, enough to rebuild this hub on an empty installation with the command kodehub restore. Default: none; only each project's graph is copied into the object store.</span>
          <span className="help-p">Choose a folder on the hub's disk or an S3-compatible store and the backup schedule above writes a whole-hub backup there as well, each in its own dated folder. One choice for the whole installation, made by the system admin. The secret key is stored encrypted and never shown again.</span>
        </Help></div>
        <div className="setting-row" data-testid="backup-destination">
          <select className="input" value={kind} disabled={!admin} onChange={(e) => setKind(e.target.value)} name="kh-backup-kind" autoComplete="off" data-testid="backup-destination-kind">
            <option value="storage">Nowhere (project graphs only)</option>
            <option value="folder">A folder on the hub</option>
            <option value="s3">An S3-compatible store</option>
          </select>
        </div>
        {kind === "folder" && (
          <input className="input" placeholder="/var/backups/kodehub" value={path} disabled={!admin} onChange={(e) => setPath(e.target.value)} name="kh-backup-path" autoComplete="off" data-testid="backup-destination-path" />
        )}
        {kind === "s3" && (
          <div className="col" style={{ gap: 6 }}>
            <input className="input" placeholder="Endpoint, e.g. https://s3.example.com" value={endpoint} disabled={!admin} onChange={(e) => setEndpoint(e.target.value)} name="kh-backup-endpoint" autoComplete="off" data-testid="backup-destination-endpoint" />
            <input className="input" placeholder="Bucket" value={bucket} disabled={!admin} onChange={(e) => setBucket(e.target.value)} name="kh-backup-bucket" autoComplete="off" data-testid="backup-destination-bucket" />
            <input className="input" placeholder="Folder inside the bucket (optional)" value={prefix} disabled={!admin} onChange={(e) => setPrefix(e.target.value)} name="kh-backup-prefix" autoComplete="off" />
            <input className="input" placeholder="Region (optional)" value={region} disabled={!admin} onChange={(e) => setRegion(e.target.value)} name="kh-backup-region" autoComplete="off" />
            <input className="input" placeholder="Access key" value={accessKey} disabled={!admin} onChange={(e) => setAccessKey(e.target.value)} name="kh-backup-access-key" autoComplete="off" data-testid="backup-destination-access-key" />
            <input className="input secret" type="text" autoCorrect="off" autoCapitalize="off" spellCheck={false} placeholder={status?.destination?.has_secret ? "Secret key (stored; enter it again to save)" : "Secret key"} value={secret} disabled={!admin} onChange={(e) => setSecret(e.target.value)} name="kh-backup-secret-key" autoComplete="off" data-testid="backup-destination-secret" />
          </div>
        )}
        <div className="row" style={{ marginTop: 6 }}>
          {!admin && <span className="faint" data-testid="backup-destination-admin-only">Only the system admin changes this.</span>}
          <span className="spacer" />
          <button className="btn sm" disabled={!admin || busy || incomplete} onClick={saveDestination} data-testid="save-backup_destination">Save</button>
        </div>
        <div className="faint" style={{ fontSize: 11.5, marginTop: 6 }} data-testid="last-hub-backup">
          {last ? `Last whole-hub backup: ${relTime(last.at)}, to ${last.where} (${last.collections} collections, ${last.objects} objects)` : "No whole-hub backup has been made yet."}
        </div>
      </div>
      <div className="pop-foot"><span className="spacer" />
        {admin && whole && (
          <button className="btn sm" disabled={busy} data-testid="hub-backup-now" onClick={() => {
            setBusy(true);
            api.hubBackup().then((b) => { toast("success", `Whole hub backed up to ${b.where}`); return api.backupStatus().then(setStatus); })
              .catch((e) => toast("error", e.message)).finally(() => setBusy(false));
          }}>Back up the whole hub now</button>
        )}
        <button className="btn sm" onClick={() => api.backup().then((b) => toast("success", `Backed up (${Math.round(b.bytes / 1024)} KB)`)).catch((e) => toast("error", e.message))}>Back up now</button>
      </div>
    </>
  );
}

const OBJECT_STORES = [
  { value: "local", label: "This hub's own disk" },
  { value: "seaweedfs", label: "The object store in this cluster (SeaweedFS)" },
  { value: "s3", label: "Your own S3 bucket" },
] as const;

/** A short name for where objects are kept (`deployed` = as the storage service was started). */
function objectStoreName(store?: string) {
  return store === "seaweedfs" ? "in this cluster" : store === "s3" ? "your S3 bucket" : "this hub's disk";
}

/** Where the installation keeps built artifacts, large source files and backups (build spec A7).
 *  One choice for the whole installation, made by the system admin; the storage service follows
 *  while it runs. */
function ObjectStoreBody({ state, admin, onChanged }: { state: { chosen: Json; live: Json } | null; admin: boolean; onChanged: (s: { chosen: Json; live: Json }) => void }) {
  const toast = useToast();
  const chosen = state?.chosen;
  const live = state?.live;
  const [store, setStore] = useState<string>(chosen?.store ?? "local");
  const [url, setUrl] = useState<string>(chosen?.url ?? "");
  const [bucket, setBucket] = useState<string>(chosen?.bucket ?? "");
  const [region, setRegion] = useState<string>(chosen?.region ?? "");
  const [accessKey, setAccessKey] = useState<string>(chosen?.access_key ?? "");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    setStore(chosen?.store ?? "local"); setUrl(chosen?.url ?? ""); setBucket(chosen?.bucket ?? "");
    setRegion(chosen?.region ?? ""); setAccessKey(chosen?.access_key ?? ""); setSecret("");
  }, [chosen?.store, chosen?.url, chosen?.bucket, chosen?.region, chosen?.access_key]);
  const offered = (v: string) => live?.choices?.[v] !== false;
  const keepsSecret = store === "s3" && chosen?.store === "s3" && chosen?.has_secret && accessKey === chosen?.access_key;
  const incomplete = store === "s3" && (!url.trim() || !bucket.trim() || !accessKey.trim() || (!secret && !keepsSecret));
  const save = () => {
    setBusy(true); setError("");
    const body: Json = store === "s3" ? { store, url: url.trim(), bucket: bucket.trim(), region: region.trim(), access_key: accessKey.trim(), ...(secret ? { secret_key: secret } : {}) } : { store };
    api.setObjectStore(body)
      .then((r) => { onChanged(r); setSecret(""); toast("success", `Objects are now kept in ${objectStoreName(r.live?.store)}`); })
      .catch((e) => { setError(e.message); toast("error", e.message); })
      .finally(() => setBusy(false));
  };
  return (
    <>
      <div className="pop-head"><b>Object store</b>
        <Help testid="help-object_store">
          <span className="help-p">Built artifacts, large source files and backups are kept in an object store; the graph holds only their hash and where they are. Default: this hub's own disk.</span>
          <span className="help-p">Choose the object store that runs in this cluster (SeaweedFS), or your own S3 bucket: any S3-compatible store, with its endpoint, bucket and keys. The secret key is stored encrypted and never shown again.</span>
          <span className="help-p">The change takes effect at once, with no restart. It applies to the whole installation, so only the system admin can make it. It moves nothing: what is already stored stays where it is (and is still read from this hub's disk or the cluster's store), so choose before a project grows.</span>
        </Help>
      </div>
      <div className="pop-body" data-testid="object-store">
        <p className="faint" style={{ marginTop: 0 }} data-testid="object-store-live">
          {live?.service === false ? "This hub runs without a storage service: objects stay in its own directory."
            : live?.error ? `The storage service does not answer: ${live.error}`
            : <>In use now: <b>{objectStoreName(live?.store)}</b>{live?.bucket ? <> · bucket <span className="mono">{live.bucket}</span></> : null}</>}
        </p>
        <div className="setting-row">
          <div className="setting-label">Keep objects in <Help testid="help-object-store-select"><span className="help-p">Where built artifacts, large files, document images and backups go from now on. Default: this hub's own disk, which needs nothing else. Choose the object store in this cluster (SeaweedFS) when the hub's disk is too small or objects should survive the hub's volume; choose your own S3 bucket to keep them outside the cluster. Nothing already stored is moved.</span></Help></div>
          <select className="input" value={store} disabled={!admin || busy} onChange={(e) => setStore(e.target.value)} name="kh-object-store" data-testid="object-store-select">
            {OBJECT_STORES.map((o) => <option key={o.value} value={o.value} disabled={!offered(o.value)}>{o.label}{offered(o.value) ? "" : " (not deployed)"}</option>)}
          </select>
        </div>
        {store === "s3" && (
          <div className="col" style={{ gap: 6, marginTop: 8 }} data-testid="object-store-s3">
            <div className="row faint" style={{ gap: 14, flexWrap: "wrap" }}>
              <span>Endpoint <Help testid="help-object-store-url"><span className="help-p">The address of the S3 service, such as https://s3.eu-west-1.amazonaws.com, or the address of any S3-compatible store (MinIO, SeaweedFS, Cloudflare R2). No default: it is required for your own bucket. It is checked when you save.</span></Help></span>
              <span>Bucket <Help testid="help-object-store-bucket"><span className="help-p">The bucket objects are written to. It must exist already and the keys must be allowed to read, write and delete in it. No default. Use a bucket of its own for Kodehub: every object's name starts with the project it belongs to.</span></Help></span>
              <span>Region <Help testid="help-object-store-region"><span className="help-p">The region requests are signed for. Default when left empty: us-east-1, which most S3-compatible stores also accept. Set it to the bucket's own region for Amazon S3 (for example eu-west-1), or requests are refused.</span></Help></span>
              <span>Keys <Help testid="help-object-store-keys"><span className="help-p">The access key and the secret key of an account that may use the bucket. The secret key is stored encrypted and never shown again; leave its field empty to keep the stored one while you change something else. Change both when the keys are rotated.</span></Help></span>
            </div>
            <input className="input" placeholder="Endpoint URL, such as https://s3.eu-west-1.amazonaws.com" value={url} disabled={!admin || busy} onChange={(e) => setUrl(e.target.value)} name="kh-s3-url" autoComplete="off" data-testid="object-store-url" />
            <div className="row">
              <input className="input" placeholder="Bucket" value={bucket} disabled={!admin || busy} onChange={(e) => setBucket(e.target.value)} name="kh-s3-bucket" autoComplete="off" data-testid="object-store-bucket" />
              <input className="input" placeholder="Region (us-east-1)" style={{ width: 150 }} value={region} disabled={!admin || busy} onChange={(e) => setRegion(e.target.value)} name="kh-s3-region" autoComplete="off" data-testid="object-store-region" />
            </div>
            <input className="input" placeholder="Access key" value={accessKey} disabled={!admin || busy} onChange={(e) => setAccessKey(e.target.value)} name="kh-s3-access-key" autoComplete="off" autoCorrect="off" autoCapitalize="off" spellCheck={false} data-testid="object-store-access-key" />
            <input className="input secret" type="text" name="kh-s3-secret" autoComplete="off" autoCorrect="off" autoCapitalize="off" spellCheck={false}
              data-1p-ignore="true" data-lpignore="true" data-form-type="other" placeholder={keepsSecret ? "Secret key (stored; leave empty to keep it)" : "Secret key"}
              value={secret} disabled={!admin || busy} onChange={(e) => setSecret(e.target.value)} data-testid="object-store-secret" />
          </div>
        )}
        {error && <p style={{ color: "#f87171", marginBottom: 0 }} data-testid="object-store-error">{error}</p>}
        {!admin && <p className="faint" style={{ marginBottom: 0 }} data-testid="object-store-readonly">Only the system admin can change this: it applies to the whole installation.</p>}
      </div>
      <div className="pop-foot"><span className="spacer" />
        <button className="btn sm primary" disabled={!admin || busy || incomplete} onClick={save} data-testid="object-store-save">{busy ? "Checking…" : "Save"}</button>
      </div>
    </>
  );
}

/** The six granularity levels of the Git sync, coarse to fine (build spec C-9). Syncing on
 *  every change is not offered (C-12). */
export const GIT_SYNC_LEVELS: { value: string; label: string }[] = [
  { value: "major_release", label: "Major releases (1.0.0, 2.0.0)" },
  { value: "minor_release", label: "Minor releases (1.1.0, 1.2.0)" },
  { value: "release", label: "Every release, patches included (default)" },
  { value: "context", label: "Each context, when it is complete" },
  { value: "container", label: "Each container, when it is complete" },
  { value: "timer", label: "On a timer (not recommended)" },
];

function GitBody({ s, editable, onSave, onClear }: { s: Json; editable: boolean; onSave: (key: string, v: Json) => void; onClear: (key: string) => void }) {
  const level = String(s?.resolved?.git_sync_granularity?.value ?? "release");
  const minutes = Number(s?.resolved?.git_sync_timer_minutes?.value ?? 15);
  const remote = s?.resolved?.git_sync_remote?.value ?? null;
  const [draftMinutes, setDraftMinutes] = useState(String(minutes));
  const [url, setUrl] = useState(remote?.repo_url ?? "");
  const [branch, setBranch] = useState(remote?.branch ?? "main");
  const [plan, setPlan] = useState<Json | null>(null);
  useEffect(() => { setDraftMinutes(String(minutes)); }, [minutes]);
  useEffect(() => { setUrl(remote?.repo_url ?? ""); setBranch(remote?.branch ?? "main"); }, [remote?.repo_url, remote?.branch]);
  useEffect(() => { api.syncPlan().then(setPlan).catch(() => setPlan(null)); }, [level, minutes]);
  const urlProblem = gitRemoteProblem(url);
  const m = Number(draftMinutes);
  const badMinutes = !Number.isInteger(m) || m < 15 || m % 15 !== 0;
  const last = (plan?.state?.pushes ?? []).slice(-1)[0];
  const lastPull = (plan?.state?.pulled ?? []).slice(-1)[0];
  return (
    <>
      <div className="pop-head"><b>Git sync</b><Help testid="help-git">
        <span className="help-p">Kodehub is the source of truth, and the Kodehub CLI keeps a Git repository in step with it, in both directions. The CLI runs on your machine: Kodehub's servers never reach into Git.</span>
        <span className="help-p">Push: one sync is one Git commit, and nothing is synced before it is complete. A release is synced once it is frozen, built, and every test and use case passes, and its commit is tagged with the release label. Default: every release, patches included.</span>
        <span className="help-p">Pull: a commit made in Git becomes a work item, labelled with the release it was made against. Kodehub does not overwrite its own code: an agent applies, adapts or rejects the change, and its tests must pass.</span>
        <span className="help-p">Run it with: kodehub sync run (once), or kodehub sync run --watch (keeps going; this is what runs the timer). Bring an existing repository in once with: kodehub import &lt;directory or repository&gt;.</span>
      </Help></div>
      <div className="pop-body" data-testid="git">
        <div className="setting-row" data-testid="setting-git_sync_granularity">
          <div className="setting-label">Sync to Git <Help testid="help-git_sync_granularity"><span className="help-p">How much work makes one Git commit. Default: every release, patches included, once the release is frozen, built and all its tests and use cases pass. Choose major or minor releases for a quieter history; choose a context or a container to see finished parts in Git before the release is done. The timer is not recommended.</span></Help></div>
          <select className="input" value={level} disabled={!editable} onChange={(e) => onSave("git_sync_granularity", e.target.value)} name="kh-git-sync-granularity" autoComplete="off" data-testid="input-git_sync_granularity">
            {GIT_SYNC_LEVELS.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
          </select>
        </div>
        {level === "timer" && (
          <>
            <p data-testid="git-sync-timer-warning" style={{ color: "#fbbf24", margin: "8px 0" }}>Not recommended. Timer commits are not named releases or features, and say little about the work. Choose a release, a context or a container instead.</p>
            <div className="setting-row" data-testid="setting-git_sync_timer_minutes">
              <div className="setting-label">Every (minutes) <Help testid="help-git_sync_timer_minutes"><span className="help-p">How often the timer commits what changed since its last run. Default: 15, which is also the minimum; the value goes in steps of 15 (15, 30, 45 …). Raise it when the commits are too many to read. It applies only while Sync to Git is set to the timer.</span></Help></div>
              <div className="row">
                <input className={`input ${badMinutes ? "invalid" : ""}`} inputMode="numeric" style={{ width: 70 }} value={draftMinutes} disabled={!editable} onChange={(e) => setDraftMinutes(e.target.value)} name="kh-git-sync-minutes" autoComplete="off" data-testid="input-git_sync_timer_minutes" />
                <button className="btn sm" disabled={!editable || badMinutes || m === minutes} onClick={() => onSave("git_sync_timer_minutes", m)} data-testid="save-git_sync_timer_minutes">Save</button>
              </div>
            </div>
            {badMinutes && <p className="faint" data-testid="git-sync-timer-error" style={{ color: "#f87171" }}>15-minute steps, and 15 is the minimum: 15, 30, 45, …</p>}
          </>
        )}
        <div className="cascade-label" style={{ marginTop: 10 }}>Repository <Help testid="help-git_sync_remote"><span className="help-p">The address of the Git repository the CLI pushes to and pulls from, such as https://github.com/you/repo.git or git@github.com:you/repo.git. Default: empty, and then nothing is synced. No password or token goes here: the CLI uses the Git credentials of the machine it runs on. Change it when the repository moves.</span></Help>
          <span style={{ marginLeft: 12 }}>Branch <Help testid="help-git_sync_branch"><span className="help-p">The branch of that repository Kodehub's commits go to, and where commits made in Git are looked for. Default: main. Change it only when the repository keeps its released code on another branch; Kodehub has one stream and uses one branch.</span></Help></span></div>
        <div className="row">
          <input className={`input ${urlProblem ? "invalid" : ""}`} placeholder="https://github.com/you/repo.git" value={url} disabled={!editable} onChange={(e) => setUrl(e.target.value)} name="kh-git-sync-remote" autoComplete="off" data-testid="input-git_sync_remote" />
          <input className="input" style={{ width: 90 }} placeholder="main" value={branch} disabled={!editable} onChange={(e) => setBranch(e.target.value)} name="kh-git-sync-branch" autoComplete="off" data-testid="input-git_sync_branch" />
          <button className="btn sm" disabled={!editable || !!urlProblem || (url.trim() === (remote?.repo_url ?? "") && branch.trim() === (remote?.branch ?? "main"))}
            onClick={() => (url.trim() ? onSave("git_sync_remote", { repo_url: url.trim(), branch: branch.trim() || "main" }) : onClear("git_sync_remote"))} data-testid="save-git_sync_remote">Save</button>
        </div>
        {urlProblem && <p className="faint" data-testid="git-sync-remote-error" style={{ color: "#f87171" }}>{urlProblem}</p>}
        <p className="faint" style={{ marginBottom: 0 }}>No password or token goes here: the CLI uses the Git credentials of the machine it runs on.</p>
        <div className="cascade-label" style={{ marginTop: 10 }}>Status</div>
        <div data-testid="git-sync-status">
          {(plan?.push ?? []).map((p: Json, i: number) => <div key={`r${i}`} className="pop-row-main static"><b>Ready</b><span className="faint">{p.kind === "release" ? `release ${p.label}` : p.kind === "timer" ? "timer run" : `${p.kind} ${p.name}`}</span></div>)}
          {(plan?.waiting ?? []).map((w: Json, i: number) => <div key={`w${i}`} className="pop-row-main static"><b>Waiting</b><span className="faint">{w.label ?? w.name ?? w.kind}: {w.reason}</span></div>)}
          <div className="pop-row-main static"><b>Last push</b><span className="faint" data-testid="git-sync-last-push">{last ? `${last.kind === "release" ? `release ${last.label}` : last.kind === "timer" ? "timer run" : `${last.kind} ${last.name ?? ""}`.trim()}, commit ${String(last.commit).slice(0, 8)}, ${last.at}` : "never"}</span></div>
          <div className="pop-row-main static"><b>Last change from Git</b><span className="faint" data-testid="git-sync-last-pull">{lastPull ? `commit ${String(lastPull.commit).slice(0, 8)} against release ${lastPull.based_on_release}, work item ${lastPull.work_item}` : "none"}</span></div>
        </div>
        <p className="faint mono" style={{ marginBottom: 0 }} data-testid="git-sync-command">kodehub sync run --watch</p>
      </div>
    </>
  );
}

/** Secrets are typed into a masked text field, not `type=password`: browsers offer to save a
 *  password field as a sign-in password (UI review 1.1). */
function Credentials({ project, me, onChange }: { project: string; me: Json; onChange: () => void }) {
  const toast = useToast();
  const user = me?.user?.key;
  const [mine, setMine] = useState<Json[]>([]);
  const [proj, setProj] = useState<Json[]>([]);
  const [kind, setKind] = useState("api_key");
  const [where, setWhere] = useState<"project" | "user">("project");
  const [secret, setSecret] = useState("");
  const load = () => {
    if (user) api.credentials(`user:${user}`).then(setMine).catch(() => {});
    api.credentials(`project:${project}`).then(setProj).catch(() => {});
    onChange();
  };
  useEffect(() => { load(); }, [project, user]); // eslint-disable-line react-hooks/exhaustive-deps
  const save = async () => {
    try {
      await api.putCredential({ scope: where === "user" ? `user:${user}` : `project:${project}`, provider: kind === "git_token" ? "git" : "anthropic", kind, secret });
      setSecret("");
      toast("success", "Stored encrypted");
      load();
    } catch (e) { toast("error", (e as Error).message); }
  };
  return (
    <>
      <div className="pop-head"><b>Credentials</b><Help testid="help-credentials"><span className="help-p">Model and Git credentials. Stored encrypted; never shown again, never logged. Agents receive them only for the duration of a task. A credential on this project wins over one on your account.</span></Help></div>
      <div className="pop-body" data-testid="credentials">
        {[...proj, ...mine].map((c) => (
          <div key={c.id} className="row"><span className="chip">{c.kind.replace("_", " ")}</span><span className="faint">{c.scope} · …{c.fingerprint}</span><span className="spacer" />
            <button className="btn sm ghost-btn" onClick={() => api.deleteCredential(c.id).then(load)}>Remove</button></div>
        ))}
        <form className="cred-form" autoComplete="off" onSubmit={(e) => { e.preventDefault(); if (secret) save(); }}>
          <div className="row faint" style={{ gap: 14 }}>
            <span>Kind <Help testid="help-credential-kind"><span className="help-p">What the secret is. An Anthropic API key is what agents use to call the model (organizations and their projects accept only this). A Claude subscription token is personal: your account only, your own projects only, and only ever given to the Claude Code CLI. A Git access token lets agents' containers reach a private repository. Default: API key.</span></Help></span>
            <span>Kept on <Help testid="help-credential-scope"><span className="help-p">Which layer holds the secret. Default: this project, so only this project's agents use it. Choose my account to use one secret for every project you own; a credential on the project wins over one on your account. A subscription token is always kept on your account.</span></Help></span>
            <span>Secret <Help testid="help-credential-secret"><span className="help-p">Paste the key or token itself. It is encrypted before it is stored, never shown again (only its last characters, to recognise it), never logged and never written to the graph in plain text. To change it, store a new one of the same kind in the same place; Remove deletes it.</span></Help></span>
          </div>
          <div className="row">
            <select className="input" value={kind} name="kh-cred-kind" onChange={(e) => { setKind(e.target.value); if (e.target.value === "subscription_token") setWhere("user"); }}>
              <option value="api_key">Anthropic API key</option>
              <option value="subscription_token">Claude subscription token (personal)</option>
              <option value="git_token">Git access token</option>
            </select>
            <select className="input" value={where} name="kh-cred-scope" onChange={(e) => setWhere(e.target.value as "project" | "user")} disabled={kind === "subscription_token"}>
              <option value="project">this project</option>
              <option value="user">my account</option>
            </select>
          </div>
          {kind === "subscription_token" && (
            <div className="warn" data-testid="subscription-warning">
              Subscription tokens are for individual people working on personal projects, such as at home — not for production or
              for organizations, which must use API keys. Kodehub uses it only for projects you own yourself, only with the Claude
              Code CLI, and never sends it to the API. Check the provider's current terms before relying on it.
            </div>
          )}
          <div className="row">
            <input className="input secret" type="text" name="kh-credential-secret" autoComplete="off" autoCorrect="off" autoCapitalize="off" spellCheck={false}
              data-1p-ignore="true" data-lpignore="true" data-form-type="other" placeholder="Paste the secret" value={secret}
              onChange={(e) => setSecret(e.target.value)} data-testid="credential-secret" />
            <button className="btn sm primary" disabled={!secret}>Store</button>
          </div>
        </form>
      </div>
    </>
  );
}

function AgentUsers({ project, onChange, required, editable, onRequired }: { project: string; onChange: () => void; required?: Json; editable?: boolean; onRequired?: (v: string) => void }) {
  const toast = useToast();
  const [agents, setAgents] = useState<Json[]>([]);
  const [tokens, setTokens] = useState<Json[]>([]);
  const [suspended, setSuspended] = useState<Json[]>([]);
  const [rolled, setRolled] = useState<Json[]>([]);
  const [name, setName] = useState("");
  const [shown, setShown] = useState<string | null>(null);
  const load = () => {
    api.agentUsers().then(setAgents).catch(() => {}); api.tokens().then(setTokens).catch(() => {});
    api.guardrails().then((g) => setSuspended(g.suspended ?? [])).catch(() => {});
    api.rollbacks().then((r) => setRolled(r.rollbacks ?? [])).catch(() => {});
    onChange();
  };
  useEffect(() => { load(); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const fail = (e: unknown) => toast("error", (e as Error).message);
  const idOf = (a: Json) => `remote_agents/${a.key}`;
  const workers = agents.filter((a) => a.worker);
  return (
    <>
      <div className="pop-head"><b>External agents (MCP)</b><Help testid="help-mcp"><span className="help-p">An assistant such as Claude Code on your laptop acts as its own remote agent, linked to you — never as you. Remote agents may add work items, edit requirements and start tests; they never change code or deploy.</span></Help></div>
      <div className="pop-body" data-testid="agent-users">
        {agents.map((a) => {
          const stop = suspended.find((x) => x.agent === idOf(a));
          return (
            <div key={a.key} data-testid={`agent-user-${a.key}`}>
              <div className="row">
                <b>{a.display_name}</b><span className="faint mono">{a.key}</span>
                {stop && <span className="badge fail" data-testid={`agent-suspended-${a.key}`} title={stop.reason}>suspended</span>}
                <span className="spacer" />
                <label className="row faint" style={{ gap: 4 }}><input type="checkbox" checked={!!a.worker} data-testid={`agent-worker-${a.key}`}
                  onChange={(e) => api.setAgentWorker(a.key, e.target.checked).then(load).catch(fail)} name={`kh-worker-${a.key}`} />Worker</label>
                <button className="btn sm" onClick={async () => {
                  try { const t = await api.createToken(a.key, "mcp", [project], "write"); setShown(t.token); load(); } catch (e) { fail(e); }
                }}>New token for this project</button>
              </div>
              <div className="row faint" style={{ fontSize: 11.5 }}>
                {stop && <span data-testid={`agent-suspended-reason-${a.key}`}>{stop.reason}</span>}
                <span className="spacer" />
                {stop && <button className="btn sm" data-testid={`agent-resume-${a.key}`} onClick={() => api.resumeAgent(idOf(a)).then(() => { toast("success", "Resumed"); load(); }).catch(fail)}>Resume</button>}
                <button className="btn sm ghost-btn" data-testid={`agent-rollback-${a.key}`} title="Put back every change of this agent that was accepted into the open release"
                  onClick={() => api.rollbackWork({ agent: idOf(a), reason: "rolled back by a person" })
                    .then((r) => { toast(r.rolled_back ? "success" : "info", r.rolled_back ? `Rolled back ${(r.reverted ?? []).length} node(s); ${(r.flagged ?? []).length} flagged for retest` : "Nothing to roll back: this agent has no accepted work in the open release"); load(); }).catch(fail)}>Roll back its work</button>
              </div>
            </div>
          );
        })}
        {shown && (
          <div className="warn" data-testid="new-token">
            Shown once — paste it into your assistant's MCP settings as <code>KODEHUB_TOKEN</code>:
            <pre className="code-block">{shown}</pre>
            <button className="btn sm" onClick={() => setShown(null)}>Done</button>
          </div>
        )}
        {tokens.map((t) => (
          <div key={t.id} className="row faint"><span className="mono">{t.prefix}…</span><span>{t.user}</span><span>expires {relTime(t.expires_at)}</span><span className="spacer" />
            <button className="btn sm ghost-btn" onClick={() => api.revokeToken(t.id).then(load)}>Revoke</button></div>
        ))}
        <div className="row">
          <input className="input" placeholder="New agent user, e.g. Claude Code on my laptop" value={name} onChange={(e) => setName(e.target.value)} name="kh-external-agent" autoComplete="off" data-testid="external-agent-name" />
          <button className="btn sm" disabled={!name.trim()} onClick={() => api.createAgentUser(name).then(() => { setName(""); load(); }).catch((e) => toast("error", e.message))}>Add</button>
        </div>
        <div className="cascade-label" style={{ marginTop: 10 }}>Workers and platforms <Help testid="help-workers">
          <span className="help-p">A worker is an agent user that builds and tests: it takes build and test work from the hub, runs it in short-lived containers, and uploads artifacts and results through the API only. It holds no database or storage credentials. Tick Worker on an agent user, give it a token, and start core-worker (or a CI job) with that token.</span>
          {PLATFORM_HELP.map((t, i) => <span key={i} className="help-p">{t}</span>)}
        </Help></div>
        <p className="faint" style={{ margin: "4px 0" }} data-testid="platform-limits">{PLATFORM_LIMITS}</p>
        <div className="setting-row" data-testid="setting-required_worker">
          <div className="setting-label">Required worker <Help testid="help-required_worker">
            <span className="help-p">When a worker is named here, a release is deployed beyond the lowest environment only when every test in it has a passing result reported by that worker: results from any other worker, or from the hub itself, do not count. Default: none (any passing result counts).</span>
            <span className="help-p">Set it when one trusted worker or CI system must have run the tests before anything is promoted.</span>
          </Help><div className="faint" style={{ fontSize: 11 }}>from {required?.source ?? "default"}</div></div>
          <select className="input" value={String(required?.value ?? "")} disabled={!editable} onChange={(e) => onRequired?.(e.target.value)} name="kh-required-worker" autoComplete="off" data-testid="input-required_worker">
            <option value="">None</option>
            {required?.value && !workers.some((w) => idOf(w) === required.value) && <option value={required.value}>{required.value}</option>}
            {workers.map((w) => <option key={w.key} value={idOf(w)}>{w.display_name}</option>)}
          </select>
        </div>
        {rolled.length > 0 && (
          <>
            <div className="cascade-label" style={{ marginTop: 10 }}>Rollbacks</div>
            {rolled.slice(0, 5).map((r) => (
              <div key={r._key} className="row faint" style={{ fontSize: 11.5 }} data-testid="rollback-row">
                <span>{relTime(r.at)}</span><span>{r.agent ?? "chosen work items"}</span><span>{r.mode === "revert" ? "dependants put back" : "dependants flagged"}</span>
                <span className="spacer" /><span>{(r.reverted ?? []).length} node(s)</span>
              </div>
            ))}
          </>
        )}
      </div>
    </>
  );
}

// ---------------------------------------------------------------- releases and environments

function useAct(onChanged?: () => void) {
  const toast = useToast();
  const [busy, setBusy] = useState<string | null>(null);
  const act = async (key: string, f: () => Promise<void>) => {
    setBusy(key);
    try { await f(); } catch (e) { toast("error", String((e as Error).message)); } finally { setBusy(null); onChanged?.(); }
  };
  return { busy, act, toast };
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

function ReleasesBody({ versions, onChanged }: { versions: Release[]; onChanged?: () => void }) {
  const { busy, act, toast } = useAct(onChanged);
  const [name, setName] = useState("");
  const [nums, setNums] = useState<{ major: string; minor: string; patch: string }>({ major: "", minor: "", patch: "" });
  const [pre, setPre] = useState("");
  const [build, setBuild] = useState("");
  const num = (v: string) => (/^\d+$/.test(v.trim()) ? Number(v.trim()) : undefined);
  // a suffix is dot-separated words of letters, digits and hyphens (semantic versioning)
  const suffixOk = (v: string) => !v.trim() || /^[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*$/.test(v.trim());
  const given = { major: num(nums.major), minor: num(nums.minor), patch: num(nums.patch), prerelease: pre.trim() || undefined, build_metadata: build.trim() || undefined };
  // what the server will fill in and save (it decides; this is the preview)
  const next = nextLabel(versions, given);
  const taken = versions.some((v) => v.label.split("+")[0] === next.split("+")[0]);
  const badSuffix = !suffixOk(pre) || !suffixOk(build);
  return (
    <>
      <div className="pop-head"><b>Releases</b><Help testid="help-releases"><span className="help-p">A release is the full snapshot of the project, labelled major.minor.patch. It is open while work goes into it, and frozen (never changed again) once it is deployed beyond the lowest environment, or by hand. An open release whose tests have not all passed is the candidate release. A fix to a frozen release is a hotfix: a new release based on it. Numbers you leave empty are filled from the previous release: the same major and minor, patch plus one.</span></Help></div>
      <div className="pop-body" data-testid="releases-drawer">
        {versions.map((v) => (
          <div key={v._key} className="pop-row-main static" data-testid={`release-${v.label}`}>
            <b>{v.label}</b>{v.name && <span className="faint" data-testid={`release-name-${v.label}`}>{v.name}</span>}{v.current && <span className="badge ghost">current</span>}
            <span className={`badge ${v.state === "open" ? "risk" : "pass"}`} data-testid={`release-state-${v.label}`}>{v.state}</span>
            {v.running_in?.map((e) => <span className="badge pass" key={e}>{e}</span>)}
          </div>
        ))}
        <div className="row" style={{ marginTop: 10, gap: 6 }}>
          {(["major", "minor", "patch"] as const).map((k) => (
            <input key={k} className="input" style={{ width: 62 }} inputMode="numeric" placeholder={k} title={`${k} (leave empty to fill it from the previous release)`}
              value={nums[k]} onChange={(e) => setNums({ ...nums, [k]: e.target.value.replace(/[^0-9]/g, "") })}
              data-testid={`release-${k}`} name={`kh-release-${k}`} autoComplete="off" />
          ))}
          <input className="input" placeholder="Name (optional)" value={name} onChange={(e) => setName(e.target.value)} data-testid="release-name" name="kh-release-name" autoComplete="off" />
        </div>
        <div className="row" style={{ marginTop: 6, gap: 6 }}>
          <input className={`input ${suffixOk(pre) ? "" : "invalid"}`} style={{ width: 150 }} placeholder="Pre-release (optional)" title="A pre-release suffix such as beta.1, rc.2 or a: 1.2.3-beta.1 comes before 1.2.3"
            value={pre} onChange={(e) => setPre(e.target.value)} data-testid="release-prerelease" name="kh-release-prerelease" autoComplete="off" />
          <input className={`input ${suffixOk(build) ? "" : "invalid"}`} style={{ width: 170 }} placeholder="Build metadata (optional)" title="Build metadata such as win64 or 20261211: shown after a plus sign and ignored when releases are ordered"
            value={build} onChange={(e) => setBuild(e.target.value)} data-testid="release-build" name="kh-release-build" autoComplete="off" />
          <Help testid="help-release-suffix"><span className="help-p">Both are optional. A pre-release suffix marks a release that comes before the plain one: 1.2.3-beta.1 and the short 1.2.3-a both sort before 1.2.3. Build metadata, after a plus sign, says which build it is (1.2.3+win64) and plays no part in the order. Each is words of letters, digits and hyphens, separated by dots. Default: neither.</span></Help>
        </div>
        {badSuffix && <p className="faint" style={{ color: "#f87171", margin: "6px 0 0" }} data-testid="release-suffix-error">Letters, digits and hyphens, in parts separated by dots: beta.1, rc-2, a.</p>}
        <div className="row" style={{ marginTop: 8 }}>
          <span style={{ flex: 1 }}>Next release: <b className="mono" data-testid="next-release-label">{next}</b>{taken && <span className="faint"> · already used</span>}</span>
          <button className="btn sm primary" disabled={busy === "new" || taken || badSuffix} data-testid="cut-release" title="Freeze the open release and open the next one from it. Unfinished work moves into the new release; there is one open release at a time (a hotfix of a frozen release stands beside it)"
            onClick={() => act("new", async () => {
              const r = await api.newRelease({ ...given, name: name.trim() || undefined });
              toast("success", `Opened release ${r.label}. The release before it is frozen; unfinished work moved into ${r.label}`);
              setName(""); setNums({ major: "", minor: "", patch: "" }); setPre(""); setBuild("");
            })}>New release</button>
        </div>
      </div>
    </>
  );
}

function ReleaseBody({ v, versions, envs, onChanged }: { v: Release; versions: Release[]; envs: Json[]; onChanged?: () => void }) {
  const { busy, act, toast } = useAct(onChanged);
  const [gate, setGate] = useState<Json>(null);
  const [diff, setDiff] = useState<Json>(null);
  const [detail, setDetail] = useState<Release | null>(null);
  const live = versions.find((x) => x._key === v._key) ?? v;
  // candidate / complete are computed for one release at a time
  useEffect(() => { let on = true; api.release(live._id).then((d) => { if (on) setDetail(d); }).catch(() => {}); return () => { on = false; }; }, [live._id, live.state, live.root_hash]);
  const labelOf = (id: string) => versions.find((x) => x._id === id)?.label ?? releaseKey(id);
  const first = envs[0]?.name;
  const cur = versions.find((x) => x.current);
  const notPassed = detail?.tests_not_passed?.length ?? 0;
  const [relabel, setRelabel] = useState<string | null>(null);
  useEffect(() => { setRelabel(null); }, [live._key]);
  return (
    <>
      <div className="pop-head"><b>Release {live.label}</b>{live.name && <span className="faint">{live.name}</span>}
        {detail?.candidate && <span className="badge ghost" data-testid={`release-candidate-${live.label}`} title="An open release whose tests have not all passed">candidate</span>}
        <span className={`badge ${live.state === "open" ? "risk" : "pass"}`} data-testid={`release-state-${live.label}`}>{live.state}</span>
        <Help testid="help-release"><span className="help-p">One release: the full snapshot of the project under this label. Deploy puts it into the lowest environment; deploying it any further freezes it for good. Freeze does the same by hand. A frozen release is fixed only by a hotfix, which is a new release based on it. Verify recomputes the root hash from everything in the release and compares it with the stored one.</span></Help></div>
      <div className="pop-body" data-testid={`release-${live.label}`}>
        <div className="faint">
          {live.current ? "New work goes into this release. " : ""}<When at={live.frozen_at ?? live.created_at} testid="release-when" />
          {live.based_on ? <> · from <span className="mono">{labelOf(live.based_on)}</span></> : null}
          {live.hotfix_of ? <> · hotfix of <span className="mono">{labelOf(live.hotfix_of)}</span></> : null}
          {live.running_in?.length ? <> · runs in {live.running_in.join(", ")}</> : null}
        </div>
        {detail && (
          <div style={{ marginTop: 6 }} data-testid="release-status">
            {detail.tests_passed ? `All ${detail.tests ?? 0} tests passed` : `${notPassed} of ${detail.tests ?? 0} tests have not passed`}
            {detail.use_cases_passed ? "" : " · a live use case has not passed"}
            {(detail.build_targets?.length ?? 0) > 0 && <> · build targets {detail.build_targets!.filter((t: Json) => t.ok).length}/{detail.build_targets!.length}</>}
            {" · "}<b>{detail.complete ? "complete" : "not complete"}</b>
          </div>
        )}
        <div className="faint" style={{ marginTop: 4 }}>Root hash <span className="mono" data-testid="release-root-hash" title={live.root_hash}>{(live.root_hash ?? "").slice(0, 16)}…</span></div>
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
      </div>
      <div className="pop-foot wrap">
        {live.state === "open" && first && !live.running_in?.includes(first) && (
          <button className="btn sm primary" disabled={!!busy} data-testid={`deploy-${live.label}`} onClick={() => act(first, async () => {
            const r = await api.deploy(live._id, first);
            if (r.gate) setGate({ ...r.gate, environment: r.gate.environment ?? first });
            toast(r.deployed ? "success" : r.awaiting_approval ? "info" : "error", r.deployed ? `Deployed into ${first}` : r.awaiting_approval ? `Waiting for approval in ${first}` : `Gate for ${first} failed`);
          })}>Deploy to {first}</button>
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
    </>
  );
}

function EnvBody({ env, envs, versions, onChanged }: { env: Json; envs: Json[]; versions: Release[]; onChanged?: () => void }) {
  const { busy, act, toast } = useAct(onChanged);
  const [gate, setGate] = useState<Json>(null);
  const [deployments, setDeployments] = useState<Json[]>([]);
  const load = useCallback(() => api.deployments(env.name).then(setDeployments).catch(() => setDeployments([])), [env.name]);
  useEffect(() => { load(); }, [load, versions]);
  const i = envs.findIndex((e) => e.name === env.name);
  const live = envs[i] ?? env;
  const running: Json[] = live.running ?? [];
  const nameOf = (id: string) => versions.find((x) => x._id === id)?.label ?? releaseKey(id);
  const below = i > 0 ? (envs[i - 1].running ?? []).find((d: Json) => !running.some((c) => c.release === d.release)) : null;
  const waiting = deployments.filter((d) => d.state === "awaiting_approval");
  const failed = deployments.filter((d) => d.state === "failed");
  const report = (r: Json) => {
    if (r.gate) setGate({ ...r.gate, environment: r.gate.environment ?? env.name });
    if (r.awaiting_approval) toast("info", `Waiting for your approval to deploy into ${env.name}`);
    else toast(r.deployed ? "success" : "error", r.deployed ? `Deployed into ${env.name}` : `Gate for ${env.name} failed`);
    load();
  };
  return (
    <>
      <div className="pop-head"><b>{String(env.name).toUpperCase()}</b>{live.requires_human_approval && <span className="chip">needs your sign-off</span>}
        <Help testid="help-env"><span className="help-p">An environment a release runs in. Releases move up one environment at a time: each deployment must pass that environment's gate (the checks are listed here after a deployment), and an environment marked "needs your sign-off" also waits for a person to approve. Rollback puts back the release that ran here before. Default order: dev, test, qa, preprod, prod, with sign-off on prod only.</span></Help></div>
      <div className="pop-body" data-testid={`env-${env.name}`}>
        <div>Running: <b data-testid={`env-${env.name}-release`}>{running.length ? running.map((d) => nameOf(d.release)).join(", ") : "—"}</b>
          {running[0]?.finished_at && <span className="faint"> · {relTime(running[0].finished_at)}</span>}</div>
        {waiting.map((d) => (
          <div className="row" key={d._key} data-testid="awaiting-approval">
            <span style={{ flex: 1 }}>{nameOf(d.release)} waits for your approval <span className="faint">{d.reason}</span></span>
            <button className="btn sm primary" disabled={!!busy} data-testid={`approve-${env.name}`} onClick={() => act(`a-${d._key}`, async () => {
              if (!window.confirm(`Approve deploying ${nameOf(d.release)} into ${String(env.name).toUpperCase()}? This is your human sign-off.`)) return;
              report(await api.approveDeployment(d._key));
            })}>Approve</button>
          </div>
        ))}
        {failed.slice(0, 3).map((d) => (
          <div className="row" key={d._key}>
            <span style={{ flex: 1 }}>{nameOf(d.release)} failed <span className="faint">{d.attempts} attempt{d.attempts === 1 ? "" : "s"}</span></span>
            <button className="btn sm" disabled={!!busy} data-testid={`retry-${env.name}`} onClick={() => act(`r-${d._key}`, async () => report(await api.retryDeployment(d._key)))}>Retry</button>
          </div>
        ))}
        <GateReport gate={gate} />
      </div>
      <div className="pop-foot wrap">
        {below && (
          <button className="btn sm primary" disabled={!!busy} data-testid={`promote-${env.name}`} onClick={() => act(env.name, async () => {
            if (live.requires_human_approval && !window.confirm(`Deploy ${nameOf(below.release)} into ${String(env.name).toUpperCase()}? It waits for your sign-off before it runs.`)) return;
            report(await api.deploy(below.release, env.name));
          })}>Deploy {nameOf(below.release)} from {envs[i - 1].name}</button>
        )}
        {running.length > 0 && i > 0 && (
          <button className="btn sm" disabled={!!busy} data-testid={`rollback-${env.name}`} onClick={() => act(env.name, async () => {
            if (live.requires_human_approval && !window.confirm(`Roll ${String(env.name).toUpperCase()} back to the release it ran before? It waits for your sign-off.`)) return;
            const r = await api.rollback(env.name);
            if (r.gate) setGate({ ...r.gate, environment: env.name });
            toast(r.deployed ? "success" : r.awaiting_approval ? "info" : "error", r.deployed ? `${env.name} rolled back to ${nameOf(r.rolled_back_to)}` : r.awaiting_approval ? "Rollback waits for your approval" : `Gate for ${env.name} failed`);
          })}>Rollback</button>
        )}
      </div>
    </>
  );
}
