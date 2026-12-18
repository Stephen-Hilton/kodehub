// Expire and delete a Design graph node (UI review 18.3, D-182). Expiring takes the node and
// everything inside it out of the design from a moment on; earlier releases keep it, and going
// back in time to one of them offers to undo it. Deleting is for a node made by mistake: it
// cannot be undone, only owners and admins may, and never for a node that still holds others.
import { useEffect, useState } from "react";
import { api, type MapNode } from "../lib/api";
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
        <Hint tip={`Ends this ${what(node)}'s life from a moment on: it and everything inside it leave the design and the next releases. Earlier releases keep them, so it can be undone: move back in time to a release that has it.`}>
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
            Earlier releases keep {node.level !== "symbol" ? "them" : "it"}: to undo, move back in time to one of them and choose <i>Undo expiry</i>.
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

/** Viewing a past release: an expired node there can be brought back (or given a new expiry). */
export function ExpiredBody({ node, release, onChanged }: { node: MapNode; release: string; onChanged: () => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const [until, setUntil] = useState("");
  const restore = async () => {
    setBusy(true);
    try {
      await api.restoreNode(node.id, release, until ? new Date(until).toISOString() : null);
      toast("success", `${node.label} is back in the design${until ? `, until ${when(new Date(until).toISOString())}` : ""}`);
      onChanged();
    } catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); }
  };
  return (
    <div data-testid="expired-node">
      <div className="pop-head"><LbTitle icon={node.level} type={`Expired ${what(node)}`} name={node.label} testid="expired-title" /></div>
      <div className="pop-body">
        <div className="lc-warn">It expired {when(node.expired_at)}. Undoing puts it back into the design as it was in this release{node.level !== "symbol" ? ", with everything inside it" : ""}.</div>
        <label className="form-field"><span className="label">Expire again at (optional)</span>
          <input type="datetime-local" className="input sm" value={until} onChange={(e) => setUntil(e.target.value)} data-testid="expired-until" /></label>
      </div>
      <div className="pop-foot"><span className="spacer" />
        <button className="btn sm primary" disabled={busy} onClick={restore} data-testid="expired-undo">Undo expiry</button></div>
    </div>
  );
}
