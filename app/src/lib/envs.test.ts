import { describe, expect, it } from "vitest";
import { addEnv, envKey, envsOf, inherited, insideOf, isEntry, moveEnv, nameError, removeEnv, treeOf } from "./envs";

const line = envsOf([{ name: "a" }, { name: "b" }, { name: "c", requires_human_approval: true, max_releases: null }]);
const froms = (l: ReturnType<typeof envsOf>) => l.map((e) => `${e.name}<${e.from.map((p) => `${p.from}:${p.checks}`).join("+")}`);

describe("environments and groups", () => {
  it("reads an older list as one line, as the server does", () => {
    expect(froms(line)).toEqual(["a<", "b<a:build", "c<b:smoke"]);
    expect(envsOf(line)).toEqual(line);
  });
  it("keeps a line a line when one is added, moved or taken out", () => {
    expect(froms(addEnv(line, "d", false))[3]).toBe("d<c:tests");
    expect(froms(moveEnv(line, "c", -1))).toEqual(["a<", "c<a:smoke", "b<c:build"]);
    expect(froms(moveEnv(line, "a", 1))).toEqual(["b<", "a<b:tests", "c<a:smoke"]);
    expect(froms(removeEnv(line, "b"))).toEqual(["a<", "c<a:smoke"]);
    expect(froms(removeEnv(line, "a"))).toEqual(["b<", "c<b:smoke"]);
  });
  it("nests groups; what is in one stands side by side and shares its rules", () => {
    let l = addEnv(line, "Live", true);
    l = addEnv(addEnv(addEnv(l, "P1", true, "Live"), "x", false, "P1"), "y", false, "P1");
    l[3].scripts = { deploy: "go" };
    expect(l[5].from).toEqual([]);
    expect(insideOf(l, "Live").map((e) => e.name)).toEqual(["P1", "x", "y"]);
    expect(isEntry(l, l[5])).toBe(false);
    expect(inherited(l, l[5], (e) => e.scripts?.deploy)).toEqual({ value: "go", by: "Live" });
    l[3].required = ["x"];
    expect(removeEnv(l, "x")[3].required).toBeUndefined();
    expect(treeOf(removeEnv(l, "Live"))).toHaveLength(3);
  });
  it("any name will do, once", () => {
    expect(envKey("My Laptop Directory")).toBe("my-laptop-directory");
    expect(nameError(line, "My Laptop Directory")).toBeNull();
    expect(nameError(line, "A")).toBeTruthy();
    expect(nameError(line, "a/b")).toBeTruthy();
  });
});
