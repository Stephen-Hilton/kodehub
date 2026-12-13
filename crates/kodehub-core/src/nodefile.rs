//! A code or test node as an ordinary source file (build spec A4.1, C-3), and the hashes the
//! CLI and the hub compare before anything is downloaded (H-9).
//!
//! One node is one file. The file is plain source in the node's language: a Rust `fn`,
//! `struct`, `enum` or `trait` item, or a Python `def` or `class`. Rendering and parsing are
//! pure, so the hub and the CLI always agree on what a node looks like on disk:
//! `parse(render(x))` gives back `x`'s signature and body as they are hashed.

use std::collections::BTreeMap;

use crate::model::{Kind, Language};

/// What a node file says.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeFile {
    /// The item's own name as written in the file (`bump` for `Counter::bump`).
    pub name: String,
    pub kind: Kind,
    /// Name-free signature (`(x: i32) -> i32`); empty for a test.
    pub signature: String,
    /// The body without braces or the `def` line, unindented.
    pub body: String,
}

/// The last segment of a display name (`a::b::c` → `c`, `pkg.mod.f` → `f`).
pub fn short_name(display_name: &str) -> &str {
    let s = display_name.rsplit("::").next().unwrap_or(display_name);
    s.rsplit('.').next().unwrap_or(s)
}

/// The name a new node gets from the file it is written in. A checkout names a file by its
/// node, `::` written `__` (`pkg::module::item` is `pkg__module__item.rs`), so a new file
/// named the same way carries its node's whole name: when the file's name ends in
/// `__<item>`, what is in front is the item's path. Otherwise the node is named by the item
/// alone.
pub fn name_from_file(path: &str, item: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.rsplit_once('.').map(|x| x.0).unwrap_or(file);
    // a file that differs from another only in case carries its place (`~2`)
    let stem = match stem.rsplit_once('~') {
        Some((s, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => s,
        _ => stem,
    };
    match stem.strip_suffix(item).and_then(|p| p.strip_suffix("__")) {
        Some(prefix) if !prefix.is_empty() && !item.is_empty() => {
            format!("{}::{item}", prefix.replace("__", "::"))
        }
        _ => item.to_string(),
    }
}

/// File extension of a decomposed language. A file kept whole (an opaque module) keeps its
/// own name, extension included, so this is empty for every other language.
pub fn extension(language: Language) -> &'static str {
    match language {
        Language::Rust => "rs",
        Language::Python => "py",
        _ => "",
    }
}

/// The language a file's name says it is written in.
pub fn language_of(path: &str) -> Option<Language> {
    Language::of_file(path)
}

/// The file name of a node in a checkout: a decomposed item is `<name>.<ext>` with `::`
/// written `__`; a file kept whole keeps its own name, with its folders written `__`
/// (`app/src/App.tsx` is `app__src__App.tsx`), so the extension still names its language.
pub fn file_name(kind: Kind, language: Language, display_name: &str) -> String {
    let whole = kind == Kind::Module;
    let file: String = display_name
        .replace("::", "__")
        .replace('/', "__")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' || (whole && c == '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    // a file kept whole keeps its own extension: the extension names its language
    if whole {
        file
    } else {
        format!("{file}.{}", extension(language))
    }
}

fn indent(text: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    text.lines()
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else {
                format!("{pad}{l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn dedent(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let n = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| {
            if l.len() >= n {
                &l[n..]
            } else {
                l.trim_start()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim_matches('\n')
        .trim_end()
        .to_string()
}

/// A node as a source file.
pub fn render(
    kind: Kind,
    language: Language,
    display_name: &str,
    signature: &str,
    body: &str,
) -> String {
    let name: String = short_name(display_name)
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let sig = signature.trim();
    if kind == Kind::Module || !language.is_decomposed() {
        // a file kept whole: the body is the file
        return format!("{}\n", body.trim_end_matches('\n'));
    }
    match language {
        Language::Rust => {
            let (attr, kw, sig) = match kind {
                Kind::Test => ("#[test]\n", "fn", "()".to_string()),
                Kind::Function => ("", "fn", sig.to_string()),
                Kind::Class => ("", "struct", sig.to_string()),
                Kind::Enum => ("", "enum", sig.to_string()),
                Kind::Trait | Kind::Module => ("", "trait", sig.to_string()),
            };
            let head = format!("{attr}{kw} {name}{sig} {{");
            format!("{head}\n{}\n}}\n", indent(body, 4))
        }
        Language::Python => {
            let (kw, sig) = match kind {
                Kind::Test => ("def", "()".to_string()),
                Kind::Function => ("def", sig.to_string()),
                _ => ("class", sig.to_string()),
            };
            let body = if body.trim().is_empty() { "pass" } else { body };
            format!("{kw} {name}{sig}:\n{}\n", indent(body, 4))
        }
        _ => unreachable!("files kept whole are returned above"),
    }
}

/// A file kept whole, read back: the body is the text as it is hashed.
pub fn parse_whole(text: &str) -> NodeFile {
    NodeFile {
        name: String::new(),
        kind: Kind::Module,
        signature: String::new(),
        body: crate::canonical::normalize_text(text),
    }
}

/// Position of the first `target` outside every bracket, string and comment.
fn find_top(text: &str, target: char, angle: bool) -> Option<usize> {
    let mut depth = 0i32;
    let mut prev = ' ';
    let mut in_str: Option<char> = None;
    for (i, c) in text.char_indices() {
        if let Some(q) = in_str {
            if c == q && prev != '\\' {
                in_str = None;
            }
            prev = c;
            continue;
        }
        if depth == 0 && c == target {
            return Some(i);
        }
        match c {
            '"' => in_str = Some('"'),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '<' if angle => depth += 1,
            '>' if angle && prev != '-' && prev != '=' => depth -= 1,
            _ => {}
        }
        prev = c;
    }
    None
}

/// Read a node file back. `None` when the text is not one item of the language.
pub fn parse(language: Language, text: &str) -> Option<NodeFile> {
    let comment = match language {
        Language::Rust => "//",
        Language::Python => "#",
        // a language that is not decomposed: the file is one node (its name is the file's)
        _ => return Some(parse_whole(text)),
    };
    // leading comments, attributes and decorators are not part of the stored signature
    let mut is_test = false;
    let mut start = 0usize;
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        if t.is_empty() || t.starts_with(comment) || t.starts_with("#[") || t.starts_with('@') {
            if t.starts_with("#[test]") {
                is_test = true;
            }
            start += line.len();
        } else {
            break;
        }
    }
    let item = &text[start..];
    let mut rest = item.trim_start();
    match language {
        Language::Rust => {
            for p in ["pub(crate) ", "pub ", "async ", "unsafe "] {
                rest = rest.strip_prefix(p).unwrap_or(rest).trim_start();
            }
            let (kind, after) = if let Some(r) = rest.strip_prefix("fn ") {
                (
                    if is_test { Kind::Test } else { Kind::Function },
                    r.trim_start(),
                )
            } else if let Some(r) = rest.strip_prefix("struct ") {
                (Kind::Class, r.trim_start())
            } else if let Some(r) = rest.strip_prefix("enum ") {
                (Kind::Enum, r.trim_start())
            } else {
                (Kind::Trait, rest.strip_prefix("trait ")?.trim_start())
            };
            let name_len = after
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            if name_len == 0 {
                return None;
            }
            let name = after[..name_len].to_string();
            let tail = &after[name_len..];
            let open = find_top(tail, '{', true)?;
            let close = tail.rfind('}')?;
            if close < open {
                return None;
            }
            let signature = if kind == Kind::Test {
                String::new()
            } else {
                tail[..open].trim().to_string()
            };
            Some(NodeFile {
                name,
                kind,
                signature,
                body: dedent(&tail[open + 1..close]),
            })
        }
        Language::Python => {
            rest = rest.strip_prefix("async ").unwrap_or(rest).trim_start();
            let (mut kind, after) = if let Some(r) = rest.strip_prefix("def ") {
                (Kind::Function, r.trim_start())
            } else {
                (Kind::Class, rest.strip_prefix("class ")?.trim_start())
            };
            let name_len = after
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            if name_len == 0 {
                return None;
            }
            let name = after[..name_len].to_string();
            if kind == Kind::Function && name.starts_with("test_") {
                kind = Kind::Test;
            }
            let tail = &after[name_len..];
            let colon = find_top(tail, ':', false)?;
            let signature = if kind == Kind::Test {
                String::new()
            } else {
                tail[..colon].trim().to_string()
            };
            let body = dedent(&tail[colon + 1..]);
            Some(NodeFile {
                name,
                kind,
                signature,
                body: if body.trim() == "pass" {
                    String::new()
                } else {
                    body
                },
            })
        }
        _ => unreachable!("files kept whole are returned above"),
    }
}

/// Hash of a file's bytes (what the manifest and the hub compare).
pub fn file_hash(content: &str) -> String {
    blake3::hash(content.as_bytes()).to_hex().to_string()
}

/// Root of the two-level Merkle tree over a set of files: each leaf is the hash of one
/// `node id` and its file hash, and the root is the hash of the leaves in node order. Equal
/// roots mean every file is equal, so nothing needs to be compared or downloaded (H-9).
pub fn merkle_root(files: &BTreeMap<String, String>) -> String {
    let mut h = blake3::Hasher::new();
    for (node, hash) in files {
        let leaf = blake3::hash(format!("{node}\n{hash}").as_bytes());
        h.update(leaf.as_bytes());
    }
    h.finalize().to_hex().to_string()
}

/// How alike two texts are, from 0 (nothing shared) to 1 (the same lines): the share of
/// lines the two have in common, counted with repeats. Used to pair a file that vanished
/// with a new one that is nearly the same (A4.1, the third signal).
pub fn similarity(a: &str, b: &str) -> f64 {
    let mut count: BTreeMap<&str, i64> = BTreeMap::new();
    let (mut na, mut nb) = (0i64, 0i64);
    for l in a.lines().map(str::trim).filter(|l| !l.is_empty()) {
        *count.entry(l).or_default() += 1;
        na += 1;
    }
    let mut shared = 0i64;
    for l in b.lines().map(str::trim).filter(|l| !l.is_empty()) {
        nb += 1;
        if let Some(n) = count.get_mut(l) {
            if *n > 0 {
                *n -= 1;
                shared += 1;
            }
        }
    }
    if na + nb == 0 {
        return 1.0;
    }
    (2 * shared) as f64 / (na + nb) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(kind: Kind, lang: Language, name: &str, sig: &str, body: &str) {
        let text = render(kind, lang, name, sig, body);
        let back = parse(lang, &text).unwrap_or_else(|| panic!("parses:\n{text}"));
        assert_eq!(back.kind, kind, "{text}");
        assert_eq!(back.signature, sig, "{text}");
        assert_eq!(back.body, body, "{text}");
        assert_eq!(back.name, short_name(name), "{text}");
        // and rendering what was parsed gives the same bytes
        assert_eq!(
            render(back.kind, lang, name, &back.signature, &back.body),
            text
        );
    }

    #[test]
    fn a_node_file_reads_back_as_it_was_written() {
        round(
            Kind::Function,
            Language::Rust,
            "double",
            "(x: i32) -> i32",
            "helper(x) * 2",
        );
        round(
            Kind::Function,
            Language::Rust,
            "Counter::bump",
            "(&mut self) -> u32",
            "self.n += 1;\nif self.n > 3 {\n    self.n = 0;\n}\nself.n",
        );
        round(
            Kind::Function,
            Language::Rust,
            "pick",
            "<T: Clone, const N: usize>(xs: [T; N], f: impl Fn(&T) -> bool) -> Option<T>",
            "xs.iter().find(|x| f(x)).cloned()",
        );
        round(
            Kind::Class,
            Language::Rust,
            "User",
            "",
            "pub name: String,\npub hash: String,",
        );
        round(Kind::Enum, Language::Rust, "AuthResult", "", "Ok,\nDenied,");
        round(
            Kind::Test,
            Language::Rust,
            "double_doubles",
            "",
            "assert_eq!(double(2), 4);",
        );
        round(
            Kind::Function,
            Language::Python,
            "login",
            "(username: str, password: str) -> dict",
            "if not username:\n    return {\"ok\": False}\n\nreturn {\"ok\": True}",
        );
        round(
            Kind::Test,
            Language::Python,
            "test_login_rejects_empty",
            "",
            "assert login(\"\", \"x\")[\"ok\"] is False",
        );
        round(
            Kind::Class,
            Language::Python,
            "Session",
            "",
            "user: str\ntoken: str",
        );
    }

    #[test]
    fn what_is_not_one_item_does_not_parse() {
        assert!(parse(Language::Rust, "let x = 1;").is_none());
        assert!(parse(Language::Rust, "fn broken(").is_none());
        assert!(parse(Language::Python, "x = 1").is_none());
        // comments and attributes in front are skipped
        let f = parse(
            Language::Rust,
            "// note\n#[inline]\npub fn f() -> u8 {\n    1\n}\n",
        )
        .unwrap();
        assert_eq!(
            (f.name.as_str(), f.signature.as_str(), f.body.as_str()),
            ("f", "() -> u8", "1")
        );
    }

    #[test]
    fn the_root_changes_when_any_file_changes() {
        let mut a = BTreeMap::new();
        a.insert("code/p.a".to_string(), file_hash("one"));
        a.insert("code/p.b".to_string(), file_hash("two"));
        let r = merkle_root(&a);
        assert_eq!(r, merkle_root(&a.clone()));
        a.insert("code/p.b".to_string(), file_hash("two!"));
        assert_ne!(r, merkle_root(&a));
        let mut swapped = BTreeMap::new();
        swapped.insert("code/p.a".to_string(), file_hash("two"));
        swapped.insert("code/p.b".to_string(), file_hash("one"));
        assert_ne!(
            r,
            merkle_root(&swapped),
            "which node has which file matters"
        );
    }

    #[test]
    fn similar_files_score_high_and_different_ones_low() {
        let a = "fn f() {\n    let x = 1;\n    let y = 2;\n    x + y\n}\n";
        let b = "fn f() {\n    let x = 1;\n    let y = 3;\n    x + y\n}\n";
        assert_eq!(similarity(a, a), 1.0);
        assert!(similarity(a, b) >= 0.8, "{}", similarity(a, b));
        assert!(similarity(a, "class X:\n    pass\n") < 0.2);
    }

    #[test]
    fn a_whole_file_keeps_its_own_name() {
        assert_eq!(
            file_name(Kind::Module, Language::Typescript, "app/src/App.tsx"),
            "app__src__App.tsx"
        );
        assert_eq!(file_name(Kind::Function, Language::Rust, "a::b"), "a__b.rs");
    }

    #[test]
    fn a_new_file_named_like_its_neighbours_carries_the_whole_name() {
        // the file a checkout would write for the node gives the node's name back
        for name in [
            "kodehub_core::nodefile::tests::keeps_its_name",
            "a::b",
            "alone",
        ] {
            let file = file_name(Kind::Test, Language::Rust, name);
            let item = short_name(name);
            assert_eq!(name_from_file(&format!("tests/x/y/{file}"), item), name);
        }
        assert_eq!(name_from_file("src/c/pkg__m__f~2.rs", "f"), "pkg::m::f");
        // a file named by the item alone, or by something else, names the item
        assert_eq!(name_from_file("src/c/f.rs", "f"), "f");
        assert_eq!(name_from_file("src/c/helpers.rs", "f"), "f");
        assert_eq!(name_from_file("src/c/prefix_f.rs", "f"), "f");
        assert_eq!(name_from_file("src/c/__f.rs", "f"), "f");
    }
}
