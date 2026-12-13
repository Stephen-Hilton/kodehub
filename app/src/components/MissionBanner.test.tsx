import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { bannerTexts, MissionBanner } from "./MissionBanner";
import type { Requirement } from "../lib/api";

const reqs = [{ status: "pass" }, { status: "fail" }, { status: "pass" }] as unknown as Requirement[];
const full = { mission: { statement: "Orders are never lost." }, requirements: reqs, openProposals: 2, testsTotal: 385 };

describe("the banner while the project loads (UAT S12)", () => {
  it("shows nothing as fact before it has arrived", () => {
    const t = bannerTexts({ mission: null, requirements: [], openProposals: 0, testsTotal: 0, loaded: {} });
    expect(t).toEqual({ mission: "Loading the project…", passing: "…", tests: "…", proposals: "…" });
  });

  it("each figure appears when its own read has arrived", () => {
    expect(bannerTexts({ ...full, loaded: { map: true } })).toEqual({ mission: "Orders are never lost.", passing: "…", tests: "385", proposals: "…" });
    expect(bannerTexts({ ...full, loaded: { requirements: true, proposals: true } })).toEqual({ mission: "Loading the project…", passing: "2/3", tests: "…", proposals: "2" });
  });

  it("a project without a philosophy says so only once the map has arrived", () => {
    const bare = { mission: null, requirements: [], openProposals: 0, testsTotal: 0 };
    expect(bannerTexts({ ...bare, loaded: {} }).mission).toBe("Loading the project…");
    expect(bannerTexts({ ...bare, loaded: { map: true, requirements: true, proposals: true } }))
      .toEqual({ mission: "No philosophy document yet", passing: "0/0", tests: "0", proposals: "0" });
  });

  it("the header is marked busy until all three have arrived", () => {
    const { rerender } = render(<MissionBanner {...full} connected loaded={{ map: true }} />);
    const banner = screen.getByTestId("mission-banner");
    expect(banner.getAttribute("data-loaded")).toBe("false");
    expect(banner.getAttribute("aria-busy")).toBe("true");
    expect(banner.textContent).not.toContain("0 open proposals");
    rerender(<MissionBanner {...full} connected loaded={{ map: true, requirements: true, proposals: true }} />);
    expect(banner.getAttribute("data-loaded")).toBe("true");
    expect(screen.getByTestId("kpi-passing").textContent).toBe("2/3");
    expect(screen.getByTestId("kpi-tests").textContent).toBe("385");
    expect(screen.getByTestId("kpi-proposals").textContent).toBe("2");
  });
});
