import { DESIGN_LABEL } from "./labels";

// Labels and explanations for the project settings shown on the Configuration graph
// (UI review 1.3–1.7). Each explanation says what the setting does, its default, what turning
// it on or off changes, and when to change it.

export interface SettingMeta {
  key: string;
  label: string;
  kind: "select" | "bool" | "number";
  options?: { value: string; label: string }[];
  /** What it does, its default, what changing it does, when to change it. */
  help: string[];
  /** Tuning most projects never touch: listed under "Advanced" on the project node. */
  advanced?: boolean;
  /** The largest value the server accepts (numbers). */
  max?: number;
  /** Whole numbers only. */
  integer?: boolean;
}

export const PROJECT_SETTINGS: SettingMeta[] = [
  {
    key: "agent_backend",
    label: "Agent backend",
    kind: "select",
    options: [
      { value: "claude_code", label: "Claude Code" },
      { value: "api", label: "API" },
      { value: "recorded", label: "Recorded (demo and tests)" },
    ],
    help: [
      "How the agents reach a model. Default: Claude Code.",
      "Claude Code runs the official claude CLI, with your Claude login or a token from Credentials. API calls the Anthropic Messages API with an API key from Credentials.",
      "Recorded calls no model at all: agents replay answers saved in a recording file (the doc 08 demo and the automated tests use it). It needs no credentials, and without a matching recording the agents do no real work.",
      "Change it when you add an API key, or to try the demo without credentials.",
    ],
  },
  {
    key: "pause_all_work",
    label: "Pause all work",
    kind: "bool",
    help: [
      "Stops new work from being claimed on this project: no agent and no worker, Kodehub's or your own, starts anything new. Default: off.",
      "On: work already under way finishes and is accepted as usual; everything else waits in the queue, and nothing is lost. The orchestration agent sees the change within seconds and pauses claiming; the status bar then shows Work paused.",
      "Off: claiming resumes where it stopped. Use it to stop spending while you rethink the design, or before maintenance.",
    ],
  },
  {
    key: "retry_limit",
    label: "Rework cycles before escalating to an architect agent",
    kind: "number",
    help: [
      "How many times a work item may go back for rework (a failed test or a rejected review) before an architect agent takes it over and decides what to do. Default: 3.",
      "Lower it to stop agents looping sooner (and spending less); raise it for hard problems where another try usually works. 0 escalates on the first failure.",
    ],
  },
  {
    key: "blind_review",
    label: "Require a blind code review before promotion",
    kind: "bool",
    help: [
      "Before a change can be accepted, a separate review agent checks it without seeing the coder's reasoning, the plan or the conversation: only the requirement, the tests and the code. It reviews what the code does, not what the coder says it does. Default: on.",
      "On: every change waits for a passing review. It catches bugs and shortcuts the tests miss, and costs one more agent run per change (time and model spend).",
      "Off: changes promote as soon as their tests pass. Faster and cheaper; turn it off only for throwaway or experimental projects.",
    ],
  },
  {
    key: "documentation_depth",
    label: "Documentation depth",
    kind: "select",
    options: [
      { value: "contexts", label: "Contexts only" },
      { value: "containers", label: "Contexts and containers" },
      { value: "components", label: "Down to components" },
      { value: "code", label: "Down to code nodes" },
    ],
    help: [
      "How deep the documentation agent writes documents. Default: down to components, so every context, container and component gets a short document and code nodes do not.",
      "Deeper (code nodes) documents every function and type: more to read and more model spend after each change. Higher (containers or contexts) keeps only the overview.",
      "Change it when the documents are too thin to be useful, or cost more than they are worth.",
    ],
  },
  {
    key: "documentation_model",
    label: "Documentation agent model",
    kind: "select",
    options: [
      { value: "claude-haiku-5-5", label: "Claude Haiku 5.5 (cheapest)" },
      { value: "claude-sonnet-5-5", label: "Claude Sonnet 5.5" },
      { value: "claude-opus-5-5", label: "Claude Opus 5.5" },
    ],
    advanced: true,
    help: [
      "The model the documentation agent uses. It reads one node at a time and writes a short document, so a lightweight, cheap model is enough. Default: Claude Haiku 5.5.",
      "A larger model writes better prose for more spend; the coding agents are not affected. A model set on the documentation agent type itself wins over this.",
    ],
  },
  {
    key: "agent_heartbeat_secs",
    label: "Agent heartbeat (seconds)",
    kind: "number",
    advanced: true,
    help: [
      "How often the Kodehub CLI tells the hub that an agent it started is still running. An agent that misses three heartbeats in a row loses its locks and its claimed work, so another agent can take over. Default: 30.",
      "Lower it to free the work of a crashed agent sooner; raise it on a slow or unreliable network, where a short interval would drop agents that are still working. Between 1 and 3600.",
    ],
  },
  {
    key: "budget_usd",
    label: "Model spend budget (USD)",
    kind: "number",
    help: [
      "The most this project may spend on model calls. When the spend reaches it, agents stop taking new work (work already running finishes). Default: empty, no limit.",
      "Set one before letting agents loose on a large project. Clear the field to remove the limit.",
    ],
  },
  {
    key: "test_budget_pct",
    label: "Largest share of the cluster for tests (%)",
    kind: "number",
    help: [
      "Scheduled tests may use at most this share of the cluster's capacity. If the test cadence would need more, the less frequent schedules are stretched out. The daily full-project run is always kept. Default: 30%.",
      "Raise it if the cluster is mostly idle; lower it if tests slow down builds and agents.",
    ],
  },
  {
    key: "use_case_check",
    label: "Architect checks use cases before they go live",
    kind: "bool",
    help: [
      "When you move a use case from draft to live, an architect agent first checks it against the use cases already live, and stops it if they contradict each other. Default: on.",
      "Off: use cases go live at once, without the check (and without its model cost).",
    ],
  },
  {
    key: "kickoff",
    label: "Creating a project starts the build at once",
    kind: "bool",
    help: [
      "The kickoff chain is how agents start on a new project: an architect agent tidies a spoken philosophy and evaluates the requirements, then one planning agent per context plans its containers and components; the planners queue the test writers, and the test writers the coders.",
      `Default: off. Creating a project starts no agents; you start the build yourself with Start the build, once the ${DESIGN_LABEL} graph says what you want.`,
      "On: the chain starts the moment a project is created from this scope.",
    ],
  },
  {
    key: "agent_caps_hard_limit",
    label: "Most agents at once, of all types together",
    kind: "number",
    integer: true,
    advanced: true,
    help: [
      "A ceiling on how many agents of the built-in types work on this project at the same moment, whatever the cap on each agent type says. Work beyond it waits in the queue. Default: empty, no ceiling (only the caps on the agent types apply).",
      "The orchestration agent lowers the caps of the agent types when a budget is nearly spent; it can never raise this number. Set it to bound spending and load at once; clear the field to remove the ceiling. 0 stops all agents.",
    ],
  },
  {
    key: "negotiation_rounds",
    label: "Negotiation rounds before the higher-priority work item goes first",
    kind: "number",
    integer: true,
    max: 2,
    advanced: true,
    help: [
      "When an agent needs code another agent has locked, the two negotiate who changes what: one waits for the other, they split the work, one work item absorbs the other, or both work separately and merge. After this many rounds without agreement the work item with the higher priority goes first. Default: 2, which is also the most.",
      "Lower it to settle conflicts sooner; 0 settles every conflict by priority at once. No model is asked: a fixed set of rules picks the outcome.",
    ],
  },
  {
    key: "rollback_mode",
    label: "When an agent's work is rolled back",
    kind: "select",
    advanced: true,
    options: [
      { value: "flag", label: "Keep later changes, flag and retest them" },
      { value: "revert", label: "Put later changes back too" },
    ],
    help: [
      "What happens to changes that were built on an agent's work when that work is rolled back. Default: keep them, flag each one and queue its tests again, so nothing else is lost and the tests say what still holds.",
      "Put later changes back too returns every node that depends on the rolled-back work to the version it had before. Choose it when a wrong change must leave no trace downstream. Either way the rollback is written to the audit log and shown on the time slider.",
    ],
  },
  {
    key: "agent_rate_limit",
    label: "Calls one agent may make per minute",
    kind: "number",
    integer: true,
    advanced: true,
    help: [
      "The most calls a single agent may make to the hub in one minute. A call over the limit is refused, and the refusal says when to try again. Default: 600. 0 means no limit.",
      "Lower it to contain an agent that loops; raise it when a busy agent is refused during normal work. Workers that build and test are not counted.",
    ],
  },
  {
    key: "agent_write_quota",
    label: "Writes one agent may make per hour",
    kind: "number",
    integer: true,
    advanced: true,
    help: [
      "The most changes a single agent may write to the graph in one hour. A write over the quota is refused until the hour has passed; reading still works. Default: 2000. 0 means no quota.",
      "Lower it to limit how much one agent can change before a person looks; raise it for large imports done by an agent.",
    ],
  },
  {
    key: "circuit_breaker_failures",
    label: "Failed test rounds before an agent is suspended",
    kind: "number",
    integer: true,
    advanced: true,
    help: [
      "When an agent's changes fail their tests this many times inside the window below, the agent is suspended and its recent changes are rolled back. A person resumes it on the External agents node. Default: 3. 0 never suspends.",
      "Lower it to stop a misbehaving agent sooner; raise it when agents are suspended for ordinary trial and error. No model is asked: the count alone decides.",
    ],
  },
  {
    key: "circuit_breaker_window_minutes",
    label: "Window for counting failed test rounds (minutes)",
    kind: "number",
    integer: true,
    max: 10080,
    advanced: true,
    help: [
      "The length of time in which an agent's failed test rounds are counted towards its suspension. Failures older than this no longer count. Default: 60 minutes; at least 1, at most 10080 (one week).",
      "Shorten it so only a burst of failures suspends an agent; lengthen it to catch an agent that fails slowly but steadily.",
    ],
  },
  {
    key: "overlap_absorb_threshold",
    label: "Overlap at which one work item absorbs another (0 to 1)",
    kind: "number",
    max: 1,
    advanced: true,
    help: [
      "Before work starts, each work item says which nodes it intends to touch. When two items overlap by at least this share (shared nodes divided by all nodes of both), the newer one is folded into the older; below it they run one after the other. Default: 0.6.",
      "Lower it to merge overlapping work more eagerly (fewer agents, larger changes); raise it towards 1 to keep work items separate unless they are nearly the same.",
    ],
  },
  {
    key: "source_inline_max_bytes",
    label: "Largest source body kept in the graph (bytes)",
    kind: "number",
    integer: true,
    advanced: true,
    help: [
      "A source body larger than this is kept whole in the object store, and the graph holds only its hash and where it is. Reading it gives back the same text. Default: 262144 (256 KiB).",
      "Lower it when large imported files slow the graph database down. 0 keeps every body in the graph; any other value must be at least 1024.",
      "It applies to bodies written from now on: bodies already stored stay where they are.",
    ],
  },
  {
    key: "parent_ready_requires_children",
    label: "A parent waits for all its children before it is ready for test",
    kind: "bool",
    advanced: true,
    help: [
      "A context, container or component is shown as ready for test only when nothing beneath it is still planned or in build. Default: on.",
      "Off: a parent counts as ready for test as soon as one part beneath it is, so its tests can be scheduled while other parts are still being built. Turn it off only if you want early, partial test runs.",
    ],
  },
];

/** Settings in the server's registry that have their own editor on another node of the
 *  Configuration graph (each with a help icon there), so they have no row on the project node. */
export const SHOWN_ON_OTHER_NODES: Record<string, string> = {
  agent_caps: "each agent type node (At most this many at once)",
  agent_prompts: "each agent type node (Start-up prompt), here and on the Admin tab",
  agent_defaults: "each agent type on the Admin tab (Model, Backend, Login)",
  agent_compute: "each agent type node (Compute)",
  hub_runs: "each agent type node (Who does this work): the roles this installation's own agents take; the Testing and Build parts are set by hosted-ops",
  test_cadence: "the project lightbox's Test schedule section (Default per level)",
  test_node_schedules: "the Test schedule section of each project, context, container, component, code and test lightbox",
  test_on_update: "the Test schedule section of each lightbox (Test every time it is updated)",
  test_parent_runs_count: "the project lightbox's Test schedule section (A passing parent run counts)",
  db_backup_hours: "the Backups node",
  backup_destination: "the Backups node (Where whole-hub backups go)",
  required_worker: "the External agents node (Required worker)",
  environments: "the Environments box",
  git_sync_granularity: "the Git sync node (Sync to Git)",
  git_sync_timer_minutes: "the Git sync node (Every (minutes), shown with the timer)",
  git_sync_remote: "the Git sync node (Repository)",
  embedding: "the project lightbox's Embedding section (the model template search uses to compare ideas)",
};

/** Settings in the server's registry that the Configuration graph does not show, with the
 *  reason. A test walks the registry and fails when a setting is neither shown with help nor
 *  listed here (build spec C1.5). */
export const NOT_SHOWN: Record<string, string> = {
  session_ttl_hours: "belongs to a person's account, not to a project",
  token_max_lifetime_days: "belongs to a person's account, not to a project",
  open_registration: "applies to the whole installation: on the Admin tab, under People",
  lease_secs: "registered, but no code reads it yet (workers pass their own lease length)",
  test_levels_up: "registered, but no code reads it yet",
  agent_model: "the model for every agent role without one of its own; the model of a role is set on its agent type",
  ephemeral_containers: "applies to the whole installation (app scope only): how many build, test and agent containers run at once",
};

export const CADENCE_LEVELS = ["code", "component", "container", "context", "project"] as const;
export type CadenceLevel = (typeof CADENCE_LEVELS)[number];
export const UNITS = [
  { value: "minutes", hours: 1 / 60 },
  { value: "hours", hours: 1 },
  { value: "days", hours: 24 },
] as const;

/** `off`: the level has no timer (stored as "off"); only for component, container and context. */
export interface CadenceRow { level: CadenceLevel; every: string; unit: string; onLanding?: boolean; off?: boolean }
/** Levels that can be turned off: the ones between code and the project (the daily
 *  full-project run is always kept, and code runs when it lands or on its own interval). */
export const canBeOff = (level: CadenceLevel) => level === "component" || level === "container" || level === "context";

/** The stored `test_cadence` object → editable rows. */
export function cadenceRows(v: Record<string, unknown> | null | undefined): CadenceRow[] {
  const rows: CadenceRow[] = [];
  for (const level of CADENCE_LEVELS) {
    const raw = level === "code" ? v?.code : v?.[`${level}_hours`];
    if (raw === undefined || raw === null) continue;
    if (raw === "on_landing") { rows.push({ level, every: "", unit: "hours", onLanding: true }); continue; }
    if (raw === "off") { rows.push({ level, every: "", unit: "hours", off: true }); continue; }
    const h = Number(raw);
    const unit = h >= 24 && h % 24 === 0 ? "days" : h < 1 ? "minutes" : "hours";
    const n = h / (UNITS.find((u) => u.value === unit)!.hours);
    rows.push({ level, every: String(Math.round(n * 100) / 100), unit });
  }
  return rows;
}

/** Rows → the stored `test_cadence` object, or an error message. */
export function cadenceValue(rows: CadenceRow[]): { value?: Record<string, unknown>; error?: string } {
  const out: Record<string, unknown> = {};
  for (const r of rows) {
    if (r.level === "code" && r.onLanding) { out.code = "on_landing"; continue; }
    if (r.off && canBeOff(r.level)) { out[`${r.level}_hours`] = "off"; continue; }
    const n = Number(r.every);
    if (!r.every.trim() || !Number.isFinite(n) || n <= 0) return { error: `${r.level}: enter an interval above 0` };
    const hours = n * (UNITS.find((u) => u.value === r.unit)?.hours ?? 1);
    if (r.level === "project" && hours > 24) return { error: "project: the full run happens at least daily (24 hours at most)" };
    out[r.level === "code" ? "code" : `${r.level}_hours`] = Math.round(hours * 10000) / 10000;
  }
  return { value: out };
}

/** The named compute levels an agent type can be given (build spec F-3); the server holds the
 *  same list (`COMPUTE_LEVELS` in kodehub-store/src/settings.rs). */
export const COMPUTE_LEVELS = [
  { value: "small", label: "Small", cpu: "500m", memory: "512Mi" },
  { value: "medium", label: "Medium", cpu: "1", memory: "2Gi" },
  { value: "large", label: "Large", cpu: "2", memory: "4Gi" },
  { value: "xlarge", label: "Extra large", cpu: "4", memory: "8Gi" },
] as const;

/** The stored `agent_compute` map with one type's level set, or removed (`null`). */
export function withCompute(all: Record<string, unknown>, type: string, level: string | null): Record<string, unknown> {
  const out = { ...all };
  if (level === null) delete out[type]; else out[type] = level;
  return out;
}

/** Validation of one agent type's concurrency cap (a value of the stored `agent_caps` map). */
export function capError(v: string): string | null {
  if (!v.trim()) return "enter a number";
  const n = Number(v);
  return Number.isInteger(n) && n >= 0 ? null : "a whole number, 0 or more";
}

/** The stored `agent_caps` map with one type's cap set, or removed (`null`). Other types are
 *  kept as they are, so the stored shape never changes. */
export function withCap(caps: Record<string, number>, type: string, cap: number | null): Record<string, number> {
  const out = { ...caps };
  if (cap === null) delete out[type]; else out[type] = cap;
  return out;
}

/** Validation of a number setting's draft: empty clears it; otherwise 0 or more, within `max`. */
export function numberError(d: Pick<SettingMeta, "max" | "integer">, draft: string): string | null {
  if (!draft.trim()) return null;
  const n = Number(draft);
  if (!Number.isFinite(n) || n < 0) return "a number, 0 or more";
  if (d.integer && !Number.isInteger(n)) return "a whole number";
  if (d.max !== undefined && n > d.max) return `at most ${d.max}`;
  return null;
}

/** Why a repository address cannot be saved as the Git sync repository, or null. The address
 *  is stored and shown in plain text, so it never carries a credential: nothing before an @
 *  in a web address (`https://token@host/…` as much as `https://user:password@host/…`).
 *  Only the plain user name of an SSH address (`ssh://git@host/…`) is let through. This
 *  mirrors `remote_url_problem` on the server, which refuses the same addresses. */
export function gitRemoteProblem(raw: string): string | null {
  const why = "The address must not carry a password or token: remove everything before the @.";
  const url = raw.trim();
  if (url === "") return null; // an empty address clears the setting
  if (url.startsWith("-") || /\s/.test(url)) return "One address, without spaces.";
  const i = url.indexOf("://");
  if (i < 0) return null;
  const scheme = url.slice(0, i).toLowerCase();
  const authority = url.slice(i + 3).split(/[/?#]/)[0];
  const at = authority.lastIndexOf("@");
  if (at < 0) return null;
  const user = authority.slice(0, at);
  const ssh = scheme === "ssh" || scheme === "git+ssh" || scheme === "ssh+git";
  return ssh && /^[A-Za-z0-9._-]+$/.test(user) ? null : why;
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type HubRunsValue = any;

/** The agent roles of the `hub_runs` setting (the server's `AGENT_ROLES`): the work this
 *  installation's own agents can take. */
export const HUB_AGENT_ROLES = ["planning", "architect", "coding", "test_author", "design", "documentation", "review", "security"] as const;

/** The role an agent type's work goes with: the `import` agent and a project's own custom
 *  types go with planning, as on the server (`HubRuns::runs_agent`). Null: not a role that
 *  can be handed over (it is not listed in `hub_runs`). */
export function hubRoleOf(agentType: string): string | null {
  if (agentType === "import" || agentType.startsWith("custom:")) return "planning";
  return (HUB_AGENT_ROLES as readonly string[]).includes(agentType) ? agentType : null;
}

/** True when this installation's own agents do the work of an agent type (`agent_roles`
 *  null or missing means every role). */
export function hubRunsAgent(hubRuns: HubRunsValue, agentType: string): boolean {
  const role = hubRoleOf(agentType);
  if (!role) return true;
  const roles = hubRuns?.agent_roles;
  return !Array.isArray(roles) || roles.includes(role);
}

/** `hub_runs` with an agent type's role given to this installation's agents (`hub` true) or
 *  to the project's own agents, which take it through the Kodehub CLI (`hub` false). The
 *  other parts of the setting are kept; all eight roles is stored as null, as the default is. */
export function withHubRole(hubRuns: HubRunsValue, agentType: string, hub: boolean): HubRunsValue {
  const role = hubRoleOf(agentType);
  const base = { ...(hubRuns ?? {}) };
  if (!role) return base;
  const now: string[] = Array.isArray(base.agent_roles) ? base.agent_roles : [...HUB_AGENT_ROLES];
  const next = HUB_AGENT_ROLES.filter((r) => (r === role ? hub : now.includes(r)));
  return { ...base, agent_roles: next.length === HUB_AGENT_ROLES.length ? null : next };
}

/** Above this many schedules the Configuration graph draws one node per level, not one per
 *  schedule. */
export const MANY_SCHEDULES = 12;
interface ScheduleLike { action?: string | null; level?: string | null }
/** The level a schedule is of: its action when it is not a test run (`backup`), else its level. */
export const scheduleLevel = (x: ScheduleLike): string => (x.action && x.action !== "test_run" ? String(x.action) : String(x.level ?? "node"));
/** Schedules by level, in the order project, context, container, component, then the rest. */
export function scheduleGroups<T extends ScheduleLike>(schedules: T[]): [string, T[]][] {
  const by = new Map<string, T[]>();
  for (const x of schedules) by.set(scheduleLevel(x), [...(by.get(scheduleLevel(x)) ?? []), x]);
  const order = ["project", "context", "container", "component"];
  const rank = (l: string) => (order.indexOf(l) + 1) || 99;
  return [...by.entries()].sort((a, b) => rank(a[0]) - rank(b[0]) || a[0].localeCompare(b[0]));
}
