// A very small question-mark icon that opens a short explanation (UI review 1.5).
import { useEffect, useRef, useState } from "react";

export function Help({ children, testid, wide }: { children: React.ReactNode; testid?: string; wide?: boolean }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) setOpen(false); };
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); setOpen(false); } };
    document.addEventListener("mousedown", away);
    window.addEventListener("keydown", key, true);
    return () => { document.removeEventListener("mousedown", away); window.removeEventListener("keydown", key, true); };
  }, [open]);
  return (
    <span className="help" ref={ref}>
      <button type="button" className="help-btn" aria-label="What is this?" aria-expanded={open}
        onClick={(e) => { e.stopPropagation(); setOpen((o) => !o); }} data-testid={testid}>?</button>
      {open && <span className={`help-pop glass ${wide ? "wide" : ""}`} role="tooltip" data-testid={testid ? `${testid}-text` : undefined}>{children}</span>}
    </span>
  );
}
