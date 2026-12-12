// Documents in the UI (build spec A11, C6). The server sanitises a body when it is written and
// again when it renders it; this module is the browser's own allow-list on top, so nothing a
// document says can run or restyle the app even if a response were tampered with (C6.6):
// no scripts, iframes, styles or event handlers, and no markup outside the list below.
import { localKey } from "./api";

const ALLOWED = new Set([
  "p", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "a", "strong", "b", "em", "i", "del", "s", "code", "pre",
  "blockquote", "table", "thead", "tbody", "tr", "th", "td", "hr", "br", "img", "div", "span", "sup", "sub",
]);
/** Removed with everything inside them (anything else unknown keeps its text). */
const DROPPED = new Set(["script", "style", "iframe", "object", "embed", "template", "noscript", "svg", "math", "form", "link", "meta", "base", "head", "title", "textarea", "select", "button", "input"]);
const SAFE_URL = /^(https?:|mailto:|#|\/(?!\/)|\.{0,2}\/|[^:/?#]*(?:[/?#]|$))/i;

function cleanAttrs(el: Element) {
  const tag = el.tagName.toLowerCase();
  for (const a of [...el.attributes]) {
    const name = a.name.toLowerCase();
    const v = a.value;
    let keep = false;
    if (tag === "a" && name === "href") keep = SAFE_URL.test(v.trim());
    else if (tag === "img" && name === "src") keep = /^(https?:|\/(?!\/)|\.{0,2}\/)/i.test(v.trim());
    else if ((tag === "a" || tag === "img") && (name === "title" || name === "alt")) keep = true;
    else if (tag === "code" && name === "class") keep = /^language-[\w+#.-]+$/.test(v);
    else if (tag === "div" && name === "class") keep = v === "doc-children" || v === "doc-child";
    else if (tag === "div" && name === "data-node") keep = /^[a-z_]+\/[\w.:@-]+$/i.test(v);
    else if (tag === "ol" && name === "start") keep = /^\d+$/.test(v);
    else if ((tag === "th" || tag === "td") && name === "align") keep = /^(left|right|center)$/.test(v);
    if (!keep) el.removeAttribute(a.name);
  }
  if (tag === "a") { el.setAttribute("rel", "noopener noreferrer nofollow"); el.setAttribute("target", "_blank"); }
}

function walk(parent: Node) {
  for (const child of [...parent.childNodes]) {
    if (child.nodeType === Node.TEXT_NODE) continue;
    if (child.nodeType !== Node.ELEMENT_NODE) { child.remove(); continue; }
    const el = child as Element;
    const tag = el.tagName.toLowerCase();
    if (DROPPED.has(tag)) { el.remove(); continue; }
    walk(el);
    if (!ALLOWED.has(tag)) { el.replaceWith(...el.childNodes); continue; }
    cleanAttrs(el);
  }
}

/** Where the hub serves a document image from object storage, and the attribute a cleaned
 *  document carries its name in. */
export const IMAGE_ROUTE = "/api/documents/images/";
export const OBJECT_IMAGE_ATTR = "data-object-image";

/** The name of a stored document image, when `src` points at one: its content hash and type. */
export function objectImageName(src: string | null | undefined): string | null {
  if (!src || !src.startsWith(IMAGE_ROUTE)) return null;
  const name = src.slice(IMAGE_ROUTE.length);
  return /^[0-9a-f]{64}\.(png|jpg|gif|webp)$/.test(name) ? name : null;
}

/** Parse document HTML inertly and return only allow-listed markup, ready to insert. */
export function sanitizeDocHtml(html: string): DocumentFragment {
  // a DOMParser document is inert: nothing in it loads or runs while it is being cleaned
  const doc = new DOMParser().parseFromString(`<!doctype html><body>${html}`, "text/html");
  walk(doc.body);
  // An image kept in object storage (DOC-11) is served by the hub to a signed-in reader. A
  // plain <img> request carries no sign-in, so its address is set aside here and the image is
  // loaded with the session by whoever inserts the fragment (see `objectImageName`).
  for (const img of [...doc.body.querySelectorAll("img")]) {
    const name = objectImageName(img.getAttribute("src"));
    if (name) { img.removeAttribute("src"); img.setAttribute(OBJECT_IMAGE_ATTR, name); }
  }
  const out = document.createDocumentFragment();
  for (const n of [...doc.body.childNodes]) out.appendChild(document.importNode(n, true));
  return out;
}

/** A version id as people read it: the first characters of its hash. */
export const shortVersion = (id?: string | null) => (id ? localKey(id).slice(0, 10) : "none");

/** Who wrote a revision, for display. */
export function authorLabel(by?: string): string {
  if (!by) return "unknown";
  if (by === "system") return "Kodehub";
  const [coll, key] = by.split("/");
  const name = localKey(key ?? coll);
  if (coll === "agents") return `the ${name} agent`;
  if (coll === "remote_agents") return `remote agent ${name}`;
  return name;
}

/** The page address of a document (`#/doc/<node>` with an optional `@<release>`). */
export function docHash(node: string, release?: string | null): string {
  return `#/doc/${node}${release ? `@${release}` : ""}`;
}
export function parseDocHash(hash: string): { node: string; release: string | null } | null {
  const m = /^#\/doc\/([^@]+)(?:@(.+))?$/.exec(hash);
  return m ? { node: decodeURIComponent(m[1]), release: m[2] ? decodeURIComponent(m[2]) : null } : null;
}
