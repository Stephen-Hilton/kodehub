// "What is Kodehub?" (D-189): how Kodehub works and why, as slides at three levels of detail.
import { useEffect, useState } from "react";
import { DETAILS, GLOSSARY, KEPT, LANES, SLIDES, TOUR, WHY, type Detail, type Slide } from "../lib/story";
import { StoryPicture } from "../components/StoryPictures";

const KEY = "kodehub.story";

export function StoryScreen() {
  const [at, setAt] = useState(0);
  const [detail, setDetail] = useState<Detail>(() => (Number(localStorage.getItem(KEY)) as Detail) || 1);
  const [words, setWords] = useState(false);
  const [find, setFind] = useState("");
  const go = (i: number) => setAt(Math.max(0, Math.min(SLIDES.length - 1, i)));
  useEffect(() => { localStorage.setItem(KEY, String(detail)); }, [detail]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement).closest?.("input, select, textarea, [role=menu]") || e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.key === "ArrowRight") setAt((i) => Math.min(SLIDES.length - 1, i + 1));
      else if (e.key === "ArrowLeft") setAt((i) => Math.max(0, i - 1));
      else if (e.key === "ArrowUp" || e.key === "ArrowDown") { e.preventDefault(); setDetail((d) => Math.max(1, Math.min(3, d + (e.key === "ArrowDown" ? 1 : -1))) as Detail); }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, []);
  const s = SLIDES[at];
  const q = find.trim().toLowerCase();
  const terms = GLOSSARY.filter((g) => !q || `${g.term} ${g.means}`.toLowerCase().includes(q));
  return (
    <div className="screen story" data-testid="story-screen">
      <div className="story-bar">
        <span className="faint">Detail</span>
        <div className="seg" role="group" aria-label="Level of detail">
          {DETAILS.map((d) => <button key={d.level} className={detail === d.level && !words ? "on" : ""} aria-pressed={detail === d.level} onClick={() => { setDetail(d.level); setWords(false); }} data-testid={`story-detail-${d.level}`}>{d.label}</button>)}
        </div>
        <span className="spacer" />
        <span className="faint">← → slides · ↑ ↓ detail</span>
        <button className={`btn sm ${words ? "primary" : ""}`} onClick={() => setWords(!words)} data-testid="story-glossary-toggle">{words ? "Back to the story" : "Glossary"}</button>
      </div>
      {words ? (
        <section className="story-slide" data-testid="story-glossary">
          <h2>Glossary</h2>
          <input className="input" style={{ maxWidth: 320 }} placeholder="Find a word" value={find} onChange={(e) => setFind(e.target.value)} name="kh-glossary" autoComplete="off" data-testid="story-find" />
          <dl className="story-words">{terms.map((g) => <div key={g.term}><dt>{g.term}</dt><dd>{g.means}</dd></div>)}</dl>
          {!terms.length && <p className="faint">No word matches.</p>}
        </section>
      ) : (
        <>
          <section className="story-slide" data-testid={`story-${s.id}`} aria-live="polite">
            <div className="story-kicker">{s.kicker}</div>
            <h2>{s.title}</h2>
            <p className="story-lede">{s.lede}</p>
            <Picture s={s} go={go} />
            {detail >= 2 && s.business.length > 0 && <ul className="story-more business" data-testid="story-business">{s.business.map((b) => <li key={b}>{b}</li>)}</ul>}
            {detail >= 3 && s.technical.length > 0 && <ul className="story-more technical" data-testid="story-technical">{s.technical.map((b) => <li key={b}>{b}</li>)}</ul>}
          </section>
          <nav className="story-nav" aria-label="Slides">
            <button className="btn" disabled={at === 0} onClick={() => go(at - 1)} aria-label="Previous slide" data-testid="story-prev">←</button>
            {SLIDES.map((x, i) => <button key={x.id} className={`story-dot ${i === at ? "on" : ""}`} onClick={() => go(i)} aria-label={x.title} title={x.title} aria-current={i === at} data-testid={`story-go-${x.id}`} />)}
            <button className="btn" disabled={at === SLIDES.length - 1} onClick={() => go(at + 1)} aria-label="Next slide" data-testid="story-next">→</button>
          </nav>
        </>
      )}
    </div>
  );
}

function Picture({ s, go }: { s: Slide; go: (i: number) => void }) {
  switch (s.picture) {
    case "why": return (
      <>
        <table className="story-why" data-testid="story-why-table">
          <thead><tr><th>Made for people</th><th>Why it exists</th><th>With agents</th><th>In Kodehub</th></tr></thead>
          <tbody>{WHY.map((w) => <tr key={w.step}><th scope="row">{w.step}</th><td>{w.because}</td><td>{w.agents}</td><td>{w.here}</td></tr>)}</tbody>
        </table>
        <p><b>What agents need as much as people do, and Kodehub keeps:</b></p>
        <div className="row wrap">{KEPT.map((k) => <span key={k} className="chip">{k}</span>)}</div>
      </>
    );
    case "flow": return (
      <ol className="story-lanes" data-testid="story-lanes">
        <li className="head" aria-hidden><span /><span>People</span><span>Agents</span><span>The hub's rules</span></li>
        {LANES.map((l, i) => <li key={l.step}><span className="n">{i + 1}</span><div className={`lane ${l.who}`}><b>{l.step}</b><span>{l.what}</span></div></li>)}
      </ol>
    );
    case "tour": return <dl className="story-words" data-testid="story-tabs">{TOUR.map((t) => <div key={t.tab}><dt>{t.tab}</dt><dd>{t.what}</dd></div>)}</dl>;
    default: return (
      <>
        <StoryPicture name={s.picture} />
        {s.picture === "cover" && <div className="row wrap story-chapters">{SLIDES.slice(1).map((x, i) => <button key={x.id} type="button" className="chip" onClick={() => go(i + 1)}>{x.kicker.replace(/^\d+ · /, "")}</button>)}</div>}
      </>
    );
  }
}
