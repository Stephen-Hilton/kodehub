// How a scope changes an agent type's start-up prompt (D-188): not at all, wrapped, with exact
// adjustments, or replaced. The prompt it starts from is always in view.
import { useEffect, useState } from "react";
import type { AgentLayer, PromptChange } from "../lib/api";
import { sourceText } from "../lib/configGraph";
import { applyPrompt, MODES, promptError, type Mode } from "../lib/prompt";
import { Help } from "./Help";
import { useToast } from "./Toasts";

const blank = (mode: Mode): PromptChange | null => mode === "none" ? null : mode === "wrap" ? { mode, prefix: "", suffix: "" } : mode === "adjust" ? { mode, edits: [{ find: "", replace: "" }] } : { mode, text: "" };
const did: Record<string, string> = { wrap: "wrapped", adjust: "adjusted", replace: "replaced" };

export function PromptEditor({ layer, editable, onSave }: { layer: AgentLayer; editable: boolean; onSave: (c: PromptChange | null) => Promise<unknown> }) {
  const toast = useToast();
  const saved = JSON.stringify(layer.own);
  const [c, setC] = useState<PromptChange | null>(layer.own);
  const [kept, setKept] = useState<Partial<Record<Mode, PromptChange | null>>>({});
  const [result, setResult] = useState(false);
  useEffect(() => { setC(JSON.parse(saved)); setKept({}); }, [saved]);
  const mode: Mode = c?.mode ?? "none";
  const { text, found } = applyPrompt(layer.inherited, c);
  const error = promptError(c);
  const above = layer.layers.filter((l) => l.scope !== layer.scope);
  const edits = c?.edits ?? [];
  const setEdit = (i: number, p: Partial<{ find: string; replace: string }>) => setC({ mode: "adjust", edits: edits.map((e, j) => (j === i ? { ...e, ...p } : e)) });
  const pre = (
    <div className="prompt-default">
      <div className="row"><b>Current default</b>
        <span className="faint" data-testid="prompt-from">{above.length ? `Kodehub's, ${above.map((l) => `${did[l.mode]} by the ${sourceText(l.scope)}`).join(", then ")}` : "Kodehub's own"}</span>
        <span className="spacer" />
        <button type="button" className="btn sm ghost-btn" data-testid="prompt-copy" onClick={() => navigator.clipboard.writeText(layer.inherited).then(() => toast("success", "Copied the current default")).catch(() => toast("error", "The browser did not allow copying: select the text instead"))}>Copy current default to clipboard</button></div>
      <pre className="prompt-view" data-testid="agent-builtin-prompt" tabIndex={0}>{layer.inherited}</pre>
    </div>
  );
  const area = (label: string, value: string, set: (v: string) => void, id: string, rows: number) => (
    <label className="prompt-part"><span className="cfg-label">{label}</span>
      <textarea className="textarea" rows={rows} value={value} disabled={!editable} onChange={(e) => set(e.target.value)} name={`kh-${id}`} autoComplete="off" data-testid={id} /></label>
  );
  return (
    <div data-testid="prompt-editor">
      <div className="cfg-section-title">Start-up prompt <Help testid="help-agent-prompt"><span className="help-p">What every agent of this type reads before a task. It is built in layers: Kodehub's own prompt, then this hub's change, then the owner's (you or your organization), then the project's. Here you choose what this layer does to the text it is given.</span><span className="help-p">A prompt never widens what the type may do: permissions decide that. The built-in prompts also say how to answer, so keep those parts when you replace one.</span></Help></div>
      <div className="prompt-modes" role="radiogroup" aria-label="How to change the prompt">
        {MODES.map((m) => (
          <label key={m.mode} className={`choice ${mode === m.mode ? "on" : ""}`} data-testid={`prompt-mode-${m.mode}`}>
            <input type="radio" name="kh-prompt-mode" checked={mode === m.mode} disabled={!editable} onChange={() => { setKept({ ...kept, [mode]: c }); setC(kept[m.mode] ?? (layer.own?.mode === m.mode ? layer.own : blank(m.mode))); }} />
            <span><b>{m.label}</b><br /><span className="faint">{m.what}</span></span>
          </label>
        ))}
      </div>
      {mode === "wrap" && area("Before the default", c?.prefix ?? "", (prefix) => setC({ ...c!, prefix }), "prompt-prefix", 3)}
      {pre}
      {mode === "wrap" && area("After the default", c?.suffix ?? "", (suffix) => setC({ ...c!, suffix }), "prompt-suffix", 4)}
      {mode === "adjust" && (
        <div data-testid="prompt-edits">
          {edits.map((e, i) => (
            <div key={i} className="prompt-edit">
              <textarea className="textarea" rows={2} placeholder="Find (exact text)" value={e.find} disabled={!editable} onChange={(x) => setEdit(i, { find: x.target.value })} name={`kh-find-${i}`} autoComplete="off" data-testid={`prompt-find-${i}`} />
              <textarea className="textarea" rows={2} placeholder="Replace with (empty: remove it)" value={e.replace} disabled={!editable} onChange={(x) => setEdit(i, { replace: x.target.value })} name={`kh-replace-${i}`} autoComplete="off" data-testid={`prompt-replace-${i}`} />
              <div className="row"><span className={e.find && !found[i] ? "field-error" : "faint"} data-testid={`prompt-found-${i}`}>{!e.find ? "" : found[i] ? `found ${found[i]} time${found[i] === 1 ? "" : "s"}` : "not in the current default: this changes nothing"}</span>
                <span className="spacer" />{editable && <button type="button" className="btn sm ghost-btn" onClick={() => setC({ mode: "adjust", edits: edits.filter((_, j) => j !== i) })} data-testid={`prompt-edit-remove-${i}`}>Remove</button>}</div>
            </div>
          ))}
          {editable && <button type="button" className="btn sm" onClick={() => setC({ mode: "adjust", edits: [...edits, { find: "", replace: "" }] })} data-testid="prompt-edit-add">Add an adjustment</button>}
        </div>
      )}
      {mode === "replace" && area("Your prompt, used instead of the default", c?.text ?? "", (t) => setC({ mode: "replace", text: t }), "prompt-text", 10)}
      <div className="row" style={{ marginTop: 8 }}>
        <button type="button" className="btn sm ghost-btn" onClick={() => setResult(!result)} data-testid="prompt-result-toggle">{result ? "Hide the result" : "Show the result"}</button>
        <span className="spacer" />
        {error && JSON.stringify(c) !== saved && <span className="faint">{error}</span>}
        {editable && <button type="button" className="btn sm primary" disabled={!!error || JSON.stringify(c) === saved} data-testid="prompt-save" onClick={() => onSave(c)}>Save prompt</button>}
      </div>
      {result && <pre className="prompt-view" data-testid="prompt-result" tabIndex={0}>{text}</pre>}
    </div>
  );
}
