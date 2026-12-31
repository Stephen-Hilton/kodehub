//! A first C4 layout of a repository, from its folders, manifests and doc comments (D-191).
//! Deterministic, no model: a person reviews it before anything is made of it.
//!
//! A package (a folder with a manifest) is a container. In it, a source folder or a single
//! source file is a component; files that start the program, pages and styles go to one
//! named after the container, manifests and build settings to its configuration.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{json, Value};

const MANIFESTS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "setup.py",
    "go.mod",
];
/// The settings of a package: not a name a source file can have.
const SETTINGS: &str = "*";
/// The documents beside a package's code.
const DOCUMENTS: &str = "?";
const ENTRY: &[&str] = &["lib", "main", "mod", "index", "app", "__init__", "__main__"];

/// `{name, description, files, containers: [{name, description, context, components:
/// [{name, description, files}]}]}`. `fallback` names what the repository does not.
pub fn propose(root: &Path, units: &[Value], fallback: &str) -> Value {
    let mut files: BTreeMap<String, (usize, usize, String)> = BTreeMap::new();
    for u in units {
        let Some(f) = u["file"].as_str() else {
            continue;
        };
        let e = files.entry(f.to_string()).or_default();
        if u["kind"] == "test" {
            e.1 += 1
        } else {
            e.0 += 1
        }
        e.2 = u["language"].as_str().unwrap_or("text").to_string();
    }
    let about = readme(root);
    let mut packages: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    for f in files.keys() {
        let dir = package_of(root, f);
        let part = component_of(f.strip_prefix(&dir).unwrap_or(f).trim_start_matches('/'));
        let of_package = packages.entry(dir).or_default();
        of_package.entry(part).or_default().push(f.clone());
    }
    let title = title(fallback);
    let (mut seen_containers, mut seen_components) = (BTreeSet::new(), BTreeSet::new());
    let containers: Vec<Value> = packages
        .iter()
        .map(|(dir, parts)| {
            let last = dir.rsplit('/').next().unwrap_or_default();
            let base = if dir.is_empty() { fallback } else { last };
            let name = unused(&mut seen_containers, base, dir);
            let components: Vec<Value> = parts
                .iter()
                .map(|(part, list)| {
                    let wanted = match part.as_str() {
                        "" => name.clone(),
                        SETTINGS => format!("{name} configuration"),
                        DOCUMENTS => format!("{name} documents"),
                        p => p.to_string(),
                    };
                    let description = match part.as_str() {
                        SETTINGS => "Manifests and build settings.".to_string(),
                        DOCUMENTS => "The documents that come with it.".to_string(),
                        _ => {
                            // a folder is described by the file that opens it, if one does
                            let opens = |f: &String| {
                                let name = f.rsplit('/').next().unwrap_or(f);
                                let stem = name.split('.').next().unwrap_or(name);
                                ENTRY.contains(&stem.to_lowercase().as_str())
                            };
                            let (first, rest): (Vec<_>, Vec<_>) = list.iter().partition(|f| opens(f));
                            let mut docs = first.into_iter().chain(rest);
                            docs.find_map(|f| file_doc(root, f)).unwrap_or_default()
                        }
                    };
                    json!({"name": unused(&mut seen_components, &wanted, &name),
                           "description": description, "files": list})
                })
                .collect();
            let described = manifest_description(&root.join(dir));
            json!({"name": name, "context": title, "components": components,
                   "description": described.unwrap_or_else(|| if dir.is_empty() { String::new() } else { format!("The package in {dir}.") })})
        })
        .collect();
    let list: Vec<Value> = files
        .iter()
        .map(|(f, (code, tests, language))| json!({"file": f, "code": code, "tests": tests, "language": language}))
        .collect();
    json!({"name": title, "description": about, "files": list, "containers": containers})
}

/// A name no other node of its level has: names that differ only in case or punctuation
/// would be the same node.
fn unused(seen: &mut BTreeSet<String>, name: &str, within: &str) -> String {
    let key = |n: &str| {
        n.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("-")
    };
    let tries = [name.to_string(), format!("{within} {name}")];
    let more = (2..).map(|i| format!("{within} {name} {i}"));
    let found = tries
        .into_iter()
        .chain(more)
        .find(|n| !key(n).is_empty() && !seen.contains(&key(n)))
        .unwrap_or_default();
    seen.insert(key(&found));
    found
}

fn title(name: &str) -> String {
    let mut c = name.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => "Project".into(),
    }
}

/// The nearest folder above a file that has a manifest; the repository itself otherwise.
fn package_of(root: &Path, file: &str) -> String {
    let mut dir = file;
    while let Some((up, _)) = dir.rsplit_once('/') {
        if MANIFESTS.iter().any(|m| root.join(up).join(m).is_file()) {
            return up.to_string();
        }
        dir = up;
    }
    String::new()
}

/// Which component a file belongs to, by its path in its package: `""` is the container's
/// own, [`SETTINGS`] its settings.
fn component_of(rel: &str) -> String {
    let inside = ["src/", "lib/"]
        .iter()
        .find_map(|p| rel.strip_prefix(p))
        .unwrap_or(rel);
    let in_source = inside.len() < rel.len();
    let (dir, name) = inside.rsplit_once('/').unwrap_or(("", inside));
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let settings = name.starts_with('.')
        || matches!(
            ext,
            "json" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "lock"
        );
    let document = matches!(ext, "md" | "txt" | "rst" | "adoc")
        || [
            "license",
            "licence",
            "copying",
            "notice",
            "authors",
            "readme",
            "changelog",
        ]
        .contains(&name.to_lowercase().as_str());
    if document {
        return if in_source { "" } else { DOCUMENTS }.into();
    }
    if !in_source && (settings || (dir.is_empty() && (stem == "build" || stem.ends_with("config"))))
    {
        return SETTINGS.into();
    }
    if !dir.is_empty() {
        return dir.split('/').next().unwrap_or(dir).to_string();
    }
    if ENTRY.contains(&stem.to_lowercase().as_str()) || matches!(ext, "html" | "css" | "scss") {
        return String::new();
    }
    stem.to_string()
}

fn one_line(text: &str) -> Option<String> {
    let s = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // one or two sentences are enough: the rest is in the code
    let short: String = match s.char_indices().nth(240) {
        None => s,
        Some((i, _)) => match s[..i].rfind(". ") {
            Some(p) => s[..=p].to_string(),
            None => format!("{}…", s[..i].trim_end()),
        },
    };
    Some(short).filter(|s| s.len() > 3)
}

/// What a file says about itself in its first comment.
fn file_doc(root: &Path, file: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join(file)).ok()?;
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let text = match text.strip_prefix("#!") {
        Some(t) if !t.starts_with('[') => t.split_once('\n')?.1.trim_start(),
        _ => text,
    };
    for quote in ["\"\"\"", "'''"] {
        if let Some(t) = text.strip_prefix(quote) {
            return one_line(t.split(quote).next()?.split("\n\n").next()?);
        }
    }
    if let Some(t) = text.strip_prefix("/*") {
        let body = t.split("*/").next()?;
        let lines: Vec<&str> = body
            .lines()
            .map(|l| l.trim().trim_start_matches('*').trim())
            .skip_while(|l| l.is_empty())
            .take_while(|l| !l.is_empty() && !l.starts_with('@'))
            .collect();
        return one_line(&lines.join(" "));
    }
    if text.starts_with("#[") || text.starts_with("#!") {
        return None;
    }
    let mark = ["//!", "//", "#"]
        .into_iter()
        .find(|m| text.starts_with(m))?;
    let lines: Vec<&str> = text
        .lines()
        .map_while(|l| l.trim().strip_prefix(mark))
        .map(str::trim)
        .take_while(|l| !l.is_empty() && !l.starts_with('['))
        .collect();
    let doc = one_line(&lines.join(" "))?;
    let low = doc.to_lowercase();
    let legal = low.contains("copyright") || low.contains("license") || low.contains("eslint");
    (!legal).then_some(doc)
}

fn manifest_description(dir: &Path) -> Option<String> {
    if let Ok(t) = std::fs::read_to_string(dir.join("package.json")) {
        if let Some(d) = serde_json::from_str::<Value>(&t).ok()?["description"].as_str() {
            return one_line(d);
        }
    }
    for (file, table) in [("Cargo.toml", "package"), ("pyproject.toml", "project")] {
        if let Ok(t) = std::fs::read_to_string(dir.join(file)) {
            let v: toml::Value = toml::from_str(&t).ok()?;
            let d = v.get(table).and_then(|p| p.get("description"));
            if let Some(d) = d.and_then(toml::Value::as_str) {
                return one_line(d);
            }
        }
    }
    None
}

/// The first paragraph of the README that is text.
fn readme(root: &Path) -> String {
    let text = ["README.md", "readme.md", "Readme.md", "README"]
        .iter()
        .find_map(|f| std::fs::read_to_string(root.join(f)).ok())
        .unwrap_or_default();
    text.replace("\r\n", "\n")
        .split("\n\n")
        .map(str::trim)
        .find(|p| p.starts_with(|c: char| c.is_alphanumeric() || c == '*' || c == '`'))
        .and_then(|p| one_line(&p.replace(['*', '`'], "")))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_are_containers_and_source_files_are_components() {
        let t = tempfile::tempdir().unwrap();
        let w = |p: &str, s: &str| {
            let p = t.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        w(
            "README.md",
            "# Demo\n\n![x](y.png)\n\nDemo **does** things.\nWell.\n\nMore.",
        );
        w("package.json", "{\"name\": \"demo\"}");
        w("index.html", "<p>");
        w("src/main.js", "// Copyright me\n");
        w("vite.config.js", "x");
        w(
            "native/Cargo.toml",
            "[package]\nname = \"demo\"\ndescription = \"The core.\"\n",
        );
        w("native/build.rs", "fn main() {}");
        w("native/src/lib.rs", "//! Commands.\n//!\n//! More.\n");
        w("native/src/disk.rs", "//! Reads\n//! disks.\n");
        w("native/src/os/mac.rs", "/* Mac only. */");
        w("native/src/os/mod.rs", "//! Each system.");
        w("native/src/config.rs", "#![allow(x)]\nfn a() {}");
        w("native/src/native.rs", "");
        let units: Vec<Value> = [
            "index.html",
            "package.json",
            "src/main.js",
            "vite.config.js",
            "native/Cargo.toml",
            "native/build.rs",
            "native/src/lib.rs",
            "native/src/disk.rs",
            "native/src/os/mod.rs",
            "native/src/config.rs",
            "native/src/os/mac.rs",
            "native/src/native.rs",
        ]
        .iter()
        .map(|f| json!({"file": f, "kind": "module", "language": "rust"}))
        .collect();
        let v = propose(t.path(), &units, "demo");
        assert_eq!(v["description"], "Demo does things. Well.");
        let got: Vec<String> = v["containers"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|c| {
                c["components"].as_array().unwrap().iter().map(|k| {
                    format!(
                        "{} / {} / {} / {}",
                        c["name"].as_str().unwrap(),
                        k["name"].as_str().unwrap(),
                        k["description"].as_str().unwrap(),
                        k["files"].as_array().unwrap().len()
                    )
                })
            })
            .collect();
        assert_eq!(
            got,
            [
                "demo / demo /  / 2",
                "demo / demo configuration / Manifests and build settings. / 2",
                "native / native / Commands. / 1",
                "native / native configuration / Manifests and build settings. / 2",
                "native / config /  / 1",
                "native / disk / Reads disks. / 1",
                "native / native native /  / 1",
                "native / os / Each system. / 2",
            ]
        );
        assert_eq!(v["containers"][1]["description"], "The core.");
    }
}
