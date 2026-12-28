// The Configuration graph as data (D-187): six boxes under the project (agents, ephemeral
// containers, environments, data storage, users, credentials), what is in each, and the lines
// between them. Releases are not here: they are data, and live on the Releases tab.
import type { Json } from "./api";

export type Kind = "project" | "agents" | "agent" | "external" | "mcp" | "ephemeral" | "container" | "data" | "storage" | "backup" | "git"
  | "environments" | "env" | "users" | "user" | "credentials" | "credential";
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

export function envSub(e: Json): string {
  return [e.requires_human_approval ? "needs sign-off" : "automatic", e.max_releases ? `max ${e.max_releases}` : ""].filter(Boolean).join(" · ");
}

export interface CfgData {
  name: string;
  /** Shared defaults: only what a project can inherit is drawn. */
  defaults?: boolean;
  agents: Json[]; caps: Record<string, number>; hard?: number | null;
  external: Json[]; containers: Json[]; envs: Json[]; people: Person[]; /** Null where none can be kept (the hub's own defaults). */ credentials: Json[] | null;
  storage?: string; backupHours?: number;
}

export function configGraph(d: CfgData): { nodes: CNode[]; edges: CEdge[] } {
  const nodes: CNode[] = [];
  const edges: CEdge[] = [];
  const count = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
  const group = (kind: Kind, label: string, sub: string, kids: CNode[]) => {
    nodes.push({ id: kind, kind, label, sub });
    edges.push({ source: "project", target: kind, kind: "has" });
    for (const k of kids) nodes.push({ ...k, parent: kind });
  };
  nodes.push({ id: "project", kind: "project", label: d.defaults ? "Defaults" : "Project", sub: d.name });

  const agents: CNode[] = d.agents.map((a) => ({
    id: `agent:${a.name}`, kind: "agent", label: String(a.name).replace(/^custom:/, ""), sub: `${a.builtin ? "" : "custom · "}${d.caps[a.name] ?? 1} at once`, ref: a,
  }));
  for (const a of d.external) agents.push({ id: `external:${a.key}`, kind: "external", label: a.display_name ?? a.key, sub: a.worker ? "external · worker" : "external · MCP", ref: a });
  if (!d.defaults) agents.push({ id: "mcp", kind: "mcp", label: "External agents", sub: "connect one (MCP)" });
  group("agents", "Agents", d.defaults ? "limits, model, compute" : `${count(d.agents.length, "type")}${d.hard != null ? ` · at most ${d.hard} at once` : ""}`, agents);

  if (!d.defaults) group("ephemeral", "Ephemeral containers", "started for one job, then removed",
    d.containers.map((c) => ({ id: `ctr:${c.name}`, kind: "container", label: c.name, sub: PURPOSE[c.purpose] ?? c.purpose, ref: c })));

  group("environments", "Environments", count(d.envs.length, "stage"),
    d.envs.map((e) => ({ id: `env:${e.name}`, kind: "env", label: String(e.name).toUpperCase(), sub: envSub(e), ref: e })));
  for (let i = 1; i < d.envs.length; i++) edges.push({ source: `env:${d.envs[i - 1].name}`, target: `env:${d.envs[i].name}`, kind: "next" });

  group("data", "Data storage", "where the project is kept", [
    ...(d.defaults ? [] : [{ id: "storage", kind: "storage" as const, label: "Object store", sub: d.storage }]),
    { id: "backup", kind: "backup", label: "Backups", sub: d.backupHours ? `every ${d.backupHours} h` : "by hand" },
    { id: "git", kind: "git", label: "Git sync", sub: "push · pull" },
  ]);

  if (!d.defaults) group("users", "Users", count(d.people.length, "with access", "with access"),
    d.people.map((p) => ({ id: `user:${p.id}`, kind: "user", label: p.name, sub: `${p.via === "owner" ? "owner" : PERMISSION[p.permission] ?? p.permission}${p.org ? " · organization" : ""}`, ref: p })));

  if (!d.credentials) return { nodes, edges };
  group("credentials", "Credentials", d.credentials.length ? `${d.credentials.length} stored` : "none stored yet",
    d.credentials.map((c) => ({ id: `cred:${c.id}`, kind: "credential", label: c.label || SOURCE_KIND[c.kind] || c.kind,
      sub: `${c.provider === "anthropic" ? "Claude" : c.provider} · ${SOURCE_KIND[c.kind] ?? c.kind}`, ref: c })));
  for (const c of d.credentials) {
    const id = `cred:${c.id}`;
    if (c.kind === "git_token") { edges.push({ source: id, target: "git", kind: "uses" }); continue; }
    if (c.provider !== "anthropic") continue;
    const users = c.label ? d.agents.filter((a) => a.credential === c.label) : [];
    if (users.length) for (const a of users) edges.push({ source: id, target: `agent:${a.name}`, kind: "uses" });
    else edges.push({ source: id, target: "agents", label: "any agent", kind: "uses" });
  }
  return { nodes, edges };
}

export interface Box { x: number; y: number }
/** Where each node goes: every box's nodes in a small grid (environments in one row, in their
 *  order), and the boxes in rows under the project (or columns beside it), however many per
 *  row draws the whole graph largest in this canvas. */
export function placeConfig(nodes: CNode[], mode: "td" | "lr", canvas: { w: number; h: number }): Record<string, Box> {
  const W = 206, H = 62, PAD = 64, GAP = 30;
  const groups = nodes.filter((n) => n.id !== "project" && !n.parent).map((g) => {
    const kids = nodes.filter((n) => n.parent === g.id).map((n) => n.id);
    const n = Math.max(1, kids.length);
    const cols = g.id === "environments" ? Math.min(n, 5) : Math.min(n, Math.max(1, Math.min(4, Math.ceil(Math.sqrt(n) * 1.1))));
    return { id: g.id, kids, cols, w: cols * W + PAD, h: Math.ceil(n / cols) * H + PAD };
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
        g.kids.forEach((k, i) => { pos[k] = at(i); });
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
