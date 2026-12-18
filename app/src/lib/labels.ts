// The names of the two graphs, each in one constant so it is easy to change (build spec C2.1,
// C2.6; the choice is recorded in docs/decisions.md). Every tab, heading and sentence that names
// a graph reads it from here: `labels.test.ts` fails when the word is typed anywhere else.

/** The graph of what we are building, from contexts down to the code (was "Map"). */
export const DESIGN_LABEL = "Design";

/** The tab of work waiting for and done by agents (UI review 11.1; was "Work"). */
export const WORK_LABEL = "Work queue";

/** The graph of how we are building it (was "Settings"). */
export const CONFIGURATION_LABEL = "Configuration";

/** Why a name cannot be used for a new agent type, or null when it can (C1.6, C2.1). The hub
 *  applies the same rule (`agent_type_name_error` in kodehub-store): the name becomes part of
 *  the node's key, so it is letters, digits, `-` and `_`, at most 40 characters. */
export function agentTypeNameError(name: string, existing: string[] = []): string | null {
  const n = name.trim();
  if (!n) return null;
  if (n.length > 40) return "A name has at most 40 characters.";
  if (!/^[A-Za-z0-9][A-Za-z0-9_-]*$/.test(n)) return "Use letters, digits, - and _ only (no spaces), starting with a letter or digit.";
  if (existing.some((e) => e.toLowerCase() === `custom:${n}`.toLowerCase() || e.toLowerCase() === n.toLowerCase())) return `There is already an agent type named ${n}.`;
  return null;
}
