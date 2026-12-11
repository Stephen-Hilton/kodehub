import { describe, expect, it } from "vitest";
import { edgesOf, hubPairText, projectTypes, sortedProps, type Ontology } from "./ontology";

const o: Ontology = {
  rules: {},
  hubs: [{ hub: "users", member_type: "user", member_collection: "users", edge: "has_member", cardinality: "1:M" }],
  node_types: [
    { type: "user", collection: "users", scope: "global", immutable: false, description: "", properties: [
      { name: "time_zone", type: "text", type_text: "text", rule: "inh", in_spec: true, stored: true, description: "" },
      { name: "username", type: "text", type_text: "text", rule: "req", in_spec: true, stored: true, description: "" },
    ] },
    { type: "context", collection: "contexts", scope: "project", immutable: false, description: "", properties: [] },
    { type: "setting", collection: "settings", scope: "system", immutable: false, description: "", properties: [] },
  ],
  edge_types: [
    { name: "has_member", scope: "global", cardinality: "1:M", description: "", in_spec: true, properties: [],
      pairs: [{ from: "hubs", to: "users", from_type: "hub", to_type: "user" }] },
    { name: "contains", scope: "project", cardinality: "1:M", description: "", in_spec: true, properties: [],
      pairs: [{ from: "projects", to: "contexts", from_type: "project", to_type: "context" }] },
  ],
};

describe("ontology helpers", () => {
  it("writes a hub as plural hub, edge with cardinality, singular member", () => {
    expect(hubPairText(o.hubs[0])).toBe("users --has_member 1:M--> user");
  });
  it("lists the types that hang from the project", () => {
    expect(projectTypes(o)).toEqual(["context"]);
  });
  it("finds the edges of a collection and orders properties by rule", () => {
    expect(edgesOf(o, "users")).toEqual(["has_member"]);
    expect(edgesOf(o, "contexts")).toEqual(["contains"]);
    expect(sortedProps(o.node_types[0]).map((p) => p.name)).toEqual(["username", "time_zone"]);
  });
});
