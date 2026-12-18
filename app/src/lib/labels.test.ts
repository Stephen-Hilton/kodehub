import { describe, expect, it } from "vitest";
import { agentTypeNameError, CONFIGURATION_LABEL, DESIGN_LABEL } from "./labels";

// every source file of the app as text, keyed by its path from this folder (tests left out)
const raw = import.meta.glob("../**/*.{ts,tsx}", { query: "?raw", eager: true, import: "default" }) as Record<string, string>;
const sources = Object.fromEntries(Object.entries(raw).filter(([f]) => !/\.test\.tsx?$/.test(f)).map(([f, text]) => [f,
  // without comments: what remains is code, strings and the text shown to people
  text.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:"'`])\/\/.*$/gm, "$1")]));

describe("the names of the two graphs (build spec C2.1, C2.6)", () => {
  it("are Design and Configuration", () => {
    expect(DESIGN_LABEL).toBe("Design");
    expect(CONFIGURATION_LABEL).toBe("Configuration");
  });

  it("are typed in one place only: everything else reads the constants", () => {
    const all = Object.keys(sources);
    expect(all.length).toBeGreaterThan(20);
    for (const label of [DESIGN_LABEL, CONFIGURATION_LABEL]) {
      // the bare word (identifiers such as DesignMenu or ConfigurationScreen are not it)
      const word = new RegExp(`(?<![A-Za-z0-9_$])${label}(?![A-Za-z0-9_$])`);
      const typed = all.filter((f) => word.test(sources[f]));
      expect(typed, `"${label}" is typed outside lib/labels.ts`).toEqual(["./labels.ts"]);
    }
  });

  it("name the tabs through the constants", () => {
    const app = sources["../App.tsx"];
    expect(app).toMatch(/\{ id: "map", label: DESIGN_LABEL \}/);
    expect(app).toMatch(/\{ id: "configuration", label: CONFIGURATION_LABEL \}/);
    // the tabs folded into the two graphs are gone (C2.3, C2.4)
    const tabs = app.slice(app.indexOf("const TABS"), app.indexOf("];", app.indexOf("const TABS")));
    expect([...tabs.matchAll(/id: "(\w+)"/g)].map((m) => m[1])).toEqual(["map", "requirements", "work", "releases", "configuration"]); // Releases: UI review 15.1
  });
});

describe("a new agent type's name (C1.6, C2.1)", () => {
  it("takes letters, digits, - and _", () => {
    for (const ok of ["policy", "perf-tuner", "perf_tuner", "QA2", "a"]) expect(agentTypeNameError(ok), ok).toBeNull();
    expect(agentTypeNameError("   ")).toBeNull(); // nothing typed yet: no error, the button stays off
  });
  it("refuses what cannot be part of a node key, with a reason", () => {
    for (const bad of ["perf tuner", "a/b", "über", "-x", "_x", "a:b", "a.b", "x!"]) expect(agentTypeNameError(bad), bad).toMatch(/letters, digits/);
    expect(agentTypeNameError("x".repeat(41))).toMatch(/at most 40/);
  });
  it("refuses a name that is taken", () => {
    expect(agentTypeNameError("policy", ["coding", "custom:policy"])).toMatch(/already an agent type named policy/);
    expect(agentTypeNameError("Coding", ["coding"])).toMatch(/already/);
    expect(agentTypeNameError("policy2", ["custom:policy"])).toBeNull();
  });
});
