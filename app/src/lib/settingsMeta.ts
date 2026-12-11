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
      "The sysadmin agent may tune the caps of the agent types; it can never raise this number. Set it to bound spending and load at once; clear the field to remove the ceiling. 0 stops all agents.",
    ],
  },
  {
    key: "negotiation_rounds",
    label: "Negotiation rounds before an architect agent decides",
    kind: "number",
    integer: true,
    advanced: true,
    help: [
      "When two work items want to change the same code, their agents negotiate who changes what. After this many rounds without agreement, an architect agent decides for them. Default: 3.",
      "Lower it to settle conflicts sooner (the architect decides more often); raise it to give the agents more tries. 0 sends every conflict straight to the architect.",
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
  test_cadence: "the Test schedule node (rows of level and interval)",
  db_backup_hours: "the Backups node",
  environments: "the environment nodes beside the releases",
};

/** Settings in the server's registry that the Configuration graph does not show, with the
 *  reason. A test walks the registry and fails when a setting is neither shown with help nor
 *  listed here (build spec C1.5). */
export const NOT_SHOWN: Record<string, string> = {
  session_ttl_hours: "belongs to a person's account, not to a project",
  token_max_lifetime_days: "belongs to a person's account, not to a project",
  open_registration: "applies to the whole installation (app scope only)",
  git_export: "the scheduled Git mirror is replaced by GitHub sync (build spec A4.2); the Git bridge node exports on demand",
  lease_secs: "registered, but no code reads it yet (workers pass their own lease length)",
  test_levels_up: "registered, but no code reads it yet",
  agent_model: "registered, but no code reads it yet (the backend's own configuration picks the model)",
};

export const CADENCE_LEVELS = ["code", "component", "container", "context", "project"] as const;
export type CadenceLevel = (typeof CADENCE_LEVELS)[number];
export const UNITS = [
  { value: "minutes", hours: 1 / 60 },
  { value: "hours", hours: 1 },
  { value: "days", hours: 24 },
] as const;

export interface CadenceRow { level: CadenceLevel; every: string; unit: string; onLanding?: boolean }

/** The stored `test_cadence` object → editable rows. */
export function cadenceRows(v: Record<string, unknown> | null | undefined): CadenceRow[] {
  const rows: CadenceRow[] = [];
  for (const level of CADENCE_LEVELS) {
    const raw = level === "code" ? v?.code : v?.[`${level}_hours`];
    if (raw === undefined || raw === null) continue;
    if (raw === "on_landing") { rows.push({ level, every: "", unit: "hours", onLanding: true }); continue; }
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
    const n = Number(r.every);
    if (!r.every.trim() || !Number.isFinite(n) || n <= 0) return { error: `${r.level}: enter an interval above 0` };
    const hours = n * (UNITS.find((u) => u.value === r.unit)?.hours ?? 1);
    if (r.level === "project" && hours > 24) return { error: "project: the full run happens at least daily (24 hours at most)" };
    out[r.level === "code" ? "code" : `${r.level}_hours`] = Math.round(hours * 10000) / 10000;
  }
  return { value: out };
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
