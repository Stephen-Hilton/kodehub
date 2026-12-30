// The Configuration graph as data (D-187): six boxes under the project (agents, ephemeral
// containers, environments, data storage, users, credentials), what is in each, and the lines
// between them. Releases are not here: they are data, and live on the Releases tab.
import { star } from "./star";
import { envKey, envName, envsOf, orderText, requiredText, treeOf } from "./envs";
import type { Json } from "./api";

export type Kind = "project" | "agents" | "agent" | "external" | "mcp" | "ephemeral" | "container" | "data" | "storage" | "backup" | "git"
  | "environments" | "env" | "envgroup" | "users" | "user" | "credentials" | "credential" | "token";
export interface CNode { id: string; kind: Kind; label: string; sub?: string; ref?: Json; parent?: string }
export interface CEdge { source: string; target: string; label?: string; kind?: string }

export const GROUPS = ["agents", "ephemeral", "environments", "data", "users", "credentials"] as const;

export const PURPOSE: Record<string, string> = { test: "testing", build: "building", agent: "agent use", deploy: "deploying", dev: "development" };
export const PERMISSION: Record<string, string> = { admin: "admin", write: "can edit", read: "can view" };
export const SOURCE_KIND: Record<string, string> = { api_key: "API key", subscription_token: "subscription", git_token: "Git token", deploy_key: "deploy key" };

export interface Person { id: string; name: string; permission: string; via: "owner" | "shared" | "org"; org?: boolean }

/** Who may use a project: its owner (an organization with its members, or a person), and those
 *  it is shared with. A person named twice keeps the wider permission. */
export function peopleOf(shares: Json, members: Json[], names: Record<string, string>): Person[] {
  const out: Person[] = [];
  const rank = (p: string) => ["read", "write", "admin"].indexOf(p);
  const add = (p: Person) => {
    const i = out.findIndex((x) => x.id === p.id);
    if (i < 0) out.push(p); else if (rank(p.permission) > rank(out[i].permission)) out[i] = { ...p, via: out[i].via === "owner" ? "owner" : p.via };
  };
  const nameOf = (id: string) => names[id] ?? id.split("/")[1] ?? id;
  const owner: string = shares?.owner ?? "";
  if (owner) add({ id: owner, name: nameOf(owner), permission: "admin", via: "owner", org: owner.startsWith("orgs/") });
  for (const m of members) add({ id: `users/${m.user}`, name: m.display_name ?? m.user, permission: m.role === "admin" ? "admin" : "write", via: "org" });
  for (const s of shares?.shares ?? []) add({ id: s.grantee, name: nameOf(s.grantee), permission: s.permission, via: "shared", org: String(s.grantee).startsWith("orgs/") });
  return out;
}

/** External agents that hold a token for this project (or for every project). */
export function agentsHere(agentUsers: Json[], tokens: Json[], project: string): Json[] {
  return agentUsers.filter((a) => !a.disabled && tokens.some((t) => t.user === a.key && !t.revoked && (t.scope?.projects == null || t.scope.projects.includes(project))));
}

/** The login an agent type uses: its own, else what its project's owner or this hub chose. */
const loginOf = (a: Json): string | undefined => a.runs_on?.credential?.value ?? a.credential;
const missed = (a: Json) => (a.prompt_layers ?? []).some((l: Json) => l.missed?.length);

/** The live tokens of these external agents that open this project. */
export function tokensHere(agents: Json[], tokens: Json[], project: string, now = new Date().toISOString()): Json[] {
  return tokens.filter((t) => agents.some((a) => a.key === t.user) && !t.revoked && !(t.expires_at && t.expires_at < now) && (t.scope?.projects == null || t.scope.projects.includes(project)));
}

export function envSub(e: Json): string {
  return [e.requires_human_approval ? "needs sign-off" : "automatic", e.max_releases ? `max ${e.max_releases}` : ""].filter(Boolean).join(" · ");
}

export interface CfgData {
  name: string;
  /** Shared defaults: only what a project can inherit is drawn. */
  defaults?: boolean;
  agents: Json[]; caps: Record<string, number>; hard?: number | null;
  external: Json[]; /** Access tokens of the external agents shown. */ tokens?: Json[]; containers: Json[]; envs: Json[]; people: Person[]; /** Null where none can be kept (the hub's own defaults). */ credentials: Json[] | null;
  storage?: string; backupHours?: number;
}

export function configGraph(d: CfgData): { nodes: CNode[]; edges: CEdge[] } {
  const nodes: CNode[] = [];
  const edges: CEdge[] = [];
  const count = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
  const group = (kind: Kind, label: string, sub: string, kids: CNode[]) => {
    nodes.push({ id: kind, kind, label, sub });
    edges.push({ source: "project", target: kind, kind: "has" });
    for (const k of kids) nodes.push({ parent: kind, ...k });
  };
  nodes.push({ id: "project", kind: "project", label: d.defaults ? "Defaults" : "Project", sub: d.name });

  const agents: CNode[] = d.agents.map((a) => ({
    id: `agent:${a.name}`, kind: "agent", label: String(a.name).replace(/^custom:/, ""), ref: a,
    sub: missed(a) ? "prompt: an adjustment no longer fits" : `${a.builtin ? "" : "custom · "}${d.caps[a.name] ?? 1} at once`,
  }));
  for (const a of d.external) agents.push({ id: `external:${a.key}`, kind: "external", label: a.display_name ?? a.key, sub: a.worker ? "external · worker" : "external · MCP", ref: a });
  if (!d.defaults) agents.push({ id: "mcp", kind: "mcp", label: "External agents", sub: "connect one (MCP)" });
  group("agents", "Agents", `${count(d.agents.length, "type")}${d.hard != null ? ` · at most ${d.hard} at once` : ""}`, agents);

  if (!d.defaults) group("ephemeral", "Ephemeral containers", "started for one job, then removed",
    d.containers.map((c) => ({ id: `ctr:${c.name}`, kind: "container", label: c.name, sub: PURPOSE[c.purpose] ?? c.purpose, ref: c })));

  const envs = envsOf(d.envs);
  group("environments", "Environments", count(envs.filter((e) => !e.group).length, "place to deploy to", "places to deploy to"),
    treeOf(envs).map((e) => ({ id: `env:${e.name}`, kind: e.group ? "envgroup" : "env", label: envName(e.name), ref: d.envs.find((x) => x.name === e.name),
      sub: e.group ? `${orderText(e)} · ${requiredText(e)}` : envSub(d.envs.find((x) => x.name === e.name)!), ...(e.in ? { parent: `env:${e.in}` } : {}) })));
  for (const e of envs) for (const p of e.from) edges.push({ source: `env:${p.from}`, target: `env:${e.name}`, label: p.checks.join(" + "), kind: "next" });

  group("data", "Data storage", "where the project is kept", [
    ...(d.defaults ? [] : [{ id: "storage", kind: "storage" as const, label: "Object store", sub: d.storage }]),
    { id: "backup", kind: "backup", label: "Backups", sub: d.backupHours ? `every ${d.backupHours} h` : "by hand" },
    { id: "git", kind: "git", label: "Git sync", sub: "push · pull" },
  ]);

  if (!d.defaults) group("users", "Users", count(d.people.length, "with access", "with access"),
    d.people.map((p) => ({ id: `user:${p.id}`, kind: "user", label: p.name, sub: `${p.via === "owner" ? "owner" : PERMISSION[p.permission] ?? p.permission}${p.org ? " · organization" : ""}`, ref: p })));

  const tokens = d.tokens ?? [];
  if (!d.credentials) return { nodes, edges };
  group("credentials", "Credentials", d.credentials.length + tokens.length ? `${d.credentials.length + tokens.length} stored` : "none stored yet",
    [...tokens.map((t): CNode => ({ id: `token:${t.id}`, kind: "token", label: t.name || `${t.prefix}…`, sub: "Kodehub access token", ref: t })), ...d.credentials.map((c): CNode => ({ id: `cred:${c.id}`, kind: "credential", label: c.label || SOURCE_KIND[c.kind] || c.kind,
      sub: `${c.provider === "anthropic" ? "Claude" : c.provider} · ${SOURCE_KIND[c.kind] ?? c.kind}`, ref: c }))]);
  for (const c of d.credentials) {
    const id = `cred:${c.id}`;
    // whose it is: a person, an organization, or this project
    const [kind, who] = String(c.scope ?? "").split(":");
    const owner = kind === "project" ? "project" : `user:${kind === "org" ? "orgs" : "users"}/${who}`;
    if (!d.defaults && nodes.some((n) => n.id === owner)) edges.push({ source: owner, target: id, kind: "owns" });
    if (c.kind === "deploy_key") {
      // `deploy:<environment>-<target>`: the longest environment name that fits
      const at = String(c.provider).replace(/^deploy:/, "");
      const env = envs.map((e) => e.name).filter((n) => at === envKey(n) || at.startsWith(`${envKey(n)}-`)).sort((a, b) => b.length - a.length)[0];
      if (env) edges.push({ source: id, target: `env:${env}`, kind: "uses" });
      continue;
    }
    if (c.kind === "git_token") { edges.push({ source: id, target: "git", kind: "uses" }); continue; }
    if (c.provider !== "anthropic") continue;
    const users = c.label ? d.agents.filter((a) => loginOf(a) === c.label) : [];
    if (users.length) for (const a of users) edges.push({ source: id, target: `agent:${a.name}`, kind: "uses" });
    else edges.push({ source: id, target: "agents", label: "any agent", kind: "uses" });
  }
  // an external agent's way in: a token of this hub, never its value
  for (const t of tokens) {
    const id = `token:${t.id}`;
    edges.push({ source: id, target: `external:${t.user}`, kind: "uses" });
    const node = `user:${d.external.find((a) => a.key === t.user)?.acts_for}`;
    if (nodes.some((n) => n.id === node)) edges.push({ source: node, target: id, kind: "owns" });
  }
  return { nodes, edges };
}

export interface Box { x: number; y: number }
/** The places in a box that holds boxes: its nodes and boxes in rows, each no wider than `max`
 *  unless one box alone is. Positions are of the nodes, from the box's corner. */
function nested(nodes: CNode[], id: string, max: number): { w: number; h: number; at: Record<string, Box> } {
  const W = 206, H = 62, PAD = 64, GAP = 46;
  const kids = nodes.filter((n) => n.parent === id);
  const at: Record<string, Box> = {};
  let x = PAD / 2, y = PAD / 2, tall = 0, wide = 0;
  for (const k of kids) {
    const box = nodes.some((n) => n.parent === k.id) ? nested(nodes, k.id, Math.max(2 * W, max - PAD)) : null;
    const [w, h] = box ? [box.w, box.h] : [W, H];
    if (x > PAD / 2 && x + w > max + PAD / 2) { x = PAD / 2; y += tall + (box ? GAP / 2 : 0); tall = 0; }
    if (box) for (const [n, p] of Object.entries(box.at)) at[n] = { x: x + p.x, y: y + p.y };
    else at[k.id] = { x: x + w / 2, y: y + h / 2 };
    x += w + (box ? GAP : 0);
    tall = Math.max(tall, h); wide = Math.max(wide, x);
  }
  return { w: wide + PAD / 2, h: y + tall + PAD / 2, at };
}
/** How the Configuration graph can be laid out; the last is left to the nodes themselves (12.7). */
export type CfgLayout = "star" | "td" | "lr" | "untangle";
export interface CfgArrangement { mode: CfgLayout; save: boolean; pos: Record<string, Box> }
/** A stored arrangement as it is used. Star is the default since D-192. What was stored before it
 *  (no `v`) says "td" also for a person who only ticked a box: that follows the default. */
export function cfgArrangement(v: (Partial<CfgArrangement> & { v?: number }) | null): CfgArrangement {
  const pos = v?.pos ?? {};
  const mode = v && ["star", "td", "lr", "untangle"].includes(v.mode as string) ? v.mode! : "star";
  return { mode: mode === "td" && v?.v !== 2 && !Object.keys(pos).length ? "star" : mode, save: !!v?.save, pos };
}
/** Star: the project in the middle and every box around it, clockwise in their order (D-192). */
function placeStar(nodes: CNode[], canvas: { w: number; h: number }): Record<string, Box> {
  const W = 206, H = 62, PAD = 64;
  let best: { zoom: number; pos: Record<string, Box> } | null = null;
  // narrow boxes or wide ones, whichever draws the whole larger; environments stay in one row
  for (const wide of [1, 2, 3, 4, 5]) {
    const groups = nodes.filter((n) => n.id !== "project" && !n.parent).map((g) => {
      const kids = nodes.filter((n) => n.parent === g.id);
      if (nodes.some((n) => n.parent && kids.some((k) => k.id === n.parent))) return nested(nodes, g.id, Math.max(2, wide) * W);
      const n = Math.max(1, kids.length), cols = g.id === "environments" ? Math.min(n, 5) : Math.min(n, wide, Math.max(1, Math.ceil(Math.sqrt(n) * 1.1)));
      const at = Object.fromEntries((kids.length ? kids : [g]).map((k, i) => [k.id, { x: PAD / 2 + ((i % cols) + 0.5) * W, y: PAD / 2 + (Math.floor(i / cols) + 0.5) * H }]));
      return { w: cols * W + PAD, h: Math.ceil(n / cols) * H + PAD, at };
    });
    const s = star({ w: 230, h: 60 }, groups, canvas.w / canvas.h, 56);
    if (best && s.zoom <= best.zoom * 1.001) continue;
    const pos: Record<string, Box> = { project: { x: 0, y: 0 } };
    groups.forEach((g, i) => { for (const [k, p] of Object.entries(g.at)) pos[k] = { x: s.at[i].x - g.w / 2 + p.x, y: s.at[i].y - g.h / 2 + p.y }; });
    best = { zoom: s.zoom, pos };
  }
  return best!.pos;
}

/** Where each node goes: every box's nodes in a small grid (environments in one row, in their
 *  order), and the boxes in rows under the project (or columns beside it), however many per
 *  row draws the whole graph largest in this canvas. */
export function placeConfig(nodes: CNode[], mode: "star" | "td" | "lr", canvas: { w: number; h: number }): Record<string, Box> {
  if (mode === "star") return placeStar(nodes, canvas);
  const W = 206, H = 62, PAD = 64, GAP = 30;
  const groups = nodes.filter((n) => n.id !== "project" && !n.parent).map((g) => {
    const kids = nodes.filter((n) => n.parent === g.id).map((n) => n.id);
    if (nodes.some((n) => n.parent && kids.includes(n.parent))) {
      const b = nested(nodes, g.id, 5 * W);
      return { id: g.id, kids, cols: 1, w: b.w, h: b.h, at: b.at };
    }
    const n = Math.max(1, kids.length);
    const cols = g.id === "environments" ? Math.min(n, 5) : Math.min(n, Math.max(1, Math.min(4, Math.ceil(Math.sqrt(n) * 1.1))));
    return { id: g.id, kids, cols, w: cols * W + PAD, h: Math.ceil(n / cols) * H + PAD, at: null };
  });
  let best: { zoom: number; pos: Record<string, Box> } | null = null;
  for (let per = 1; per <= Math.max(1, groups.length); per++) {
    const lines: (typeof groups)[] = [];
    for (let i = 0; i < groups.length; i += per) lines.push(groups.slice(i, i + per));
    const along = (g: (typeof groups)[number]) => (mode === "td" ? g.w : g.h);
    const across = (g: (typeof groups)[number]) => (mode === "td" ? g.h : g.w);
    const len = (l: typeof groups) => l.reduce((a, g) => a + along(g) + GAP, -GAP);
    const span = Math.max(W, ...lines.map(len));
    const pos: Record<string, Box> = {};
    const head = mode === "td" ? 110 : 250;
    let c = head;
    for (const l of lines) {
      let a = (span - len(l)) / 2;
      for (const g of l) {
        const [x, y] = mode === "td" ? [a, c] : [c, a];
        const at = (i: number): Box => ({ x: x + PAD / 2 + (i % g.cols) * W + W / 2, y: y + PAD / 2 + Math.floor(i / g.cols) * H + H / 2 });
        if (g.at) for (const [k, p] of Object.entries(g.at)) pos[k] = { x: x + p.x, y: y + p.y };
        else g.kids.forEach((k, i) => { pos[k] = at(i); });
        if (!g.kids.length) pos[g.id] = at(0);
        a += along(g) + GAP;
      }
      c += Math.max(...l.map(across)) + GAP;
    }
    pos.project = mode === "td" ? { x: span / 2, y: 30 } : { x: 100, y: span / 2 };
    const [w, h] = mode === "td" ? [span, c] : [c, span];
    const zoom = Math.min(canvas.w / w, canvas.h / h);
    if (!best || zoom > best.zoom) best = { zoom, pos };
  }
  return best!.pos;
}

/** Where a setting's value comes from, in words. */
export function sourceText(source: string | undefined, orgs: Record<string, string> = {}): string {
  const [kind, id] = String(source ?? "default").split(":");
  if (kind === "project") return "set on this project";
  if (kind === "org") return `default of ${orgs[id] ?? id}`;
  if (kind === "user") return `default of ${id}`;
  if (kind === "app") return "default of this hub";
  return "Kodehub's default";
}
