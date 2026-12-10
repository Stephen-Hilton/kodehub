// Labels and explanations for the project settings shown on the Configuration graph
// (UI review 1.3–1.7). Each explanation says what the setting does, its default, what turning
// it on or off changes, and when to change it.

export interface SettingMeta {
  key: string;
  label: string;
  kind: "select" | "bool" | "number";
  options?: { value: string; label: string }[];
  help: string[];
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
      "Default: off. Creating a project starts no agents; you start the build yourself with Start the build, once the Design graph says what you want.",
      "On: the chain starts the moment a project is created from this scope.",
    ],
  },
];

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

/** The stored `agent_caps` object → rows; validation of a cap. */
export function capError(v: string): string | null {
  if (!v.trim()) return "enter a number";
  const n = Number(v);
  return Number.isInteger(n) && n >= 0 ? null : "a whole number, 0 or more";
}
