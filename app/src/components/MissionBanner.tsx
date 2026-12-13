import type { Json, Requirement } from "../lib/api";
import { Logo } from "./icons";

/** What the banner says while a figure has not arrived yet. A count that is not known is
 *  never shown as 0, and a philosophy that is not loaded is never said to be missing. */
export const LOADING = "…";

/** The banner's texts for what has arrived so far (`loaded`: the map carries the philosophy
 *  and the tests; requirements and proposals are slices of their own). */
export function bannerTexts(x: { mission: Json; requirements: Requirement[]; openProposals: number; testsTotal: number;
  loaded: { map?: boolean; requirements?: boolean; proposals?: boolean } }) {
  const passing = x.requirements.filter((r) => r.status === "pass").length;
  return {
    mission: x.loaded.map ? (x.mission?.statement ?? "No philosophy document yet") : "Loading the project…",
    passing: x.loaded.requirements ? `${passing}/${x.requirements.length}` : LOADING,
    tests: x.loaded.map ? String(x.testsTotal) : LOADING,
    proposals: x.loaded.proposals ? String(x.openProposals) : LOADING,
  };
}

export function MissionBanner({ mission, requirements, openProposals, connected, testsTotal, loaded }: {
  mission: Json; requirements: Requirement[]; openProposals: number; connected: boolean; testsTotal: number;
  loaded: { map?: boolean; requirements?: boolean; proposals?: boolean };
}) {
  const text = bannerTexts({ mission, requirements, openProposals, testsTotal, loaded });
  const settled = !!(loaded.map && loaded.requirements && loaded.proposals);
  const failing = requirements.filter((r) => r.status === "fail").length;
  const risk = requirements.filter((r) => r.status === "at_risk" || r.status === "uncovered").length;
  return (
    <header className="banner" data-testid="mission-banner" data-loaded={settled ? "true" : "false"} aria-busy={!settled} data-tauri-drag-region>
      <div className="brand">
        <Logo />
        <div>
          Kodehub
          <small>mission control</small>
        </div>
      </div>
      <div className="mission">
        <span className="mission-tag">Philosophy</span>
        <span className={`mission-text${loaded.map ? "" : " faint"}`} title={mission?.statement} data-testid="mission-text">{text.mission}</span>
      </div>
      <div className="kpis">
        <div className="kpi" title="Requirements whose tests all pass at current closure hashes">
          <span className="dot" style={{ background: "var(--pass)" }} />
          <b data-testid="kpi-passing">{text.passing}</b> passing
        </div>
        {risk > 0 && (
          <div className="kpi"><span className="dot" style={{ background: "var(--risk)" }} /><b>{risk}</b> at risk</div>
        )}
        {failing > 0 && (
          <div className="kpi"><span className="dot" style={{ background: "var(--fail)" }} /><b>{failing}</b> failing</div>
        )}
        <div className="kpi"><b data-testid="kpi-tests">{text.tests}</b> tests</div>
        <div className="kpi"><b data-testid="kpi-proposals">{text.proposals}</b> open proposals</div>
      </div>
      <div className="live" title={connected ? "Live updates connected" : "Reconnecting…"}>
        <span className="dot pulse" style={{ background: connected ? "var(--pass)" : "var(--fail)" }} />
        {connected ? "Live" : "Offline"}
      </div>
    </header>
  );
}
