// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { authorLabel, docHash, objectImageName, parseDocHash, sanitizeDocHtml, shortVersion } from "./docs";

function html(s: string): string {
  const d = document.createElement("div");
  d.appendChild(sanitizeDocHtml(s));
  return d.innerHTML;
}

describe("sanitizeDocHtml (C6.6)", () => {
  it("keeps Markdown output: headings, tables, code, links, child slots", () => {
    const out = html('<h2>Auth</h2><table><thead><tr><th align="left">a</th></tr></thead><tbody><tr><td>1</td></tr></tbody></table>'
      + '<pre><code class="language-mermaid">graph TD; A--&gt;B;</code></pre><p><a href="https://example.com/x">x</a></p>'
      + '<div class="doc-children"></div><div class="doc-child" data-node="components/p.x"></div>');
    expect(out).toContain("<h2>Auth</h2>");
    expect(out).toContain('<th align="left">a</th>');
    expect(out).toContain('<code class="language-mermaid">');
    expect(out).toContain('href="https://example.com/x"');
    expect(out).toContain('rel="noopener noreferrer nofollow"');
    expect(out).toContain('<div class="doc-children"></div>');
    expect(out).toContain('data-node="components/p.x"');
  });

  it("sets an object-storage image aside to be loaded with the session (DOC-11)", () => {
    const name = `${"ab".repeat(32)}.png`;
    const out = html(`<p><img src="/api/documents/images/${name}" alt="d"><img src="https://example.com/a.png"><img src="/api/documents/images/../x.png"></p>`);
    // no address a plain request would be sent to; the name is kept for the signed-in load
    expect(out).toContain(`<img alt="d" data-object-image="${name}">`);
    expect(out).toContain('<img src="https://example.com/a.png">');
    expect(objectImageName(`/api/documents/images/${name}`)).toBe(name);
    expect(objectImageName("/api/documents/images/../x.png")).toBeNull();
    expect(objectImageName("https://example.com/a.png")).toBeNull();
  });

  it("removes scripts, iframes, styles and everything inside them", () => {
    const out = html('<p>a</p><script>window.x = 1</script><iframe src="https://evil.example"></iframe><style>body{display:none}</style><p>b</p>');
    expect(out).toBe("<p>a</p><p>b</p>");
  });

  it("removes event handlers, inline styles, ids and classes it does not know", () => {
    const out = html('<p onclick="x()" style="color:red" id="root" class="app">hi</p><img src="/a.png" onerror="x()" alt="a">');
    expect(out).toBe('<p>hi</p><img src="/a.png" alt="a">');
  });

  it("removes script and data URLs", () => {
    const out = html('<a href="javascript:alert(1)">a</a><a href=" JaVaScRiPt:alert(1)">b</a><a href="data:text/html,x">c</a><img src="data:image/svg+xml,x"><img src="javascript:x">');
    expect(out).not.toMatch(/javascript:|data:/i);
    expect(out).toContain(">a</a>");
  });

  it("unwraps unknown elements but keeps their text, and drops forms and svg", () => {
    const out = html('<section><marquee>hello</marquee></section><svg onload="x()"><circle/></svg><form action="/x"><input name="a"></form>');
    expect(out).toBe("hello");
  });
});

describe("document helpers", () => {
  it("shortens versions and names authors", () => {
    expect(shortVersion("component_versions/proj.0123456789abcdef")).toBe("0123456789");
    expect(shortVersion(null)).toBe("none");
    expect(authorLabel("users/ada")).toBe("ada");
    expect(authorLabel("agents/proj.documentation")).toBe("the documentation agent");
    expect(authorLabel("system")).toBe("Kodehub");
  });
  it("round-trips a document page address", () => {
    expect(parseDocHash(docHash("components/p.x"))).toEqual({ node: "components/p.x", release: null });
    expect(parseDocHash(docHash("contexts/p.a", "releases/p.r1"))).toEqual({ node: "contexts/p.a", release: "releases/p.r1" });
    expect(parseDocHash("#other")).toBeNull();
  });
});
