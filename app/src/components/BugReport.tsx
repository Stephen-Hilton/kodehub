// Report a bug (UI review 17.1, D-178): a title and what happened (or the error message), and
// where it was seen when the person knows. The test author agent writes a test that
// reproduces it at the right level of the C4 graph; the test then stays in every release, and
// a coding agent is queued to make it pass.
import { useEffect, useState } from "react";
import { api, type MapNode } from "../lib/api";
import { useToast } from "./Toasts";
import { LbTitle, Modal } from "./ui";

const LEVELS = ["context", "container", "component", "symbol"];

export function BugReport({ node, onClose, onQueued }: { node?: string | null; onClose: () => void; onQueued?: (key: string) => void }) {
  const toast = useToast();
  const [title, setTitle] = useState("");
  const [report, setReport] = useState("");
  const [where, setWhere] = useState<string>(node ?? "");
  const [nodes, setNodes] = useState<MapNode[]>([]);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    api.map().then((m) => setNodes(m.nodes.filter((n) => LEVELS.includes(n.level) && n.kind !== "test"))).catch(() => setNodes([]));
  }, []);
  useEffect(() => { if (node && nodes.some((n) => n.id === node)) setWhere(node); }, [node, nodes]);
  const indent = (n: MapNode) => "\u00a0\u00a0".repeat(Math.max(0, LEVELS.indexOf(n.level)));
  const send = async () => {
    setBusy(true);
    try {
      const w = await api.reportBug({ title: title.trim(), report: report.trim(), node: where || null });
      toast("success", `Bug reported: the test author agent is writing a test for it (work item ${w._key})`);
      onQueued?.(w._key);
      onClose();
    } catch (e) {
      toast("error", e instanceof Error ? e.message : String(e));
    } finally { setBusy(false); }
  };
  return (
    <Modal onClose={onClose} testid="bug-report" width={620}
      title={<LbTitle icon="bug" type="Bug report" name="Report a bug" sub="Every real bug becomes a test that stays in every later release, so it cannot come back." />}
      foot={<>
        <button className="btn ghost-btn" onClick={onClose}>Cancel</button>
        <button className="btn primary" disabled={busy || !title.trim() || !report.trim()} onClick={send} data-testid="bug-report-send">{busy ? "Sending…" : "Report the bug"}</button>
      </>}>
      <label className="field">
        <span>What is wrong, in a few words</span>
        <input className="input" value={title} maxLength={200} onChange={(e) => setTitle(e.target.value)} placeholder="e.g. Sign-in accepts an empty password" data-testid="bug-report-title" autoFocus />
      </label>
      <label className="field">
        <span>What happened, or the error message</span>
        <textarea className="input" rows={8} value={report} maxLength={20000} onChange={(e) => setReport(e.target.value)}
          placeholder="What you did, what you expected, and what happened instead. Paste an error message or stack trace as it is." data-testid="bug-report-text" />
      </label>
      <label className="field">
        <span>Where you saw it</span>
        <select className="input" value={where} onChange={(e) => setWhere(e.target.value)} data-testid="bug-report-node">
          <option value="">I don't know: let the test author agent find it</option>
          {nodes.map((n) => <option key={n.id} value={n.id}>{indent(n)}{n.label} ({n.level === "symbol" ? n.kind ?? "code" : n.level})</option>)}
        </select>
        <span className="field-note">The agent places the test at the level where the fault lives, which may be above or below what you pick.</span>
      </label>
      <ol className="flow-note faint" data-testid="bug-report-flow">
        <li>The test author agent writes a test that fails because of this bug.</li>
        <li>A coding agent is queued to make that test pass.</li>
        <li>The test runs in every later release. Before each release the test review agent checks it is still valid; only a person can retire it.</li>
      </ol>
    </Modal>
  );
}
