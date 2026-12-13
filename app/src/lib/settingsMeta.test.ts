import { describe, expect, it } from "vitest";
import { cadenceRows, cadenceValue, capError, gitRemoteProblem, hubRoleOf, hubRunsAgent, numberError, withCap, withCompute, withHubRole, COMPUTE_LEVELS, HUB_AGENT_ROLES, NOT_SHOWN, PROJECT_SETTINGS, SHOWN_ON_OTHER_NODES } from "./settingsMeta";

describe("setting explanations (build spec C1.3 to C1.5, C1.7)", () => {
  it("every row says what it does and what its default is", () => {
    for (const d of PROJECT_SETTINGS) {
      const text = d.help.join(" ");
      expect(text, d.key).toMatch(/Default: /);
      expect(text.length, d.key).toBeGreaterThan(120);
      expect(d.label.length, d.key).toBeGreaterThan(8);
    }
  });

  it("no key is listed twice, and the engagement selector is gone", () => {
    const keys = [...PROJECT_SETTINGS.map((d) => d.key), ...Object.keys(SHOWN_ON_OTHER_NODES), ...Object.keys(NOT_SHOWN)];
    expect(new Set(keys).size).toBe(keys.length);
    expect(keys).not.toContain("human_engagement");
  });

  it("uses the reviewed wording", () => {
    const by = (k: string) => PROJECT_SETTINGS.find((d) => d.key === k)!;
    expect(by("retry_limit").label).toBe("Rework cycles before escalating to an architect agent");
    const recorded = by("agent_backend").help.join(" ");
    expect(recorded).toMatch(/Recorded calls no model at all/);
    expect(recorded).toMatch(/replay answers saved in a recording/);
    expect(by("agent_backend").options!.map((o) => o.value)).toEqual(["claude_code", "api", "recorded"]);
    const kickoff = by("kickoff").help.join(" ");
    expect(kickoff).toMatch(/Default: off/);
    expect(kickoff).toMatch(/architect agent.*planning agent per context.*test writers.*coders/);
    expect(by("blind_review").help.join(" ")).toMatch(/without seeing the coder's reasoning/);
  });
});

describe("row editors keep the stored shapes (build spec C1.6)", () => {
  it("agent caps: add, change and remove one type, leaving the others", () => {
    const stored = { coding: 3, review: 2 };
    expect(withCap(stored, "custom:policy", 2)).toEqual({ coding: 3, review: 2, "custom:policy": 2 });
    expect(withCap(stored, "coding", 5)).toEqual({ coding: 5, review: 2 });
    expect(withCap(stored, "review", null)).toEqual({ coding: 3 });
    expect(stored).toEqual({ coding: 3, review: 2 });
  });

  it("agent caps are whole numbers, 0 or more", () => {
    expect(capError("4")).toBeNull();
    expect(capError("0")).toBeNull();
    expect(capError("")).toBe("enter a number");
    expect(capError("-1")).not.toBeNull();
    expect(capError("1.5")).not.toBeNull();
    expect(capError("many")).not.toBeNull();
  });

  it("test cadence: rows and the stored object convert both ways", () => {
    const stored = { code: "on_landing", component_hours: 2, container_hours: 4, context_hours: 12, project_hours: 24 };
    const rows = cadenceRows(stored);
    expect(rows.map((r) => r.level)).toEqual(["code", "component", "container", "context", "project"]);
    expect(rows[4]).toEqual({ level: "project", every: "1", unit: "days" });
    expect(cadenceValue(rows).value).toEqual(stored);
    // minutes and days are stored as hours
    expect(cadenceValue([{ level: "component", every: "30", unit: "minutes" }, { level: "context", every: "2", unit: "days" }]).value)
      .toEqual({ component_hours: 0.5, context_hours: 48 });
    // removing a row removes its key and nothing else
    expect(cadenceValue(rows.filter((r) => r.level !== "container")).value)
      .toEqual({ code: "on_landing", component_hours: 2, context_hours: 12, project_hours: 24 });
  });

  it("test cadence: a level between code and the project can be off", () => {
    const stored = { code: "on_landing", component_hours: "off", container_hours: "off", context_hours: 12, project_hours: 24 };
    const rows = cadenceRows(stored);
    expect(rows[1]).toEqual({ level: "component", every: "", unit: "hours", off: true });
    expect(rows[3]).toEqual({ level: "context", every: "12", unit: "hours" });
    expect(cadenceValue(rows).value).toEqual(stored);
    // off is not an interval of zero, and the project run is never off
    expect(cadenceValue([{ level: "project", every: "", unit: "hours", off: true }]).error).toMatch(/above 0/);
    expect(cadenceValue([{ level: "code", every: "", unit: "hours", off: true }]).error).toMatch(/above 0/);
    // turned on again, the row needs an interval
    expect(cadenceValue([{ ...rows[1], off: false }]).error).toMatch(/above 0/);
    expect(cadenceValue([{ ...rows[1], off: false, every: "2" }]).value).toEqual({ component_hours: 2 });
  });

  it("test cadence: bad rows are refused", () => {
    expect(cadenceValue([{ level: "component", every: "0", unit: "hours" }]).error).toMatch(/above 0/);
    expect(cadenceValue([{ level: "component", every: "", unit: "hours" }]).error).toMatch(/above 0/);
    expect(cadenceValue([{ level: "project", every: "2", unit: "days" }]).error).toMatch(/at least daily/);
  });

  it("number settings are validated before they are sent", () => {
    expect(numberError({}, "")).toBeNull();
    expect(numberError({}, "3")).toBeNull();
    expect(numberError({}, "-1")).not.toBeNull();
    expect(numberError({ max: 1 }, "1.5")).toBe("at most 1");
    expect(numberError({ max: 1 }, "0.6")).toBeNull();
    expect(numberError({ integer: true }, "2.5")).toBe("a whole number");
  });

  it("a Git repository address never carries a credential", () => {
    for (const ok of ["", "https://github.com/you/repo.git", "http://example.invalid:8080/a/b.git", "ssh://git@github.com/you/repo.git",
      "git@github.com:you/repo.git", "file:///tmp/x@y/repo", "/srv/git/repo.git", "https://example.invalid/a/b@c.git"]) {
      expect(gitRemoteProblem(ok), ok).toBeNull();
    }
    for (const bad of ["https://someone:hunter2@example.invalid/a/b.git", "https://ghp_FAKEFAKEFAKEFAKE1234@github.com/a/b.git",
      "https://x-access-token:ghp_FAKE@github.com/a/b.git", "HTTPS://token@github.com/a/b.git", "http://token@example.invalid/a/b.git",
      "https://token@github.com", "https://@github.com/a/b.git", "git://token@example.invalid/a/b.git",
      "ssh://git:secret@github.com/you/repo.git", "https://a@b@github.com/a/b.git", "https://example.invalid/a b.git", "--upload-pack=x"]) {
      expect(gitRemoteProblem(bad), bad).not.toBeNull();
    }
  });
});

describe("compute levels of an agent type (build spec F-3)", () => {
  it("sets and removes one type's level and keeps the others", () => {
    const all = withCompute({ review: "small" }, "coding", "large");
    expect(all).toEqual({ review: "small", coding: "large" });
    expect(withCompute(all, "review", null)).toEqual({ coding: "large" });
    expect(withCompute({ coding: { cpu: "3", memory: "6Gi" } }, "coding", "medium")).toEqual({ coding: "medium" });
    expect(COMPUTE_LEVELS.map((l) => l.value)).toEqual(["small", "medium", "large", "xlarge"]);
    expect(SHOWN_ON_OTHER_NODES.agent_compute).toContain("agent type");
  });
});

describe("who does an agent role's work (hub_runs.agent_roles)", () => {
  it("by default this installation's agents take every role", () => {
    for (const v of [undefined, null, {}, { agent_roles: null }, { testing: true, build_release: true, agent_roles: null }]) {
      for (const r of HUB_AGENT_ROLES) expect(hubRunsAgent(v, r), `${JSON.stringify(v)} ${r}`).toBe(true);
    }
    expect(hubRunsAgent({ agent_roles: [] }, "coding")).toBe(false);
    expect(hubRunsAgent({ agent_roles: ["review"] }, "review")).toBe(true);
  });
  it("custom types and the import agent go with planning; other types are not handed over", () => {
    expect(hubRoleOf("custom:policy")).toBe("planning");
    expect(hubRoleOf("import")).toBe("planning");
    expect(hubRoleOf("coding")).toBe("coding");
    expect(hubRoleOf("sysadmin")).toBeNull();
    expect(hubRunsAgent({ agent_roles: ["coding"] }, "custom:policy")).toBe(false);
    expect(hubRunsAgent({ agent_roles: [] }, "sysadmin")).toBe(true);
  });
  it("handing a role over and taking it back keeps the rest of the setting", () => {
    const mine = withHubRole({ testing: false, build_release: true, agent_roles: null }, "coding", false);
    expect(mine).toEqual({ testing: false, build_release: true, agent_roles: HUB_AGENT_ROLES.filter((r) => r !== "coding") });
    expect(hubRunsAgent(mine, "coding")).toBe(false);
    expect(hubRunsAgent(mine, "review")).toBe(true);
    const both = withHubRole(mine, "test_author", false);
    expect(both.agent_roles).toEqual(HUB_AGENT_ROLES.filter((r) => r !== "coding" && r !== "test_author"));
    // back again: all eight is stored as null, the default
    expect(withHubRole(withHubRole(both, "coding", true), "test_author", true)).toEqual({ testing: false, build_release: true, agent_roles: null });
    expect(withHubRole(undefined, "custom:policy", false).agent_roles).toEqual(HUB_AGENT_ROLES.filter((r) => r !== "planning"));
    expect(withHubRole({ agent_roles: [] }, "sysadmin", true)).toEqual({ agent_roles: [] });
  });
});

describe("many schedules", () => {
  it("are grouped by level, the project first and other actions last", async () => {
    const { scheduleGroups, scheduleLevel, MANY_SCHEDULES } = await import("./settingsMeta");
    const schedules = [
      ...Array.from({ length: 20 }, (_, i) => ({ _key: `c${i}`, action: "test_run", level: "component", enabled: i % 2 === 0 })),
      { _key: "b", action: "backup", level: "backup", enabled: true },
      { _key: "p", action: "test_run", level: "project", enabled: true },
      { _key: "k", level: "container", enabled: true },
    ];
    expect(schedules.length).toBeGreaterThan(MANY_SCHEDULES);
    expect(scheduleLevel({ action: "backup", level: "backup" })).toBe("backup");
    expect(scheduleLevel({ level: "container" })).toBe("container");
    const groups = scheduleGroups(schedules);
    expect(groups.map(([level, g]) => [level, g.length])).toEqual([["project", 1], ["container", 1], ["component", 20], ["backup", 1]]);
  });
});
