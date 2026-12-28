// The project's lightbox (UI improvements 6.2, 6.3, 6.4): what the old project page held,
// opened from the project node at the top of the Design graph or from the project icon in the
// project's header. Philosophy first, then the project's document, its releases, and where
// each kind of project setting lives.
import { useCallback, useEffect, useState } from "react";
import { DocAccordion, DocBody, type OpenPage } from "./DocView";
import { api, type DocView, type Json, type Release } from "../lib/api";
import { CONFIGURATION_LABEL, DESIGN_LABEL } from "../lib/labels";
import { LbTitle, Modal, Pill } from "./ui";
import { TestScheduleSection } from "./TestSchedule";

export function ProjectLightbox({ project, name, mission, onClose, onConfiguration, onOpenPage }: {
  project: string; name?: string; mission: Json; onClose: () => void;
  /** Open the Configuration graph, at a node when one is named. */
  onConfiguration: (node?: string) => void;
  onOpenPage: (node: string, release?: string | null) => void;
}) {
  const [doc, setDoc] = useState<DocView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [releases, setReleases] = useState<Release[] | null>(null);
  useEffect(() => {
    let dead = false;
    api.projectDocument(project).then((d) => { if (!dead) setDoc(d); }).catch((e) => { if (!dead) setError((e as Error).message); });
    api.releases().then((r) => { if (!dead) setReleases(r); }).catch(() => { if (!dead) setReleases([]); });
    return () => { dead = true; };
  }, [project]);
  const openPage: OpenPage = useCallback((node, release) => { onClose(); onOpenPage(node, release); }, [onClose, onOpenPage]);
  const current = releases?.find((r) => r.current);
  const settings: { id: string; title: string; what: string }[] = [
    { id: "project", title: "Project settings", what: "Blind review, negotiation rounds, the agent backend, pausing all work." },
    { id: "users", title: "Users", what: "Who can see and change the project, and what each may do." },
    { id: "environments", title: "Environments", what: "Where releases run, in which order, and which need a person's sign-off." },
    { id: "git", title: "Git sync", what: "Whether and how often the project is written to a Git repository." },
  ];
  return (
    <Modal onClose={onClose} testid="project-lightbox" width={880}
      title={<LbTitle icon="project" type="Project" name={name ?? project}
        pills={<>{current && <Pill tone="accent" tip={`The release the ${DESIGN_LABEL} graph shows when no other is chosen.`}>current {current.label}</Pill>}</>}
        sub={`Everything about the project as a whole. Its parts are the contexts below it on the ${DESIGN_LABEL} graph; click one to see it.`} />}>
      <section className="lb-section" data-testid="project-philosophy">
        <h3>Philosophy</h3>
        <p className="lb-explain">The project's vision and goals. Agents use it to decide when requirements conflict or leave gaps.</p>
        <p className="philosophy-quote">{mission?.statement ?? <span className="faint">No philosophy written yet.</span>}</p>
      </section>
      <section className="lb-section">
        <h3>About the project</h3>
        <p className="lb-explain">The project's own document (its README). Below it, the documents of its contexts, containers and components, one level at a time.</p>
        <article className="page-doc" data-testid="project-doc">
          {error && <div className="field-error" data-testid="project-doc-error">{error}</div>}
          {!doc && !error && <div className="faint">Loading…</div>}
          {doc && <DocBody node={doc.node} initial={doc} onOpenPage={openPage} lazyChildren onChanged={setDoc} />}
        </article>
      </section>
      <section className="lb-section" data-testid="page-releases">
        <h3>Releases</h3>
        <p className="lb-explain">Snapshots of the whole project, newest first. A release is frozen once it is deployed beyond the lowest environment.</p>
        {releases === null && <div className="faint">Loading…</div>}
        {releases?.length === 0 && <div className="faint">No releases yet.</div>}
        {releases?.map((r) => (
          <DocAccordion key={r._id} item={{ node: r._id, title: r.name ? `${r.label} · ${r.name}` : r.label }} onOpenPage={openPage}
            badge={<>
              <span className={`badge ${r.state === "frozen" ? "pass" : "at_risk"}`} data-testid={`page-release-state-${r.label}`}>{r.state === "frozen" ? "frozen" : "open · not final"}</span>
              {r.current && <span className="badge ghost">current</span>}
            </>} />
        ))}
      </section>
      <section className="lb-section" data-testid="project-test-schedule">
        <TestScheduleSection node="project" />
      </section>
      <section className="lb-section" data-testid="project-settings-links">
        <h3>Settings</h3>
        <p className="lb-explain">How the project is built and run. Each lives on a node of the {CONFIGURATION_LABEL} graph.</p>
        <div className="lb-links">
          {settings.map((x) => (
            <button key={x.id} className="lb-link" onClick={() => { onClose(); onConfiguration(x.id); }} data-testid={`project-goto-${x.id}`}>
              <b>{x.title}</b><span className="faint">{x.what}</span>
            </button>
          ))}
        </div>
        <button className="btn sm" onClick={() => { onClose(); onConfiguration(); }} data-testid="page-open-configuration">Open the {CONFIGURATION_LABEL} graph</button>
      </section>
    </Modal>
  );
}

