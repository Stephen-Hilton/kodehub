// A person's arrangement of a graph (UI improvements 8.2–8.4): the layout mode, the cells
// they placed nodes in, and whether those are remembered. Kept per project and graph in this
// browser, so a reload shows the graph as it was left.
import type { Cells, LayoutMode } from "./mapModel";

/** How far a person moved a node from where its cell puts it (a box carries what it holds). */
export type Offsets = Record<string, { x: number; y: number }>;
export interface Arrangement { mode: LayoutMode; save: boolean; cells: Cells; offsets: Offsets }
export const DEFAULT_ARRANGEMENT: Arrangement = { mode: "auto", save: true, cells: {}, offsets: {} };
const key = (graph: string) => `kodehub.layout.${graph}`;

export function loadArrangement(graph: string | undefined): Arrangement {
  if (!graph) return DEFAULT_ARRANGEMENT;
  try {
    const v = JSON.parse(localStorage.getItem(key(graph)) ?? "null");
    if (!v || typeof v !== "object") return DEFAULT_ARRANGEMENT;
    return {
      mode: ["auto", "lr", "td", "grid", "star"].includes(v.mode) ? v.mode : "auto",
      save: v.save !== false,
      cells: v.save !== false && v.cells && typeof v.cells === "object" ? v.cells : {},
      offsets: v.save !== false && v.offsets && typeof v.offsets === "object" ? v.offsets : {},
    };
  } catch { return DEFAULT_ARRANGEMENT; }
}

/** Remembers the mode and the choice always; the cells only when the person asked for that. */
export function saveArrangement(graph: string | undefined, a: Arrangement) {
  if (!graph) return;
  try { localStorage.setItem(key(graph), JSON.stringify({ mode: a.mode, save: a.save, cells: a.save ? a.cells : {}, offsets: a.save ? a.offsets : {} })); } catch { /* storage unavailable */ }
}
