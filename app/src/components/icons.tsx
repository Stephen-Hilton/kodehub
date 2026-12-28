// Small inline icon set (stroke icons, 16px grid).
import type { ReactNode, SVGProps } from "react";

function Svg({ children, size = 16, ...p }: SVGProps<SVGSVGElement> & { size?: number; children: ReactNode }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" {...p}>
      {children}
    </svg>
  );
}
type P = SVGProps<SVGSVGElement> & { size?: number };
export const Play = (p: P) => <Svg {...p}><path d="M7 4.5v15l12-7.5z" fill="currentColor" stroke="none" /></Svg>;
export const Check = (p: P) => <Svg {...p}><path d="M5 12.5l4.5 4.5L19 7.5" /></Svg>;
export const X = (p: P) => <Svg {...p}><path d="M6 6l12 12M18 6L6 18" /></Svg>;
export const Alert = (p: P) => <Svg {...p}><path d="M12 3l9.5 17h-19z" /><path d="M12 10v4M12 17.5v.5" /></Svg>;
export const Plus = (p: P) => <Svg {...p}><path d="M12 5v14M5 12h14" /></Svg>;
export const Search = (p: P) => <Svg {...p}><circle cx="11" cy="11" r="6.5" /><path d="M20 20l-4-4" /></Svg>;
export const TerminalIcon = (p: P) => <Svg {...p}><rect x="3" y="4.5" width="18" height="15" rx="2.5" /><path d="M7 9.5l3 2.5-3 2.5M12.5 15H17" /></Svg>;
export const Rocket = (p: P) => <Svg {...p}><path d="M12 15l-3-3c1.5-5 5-8 10-8 0 5-3 8.5-8 10z" /><path d="M9 12H5l2-4h4M12 15v4l4-2v-4" /><circle cx="15" cy="9" r="1.2" /></Svg>;
export const Clock = (p: P) => <Svg {...p}><circle cx="12" cy="12" r="8.5" /><path d="M12 7.5V12l3 2" /></Svg>;
export const Branch = (p: P) => <Svg {...p}><circle cx="6" cy="6" r="2.2" /><circle cx="6" cy="18" r="2.2" /><circle cx="18" cy="8" r="2.2" /><path d="M6 8.2v7.6M18 10.2c0 4-5 3.5-10.5 6.5" /></Svg>;
export const Fit = (p: P) => <Svg {...p}><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" /></Svg>;
export const Layers = (p: P) => <Svg {...p}><path d="M12 3.5l9 5-9 5-9-5z" /><path d="M3 13.5l9 5 9-5" /></Svg>;
export const Chevron = (p: P) => <Svg {...p}><path d="M9 6l6 6-6 6" /></Svg>;
export const Bot = (p: P) => <Svg {...p}><rect x="4.5" y="8" width="15" height="11" rx="3" /><path d="M12 4.5V8M9 13h.01M15 13h.01M9.5 16.5h5" /></Svg>;
export const Link = (p: P) => <Svg {...p}><path d="M10 14a4 4 0 005.7 0l3-3a4 4 0 00-5.7-5.7l-1 1" /><path d="M14 10a4 4 0 00-5.7 0l-3 3a4 4 0 005.7 5.7l1-1" /></Svg>;
export const Edit = (p: P) => <Svg {...p}><path d="M4 20h4L19 9l-4-4L4 16z" /><path d="M13.5 6.5l4 4" /></Svg>;
export const Beaker = (p: P) => <Svg {...p}><path d="M9 3.5h6M10 3.5v6L4.5 19a1.5 1.5 0 001.3 2.2h12.4a1.5 1.5 0 001.3-2.2L14 9.5v-6" /><path d="M7 15h10" /></Svg>;
export const Send = (p: P) => <Svg {...p}><path d="M4 12l16-8-6 16-2.5-6.5z" /><path d="M11.5 13.5L20 4" /></Svg>;
export const Save = (p: P) => <Svg {...p}><path d="M5 4h11l3 3v13H5z" /><path d="M8 4v5h7V4M8 20v-6h8v6" /></Svg>;
export const Undo = (p: P) => <Svg {...p}><path d="M9 14L4 9l5-5" /><path d="M4 9h10.5a5.5 5.5 0 010 11H11" /></Svg>;
export const Diamond = (p: P) => <Svg {...p}><path d="M12 3l9 9-9 9-9-9z" /></Svg>;
export const Eye = (p: P) => <Svg {...p}><path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z" /><circle cx="12" cy="12" r="2.8" /></Svg>;
export const Scale = (p: P) => <Svg {...p}><path d="M12 4v16M7 20h10M5 8h14M5 8l-2.5 6a3 3 0 005 0zM19 8l-2.5 6a3 3 0 005 0z" /></Svg>;

export function Logo({ size = 26 }: { size?: number }) {
  return (
    <svg className="brand-mark" width={size} height={size} viewBox="0 0 32 32" aria-label="Kodehub">
      <defs>
        <linearGradient id="lg" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stopColor="#8b9bff" />
          <stop offset="1" stopColor="#5eead4" />
        </linearGradient>
      </defs>
      <rect x="1" y="1" width="30" height="30" rx="8" fill="#121827" stroke="url(#lg)" strokeOpacity="0.6" />
      <g stroke="url(#lg)" strokeWidth="1.6" fill="none">
        <path d="M9 9L16 16L23 9M9 23L16 16L23 23M9 9V23M23 9V23" strokeOpacity="0.55" />
      </g>
      <g fill="url(#lg)">
        <circle cx="9" cy="9" r="2.4" /><circle cx="23" cy="9" r="2.4" /><circle cx="16" cy="16" r="3" />
        <circle cx="9" cy="23" r="2.4" /><circle cx="23" cy="23" r="2.4" />
      </g>
    </svg>
  );
}
export const BugIcon = (p: P) => <Svg {...p}><rect x="7.5" y="7.5" width="9" height="12" rx="4.5" /><path d="M9.5 7.5a2.5 2.5 0 015 0M12 11v8.5M3.5 10.5l4 1.5M20.5 10.5l-4 1.5M3.5 16h4M20.5 16h-4M4.5 21l3.5-2.5M19.5 21L16 18.5" /></Svg>;
export const DocIcon = (p: P) => <Svg {...p}><path d="M7 3.5h7l4 4V20.5H7z" /><path d="M14 3.5v4h4M10 12h5M10 16h5" /></Svg>;

/** One icon per node type (UI improvements 1.5), drawn on the 24px grid as SVG markup so the
 *  same picture is used in the graphs (as an image), the legends and the lightbox titles. */
export const NODE_ICON_SVG: Record<string, string> = {
  project: '<path d="M3.5 7V18.5A1.5 1.5 0 005 20h14a1.5 1.5 0 001.5-1.5V9a1.5 1.5 0 00-1.5-1.5h-7L10 5H5A1.5 1.5 0 003.5 6.5z"/>',
  context: '<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c2.6 2.6 2.6 14.4 0 17M12 3.5c-2.6 2.6-2.6 14.4 0 17"/>',
  container: '<path d="M12 3l8 4.5v9L12 21l-8-4.5v-9z"/><path d="M4 7.5l8 4.5 8-4.5M12 12v9"/>',
  component: '<rect x="4" y="4" width="7" height="7" rx="1.5"/><rect x="13" y="4" width="7" height="7" rx="1.5"/><rect x="4" y="13" width="7" height="7" rx="1.5"/><rect x="13" y="13" width="7" height="7" rx="1.5"/>',
  code: '<path d="M9 5c-2 0-3 1-3 3v1.5c0 1.5-.8 2.3-2 2.5 1.2.2 2 1 2 2.5V16c0 2 1 3 3 3M15 5c2 0 3 1 3 3v1.5c0 1.5.8 2.3 2 2.5-1.2.2-2 1-2 2.5V16c0 2-1 3-3 3"/>',
  test: '<path d="M9 3.5h6M10 3.5v6L4.5 19a1.5 1.5 0 001.3 2.2h12.4a1.5 1.5 0 001.3-2.2L14 9.5v-6"/><path d="M7 15h10"/>',
  use_case: '<circle cx="12" cy="8" r="3.5"/><path d="M5 20c1-4 4-6 7-6s6 2 7 6"/>',
  requirement: '<rect x="5" y="4.5" width="14" height="16" rx="2"/><path d="M9 4.5V3h6v1.5M9 12l2 2 4-4"/>',
  agent: '<rect x="4.5" y="8" width="15" height="11" rx="3"/><path d="M12 4.5V8M9 13h.01M15 13h.01M9.5 16.5h5"/>',
  process: '<circle cx="12" cy="12" r="3"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/><circle cx="12" cy="12" r="6.5"/>',
  release: '<path d="M3.5 12.5V4h8.5l8.5 8.5-8 8z"/><circle cx="8" cy="8.5" r="1.5"/>',
  releases: '<path d="M2.5 12.5V5h7.5l7.5 7.5-7 7z"/><path d="M13 5l7.5 7.5-6 6"/><circle cx="6.5" cy="9" r="1.3"/>',
  environment: '<rect x="4" y="4" width="16" height="7" rx="1.5"/><rect x="4" y="13" width="16" height="7" rx="1.5"/><path d="M7.5 7.5h.01M7.5 16.5h.01"/>',
  ephemeral: '<rect x="4" y="4" width="16" height="16" rx="2.5" stroke-dasharray="3 2.6"/><path d="M8.5 12h7M12 8.5v7"/>',
  user: '<circle cx="12" cy="8" r="4"/><path d="M4.5 20.5c.8-4 3.8-6 7.5-6s6.700 2 7.500 6"/>',
  credentials: '<circle cx="8" cy="15" r="4"/><path d="M11 12l8.5-8.5M16 7l2.5 2.5M13.8 9.2l2 2"/>',
  access: '<path d="M12 3l8 3v6c0 4.5-3.5 8-8 9-4.5-1-8-4.5-8-9V6z"/>',
  document: '<path d="M7 3.5h7l4 4V20.5H7z"/><path d="M14 3.5v4h4M10 12h5M10 16h5"/>',
  template: '<rect x="3.5" y="3.5" width="7" height="7" rx="1.5"/><rect x="13.5" y="3.5" width="7" height="7" rx="1.5" stroke-dasharray="2 2"/><rect x="3.5" y="13.5" width="7" height="7" rx="1.5" stroke-dasharray="2 2"/><path d="M17 14v6M14 17h6"/>',
  bug: '<rect x="7.5" y="7.5" width="9" height="12" rx="4.5"/><path d="M9.5 7.5a2.5 2.5 0 015 0M12 11v8.5M3.5 10.5l4 1.5M20.5 10.5l-4 1.5M3.5 16h4M20.5 16h-4"/>',
};

/** The icon of a node type as a React element (UI improvements 1.5). */
export function NodeIcon({ type, size = 14, title, ...p }: P & { type: string; title?: string }) {
  const inner = NODE_ICON_SVG[type];
  if (!inner) return null;
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round"
      role={title ? "img" : undefined} aria-label={title} aria-hidden={title ? undefined : true} className="node-icon" data-icon={type} {...p}
      dangerouslySetInnerHTML={{ __html: (title ? `<title>${title}</title>` : "") + inner }} />
  );
}

/** The icon of a node type as an image URL, for nodes drawn on a canvas (Cytoscape). */
export function nodeIconUrl(type: string, color: string): string | undefined {
  const inner = NODE_ICON_SVG[type];
  if (!inner) return undefined;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="${color}" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">${inner}</svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}
