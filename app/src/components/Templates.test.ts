import { describe, expect, it } from "vitest";
import { duplicates, linkProblems, type Pick, type Template } from "./Templates";

const t = (key: string, title: string, code: [string, string][]): Template => ({
  _key: key, title, owner: "users/u", level: "component", project: "p", root: "r", allow_link: true, allow_clone: true, edges: [],
  versions: [{ label: "0.1.0", release: "releases/p.r1", at: "" }],
  items: code.map(([label, hash]) => ({ id: `code/${label}`, level: "code", label, parent: null, hash })),
});

describe("template duplicates (D-184)", () => {
  const container = t("c", "Encryption", [["seal", "h1"], ["open", "h2"], ["rotate", "h3"]]);
  const seal = t("s", "Seal", [["seal", "h1"]]);
  it("flags a template already inside another one chosen", () => {
    const picks: Pick[] = [{ template: container, mode: "clone", pin: "current" }, { template: seal, mode: "link", pin: "current" }];
    expect(duplicates(picks, new Set()).join(" ")).toContain('"Seal" is already inside "Encryption"');
  });
  it("flags code a clone would bring in under a name the project already has", () => {
    const picks: Pick[] = [{ template: seal, mode: "clone", pin: "current" }];
    expect(duplicates(picks, new Set(["seal"]))[0]).toContain("seal_2");
    expect(duplicates([{ ...picks[0], mode: "link" }], new Set(["seal"]))).toEqual([]);
  });
  it("is quiet when nothing overlaps", () => {
    expect(duplicates([{ template: seal, mode: "clone", pin: "current" }, { template: t("x", "X", [["x", "h9"]]), mode: "clone", pin: "current" }], new Set())).toEqual([]);
  });
});

describe("template overlap is told once", () => {
  it("one inside the other: one message", () => {
    const big = t("b", "Big", [["seal", "h1"], ["open", "h2"]]);
    const small = t("s", "Small", [["seal", "h1"]]);
    expect(duplicates([{ template: small, mode: "link", pin: "current" }, { template: big, mode: "link", pin: "current" }], new Set())).toHaveLength(1);
  });
});

describe("linking keeps names (D-185)", () => {
  const a = t("a", "A", [["seal", "h1"]]), b = t("b", "B", [["seal", "h2"]]);
  const pick = (x: Template, mode: "link" | "clone"): Pick => ({ template: x, mode, pin: "current" });
  it("a name taken here, or by another link, stops a link and not a clone", () => {
    expect(linkProblems([pick(a, "link")], new Set(["seal"]))[0]).toContain("already has seal");
    expect(linkProblems([pick(a, "clone")], new Set(["seal"]))).toEqual([]);
    expect(linkProblems([pick(a, "link"), pick(b, "link")], new Set())[0]).toContain('beside "A"');
    expect(linkProblems([pick(a, "link")], new Set())).toEqual([]);
  });
});
