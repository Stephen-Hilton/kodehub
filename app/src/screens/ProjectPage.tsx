// A document shown as its own page (build spec C6.1, C6.7): a node's document opened from its
// accordion with "open as page", or from a link. The project's own overview, which used to be
// here, is the project node's lightbox on the Design graph (UI improvements 6.2, 6.3).
import { useCallback, useEffect, useState } from "react";
import { DocBody, type OpenPage } from "../components/DocView";
import { docHash, parseDocHash } from "../lib/docs";
import { DESIGN_LABEL } from "../lib/labels";

export function ProjectPage({ onDesign }: { onDesign: () => void }) {
  const [page, setPage] = useState(() => parseDocHash(window.location.hash));
  useEffect(() => {
    const onHash = () => setPage(parseDocHash(window.location.hash));
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);
  const openPage: OpenPage = useCallback((node, release) => { window.location.hash = docHash(node, release); }, []);
  const back = () => { window.history.pushState(null, "", window.location.pathname + window.location.search); setPage(null); onDesign(); };
  useEffect(() => { if (!page) onDesign(); }, [page, onDesign]);
  if (!page) return null;
  return (
    <div className="screen project-page" data-testid="doc-screen">
      <div className="page-col">
        <div className="page-actions">
          <button className="link-btn" onClick={back} data-testid="page-back">← {DESIGN_LABEL} graph</button>
        </div>
        <article className="page-doc" data-testid="doc-page" key={`${page.node}@${page.release ?? ""}`}>
          <DocBody node={page.node} release={page.release} onOpenPage={openPage} heading />
        </article>
      </div>
    </div>
  );
}
