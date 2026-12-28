import { expect, it } from "vitest";
import { applyPrompt, promptError } from "./prompt";

it("applies each kind of change as the server does", () => {
  expect(applyPrompt("base", null).text).toBe("base");
  expect(applyPrompt("base", { mode: "wrap", prefix: " a ", suffix: "" }).text).toBe("a\n\nbase");
  expect(applyPrompt("x x y", { mode: "adjust", edits: [{ find: "x", replace: "$&" }, { find: "q", replace: "z" }] })).toEqual({ text: "$& $& y", found: [2, 0] });
  expect(applyPrompt("base", { mode: "replace", text: "new" }).text).toBe("new");
});
it("says what is missing", () => {
  expect(promptError({ mode: "wrap", prefix: " " })).toBeTruthy();
  expect(promptError({ mode: "adjust", edits: [{ find: "", replace: "x" }] })).toBeTruthy();
  expect(promptError({ mode: "adjust", edits: [{ find: "a", replace: "" }] })).toBeNull();
  expect(promptError(null)).toBeNull();
});
