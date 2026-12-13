//! Infer `calls` / `depends_on` edges from a version's text by matching identifiers against
//! display names in the same language. Used for agent-proposed code so edges can't drift from
//! bodies. Comments and string literals are ignored.

use std::collections::{BTreeMap, BTreeSet};

use crate::graph::CodeGraph;
use crate::model::{CodeEdgeKind, Kind, Language};

/// Strip `//`/`#` comments and string literals (approximate, good enough for identifiers).
pub fn strip_noise(language: Language, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let comment = |i: usize| match language {
        Language::Python => chars[i] == '#',
        _ => chars[i] == '/' && chars.get(i + 1) == Some(&'/'),
    };
    while i < chars.len() {
        let c = chars[i];
        if comment(i) {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '"' || (language == Language::Python && c == '\'') {
            let q = c;
            i += 1;
            while i < chars.len() && chars[i] != q {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            out.push(' ');
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn re(cell: &'static std::sync::OnceLock<regex::Regex>, pattern: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(pattern).expect("a valid pattern"))
}

/// Identifiers, adjacent `A::b` / `A.b` pairs of every path (`a::b::c` gives `a::b` and
/// `b::c`), and names called with a dot (`.b(`).
fn tokens(
    text: &str,
) -> (
    BTreeSet<String>,
    BTreeSet<String>,
    BTreeSet<String>,
    BTreeSet<String>,
) {
    static ID: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static CHAIN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static DOT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re_id = re(&ID, r"[A-Za-z_][A-Za-z0-9_]*");
    let re_chain = re(
        &CHAIN,
        r"[A-Za-z_][A-Za-z0-9_]*(?:\s*(?:::|\.)\s*[A-Za-z_][A-Za-z0-9_]*)+",
    );
    let re_dot = re(&DOT, r"\.\s*([A-Za-z_][A-Za-z0-9_]*)\s*\(");
    let ids: BTreeSet<String> = re_id
        .find_iter(text)
        .filter(|m| !text[..m.start()].trim_end().ends_with('.'))
        .map(|m| m.as_str().to_string())
        .collect();
    // identifiers that stand alone: not the later segment of a path
    let bare = re_id
        .find_iter(text)
        .filter(|m| {
            let before = text[..m.start()].trim_end();
            !before.ends_with('.') && !before.ends_with("::")
        })
        .map(|m| m.as_str().to_string())
        .collect();
    let mut paths = BTreeSet::new();
    for chain in re_chain.find_iter(text) {
        let segs: Vec<&str> = re_id
            .find_iter(chain.as_str())
            .map(|m| m.as_str())
            .collect();
        for w in segs.windows(2) {
            paths.insert(format!("{}::{}", w[0], w[1]));
        }
    }
    let dots = re_dot
        .captures_iter(text)
        .map(|c| c[1].to_string())
        .collect();
    (ids, bare, paths, dots)
}

/// One symbol as the reference search sees it.
struct Target {
    id: String,
    name: String,
    kind: Kind,
    language: Language,
    /// The last segment of the name (`c` of `a::b::c`).
    short: String,
    /// The segment before it (`b`): the type of a method, or the module of a function.
    owner: String,
    /// Everything before the last segment, with the separator (`a::b::`); empty for a
    /// one-segment name.
    scope: String,
    /// The class the symbol is a member of (`member_of`), if any.
    class: Option<String>,
}

/// What is needed to find the references of many texts in one graph: built once, used for
/// every text (a Git import asks for thousands).
/// Method names of the standard library's everyday types (`Option`, `Result`, `Vec`,
/// `String`, maps, iterators, futures; Python's `str`, `list`, `dict`). A call written
/// `x.map(…)` says nothing about a method of this project that happens to be named `map`.
const STD_METHODS: &[&str] = &[
    "all",
    "and_then",
    "any",
    "append",
    "as_bytes",
    "as_deref",
    "as_mut",
    "as_ref",
    "as_str",
    "await",
    "borrow",
    "chain",
    "chars",
    "clear",
    "clone",
    "cloned",
    "close",
    "cmp",
    "collect",
    "contains",
    "contains_key",
    "copied",
    "copy",
    "count",
    "decode",
    "default",
    "drain",
    "encode",
    "ends_with",
    "entry",
    "enumerate",
    "eq",
    "err",
    "expect",
    "extend",
    "filter",
    "filter_map",
    "find",
    "first",
    "flat_map",
    "flatten",
    "flush",
    "fold",
    "format",
    "from",
    "get",
    "get_mut",
    "get_or_insert_with",
    "hash",
    "index",
    "insert",
    "into",
    "into_iter",
    "is_empty",
    "is_err",
    "is_none",
    "is_ok",
    "is_some",
    "items",
    "iter",
    "iter_mut",
    "join",
    "keys",
    "last",
    "len",
    "lines",
    "lock",
    "lower",
    "map",
    "map_err",
    "max",
    "min",
    "new",
    "next",
    "ok",
    "ok_or",
    "ok_or_else",
    "or_else",
    "parse",
    "pop",
    "push",
    "push_str",
    "read",
    "recv",
    "remove",
    "replace",
    "retain",
    "rev",
    "send",
    "skip",
    "sort",
    "sort_by",
    "split",
    "starts_with",
    "strip",
    "sum",
    "take",
    "then",
    "to_owned",
    "to_string",
    "to_vec",
    "trim",
    "truncate",
    "unwrap",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_or_else",
    "update",
    "upper",
    "values",
    "with_capacity",
    "write",
    "zip",
];

pub struct RefIndex {
    targets: Vec<Target>,
    by_id: BTreeMap<String, usize>,
    /// How many qualified names of a language end in a given segment.
    qualified_short: BTreeMap<(Language, String), usize>,
    /// How many names of a language end in a given segment.
    any_short: BTreeMap<(Language, String), usize>,
}

fn split_name(name: &str) -> (String, String, String) {
    let sep = if name.contains("::") {
        "::"
    } else if name.contains('.') {
        "."
    } else {
        return (name.to_string(), String::new(), String::new());
    };
    let (head, short) = name.rsplit_once(sep).unwrap_or(("", name));
    let owner = head.rsplit(sep).next().unwrap_or("");
    (short.to_string(), owner.to_string(), format!("{head}{sep}"))
}

impl RefIndex {
    pub fn new(g: &CodeGraph) -> RefIndex {
        let class_of: BTreeMap<&str, &str> = g
            .edges
            .iter()
            .filter(|e| e.kind == CodeEdgeKind::MemberOf)
            .map(|e| (e.from.as_str(), e.to.as_str()))
            .collect();
        let mut ix = RefIndex {
            targets: Vec::with_capacity(g.symbols.len()),
            by_id: BTreeMap::new(),
            qualified_short: BTreeMap::new(),
            any_short: BTreeMap::new(),
        };
        for s in g.symbols.values() {
            let (short, owner, scope) = split_name(&s.display_name);
            if s.kind != Kind::Module {
                if !scope.is_empty() {
                    *ix.qualified_short
                        .entry((s.language, short.clone()))
                        .or_default() += 1;
                }
                *ix.any_short.entry((s.language, short.clone())).or_default() += 1;
            }
            ix.by_id.insert(s.id.clone(), ix.targets.len());
            ix.targets.push(Target {
                id: s.id.clone(),
                name: s.display_name.clone(),
                kind: s.kind,
                language: s.language,
                short,
                owner,
                scope,
                class: class_of.get(s.id.as_str()).map(|c| c.to_string()),
            });
        }
        ix
    }

    /// References from `text` (signature + body of symbol `self_id`) to other symbols.
    ///
    /// A one-segment name is found as an identifier. A qualified name (`Type::method`,
    /// `module::function`, `package::module::Type`) is found when the text writes its last
    /// two segments as a path, calls its last segment with a dot and no other qualified
    /// name ends the same way, names it bare from inside the same module (or the same type,
    /// with `Self::`), or, for a type, names it bare and no other name ends the same way.
    /// A file kept whole refers to the other whole files it names by path, or imports by
    /// relative path.
    pub fn references(
        &self,
        self_id: &str,
        language: Language,
        text: &str,
    ) -> Vec<(String, CodeEdgeKind)> {
        let me = self.by_id.get(self_id).map(|i| &self.targets[*i]);
        if me.is_some_and(|m| m.kind == Kind::Module) || !language.is_decomposed() {
            return self.whole_file_references(self_id, me.map(|m| m.name.as_str()), text);
        }
        let clean = strip_noise(language, text);
        let (ids, bare, paths, dots) = tokens(&clean);
        let my_class = me.and_then(|m| m.class.as_deref());
        let my_class_short = my_class
            .and_then(|c| self.by_id.get(c))
            .map(|i| self.targets[*i].short.as_str());
        let my_name = me.map(|m| m.name.as_str()).unwrap_or("");
        let mut out = Vec::new();
        for s in &self.targets {
            if s.language != language
                || s.id == self_id
                || s.kind == Kind::Test
                || s.kind == Kind::Module
            {
                continue;
            }
            let hit = if s.scope.is_empty() {
                ids.contains(&s.name)
            } else {
                let short = &s.short;
                let same_class = match (&s.class, my_class) {
                    (Some(a), Some(b)) => a == b,
                    (None, Some(_)) => Some(s.owner.as_str()) == my_class_short,
                    _ => false,
                };
                let qualified = paths.contains(&format!("{}::{short}", s.owner))
                    || (same_class
                        && (paths.contains(&format!("Self::{short}"))
                            || paths.contains(&format!("self::{short}"))));
                // `x.method()`: only a method, only when no other name ends the same way,
                // and never a name the standard library's own types answer to
                let is_method =
                    s.class.is_some() || s.owner.starts_with(|c: char| c.is_ascii_uppercase());
                let unique_dot = is_method
                    && dots.contains(short)
                    && !STD_METHODS.contains(&short.as_str())
                    && self.qualified_short.get(&(language, short.clone())) == Some(&1);
                // a function or type of the module this text is in (or of a module above it)
                let same_scope =
                    s.class.is_none() && my_name.starts_with(&s.scope) && bare.contains(short);
                let unique_type = s.kind.is_type()
                    && language == Language::Rust
                    && short.starts_with(|c: char| c.is_ascii_uppercase())
                    && self.any_short.get(&(language, short.clone())) == Some(&1)
                    && ids.contains(short);
                qualified || unique_dot || same_scope || unique_type
            };
            if hit {
                let kind = if s.kind.is_type() {
                    CodeEdgeKind::DependsOn
                } else {
                    CodeEdgeKind::Calls
                };
                out.push((s.id.clone(), kind));
            }
        }
        out.sort();
        out
    }

    fn whole_file_references(
        &self,
        self_id: &str,
        my_path: Option<&str>,
        text: &str,
    ) -> Vec<(String, CodeEdgeKind)> {
        static IMPORT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let import = re(
            &IMPORT,
            r#"(?:from|import|require\()\s*["'](\.{1,2}/[^"']+)["']"#,
        );
        let dir = my_path
            .and_then(|p| p.rsplit_once('/'))
            .map(|x| x.0)
            .unwrap_or("");
        let mut wanted: BTreeSet<String> = BTreeSet::new();
        for c in import.captures_iter(text) {
            let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
            for seg in c[1].split('/') {
                match seg {
                    "" | "." => {}
                    ".." => {
                        parts.pop();
                    }
                    s => parts.push(s),
                }
            }
            let joined = parts.join("/");
            for suffix in ["", ".ts", ".tsx", ".js", ".mjs", "/index.ts", "/index.tsx"] {
                wanted.insert(format!("{joined}{suffix}"));
            }
        }
        let mut out = Vec::new();
        for s in &self.targets {
            if s.kind != Kind::Module || s.id == self_id {
                continue;
            }
            if wanted.contains(&s.name) || (s.name.contains('/') && text.contains(&s.name)) {
                out.push((s.id.clone(), CodeEdgeKind::DependsOn));
            }
        }
        out.sort();
        out
    }
}

/// References from `text` (signature + body of symbol `self_id`) to other symbols. For many
/// texts of one graph, build a [`RefIndex`] once.
pub fn references(
    g: &CodeGraph,
    self_id: &str,
    language: Language,
    text: &str,
) -> Vec<(String, CodeEdgeKind)> {
    RefIndex::new(g).references(self_id, language, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::CodeSymbol;
    use crate::model::Visibility;

    fn sym(g: &mut CodeGraph, id: &str, name: &str, kind: Kind) {
        g.symbols.insert(
            id.into(),
            CodeSymbol {
                id: id.into(),
                display_name: name.into(),
                kind,
                language: Language::Rust,
                visibility: Visibility::Public,
                tags: vec![],
                version: "v".into(),
            },
        );
    }

    #[test]
    fn infers_calls_and_types() {
        let mut g = CodeGraph::default();
        sym(&mut g, "vc", "verify_credentials", Kind::Function);
        sym(&mut g, "vp", "verify_password", Kind::Function);
        sym(&mut g, "fu", "UserStore::find_user", Kind::Function);
        sym(&mut g, "us", "UserStore", Kind::Class);
        sym(&mut g, "ar", "AuthResult", Kind::Enum);
        sym(&mut g, "hp", "hash_password", Kind::Function);
        let text = "(store: &UserStore) -> AuthResult\nmatch store.find_user(u) { Some(x) if verify_password(p, &x.h) => 1, _ => AuthResult::InvalidCredentials }\n// hash_password mentioned in a comment\nlet s = \"hash_password\";";
        let r = references(&g, "vc", Language::Rust, text);
        let ids: Vec<&str> = r.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(ids, vec!["ar", "fu", "us", "vp"]);
        assert!(r.contains(&("us".into(), CodeEdgeKind::DependsOn)));
        assert!(r.contains(&("vp".into(), CodeEdgeKind::Calls)));
    }

    /// Names qualified by package and module (a workspace import): a function finds its
    /// neighbours in the same module by their bare names, another module's function by the
    /// last two segments of its path, a uniquely named type by its bare name, and a method
    /// by `Type::method`, `Self::method` or a dot call nothing else could mean.
    #[test]
    fn qualified_names_are_found_by_module_path_and_type() {
        let mut g = CodeGraph::default();
        sym(&mut g, "a", "pkg::files::render", Kind::Function);
        sym(&mut g, "b", "pkg::files::short_name", Kind::Function);
        sym(&mut g, "c", "pkg::other::short_name", Kind::Function);
        sym(&mut g, "d", "pkg::model::Manifest", Kind::Class);
        sym(&mut g, "e", "pkg::model::Manifest::load", Kind::Function);
        sym(&mut g, "f", "pkg::model::Manifest::save", Kind::Function);
        sym(&mut g, "h", "pkg::queue::Store::enqueue", Kind::Function);
        sym(&mut g, "t", "pkg::files::tests::renders", Kind::Test);
        for (from, to) in [("e", "d"), ("f", "d")] {
            g.edges.push(crate::graph::CodeEdge {
                from: from.into(),
                to: to.into(),
                kind: CodeEdgeKind::MemberOf,
                pinned_version: None,
            });
        }
        let refs = |id: &str, text: &str| -> Vec<String> {
            references(&g, id, Language::Rust, text)
                .into_iter()
                .map(|x| x.0)
                .collect()
        };
        // the same module: bare names; `pkg::other::short_name` is not meant
        assert_eq!(refs("a", "short_name(x)"), vec!["b"]);
        // a test in a module below it reaches the module's functions
        assert_eq!(
            refs("t", "assert_eq!(render(), short_name(1))"),
            vec!["a", "b"]
        );
        // another module, by path (two segments or more)
        assert_eq!(refs("a", "other::short_name(x)"), vec!["c"]);
        assert_eq!(refs("h", "pkg::files::render(x)"), vec!["a"]);
        // a type nothing else is named like, and its methods by path, Self and dot
        assert_eq!(
            refs("a", "let m: Manifest = Manifest::load(dir);"),
            vec!["d", "e"]
        );
        assert_eq!(refs("e", "Self::save(&x)"), vec!["f"]);
        assert_eq!(refs("a", "store.enqueue(item)"), vec!["h"]);
        // a bare word that is only a method's name is not a call of the method
        assert_eq!(refs("a", "let save = 1; load(2)"), Vec::<String>::new());
    }

    /// Files kept whole refer to each other by repository path and by relative import.
    #[test]
    fn a_dot_call_names_only_a_method_and_never_a_standard_one() {
        let mut g = CodeGraph::default();
        let mut add = |name: &str, kind: Kind| {
            let id = name.replace("::", "-");
            g.symbols.insert(
                id.clone(),
                crate::graph::CodeSymbol {
                    id,
                    display_name: name.into(),
                    kind,
                    language: Language::Rust,
                    visibility: Default::default(),
                    tags: vec![],
                    version: "v".into(),
                },
            );
        };
        add("hub::store::Store", Kind::Class);
        add("hub::store::Store::enqueue", Kind::Function);
        add("hub::store::Store::map", Kind::Function);
        add("cli::files::collect", Kind::Function);
        add("hub::routes::open", Kind::Function);
        for m in ["enqueue", "map"] {
            g.edges.push(crate::graph::CodeEdge {
                from: format!("hub-store-Store-{m}"),
                to: "hub-store-Store".into(),
                kind: CodeEdgeKind::MemberOf,
                pinned_version: None,
            });
        }
        let ix = RefIndex::new(&g);
        let refs = ix.references(
            "hub-routes-open",
            Language::Rust,
            "() { let v: Vec<_> = xs.iter().map(|x| x).collect(); s.store.enqueue(v).await }",
        );
        let ids: Vec<&str> = refs.iter().map(|r| r.0.as_str()).collect();
        // the project's own method is found by its dot call
        assert!(ids.contains(&"hub-store-Store-enqueue"), "{ids:?}");
        // `.map()` and `.collect()` are the standard library's, and `collect` is no method
        assert!(!ids.contains(&"hub-store-Store-map"), "{ids:?}");
        assert!(!ids.contains(&"cli-files-collect"), "{ids:?}");
    }

    #[test]
    fn whole_files_refer_by_path_and_relative_import() {
        let mut g = CodeGraph::default();
        for (id, name) in [
            ("app", "app/src/App.tsx"),
            ("api", "app/src/lib/api.ts"),
            ("mk", "Makefile"),
            ("k8s", "scripts/k8s.sh"),
        ] {
            sym(&mut g, id, name, Kind::Module);
            g.symbols.get_mut(id).unwrap().language = Language::of_file(name).unwrap();
        }
        let r = references(
            &g,
            "app",
            Language::Typescript,
            "import { api } from \"./lib/api\";\nexport const x = 1;",
        );
        assert_eq!(r, vec![("api".to_string(), CodeEdgeKind::DependsOn)]);
        let r = references(&g, "mk", Language::Makefile, "up:\n\tscripts/k8s.sh up\n");
        assert_eq!(r, vec![("k8s".to_string(), CodeEdgeKind::DependsOn)]);
    }
}

/// Token 3-gram shingles of a body (comments/strings stripped, identifiers kept).
pub fn shingles(language: Language, text: &str) -> BTreeSet<String> {
    let clean = strip_noise(language, text);
    let re = regex::Regex::new(r"[A-Za-z_][A-Za-z0-9_]*|\d+|[^\sA-Za-z0-9_]").unwrap();
    let toks: Vec<&str> = re.find_iter(&clean).map(|m| m.as_str()).collect();
    toks.windows(3).map(|w| w.join(" ")).collect()
}

/// Jaccard similarity of two shingle sets.
pub fn similarity(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    inter / union
}

#[cfg(test)]
mod near_tests {
    use super::*;
    #[test]
    fn near_duplicates_score_high() {
        let a = shingles(
            Language::Rust,
            "let x = parse(input);\nif x > 0 { x * 2 } else { 0 }",
        );
        let b = shingles(
            Language::Rust,
            "let x = parse(input);\nif x > 0 { x * 3 } else { 0 } // tweak",
        );
        let c = shingles(Language::Rust, "vec.iter().map(|v| v.len()).sum()");
        assert!(similarity(&a, &b) > 0.6);
        assert!(similarity(&a, &c) < 0.2);
    }
}
