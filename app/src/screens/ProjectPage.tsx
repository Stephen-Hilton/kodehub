// The project page (build spec C6.1, C6.2, C6.4, C6.7): the first thing a person sees for a
// project. It is the project document (the README) rendered as a page, with the releases
// newest first and a way down into the code, one level at a time.
//
// Speed is the point of this screen: it asks for one thing, the project document, read by key
// with its HTML already rendered. Nothing about the graphs is requested until that text is on
// the page (`onRendered`), and every child document waits until someone opens it.
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { DocAccordion, DocBody, type OpenPage } from "../components/DocView";
import { api, type DocView, type Release } from "../lib/api";
import { docHash, parseDocHash } from "../lib/docs";
import { CONFIGURATION_LABEL, DESIGN_LABEL } from "../lib/labels";

export function ProjectPage({ project, name, onDesign, onConfiguration, onRendered }: {
  project: string; name?: string; onDesign: () => void; onConfiguration: () => void;
  /** The project document is on the page (or could not be read): other loading may start. */
  onRendered: () => void;
}) {
  const [doc, setDoc] = useState<DocView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [releases, setReleases] = useState<Release[] | null>(null);
  const [page, setPage] = useState(() => parseDocHash(window.location.hash));
  const told = useRef(false);

  // one request, even when a development build runs every effect twice
  const asked = useRef<{ project: string; reply: Promise<DocView> } | null>(null);
  useEffect(() => {
    let dead = false;
    if (asked.current?.project !== project) asked.current = { project, reply: api.projectDocument(project) };
    asked.current.reply.then((d) => { if (!dead) setDoc(d); }).catch((e) => { if (!dead) setError((e as Error).message); });
    return () => { dead = true; };
  }, [project]);
  // after the text is in the DOM: mark the moment, then let everything else load
  useLayoutEffect(() => {
    if ((!doc && !error) || told.current) return;
    told.current = true;
    performance.mark("kodehub:project-page-rendered");
    onRendered();
    api.releases().then(setReleases).catch(() => setReleases([]));
  }, [doc, error, onRendered]);
  useEffect(() => {
    const onHash = () => setPage(parseDocHash(window.location.hash));
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);
  const openPage: OpenPage = useCallback((node, release) => { window.location.hash = docHash(node, release); }, []);
  const home = () => { window.history.pushState(null, "", window.location.pathname + window.location.search); setPage(null); };

  return (
    <div className="screen project-page" data-testid="project-page">
      <div className="page-col">
        <div className="page-actions">
          {page && <button className="link-btn" onClick={home} data-testid="page-back">← {name ?? "Project"} page</button>}
          <span className="spacer" />
          <button className="btn sm" onClick={onDesign} data-testid="page-open-design" title="What the project is made of: contexts, containers, components and code">{DESIGN_LABEL} graph</button>
          <button className="btn sm" onClick={onConfiguration} data-testid="page-open-configuration" title="How the project is built: agents, schedules, releases and environments">{CONFIGURATION_LABEL} graph</button>
        </div>
        {page ? (
          <article className="page-doc" data-testid="doc-page" key={`${page.node}@${page.release ?? ""}`}>
            <DocBody node={page.node} release={page.release} onOpenPage={openPage} heading />
          </article>
        ) : (
          <>
            <article className="page-doc" data-testid="project-doc">
              {error && <div className="field-error" data-testid="project-doc-error">{error}</div>}
              {!doc && !error && <div className="faint">Loading…</div>}
              {doc && <DocBody node={doc.node} initial={doc} onOpenPage={openPage} lazyChildren onChanged={setDoc} />}
            </article>
            <section className="page-releases" data-testid="page-releases">
              <h2>Releases</h2>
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
          </>
        )}
      </div>
    </div>
  );
}
