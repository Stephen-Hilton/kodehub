// The ontology view (build spec A10, N-22): what kinds of node and edge exist, drawn from the
// ontology stored in the graph. Each of the six hubs is shown as two things joined by
// `has_member` marked 1:M: the plural hub node and the singular type of its members.
import { useEffect, useMemo, useState } from "react";
import { api, type Json } from "../lib/api";
import { projectTypes, sortedProps, type Ontology, type OntologyNodeType } from "../lib/ontology";
import { X as IconX } from "./icons";

const RULE_HELP: Record<string, string> = {
  req: "must be given", fill: "filled in and saved when left out", inh: "inherited when not set",
  opt: "optional; not stored when left out", sys: "set by Kodehub",
};

function PropTable({ t }: { t: { properties: Ontology["node_types"][number]["properties"] } }) {
  return (
    <table className="onto-props">
      <thead><tr><th>Property</th><th>Type</th><th>Rule</th><th>Default or source</th></tr></thead>
      <tbody>
        {sortedProps(t).map((p) => (
          <tr key={p.name} data-testid={`onto-prop-${p.name}`}>
            <td className="mono">{p.name}{p.spec_name && <span className="faint"> (spec: {p.spec_name})</span>}</td>
            <td>{p.type_text}</td>
            <td><span className={`onto-rule r-${p.rule}`} title={RULE_HELP[p.rule]}>{p.rule}</span></td>
            <td className="faint">{p.default !== undefined ? JSON.stringify(p.default) : ""}{p.via_edge ? `the ${p.via_edge} edge` : ""} {p.description}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/** The child hubs below a hub, to any depth (N-16), each on its own line under its parent. */
function HubTree({ parent, hubs, depth, sel, onPick }: { parent: string; hubs: Json[]; depth: number; sel: string | null; onPick: (key: string) => void }) {
  const kids = hubs.filter((h) => h.parent === `hubs/${parent}`);
  if (!kids.length) return null;
  return (
    <>
      {kids.map((c) => (
        <div key={c._key} className="onto-childhub" style={{ marginLeft: depth * 14 }}>
          <button className={`chip ${sel === `hub:${c._key}` ? "on" : ""}`} data-testid={`onto-childhub-${c._key}`} data-parent={parent} onClick={() => onPick(c._key)}
            title={`A child hub of ${parent}: hubs/${c._key}`}>↳ {c.name} <span className="faint">· {c.member_count ?? 0} member{c.member_count === 1 ? "" : "s"}</span></button>
          <HubTree parent={c._key} hubs={hubs} depth={depth + 1} sel={sel} onPick={onPick} />
        </div>
      ))}
    </>
  );
}

/** The defaults a hub (or the cluster) gives for inherited properties: one field per
 *  property, saved as the whole set. An empty field is a default removed. */
function DefaultsForm({ names, value, disabled, onSave, testid }: { names: string[]; value: Json; disabled: boolean; onSave: (d: Json) => Promise<unknown>; testid: string }) {
  const [draft, setDraft] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const text = (v: Json) => (v === undefined || v === null ? "" : typeof v === "string" ? v : JSON.stringify(v));
  useEffect(() => { setDraft(Object.fromEntries(names.map((n) => [n, text(value?.[n])]))); setErr(""); }, [JSON.stringify(value), names.join()]); // eslint-disable-line react-hooks/exhaustive-deps
  const same = names.every((n) => (draft[n] ?? "") === text(value?.[n]));
  const save = (e: React.FormEvent) => {
    e.preventDefault();
    const out: Record<string, Json> = {};
    for (const n of names) {
      const t = (draft[n] ?? "").trim();
      if (!t) continue;
      // a number or a list is given as JSON; anything else is text
      let v: Json = t;
      if (/^(-?\d+(\.\d+)?|\[.*\])$/.test(t)) { try { v = JSON.parse(t); } catch { v = t; } }
      out[n] = v;
    }
    setBusy(true); setErr("");
    onSave(out).catch((x) => setErr((x as Error).message)).finally(() => setBusy(false));
  };
  return (
    <form className="onto-defaults" onSubmit={save} autoComplete="off" data-testid={testid}>
      {names.map((n) => (
        <label key={n} className="row" style={{ gap: 6 }}>
          <span className="mono" style={{ width: 110 }}>{n}</span>
          <input className="input" style={{ flex: 1 }} value={draft[n] ?? ""} disabled={disabled} onChange={(e) => setDraft({ ...draft, [n]: e.target.value })}
            placeholder="no default" data-testid={`${testid}-${n}`} name={`kh-default-${n}`} />
        </label>
      ))}
      {names.length === 0 && <span className="faint">Its members have no inherited properties.</span>}
      {err && <div className="field-error" data-testid={`${testid}-error`}>{err}</div>}
      {names.length > 0 && <div className="row"><span style={{ flex: 1 }} /><button className="btn sm primary" disabled={disabled || busy || same} data-testid={`${testid}-save`}>Save defaults</button></div>}
    </form>
  );
}

/** One hub, opened from the view: its defaults, its child hubs and its members (N-15 to N-18).
 *  Everyone reads it; the system admin changes it. */
function HubDetail({ hub, hubs, o, admin, onChanged }: { hub: Json; hubs: Json[]; o: Ontology; admin: boolean; onChanged: () => void }) {
  const [members, setMembers] = useState<string[] | null>(null);
  const [note, setNote] = useState("");
  const [name, setName] = useState("");
  const [err, setErr] = useState("");
  const kind = o.hubs.find((h) => h.hub === hub.kind);
  const memberType = o.node_types.find((t) => t.type === kind?.member_type);
  const inh = (memberType?.properties ?? []).filter((p) => p.rule === "inh").map((p) => p.name);
  const walkable = hub.kind !== "work_queue" && hub.kind !== "audit_logs";
  const loadMembers = () => {
    setMembers(null); setNote("");
    if (!walkable) { setNote("The work queue and the audit log are never listed as members: they are read through their own queries."); return; }
    if (!admin) { setNote("The system admin can list and move the members."); return; }
    api.hubMembers(hub._key).then((m) => setMembers(m.members)).catch((e) => setNote(e.message));
  };
  useEffect(loadMembers, [hub._key, hub.member_count, admin]); // eslint-disable-line react-hooks/exhaustive-deps
  const others = hubs.filter((h) => h.kind === hub.kind && h._key !== hub._key);
  const fail = (e: unknown) => setErr((e as Error).message);
  return (
    <section data-testid="onto-hub-detail">
      <h3>Hub <span className="mono" data-testid="onto-hub-detail-key">{hub._key}</span> <span className="faint">{hub.name !== hub._key ? `${hub.name} · ` : ""}{hub.member_count ?? 0} member{hub.member_count === 1 ? "" : "s"} · holds {kind?.member_type ?? hub.kind} nodes{hub.parent ? ` · child of ${String(hub.parent).replace("hubs/", "")}` : " · a top hub of the cluster"}</span></h3>
      <p className="faint">A member with no value of its own for an inherited property takes this hub's default, then the parent hub's, and last the cluster's. {admin ? "" : "Only the system admin changes hubs."}</p>
      <div className="cascade-label">Defaults for its members</div>
      <DefaultsForm names={inh} value={hub.defaults ?? {}} disabled={!admin} testid="hub-defaults"
        onSave={(d) => api.setHubDefaults(hub._key, d).then(onChanged)} />
      {walkable && (
        <>
          <div className="cascade-label" style={{ marginTop: 10 }}>Child hubs</div>
          <form className="row" autoComplete="off" onSubmit={(e) => { e.preventDefault(); setErr(""); api.createHub(hub._key, name.trim()).then(() => { setName(""); onChanged(); }).catch(fail); }}>
            <input className="input" style={{ flex: 1 }} placeholder="Name of a new child hub, such as Sales" value={name} disabled={!admin} onChange={(e) => setName(e.target.value)} data-testid="hub-new-name" name="kh-hub-name" />
            <button className="btn sm" disabled={!admin || !name.trim()} data-testid="hub-new-add">Add child hub</button>
          </form>
        </>
      )}
      <div className="cascade-label" style={{ marginTop: 10 }}>Members</div>
      {note && <div className="faint" data-testid="hub-members-note">{note}</div>}
      {members && members.length === 0 && <div className="faint" data-testid="hub-members-empty">No members of its own (members of its child hubs are listed there).</div>}
      {members?.map((m) => (
        <div key={m} className="row" style={{ gap: 8, padding: "2px 0" }} data-testid={`hub-member-${m}`}>
          <span className="mono" style={{ flex: 1 }}>{m}</span>
          {others.length > 0 && (
            <select className="input" style={{ width: 200 }} value="" disabled={!admin} data-testid={`hub-move-${m}`} name="kh-hub-move"
              onChange={(e) => { const to = e.target.value; if (!to) return; setErr(""); api.moveHubMember(to, m).then(onChanged).catch(fail); }}>
              <option value="">Move to another hub…</option>
              {others.map((h) => <option key={h._key} value={h._key}>{h._key}</option>)}
            </select>
          )}
        </div>
      ))}
      {err && <div className="field-error" data-testid="hub-error">{err}</div>}
    </section>
  );
}

export function OntologyView({ onClose, admin = false }: { onClose: () => void; admin?: boolean }) {
  const [o, setO] = useState<Ontology | null>(null);
  const [hubs, setHubs] = useState<Json | null>(null);
  const [err, setErr] = useState("");
  const [sel, setSel] = useState<string | null>(null);
  const loadHubs = () => api.hubs().then(setHubs).catch(() => {});
  useEffect(() => {
    api.ontology().then(setO).catch((e) => setErr(e.message));
    loadHubs();
  }, []);
  const all: Json[] = hubs?.hubs ?? [];
  const count = (hub: string) => all.find((h: Json) => h._key === hub)?.member_count;
  const selHub = sel?.startsWith("hub:") ? all.find((h) => `hub:${h._key}` === sel) : undefined;
  // every property some type inherits: what the cluster can give a last default for
  const clusterNames = useMemo(() => (o ? [...new Set(o.node_types.flatMap((t) => t.properties.filter((p) => p.rule === "inh").map((p) => p.name)))].sort() : []), [o]);
  const types = useMemo(() => (o ? o.node_types.filter((t) => t.scope !== "system") : []), [o]);
  const selected: OntologyNodeType | undefined = types.find((t) => t.type === sel);
  const selEdge = o?.edge_types.find((e) => `edge:${e.name}` === sel);

  return (
    <div className="onto-backdrop" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <div className="onto-panel glass" role="dialog" aria-label="Ontology" data-testid="ontology-view">
        <div className="onto-head">
          <b>Ontology</b>
          <span className="faint">every kind of node and edge in the graph, as stored in the graph · plural hub → singular member</span>
          <span style={{ flex: 1 }} />
          <button className="btn sm ghost-btn" onClick={onClose} aria-label="Close" data-testid="ontology-close"><IconX /></button>
        </div>
        {err && <div className="field-error">{err}</div>}
        {!o ? <div className="faint" style={{ padding: 16 }}>Loading…</div> : (
          <div className="onto-body">
            <section>
              <h3>Hubs</h3>
              <p className="faint">One plural hub node holds many singular nodes of one kind. The six top hubs hang from the cluster.</p>
              <button className={`onto-cluster ${sel === "cluster" ? "on" : ""}`} data-testid="onto-cluster" onClick={() => setSel("cluster")} title="The installation: the end of every inheritance chain. Click for its defaults.">cluster</button>
              <div className="onto-hubs" data-testid="onto-hubs">
                {o.hubs.map((h) => (
                  <div className="onto-hub-row" key={h.hub} data-testid={`onto-hubrow-${h.hub}`}>
                    <span className="onto-has-hub faint">has_hub</span>
                    <div className={`onto-box hub ${sel === `hub:${h.hub}` ? "on" : ""}`} data-testid={`onto-hub-${h.hub}`} title={`A node in the hubs collection: hubs/${h.hub}`}>
                      <b>{h.hub}</b>
                      <span className="faint">hub{count(h.hub) !== undefined ? ` · ${count(h.hub)} member${count(h.hub) === 1 ? "" : "s"}` : ""}</span>
                      <button className="link-btn" data-testid={`onto-hub-open-${h.hub}`} onClick={() => setSel(`hub:${h.hub}`)}>defaults, child hubs, members</button>
                      {/* child hubs to any depth, each under its parent (N-16) */}
                      <HubTree parent={h.hub} hubs={all} depth={0} sel={sel} onPick={(k) => setSel(`hub:${k}`)} />
                    </div>
                    <div className="onto-arrow" data-testid={`onto-edge-${h.hub}`}>
                      <span className="mono">{h.edge}</span><span className="onto-card" data-testid={`onto-card-${h.hub}`}>{h.cardinality}</span>
                      <i />
                    </div>
                    <button className="onto-box member" data-testid={`onto-member-${h.member_type}`} onClick={() => setSel(h.member_type)}
                      title={`The type of each member; stored in the ${h.member_collection} collection`}>
                      <b>{h.member_type}</b><span className="faint">in {h.member_collection}</span>
                    </button>
                  </div>
                ))}
              </div>
            </section>
            <section>
              <h3>Inside a project</h3>
              <p className="faint">The project node is the hub of its own contents: <span className="mono" data-testid="onto-project-pattern">project --1:M--&gt; each type below</span>.</p>
              <div className="onto-types" data-testid="onto-project-types">
                {projectTypes(o).map((t) => (
                  <button key={t} className={`chip ${sel === t ? "on" : ""}`} data-testid={`onto-type-${t}`} onClick={() => setSel(t)}>{t}</button>
                ))}
              </div>
            </section>
            <section>
              <h3>Edges</h3>
              <div className="onto-types" data-testid="onto-edges">
                {o.edge_types.map((e) => (
                  <button key={e.name} className={`chip ${sel === `edge:${e.name}` ? "on" : ""}`} data-testid={`onto-edgetype-${e.name}`} onClick={() => setSel(`edge:${e.name}`)}>{e.name} <span className="faint">{e.cardinality}</span></button>
                ))}
              </div>
            </section>
            {sel === "cluster" && (
              <section data-testid="onto-cluster-detail">
                <h3>Cluster <span className="faint">the installation · the last default of every inherited property</span></h3>
                <p className="faint">A value set here applies wherever nothing nearer sets one: not the node, not what contains it, not its hub chain. {admin ? "" : "Only the system admin changes it."}</p>
                <DefaultsForm names={clusterNames} value={hubs?.cluster?.defaults ?? {}} disabled={!admin} testid="cluster-defaults"
                  onSave={(d) => api.setClusterDefaults(d).then(loadHubs)} />
              </section>
            )}
            {selHub && <HubDetail hub={selHub} hubs={all} o={o} admin={admin} onChanged={loadHubs} />}
            {selected && (
              <section data-testid="onto-detail">
                <h3><span className="mono">{selected.type}</span> <span className="faint">stored in <span className="mono" data-testid="onto-detail-collection">{selected.collection}</span>{selected.immutable ? " · immutable" : ""}</span></h3>
                <p className="faint">{selected.description}</p>
                <PropTable t={selected} />
              </section>
            )}
            {selEdge && (
              <section data-testid="onto-detail">
                <h3><span className="mono">{selEdge.name}</span> <span className="faint">{selEdge.cardinality}</span></h3>
                <p className="faint">{selEdge.description}</p>
                <div className="onto-pairs">{selEdge.pairs.map((p) => <span key={`${p.from}>${p.to}`} className="chip">{p.from_type} → {p.to_type}</span>)}</div>
                <PropTable t={selEdge} />
              </section>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
