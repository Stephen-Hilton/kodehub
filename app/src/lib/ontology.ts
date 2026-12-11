// The stored ontology as the API returns it (GET /api/ontology), and the few pure helpers the
// ontology view needs (build spec A10, N-22).

export interface OntologyProp {
  name: string; type: string; type_text: string; rule: "req" | "fill" | "inh" | "opt" | "sys";
  default?: unknown; fill?: unknown; spec_name?: string; in_spec: boolean; stored: boolean; via_edge?: string;
  base?: boolean; description: string;
}
export interface OntologyNodeType {
  /** The singular type name (`user`). */
  type: string;
  /** The plural collection that stores the nodes (`users`). */
  collection: string;
  scope: "global" | "project" | "system"; immutable: boolean; description: string;
  member_of?: { hub?: string; type?: string; edge?: string; cardinality: string };
  properties: OntologyProp[];
}
export interface OntologyEdgeType {
  name: string; scope: string; cardinality: string; description: string; in_spec: boolean;
  pairs: { from: string; to: string; from_type: string; to_type: string }[];
  properties: OntologyProp[];
}
/** One of the six hubs: the plural hub node and the singular type of its members. */
export interface HubPair { hub: string; member_type: string; member_collection: string; edge: string; cardinality: string }
export interface Ontology { hubs: HubPair[]; node_types: OntologyNodeType[]; edge_types: OntologyEdgeType[]; rules: Record<string, string> }

/** "hub --has_member 1:M--> member", as the view and the docs write the pattern. */
export const hubPairText = (h: HubPair) => `${h.hub} --${h.edge} ${h.cardinality}--> ${h.member_type}`;

/** The project-scoped types, which hang from the project node (N-20): `project --1:M--> type`. */
export const projectTypes = (o: Ontology) => o.node_types.filter((t) => t.scope === "project").map((t) => t.type);

/** The edges an (unversioned or versioned) node type can start or end. */
export const edgesOf = (o: Ontology, collection: string) =>
  o.edge_types.filter((e) => e.pairs.some((p) => p.from === collection || p.to === collection)).map((e) => e.name);

/** Properties a person would list first: what must be given, then defaults, then the rest. */
const RULE_ORDER = ["req", "fill", "inh", "opt", "sys"];
export const sortedProps = (t: { properties: OntologyProp[] }) =>
  [...t.properties].sort((a, b) => RULE_ORDER.indexOf(a.rule) - RULE_ORDER.indexOf(b.rule));
