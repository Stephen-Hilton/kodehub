//! Document bodies (build spec A11.1, DOC-10 to DOC-14).
//!
//! A document is Markdown with one small extension, the **child directive**:
//!
//! - `::children` on a line of its own marks the place where the documented node's children
//!   appear. The list itself comes from the graph (`contains`), never from the text (DOC-14).
//! - `::child[<collection>/<key>]` on a line of its own names one child document.
//!
//! Raw HTML is not allowed (DOC-11): [`sanitize_source`] removes it when a body is written, and
//! [`render`] drops whatever is left and passes its output through an allow-list, so scripts,
//! iframes, styles and event handlers never reach a browser. Diagrams are fenced code blocks
//! (` ```mermaid `) that the UI draws; they render here as `<pre><code class="language-mermaid">`.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// The directive that marks where a document's children appear.
pub const CHILDREN_DIRECTIVE: &str = "::children";

const CHILDREN_TOKEN: &str = "KHDOCCHILDRENSLOT";
const CHILD_TOKEN: &str = "KHDOCCHILD";

/// Elements whose content is removed with them when a body is written.
const DANGEROUS: &[&str] = &["script", "style", "iframe"];

/// How a document names an image kept in object storage (DOC-11): `![alt](object:<name>)`,
/// where `<name>` is what uploading the image returned.
pub const OBJECT_SCHEME: &str = "object:";

/// Where the hub serves a document image from object storage. A rendered document points
/// here; the reader must be signed in to load it.
pub const IMAGE_ROUTE: &str = "/api/documents/images/";

/// Image types a document may hold, as (file extension, media type).
pub const IMAGE_TYPES: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];

/// True for the name of a stored document image: the content hash and the type's extension.
pub fn valid_image_name(name: &str) -> bool {
    match name.split_once('.') {
        Some((hash, ext)) => {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && IMAGE_TYPES.iter().any(|(e, _)| *e == ext)
        }
        None => false,
    }
}

/// The media type of image bytes, by their leading bytes (never by what the uploader says).
pub fn sniff_image(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    let kind = if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        "png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "jpg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "gif"
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else {
        return None;
    };
    IMAGE_TYPES.iter().copied().find(|(e, _)| *e == kind)
}

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}

/// `Some(name)` when `html` opens one of the elements removed with their content.
fn opens_dangerous(html: &str) -> Option<&'static str> {
    let t = html.trim_start().to_ascii_lowercase();
    let rest = t.strip_prefix('<')?;
    DANGEROUS.iter().copied().find(|d| {
        rest.strip_prefix(d)
            .is_some_and(|r| r.starts_with(['>', ' ', '/', '\n', '\t']) || r.is_empty())
    })
}

fn closes(html: &str, name: &str) -> bool {
    html.to_ascii_lowercase().contains(&format!("</{name}"))
}

/// A body as it is stored: line endings normalised and every piece of raw HTML removed. A
/// `<script>`, `<style>` or `<iframe>` goes with its content. Code spans and fenced blocks are
/// text, not HTML, so a code sample that shows a tag is kept.
pub fn sanitize_source(markdown: &str) -> String {
    let src = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let mut cut: Vec<std::ops::Range<usize>> = Vec::new();
    // inside an inline dangerous element: everything up to its closing tag goes
    let mut inside: Option<&'static str> = None;
    for (ev, range) in Parser::new_ext(&src, options()).into_offset_iter() {
        match ev {
            Event::Start(Tag::HtmlBlock) => cut.push(range),
            Event::Html(_) => cut.push(range),
            Event::InlineHtml(h) => {
                match inside {
                    Some(name) if closes(&h, name) => inside = None,
                    Some(_) => {}
                    None => inside = opens_dangerous(&h).filter(|n| !closes(&h, n)),
                }
                cut.push(range);
            }
            Event::End(TagEnd::Paragraph) | Event::End(TagEnd::Heading(_)) => inside = None,
            Event::Text(_) | Event::Code(_) if inside.is_some() => cut.push(range),
            _ => {}
        }
    }
    cut.sort_by_key(|r| r.start);
    let mut out = String::with_capacity(src.len());
    let mut at = 0;
    for r in cut {
        if r.start > at {
            out.push_str(&src[at..r.start]);
        }
        at = at.max(r.end);
    }
    if at < src.len() {
        out.push_str(&src[at..]);
    }
    out.trim().to_string()
}

fn valid_node_id(id: &str) -> bool {
    let Some((coll, key)) = id.split_once('/') else {
        return false;
    };
    !coll.is_empty()
        && !key.is_empty()
        && coll.chars().all(|c| c.is_ascii_lowercase() || c == '_')
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The node a `::child[…]` line names.
fn child_directive(line: &str) -> Option<&str> {
    let id = line.trim().strip_prefix("::child[")?.strip_suffix(']')?;
    valid_node_id(id).then_some(id)
}

/// Replace directive lines (outside fenced code) by tokens that survive rendering.
fn mark_directives(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 64);
    let mut fence: Option<String> = None;
    for line in src.lines() {
        let t = line.trim_start();
        if let Some(f) = &fence {
            if t.starts_with(f.as_str()) && t.trim_end().chars().all(|c| f.starts_with(c)) {
                fence = None;
            }
            out.push_str(line);
        } else if t.starts_with("```") || t.starts_with("~~~") {
            let c = t.chars().next().unwrap_or('`');
            fence = Some(t.chars().take_while(|x| *x == c).collect());
            out.push_str(line);
        } else if line.trim() == CHILDREN_DIRECTIVE {
            out.push_str(&format!("\n{CHILDREN_TOKEN}\n"));
        } else if let Some(id) = child_directive(line) {
            out.push_str(&format!("\n{CHILD_TOKEN}({id})\n"));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// True when the body has a place for its children.
pub fn has_children_slot(markdown: &str) -> bool {
    mark_directives(markdown).contains(CHILDREN_TOKEN)
}

/// The nodes a body names with `::child[…]`, in order.
pub fn named_children(markdown: &str) -> Vec<String> {
    let marked = mark_directives(markdown);
    let mut out = Vec::new();
    for line in marked.lines() {
        if let Some(id) = line
            .strip_prefix(CHILD_TOKEN)
            .and_then(|r| r.strip_prefix('('))
            .and_then(|r| r.strip_suffix(')'))
        {
            out.push(id.to_string());
        }
    }
    out
}

fn cleaner() -> ammonia::Builder<'static> {
    let mut b = ammonia::Builder::default();
    // fenced blocks keep their language (`language-mermaid` is what the UI draws)
    b.add_tag_attributes("code", &["class"]);
    b.add_tag_attributes("input", &["type", "checked", "disabled"]);
    b.add_tags(&["input"]);
    b.rm_tags(&["style", "script", "iframe"]);
    b.attribute_filter(|element, attribute, value| match (element, attribute) {
        ("code", "class") => {
            let ok = value.strip_prefix("language-").is_some_and(|l| {
                !l.is_empty()
                    && l.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            });
            ok.then(|| value.into())
        }
        // task-list boxes only
        ("input", "type") => (value == "checkbox").then(|| value.into()),
        _ => Some(value.into()),
    });
    b
}

/// Render a body to sanitised HTML. Tables are Markdown tables; a fenced block keeps its
/// language class; raw HTML is dropped. A `::children` line becomes
/// `<div class="doc-children"></div>` and `::child[node]` becomes
/// `<div class="doc-child" data-node="node"></div>`: empty markers the UI fills on demand, so a
/// parent never carries a copy of its children (DOC-13).
pub fn render(markdown: &str) -> String {
    let marked = mark_directives(&markdown.replace("\r\n", "\n"));
    let events = Parser::new_ext(&marked, options())
        .filter(|e| {
            !matches!(
                e,
                Event::Html(_)
                    | Event::InlineHtml(_)
                    | Event::Start(Tag::HtmlBlock)
                    | Event::End(TagEnd::HtmlBlock)
            )
        })
        .map(|e| match e {
            // an image kept in object storage is a reference, not a web address (DOC-11):
            // it is served by the hub, and a reference that names no stored image shows
            // nothing
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) if dest_url.starts_with(OBJECT_SCHEME) => {
                let name = &dest_url[OBJECT_SCHEME.len()..];
                let dest = if valid_image_name(name) {
                    format!("{IMAGE_ROUTE}{name}")
                } else {
                    String::new()
                };
                Event::Start(Tag::Image {
                    link_type,
                    dest_url: dest.into(),
                    title,
                    id,
                })
            }
            other => other,
        });
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, events);
    let clean = cleaner().clean(&html).to_string();
    // the markers are added after cleaning: they are ours, and they carry no content
    let mut out = clean.replace(
        &format!("<p>{CHILDREN_TOKEN}</p>"),
        "<div class=\"doc-children\"></div>",
    );
    let open = format!("<p>{CHILD_TOKEN}(");
    while let Some(start) = out.find(&open) {
        let rest = &out[start + open.len()..];
        let Some(end) = rest.find(")</p>") else { break };
        let id = &rest[..end];
        let marker = if valid_node_id(id) {
            format!("<div class=\"doc-child\" data-node=\"{id}\"></div>")
        } else {
            String::new()
        };
        let stop = start + open.len() + end + ")</p>".len();
        out.replace_range(start..stop, &marker);
    }
    out
}

/// The content hash of a revision: its body, the version it was written against and (for a
/// frozen release document) the child revisions it pins. Same content, same hash, anywhere.
pub fn revision_hash(body: &str, written_against: Option<&str>, pins: Option<&str>) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"kodehub-doc-v1\n");
    h.update(written_against.unwrap_or("").as_bytes());
    h.update(b"\n");
    h.update(pins.unwrap_or("").as_bytes());
    h.update(b"\n");
    h.update(body.as_bytes());
    h.finalize().to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_and_fenced_diagrams_render() {
        let html = render("| a | b |\n|---|---|\n| 1 | 2 |\n\n```mermaid\ngraph TD; A-->B;\n```\n");
        assert!(html.contains("<table>"), "{html}");
        assert!(html.contains("<td>1</td>"), "{html}");
        assert!(
            html.contains("<pre><code class=\"language-mermaid\">graph TD; A--&gt;B;"),
            "{html}"
        );
    }

    #[test]
    fn scripts_iframes_styles_and_handlers_never_render() {
        let body = "Hello <script>window.pwned = 1</script> there\n\n\
                    <iframe src=\"https://evil.example\"></iframe>\n\n\
                    <style>body { display: none }</style>\n\n\
                    <img src=\"x\" onerror=\"window.pwned = 2\">\n\n\
                    <a href=\"javascript:window.pwned=3\" onclick=\"window.pwned=4\">x</a>\n\n\
                    [link](javascript:window.pwned=5)\n\n**kept**";
        let html = render(body).to_ascii_lowercase();
        for bad in [
            "<script",
            "<iframe",
            "<style",
            "onerror",
            "onclick",
            "javascript:",
            "evil.example",
        ] {
            assert!(!html.contains(bad), "`{bad}` in {html}");
        }
        assert!(html.contains("<strong>kept</strong>"));
    }

    #[test]
    fn writing_removes_raw_html_but_keeps_code_samples() {
        let body = "Intro <script>alert(1)</script> text.\n\n<iframe src=\"x\"></iframe>\n\n\
                    <style>\nbody {}\n</style>\n\n<div onclick=\"x()\">block</div>\n\n\
                    Use `<script>` like this:\n\n```html\n<script>ok()</script>\n```\n";
        let clean = sanitize_source(body);
        assert!(!clean.contains("alert(1)"), "{clean}");
        assert!(!clean.contains("<iframe"), "{clean}");
        assert!(!clean.contains("<style"), "{clean}");
        assert!(!clean.contains("onclick"), "{clean}");
        assert!(clean.contains("Intro"), "{clean}");
        assert!(clean.contains("text."), "{clean}");
        // code is text: it stays, and renders escaped
        assert!(clean.contains("`<script>`"), "{clean}");
        assert!(clean.contains("<script>ok()</script>"), "{clean}");
        let html = render(&clean);
        assert!(!html.contains("<script"), "{html}");
        assert!(html.contains("&lt;script&gt;ok()"), "{html}");
        // writing is idempotent
        assert_eq!(sanitize_source(&clean), clean);
    }

    #[test]
    fn child_directives_become_empty_markers() {
        let body = "# Shop\n\nWhat it is.\n\n::children\n\n::child[contexts/shop.billing]\n\n\
                    ```\n::children\n```\n";
        assert!(has_children_slot(body));
        assert_eq!(named_children(body), vec!["contexts/shop.billing"]);
        let html = render(body);
        assert_eq!(
            html.matches("<div class=\"doc-children\"></div>").count(),
            1
        );
        assert!(
            html.contains("<div class=\"doc-child\" data-node=\"contexts/shop.billing\"></div>")
        );
        // inside a fence the directive is a code sample
        assert!(html.contains("<code>::children"), "{html}");
        // a directive cannot smuggle markup
        let evil = render("::child[contexts/x\"><script>]");
        assert!(!evil.contains("<script"), "{evil}");
        assert!(!evil.contains("doc-child"), "{evil}");
        assert!(!has_children_slot("no slot here"));
    }

    #[test]
    fn revision_hash_is_deterministic() {
        let a = revision_hash("body", Some("component_versions/x"), None);
        assert_eq!(a, revision_hash("body", Some("component_versions/x"), None));
        assert_ne!(a, revision_hash("body", Some("component_versions/y"), None));
        assert_ne!(
            a,
            revision_hash("body2", Some("component_versions/x"), None)
        );
        assert_ne!(
            a,
            revision_hash("body", Some("component_versions/x"), Some("{}"))
        );
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn an_object_reference_becomes_an_image_served_by_the_hub() {
        let name = format!("{}.png", "ab".repeat(32));
        let html = render(&format!("![diagram](object:{name})"));
        assert!(
            html.contains(&format!("src=\"{IMAGE_ROUTE}{name}\"")),
            "{html}"
        );
        assert!(html.contains("alt=\"diagram\""), "{html}");
        // a reference that names no stored image points nowhere
        for bad in ["object:../../etc/passwd", "object:abc.png", "object:"] {
            let html = render(&format!("![x]({bad})"));
            assert!(
                !html.contains("object:") && !html.contains("etc/passwd"),
                "{html}"
            );
            assert!(!html.contains(IMAGE_ROUTE), "{html}");
        }
        // a web address is still a link the browser loads
        let html = render("![logo](https://example.com/logo.png)");
        assert!(
            html.contains("src=\"https://example.com/logo.png\""),
            "{html}"
        );
        // the body keeps the reference as written
        assert!(sanitize_source(&format!("![d](object:{name})")).contains("object:"));
    }

    #[test]
    fn image_types_are_read_from_the_bytes() {
        assert_eq!(
            sniff_image(b"\x89PNG\r\n\x1a\n...."),
            Some(("png", "image/png"))
        );
        assert_eq!(
            sniff_image(&[0xff, 0xd8, 0xff, 0xe0]),
            Some(("jpg", "image/jpeg"))
        );
        assert_eq!(sniff_image(b"GIF89a.."), Some(("gif", "image/gif")));
        assert_eq!(
            sniff_image(b"RIFF\0\0\0\0WEBPVP8 "),
            Some(("webp", "image/webp"))
        );
        assert_eq!(sniff_image(b"<svg onload=alert(1)>"), None);
        assert_eq!(sniff_image(b"<html>"), None);
        assert!(valid_image_name(&format!("{}.webp", "0f".repeat(32))));
        assert!(!valid_image_name(&format!("{}.svg", "0f".repeat(32))));
        assert!(!valid_image_name(&format!("{}.png", "0F".repeat(32))));
    }
}
