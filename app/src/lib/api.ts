// Typed client for the Kodehub HTTP API. The UI never talks to the database directly.

/* eslint-disable @typescript-eslint/no-explicit-any */
import type { Moment } from "./timeline";
import type { RepoLayout } from "./repo";
export type Json = any;

export type Health = "pass" | "fail" | "at_risk" | "uncovered" | "orphan" | "ghost" | "misplaced" | "linked";

/** A test made from a reported bug (review 17.1), and what the test review agent said of it. */
export interface BugTest {
  id: string; key: string; name: string; status: string; in_release: boolean; placed_in?: string; placed_name?: string; retired_at?: string;
  bug?: { title: string; report: string; node?: string | null; reported_by?: string; reported_at?: string; work_item?: string };
  validity?: { verdict: "valid" | "obsolete" | "unsure"; reason?: string; at?: string; approval?: "pending" | "approved" | "rejected" };
}

export interface MapNode {
  id: string;
  key: string;
  level: "project" | "context" | "container" | "component" | "symbol" | "use_case";
  label: string;
  parent: string | null;
  kind?: string;
  language?: string;
  health: Health;
  tests?: number;
  tags?: string[];
  description?: string;
  ghost?: boolean;
  /** Ghost nodes: the work item whose proposal adds them. */
  work_item?: string;
  /** C4 nodes awaiting a human approval (not yet in any release). */
  planned?: boolean;
  action?: string;
  proposed_in?: string[];
  version?: string | null;
  version_at?: string | null;
  changed_since?: boolean;
  /** Viewing the past (D-186): not in the design now; not now as it was then. */
  gone?: boolean;
  differs?: boolean;
  /** Linked from a template (D-184): read-only here. */
  linked?: { link: string; template: string; title: string; pin: string; version: string | null; root: boolean;
    /** The template's newest version, when it is not the one linked. */
    newer?: string | null; versions?: { label: string; release: string; at: string }[] | null };
  /** Outside its C4 parent (D-183): shown orange, left out of test runs, blocks a release. */
  misplaced?: boolean;
  /** Set to expire then (D-182). */
  expires_at?: string | null;
  /** Expired: gone from the open release; a past release still shows it. */
  expired_at?: string | null;
  /** v0.1 in-node badges (spec §8.3). */
  lifecycle?: "planned" | "in_build" | "ready_for_test" | "live";
  requirements?: { own: Record<string, number>; total: Record<string, number> };
  test_counts?: { own: TestTally; total: TestTally };
  in_progress?: number;
  candidates?: number;
  seq?: number;
  /** Use case nodes (UI review 2.4): draft, checking or live. */
  use_case_state?: string;
  /** The node's colour as it resolves (N-5): its own, else the nearest one above it. */
  color?: string;
  /** The node that holds the colour. */
  color_source?: string;
  color_inherited?: boolean;
}

/** One inherited property as it resolves for a node (build spec N-5). */
export interface InheritedValue { property?: string; value: Json; inherited: boolean; source: string | null; via: string | null }
export interface Inherited { id: string; type: string; properties: Record<string, InheritedValue> }
export interface BuildTargets { build_targets: string[]; source: string | null; inherited: boolean; via?: string }

export interface TestTally {
  passed: number;
  failed: number;
  total: number;
  built: number;
  last_run?: string | null;
}

export interface MapEdge {
  id: string;
  source: string;
  target: string;
  kind: string;
  label?: string | null;
}

export interface MapData {
  /** Set when a point in time is shown (D-186). */
  moment?: { at: string; changed_at: string | null; by: string | null; note: string | null; approximate: boolean } | null;
  mission: Json;
  nodes: MapNode[];
  edges: MapEdge[];
  at: string | null;
  /** The release shown (the current one unless `at` names another). */
  release?: { id: string; label: string; name?: string; state: string; current: boolean };
}

export interface Requirement {
  _key: string;
  _id: string;
  title: string;
  statement: string;
  intent?: string;
  constraints: string[];
  examples: Example[];
  edge_cases: Example[];
  out_of_scope: string[];
  revision: number;
  at_risk: boolean;
  status: string;
  tests: { test: string; name: string; status: string; language: string }[];
  /** Nodes the requirement applies to (inherited by everything beneath them). */
  applies_to: string[];
  tags: string[];
  kind?: string;
  path?: Json;
  history_count?: number;
}

export interface Example {
  description: string;
  input: Json;
  expected: Json;
}

/** Coverage of the requirements sharing a tag (tags replace v0.1 requirement groups). */
export interface TagCoverage {
  tag: string;
  status: string;
  members: string[];
}

/** A work item's proposal (D-058). `_key` is the work item key. */
export interface Proposal {
  _key: string;
  work_item: string;
  release?: string;
  agent_type?: string;
  work_state?: string;
  title: string;
  intent: string;
  state: string;
  requirements: string[];
  plan: Json;
  proposals: Record<string, Json>;
  reviews: Json[];
  test_results: Json[];
  rounds: number;
  decisions: string[];
  activity: { role: string; message: string; at: string }[];
  history: { state: string; at: string; by: string; note: string }[];
  transcripts?: Json[];
  error?: string | null;
  created_at: string;
  accepted_at?: string;
  accepted_versions?: Record<string, string>;
  /** Set when a person (or the circuit breaker) rolled this accepted work back (H-19). */
  rolled_back?: { at: string; by: string; reason?: string } | null;
  checks?: Json;
}

/** A release: the project-level snapshot (D-059, D-076). `label` is computed by the server
 *  from the saved numbers; `candidate`, `tests_passed`, `use_cases_passed` and `complete` come
 *  with a single release (`api.release`), not with the list. */
export interface Release {
  _key: string;
  _id: string;
  /** major.minor.patch[-prerelease][+build_metadata] */
  label: string;
  major: number;
  minor: number;
  patch: number;
  prerelease?: string;
  build_metadata?: string;
  /** An optional human name. */
  name?: string;
  /** The linked templates that went out in it, when it was frozen (D-185). */
  templates?: { template: string; title: string; version: string }[];
  /** Merkle-style hash of everything in the release. */
  root_hash: string;
  number: number;
  candidate?: boolean;
  tests?: number;
  tests_passed?: boolean;
  tests_not_passed?: string[];
  use_cases_passed?: boolean;
  complete?: boolean;
  build_targets?: Json[];
  state: "open" | "frozen";
  based_on: string | null;
  hotfix_of?: string | null;
  current: boolean;
  running_in: string[];
  created_at: string;
  frozen_at?: string;
}

/** The key of a release id (paths take keys). */
export const releaseKey = (id: string) => id.split("/").pop() ?? id;

/** A node key without its project prefix (`<project>.<local>` → `<local>`), for display. */
export const localKey = (idOrKey: string) => {
  const k = idOrKey.split("/").pop() ?? idOrKey;
  const i = k.indexOf(".");
  return i >= 0 ? k.slice(i + 1) : k;
};

/** A node id without its project prefix (`code/<project>.x` → `code/x`), for test ids. */
export const localId = (id: string) => {
  const i = id.indexOf("/");
  return i >= 0 ? `${id.slice(0, i)}/${localKey(id)}` : localKey(id);
};

/** Base URL: same origin in the browser (Vite proxy / static serving); explicit in Tauri. */
/** What one layer changes in a prompt (D-188). */
export interface PromptChange { mode: "wrap" | "adjust" | "replace"; prefix?: string; suffix?: string; edits?: { find: string; replace: string }[]; text?: string }
export interface AgentLayer {
  name: string; scope: string; inherited: string; own: PromptChange | null; full: string; can_edit: boolean;
  layers: { scope: string; mode: string; missed: string[] }[];
  runs_on: Record<"model" | "backend" | "credential", { value: string; source: string } | undefined>;
}

export function apiBase(): string {
  const w = window as Json;
  const override = (() => {
    try {
      return localStorage.getItem("kodehub.server") ?? "";
    } catch {
      return "";
    }
  })();
  if (override) return override.replace(/\/$/, "");
  if (w.__TAURI_INTERNALS__) return "http://127.0.0.1:7878";
  return "";
}

function store(key: string): string | null {
  try { return localStorage.getItem(key); } catch { return null; }
}
function storeSet(key: string, v: string | null) {
  try { if (v === null) localStorage.removeItem(key); else localStorage.setItem(key, v); } catch { /* private mode */ }
}

/** Session token of the signed-in human (never sent anywhere but the Kodehub server). */
export const session = {
  token: (): string | null => store("kodehub.session"),
  set: (t: string | null) => storeSet("kodehub.session", t),
  project: (): string | null => store("kodehub.project"),
  setProject: (p: string | null) => storeSet("kodehub.project", p),
};

/** Query string carrying the session and project, for WebSockets (they cannot set headers). */
export function authQuery(): string {
  const q = new URLSearchParams();
  const t = session.token();
  const p = session.project();
  if (t) q.set("token", t);
  if (p) q.set("project", p);
  const s = q.toString();
  return s ? `?${s}` : "";
}

export function wsUrl(path: string): string {
  const base = apiBase();
  const full = path + (path.includes("?") ? authQuery().replace("?", "&") : authQuery());
  if (base) return base.replace(/^http/, "ws") + full;
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  return `${proto}//${location.host}${full}`;
}

export class ApiError extends Error {
  constructor(public status: number, message: string) {
    super(message);
  }
}

async function call<T = Json>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {};
  if (body !== undefined) headers["content-type"] = "application/json";
  const token = session.token();
  if (token) headers["authorization"] = `Bearer ${token}`;
  const project = session.project();
  if (project) headers["x-kodehub-project"] = project;
  const res = await fetch(apiBase() + path, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  let data: Json = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = text;
  }
  if (res.status === 401 && !path.startsWith("/api/auth/")) {
    session.set(null);
    window.dispatchEvent(new Event("kodehub:signed-out"));
  }
  if (!res.ok) throw new ApiError(res.status, (data && data.error) || String(data) || res.statusText);
  return data as T;
}

export const api = {
  health: () => call("GET", "/health"),
  authStatus: () => call<{ has_users: boolean; open_registration: boolean }>("GET", "/api/auth/status"),
  login: (username: string, password: string) => call<{ token: string; user: Json }>("POST", "/api/auth/login", { username, password }),
  register: (username: string, password: string, display_name: string) =>
    call<{ token: string; user: Json }>("POST", "/api/auth/register", { username, password, display_name }),
  logout: () => call("POST", "/api/auth/logout"),
  me: () => call<Json>("GET", "/api/me"),
  /** Change the caller's own display name (or e-mail address). */
  patchMe: (b: { display_name?: string; email?: string | null }) => call<Json>("PATCH", "/api/me", b),
  /** Change the caller's own password; their other sessions end. */
  changePassword: (current: string, next: string) => call<Json>("POST", "/api/me/password", { current, new: next }),
  projects: () => call<Json[]>("GET", "/api/projects"),
  /** Read a Git repository in a throwaway container: its code is kept for the next call, its layout comes back. */
  readRepository: (b: { url: string; ref?: string; token?: string }) =>
    call<{ id: string; url: string; commit: string; pieces: number; files: number; left_out?: { path: string; why: string }[]; layout: RepoLayout }>("POST", "/api/projects/from-repository/read", b),
  projectFromRepository: (b: Json) => call<{ id: string; name: string; applied: { imported: number; opaque: number } }>("POST", "/api/projects/from-repository", b),
  createProject: (b: Json) => call<Json>("POST", "/api/projects", b),
  openProject: (id: string) => call<Json>("POST", `/api/projects/${id}/open`),
  commonContexts: () => call<{ name: string; description: string }[]>("GET", "/api/projects/contexts"),
  users: () => call<{ key: string; display_name: string }[]>("GET", "/api/users"),
  orgs: () => call<Json[]>("GET", "/api/orgs"),
  /** Every account, with who is an admin and who is blocked (a system admin only). */
  allUsers: () => call<{ key: string; display_name: string; is_admin: boolean; disabled: boolean; created_at: string }[]>("GET", "/api/users?all=true"),
  addUser: (b: { username: string; password: string; display_name: string }) => call<Json>("POST", "/api/users", b),
  setUserAdmin: (user: string, admin: boolean) => call<Json>("PUT", `/api/users/${encodeURIComponent(user)}/admin`, { admin }),
  setUserDisabled: (user: string, disabled: boolean) => call<Json>("PUT", `/api/users/${encodeURIComponent(user)}/disabled`, { disabled }),
  orgMembers: (org: string) => call<{ members: Json[] }>("GET", `/api/orgs/${encodeURIComponent(org)}/members`).then((r) => r.members),
  setOrgMember: (org: string, user: string, role: string) => call<Json>("PUT", `/api/orgs/${encodeURIComponent(org)}/members/${encodeURIComponent(user)}`, { role }),
  removeOrgMember: (org: string, user: string) => call<Json>("DELETE", `/api/orgs/${encodeURIComponent(org)}/members/${encodeURIComponent(user)}`),
  /** Where an environment's releases are delivered. */
  putDeployer: (key: string, b: { kind: string; address?: string }) => call<Json>("PUT", `/api/deployers/${encodeURIComponent(key)}`, b),
  createOrg: (name: string) => call<Json>("POST", "/api/orgs", { name }),
  shares: (id: string) => call<Json>("GET", `/api/projects/${id}/shares`),
  share: (id: string, grantee: string, permission: string | null) => call<Json>("PUT", `/api/projects/${id}/shares`, { grantee, permission }),
  // v0.1: philosophy, cascade, use cases, lifecycle
  philosophy: () => call<Json>("GET", "/api/philosophy"),
  setPhilosophy: (text: string, raw_transcript?: string) => call<Json>("PUT", "/api/philosophy", { text, raw_transcript }),
  cascade: (node: string) => call<Json>("GET", `/api/cascade?node=${encodeURIComponent(node)}`),
  requirementsBy: (q: { kind?: string; level?: string }) =>
    call<Json[]>("GET", `/api/requirements-by?${new URLSearchParams(q as Record<string, string>).toString()}`),
  pushDown: () => call<Json[]>("GET", "/api/push-down"),
  nodeTests: (node: string) => call<Json[]>("GET", `/api/node-tests?node=${encodeURIComponent(node)}`),
  nodeVersions: (node: string) => call<Json[]>("GET", `/api/node-versions?node=${encodeURIComponent(node)}`),
  useCases: () => call<Json[]>("GET", "/api/use-cases"),
  createUseCase: (b: Json) => call<Json>("POST", "/api/use-cases", b),
  useCase: (key: string) => call<Json>("GET", `/api/use-cases/${key}`),
  linkUseCase: (key: string, edge: string, to: string) => call<Json>("POST", `/api/use-cases/${key}/links`, { edge, to }),
  setUseCaseState: (key: string, state: string) => call<Json>("POST", `/api/use-cases/${key}/state`, { state }),
  // work queue, schedules, approvals, notifications
  workItems: (state?: string) => call<Json[]>("GET", `/api/work-items${state ? `?state=${state}` : ""}`),
  queueStats: () => call<Json>("GET", "/api/queue/stats"),
  // agents wrapped by the CLI: their sessions, the nodes they hold, and their negotiations
  agentSessions: () => call<Json[]>("GET", "/api/agent-sessions"),
  locks: () => call<{ locks: Json[] }>("GET", "/api/workflow/locks").then((r) => r.locks ?? []),
  negotiations: () => call<{ negotiations: Json[] }>("GET", "/api/workflow/negotiations").then((r) => r.negotiations ?? []),
  cancelWork: (key: string) => call<Json>("POST", `/api/work-items/${key}/cancel`),
  unblock: () => call<Json>("POST", "/api/work-items/unblock"),
  schedules: () => call<Json[]>("GET", "/api/schedules"),
  replanSchedules: () => call<Json[]>("POST", "/api/schedules/replan"),
  setScheduleEnabled: (key: string, enabled: boolean) => call<Json>("POST", `/api/schedules/${key}/enabled`, { enabled }),
  testNow: (target: string) => call<Json>("POST", "/api/test-now", { target }),
  // bug reports become tests; the test review agent keeps tests valid (review 17, D-178)
  reportBug: (b: { title: string; report: string; node?: string | null }) => call<Json>("POST", "/api/bugs", b),
  // expire and delete (D-182)
  expireNode: (id: string, at?: string | null) => call<Json>("POST", "/api/design/nodes/expire", { id, at: at ?? null }),
  /** Put a node back as it was at a point in time (D-186). */
  restoreAt: (id: string, at: string, until?: string | null) => call<Json>("POST", "/api/design/nodes/restore", { id, at, until: until ?? null }),
  restoreNode: (id: string, release?: string | null, until?: string | null) => call<Json>("POST", "/api/design/nodes/restore", { id, release: release ?? null, until: until ?? null }),
  deleteCheck: (id: string) => call<{ name: string; blocker: string | null }>("GET", `/api/design/nodes/delete-check?id=${encodeURIComponent(id)}`),
  deleteNode: (id: string, confirm: string) => call<Json>("POST", "/api/design/nodes/delete", { id, confirm }),
  moveNode: (id: string, parent: string | null) => call<Json>("POST", "/api/design/nodes/move", { id, parent }),
  // templates (D-184)
  templateOwners: () => call<{ id: string; label: string }[]>("GET", "/api/templates/owners"),
  saveTemplate: (b: { node: string; title: string; description: string; owner: string; allow_link: boolean; allow_clone: boolean }) =>
    call<import("../components/Templates").Template>("POST", "/api/templates", b),
  searchTemplates: (q: string, level: string, mode: string) =>
    call<import("../components/Templates").Template[]>("GET", `/api/templates?q=${encodeURIComponent(q)}&level=${encodeURIComponent(level)}&mode=${mode}`),
  importTemplates: (picks: { template: string; mode: string; pin: string }[]) => call<Json>("POST", "/api/templates/import", { picks }),
  deleteTemplate: (key: string) => call<Json>("DELETE", `/api/templates/${encodeURIComponent(key)}`),
  relink: (link: string, release: string) => call<Json>("POST", `/api/templates/links/${encodeURIComponent(link)}/version`, { release }),
  linkToClone: (link: string) => call<Json>("POST", `/api/templates/links/${encodeURIComponent(link)}/clone`, {}),
  unlink: (link: string) => call<Json>("DELETE", `/api/templates/links/${encodeURIComponent(link)}`),
  bugTests: () => call<BugTest[]>("GET", "/api/bugs"),
  reviewTests: () => call<{ queued: string | null; already_queued: boolean }>("POST", "/api/tests/review"),
  approvals: (state = "pending") => call<Json[]>("GET", `/api/approvals?state=${state}`),
  decide: (key: string, approve: boolean, note = "") => call<Json>("POST", `/api/approvals/${key}/decide`, { approve, note }),
  notifications: () => call<Json[]>("GET", "/api/notifications?unread=true"),
  readNotification: (key: string) => call<Json>("POST", `/api/notifications/${key}/read`),
  createWorkItem: (b: { agent_type: string; kind: string; target: string; acceptance_tests?: string[]; task: Json; priority?: number }) => call<Json>("POST", "/api/work-items", b),
  kickoff: (project: string) => call<Json>("POST", `/api/projects/${project}/kickoff`),
  testContainerTypes: () => call<Json[]>("GET", "/api/test-container-types"),
  // the Design graph (UI review 3.1): a person adds nodes and relationships directly
  createDesignNode: (b: { level: string; name: string; parent?: string | null; description?: string }) => call<{ id: string }>("POST", "/api/design/nodes", b),
  /** Change a node's own properties (the server's ontology check refuses anything else). */
  patchNode: (collection: string, key: string, patch: Json) => call<Json>("PATCH", `/api/nodes/${collection}/${encodeURIComponent(key)}`, patch),
  createEdge: (collection: string, from: string, to: string, data: Json = {}) => call<Json>("POST", `/api/edges/${collection}`, { from, to, data }),
  deleteEdge: (collection: string, from: string, to: string) =>
    call<Json>("DELETE", `/api/edges/${collection}?from=${encodeURIComponent(from)}&to=${encodeURIComponent(to)}`),
  agentTypes: () => call<{ agents: Json[]; permissions: { name: string; description: string }[] }>("GET", "/api/agent-types"),
  putAgentType: (name: string, patch: Json) => call<Json>("PUT", `/api/agent-types/${encodeURIComponent(name)}`, patch),
  /** One agent type at one scope: what it inherits, this scope's own change, and the result. */
  agentLayer: (scope: string, name: string) => call<AgentLayer>("GET", `/api/scopes/${encodeURIComponent(scope)}/agent-types/${encodeURIComponent(name)}`),
  putAgentLayer: (scope: string, name: string, patch: Json) => call<AgentLayer>("PUT", `/api/scopes/${encodeURIComponent(scope)}/agent-types/${encodeURIComponent(name)}`, patch),
  agentTypePrompt: (name: string) => call<{ name: string; builtin: string; full: string }>("GET", `/api/agent-types/${encodeURIComponent(name)}/prompt`),
  // layered settings, credentials, agent users and tokens
  scopeSettings: (scope: string) => call<Json>("GET", `/api/scopes/${scope}/settings`),
  setSetting: (scope: string, key: string, value: Json) => call<Json>("PUT", `/api/scopes/${scope}/settings/${key}`, { value }),
  clearSetting: (scope: string, key: string) => call<Json>("DELETE", `/api/scopes/${scope}/settings/${key}`),
  credentials: (scope: string) => call<Json[]>("GET", `/api/credentials?scope=${encodeURIComponent(scope)}`),
  putCredential: (b: { scope: string; provider: string; kind: string; secret: string; label?: string }) => call<Json>("POST", "/api/credentials", b),
  deleteCredential: (id: string) => call<Json>("DELETE", `/api/credentials/${id}`),
  agentUsers: () => call<Json[]>("GET", "/api/agent-users"),
  createAgentUser: (name: string) => call<Json>("POST", "/api/agent-users", { name }),
  tokens: () => call<Json[]>("GET", "/api/tokens"),
  createToken: (agent: string, name: string, projects: string[] | null, permission: string) =>
    call<Json>("POST", "/api/tokens", { agent, name, projects, permission }),
  revokeToken: (id: string) => call<Json>("DELETE", `/api/tokens/${id}`),
  // the Git sync is run by the CLI; the app shows what is ready and what waits (build spec A4.2)
  syncPlan: () => call<Json>("GET", "/api/sync/plan"),
  backup: () => call<Json>("POST", "/api/backups"),
  /** Where whole-hub backups go (nothing secret) and the last one made. */
  backupStatus: () => call<{ destination: Json; last_hub_backup: Json | null }>("GET", "/api/backups"),
  /** Back up the whole hub (database and object store) to the stored destination: the system admin. */
  hubBackup: () => call<Json>("POST", "/api/hub/backup"),
  /** Agent guardrails: the limits in force and the suspended agents. */
  guardrails: () => call<{ limits: Json; suspended: Json[] }>("GET", "/api/guardrails"),
  resumeAgent: (agent: string) => call<Json>("POST", "/api/guardrails/resume", { agent }),
  rollbacks: () => call<{ rollbacks: Json[]; mode: string }>("GET", "/api/rollbacks"),
  rollbackWork: (b: { agent?: string; work_items?: string[]; mode?: string; reason?: string }) => call<Json>("POST", "/api/rollbacks", b),
  setAgentWorker: (key: string, worker: boolean) => call<Json>("PUT", `/api/agent-users/${encodeURIComponent(key)}/worker`, { worker }),
  /** Where the hub keeps objects: the saved choice (no secret) and what the storage service does now. */
  objectStore: () => call<{ chosen: Json; live: Json }>("GET", "/api/object-store"),
  setObjectStore: (choice: Json) => call<{ chosen: Json; live: Json }>("PUT", "/api/object-store", choice),
  seed: (path: string) => call("POST", "/api/seed", { path }),
  map: (at?: string | null) => call<MapData>("GET", "/api/map" + (at ? `?at=${encodeURIComponent(at)}` : "")),
  requirements: () => call<{ requirements: Requirement[]; tags: TagCoverage[]; summary: Record<string, number> }>("GET", "/api/requirements"),
  requirement: (key: string) => call<Requirement>("GET", `/api/requirements/${key}`),
  requirementHistory: (key: string) => call<Json[]>("GET", `/api/requirements/${key}/history`),
  updateRequirement: (key: string, patch: Json) => call("PATCH", `/api/requirements/${key}`, { patch }),
  addEdgeCase: (key: string, e: Example) => call("POST", `/api/requirements/${key}/edge_cases`, e),
  addExample: (key: string, e: Example & { run?: string }) => call("POST", `/api/requirements/${key}/examples`, e),
  createRequirement: (r: Json) => call("POST", "/api/requirements", r),
  symbol: (key: string) => call<Json>("GET", `/api/symbols/${key}`),
  symbols: () => call<Json[]>("GET", "/api/symbols"),
  run: (symbol: string, args: Json, environment: string, token?: string) =>
    call<Json>("POST", "/api/run", { symbol, args, environment, token }),
  runTests: (scope?: Json) => call<Json>("POST", "/api/tests/run", { scope: scope ?? { kind: "all" } }),
  // work-item proposals (D-058)
  proposals: (open = false) => call<Proposal[]>("GET", `/api/proposals${open ? "?open=true" : ""}`),
  proposal: (key: string) => call<Proposal>("GET", `/api/work-items/${key}/proposal`),
  openProposal: (b: Json) => call<Proposal>("POST", "/api/proposals", b),
  proposeVersion: (key: string, b: Json) => call("POST", `/api/work-items/${key}/proposal/versions`, b),
  manualEdit: (symbol: string, body: string) => call("POST", "/api/manual-edit", { symbol, body }),
  resolve: (key: string, choice: string, rationale: string, to: "building" | "testing") =>
    call("POST", `/api/work-items/${key}/proposal/resolve`, { choice, rationale, to }),
  applyChat: (key: string, apply: boolean) => call("POST", `/api/chat/${key}/apply`, { apply }),
  plan: (key: string, plan: Json) => call("POST", `/api/work-items/${key}/proposal/plan`, { plan, by: "human" }),
  approve: (key: string) => call("POST", `/api/work-items/${key}/proposal/approve`, { by: "human" }),
  reject: (key: string, reason: string) => call("POST", `/api/work-items/${key}/proposal/reject`, { by: "human", reason }),
  accept: (key: string) => call("POST", `/api/work-items/${key}/proposal/accept`, { by: "human" }),
  resume: (key: string) => call("POST", `/api/work-items/${key}/proposal/run`),
  replan: (key: string) => call("POST", `/api/work-items/${key}/proposal/replan`),
  transition: (key: string, to: string, note = "") => call("POST", `/api/work-items/${key}/proposal/transition`, { to, note, by: "human" }),
  agents: () => call<Json>("GET", "/api/agents"),
  chatHistory: () => call<Json[]>("GET", "/api/chat"),
  chat: (message: string, references: string[]) => call<Json>("POST", "/api/chat", { message, references }),
  decisions: () => call<Json[]>("GET", "/api/decisions"),
  timeline: () => call<{ events: Json[]; start: string | null; now: string; moments: Moment[] }>("GET", "/api/timeline"),
  version: (key: string) => call<Json>("GET", `/api/versions/${encodeURIComponent(key)}`),
  coverage: () => call<Json>("GET", "/api/coverage"),
  orphans: () => call<Json[]>("GET", "/api/orphans"),
  duplicates: () => call<Json[]>("GET", "/api/duplicates"),
  nearDuplicates: (t: number) => call<{ exact: Json[]; near: Json[] }>("GET", `/api/duplicates?near=${t}`),
  settings: () => call<Json>("GET", "/api/settings"),
  patchAgents: (p: Json) => call<Json>("PATCH", "/api/settings/agents", p),
  /** The ontology as stored in the graph (build spec A10). */
  ontology: () => call<import("./ontology").Ontology>("GET", "/api/ontology"),
  /** The cluster and its hubs (plural nodes) with their member counts. */
  hubs: () => call<Json>("GET", "/api/hubs"),
  /** A child hub under a hub of the same kind (system admin). */
  createHub: (parent: string, name: string, defaults?: Json) => call<Json>("POST", "/api/hubs", { parent, name, ...(defaults ? { defaults } : {}) }),
  /** A hub's defaults for its members' inherited properties: the whole set (system admin). */
  setHubDefaults: (hub: string, defaults: Json) => call<Json>("PATCH", `/api/hubs/${encodeURIComponent(hub)}`, { defaults }),
  hubMembers: (hub: string) => call<{ hub: string; member_count: number; members: string[] }>("GET", `/api/hubs/${encodeURIComponent(hub)}/members`),
  moveHubMember: (hub: string, member: string) => call<Json>("PUT", `/api/hubs/${encodeURIComponent(hub)}/members`, { member }),
  /** An inherited property of a user, remote agent, org or project (its own account-level node). */
  setAccountInherited: (id: string, property: string, value?: Json) =>
    call<InheritedValue>("PUT", "/api/global/inherited", value === undefined ? { id, property } : { id, property, value }),
  setClusterDefaults: (defaults: Json) => call<Json>("PUT", "/api/cluster/defaults", { defaults }),
  /** The inherited properties of a node of the open project, each with its value and source. */
  inherited: (id: string) => call<Inherited>("GET", `/api/inherited?id=${encodeURIComponent(id)}`),
  /** Set an inherited property on the node itself, or clear it (no value) to inherit again. */
  setInherited: (id: string, property: string, value?: Json) =>
    call<InheritedValue>("PUT", "/api/inherited", value === undefined ? { id, property } : { id, property, value }),
  /** The platforms a container or component is built for, and where the list comes from. */
  buildTargets: (node: string) => call<BuildTargets>("GET", `/api/build-targets?node=${encodeURIComponent(node)}`),
  /** Declare them on the node; `null` removes the node's own list so it inherits again. */
  setBuildTargets: (node: string, build_targets: string[] | null) => call<BuildTargets>("PUT", "/api/build-targets", { node, build_targets }),
  // releases are project-level snapshots; deployments carry them into environments (D-059, D-060)
  releases: () => call<Release[]>("GET", "/api/releases"),
  /** Whether new work is being claimed, for the installation and this project (O-12). */
  opsStatus: () => call<Json>("GET", `/api/ops/status${session.project() ? `?project=${encodeURIComponent(session.project()!)}` : ""}`),
  /** What the download of a release holds: file name, size, manifest (F-6). */
  releaseContents: (id: string) => call<Json>("GET", `/api/releases/${localKey(id)}/contents`),
  /** The release as one archive: the release, the project as files, its built artifacts. */
  downloadRelease: async (id: string): Promise<{ name: string; blob: Blob }> => {
    const headers: Record<string, string> = {};
    const token = session.token();
    if (token) headers["authorization"] = `Bearer ${token}`;
    const project = session.project();
    if (project) headers["x-kodehub-project"] = project;
    const res = await fetch(`${apiBase()}/api/releases/${localKey(id)}/download`, { headers });
    if (!res.ok) throw new ApiError(res.status, (await res.text()) || res.statusText);
    const name = /filename="([^"]+)"/.exec(res.headers.get("content-disposition") ?? "")?.[1] ?? "release.tar";
    return { name, blob: await res.blob() };
  },
  /** One release with whether it is the candidate release and whether everything passed. */
  release: (id: string) => call<Release>("GET", `/api/releases/${releaseKey(id)}`),
  /** Numbers left out are filled by the server from the previous release (patch plus one). */
  newRelease: (r: { name?: string; major?: number; minor?: number; patch?: number; prerelease?: string; build_metadata?: string; based_on?: string; addresses?: string[]; promotion?: { passing_runs: number; approver?: string } }) =>
    call<Release>("POST", "/api/releases", r),
  /** Change an open release's whole label (`1.2.3-beta.1+win64`, or the short `1.2.3a`). */
  /** Change what an open release addresses or its promotion rule (15.2). */
  patchRelease: (id: string, patch: Json) => call<Release>("PATCH", `/api/releases/${releaseKey(id)}`, patch),
  /** Approve a release candidate as released (it is frozen). */
  approveRelease: (id: string) => call<Release>("POST", `/api/releases/${releaseKey(id)}/approve`, {}),
  relabelRelease: (id: string, version: string) => call<Release>("PATCH", `/api/releases/${releaseKey(id)}`, { version }),
  verifyRelease: (id: string) => call<Json>("GET", `/api/releases/${releaseKey(id)}/verify`),
  freezeRelease: (id: string, reason: string) => call<Release>("POST", `/api/releases/${releaseKey(id)}/freeze`, { reason }),
  makeCurrent: (id: string) => call<Release>("POST", `/api/releases/${releaseKey(id)}/current`),
  hotfix: (id: string, name?: string) => call<Release>("POST", `/api/releases/${releaseKey(id)}/hotfix`, { name }),
  diff: (a: string, b: string) => call<Json>("GET", `/api/releases/${releaseKey(a)}/diff/${releaseKey(b)}`),
  environments: () => call<Json[]>("GET", "/api/environments"),
  deployments: (environment?: string) => call<Json[]>("GET", `/api/deployments${environment ? `?environment=${encodeURIComponent(environment)}` : ""}`),
  deployment: (key: string) => call<Json>("GET", `/api/deployments/${key}`),
  /** Give up on a deployment that has not ended. */
  cancelDeployment: (key: string) => call<Json>("POST", `/api/deployments/${key}/cancel`),
  discardScript: (env: string, step: string) => call<Json>("DELETE", `/api/environments/${encodeURIComponent(env)}/scripts/${step}`),
  deploy: (release: string, environment: string, reason = "promote") =>
    call<Json>("POST", "/api/deployments", { release, environment, reason }),
  approveDeployment: (key: string) => call<Json>("POST", `/api/deployments/${key}/approve`),
  retryDeployment: (key: string) => call<Json>("POST", `/api/deployments/${key}/retry`),
  rollback: (env: string) => call<Json>("POST", `/api/environments/${encodeURIComponent(env)}/rollback`),
  mcpCommand: () => call<{ command: string; registered?: boolean }>("GET", "/api/terminal/mcp-command"),
  // documentation (build spec A11, C6)
  /** The project page: one document, read by key, with its cached HTML. Nothing else. */
  projectDocument: (project: string) => call<DocView>("GET", `/api/projects/${encodeURIComponent(project)}/document`),
  /** One node's (or release's) document with the titles of its children. */
  document: (node: string, release?: string | null) =>
    call<DocView>("GET", `/api/documents?node=${encodeURIComponent(node)}${release ? `&release=${encodeURIComponent(release)}` : ""}`),
  documentChildren: (node: string, release?: string | null) =>
    call<{ node: string; children: DocChild[] }>("GET", `/api/documents/children?node=${encodeURIComponent(node)}${release ? `&release=${encodeURIComponent(release)}` : ""}`),
  documentRevisions: (node: string) => call<Json[]>("GET", `/api/documents/revisions?node=${encodeURIComponent(node)}`),
  /** Documentation state per node id (`current`, `stale` or `none`), for the buttons on the graphs. */
  documentStatus: () => call<Record<string, DocStatus>>("GET", "/api/documents/status"),
  writeDocument: (node: string, body: string) => call<DocView>("PUT", "/api/documents", { node, body }),
  /** Keep an image for the project's documents in object storage; the answer carries the
   *  reference to write in a document: `![alt](object:<name>)` (DOC-11). */
  uploadDocumentImage: (data: string) => call<{ name: string; ref: string; markdown: string; url: string; size: number }>("POST", "/api/documents/images", { data }),
  /** A stored document image, read with the session (an <img> request carries none). */
  documentImage: async (name: string): Promise<Blob> => {
    const headers: Record<string, string> = {};
    const token = session.token();
    if (token) headers["authorization"] = `Bearer ${token}`;
    const project = session.project();
    if (project) headers["x-kodehub-project"] = project;
    const res = await fetch(`${apiBase()}/api/documents/images/${name}`, { headers });
    if (!res.ok) throw new ApiError(res.status, `image ${name}: ${res.status}`);
    return res.blob();
  },
  renderDocument: (body: string) => call<{ html: string; body: string }>("POST", "/api/documents/render", { body }),
  decideDocumentProposal: (version: string, accept: boolean) => call<DocView>("POST", "/api/documents/proposals/decide", { version, accept }),
};

/** A document as the API serves it: sanitised HTML of the current revision and where it stands. */
export interface DocView {
  exists: boolean;
  node: string;
  kind?: string;
  title?: string;
  html?: string;
  version?: string;
  written_by?: string;
  written_at?: string;
  human?: boolean;
  /** The node version the text was written from, and the node's version now. */
  written_against?: string | null;
  current_version?: string | null;
  stale: boolean;
  frozen?: boolean;
  pinned?: boolean;
  /** Release documents: false while the release is open. */
  final?: boolean;
  release?: { id: string; label: string; state: string };
  proposals?: { version: string; written_by: string; written_at: string; reason?: string; html: string }[];
  children?: DocChild[];
}

export interface DocChild { node: string; title: string; level: string; has_doc: boolean; stale: boolean }
export interface DocStatus { state: "current" | "stale" | "none"; written_against?: string | null; current_version?: string | null; proposed?: number }
