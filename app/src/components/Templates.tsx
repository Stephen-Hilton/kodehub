// Templates (UI review 18.5, D-184): save a C4 node and what it holds for reuse; find templates
// by words or by idea; bring several in at once, each by link or by copy; see what a template
// holds before bringing it in; and be told when the same code would come in twice.
import cytoscape, { type Core } from "cytoscape";
import { useEffect, useMemo, useRef, useState } from "react";
import { api, type MapData, type MapNode } from "../lib/api";
import { layoutGraph } from "../lib/mapModel";
import { useToast } from "./Toasts";
import { Hint, LbTitle, Modal } from "./ui";
import { LEVEL_STYLE } from "./SystemMap";

export interface TemplateItem { id: string; level: string; label: string; kind?: string; language?: string; parent: string | null; hash: string }
export interface Template {
  _key: string; title: string; description?: string; owner: string; level: string; project: string; root: string;
  allow_link: boolean; allow_clone: boolean; items: TemplateItem[]; edges: { source: string; target: string; kind: string }[];
  versions: { label: string; release: string; at: string }[]; uses?: { links: number; clones: number };
  score?: { words: number; idea: number };
}
export interface Pick { template: Template; mode: "link" | "clone"; pin: string }

const LEVELS: [string, string][] = [["all", "All"], ["context", "Contexts"], ["container", "Containers"], ["component", "Components"], ["code", "Code"]];
const mapLevel = (l: string) => (l === "code" || l === "test" ? "symbol" : l) as MapNode["level"];

/** "Save as template…" in a node's lightbox. */
export function SaveTemplate({ node }: { node: MapNode }) {
  const toast = useToast();
  const [open, setOpen] = useState(false);
  const [title, setTitle] = useState(node.label);
  const [description, setDescription] = useState(node.description ?? "");
  const [owners, setOwners] = useState<{ id: string; label: string }[]>([{ id: "me", label: "My template" }]);
  const [owner, setOwner] = useState("me");
  const [link, setLink] = useState(true);
  const [clone, setClone] = useState(true);
  const [busy, setBusy] = useState(false);
  useEffect(() => { setOpen(false); setTitle(node.label); setDescription(node.description ?? ""); }, [node.id, node.label, node.description]);
  useEffect(() => { if (open) api.templateOwners().then(setOwners).catch(() => {}); }, [open]);
  if (node.kind === "test" || node.ghost || node.linked || node.planned) return null;
  const save = async () => {
    setBusy(true);
    try {
      const t = await api.saveTemplate({ node: node.id, title: title.trim(), description: description.trim(), owner, allow_link: link, allow_clone: clone });
      toast("success", `Saved as template "${t.title}", version ${t.versions?.[0]?.label ?? ""}`);
      setOpen(false);
    } catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); }
  };
  return (
    <div className="tpl-save" data-testid="template-save">
      {!open && (
        <Hint tip="Keep this, and everything inside it, as a template other projects can link to or copy.">
          <button type="button" className="btn sm" onClick={() => setOpen(true)} data-testid="template-save-open">Save as template…</button>
        </Hint>
      )}
      {open && (
        <div className="lc-box tpl-box" data-testid="template-save-form">
          <label className="form-field"><span className="label">Title</span>
            <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} data-testid="template-title" autoComplete="off" /></label>
          <label className="form-field"><span className="label">Description</span>
            <textarea className="textarea" rows={2} value={description} onChange={(e) => setDescription(e.target.value)} data-testid="template-description"
              placeholder="What it does and when to use it: search reads this." /></label>
          <label className="form-field"><span className="label">Whose</span>
            <select className="select" value={owner} onChange={(e) => setOwner(e.target.value)} data-testid="template-owner">
              {owners.map((o) => <option key={o.id} value={o.id}>{o.label}</option>)}
            </select></label>
          <label className="row" style={{ gap: 6 }}><input type="checkbox" checked={link} onChange={(e) => setLink(e.target.checked)} data-testid="template-allow-link" />
            <span><b>Can be linked</b> <span className="faint">: other projects point at it and use it as it is, picking up its new versions</span></span></label>
          <label className="row" style={{ gap: 6 }}><input type="checkbox" checked={clone} onChange={(e) => setClone(e.target.checked)} data-testid="template-allow-clone" />
            <span><b>Can be cloned</b> <span className="faint">: other projects copy its code and configuration and make it their own</span></span></label>
          <div className="row" style={{ justifyContent: "flex-end", gap: 6 }}>
            <button type="button" className="btn sm" onClick={() => setOpen(false)}>Cancel</button>
            <button type="button" className="btn sm primary" disabled={busy || !title.trim() || (!link && !clone)} onClick={save} data-testid="template-save-go">
              {busy ? "Saving…" : "Save template"}</button>
          </div>
        </div>
      )}
    </div>
  );
}

/** A small Design-graph-like drawing of what a template holds. */
function Preview({ t }: { t: Template }) {
  const ref = useRef<HTMLDivElement>(null);
  const cy = useRef<Core | null>(null);
  useEffect(() => {
    if (!ref.current) return;
    const ids = new Set(t.items.map((i) => i.id));
    const data: MapData = {
      mission: null, at: null,
      nodes: t.items.map((i) => ({ id: i.id, key: i.id, level: mapLevel(i.level), label: i.label, parent: i.parent && ids.has(i.parent) ? i.parent : null,
        kind: i.level === "test" ? "test" : i.kind, language: i.language, health: "uncovered" })) as MapNode[],
      edges: t.edges.filter((e) => ids.has(e.source) && ids.has(e.target)).map((e, n) => ({ id: `e${n}`, source: e.source, target: e.target, kind: e.kind })),
    };
    const pos = layoutGraph(data, true, { aspect: 1.5 }).pos;
    const style = (l: string, kind?: string) => (kind === "test" ? LEVEL_STYLE.test : l === "symbol" ? LEVEL_STYLE.code : LEVEL_STYLE[l as "context"] ?? LEVEL_STYLE.code);
    cy.current?.destroy();
    const c = cytoscape({
      container: ref.current, userZoomingEnabled: true, userPanningEnabled: true, boxSelectionEnabled: false, autoungrabify: true,
      elements: [
        ...data.nodes.map((n) => ({ group: "nodes" as const, data: { id: n.id, parent: n.parent ?? undefined, label: n.label, fill: style(n.level, n.kind).fill, line: style(n.level, n.kind).line },
          position: pos.get(n.id) ?? { x: 0, y: 0 }, classes: n.level })),
        ...data.edges.map((e) => ({ group: "edges" as const, data: e })),
      ],
      style: [
        { selector: "node", style: { label: "data(label)", "font-size": 11, color: "#e7eaf3", "text-valign": "center", "text-halign": "center", shape: "round-rectangle",
          width: "label", height: 26, padding: "8px", "background-color": "data(fill)", "border-color": "data(line)", "border-width": 1.5 } },
        { selector: ":parent", style: { "text-valign": "top", "text-margin-y": -4, padding: "14px", "font-size": 12 } },
        { selector: "edge", style: { width: 1.2, "curve-style": "bezier", "line-color": "rgba(139,155,255,0.5)", "target-arrow-shape": "triangle", "target-arrow-color": "rgba(139,155,255,0.7)", "arrow-scale": 0.7 } },
      ],
      layout: { name: "preset", fit: true, padding: 16 } as never,
    });
    cy.current = c;
    (window as unknown as { __kodehubTemplatePreview: Core }).__kodehubTemplatePreview = c;
    return () => { c.destroy(); cy.current = null; };
  }, [t]);
  return <div ref={ref} className="tpl-preview" data-testid="template-preview" />;
}

/** Where the same code would come in twice: one pick holding another, or sharing code with it. */
export function duplicates(picks: Pick[], existing: Set<string>): string[] {
  const code = (t: Template) => t.items.filter((i) => i.level === "code" || i.level === "test");
  const out: string[] = [];
  for (const a of picks) {
    for (const b of picks) {
      if (a === b) continue;
      const ah = new Set(code(a.template).map((i) => i.hash));
      const bs = code(b.template);
      const shared = bs.filter((i) => ah.has(i.hash));
      if (!shared.length) continue;
      const inside = (x: Template, y: Template) => code(y).every((i) => new Set(code(x).map((j) => j.hash)).has(i.hash)) && code(x).length > code(y).length;
      if (inside(b.template, a.template)) continue; // told the other way round
      if (inside(a.template, b.template)) {
        out.push(`"${b.template.title}" is already inside "${a.template.title}" (${shared.length} of its items). Best practice is not to bring the same code in twice.`);
      } else if (a.template._key < b.template._key) {
        out.push(`"${a.template.title}" and "${b.template.title}" share ${shared.length} item${shared.length === 1 ? "" : "s"} (${shared.map((s) => s.label).join(", ")}). Best practice is not to bring the same code in twice.`);
      }
    }
    if (a.mode === "clone") {
      const taken = code(a.template).filter((i) => existing.has(i.label)).map((i) => i.label);
      if (taken.length) out.push(`This project already has ${taken.join(", ")}: the copies from "${a.template.title}" get new names (${taken.map((x) => `${x}_2`).join(", ")}).`);
    }
  }
  return [...new Set(out)];
}

/** The "Select template" lightbox. */
export function TemplatePicker({ onClose, onDone, projectNodes }: { onClose: () => void; onDone: () => void; projectNodes: MapNode[] }) {
  const toast = useToast();
  const [q, setQ] = useState("");
  const [mode, setMode] = useState<"both" | "words" | "ideas">("both");
  const [level, setLevel] = useState("all");
  const [found, setFound] = useState<Template[] | null>(null);
  const [focus, setFocus] = useState<Template | null>(null);
  const [picks, setPicks] = useState<Pick[]>([]);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const t = window.setTimeout(() => {
      setFound(null);
      api.searchTemplates(q, level, mode).then((r) => { setFound(r); setFocus((f) => (f && r.some((x) => x._key === f._key) ? f : r[0] ?? null)); })
        .catch((e) => { toast("error", (e as Error).message); setFound([]); });
    }, 300);
    return () => window.clearTimeout(t);
  }, [q, mode, level]); // eslint-disable-line react-hooks/exhaustive-deps
  const existing = useMemo(() => new Set(projectNodes.filter((n) => n.level === "symbol" && !n.linked).map((n) => n.label)), [projectNodes]);
  const flags = useMemo(() => duplicates(picks, existing), [picks, existing]);
  const toggle = (t: Template) => setPicks((ps) => ps.some((p) => p.template._key === t._key) ? ps.filter((p) => p.template._key !== t._key)
    : [...ps, { template: t, mode: t.allow_clone ? "clone" : "link", pin: "current" }]);
  const setPick = (k: string, ch: Partial<Pick>) => setPicks((ps) => ps.map((p) => (p.template._key === k ? { ...p, ...ch } : p)));
  const groups = useMemo(() => {
    const g = new Map<string, Template[]>();
    for (const t of found ?? []) g.set(t.level, [...(g.get(t.level) ?? []), t]);
    return ["context", "container", "component", "code"].filter((l) => g.has(l)).map((l) => [l, g.get(l)!] as const);
  }, [found]);
  const bring = async () => {
    setBusy(true);
    try {
      const r = await api.importTemplates(picks.map((p) => ({ template: p.template._key, mode: p.mode, pin: p.pin })));
      const renamed = r.imported.flatMap((x: { renamed?: { from: string; to: string }[] }) => x.renamed ?? []);
      toast("success", `Brought in ${r.imported.length} template${r.imported.length === 1 ? "" : "s"}${renamed.length ? `; renamed ${renamed.map((x: { from: string; to: string }) => `${x.from} → ${x.to}`).join(", ")}` : ""}. What belongs in a box waits outside, orange, until you give it a parent.`);
      onDone();
      onClose();
    } catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); }
  };
  return (
    <Modal title={<div className="pop-head"><LbTitle icon="template" type="Select" name="templates" testid="template-picker-title" /></div>} onClose={onClose} width={1080} testid="template-picker"
      foot={<>
        <span className="faint">{picks.length ? `${picks.length} chosen` : "Choose one or more"}</span><span className="spacer" />
        <button className="btn" onClick={onClose}>Cancel</button>
        <button className="btn primary" disabled={busy || !picks.length} onClick={bring} data-testid="template-import">{busy ? "Bringing in…" : `Bring in ${picks.length || ""}`}</button>
      </>}>
      <div className="tpl-picker">
        <div className="tpl-left">
          <div className="row" style={{ gap: 6 }}>
            <input className="input" style={{ flex: 1 }} placeholder="Search templates: a name, what it does, code, parameters…" value={q} autoFocus
              onChange={(e) => setQ(e.target.value)} data-testid="template-search" autoComplete="off" />
            <Hint tip="Words: the words you type, in names, descriptions and code. Ideas: what you mean, even in other words (an embedding model compares meanings). Both: either.">
              <select className="select" value={mode} onChange={(e) => setMode(e.target.value as "both")} data-testid="template-mode">
                <option value="both">Words and ideas</option><option value="words">Words</option><option value="ideas">Ideas</option>
              </select>
            </Hint>
          </div>
          <div className="row tpl-levels">
            {LEVELS.map(([l, label]) => <button key={l} className={`chip ${level === l ? "on" : ""}`} onClick={() => setLevel(l)} data-testid={`template-level-${l}`}>{label}</button>)}
          </div>
          <div className="tpl-results" data-testid="template-results">
            {found === null && <div className="faint">Searching…</div>}
            {found?.length === 0 && <div className="faint" data-testid="template-none">No template matches. Save one from a node's lightbox: Save as template.</div>}
            {groups.map(([l, ts]) => (
              <div key={l}>
                <div className="section-title tpl-sec"><span>{LEVELS.find((x) => x[0] === l)?.[1]}</span><span className="faint">&nbsp;· by use</span></div>
                {ts.map((t) => {
                  const on = picks.some((p) => p.template._key === t._key);
                  return (
                    <div key={t._key} className={`tpl-row ${focus?._key === t._key ? "focus" : ""}`} onClick={() => setFocus(t)} data-testid={`template-row-${t._key}`}>
                      <input type="checkbox" checked={on} onClick={(e) => e.stopPropagation()} onChange={() => toggle(t)} data-testid={`template-pick-${t._key}`} />
                      <div style={{ flex: 1, minWidth: 0 }}>
                        <div className="tpl-title">{t.title}</div>
                        {t.description && <div className="faint tpl-desc">{t.description}</div>}
                        <div className="faint tpl-meta">{t.items.length} item{t.items.length === 1 ? "" : "s"} · v{t.versions[0]?.label} · used {(t.uses?.links ?? 0) + (t.uses?.clones ?? 0)}×
                          {t.owner.startsWith("orgs/") ? " · organization" : ""}{t.score && (t.score.words > 0 || t.score.idea > 0) ? ` · ${t.score.words > 0 ? "words" : ""}${t.score.words > 0 && t.score.idea >= 0.45 ? " + " : ""}${t.score.idea >= 0.45 ? "idea" : ""}` : ""}</div>
                      </div>
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
        </div>
        <div className="tpl-right">
          {focus ? (
            <>
              <div className="section-title tpl-sec"><span>{focus.title}</span><span className="faint">&nbsp;· {focus.level} · {focus.allow_link ? "link" : ""}{focus.allow_link && focus.allow_clone ? " or " : ""}{focus.allow_clone ? "clone" : ""}</span></div>
              <Preview t={focus} />
            </>
          ) : <div className="faint">Choose a template to see what it holds.</div>}
          {picks.length > 0 && (
            <div className="tpl-picks" data-testid="template-picks">
              <div className="section-title"><span>Bring in</span></div>
              {picks.map((p) => (
                <div key={p.template._key} className="tpl-pick" data-testid={`template-chosen-${p.template._key}`}>
                  <b style={{ flex: 1 }}>{p.template.title}</b>
                  <label className="row" style={{ gap: 4 }}><input type="radio" checked={p.mode === "clone"} disabled={!p.template.allow_clone}
                    onChange={() => setPick(p.template._key, { mode: "clone" })} data-testid={`template-clone-${p.template._key}`} /> Clone</label>
                  <label className="row" style={{ gap: 4 }}><input type="radio" checked={p.mode === "link"} disabled={!p.template.allow_link}
                    onChange={() => setPick(p.template._key, { mode: "link" })} data-testid={`template-link-${p.template._key}`} /> Link</label>
                  {p.mode === "link" && (
                    <select className="select sm" value={p.pin} onChange={(e) => setPick(p.template._key, { pin: e.target.value })} data-testid={`template-pin-${p.template._key}`}>
                      <option value="current">Link to current version</option>
                      {p.template.versions.map((v) => <option key={v.release} value={v.release}>Link to release v{v.label}</option>)}
                    </select>
                  )}
                </div>
              ))}
              {picks.some((p) => p.mode === "link") && (
                <div className="lc-warn tpl-warn" data-testid="template-link-warning">
                  A linked template is used as it is: this project cannot change it. You can turn a link into a copy at any time (that breaks the link).
                </div>
              )}
              {flags.map((f) => <div key={f} className="tpl-dup" data-testid="template-duplicate">⚠ {f}</div>)}
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}

/** A node linked from a template: read-only, with what can be done to the link. */
export function LinkedBody({ node, onChanged }: { node: MapNode; onChanged: () => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const l = node.linked!;
  const run = async (f: () => Promise<unknown>, ok: string) => {
    setBusy(true);
    try { await f(); toast("success", ok); onChanged(); } catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); }
  };
  return (
    <div data-testid="linked-node">
      <div className="pop-head"><LbTitle icon={node.level} type={`Linked ${node.level === "symbol" ? "code" : node.level}`} name={node.label} testid="linked-title" /></div>
      <div className="pop-body">
        <div className="lc-warn">From the template <b>{l.title}</b>, {l.pin === "current" ? <>following its newest version (now v{l.version})</> : <>at release v{l.version}</>}. A linked template is used as it is: it cannot be changed here.</div>
        {node.description && <div className="faint">{node.description}</div>}
        {l.root ? (
          <div className="row" style={{ gap: 6, flexWrap: "wrap" }}>
            <Hint tip="Copy this version into the project: the copy is yours to change, and the link ends.">
              <button className="btn sm" disabled={busy} onClick={() => run(() => api.linkToClone(l.link), `${l.title} is now a copy in this project`)} data-testid="linked-clone">Turn into a copy</button>
            </Hint>
            <button className="btn sm danger-ghost" disabled={busy} onClick={() => run(() => api.unlink(l.link), `Link to ${l.title} removed`)} data-testid="linked-unlink">Remove the link</button>
          </div>
        ) : <div className="faint">Part of the linked {l.title}: its root's lightbox turns the link into a copy.</div>}
      </div>
    </div>
  );
}
