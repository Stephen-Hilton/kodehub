import type { Json, Requirement } from "../lib/api";
import { Hint } from "./ui";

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

/** The open project's philosophy and figures (UI improvements 2.2, 2.4): in the project's own
 *  header, never in the application's, and only while a project is open. */
export function MissionBanner({ mission, requirements, openProposals, testsTotal, loaded }: {
  mission: Json; requirements: Requirement[]; openProposals: number; connected?: boolean; testsTotal: number;
  loaded: { map?: boolean; requirements?: boolean; proposals?: boolean };
}) {
  const text = bannerTexts({ mission, requirements, openProposals, testsTotal, loaded });
  const settled = !!(loaded.map && loaded.requirements && loaded.proposals);
  const failing = requirements.filter((r) => r.status === "fail").length;
  const risk = requirements.filter((r) => r.status === "at_risk" || r.status === "uncovered").length;
  return (
    <div className="project-status" data-testid="mission-banner" data-loaded={settled ? "true" : "false"} aria-busy={!settled}>
      <div className="mission">
        <Hint tip={<><span className="help-p"><b>Philosophy</b>: the project's vision and goals. Agents use it to break ties when requirements conflict or leave gaps.</span><span className="help-p">{mission?.statement}</span></>} wide>
          <span className="mission-tag">Philosophy</span>
        </Hint>
        <span className={`mission-text${loaded.map ? "" : " faint"}`} data-testid="mission-text">{text.mission}</span>
      </div>
      <div className="kpis">
        <Hint tip="Requirements whose tests all pass at the current code. A requirement passes only when every test that verifies it passes.">
          <div className="kpi"><span className="dot" style={{ background: "var(--pass)" }} /><b data-testid="kpi-passing">{text.passing}</b> passing</div>
        </Hint>
        {risk > 0 && (
          <Hint tip={AT_RISK_TIP}><div className="kpi"><span className="dot" style={{ background: "var(--risk)" }} /><b>{risk}</b> at risk</div></Hint>
        )}
        {failing > 0 && (
          <Hint tip="Requirements with at least one failing test."><div className="kpi"><span className="dot" style={{ background: "var(--fail)" }} /><b>{failing}</b> failing</div></Hint>
        )}
        <Hint tip="Tests in this project, of every kind."><div className="kpi"><b data-testid="kpi-tests">{text.tests}</b> tests</div></Hint>
        <Hint tip="Changes agents have proposed that are not yet accepted or rejected. Each is accepted all or nothing."><div className="kpi"><b data-testid="kpi-proposals">{text.proposals}</b> open proposals</div></Hint>
      </div>
    </div>
  );
}

/** What "at risk" means, the one explanation used wherever the term appears (9.5). */
export const AT_RISK_TIP = "At risk: not yet proven. A requirement or node is at risk when its tests have not all run and passed at the current code: a test is missing, has not run since the code changed, or is not built yet. Nothing is known to be broken.";
