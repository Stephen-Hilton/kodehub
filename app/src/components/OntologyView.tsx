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

export function OntologyView({ onClose }: { onClose: () => void }) {
  const [o, setO] = useState<Ontology | null>(null);
  const [hubs, setHubs] = useState<Json | null>(null);
  const [err, setErr] = useState("");
  const [sel, setSel] = useState<string | null>(null);
  useEffect(() => {
    api.ontology().then(setO).catch((e) => setErr(e.message));
    api.hubs().then(setHubs).catch(() => {});
  }, []);
  const count = (hub: string) => (hubs?.hubs ?? []).find((h: Json) => h._key === hub)?.member_count;
  const children = (hub: string) => (hubs?.hubs ?? []).filter((h: Json) => h.parent === `hubs/${hub}`);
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
              <div className="onto-cluster" data-testid="onto-cluster">cluster</div>
              <div className="onto-hubs" data-testid="onto-hubs">
                {o.hubs.map((h) => (
                  <div className="onto-hub-row" key={h.hub} data-testid={`onto-hubrow-${h.hub}`}>
                    <span className="onto-has-hub faint">has_hub</span>
                    <div className="onto-box hub" data-testid={`onto-hub-${h.hub}`} title={`A node in the hubs collection: hubs/${h.hub}`}>
                      <b>{h.hub}</b>
                      <span className="faint">hub{count(h.hub) !== undefined ? ` · ${count(h.hub)} member${count(h.hub) === 1 ? "" : "s"}` : ""}</span>
                      {children(h.hub).map((c: Json) => <span key={c._key} className="chip" data-testid={`onto-childhub-${c._key}`}>{c.name}</span>)}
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
