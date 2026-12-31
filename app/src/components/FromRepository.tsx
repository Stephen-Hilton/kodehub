// New project → From a Git repository (D-191): the address, then the proposed layout to look
// over and change, then the project.
import { useEffect, useState } from "react";
import { api, session, type Json } from "../lib/api";
import { boxesOf, contextsOf, mergePart, movePart, patchBox, patchPart, problems, type Box, type RepoLayout } from "../lib/repo";
import { Help } from "./Help";
import { useToast } from "./Toasts";

export function FromRepository({ onCancel, onCreated }: { onCancel: () => void; onCreated: (id: string) => void }) {
  const toast = useToast();
  const [url, setUrl] = useState("");
  const [ref, setRef] = useState("");
  const [token, setToken] = useState("");
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [read, setRead] = useState<{ id: string; url: string; commit: string; pieces: number; files: number; left_out?: { path: string; why: string }[]; layout: RepoLayout } | null>(null);
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [boxes, setBoxes] = useState<Box[]>([]);
  const [orgs, setOrgs] = useState<Json[]>([]);
  const [org, setOrg] = useState("");
  useEffect(() => { api.orgs().then(setOrgs).catch(() => {}); }, []);
  const go = async (what: string, f: () => Promise<void>) => {
    setBusy(what); setError("");
    try { await f(); } catch (e) { setError((e as Error).message); } finally { setBusy(""); }
  };
  const look = () => go("read", async () => {
    const r = await api.readRepository({ url: url.trim(), ref: ref.trim() || undefined, token: token.trim() || undefined });
    setToken("");
    setRead(r); setName(r.layout.name); setDescription(r.layout.description); setBoxes(boxesOf(r.layout));
  });
  const make = () => go("make", async () => {
    const p = await api.projectFromRepository({
      id: read!.id, name: name.trim(), description: description.trim(), org: org || undefined,
      containers: boxes.map(({ key: _, components, ...b }) => ({ ...b, components: components.map(({ key: __, ...k }) => k) })),
    });
    session.setProject(p.id);
    toast("success", `Created ${p.name}: ${p.applied.imported + p.applied.opaque} pieces of code`);
    onCreated(p.id);
  });

  if (!read) return (
    <form className="card form" autoComplete="off" onSubmit={(e) => { e.preventDefault(); if (url.trim() && !busy) look(); }} data-testid="repo-form">
      <label className="form-field"><span className="step-head"><span className="step-title">Address of the repository</span><span className="step-hint">Kodehub reads it in a throwaway container and proposes a layout. You look it over before anything is made. The repository itself is not changed.</span></span>
        <input className="input" autoFocus placeholder="https://github.com/owner/name" value={url} onChange={(e) => setUrl(e.target.value)} disabled={!!busy} name="kh-repo-url" autoComplete="off" data-testid="repo-url" /></label>
      {more ? (
        <div className="form-grid">
          <label className="form-field"><span className="step-title">Branch or tag</span>
            <input className="input" placeholder="the repository's default" value={ref} onChange={(e) => setRef(e.target.value)} disabled={!!busy} name="kh-repo-ref" autoComplete="off" data-testid="repo-ref" /></label>
          <label className="form-field"><span className="step-title">Access token, for a private repository</span>
            <input className="input secret" type="text" placeholder="used once, not kept" value={token} onChange={(e) => setToken(e.target.value)} disabled={!!busy} name="kh-repo-token" autoComplete="off" autoCorrect="off" autoCapitalize="off" spellCheck={false} data-1p-ignore="true" data-lpignore="true" data-form-type="other" data-testid="repo-token" /></label>
        </div>
      ) : <button type="button" className="link-btn" style={{ alignSelf: "flex-start" }} onClick={() => setMore(true)} data-testid="repo-more">A private repository, or another branch</button>}
      {error && <div className="field-error" role="alert" data-testid="repo-error">{error}</div>}
      <div className="row"><span className="faint" role="status">{busy ? "Reading it: usually under a minute…" : ""}</span><span className="spacer" />
        <button type="button" className="btn ghost-btn" onClick={onCancel} disabled={!!busy}>Cancel</button>
        <button className="btn primary" disabled={!url.trim() || !!busy} data-testid="repo-read">{busy ? "Reading…" : "Read it"}</button></div>
    </form>
  );

  const wrong = problems(boxes);
  const parts = boxes.flatMap((b) => b.components);
  const facts = new Map(read.layout.files.map((f) => [f.file, f]));
  const tests = read.layout.files.reduce((n, f) => n + f.tests, 0);
  return (
    <form className="card form" autoComplete="off" onSubmit={(e) => { e.preventDefault(); if (!busy) make(); }} data-testid="repo-review">
      <div className="faint">{read.url} at <span className="mono">{read.commit.slice(0, 8)}</span> · {read.files} files · {read.pieces - tests} pieces of code · {tests} {tests === 1 ? "test" : "tests"}</div>
      <div className="form-grid">
        <label className="form-field"><span className="step-title">Name</span><input className="input" value={name} onChange={(e) => setName(e.target.value)} name="kh-repo-name" autoComplete="off" data-testid="repo-name" /></label>
        <label className="form-field"><span className="step-title">Description</span><input className="input" value={description} onChange={(e) => setDescription(e.target.value)} name="kh-repo-about" autoComplete="off" data-testid="repo-description" /></label>
        {orgs.length > 0 && <label className="form-field"><span className="step-title">Owner</span><select className="input" value={org} onChange={(e) => setOrg(e.target.value)} name="kh-repo-org" autoComplete="off"><option value="">me</option>{orgs.map((o) => <option key={o._key} value={o._key}>{o.name}</option>)}</select></label>}
      </div>
      <div className="form-field">
        <span className="step-head"><span className="step-title">Layout <Help testid="help-repo-layout"><span className="help-p">A context is a business area. A container is a part that runs or is shipped on its own, such as an app or a service. A component is a part of a container, and holds code.</span><span className="help-p">This is a first proposal, made from folders, manifests and comments. Everything here can also be changed later.</span></Help></span>
          <span className="step-hint">Rename, move or join what you would call something else.</span></span>
        <datalist id="repo-contexts">{contextsOf(boxes).map((c) => <option key={c} value={c} />)}</datalist>
        {boxes.map((b) => (
          <div key={b.key} className="repo-box" data-testid={`repo-container-${b.name}`}>
            <div className="repo-row head">
              <input className={`input ${wrong[b.key] ? "invalid" : ""}`} aria-label="Container name" value={b.name} onChange={(e) => setBoxes(patchBox(boxes, b.key, { name: e.target.value }))} name="kh-box-name" autoComplete="off" />
              <input className="input" aria-label={`What ${b.name} is`} placeholder="what it is" value={b.description} onChange={(e) => setBoxes(patchBox(boxes, b.key, { description: e.target.value }))} name="kh-box-about" autoComplete="off" />
              <label className="row faint">in context <input className="input" list="repo-contexts" aria-label={`Context of ${b.name}`} value={b.context} onChange={(e) => setBoxes(patchBox(boxes, b.key, { context: e.target.value }))} name="kh-box-context" autoComplete="off" /></label>
            </div>
            {wrong[b.key] && <div className="field-error">{wrong[b.key]}</div>}
            {b.components.map((k) => (
              <div key={k.key}>
                <div className="repo-row" data-testid={`repo-component-${k.name}`}>
                  <input className={`input ${wrong[k.key] ? "invalid" : ""}`} aria-label="Component name" value={k.name} onChange={(e) => setBoxes(patchPart(boxes, k.key, { name: e.target.value }))} name="kh-part-name" autoComplete="off" />
                  <input className="input" aria-label={`What ${k.name} is`} placeholder="what it is" title={k.description} value={k.description} onChange={(e) => setBoxes(patchPart(boxes, k.key, { description: e.target.value }))} name="kh-part-about" autoComplete="off" />
                  <span className="faint" title={k.files.map((f) => `${f} (${facts.get(f)?.language})`).join("\n")}>{k.files.length === 1 ? k.files[0].split("/").pop() : `${k.files.length} files`}</span>
                  <select className="input" aria-label={`Move or join ${k.name}`} value="" onChange={(e) => { const [w, to] = e.target.value.split("|"); setBoxes(w === "join" ? mergePart(boxes, k.key, to) : movePart(boxes, k.key, to || null)); }} name="kh-part-move" autoComplete="off">
                    <option value="">Move…</option>
                    <optgroup label="Move to">{boxes.filter((x) => x.key !== b.key).map((x) => <option key={x.key} value={`move|${x.key}`}>{x.name}</option>)}{b.components.length > 1 && <option value="move|">a new container</option>}</optgroup>
                    <optgroup label="Join into">{parts.filter((x) => x.key !== k.key).map((x) => <option key={x.key} value={`join|${x.key}`}>{x.name}</option>)}</optgroup>
                  </select>
                </div>
                {wrong[k.key] && <div className="field-error">{wrong[k.key]}</div>}
              </div>
            ))}
          </div>
        ))}
      </div>
      {!!read.left_out?.length && <div className="warn" data-testid="repo-left-out">Not brought in: {read.left_out.map((l) => `${l.path} (${l.why})`).join("; ")}</div>}
      <p className="faint" data-testid="repo-note">Every file comes in as it is, and <code>kodehub source &lt;folder&gt;</code> writes them out again with the changes made here, ready to build and run. The hub itself does not build imported projects yet, so its own test runs, builds and agents start switched off for this project. You can switch them on in its settings.</p>
      {error && <div className="field-error" role="alert" data-testid="repo-error">{error}</div>}
      <div className="row"><button type="button" className="btn ghost-btn" onClick={() => { setRead(null); setError(""); }} disabled={!!busy}>Back</button>
        <span className="faint" role="status">{busy ? "Making the project…" : ""}</span><span className="spacer" />
        <button type="button" className="btn ghost-btn" onClick={onCancel} disabled={!!busy}>Cancel</button>
        <button className="btn primary" disabled={!!busy || !name.trim() || Object.keys(wrong).length > 0} data-testid="repo-create">{busy ? "Creating…" : "Create project"}</button></div>
    </form>
  );
}
