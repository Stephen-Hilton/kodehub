// A layer's change of a prompt, worked out in the browser as it is typed (D-188). The server does
// the same (kodehub-store/src/agent_layers.rs) when an agent starts.
import type { PromptChange } from "./api";

export type Mode = "none" | PromptChange["mode"];
export const MODES: { mode: Mode; label: string; what: string }[] = [
  { mode: "none", label: "No changes", what: "Use the default as it is, and follow it when it changes." },
  { mode: "wrap", label: "Wrap default", what: "Add text before or after the default. The default stays current." },
  { mode: "adjust", label: "Default with adjustments", what: "Exact find and replace in the default. The rest stays current." },
  { mode: "replace", label: "Replace entirely", what: "Your own prompt. Later changes of the default do not reach it." },
];

export function applyPrompt(below: string, c: PromptChange | null): { text: string; found: number[] } {
  if (!c) return { text: below, found: [] };
  if (c.mode === "wrap") return { text: [c.prefix, below, c.suffix].map((x) => (x ?? "").trim()).filter(Boolean).join("\n\n"), found: [] };
  if (c.mode === "replace") return { text: c.text ?? "", found: [] };
  let text = below;
  const found = (c.edits ?? []).map((e) => {
    const n = e.find ? text.split(e.find).length - 1 : 0;
    if (n) text = text.split(e.find).join(e.replace);
    return n;
  });
  return { text, found };
}

/** What stops a change from being saved, in words; null when it can be. */
export function promptError(c: PromptChange | null): string | null {
  if (!c) return null;
  if (c.mode === "wrap") return c.prefix?.trim() || c.suffix?.trim() ? null : "Write something before or after the default.";
  if (c.mode === "replace") return c.text?.trim() ? null : "Write the new prompt.";
  return c.edits?.length && c.edits.every((e) => e.find) ? null : "Each adjustment needs a text to find.";
}
