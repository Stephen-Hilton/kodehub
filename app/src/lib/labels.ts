// The names of the two graphs, each in one constant so it is easy to change (build spec C2.1,
// C2.6; the choice is recorded in docs/decisions.md). Every tab, heading and sentence that names
// a graph reads it from here: `labels.test.ts` fails when the word is typed anywhere else.

/** The graph of what we are building, from contexts down to the code (was "Map"). */
export const DESIGN_LABEL = "Design";

/** The graph of how we are building it (was "Settings"). */
export const CONFIGURATION_LABEL = "Configuration";
