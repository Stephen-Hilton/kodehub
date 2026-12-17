// Documents in the UI (build spec A11 and C6): one component draws a document wherever it is
// shown: the project page, a release, a node's overlay on a graph, a child opened in place.
//
// - The HTML comes sanitised from the server and passes the browser's own allow-list before it
//   is inserted (C6.6): nothing in a document can run a script or restyle the app.
// - A Mermaid fenced block is drawn as a diagram; the library is loaded only when a document
//   has one.
// - Children come from the graph, never from the text (DOC-14): each is an accordion that
//   fetches and renders only that child when it is opened (C6.7), with a control that opens it
//   as its own page.
// - A person edits in place, in Markdown with a preview (C6.5). An agent's revision written
//   over a person's waits here as a proposal until a person accepts or discards it.
import { Hint } from "./ui";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api, localId, localKey, type DocChild, type DocView, type Json } from "../lib/api";
import { authorLabel, OBJECT_IMAGE_ATTR, sanitizeDocHtml, shortVersion } from "../lib/docs";
import { relTime } from "../lib/health";
import { useToast } from "./Toasts";

let mermaidSeq = 0;
/** Draw the Mermaid blocks of a rendered document. The library is fetched on first use. */
async function drawMermaid(blocks: Element[], dead: () => boolean) {
  try {
    const mermaid = (await import("mermaid")).default;
    mermaid.initialize({ startOnLoad: false, securityLevel: "strict", theme: "dark" });
    for (const code of blocks) {
      const pre = code.parentElement;
      if (dead() || !pre?.isConnected) return;
      const source = code.textContent ?? "";
      try {
        const { svg } = await mermaid.render(`doc-mermaid-${++mermaidSeq}`, source);
        if (dead() || !pre.isConnected) return;
        const box = document.createElement("div");
        box.className = "doc-diagram";
        box.setAttribute("data-testid", "doc-diagram");
        // the SVG is mermaid's own output under securityLevel "strict" (labels are text)
        box.innerHTML = svg;
        pre.replaceWith(box);
      } catch (e) {
        // not a valid diagram: the source stays readable, with the reason
        const note = document.createElement("div");
        note.className = "faint";
        note.textContent = `This diagram could not be drawn: ${(e as Error).message?.split("\n")[0] ?? "invalid source"}`;
        pre.after(note);
      }
    }
  } catch {
    /* the library failed to load: the source stays readable as a code block */
  }
}

/** Sanitised document HTML. `slot` draws what belongs where a child directive stood. */
export function Markdown({ html, slot, testid }: {
  html: string; slot?: (node: string | null) => React.ReactNode; testid?: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [slots, setSlots] = useState<{ el: Element; node: string | null }[]>([]);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.replaceChildren(sanitizeDocHtml(html));
    setSlots([...el.querySelectorAll(".doc-children, .doc-child")].map((e) => ({ el: e, node: e.getAttribute("data-node") })));
    let dead = false;
    const blocks = [...el.querySelectorAll("pre > code.language-mermaid")];
    if (blocks.length) void drawMermaid(blocks, () => dead);
    // images kept in object storage are read with the session and shown from memory (DOC-11)
    const urls: string[] = [];
    for (const img of [...el.querySelectorAll(`img[${OBJECT_IMAGE_ATTR}]`)] as HTMLImageElement[]) {
      api.documentImage(img.getAttribute(OBJECT_IMAGE_ATTR)!).then((blob) => {
        const url = URL.createObjectURL(blob);
        urls.push(url);
        if (dead) { URL.revokeObjectURL(url); return; }
        img.src = url;
        img.setAttribute("data-loaded", "true");
      }).catch(() => img.setAttribute("data-loaded", "false"));
    }
    return () => { dead = true; urls.forEach((u) => URL.revokeObjectURL(u)); };
  }, [html]);
  return (
    <>
      <div className="doc-md" ref={ref} data-testid={testid} />
      {slot && slots.map((s, i) => createPortal(slot(s.node), s.el, String(i)))}
    </>
  );
}

export type OpenPage = (node: string, release?: string | null) => void;

/** One child of a document: closed until asked for; opening makes one request. */
export function DocAccordion({ item, release, onOpenPage, badge, startOpen }: {
  item: Pick<DocChild, "node" | "title"> & Partial<DocChild>; release?: string | null; onOpenPage?: OpenPage; badge?: React.ReactNode; startOpen?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [doc, setDoc] = useState<DocView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const asked = useRef(false);
  const toggle = useCallback(() => {
    setOpen((o) => !o);
    if (!asked.current) {
      asked.current = true;
      api.document(item.node, release).then(setDoc).catch((e) => setError((e as Error).message));
    }
  }, [item.node, release]);
  useEffect(() => { if (startOpen && !asked.current) toggle(); }, [startOpen, toggle]);
  const id = localId(item.node);
  return (
    <div className={`doc-acc ${open ? "open" : ""}`} data-testid={`doc-acc-${id}`}>
      <div className="doc-acc-head">
        <button className="doc-acc-toggle" aria-expanded={open} onClick={toggle} data-testid={`doc-acc-toggle-${id}`}>
          <span className="doc-acc-caret" aria-hidden>{open ? "▾" : "▸"}</span>
          {item.level && <span className="chip">{item.level}</span>}
          <b>{item.title || localKey(item.node)}</b>
          {badge}
          {item.stale && <span className="badge at_risk">stale</span>}
          {item.has_doc === false && <span className="faint">no document yet</span>}
        </button>
        {onOpenPage && <button className="link-btn" onClick={() => onOpenPage(item.node, release)} data-testid={`doc-open-page-${id}`}>Open as page</button>}
      </div>
      {open && (
        <div className="doc-acc-body" data-testid={`doc-acc-body-${id}`}>
          {error && <div className="field-error">{error}</div>}
          {!doc && !error && <div className="faint">Loading…</div>}
          {doc && <DocBody node={item.node} release={release} initial={doc} onOpenPage={onOpenPage} nested />}
        </div>
      )}
    </div>
  );
}

/** The children of a documented node, one level, as accordions. With `lazy` the list itself
 *  is not asked for until it is opened ("Explore the code" on the project page, DOC-16). */
export function DocChildren({ parent, release, items, lazy, onOpenPage, label }: {
  parent: string; release?: string | null; items?: DocChild[]; lazy?: boolean; onOpenPage?: OpenPage; label?: string;
}) {
  const [list, setList] = useState<DocChild[] | null>(items ?? null);
  const [open, setOpen] = useState(!lazy);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => { if (items) setList(items); }, [items]);
  const ask = () => {
    setOpen((o) => !o);
    if (list === null) api.documentChildren(parent, release).then((r) => setList(r.children)).catch((e) => setError((e as Error).message));
  };
  return (
    <div className="doc-children-list" data-testid="doc-children">
      {lazy && (
        <button className="doc-acc-toggle explore" aria-expanded={open} onClick={ask} data-testid="explore-code">
          <span className="doc-acc-caret" aria-hidden>{open ? "▾" : "▸"}</span><b>{label ?? "Explore the code"}</b>
          <span className="faint">contexts, then containers, then components</span>
        </button>
      )}
      {open && error && <div className="field-error">{error}</div>}
      {open && lazy && list === null && !error && <div className="faint">Loading…</div>}
      {open && list?.length === 0 && lazy && <div className="faint" data-testid="doc-no-children">Nothing here yet.</div>}
      {open && list?.map((c) => <DocAccordion key={c.node} item={c} release={release} onOpenPage={onOpenPage} />)}
    </div>
  );
}

function Editor({ node, initial, onSaved, onCancel }: { node: string; initial: string; onSaved: (v: DocView) => void; onCancel: () => void }) {
  const toast = useToast();
  const [draft, setDraft] = useState(initial);
  const [preview, setPreview] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);
  // an image goes to object storage; the document holds only the reference to it (DOC-11)
  const addImage = async (file: File | undefined) => {
    if (!file) return;
    try {
      const data = await new Promise<string>((resolve, reject) => {
        const r = new FileReader();
        r.onload = () => resolve(String(r.result));
        r.onerror = () => reject(new Error("the file could not be read"));
        r.readAsDataURL(file);
      });
      const up = await api.uploadDocumentImage(data);
      const alt = file.name.replace(/\.[^.]*$/, "").replace(/[\[\]()]/g, " ").trim() || "image";
      setDraft((d) => `${d}${d && !d.endsWith("\n") ? "\n" : ""}\n![${alt}](${up.ref})\n`);
      toast("success", "Image stored; its reference was added at the end");
    } catch (e) { toast("error", (e as Error).message); }
    if (fileRef.current) fileRef.current.value = "";
  };
  const showPreview = async () => {
    if (preview !== null) { setPreview(null); return; }
    try { setPreview((await api.renderDocument(draft)).html); } catch (e) { toast("error", (e as Error).message); }
  };
  return (
    <div className="doc-editor" data-testid="doc-editor">
      {preview === null
        ? <textarea className="textarea code" value={draft} onChange={(e) => setDraft(e.target.value)} autoFocus name="kh-doc-body" autoComplete="off"
            data-testid="doc-editor-text" placeholder={"Markdown. A line `::children` marks where the children appear."} />
        : <div className="doc-preview" data-testid="doc-preview"><Markdown html={preview} slot={() => <span className="faint">(the children appear here)</span>} /></div>}
      <div className="row">
        <button className="btn sm" onClick={showPreview} data-testid="doc-preview-toggle">{preview === null ? "Preview" : "Back to editing"}</button>
        <input type="file" accept="image/png,image/jpeg,image/gif,image/webp" ref={fileRef} style={{ display: "none" }} data-testid="doc-image-file" name="kh-doc-image"
          onChange={(e) => void addImage(e.target.files?.[0])} />
        <button className="btn sm" type="button" disabled={preview !== null} onClick={() => fileRef.current?.click()} data-testid="doc-add-image"
          title="Store a PNG, JPEG, GIF or WebP image (at most 1 MiB) in object storage and add its reference to the document">Add image</button>
        <span className="faint">Markdown · HTML is removed</span>
        <span className="spacer" />
        <button className="btn sm ghost-btn" onClick={onCancel} data-testid="doc-edit-cancel">Cancel</button>
        <button className="btn sm primary" disabled={busy || !draft.trim()} data-testid="doc-save" onClick={async () => {
          setBusy(true);
          try { onSaved(await api.writeDocument(node, draft)); toast("success", "Saved as a new revision"); }
          catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); }
        }}>Save</button>
      </div>
    </div>
  );
}

/** A document: its state (stale, not final, none), its text, its proposals and its children. */
export function DocBody({ node, release, initial, onOpenPage, nested, lazyChildren, onChanged, heading }: {
  node: string; release?: string | null; initial?: DocView | null; onOpenPage?: OpenPage;
  /** Drawn inside an accordion: the title is already in its header. */
  nested?: boolean;
  /** The children list is asked for only when opened (the project page). */
  lazyChildren?: boolean;
  onChanged?: (v: DocView) => void;
  /** Show the node's title above the text (overlays). */
  heading?: boolean;
}) {
  const toast = useToast();
  const [doc, setDoc] = useState<DocView | null>(initial ?? null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  useEffect(() => {
    if (initial !== undefined) { setDoc(initial); return; }
    let dead = false;
    setDoc(null); setError(null);
    api.document(node, release).then((d) => { if (!dead) setDoc(d); }).catch((e) => { if (!dead) setError((e as Error).message); });
    return () => { dead = true; };
  }, [node, release, initial]);

  if (error) return <div className="field-error" data-testid="doc-error">{error}</div>;
  if (!doc) return <div className="faint" data-testid="doc-loading">Loading…</div>;

  const id = localId(doc.node ?? node);
  // a document read through a release, a pinned revision or a frozen release's own is not edited
  const editable = !release && !doc.pinned && !doc.frozen;
  const saved = (v: DocView) => { const next = { ...v, children: v.children ?? doc.children }; setDoc(next); setEditing(null); onChanged?.(next); };
  const startEdit = async () => {
    if (!doc.exists) { setEditing(""); return; }
    try {
      const revs = await api.documentRevisions(doc.node);
      setEditing(String(revs.find((r: Json) => r.current)?.body ?? ""));
    } catch (e) { toast("error", (e as Error).message); }
  };
  const decide = async (version: string, accept: boolean) => {
    try { saved(await api.decideDocumentProposal(version, accept)); toast("success", accept ? "The proposed revision is now the document" : "Proposal discarded"); }
    catch (e) { toast("error", (e as Error).message); }
  };
  // what a release contains is read through that release (a frozen one shows what it pinned)
  const isRelease = doc.node.startsWith("releases/");
  const within = release ?? (isRelease ? doc.node : null);
  const children = (
    <DocChildren parent={doc.node} release={within} items={lazyChildren ? undefined : doc.children ?? []} lazy={lazyChildren} onOpenPage={onOpenPage} />
  );
  const hasSlot = !!doc.html && doc.html.includes('class="doc-children"');
  return (
    <div className={`doc ${nested ? "nested" : ""}`} data-testid={`doc-${id}`} data-doc-state={!doc.exists ? "none" : doc.stale ? "stale" : "current"}>
      {(heading || doc.stale || doc.exists || editable) && (
        <div className="doc-meta">
          {heading && <b className="doc-title">{doc.title ?? localKey(doc.node)}</b>}
          {isRelease && doc.final === false && <span className="badge at_risk" data-testid="doc-not-final" title="This release is still open: its document changes until the release is frozen">not final</span>}
          {isRelease && doc.final === true && <span className="badge pass" data-testid="doc-final" title="Frozen with its release: it shows the revisions it pinned">frozen</span>}
          {doc.stale && <span className="badge at_risk" data-testid="doc-stale">stale</span>}
          {doc.exists && <span className="faint" data-testid="doc-author">written by {authorLabel(doc.written_by)}{doc.written_at ? ` · ${relTime(doc.written_at)}` : ""}</span>}
          <span className="spacer" />
          {editable && editing === null && <Hint tip="Edit the text of this one document (Markdown). The documents of the nodes beneath it are edited on their own pages."><button className="link-btn" onClick={startEdit} data-testid="doc-edit">{doc.exists ? "Edit text" : "Write it"}</button></Hint>}
        </div>
      )}
      {doc.stale && (
        <div className="doc-stale-note" data-testid="doc-stale-note">
          Written against version <span className="mono" data-testid="doc-written-against">{shortVersion(doc.written_against)}</span>;
          the node is now at version <span className="mono" data-testid="doc-current-version">{shortVersion(doc.current_version)}</span>.
          The documentation agent rewrites it after the next accepted work item.
        </div>
      )}
      {editing !== null
        ? <Editor node={doc.node} initial={editing} onSaved={saved} onCancel={() => setEditing(null)} />
        : doc.exists && doc.html !== undefined
          ? <Markdown html={doc.html} testid="doc-html" slot={(named) => named
              ? <DocAccordion item={{ node: named, title: localKey(named) }} release={within} onOpenPage={onOpenPage} />
              : children} />
          : <div className="doc-empty" data-testid="doc-empty">No document yet. {release ? "This release did not include one." : "The documentation agent writes one after the next accepted work item, or write it yourself."}</div>}
      {editing === null && doc.proposals?.map((p) => (
        <div className="doc-proposal" key={p.version} data-testid="doc-proposal">
          <div className="doc-meta">
            <span className="badge ghost">proposed</span>
            <span className="faint">by {authorLabel(p.written_by)} · {relTime(p.written_at)}{p.reason ? ` · ${p.reason}` : ""}</span>
            <span className="spacer" />
            <button className="btn sm ghost-btn" onClick={() => decide(p.version, false)} data-testid="doc-proposal-discard">Discard</button>
            <button className="btn sm primary" onClick={() => decide(p.version, true)} data-testid="doc-proposal-accept">Use this</button>
          </div>
          <p className="faint" style={{ margin: "2px 0 6px" }}>A person wrote the current text, so this revision was not put in its place. It is shown here for you to decide.</p>
          <Markdown html={p.html} testid="doc-proposal-html" slot={() => <span className="faint">(the children appear here)</span>} />
        </div>
      ))}
      {editing === null && (!hasSlot || !doc.exists) && (lazyChildren || (doc.children?.length ?? 0) > 0) && children}
    </div>
  );
}
