import { describe, expect, it } from "vitest";
import { boxesOf, contextsOf, mergePart, movePart, patchBox, patchPart, problems } from "./repo";

const l = boxesOf({
  name: "Demo", description: "", files: [],
  containers: [
    { name: "ui", description: "", context: "Demo", components: [{ name: "page", description: "", files: ["a"] }, { name: "style", description: "Looks.", files: ["b"] }] },
    { name: "core", description: "", context: "Demo", components: [{ name: "disk", description: "", files: ["c"] }] },
  ],
});
const show = (x: typeof l) => x.map((b) => `${b.name}: ${b.components.map((k) => `${k.name}[${k.files}]`).join(" ")}`);

describe("the layout of a repository", () => {
  it("moves and joins components; an emptied container goes; no file is lost", () => {
    expect(show(movePart(l, "c0-0", "c1"))).toEqual(["ui: style[b]", "core: disk[c] page[a]"]);
    expect(show(movePart(l, "c1-0", null))).toEqual(["ui: page[a] style[b]", "disk container: disk[c]"]);
    const joined = mergePart(l, "c1-0", "c0-0");
    expect(show(joined)).toEqual(["ui: page[a,c] style[b]"]);
    expect(mergePart(l, "c0-1", "c0-0")[0].components[0].description).toBe("Looks.");
  });
  it("names are told apart as the graph tells them apart", () => {
    expect(problems(l)).toEqual({});
    expect(Object.keys(problems(patchPart(l, "c1-0", { name: "Page!" })))).toEqual(["c1-0"]);
    expect(Object.keys(problems(patchBox(l, "c1", { name: " " })))).toEqual(["c1"]);
    expect(Object.keys(problems(patchBox(l, "c1", { context: "" })))).toEqual(["c1"]);
    expect(contextsOf(patchBox(l, "c1", { context: "demo" }))).toHaveLength(1);
  });
});
