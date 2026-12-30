import { describe, expect, it } from "vitest";
import { parseLabel } from "./releases";
import { agentsHere, cfgArrangement, configGraph, peopleOf, placeConfig, sourceText, type CfgData } from "./configGraph";

const base: CfgData = {
  name: "Shop", agents: [{ name: "coding", builtin: true, credential: "Client A" }, { name: "review", builtin: true }, { name: "custom:policy" }], caps: { coding: 3 },
  external: [{ key: "ann-laptop", display_name: "Laptop" }], containers: [{ name: "rust", purpose: "test" }],
  envs: ["dev", "blue", "green"].map((name) => ({ name })), people: peopleOf({ owner: "users/ann", shares: [] }, [], {}),
  credentials: [{ id: "1", kind: "api_key", provider: "anthropic", label: "Client A" }, { id: "2", kind: "subscription_token", provider: "anthropic", label: "" }, { id: "3", kind: "git_token", provider: "git", label: "" }],
};

describe("the Configuration graph (D-187)", () => {
  it("bundles every node in one box, and draws no release", () => {
    const { nodes } = configGraph(base);
    expect(nodes.filter((n) => !n.parent).map((n) => n.id)).toEqual(["project", "agents", "ephemeral", "environments", "data", "users", "credentials"]);
    expect(nodes.filter((n) => n.parent === "data").map((n) => n.id)).toEqual(["storage", "backup", "git"]);
    expect(nodes.filter((n) => n.parent === "agents").map((n) => n.id)).toEqual(["agent:coding", "agent:review", "agent:custom:policy", "external:ann-laptop", "mcp"]);
    expect(nodes.some((n) => String(n.kind).startsWith("release"))).toBe(false);
  });
  it("a credential points at the agents that name it, else at all of them; a Git token at the sync", () => {
    const uses = configGraph(base).edges.filter((e) => e.kind === "uses").map((e) => `${e.source}>${e.target}`);
    expect(uses).toEqual(["cred:1>agent:coding", "cred:2>agents", "cred:3>git"]);
  });
  it("every login is tied to its owner and to what uses it, inherited choices too", () => {
    const { nodes, edges } = configGraph({ ...base,
      agents: [{ name: "coding", runs_on: { credential: { value: "Team", source: "org:x" } } }, { name: "review", prompt_layers: [{ missed: ["old text"] }] }],
      external: [{ key: "ann-laptop", display_name: "Laptop", acts_for: "users/ann" }], tokens: [{ id: "t1", user: "ann-laptop", name: "mcp", prefix: "khp_ab" }],
      credentials: [{ id: "1", kind: "api_key", provider: "anthropic", label: "Team", scope: "user:ann" }, { id: "2", kind: "deploy_key", provider: "deploy:blue-default", label: "", scope: "project:p" }] });
    const of = (k: string) => edges.filter((e) => e.kind === k).map((e) => `${e.source}>${e.target}`).sort();
    expect(of("uses")).toEqual(["cred:1>agent:coding", "cred:2>env:blue", "token:t1>external:ann-laptop"]);
    expect(of("owns")).toEqual(["project>cred:2", "user:users/ann>cred:1", "user:users/ann>token:t1"]);
    expect(nodes.find((n) => n.id === "agent:review")!.sub).toContain("no longer fits");
  });
  it("environments are a chain in their order", () => {
    expect(configGraph(base).edges.filter((e) => e.kind === "next").map((e) => `${e.source}>${e.target}`)).toEqual(["env:dev>env:blue", "env:blue>env:green"]);
  });
  it("shared defaults show only what a project inherits", () => {
    const ids = configGraph({ ...base, defaults: true, agents: [], external: [], people: [], containers: [] }).nodes.map((n) => n.id);
    expect(ids).not.toContain("users"); expect(ids).not.toContain("storage"); expect(ids).not.toContain("mcp"); expect(ids).toContain("backup");
  });
  it("no two nodes overlap, in either direction and any canvas", () => {
    const { nodes } = configGraph(base);
    for (const mode of ["star", "td", "lr"] as const) for (const canvas of [{ w: 1400, h: 700 }, { w: 500, h: 900 }]) {
      const pos = placeConfig(nodes, mode, canvas);
      const leaves = nodes.filter((n) => !nodes.some((k) => k.parent === n.id));
      for (const n of leaves) expect(pos[n.id], n.id).toBeDefined();
      for (const a of leaves) for (const b of leaves) if (a.id < b.id) expect(Math.abs(pos[a.id].x - pos[b.id].x) >= 200 || Math.abs(pos[a.id].y - pos[b.id].y) >= 55, `${mode} ${a.id} ${b.id}`).toBe(true);
    }
  });
});

describe("the Star layout (D-192)", () => {
  it("the project is in the middle and the boxes are all around it", () => {
    const { nodes } = configGraph(base);
    for (const canvas of [{ w: 1400, h: 700 }, { w: 500, h: 900 }]) {
      const pos = placeConfig(nodes, "star", canvas);
      expect(pos.project).toEqual({ x: 0, y: 0 });
      const all = Object.values(pos);
      for (const side of [all.some((p) => p.x < -100), all.some((p) => p.x > 100), all.some((p) => p.y < -60), all.some((p) => p.y > 60)]) expect(side).toBe(true);
    }
  });
  it("is what a person sees who never chose, and never replaces what they did", () => {
    expect(cfgArrangement(null)).toEqual({ mode: "star", save: false, pos: {} });
    expect(cfgArrangement({ mode: "td", save: false, pos: {} }).mode).toBe("star"); // the old default, stored
    expect(cfgArrangement({ mode: "td", save: false, pos: {}, v: 2 }).mode).toBe("td");
    expect(cfgArrangement({ mode: "td", save: true, pos: { git: { x: 1, y: 2 } } })).toEqual({ mode: "td", save: true, pos: { git: { x: 1, y: 2 } } });
    expect(cfgArrangement({ mode: "lr", save: false }).mode).toBe("lr");
  });
});

describe("who has access", () => {
  it("the owner, an organization's members and shares, the widest permission once", () => {
    const p = peopleOf({ owner: "orgs/acme", shares: [{ grantee: "users/bob", permission: "read" }, { grantee: "users/cy", permission: "admin" }] },
      [{ user: "ann", display_name: "Ann", role: "admin" }, { user: "bob", display_name: "Bob", role: "member" }, { user: "cy", role: "member" }], { "orgs/acme": "Acme", "users/cy": "Cy" });
    expect(p.map((x) => `${x.name}:${x.permission}:${x.via}`)).toEqual(["Acme:admin:owner", "Ann:admin:org", "Bob:write:org", "Cy:admin:shared"]);
  });
  it("only external agents with a live token for this project", () => {
    const t = (user: string, projects: string[] | null, revoked = false) => ({ user, revoked, scope: { projects } });
    const a = ["a", "b", "c", "d"].map((key) => ({ key }));
    expect(agentsHere(a, [t("a", null), t("b", ["x"]), t("c", ["p"]), t("d", ["p"], true)], "p").map((x) => x.key)).toEqual(["a", "c"]);
  });
  it("says where a value comes from", () => {
    expect(sourceText("org:acme", { acme: "Acme" })).toBe("default of Acme");
    expect(sourceText(undefined)).toBe("Kodehub's default");
  });
});

it("reads a release label as typed", () => {
  expect(parseLabel(" 1.2.3-beta.1+win64 ")).toEqual({ major: 1, minor: 2, patch: 3, prerelease: "beta.1", build_metadata: "win64" });
  expect(parseLabel("2.0.0")).toEqual({ major: 2, minor: 0, patch: 0 });
  for (const bad of ["1.2", "1.2.3-", "1.2.3-beta 1", "one"]) expect(parseLabel(bad)).toBeNull();
});
