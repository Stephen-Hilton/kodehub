// Expire and delete a Design graph node (UI review 18.3, D-182). Expiring takes the node and
// everything inside it out of the design from a moment on; the timeline keeps it, and going back
// to before then offers to restore it (D-186). Deleting is for a node made by mistake: it
// cannot be undone, only owners and admins may, and never for a node that still holds others.
import { useEffect, useState } from "react";
import { api, type MapNode } from "../lib/api";
import { isTime } from "../lib/timeline";
import { useToast } from "./Toasts";
import { Hint, LbTitle } from "./ui";

const when = (iso?: string | null) => (iso ? new Date(iso).toLocaleString() : "");
/** A datetime-local value for a time `h` hours ahead. */
const ahead = (h: number) => {
  const d = new Date(Date.now() + h * 3600_000);
  d.setMinutes(d.getMinutes() - d.getTimezoneOffset());
  return d.toISOString().slice(0, 16);
};
const what = (n: MapNode) => (n.level === "symbol" ? "code" : n.level);

/** In a live lightbox: Expire… and Delete…, and an expiry already set for later. */
export function LifecycleSection({ node, onChanged, onGone }: { node: MapNode; onChanged: () => void; onGone: () => void }) {
  const toast = useToast();
  const [open, setOpen] = useState<null | "expire" | "delete">(null);
  const [mode, setMode] = useState<"now" | "later">("now");
  const [at, setAt] = useState(ahead(24));
  const [check, setCheck] = useState<{ name: string; blocker: string | null } | null>(null);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => { setOpen(null); setCheck(null); setTyped(""); }, [node.id]);
  useEffect(() => {
    if (open !== "delete") return;
    setCheck(null);
    api.deleteCheck(node.id).then(setCheck).catch((e) => setCheck({ name: node.label, blocker: (e as Error).message }));
  }, [open, node.id, node.label]);
  if (node.kind === "test" || node.ghost) return null;
  const run = async (f: () => Promise<unknown>, ok: string, gone: boolean) => {
    setBusy(true);
    try { await f(); toast("success", ok); setOpen(null); if (gone) onGone(); onChanged(); }
    catch (e) { toast("error", (e as Error).message); }
    finally { setBusy(false); }
  };
  const expire = () => {
    const later = mode === "later" ? new Date(at).toISOString() : null;
    return run(() => api.expireNode(node.id, later), later ? `${node.label} expires ${when(later)}` : `${node.label} expired`, !later);
  };
  return (
    <div className="lifecycle" data-testid="lifecycle">
      {node.expires_at && (
        <div className="lc-note" data-testid="lifecycle-expires">
          Expires {when(node.expires_at)}.
          <button type="button" className="btn sm ghost" disabled={busy} data-testid="lifecycle-keep"
            onClick={() => run(() => api.restoreNode(node.id), `${node.label} no longer expires`, false)}>Keep it</button>
        </div>
      )}
      <div className="row" style={{ gap: 6 }}>
        <Hint tip={`Ends this ${what(node)}'s life from a moment on: it and everything inside it leave the design and the next releases. The timeline keeps them: go back to before it expired to restore it.`}>
          <button type="button" className={`btn sm ${open === "expire" ? "on" : ""}`} onClick={() => setOpen(open === "expire" ? null : "expire")} data-testid="lifecycle-expire">Expire…</button>
        </Hint>
        <Hint tip="Removes it for good, with its history. Only for something made by mistake that the record does not need.">
          <button type="button" className={`btn sm danger-ghost ${open === "delete" ? "on" : ""}`} onClick={() => setOpen(open === "delete" ? null : "delete")} data-testid="lifecycle-delete">Delete…</button>
        </Hint>
      </div>
      {open === "expire" && (
        <div className="lc-box" data-testid="lifecycle-expire-form">
          <div className="lc-warn">
            <b>{node.label}</b>{node.level !== "symbol" ? " and everything inside it" : ""} will leave the design and every release made after.
            The timeline keeps {node.level !== "symbol" ? "them" : "it"}: to undo, drag the timeline at the bottom back to before now, click {node.label} there and choose <i>Restore this version</i>.
          </div>
          <label className="row" style={{ gap: 6 }}><input type="radio" checked={mode === "now"} onChange={() => setMode("now")} data-testid="lifecycle-expire-now" /> Now</label>
          <label className="row" style={{ gap: 6 }}><input type="radio" checked={mode === "later"} onChange={() => setMode("later")} data-testid="lifecycle-expire-later" /> At
            <input type="datetime-local" className="input sm" value={at} onChange={(e) => { setAt(e.target.value); setMode("later"); }} data-testid="lifecycle-expire-at" /></label>
          <div className="row" style={{ justifyContent: "flex-end", gap: 6 }}>
            <button type="button" className="btn sm" onClick={() => setOpen(null)}>Cancel</button>
            <button type="button" className="btn sm primary" disabled={busy} onClick={expire} data-testid="lifecycle-expire-go">{mode === "now" ? "Expire now" : "Set expiry"}</button>
          </div>
        </div>
      )}
      {open === "delete" && (
        <div className="lc-box lc-danger" data-testid="lifecycle-delete-form">
          <div className="lc-warn"><b>This cannot be undone.</b> Deleting removes {node.label}, every version of it and every line to it, from every release that can still change.
            Use it only for something made by mistake that has no value to the record; otherwise <b>expire</b> it.</div>
          {!check && <div className="faint">Checking…</div>}
          {check?.blocker && <div className="lc-blocked" data-testid="lifecycle-delete-blocked">It cannot be deleted: {check.blocker}.</div>}
          {check && !check.blocker && (
            <>
              <label className="form-field"><span className="label">Type <span className="mono">{check.name}</span> to confirm</span>
                <input className="input" value={typed} onChange={(e) => setTyped(e.target.value)} data-testid="lifecycle-delete-confirm" autoComplete="off" /></label>
              <div className="row" style={{ justifyContent: "flex-end", gap: 6 }}>
                <button type="button" className="btn sm" onClick={() => setOpen(null)}>Cancel</button>
                <button type="button" className="btn sm danger" disabled={busy || typed.trim() !== check.name} data-testid="lifecycle-delete-go"
                  onClick={() => run(() => api.deleteNode(node.id, typed.trim()), `${node.label} deleted`, true)}>Delete for good</button>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
}

/** Viewing the past (D-186): what the node was then, and putting it back. */
export function PastBody({ node, at, onChanged }: { node: MapNode; at: string; onChanged: () => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const [until, setUntil] = useState("");
  const [body, setBody] = useState<string | null>(null);
  const code = node.level === "symbol";
  useEffect(() => {
    setBody(null);
    if (!code || !node.version) return;
    let on = true;
    api.version(node.version).then((v) => { if (on) setBody(v.body ?? ""); }).catch(() => {});
    return () => { on = false; };
  }, [code, node.version]);
  const restore = async () => {
    setBusy(true);
    try {
      const end = until ? new Date(until).toISOString() : null;
      const r = isTime(at) ? await api.restoreAt(node.id, at, end) : await api.restoreNode(node.id, at, end);
      toast("success", `${node.label} is back in the design${end ? `, until ${when(end)}` : " as it was"}${r.retests?.length ? "; its tests run again" : ""}`);
      onChanged();
    } catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); }
  };
  const inside = code ? "" : ", with everything it held then";
  return (
    <div data-testid="past-node">
      <div className="pop-head"><LbTitle icon={node.kind === "test" ? "test" : node.level} type={`${node.kind === "test" ? "test" : what(node)} · in the past`} name={node.label} testid="past-title" /></div>
      <div className="pop-body">
        <div className="lc-warn" data-testid="past-state">
          {node.gone ? <>{node.expired_at ? <>It expired {when(node.expired_at)}.</> : <>It is no longer in the design.</>} Restoring puts it back as it was here{inside}.</>
            : node.differs ? <>It has changed since. Restoring makes the design hold it as it was here{inside}{code ? "" : "; anything added to it since stays"}. The version it has now stays on the timeline.</>
              : <>It is the same today.</>}
        </div>
        {node.description && <div className="faint">{node.description}</div>}
        {code && body !== null && <pre className="code-block" data-testid="past-code">{body}</pre>}
        {node.gone && <label className="form-field"><span className="label">Expire again at (optional)</span>
          <input type="datetime-local" className="input sm" value={until} onChange={(e) => setUntil(e.target.value)} data-testid="past-until" /></label>}
      </div>
      {(node.gone || node.differs) && <div className="pop-foot"><span className="spacer" />
        <button type="button" className="btn sm primary" disabled={busy} onClick={restore} data-testid="past-restore">Restore this version</button></div>}
    </div>
  );
}
