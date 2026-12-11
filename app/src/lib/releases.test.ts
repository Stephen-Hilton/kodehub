import { describe, expect, it } from "vitest";
import { compareReleases, nextLabel, releaseTitle } from "./releases";

const l = (s: string) => {
  const [core, pre] = s.split("-");
  const [major, minor, patch] = core.split(".").map(Number);
  return { major, minor, patch, prerelease: pre ?? null };
};

describe("release labels", () => {
  it("orders by semantic versioning", () => {
    expect(compareReleases(l("1.2.9"), l("1.2.10"))).toBeLessThan(0);
    expect(compareReleases(l("1.2.3-a"), l("1.2.3-b"))).toBeLessThan(0);
    expect(compareReleases(l("1.2.3-beta.1"), l("1.2.3"))).toBeLessThan(0);
    expect(compareReleases(l("1.2.3-beta.2"), l("1.2.3-beta.11"))).toBeLessThan(0);
    expect(compareReleases(l("1.2.3"), l("1.2.3"))).toBe(0);
    const sorted = ["1.2.10", "1.2.3", "1.2.3-beta.1", "1.2.9", "0.9.0"].map(l).sort(compareReleases)
      .map((x) => `${x.major}.${x.minor}.${x.patch}${x.prerelease ? `-${x.prerelease}` : ""}`);
    expect(sorted).toEqual(["0.9.0", "1.2.3-beta.1", "1.2.3", "1.2.9", "1.2.10"]);
  });

  it("previews the next label with the server's fill rules", () => {
    expect(nextLabel([])).toBe("0.1.0");
    expect(nextLabel([l("0.1.0")])).toBe("0.1.1");
    expect(nextLabel([l("1.4.7"), l("1.2.9"), l("0.9.0")])).toBe("1.4.8");
    expect(nextLabel([l("1.4.7")], { minor: 5 })).toBe("1.5.0");
    expect(nextLabel([l("1.4.7")], { major: 2 })).toBe("2.0.0");
    expect(nextLabel([], { major: 3 })).toBe("3.0.0");
    expect(nextLabel([l("1.4.7"), l("1.2.3")], { minor: 2 })).toBe("1.2.4");
    expect(nextLabel([l("1.4.7")], { patch: 30 })).toBe("1.4.30");
    expect(nextLabel([l("1.4.7")], { prerelease: "beta.1", build_metadata: "win" })).toBe("1.4.8-beta.1+win");
  });

  it("shows the label, then the name", () => {
    expect(releaseTitle({ label: "1.2.0" })).toBe("1.2.0");
    expect(releaseTitle({ label: "1.2.0", name: "Winter" })).toBe("1.2.0 · Winter");
  });
});
