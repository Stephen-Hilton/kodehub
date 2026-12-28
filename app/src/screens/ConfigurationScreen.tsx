// Configuration (UI review §2, D-187): how we are building — a graph instead of a long page of
// settings. Under the project are boxes of what belongs together: agents, ephemeral containers,
// environments, data storage, users and credentials. Every node is edited in an overlay next to
// it. Values are layered: each shows where it comes from. The same graph, with a scope instead of
// a project, edits the defaults an owner's projects inherit (the Admin tab).
import cytoscape, { type Core, type StylesheetJson } from "cytoscape";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Help, Hint } from "../components/Help";
import { NodeIcon, nodeIconUrl } from "../components/icons";
import { AgentBody, AllAgentsBody, useAgentSettings } from "../components/AgentSettings";
import { OntologyView } from "../components/OntologyView";
import { DocBody, type OpenPage } from "../components/DocView";
import { DocButton } from "../components/NodeBadges";
import { Popover } from "../components/NodeOverlays";
import { onKodehubEvent } from "../lib/useKodehub";
import { useToast } from "../components/Toasts";
import { api, apiBase, type DocStatus, type Json, type Release } from "../lib/api";
import { agentTypeNameError, CONFIGURATION_LABEL } from "../lib/labels";
import { relTime } from "../lib/health";
import { EmbeddingSection } from "../components/EmbeddingSection";
import { chainOf, CredentialBody, DeployerRow, EnvironmentsBody, PeopleBody } from "../components/ConfigPanels";
import { agentsHere, configGraph, peopleOf, placeConfig, PURPOSE, sourceText, type CNode, type Kind, type Person } from "../lib/configGraph";
import { gitRemoteProblem, numberError, PROJECT_SETTINGS, type SettingMeta } from "../lib/settingsMeta";


const VIOLET = "#a78bfa", SKY = "#38bdf8", ORANGE = "#fb923c", PINK = "#f472b6", GREEN = "#34d399", AMBER = "#facc15";
const COLOR: Record<Kind, string> = {
  project: "#8b9bff", agents: VIOLET, agent: VIOLET, external: "#e879f9", mcp: "#e879f9", ephemeral: SKY, container: SKY,
  data: ORANGE, backup: ORANGE, storage: ORANGE, git: ORANGE, credentials: PINK, credential: PINK, users: AMBER, user: AMBER, environments: GREEN, env: GREEN,
};

/** What each kind of node is (12.1, 12.2): its icon and its legend entry. */
const KIND_ICON: Record<Kind, string> = {
  project: "project", agents: "agent", agent: "agent", external: "access", mcp: "access", ephemeral: "ephemeral", container: "ephemeral",
  data: "process", backup: "process", storage: "process", git: "process", credentials: "credentials", credential: "credentials", users: "user", user: "user", environments: "environment", env: "environment",
};
const LEGEND: { kind: Kind; label: string; tip: string }[] = [
  { kind: "project", label: "project", tip: "The project itself: its settings." },
  { kind: "agent", label: "agents", tip: "Kodehub's own agent types: how many run, on what, with which prompt, permissions and login." },
  { kind: "external", label: "external agents", tip: "Agents you run yourself, such as Claude Code on a laptop. Each connects over MCP with an access token of its own and acts for the person who added it. It uses its own model login, not a credential stored here." },
  { kind: "container", label: "ephemeral containers", tip: "Containers started for one job and then removed: test runs, builds, agents." },
  { kind: "env", label: "environments", tip: "Where releases run, in order. This is their setup; which release runs where is on the Releases tab." },
  { kind: "git", label: "data storage", tip: "Where the project is kept: the object store, backups, and a Git repository kept in step." },
  { kind: "user", label: "users", tip: "The people and organizations with access to this project, and what each may do." },
  { kind: "credential", label: "credentials", tip: "Stored model and Git logins. A line shows which agents use each one." },
];

type CfgLayout = "td" | "lr" | "untangle";
interface CfgArrangement { mode: CfgLayout; save: boolean; pos: Record<string, { x: number; y: number }> }
function loadCfgArrangement(key: string): CfgArrangement {
  try {
    const v = JSON.parse(localStorage.getItem(key) ?? "null");
    if (v && ["td", "lr", "untangle"].includes(v.mode)) return { mode: v.mode, save: !!v.save, pos: v.pos ?? {} };
  } catch { /* nothing saved */ }
  return { mode: "td", save: false, pos: {} };
}
function saveCfgArrangement(key: string, a: CfgArrangement) {
  try { localStorage.setItem(key, JSON.stringify(a)); } catch { /* private mode */ }
}
/** Lay the graph out (12.7, D-187). */
function arrange(c: Core, nodes: CNode[], mode: CfgLayout, animate: boolean) {
  if (mode === "untangle") {
    c.layout({ name: "cose", animate, animationDuration: 450, padding: 30, nodeRepulsion: () => 9000, idealEdgeLength: () => 90, nestingFactor: 1.2, fit: true, randomize: false } as never).run();
    return;
  }
  const pos = placeConfig(nodes, mode, { w: Math.max(400, c.width() - 60), h: Math.max(300, c.height() - 60) });
  c.nodes(":childless").forEach((n) => { const p = pos[n.id()]; if (!p) return; if (animate) n.animate({ position: p } as never, { duration: 350 } as never); else n.position(p); });
  if (animate) window.setTimeout(() => c.animate({ fit: { eles: c.elements(), padding: 30 } } as never, { duration: 250 } as never), 360);
}
function placeSaved(c: Core, pos: Record<string, { x: number; y: number }>) {
  for (const [id, p] of Object.entries(pos)) { const n = c.getElementById(id); if (n.nonempty() && n.isChildless()) n.position(p); }
}

/** "Type: Name" with the type's icon, inline, for the head of a lightbox (12.2). */
function CfgTitle({ kind, type, name }: { kind: Kind; type?: string; name: React.ReactNode }) {
  return <h3 className="lb-name cfg-title" data-testid="cfg-title"><NodeIcon type={KIND_ICON[kind]} size={16} />{type && <span className="lb-type">{type}: </span>}{name}</h3>;
}

/** The ephemeral containers that are not test types: built into Kodehub (12.6). */
const BUILTIN_CONTAINERS: Json[] = [
  { name: "build", purpose: "build", layers: ["core", "rust", "python"], image: "kodehub/core-worker-build", source: "built in",
    description: "Compiles a release's containers from the graph, once per closure hash.", requires: ["rust", "python>=3.12"] },
  { name: "agent", purpose: "agent", layers: ["core"], image: "kodehub/hosted-agent", source: "built in",
    description: "Runs one agent task (Claude Code or the API) with a short-lived token, then exits.", requires: ["claude"] },
];
/** Where an image comes from: this installation's registry, Docker Hub, or another registry. */
export function registryOf(image?: string): string {
  if (!image) return "—";
  const first = image.split("/")[0];
  if (image.startsWith("kodehub/") || !image.includes("/")) return "Kodehub's images (this installation's registry)";
  if (first.includes(".") || first.includes(":")) return first === "docker.io" ? "Docker Hub" : `registry ${first}`;
  return "Docker Hub";
}

/** What can run where (build spec O-7): said in the documents and here. */
export const PLATFORM_LIMITS = "This cluster (Kind) runs Linux containers only. Windows tests need a Windows node in the cluster. macOS results are reported from outside, by a worker or CI job on a Mac.";
const PLATFORM_HELP = [
  "Every test result carries the platform it ran on, and a release target passes only with a passing result from its own platform: a release for Linux and macOS is complete only after a passing result from each.",
  PLATFORM_LIMITS,
  "A worker or CI job outside the cluster reports its results with its own token (External agents node, Worker). Each result records who reported it, the platform and the hash of what was built.",
];


function style(): StylesheetJson {
  return [
    {
      selector: "node",
      style: {
        shape: "round-rectangle", "corner-radius": "10px", "background-color": "#121a29", "border-width": 1.6,
        "border-color": "data(color)", label: "data(text)", color: "#e7eaf3", "font-size": 11.5, "text-wrap": "wrap",
        "text-valign": "center", "text-halign": "center", "text-max-width": "170px", "line-height": 1.35,
        width: "data(w)", height: "data(h)", "font-family": "-apple-system, BlinkMacSystemFont, 'SF Pro Text', Inter, sans-serif",
        // the type's icon at the left of every node (12.1, 1.5)
        "background-image": "data(icon)", "background-width": "15px", "background-height": "15px", "background-position-x": "11px",
        "background-position-y": "50%", "background-clip": "none", "text-margin-x": 9,
      } as never,
    },
    { selector: "node.k-project", style: { "font-size": 14, "font-weight": 700, "border-width": 2.4, "background-color": "#161d33" } },
    {
      // a box: what is inside it belongs together, like a container of the Design graph
      selector: "node.box:parent",
      style: {
        "background-color": "#0f1626", "background-opacity": 1, "background-image": "none", "border-width": 1.4, "border-color": "data(color)", "border-opacity": 0.75, "corner-radius": "14px",
        "text-valign": "top", "text-halign": "center", "text-margin-y": 23, "text-margin-x": 0, "text-max-width": "600px", "font-size": 12.5, "font-weight": 650, padding: "32px", "min-width": "150px",
        "padding-relative-to": "width",
      } as never,
    },
    { selector: "node.k-mcp", style: { "border-style": "dashed" } },
    { selector: "node.sel", style: { "underlay-color": "#8b9bff", "underlay-opacity": 0.35, "underlay-padding": 8, "underlay-shape": "round-rectangle" } as never },
    {
      selector: "edge",
      style: {
        width: 1.2, "curve-style": "bezier", "line-color": "rgba(148,163,184,0.4)", "target-arrow-color": "rgba(148,163,184,0.6)",
        "target-arrow-shape": "triangle", "arrow-scale": 0.7, label: "data(label)", "font-size": 9.5, color: "#8a93a8",
        "text-background-color": "#0b0f19", "text-background-opacity": 0.85, "text-background-padding": "2px", "text-rotation": "autorotate",
      },
    },
    // drawn beneath the boxes: a line to a lower row passes behind the row above it
    { selector: "edge.e-has", style: { "z-compound-depth": "bottom" } as never },
    { selector: "edge.e-uses", style: { "line-style": "dashed", "line-color": "rgba(244,114,182,0.5)", "target-arrow-color": "rgba(244,114,182,0.8)" } },
    { selector: "edge.e-next", style: { "line-color": "rgba(52,211,153,0.5)", "target-arrow-color": "rgba(52,211,153,0.8)" } },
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

export function ConfigurationScreen({ project, projectName, me, versions, environments, onReleasesChanged, onOpenDocPage, focus, onFocused, defaults, onReleases }: {
  /** Set to edit shared defaults instead of a project: whose they are (`user:ann`, `org:acme`, `app`). */
  defaults?: { scope: string; name: string };
  onReleases?: () => void;
  project: string; projectName?: string; me: Json; versions: Release[]; environments: Json[]; onReleasesChanged?: () => void; onOpenDocPage?: OpenPage;
  /** A node to open once the graph is drawn (from the project's lightbox). */
  focus?: string | null; onFocused?: () => void;
}) {
  const toast = useToast();
  const scope = defaults?.scope ?? `project:${project}`;
  // settings and agent types, shared with the agent lightbox of the Work queue
  const st = useAgentSettings(project, me, defaults?.scope);
  const { s, setS, agents, loadSettings, loadAgents } = st;
  const [containers, setContainers] = useState<Json[]>([]);
  const [creds, setCreds] = useState<Json[]>([]);
  const [people, setPeople] = useState<Person[]>([]);
  const [accounts, setAccounts] = useState<{ key: string; display_name: string }[]>([]);
  const [orgs, setOrgs] = useState<Json[]>([]);
  const [objects, setObjects] = useState<{ chosen: Json; live: Json } | null>(null);
  const loadObjects = useCallback(() => api.objectStore().then(setObjects).catch(() => {}), []);
  const [external, setExternal] = useState<Json[]>([]);
  const [open, setOpen] = useState<{ id: string; x: number; y: number; nodeLeft: number } | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  // a person has zoomed, panned or moved something: the view is theirs, and is not refitted
  const touched = useRef(false);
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
  ], [project]);

  const user: string | undefined = me?.user?.key;
  const loadCounts = useCallback(() => {
    const of = (x: string) => api.credentials(x).catch(() => [] as Json[]);
    if (defaults) { if (defaults.scope !== "app") of(defaults.scope).then(setCreds); return; }
    Promise.all([api.agentUsers().catch(() => []), api.tokens().catch(() => [])]).then(([a, t]) => setExternal(agentsHere(a, t, project)));
    Promise.all([api.shares(project), api.users().catch(() => []), api.orgs().catch(() => [])]).then(async ([sh, us, os]) => {
      const owner = String(sh.owner ?? "");
      const org = owner.startsWith("orgs/") ? owner.slice(5) : null;
      const [members, mine, own, orgs_] = await Promise.all([org ? api.orgMembers(org).catch(() => []) : [], user && !org ? of(`user:${user}`) : [], of(`project:${project}`), org ? of(`org:${org}`) : []]);
      setCreds([...own, ...orgs_, ...mine]);
      setAccounts(us); setOrgs(os);
      setPeople(peopleOf(sh, members, Object.fromEntries([...us.map((u) => [`users/${u.key}`, u.display_name]), ...os.map((o) => [`orgs/${o._key}`, o.name])])));
    }).catch(() => {});
    st.loadLogins();
  }, [defaults?.scope, project, user]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    loadSettings(); loadCounts();
    if (defaults) return;
    loadAgents(); loadObjects();
    api.testContainerTypes().then(setContainers).catch(() => {});
  }, [loadSettings, loadAgents, loadCounts, loadObjects]); // eslint-disable-line react-hooks/exhaustive-deps

  const caps: Record<string, number> = s?.resolved?.agent_caps?.value ?? {};
  const backupH = s?.resolved?.db_backup_hours?.value;
  const chain = s?.resolved?.environments?.value;
  const envs = useMemo<Json[]>(() => (defaults ? chain ?? [] : [...environments].sort((a, b) => (a.order ?? 0) - (b.order ?? 0))), [environments, chain, defaults?.scope]); // eslint-disable-line react-hooks/exhaustive-deps

  // the graph
  const { nodes, edges } = useMemo(() => configGraph({
    name: defaults?.name ?? projectName ?? project, defaults: !!defaults, agents: defaults ? [] : agents, caps, hard: s?.resolved?.agent_caps_hard_limit?.value,
    external, containers: [...containers, ...BUILTIN_CONTAINERS], envs, people, credentials: defaults?.scope === "app" ? null : creds,
    storage: objectStoreName(objects?.live?.store ?? objects?.chosen?.store), backupHours: backupH,
  }), [s, agents, caps, containers, backupH, creds, external, people, envs, objects, project, projectName, defaults?.scope, defaults?.name]); // eslint-disable-line react-hooks/exhaustive-deps

  // create once; rebuild elements when the graph changes
  useEffect(() => {
    if (!ref.current) return;
    const c = cytoscape({ container: ref.current, style: style(), wheelSensitivity: 0.25, minZoom: 0.2, maxZoom: 2.5, boxSelectionEnabled: false });
    cy.current = c;
    setGraph(c);
    (window as unknown as { __kodehubConfigCy: Core }).__kodehubConfigCy = c;
    const ro = new ResizeObserver(() => { c.resize(); if (!touched.current && c.elements().nonempty()) c.fit(undefined, 30); });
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
        const line = n.parent || n.id === "project" ? 0 : (n.label.length + (n.sub ?? "").length + 5) * 7 + 40; // an empty box says it all on one line
        const w = Math.max(110, line, Math.min(190, Math.max(n.label.length, (n.sub ?? "").length) * 7 + 34));
        const classes = [`k-${n.kind}`, n.id !== "project" && !n.parent ? "box" : "", open?.id === n.id ? "sel" : ""].filter(Boolean).join(" ");
        return { group: "nodes" as const, data: { id: n.id, ...(n.parent ? { parent: n.parent } : {}), text: n.parent || n.id === "project" ? text : [n.label, n.sub].filter(Boolean).join("  ·  "), color: COLOR[n.kind], w: w + 22, h: n.kind === "project" ? 54 : 46, kind: n.kind, icon: nodeIconUrl(KIND_ICON[n.kind], COLOR[n.kind]) }, classes };
      }),
      ...edges.map((e, i) => ({ group: "edges" as const, data: { id: `e${i}:${e.source}>${e.target}`, source: e.source, target: e.target, label: e.label ?? "" }, classes: e.kind ? `e-${e.kind}` : "" })),
    ];
    if (lastShape.current === shape) {
      c.batch(() => { for (const e of els) { const el = c.getElementById(e.data.id); if (el.nonempty()) { el.data(e.data); el.classes(e.classes); } } });
      return;
    }
    const first = lastShape.current === "";
    lastShape.current = shape;
    c.elements().remove();
    c.add(els as never);
    // boxes keep their tidy grids; every node a person placed stays where they put it (12.7)
    arrange(c, nodes, arrRef.current.mode, false);
    placeSaved(c, { ...(arrRef.current.save ? arrRef.current.pos : {}), ...movedRef.current });
    if (first || !touched.current) c.fit(undefined, 30);
  }, [nodes, edges, shape, open]);

  // the arrangement of this graph, per project (12.7): how it is laid out, and where a person
  // placed nodes when "save positions" is on
  const arrKey = `kodehub.layout.config.${defaults?.scope ?? project}.boxes`;
  const [arr, setArr] = useState<CfgArrangement>(() => loadCfgArrangement(arrKey));
  const arrRef = useRef(arr);
  arrRef.current = arr;
  // nodes a person moved in this visit, kept through any re-layout of the data
  const movedRef = useRef<Record<string, { x: number; y: number }>>({});
  const [layoutOpen, setLayoutOpen] = useState(false);
  const changeArr = (next: CfgArrangement) => { setArr(next); saveCfgArrangement(arrKey, next); };
  useEffect(() => {
    const c = cy.current;
    if (!c) return;
    const moved = (e: cytoscape.EventObject) => {
      const a = arrRef.current;
      const n = e.target as cytoscape.NodeSingular;
      touched.current = true;
      // dragging a box moves everything in it
      const at: Record<string, { x: number; y: number }> = {};
      (n.isParent() ? n.children() : n).forEach((k) => { at[k.id()] = { ...(k as cytoscape.NodeSingular).position() }; });
      movedRef.current = { ...movedRef.current, ...at };
      if (a.save) changeArr({ ...a, pos: { ...a.pos, ...at } });
    };
    const view = () => { touched.current = true; };
    c.on("dragfree", "node", moved);
    c.on("scrollzoom dragpan pinchzoom", view);
    return () => { c.off("dragfree", "node", moved); c.off("scrollzoom dragpan pinchzoom", view); };
  }, [arrKey]); // eslint-disable-line react-hooks/exhaustive-deps
  const relayout = (mode: CfgLayout, animate = true) => {
    const c = cy.current;
    if (!c) return;
    changeArr({ ...arrRef.current, mode, pos: {} });
    movedRef.current = {};
    touched.current = false;
    arrange(c, nodes, mode, animate);
    if (!animate && mode !== "untangle") c.fit(undefined, 30);
  };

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
  const orgNames = useMemo(() => Object.fromEntries(orgs.map((o) => [o._key, o.name])), [orgs]);
  const saveEnvs = (next: Json[], what: string) => api.setSetting(scope, "environments", next)
    .then((v) => { setS(v); toast("success", what); onReleasesChanged?.(); }).catch((e) => toast("error", (e as Error).message));
  const close = () => setOpen(null);
  const [ontology, setOntology] = useState(false);

  return (
    <div className={`screen config-screen ${defaults ? "embedded" : ""}`} data-testid={defaults ? "defaults-screen" : "configuration-screen"}>
      <div className="screen-head">
        {!defaults && <h2>{CONFIGURATION_LABEL}</h2>}
        <span className="faint" data-testid="config-about">{defaults ? "what every project of this owner starts from · a project that sets its own value keeps it" : "how this project is built · click a node to change it · what is not set here comes from the owner's defaults, then this hub's"}</span>
        <span style={{ flex: 1 }} />
        <button className="btn sm" onClick={() => setOntology(true)} data-testid="open-ontology" title="Every kind of node and edge Kodehub stores, and how they connect">Ontology</button>
      </div>
      {ontology && <OntologyView admin={!!me?.principal?.is_admin} onClose={() => setOntology(false)} />}
      <div className="config-graph glass" data-testid="config-graph">
        <div className="config-canvas" ref={ref} />
        {!defaults && <DocButtons cy={graph} targets={docTargets} status={docStatus} onOpen={(t) => { setOpen(null); setDocOpen(t); }} />}
        <div className="config-tools">
          <div className="layout-menu-wrap">
            <div className="glass seg">
              <button className={layoutOpen ? "on" : ""} onClick={() => setLayoutOpen((o) => !o)} data-testid="cfg-layout-menu" aria-haspopup="menu" aria-expanded={layoutOpen}>Layout</button>
            </div>
            {layoutOpen && (
              <div className="menu glass layout-menu" role="menu" data-testid="cfg-layout-list" onMouseLeave={() => setLayoutOpen(false)}>
                <div className="menu-label">Arrange</div>
                {([
                  ["td", "Top to bottom", "The project at the top, each level of nodes in a row below the one it belongs to."],
                  ["lr", "Left to right", "The project at the left, each level of nodes in a column to the right of the one it belongs to."],
                  ["untangle", "Minimize overlap", "Lets the nodes push each other apart and pulls connected ones together, so lines cross and overlap less."],
                ] as [CfgLayout, string, string][]).map(([m, label, tip]) => (
                  <Hint key={m} tip={tip} as="div">
                    <button className={`menu-item ${arr.mode === m ? "on" : ""}`} role="menuitemradio" aria-checked={arr.mode === m} onClick={() => relayout(m)} data-testid={`cfg-layout-${m}`}>
                      <span className="menu-check">{arr.mode === m ? "●" : ""}</span>{label}
                    </button>
                  </Hint>
                ))}
                <div className="menu-sep" />
                <button className="menu-item" role="menuitem" onClick={() => relayout(arr.mode)} disabled={!Object.keys(arr.pos).length} data-testid="cfg-layout-reset">
                  <span className="menu-check" />Forget where I placed nodes
                </button>
                <label className="menu-item menu-toggle" data-testid="cfg-layout-save">
                  <input type="checkbox" checked={arr.save} onChange={(e) => {
                    const pos: Record<string, { x: number; y: number }> = {};
                    if (e.target.checked) cy.current?.nodes(":childless").forEach((n) => { pos[n.id()] = { ...n.position() }; });
                    changeArr({ ...arr, save: e.target.checked, pos });
                  }} />
                  Save positions I place nodes in
                </label>
                <div className="menu-note">Drag a node to move it. Positions are kept after deployments and other changes either way; saved ones are also kept when you come back.</div>
              </div>
            )}
          </div>
          {editable && !defaults && <AddAgentType onAdded={loadAgents} existing={agents.map((a) => String(a.name))} />}
        </div>
      </div>
      <div className="config-legend glass" data-testid="config-legend">
          {LEGEND.filter((l) => !defaults || nodes.some((n) => n.kind === l.kind || n.kind === `${l.kind}s`)).map((l) => (
            <Hint key={l.kind} tip={l.tip}>
              <span className="legend-item" style={{ color: COLOR[l.kind] }}><NodeIcon type={KIND_ICON[l.kind]} size={14} /><span>{l.label}</span></span>
            </Hint>
          ))}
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
        <Popover x={open.x} y={open.y} nodeLeft={open.nodeLeft} width={node.kind === "agent" || node.kind === "agents" || node.kind === "project" ? 520 : 440} onClose={close} testid={`cfg-overlay-${node.kind}`}>
          {node.kind === "project" && (
            <>
              <div className="pop-head"><CfgTitle kind="project" type={defaults ? "Defaults" : "Project"} name={defaults?.name ?? projectName ?? project} /><span className="faint">settings</span></div>
              <div className="pop-body">
                {s && PROJECT_SETTINGS.filter((d) => d.key !== "test_budget_pct" && !d.advanced).map((d) => (
                  <SettingRow key={d.key} d={d} v={s.resolved?.[d.key]} editable={editable} onSave={(v) => set(d.key, v)} onClear={() => clear(d.key)} scope={scope} orgs={orgNames} />
                ))}
                <div className="cascade-label" style={{ marginTop: 10 }} data-testid="settings-advanced">Advanced</div>
                {s && PROJECT_SETTINGS.filter((d) => d.advanced).map((d) => (
                  <SettingRow key={d.key} d={d} v={s.resolved?.[d.key]} editable={editable} onSave={(v) => set(d.key, v)} onClear={() => clear(d.key)} scope={scope} orgs={orgNames} />
                ))}
                {s && <EmbeddingSection v={s.resolved?.embedding?.value} editable={editable} onSave={(v) => set("embedding", v)} onClear={() => clear("embedding")} />}
              </div>
            </>
          )}
          {node.kind === "agent" && <AgentBody a={agents.find((x) => x.name === node.ref.name) ?? node.ref} st={st} />}
          {node.kind === "agents" && <AllAgentsBody st={defaults ? { ...st, agents: Object.keys(caps).map((name) => ({ name })) } : st} shared={!!defaults} />}
          {node.kind === "ephemeral" && <EphemeralBody defs={[...containers, ...BUILTIN_CONTAINERS]} limits={s?.resolved?.ephemeral_containers?.value} />}
          {node.kind === "container" && <ContainerBody c={node.ref} />}
          {node.kind === "backup" && s && <BackupBody v={s.resolved?.db_backup_hours} editable={editable} admin={!!me?.principal?.is_admin} shared={defaults?.scope} onSave={(v) => set("db_backup_hours", v)} />}
          {node.kind === "storage" && <ObjectStoreBody state={objects} admin={!!me?.principal?.is_admin} onChanged={setObjects} />}
          {node.kind === "git" && <GitBody s={s} shared={!!defaults} editable={editable} onSave={set} onClear={clear} />}
          {node.kind === "credentials" && <Credentials me={me} onChange={loadCounts} scopes={defaults ? [{ scope: defaults.scope, label: defaults.name }]
            : [{ scope: `project:${project}`, label: "this project" }, ...(user ? [{ scope: `user:${user}`, label: "my account" }] : [])]} />}
          {node.kind === "credential" && (
            <>
              <div className="pop-head"><CfgTitle kind="credential" type="Credential" name={node.label} /><Help testid="help-credential"><span className="help-p">A stored login: a model key, a personal subscription, or a Git token. It is kept encrypted and handed to an agent only while it works. Its value is never shown again, only how it ends.</span></Help></div>
              <CredentialBody c={node.ref} agents={agents} onRemoved={() => { close(); loadCounts(); }} />
            </>
          )}
          {node.kind === "data" && (
            <>
              <div className="pop-head"><CfgTitle kind="data" name="Data storage" /><Help testid="help-data"><span className="help-p">Object store: pictures and builds, too large for the graph. Backups: copies of the whole project on a timer. Git sync: a repository kept in step with the project.</span></Help></div>
              <div className="pop-body">
                <p className="faint" style={{ marginTop: 0 }}>Where the project is kept. The graph itself is in the hub's database; these are what is around it.</p>
                {nodes.filter((n) => n.parent === "data").map((n) => <button key={n.id} type="button" className="lb-link" onClick={() => setOpen({ ...open, id: n.id })}><b>{n.label}</b><span className="faint">{n.sub}</span></button>)}
              </div>
            </>
          )}
          {(node.kind === "users" || node.kind === "user") && (
            <>
              <div className="pop-head"><CfgTitle kind="users" name="Users" /><Help testid="help-users"><span className="help-p">The people and organizations who may use this project. Every person of an organization that owns or shares it has access through it. Accounts themselves are added on the Admin tab.</span></Help></div>
              <PeopleBody project={project} people={people} all={accounts} orgs={orgs} editable={editable} onChanged={loadCounts} />
            </>
          )}
          {(node.kind === "mcp" || node.kind === "external") && <AgentUsers project={project} onChange={loadCounts} required={s?.resolved?.required_worker} editable={editable} onRequired={(v) => set("required_worker", v)} />}
          {node.kind === "environments" && (
            <>
              <div className="pop-head"><CfgTitle kind="environments" name="Environments" /><span className="faint">{sourceText(s?.resolved?.environments?.source, orgNames)}</span><Help testid="help-environments"><span className="help-p">The stages a release passes through, first to last. Default order: dev, test, qa, preprod, prod. Any number and any names, such as blue and green in place of preprod and prod: a release then goes to one and after it to the other. Kodehub does not switch traffic between two live environments.</span></Help></div>
              <EnvironmentsBody envs={envs} editable={editable} own={s?.resolved?.environments?.source === scope} onSave={(v) => saveEnvs(v, "Saved")} onInherit={() => clear("environments").then(() => onReleasesChanged?.())} />
            </>
          )}
          {node.kind === "env" && <EnvBody env={node.ref} envs={envs} versions={versions} editable={editable} shared={!!defaults} onSave={saveEnvs} onChanged={onReleasesChanged} onReleases={onReleases} />}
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

function SettingRow({ d, v, editable, onSave, onClear, scope, orgs }: { scope: string; orgs: Record<string, string>; d: SettingMeta; v: Json; editable: boolean; onSave: (v: Json) => void; onClear: () => void }) {
  const value = v?.value;
  const [draft, setDraft] = useState<string>(String(value ?? ""));
  useEffect(() => { setDraft(String(value ?? "")); }, [value]);
  const err = d.kind === "number" ? numberError(d, draft) : null;
  const bad = !!err;
  return (
    <div className="setting-row" data-testid={`setting-${d.key}`}>
      <div>
        <div className="setting-label">{d.label} <Help testid={`help-${d.key}`}>{d.help.map((p, i) => <span key={i} className="help-p">{p}</span>)}</Help></div>
        <div className="faint" style={{ fontSize: 11 }} data-testid={`source-${d.key}`}>{sourceText(v?.source, orgs)}</div>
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
        {v?.source === scope && <button className="btn sm ghost-btn" onClick={onClear} title="Use the inherited value">Reset</button>}
      </div>
    </div>
  );
}

function BackupBody({ v, editable, admin, shared, onSave }: { shared?: string; v: Json; editable: boolean; admin: boolean; onSave: (v: Json) => void }) {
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
      <div className="pop-head"><CfgTitle kind="backup" type="Data storage" name="Backups" /></div>
      <div className="pop-body">
        <div className="setting-row">
          <div className="setting-label">Back up every (hours) <Help testid="help-db_backup_hours"><span className="help-p">How often this project's graph is copied into storage, so it survives the loss of the database. Default: every 24 hours. 0 turns scheduled backups off (you can still back up by hand).</span></Help></div>
          <div className="row">
            <input className="input" inputMode="decimal" style={{ width: 70 }} value={draft} disabled={!editable} onChange={(e) => setDraft(e.target.value)} name="kh-backup" autoComplete="off" data-testid="input-db_backup_hours" />
            <button className="btn sm" disabled={!editable || !(n >= 0) || draft.trim() === ""} onClick={() => onSave(n)} data-testid="save-db_backup_hours">Save</button>
          </div>
        </div>
        {(!shared || shared === "app") && <><div className="cascade-label" style={{ marginTop: 10 }}>Where whole-hub backups go <Help testid="help-backup_destination">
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
        </>}
      </div>
      {!shared && <div className="pop-foot"><span className="spacer" />
        {admin && whole && (
          <button className="btn sm" disabled={busy} data-testid="hub-backup-now" onClick={() => {
            setBusy(true);
            api.hubBackup().then((b) => { toast("success", `Whole hub backed up to ${b.where}`); return api.backupStatus().then(setStatus); })
              .catch((e) => toast("error", e.message)).finally(() => setBusy(false));
          }}>Back up the whole hub now</button>
        )}
        <button className="btn sm" onClick={() => api.backup().then((b) => toast("success", `Backed up (${Math.round(b.bytes / 1024)} KB)`)).catch((e) => toast("error", e.message))}>Back up now</button>
      </div>}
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
      <div className="pop-head"><CfgTitle kind="storage" type="Data storage" name="Object store" />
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

function GitBody({ s, shared, editable, onSave, onClear }: { shared?: boolean; s: Json; editable: boolean; onSave: (key: string, v: Json) => void; onClear: (key: string) => void }) {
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
      <div className="pop-head"><CfgTitle kind="git" type="Data storage" name="Git sync" /><Help testid="help-git">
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
        {shared ? <p className="faint">The repository itself is set on each project.</p> : <>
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
        </>}
      </div>
    </>
  );
}

/** Secrets are typed into a masked text field, not `type=password`: browsers offer to save a
 *  password field as a sign-in password (UI review 1.1). */
function Credentials({ scopes, me, onChange }: { scopes: { scope: string; label: string }[]; me: Json; onChange: () => void }) {
  const toast = useToast();
  const user = me?.user?.key;
  const [stored, setStored] = useState<Json[]>([]);
  const [kind, setKind] = useState("api_key");
  const [where, setWhere] = useState(scopes[0].scope.split(":")[0]);
  const [secret, setSecret] = useState("");
  const [label, setLabel] = useState("");
  const load = () => {
    Promise.all(scopes.map((x) => api.credentials(x.scope).catch(() => []))).then((r) => setStored(r.flat()));
    onChange();
  };
  useEffect(() => { load(); }, [scopes.map((x) => x.scope).join()]); // eslint-disable-line react-hooks/exhaustive-deps
  const save = async () => {
    try {
      await api.putCredential({ scope: scopes.find((x) => x.scope.startsWith(`${where}:`))!.scope, provider: kind === "git_token" ? "git" : "anthropic", kind, secret, label: label.trim() });
      setSecret(""); setLabel("");
      toast("success", "Stored encrypted");
      load();
    } catch (e) { toast("error", (e as Error).message); }
  };
  return (
    <>
      <div className="pop-head"><CfgTitle kind="credentials" name="Credentials" /><Help testid="help-credentials"><span className="help-p">Model and Git credentials. Stored encrypted; never shown again, never logged. Agents receive them only for the duration of a task. A credential on this project wins over one on your account.</span></Help></div>
      <div className="pop-body" data-testid="credentials">
        {stored.map((c) => (
          <div key={c.id} className="row" data-testid={`credential-${c.label || c.kind}`}>{c.label && <b>{c.label}</b>}<span className="chip">{c.kind.replace("_", " ")}</span><span className="faint">{c.scope} · …{c.fingerprint}</span><span className="spacer" />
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
              {user && scopes.some((x) => x.scope === `user:${user}`) && <option value="subscription_token">Claude subscription token (personal)</option>}
              <option value="git_token">Git access token</option>
            </select>
            <select className="input" value={where} name="kh-cred-scope" onChange={(e) => setWhere(e.target.value)} disabled={kind === "subscription_token"}>
              {scopes.map((x) => <option key={x.scope} value={x.scope.split(":")[0]}>{x.label}</option>)}
            </select>
          </div>
          {kind === "subscription_token" && (
            <div className="warn" data-testid="subscription-warning">
              Subscription tokens are for individual people working on personal projects, such as at home — not for production or
              for organizations, which must use API keys. Kodehub uses it only for projects you own yourself, only with the Claude
              Code CLI, and never sends it to the API. Check the provider's current terms before relying on it.
            </div>
          )}
          {kind !== "git_token" && (
            <div className="cfg-field">
              <label className="cfg-label">Name <Help testid="help-credential-name"><span className="help-p">Optional. A name tells several logins apart, for example one subscription per client. An agent type can be set to use a login by its name (its lightbox, Login), and the Work queue shows the name of the login in use. Storing again under the same name replaces it.</span></Help></label>
              <input className="input" value={label} onChange={(e) => setLabel(e.target.value)} placeholder="e.g. Client A" name="kh-credential-name" autoComplete="off" data-testid="credential-name" />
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
      <div className="pop-head"><CfgTitle kind="mcp" type="Agents" name="External agents (MCP)" /><Help testid="help-mcp"><span className="help-p">An assistant such as Claude Code on your laptop acts as its own remote agent, linked to you — never as you. Remote agents may add work items, edit requirements and start tests; they never change code or deploy.</span></Help></div>
      <div className="pop-body" data-testid="agent-users">
        <p className="faint" style={{ marginTop: 0 }}>Agents you run yourself. Each connects to this hub over MCP, acts for you, and uses its own model login: nothing under Credentials is given to it. In Claude Code:</p>
        <pre className="code-block" data-testid="mcp-connect">claude mcp add --transport http kodehub {(apiBase() || window.location.origin)}/mcp</pre>
        <p className="faint">then type <code>/mcp</code> there and sign in. An assistant that cannot open a browser uses a token instead: add it below and give it one.</p>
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

// ---------------------------------------------------------------- environments
/** One environment's setup (D-187): where it lives and how a release gets into it. What runs
 *  there, and deploying, is on the Releases tab. */
function EnvBody({ env, envs, versions, editable, shared, onSave, onChanged, onReleases }: {
  env: Json; envs: Json[]; versions: Release[]; editable: boolean; shared: boolean; onSave: (next: Json[], what: string) => Promise<void>; onChanged?: () => void; onReleases?: () => void;
}) {
  const i = envs.findIndex((e) => e.name === env.name);
  const live = envs[i] ?? env;
  const [max, setMax] = useState(live.max_releases ? String(live.max_releases) : "");
  useEffect(() => { setMax(live.max_releases ? String(live.max_releases) : ""); }, [live.max_releases, env.name]);
  const badMax = max.trim() !== "" && !/^[1-9]\d*$/.test(max.trim());
  const running = (live.running ?? []).map((d: Json) => versions.find((x) => x._id === d.release)?.label).filter(Boolean);
  return (
    <>
      <div className="pop-head"><CfgTitle kind="env" type="Environment" name={String(env.name).toUpperCase()} /><span className="spacer" />
        <Help testid="help-env"><span className="help-p">How this environment is set up. Releases reach it one environment at a time, and each deployment must pass its gate. Which release runs here, and deploying or rolling back, is on the Releases tab.</span></Help></div>
      <div className="pop-body" data-testid={`env-${env.name}`}>
        <dl className="env-fields" data-testid="env-fields">
          <dt>Comes from</dt><dd>{i > 0 ? String(envs[i - 1].name).toUpperCase() : "the open release (the first environment)"}</dd>
          <dt>Promotes to</dt><dd>{i < envs.length - 1 ? String(envs[i + 1].name).toUpperCase() : "nothing (the last environment)"}</dd>
          {!shared && <><dt>Running now</dt><dd>{running.length ? running.join(", ") : "nothing yet"} · <button type="button" className="link-btn" onClick={onReleases} data-testid="env-to-releases">open Releases</button></dd></>}
        </dl>
        {(live.deployers ?? []).map((d: Json) => <DeployerRow key={d._key} d={d} editable={editable} onChanged={() => onChanged?.()} />)}
        <div className="cfg-field">
          <label className="cfg-label">Releases at once, at most <Help testid="help-env-max"><span className="help-p">How many releases this environment may hold at the same time. Empty: no limit. A new release still replaces the one before it on the same target.</span></Help></label>
          <div className="row">
            <input className={`input ${badMax ? "invalid" : ""}`} style={{ width: 80 }} inputMode="numeric" placeholder="no limit" value={max} disabled={!editable} onChange={(e) => setMax(e.target.value)} name="kh-env-max" autoComplete="off" data-testid="env-max" />
            <button className="btn sm" disabled={!editable || badMax || max.trim() === (live.max_releases ? String(live.max_releases) : "")} data-testid="env-max-save"
              onClick={() => onSave(chainOf(envs).map((x, j) => (j === i ? { ...x, max_releases: max.trim() ? Number(max) : null } : x)), "Saved")}>Save</button>
          </div>
        </div>
        {editable && <EnvChain envs={envs} current={env.name} onSave={onSave} />}
      </div>
    </>
  );
}

/** Every ephemeral container definition (12.6): what each is for, and how many may run. */
function EphemeralBody({ defs, limits }: { defs: Json[]; limits?: Json }) {
  return (
    <>
      <div className="pop-head"><CfgTitle kind="ephemeral" name="Ephemeral containers" />
        <Help testid="help-ephemeral"><span className="help-p">Containers started for one job and removed when it ends: a test run, a build, an agent's task. Each definition says what it is for, which languages it has, what it needs and which image it starts from.</span>
          <span className="help-p">Test containers are deterministic: no model is called while a test runs. The test author agent adds a test definition when a test needs one.</span></Help></div>
      <div className="pop-body" data-testid="ephemeral">
        {defs.map((c) => (
          <div key={c.name} className="pop-row-main static" data-testid={`ephemeral-${c.name}`}>
            <b className="mono">{c.name}</b><span className="faint">{PURPOSE[c.purpose] ?? c.purpose} · {(c.layers ?? []).filter((l: string) => l !== "core").join(", ") || "no language"}</span>
          </div>
        ))}
        <div className="cfg-section-title">At most at one time</div>
        <dl className="env-fields">
          {["test", "build", "agent"].map((k) => <><dt key={`t${k}`}>{PURPOSE[k]}</dt><dd key={`d${k}`}>{limits?.[k] ?? "no limit"}</dd></>)}
        </dl>
        <p className="faint small">Set for the whole installation by its admin (the ephemeral_containers setting).</p>
        <p className="faint small" data-testid="platform-limits">{PLATFORM_LIMITS}</p>
      </div>
    </>
  );
}

/** One ephemeral container definition: its purpose, languages, requirements and image. */
function ContainerBody({ c }: { c: Json }) {
  const langs = (c.layers ?? []).filter((l: string) => l !== "core");
  return (
    <>
      <div className="pop-head"><CfgTitle kind="container" type="Ephemeral container" name={c.name} /><span className="spacer" />
        <span className="pill accent">{PURPOSE[c.purpose] ?? c.purpose}</span>{langs.map((l: string) => <span key={l} className="pill">{l}</span>)}
        <Help testid="help-test-container">{PLATFORM_HELP.map((t, i) => <span key={i} className="help-p">{t}</span>)}</Help></div>
      <div className="pop-body" data-testid={`container-${c.name}`}>
        {c.description && <p className="faint" style={{ marginTop: 0 }}>{c.description}</p>}
        <dl className="env-fields">
          <dt>Purpose</dt><dd>{PURPOSE[c.purpose] ?? c.purpose}</dd>
          <dt>Languages</dt><dd>{langs.join(", ") || "—"}</dd>
          <dt>Requires</dt><dd className="mono">{(c.requires ?? []).join(", ") || "—"}</dd>
          <dt>Layers</dt><dd className="mono">{(c.layers ?? []).join(" + ")}</dd>
          <dt>Image</dt><dd className="mono">{c.image}</dd>
          <dt>From</dt><dd>{registryOf(c.image)}</dd>
          <dt>Defined</dt><dd>{c.source === "built in" ? "built into Kodehub" : c.source === "default" ? "a default of Kodehub" : `by ${c.updated_by ?? "an agent"}`}</dd>
        </dl>
        <p className="faint small">{c.purpose === "test" ? "Test author agents add and change test definitions when a test needs one; the image prefix and tag of Kodehub's own images are installation settings." : "Built into Kodehub; its image follows the installation's image settings."}</p>
      </div>
    </>
  );
}

/** The chain of environments, lowest first (12.8): what promotes to what. A person can take an
 *  environment out (a customer without pre-prod), add one after this one, and say which need a
 *  sign-off. It is the project's `environments` setting. */
function EnvChain({ envs, current, onSave }: { envs: Json[]; current: string; onSave: (next: Json[], what: string) => Promise<void> }) {
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const list = chainOf(envs);
  const i = list.findIndex((e) => e.name === current);
  const save = async (next: Json[], what: string) => {
    setBusy(true);
    try { await onSave(next, what); } finally { setBusy(false); }
  };
  const bad = name.trim() && (!/^[a-z][a-z0-9-]{0,19}$/.test(name.trim()) ? "lower-case letters, digits and -, starting with a letter" : list.some((e) => e.name === name.trim()) ? "that environment exists" : null);
  return (
    <div className="env-chain" data-testid="env-chain">
      <div className="cfg-section-title">Promotion chain <Help testid="help-env-chain"><span className="help-p">A release moves up this chain one environment at a time, left to right: each deployment passes that environment's gate, and one marked for sign-off also waits for a person. Any environment can be taken out (for example pre-prod, when there is none) except the lowest, and one can be added after any other.</span></Help></div>
      <div className="chain-row">
        {list.map((e, j) => (
          <span key={e.name} className={`chain-step ${e.name === current ? "on" : ""}`}>{j > 0 && <span className="faint">→</span>}<span className="pill">{e.name.toUpperCase()}</span></span>
        ))}
      </div>
      <div className="row wrap" style={{ gap: 6 }}>
        <label className="row" style={{ gap: 6, fontSize: 12.5 }}>
          <input type="checkbox" checked={!!list[i]?.requires_human_approval} disabled={busy} data-testid="env-signoff" name="kh-env-signoff"
            onChange={(e) => save(list.map((x, j) => j === i ? { ...x, requires_human_approval: e.target.checked } : x), e.target.checked ? "Sign-off needed" : "No sign-off")} />
          Needs a person's sign-off
        </label>
        <span className="spacer" />
        {i > 0 && list.length > 2 && (
          <button type="button" className="btn sm ghost-btn" disabled={busy} data-testid="env-remove"
            onClick={() => window.confirm(`Take ${current.toUpperCase()} out of the chain? Releases then go from ${list[i - 1].name.toUpperCase()} straight to ${list[i + 1]?.name.toUpperCase() ?? "nowhere"}.`) && save(list.filter((_, j) => j !== i), `${current} taken out`)}>Take {current.toUpperCase()} out</button>
        )}
      </div>
      <form className="row" onSubmit={(e) => { e.preventDefault(); if (name.trim() && !bad) save([...list.slice(0, i + 1), { name: name.trim(), max_releases: null }, ...list.slice(i + 1)], `${name.trim()} added`).then(() => setName("")); }} autoComplete="off">
        <input className="input" placeholder={`a new environment after ${current}`} value={name} onChange={(e) => setName(e.target.value)} name="kh-env-new" data-testid="env-new" autoComplete="off" />
        <button className="btn sm" disabled={busy || !name.trim() || !!bad} data-testid="env-add">Add after {current.toUpperCase()}</button>
      </form>
      {bad && <div className="field-error">{bad}</div>}
    </div>
  );
}
