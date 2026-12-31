//! The files of an imported repository, written back from the graph (D-194).
//!
//! An import keeps every file as it was, and for every node made from it the place it came
//! from ([`Span`]). A file is rebuilt from the two: a node that still has its imported version
//! is the original text, byte for byte, so an unchanged project gives back the repository. A
//! node with a newer version replaces its own signature or body and nothing around it: the
//! `use` lines, constants and comments of the file stay.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::{Kind, Language};

/// Where a node stands in its file, in bytes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Span {
    /// The unit the importer read there; the node's id once the import is applied.
    pub node: String,
    /// The version the import gave it.
    #[serde(default)]
    pub version: String,
    pub start: usize,
    pub end: usize,
    /// The end of its doc comments and attributes.
    #[serde(default)]
    pub decl: Option<usize>,
    /// Its signature, name left out.
    #[serde(default)]
    pub sig: Option<(usize, usize)>,
    /// Its body: between the braces, or the indented block.
    #[serde(default)]
    pub body: Option<(usize, usize)>,
}

/// What a node says, in one version.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub name: String,
    pub kind: Kind,
    pub language: Language,
    pub signature: String,
    pub body: String,
    pub attributes: Value,
}

/// What became of a node since the import.
pub enum Now {
    Same,
    Gone,
    Changed { was: Box<Said>, now: Box<Said> },
}

/// The column the line of `at` starts its text on, as the blanks themselves.
fn margin(text: &str, at: usize) -> &str {
    let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let rest = &text[line..];
    &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()]
}

fn indented(body: &str, by: &str) -> String {
    body.trim_end_matches('\n')
        .lines()
        .map(|l| {
            if l.is_empty() {
                String::new()
            } else {
                format!("{by}{l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect()
}

/// Doc comments and attributes as lines of source.
fn head(attributes: &Value) -> Vec<String> {
    let rust = &attributes["rust"];
    let mut out: Vec<String> = rust["doc"]
        .as_str()
        .filter(|d| !d.is_empty())
        .into_iter()
        .flat_map(str::lines)
        .map(|l| format!("/// {l}").trim_end().to_string())
        .collect();
    out.extend(strings(&rust["attrs"]));
    out
}

/// A file with every changed node written into its place.
pub fn rebuild(
    text: &str,
    spans: &[Span],
    mut state: impl FnMut(&str) -> Now,
) -> Result<String, String> {
    // (from, to, replacement), none overlapping
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for s in spans {
        if s.end > text.len() || !text.is_char_boundary(s.start) || !text.is_char_boundary(s.end) {
            return Err(format!("`{}` is not where the import found it", s.node));
        }
        let (was, now) = match state(&s.node) {
            Now::Same => continue,
            Now::Gone => {
                let line = text[..s.start].rfind('\n').map_or(0, |i| i + 1);
                let from = if text[line..s.start].trim().is_empty() {
                    line
                } else {
                    s.start
                };
                let mut to = s.end;
                // its line, and the blank line that set it apart
                for _ in 0..2 {
                    if text[to..].starts_with("\r\n") {
                        to += 2;
                    } else if text[to..].starts_with('\n') {
                        to += 1;
                    }
                }
                edits.push((from, to, String::new()));
                continue;
            }
            Now::Changed { was, now } => (was, now),
        };
        if was.kind == Kind::Module {
            // a file kept whole ends as it did
            let tail = &text[text.trim_end().len()..];
            edits.push((s.start, s.end, format!("{}{tail}", now.body.trim_end())));
            continue;
        }
        let same_code = |k: &str| was.attributes["rust"][k] == now.attributes["rust"][k];
        if !["async", "unsafe", "decl", "impl_of"]
            .iter()
            .all(|k| same_code(k))
        {
            return Err(format!(
                "`{}` changed in a way that cannot be written into its file (async, unsafe, or a type without braces)",
                now.name
            ));
        }
        let pad = margin(text, s.start).to_string();
        if !(same_code("doc") && same_code("attrs")) {
            let Some(decl) = s.decl else {
                return Err(format!("the attributes of `{}` have no place", now.name));
            };
            let lines = head(&now.attributes);
            let mut new = lines.join(&format!("\n{pad}"));
            if !new.is_empty() {
                new.push_str(&format!("\n{pad}"));
            }
            edits.push((s.start, decl, new));
        }
        if was.signature != now.signature {
            let Some((a, b)) = s.sig else {
                return Err(format!("the signature of `{}` has no place", now.name));
            };
            edits.push((a, b, now.signature.trim().to_string()));
        }
        if was.body != now.body {
            let Some((a, b)) = s.body else {
                return Err(format!("the body of `{}` has no place", now.name));
            };
            let new = match now.language {
                Language::Python => {
                    let inner = margin(text, a).to_string();
                    let new = indented(&now.body, &inner);
                    new[inner.len().min(new.len())..].to_string()
                }
                _ if now.body.trim().is_empty() => String::new(),
                _ => format!("\n{}\n{pad}", indented(&now.body, &format!("{pad}    "))),
            };
            edits.push((a, b, new));
        }
    }
    edits.sort_by_key(|e| (e.0, std::cmp::Reverse(e.1)));
    let mut out = String::with_capacity(text.len());
    let (mut at, mut gone) = (0, 0);
    for (from, to, new) in edits {
        if to <= gone {
            continue; // part of something taken away, such as a method of a class
        }
        if from < at {
            return Err("two changes meet in one place".into());
        }
        out.push_str(&text[at..from]);
        out.push_str(&new);
        at = to;
        if new.is_empty() {
            gone = to;
        }
    }
    out.push_str(&text[at..]);
    Ok(out)
}

/// A node made after the import, as text to put at the end of a file. `inside` is its name
/// without the module of that file: `f`, `Type::f`, or `tests::f`.
pub fn added(said: &Said, public: bool, inside: &str) -> String {
    let item = crate::nodefile::render(
        said.kind,
        said.language,
        inside,
        &said.signature,
        &said.body,
    );
    if said.language != Language::Rust {
        return match (inside.rsplit_once('.'), said.kind) {
            (Some((class, _)), Kind::Function) => {
                let f = inside.rsplit('.').next().unwrap_or(inside);
                format!("{item}\n\n{class}.{f} = {f}\n")
            }
            _ => item,
        };
    }
    let mut lines: Vec<String> = strings(&said.attributes["uses"])
        .iter()
        .map(|u| format!("use {};", u.trim().trim_end_matches(';')))
        .collect();
    let mut item_lines: Vec<String> = head(&said.attributes)
        .into_iter()
        .filter(|l| !(said.kind == Kind::Test && l == "#[test]"))
        .collect();
    let rust = &said.attributes["rust"];
    let word = |k: &str, w: &'static str| if rust[k] == true { w } else { "" };
    let before = format!(
        "{}{}{}",
        if public && said.kind != Kind::Test {
            "pub "
        } else {
            ""
        },
        word("async", "async "),
        word("unsafe", "unsafe ")
    );
    let item = match item.strip_prefix("#[test]\n") {
        Some(rest) => format!("#[test]\n{before}{rest}"),
        None => format!("{before}{item}"),
    };
    item_lines.push(item.trim_end().to_string());
    let item = item_lines.join("\n");
    if said.kind == Kind::Test {
        let name = crate::nodefile::short_name(inside);
        lines.insert(0, "use super::*;".into());
        lines.push(String::new());
        lines.push(item);
        return format!(
            "#[cfg(test)]\nmod kodehub_{name} {{\n{}\n}}\n",
            indented(&lines.join("\n"), "    ")
        );
    }
    lines.push(match inside.rsplit_once("::") {
        Some((ty, _)) if said.kind == Kind::Function => {
            format!("impl {ty} {{\n{}\n}}", indented(&item, "    "))
        }
        _ => item,
    });
    format!("{}\n", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FILE: &str = "//! About.\nuse std::fmt;\nconst N: u32 = 2;\n\n/// Twice.\n#[inline]\npub(crate) fn twice(x: u32) -> u32 { x * N }\n\nimpl A {\n    fn m(&self) {\n        old();\n    }\n}\n";

    fn at(s: &str) -> (usize, usize) {
        let i = FILE.find(s).unwrap();
        (i, i + s.len())
    }
    fn spans() -> Vec<Span> {
        let f = at("/// Twice.\n#[inline]\npub(crate) fn twice(x: u32) -> u32 { x * N }");
        let m = at("fn m(&self) {\n        old();\n    }");
        vec![
            Span {
                node: "f".into(),
                start: f.0,
                end: f.1,
                decl: Some(at("pub(crate)").0),
                sig: Some(at("(x: u32) -> u32")),
                body: Some(at(" x * N ")),
                ..Default::default()
            },
            Span {
                node: "m".into(),
                start: m.0,
                end: m.1,
                decl: Some(m.0),
                sig: Some(at("(&self)")),
                body: Some(at("\n        old();\n    ")),
                ..Default::default()
            },
        ]
    }
    fn said(signature: &str, body: &str, rust: Value) -> Box<Said> {
        Box::new(Said {
            name: "x".into(),
            kind: Kind::Function,
            language: Language::Rust,
            signature: signature.into(),
            body: body.into(),
            attributes: json!({"rust": rust}),
        })
    }

    #[test]
    fn a_file_nobody_changed_is_the_same_file() {
        assert_eq!(rebuild(FILE, &spans(), |_| Now::Same).unwrap(), FILE);
    }

    #[test]
    fn a_change_touches_its_own_place_only() {
        let r = json!({"doc": "Twice.", "attrs": ["#[inline]"]});
        let got = rebuild(FILE, &spans(), |n| match n {
            "f" => Now::Changed {
                was: said("(x: u32) -> u32", "x * N", r.clone()),
                now: said(
                    "(x: u64) -> u64",
                    "x * 3",
                    json!({"doc": "Three\ntimes.", "attrs": []}),
                ),
            },
            _ => Now::Changed {
                was: said("(&self)", "old();", json!({})),
                now: said("(&self)", "if a {\n    new();\n}", json!({})),
            },
        })
        .unwrap();
        assert_eq!(
            got,
            "//! About.\nuse std::fmt;\nconst N: u32 = 2;\n\n/// Three\n/// times.\npub(crate) fn twice(x: u64) -> u64 {\n    x * 3\n}\n\nimpl A {\n    fn m(&self) {\n        if a {\n            new();\n        }\n    }\n}\n"
        );
    }

    #[test]
    fn a_node_taken_away_leaves_and_an_impossible_change_is_refused() {
        let got = rebuild(
            FILE,
            &spans(),
            |n| {
                if n == "f" {
                    Now::Gone
                } else {
                    Now::Same
                }
            },
        )
        .unwrap();
        assert!(got.contains("const N: u32 = 2;\n\nimpl A {"), "{got}");
        assert!(rebuild(FILE, &spans(), |_| Now::Changed {
            was: said("", "", json!({})),
            now: said("", "", json!({"async": true})),
        })
        .is_err());
    }

    #[test]
    fn a_whole_file_keeps_its_ending() {
        let s = [Span {
            node: "w".into(),
            start: 0,
            end: 5,
            ..Default::default()
        }];
        let mut a = said("", "a\nb", json!({}));
        a.kind = Kind::Module;
        let mut b = a.clone();
        b.body = "c".into();
        let got = rebuild("a\nb\n\n", &s, |_| Now::Changed {
            was: a.clone(),
            now: b.clone(),
        });
        assert_eq!(got.unwrap(), "c\n\n");
    }

    #[test]
    fn new_nodes_are_items_of_their_own() {
        let f = said("() -> u8", "1", json!({"doc": "One."}));
        assert_eq!(
            added(&f, true, "one"),
            "/// One.\npub fn one() -> u8 {\n    1\n}\n"
        );
        assert_eq!(
            added(&f, false, "T::one"),
            "impl T {\n    /// One.\n    fn one() -> u8 {\n        1\n    }\n}\n"
        );
        let mut t = f.clone();
        t.kind = Kind::Test;
        t.attributes = json!({"rust": {"attrs": ["#[test]"]}});
        assert_eq!(
            added(&t, true, "tests::one"),
            "#[cfg(test)]\nmod kodehub_one {\n    use super::*;\n\n    #[test]\n    fn one() {\n        1\n    }\n}\n"
        );
    }
}
