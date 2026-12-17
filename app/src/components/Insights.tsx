// "Validation becomes a query": code no requirement reaches (orphans) and code that is the same
// or nearly the same (merge candidates), live. Each category says what it is and what to do;
// each item opens its lightbox, shows itself on the graph, and has its one action (UI
// improvements 10.1, 10.2). The actions queue work for a coding agent: like every change, the
// result is a proposal that is reviewed and tested before it is accepted.
import { useEffect, useState } from "react";
import { api, type Json } from "../lib/api";
import { onKodehubEvent } from "../lib/useKodehub";
import { useToast } from "./Toasts";
import { Hint, Pill } from "./ui";

const keyOf = (id: string) => id.split("/")[1] ?? id;

export function Insights({ onSelect, onOpenCode }: {
  /** Show a node on the Design graph. */
  onSelect: (id: string) => void;
  /** Open a code node's lightbox here, over the list. */
  onOpenCode?: (key: string) => void;
}) {
  const toast = useToast();
  const [orphans, setOrphans] = useState<Json[]>([]);
  const [dups, setDups] = useState<{ exact: Json[]; near: Json[] }>({ exact: [], near: [] });
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [queued, setQueued] = useState<Set<string>>(new Set());
  useEffect(() => {
    const load = () => {
      api.orphans().then(setOrphans).catch(() => {});
      api.nearDuplicates(0.6).then(setDups).catch(() => {});
    };
    load();
    let t: number | undefined;
    const off = onKodehubEvent((e) => {
      if (e.type === "node.changed" || e.type === "proposal.updated") { window.clearTimeout(t); t = window.setTimeout(load, 400); }
    });
    return () => { off(); window.clearTimeout(t); };
  }, []);
  const toggle = (k: string) => setOpen((o) => ({ ...o, [k]: !o[k] }));
  const queue = async (mark: string, target: string, kind: string, description: string, done: string) => {
    try {
      await api.createWorkItem({ agent_type: "coding", kind, target, task: { description } });
      setQueued((q) => new Set(q).add(mark));
      toast("success", done);
    } catch (e) { toast("error", (e as Error).message); }
  };
  const groups = [
    ...dups.exact.map((d) => ({ key: `x:${d.content_hash}`, label: `${d.symbols.length} identical`, tone: "ghost" as const, items: d.symbols as Json[], why: "The same code, character for character." })),
    ...dups.near.map((d) => ({ key: `n:${d.a.id}:${d.b.id}`, label: `${Math.round(d.similarity * 100)}% similar`, tone: "neutral" as const, items: [d.a, d.b] as Json[], why: "Nearly the same code: check that they really do the same thing before merging." })),
  ];
  const name = (x: Json) => (
    <button className="link-btn mono" onClick={() => (onOpenCode ? onOpenCode(keyOf(x.id)) : onSelect(x.id))} data-testid={`insight-open-${keyOf(x.id)}`}>{x.display_name}</button>
  );
  const showIn = (id: string) => (
    <button className="btn sm ghost-btn" onClick={() => onSelect(id)} data-testid={`insight-show-${keyOf(id)}`}>Show in graph</button>
  );
  return (
    <div className="insights" data-testid="insights">
      <div className="section-head" style={{ paddingTop: 6 }}>
        <span className="section-title">Maintenance</span>
        <span className="faint" style={{ fontSize: 11.5 }}>found by queries over the graph, kept up to date</span>
      </div>

      <div className="insight" data-testid="insight-orphans">
        <button className="insight-head" onClick={() => toggle("orphans")} aria-expanded={!!open.orphans} disabled={!orphans.length}>
          <span className="dot" style={{ background: orphans.length ? "var(--orphan)" : "var(--pass)" }} />
          <b>Orphans</b><span className="spacer" /><span className="faint">{orphans.length}</span>
          {orphans.length > 0 && <span className="caret">{open.orphans ? "▾" : "▸"}</span>}
        </button>
        <div className="faint insight-what">Code that no requirement reaches. Either a requirement is missing, or nothing needs the code: then expire it.</div>
        {open.orphans && orphans.map((o) => (
          <div className="insight-item" key={o.id} data-testid={`orphan-${keyOf(o.id)}`}>
            <div className="row">{name(o)}<span className="faint" style={{ fontSize: 11.5 }}>{[o.kind, o.language].filter(Boolean).join(" · ")}</span></div>
            <div className="row insight-actions">
              {showIn(o.id)}
              <span className="spacer" />
              <Hint tip="Queues a coding agent to remove this code and anything only it uses. Like every change, its proposal is reviewed and every affected test runs before it is accepted.">
                <button className="btn sm" disabled={queued.has(o.id)} data-testid={`orphan-expire-${keyOf(o.id)}`}
                  onClick={() => queue(o.id, o.id, "expire", `Expire ${o.display_name}: no requirement reaches it. Remove it and anything only it uses, unless a test shows it is needed (then say which requirement it serves).`, `Queued: expire ${o.display_name}`)}>
                  {queued.has(o.id) ? "Queued" : "Expire"}
                </button>
              </Hint>
            </div>
          </div>
        ))}
      </div>

      <div className="insight" data-testid="insight-merge">
        <button className="insight-head" onClick={() => toggle("merge")} aria-expanded={!!open.merge} disabled={!groups.length}>
          <span className="dot" style={{ background: groups.length ? "var(--ghost)" : "var(--pass)" }} />
          <b>Merge candidates</b><span className="spacer" /><span className="faint">{groups.length}</span>
          {groups.length > 0 && <span className="caret">{open.merge ? "▾" : "▸"}</span>}
        </button>
        <div className="faint insight-what">Pieces of code that are the same or nearly the same. Keep one and merge the others into it: their callers then use the one kept.</div>
        {open.merge && groups.map((g) => (
          <div className="insight-item" key={g.key} data-testid={`merge-${g.key}`}>
            <div className="row"><Pill tone={g.tone} tip={g.why}>{g.label}</Pill><span className="faint" style={{ fontSize: 11.5 }}>{g.items.length} pieces of code</span></div>
            {g.items.map((x) => {
              const others = g.items.filter((y) => y.id !== x.id);
              const mark = `${g.key}>${x.id}`;
              return (
                <div className="row insight-actions" key={x.id}>
                  {name(x)}
                  <span className="spacer" />
                  {showIn(x.id)}
                  <Hint tip={`Keeps ${x.display_name}; a coding agent changes every caller of ${others.map((y) => y.display_name).join(" and ")} to call it, then removes ${others.length > 1 ? "them" : "it"}. The proposal is reviewed and tested before it is accepted.`}>
                    <button className="btn sm" disabled={queued.has(mark)} data-testid={`merge-keep-${keyOf(x.id)}`}
                      onClick={() => queue(mark, others[0].id, "merge", `Merge ${others.map((y) => y.display_name).join(", ")} into ${x.display_name}: change every caller to use ${x.display_name} (id ${x.id}), then remove ${others.map((y) => `${y.display_name} (${y.id})`).join(", ")}. ${g.why}`, `Queued: merge into ${x.display_name}`)}>
                      {queued.has(mark) ? "Queued" : `Keep this one`}
                    </button>
                  </Hint>
                </div>
              );
            })}
          </div>
        ))}
      </div>
    </div>
  );
}
