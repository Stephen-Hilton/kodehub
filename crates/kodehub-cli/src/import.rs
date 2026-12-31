//! One-time import of an existing repository (v0.1 spec §13.1), run on the customer's side
//! (build spec C-19: Kodehub's servers never reach into Git).
//!
//! The CLI reads a directory, or clones a repository into a temporary one, and parses it into
//! code units: functions, classes (structs, enums, traits), methods and modules, not files,
//! with the references between them. Rust is parsed with `syn` (bodies sliced from the
//! original source by span), Python with the standard `ast` module; other languages become
//! one opaque module unit per file, marked not decomposed. The units go to the hub through
//! its API; the hub stages them and its import agent maps them onto the C4 graph.
//! Deterministic, no LLM.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use kodehub_core::model::Language;
use serde_json::{json, Value};
use syn::spanned::Spanned;

fn run(cmd: &mut std::process::Command) -> Result<String> {
    let out = cmd
        .output()
        .with_context(|| format!("cannot run {:?}", cmd.get_program()))?;
    if !out.status.success() {
        bail!(
            "{:?} failed: {}",
            cmd.get_program(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Read a repository into code units. `source` is a directory on this machine, or anything
/// `git clone` accepts (the machine's own Git credentials are used; none pass through the
/// hub). The answer is what the hub's `POST /api/git/import` takes.
pub fn scan(source: &str, reference: Option<&str>) -> Result<Value> {
    let local = Path::new(source);
    if local.is_dir() {
        let commit = crate::sync::git_out(local, &["rev-parse", "HEAD"])
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let t = read_tree(local)?;
        let name = local.canonicalize().unwrap_or(local.into());
        let name = name.file_name().unwrap_or_default().to_string_lossy();
        let layout = crate::layout::propose(local, &t.units, &name);
        let url = format!(
            "file://{}",
            local.canonicalize().unwrap_or(local.into()).display()
        );
        return Ok(
            json!({"repo_url": url, "commit": commit, "summary": summarize(&t.units),
                         "layout": layout, "units": t.units, "files": t.files, "left_out": t.left_out}),
        );
    }
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("repo");
    let mut args = vec!["clone", "--depth", "1", "--quiet"];
    if let Some(r) = reference.filter(|r| !r.is_empty()) {
        args.extend(["--branch", r]);
    }
    let dir_s = dir.display().to_string();
    args.extend([source, dir_s.as_str()]);
    crate::sync::git_out(tmp.path(), &args)?;
    let commit = crate::sync::git_out(&dir, &["rev-parse", "HEAD"])?
        .trim()
        .to_string();
    let t = read_tree(&dir)?;
    let layout = crate::layout::propose(&dir, &t.units, repository_name(source));
    Ok(
        json!({"repo_url": source, "commit": commit, "summary": summarize(&t.units),
              "layout": layout, "units": t.units, "files": t.files, "left_out": t.left_out}),
    )
}

/// Clone a repository into a temporary folder, read it into code units and propose a layout:
/// the job of the hub's one-off `repository` container (D-191). Only files are read: no code
/// of the repository runs, no hook, no submodule, and a link is not followed. `url` is
/// `https` (or `file`, on a hub set up to allow it); a token goes to Git through the
/// environment, never on a command line or in the answer.
pub fn read_remote(url: &str, reference: Option<&str>, token: Option<&str>) -> Result<Value> {
    let scheme = url.split("://").next().unwrap_or_default();
    if !matches!(scheme, "https" | "file") {
        bail!("only https addresses are read");
    }
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("repo");
    let mut c = crate::sync::git_cmd(tmp.path());
    c.env("GIT_ALLOW_PROTOCOL", scheme)
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .args(["-c", "core.symlinks=false", "-c", "credential.helper="]);
    if let Some(t) = token.filter(|t| !t.is_empty()) {
        c.env("KODEHUB_GIT_TOKEN", t).args([
            "-c",
            "credential.helper=!f() { echo username=x-access-token; echo \"password=$KODEHUB_GIT_TOKEN\"; }; f",
        ]);
    }
    c.args(["clone", "--depth", "1", "--no-tags", "--quiet"]);
    if let Some(r) = reference.filter(|r| !r.is_empty()) {
        if r.starts_with('-') {
            bail!("`{r}` is not a branch or tag");
        }
        c.args(["--branch", r]);
    }
    let out = c
        .arg("--")
        .arg(url)
        .arg(&dir)
        .output()
        .context("cannot run `git`")?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let low = said.to_lowercase();
        if low.contains("could not read username")
            || low.contains("authentication failed")
            || low.contains("not found")
            || low.contains("403")
        {
            bail!("no repository can be read at that address. Check it; if the repository is private, give an access token that may read it.");
        }
        let line = said.lines().rfind(|l| !l.trim().is_empty());
        bail!(
            "Git could not read it: {}",
            line.unwrap_or("no reason given")
        );
    }
    let commit = crate::sync::git_out(&dir, &["rev-parse", "HEAD"])?;
    let t = read_tree(&dir)?;
    if t.units.is_empty() {
        bail!("there is no code in it that Kodehub can read");
    }
    let layout = crate::layout::propose(&dir, &t.units, repository_name(url));
    Ok(
        json!({"repo_url": url, "commit": commit.trim(), "summary": summarize(&t.units),
              "layout": layout, "units": t.units, "files": t.files, "left_out": t.left_out}),
    )
}

/// `name` of `https://github.com/owner/name.git`.
fn repository_name(url: &str) -> &str {
    url.trim_end_matches('/')
        .trim_end_matches(".git")
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("project")
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>, base: &Path) -> Result<()> {
    let mut ents: Vec<_> = std::fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
    ents.sort_by_key(|e| e.file_name());
    for e in ents {
        let name = e.file_name().to_string_lossy().to_string();
        if matches!(
            name.as_str(),
            ".git"
                | ".hg"
                | ".svn"
                | ".DS_Store"
                | ".kodehub"
                | "target"
                | "node_modules"
                | "__pycache__"
                | "venv"
                | ".venv"
                | "dist"
                | "build"
        ) {
            continue;
        }
        let p = e.path();
        if e.file_type()?.is_dir() {
            walk(&p, out, base)?;
        } else {
            out.push(p.strip_prefix(base)?.to_path_buf());
        }
    }
    Ok(())
}

/// The Git modes of what is kept: a file, a program, a link.
const FILE: &str = "100644";
const PROGRAM: &str = "100755";
const LINK: &str = "120000";
const SUBMODULE: &str = "160000";

/// The files of a repository and their Git modes: what Git tracks when `root` is a Git work
/// tree, and what it would track (so build output, dependencies and local files that are
/// ignored never come in), otherwise every file below it outside the usual build and
/// dependency folders. A file of secrets (`.env`) comes in only when Git tracks it.
fn repository_files(root: &Path, left: &mut Vec<Value>) -> Result<Vec<(PathBuf, String)>> {
    let mut files: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut loose = Vec::new();
    let listed = root.join(".git").exists().then(|| {
        let tracked = crate::sync::git_out(root, &["ls-files", "-z", "--stage"])?;
        let others = ["ls-files", "-z", "--others", "--exclude-standard"];
        Ok::<_, anyhow::Error>((tracked, crate::sync::git_out(root, &others)?))
    });
    if let Some(Ok((tracked, others))) = &listed {
        for l in tracked.split('\0') {
            // `<mode> <object> <stage>\t<path>`
            if let Some((facts, path)) = l.split_once('\t') {
                let mode = facts.split(' ').next().unwrap_or(FILE);
                files.insert(path.into(), mode.into());
            }
        }
        loose.extend(
            others
                .split('\0')
                .filter(|f| !f.is_empty())
                .map(PathBuf::from),
        );
    }
    if files.is_empty() && loose.is_empty() {
        walk(root, &mut loose, root)?;
    }
    for f in loose {
        let name = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let example = [".example", ".sample", ".template"]
            .iter()
            .any(|x| name.ends_with(x));
        if name.starts_with(".env") && !example {
            left.push(json!({"path": f, "why": "it may hold secrets, and Git does not track it"}));
            continue;
        }
        let Ok(m) = std::fs::symlink_metadata(root.join(&f)) else {
            continue;
        };
        #[cfg(unix)]
        let runs = std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o100 != 0;
        #[cfg(not(unix))]
        let runs = false;
        let mode = if m.file_type().is_symlink() {
            LINK
        } else if runs {
            PROGRAM
        } else {
            FILE
        };
        files.insert(f, mode.into());
    }
    Ok(files.into_iter().collect())
}

/// A text larger than this is kept with the project but is no node (H-3: large files do not
/// go into the graph as text).
const MAX_WHOLE_FILE: usize = 512 * 1024;

/// The most a repository's files may hold together: they travel in one message.
const MAX_REPOSITORY: usize = 100 * 1024 * 1024;

/// A repository as it is read: its code units, and every file as it is.
pub struct Tree {
    pub units: Vec<Value>,
    /// `{path, mode, text | base64, module, language, spans}`: the whole file, and where each unit is in it.
    pub files: Vec<Value>,
    /// `{path, why}`: what could not be taken.
    pub left_out: Vec<Value>,
}

/// Parse a checked-out tree into code units.
pub fn parse_tree(root: &Path) -> Result<Vec<Value>> {
    Ok(read_tree(root)?.units)
}

/// Read a checked-out tree: every file of it, and the code units in them.
pub fn read_tree(root: &Path) -> Result<Tree> {
    let mut left_out = Vec::new();
    let mut files: Vec<(String, String, Vec<u8>)> = Vec::new();
    let mut total = 0;
    for (f, mode) in repository_files(root, &mut left_out)? {
        let rel = f.to_string_lossy().to_string();
        if mode == SUBMODULE {
            left_out.push(json!({"path": rel, "why": "a submodule is a repository of its own"}));
            continue;
        }
        let at = root.join(&f);
        let Ok(meta) = std::fs::symlink_metadata(&at) else {
            continue; // deleted in the work tree
        };
        let bytes = if meta.file_type().is_symlink() {
            // a link is kept as the name it holds, never followed
            std::fs::read_link(&at)?
                .to_string_lossy()
                .to_string()
                .into_bytes()
        } else if meta.is_file() {
            total += meta.len() as usize;
            if total > MAX_REPOSITORY {
                bail!(
                    "the files of this repository are larger than {} MB together, which is the most Kodehub brings in",
                    MAX_REPOSITORY / 1024 / 1024
                );
            }
            std::fs::read(&at).with_context(|| format!("cannot read {rel}"))?
        } else {
            continue;
        };
        if bytes.starts_with(b"version https://git-lfs") {
            left_out.push(json!({"path": rel, "why": "its content is in Git LFS; only the pointer to it came in"}));
        }
        files.push((rel, mode, bytes));
    }
    // a repository of several Cargo packages (a workspace) names every Rust unit with its
    // package first, since two packages may each have a `main` or a `Client`
    let mut packages = std::collections::BTreeSet::new();
    for (f, ..) in files.iter().filter(|f| f.0.ends_with(".rs")) {
        packages.insert(rust_package(root, Path::new(f)).0);
    }
    let qualify = packages.len() > 1;
    let mut units = Vec::new();
    let mut py_files = Vec::new();
    let mut modules: BTreeMap<String, (String, &str)> = BTreeMap::new();
    let mut whole_names = std::collections::BTreeSet::new();
    // a file kept whole is a node named by its path: it must be able to be a key, its own
    let mut names_a_node = |rel: &str| {
        let key: String = rel
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "_-.".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        rel.len() <= 180 && whole_names.insert(key)
    };
    for (rel, mode, bytes) in &files {
        let Some(src) = std::str::from_utf8(bytes)
            .ok()
            .filter(|s| !s.contains('\0'))
        else {
            continue;
        };
        if mode == LINK || src.trim().is_empty() || src.len() > MAX_WHOLE_FILE {
            continue;
        }
        let language = Language::of_file(rel).unwrap_or(Language::Text);
        match language {
            Language::Rust => {
                let (package, package_dir) = rust_package(root, Path::new(rel));
                let module = rust_module(rel, &package_dir);
                let prefix = qualify.then(|| package.replace('-', "_"));
                let full: Vec<&str> = prefix
                    .iter()
                    .map(String::as_str)
                    .chain([module.as_str()])
                    .filter(|p| !p.is_empty())
                    .collect();
                modules.insert(rel.clone(), (full.join("::"), "rust"));
                match parse_rust_in(rel, src, &package, &module, prefix.as_deref()) {
                    Ok(u) if !u.is_empty() => units.extend(u),
                    // no function or type in it (or it is not Rust as the parser knows it)
                    _ if names_a_node(rel) => units.push(opaque(rel, language, src)),
                    _ => {}
                }
            }
            Language::Python => {
                let module = rel.trim_end_matches(".py").replace('/', ".");
                let module = module.trim_end_matches(".__init__").to_string();
                modules.insert(rel.clone(), (module, "python"));
                py_files.push(rel.clone())
            }
            _ if names_a_node(rel) => units.push(opaque(rel, language, src)),
            _ => {}
        }
    }
    if !py_files.is_empty() {
        units.extend(parse_python(root, &py_files)?);
    }
    unique_ids(&mut units);
    resolve_members(&mut units);
    link_whole_files(&mut units);
    if !qualify {
        // one package: its units keep their short names, and are told apart from a Python
        // unit of the same name by an id that starts with the package (`demo::double`)
        for u in units.iter_mut() {
            if u["language"] == "rust" && u["decomposed"] == true {
                u["id"] = json!(format!(
                    "{}::{}",
                    u["package"].as_str().unwrap_or(""),
                    u["name"].as_str().unwrap_or("")
                ));
            }
        }
    }
    // where each unit is goes with its file
    let mut spans: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for u in units.iter_mut() {
        let id = u["id"].clone();
        let file = u["file"].as_str().unwrap_or_default().to_string();
        let Some(mut at) = u.as_object_mut().and_then(|o| o.remove("at")) else {
            continue;
        };
        at["node"] = id;
        spans.entry(file).or_default().push(at);
    }
    let files = files
        .into_iter()
        .map(|(path, mode, bytes)| {
            let mut spans = spans.remove(&path).unwrap_or_default();
            spans.sort_by_key(|s| s["start"].as_u64());
            let mut f = json!({"path": path, "mode": mode, "spans": spans});
            if let Some((module, language)) = modules.get(&path) {
                f["module"] = json!(module);
                f["language"] = json!(language);
            }
            match String::from_utf8(bytes) {
                Ok(t) if !t.contains('\0') => f["text"] = json!(t),
                Ok(t) => f["base64"] = json!(b64(t.as_bytes())),
                Err(e) => f["base64"] = json!(b64(e.as_bytes())),
            }
            f
        })
        .collect();
    Ok(Tree {
        units,
        files,
        left_out,
    })
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn opaque(rel: &str, language: Language, src: &str) -> Value {
    json!({"id": rel.to_string(), "language": language.as_str(), "kind": "module", "name": rel,
           "file": rel, "decomposed": false, "body": src, "signature": "", "references": [],
           "at": {"start": 0, "end": src.len()}})
}

/// No two units share an id: a later unit with a name already taken (two `impl` blocks
/// giving one type the same method name, or two definitions behind different `cfg`s) is
/// named after the trait it implements, and failing that numbered.
fn unique_ids(units: &mut [Value]) {
    let mut seen = std::collections::BTreeSet::new();
    for u in units.iter_mut() {
        let id = u["id"].as_str().unwrap_or("").to_string();
        if seen.insert(id.clone()) {
            continue;
        }
        let mut candidates = Vec::new();
        if let (Some(t), Some((head, last))) = (u["trait"].as_str(), id.rsplit_once("::")) {
            candidates.push(format!("{head}::{t}::{last}"));
        }
        let base = candidates.first().cloned().unwrap_or_else(|| id.clone());
        let mut n = 2;
        let new = loop {
            let c = candidates.pop().unwrap_or_else(|| {
                n += 1;
                format!("{base}_{}", n - 1)
            });
            if seen.insert(c.clone()) {
                break c;
            }
        };
        u["id"] = json!(new);
        u["name"] = json!(new);
    }
}

/// A method names the type it belongs to (`member_of`, the type's unit id) when that type
/// is defined in the repository: in the same module first, otherwise the only type of that
/// name in the package.
fn resolve_members(units: &mut [Value]) {
    let mut types: BTreeMap<(String, String), Vec<(String, String)>> = BTreeMap::new();
    for u in units.iter() {
        if matches!(u["kind"].as_str(), Some("class" | "enum" | "trait")) && u["language"] == "rust"
        {
            let id = u["id"].as_str().unwrap_or("").to_string();
            let short = id.rsplit("::").next().unwrap_or(&id).to_string();
            types
                .entry((u["package"].as_str().unwrap_or("").to_string(), short))
                .or_default()
                .push((u["module"].as_str().unwrap_or("").to_string(), id));
        }
    }
    for u in units.iter_mut() {
        let Some(ty) = u["member_of_type"].as_str().map(str::to_string) else {
            continue;
        };
        let key = (u["package"].as_str().unwrap_or("").to_string(), ty);
        let module = u["module"].as_str().unwrap_or("");
        let found = types.get(&key).and_then(|c| {
            c.iter()
                .find(|(m, _)| m == module)
                .or(if c.len() == 1 { c.first() } else { None })
                .map(|(_, id)| id.clone())
        });
        u["member_of"] = json!(found);
    }
}

/// What a file kept whole refers to among the other whole files: a TypeScript or JavaScript
/// file names the files it imports by relative path, and any file names another by its path
/// in the repository (a Makefile that runs `scripts/k8s.sh`, a manifest that names a
/// Dockerfile). These become `depends_on` edges.
fn link_whole_files(units: &mut [Value]) {
    let paths: Vec<String> = units
        .iter()
        .filter(|u| u["kind"] == "module")
        .filter_map(|u| u["id"].as_str().map(str::to_string))
        .collect();
    let known: std::collections::BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    let import = regex::Regex::new(r#"(?:from|import|require\()\s*["'](\.{1,2}/[^"']+)["']"#)
        .expect("a valid pattern");
    for u in units.iter_mut() {
        if u["kind"] != "module" {
            continue;
        }
        let id = u["id"].as_str().unwrap_or("").to_string();
        let body = u["body"].as_str().unwrap_or("").to_string();
        let mut refs = std::collections::BTreeSet::new();
        if matches!(u["language"].as_str(), Some("typescript" | "javascript")) {
            let dir = id.rsplit_once('/').map(|x| x.0).unwrap_or("");
            for c in import.captures_iter(&body) {
                let joined = normalize_path(dir, &c[1]);
                for cand in [
                    joined.clone(),
                    format!("{joined}.ts"),
                    format!("{joined}.tsx"),
                    format!("{joined}.js"),
                    format!("{joined}.mjs"),
                    format!("{joined}/index.ts"),
                    format!("{joined}/index.tsx"),
                ] {
                    if known.contains(cand.as_str()) && cand != id {
                        refs.insert(cand);
                        break;
                    }
                }
            }
        }
        for p in &paths {
            if *p != id && p.contains('/') && body.contains(p.as_str()) {
                refs.insert(p.clone());
            }
        }
        u["references"] = json!(refs);
    }
}

/// `dir` joined with a relative path, with `.` and `..` resolved.
fn normalize_path(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// The Cargo package a Rust file belongs to (nearest Cargo.toml with a `[package]` name),
/// and that package's folder relative to the repository root.
fn rust_package(root: &Path, f: &Path) -> (String, String) {
    let mut d = root.join(f);
    while d.pop() {
        let ct = d.join("Cargo.toml");
        if let Ok(t) = std::fs::read_to_string(&ct) {
            let mut in_package = false;
            for l in t.lines() {
                let l = l.trim();
                if l.starts_with('[') {
                    in_package = l == "[package]";
                } else if in_package {
                    if let Some(x) = l.strip_prefix("name") {
                        let x = x.trim_start();
                        if let Some(x) = x.strip_prefix('=') {
                            let dir = d.strip_prefix(root).unwrap_or(Path::new(""));
                            return (
                                x.trim().trim_matches('"').to_string(),
                                dir.to_string_lossy().to_string(),
                            );
                        }
                    }
                }
            }
        }
        if d == root {
            break;
        }
    }
    ("crate".into(), String::new())
}

/// Rust module path of a file inside its package: `src/a/b.rs` is `a::b`, `lib.rs`,
/// `main.rs` and `mod.rs` name their folder, and a file outside `src` keeps its folder
/// (`tests/api.rs` is `tests::api`, `src/bin/tool.rs` is `bin::tool`).
fn rust_module(rel: &str, package_dir: &str) -> String {
    let inside = rel
        .strip_prefix(package_dir)
        .unwrap_or(rel)
        .trim_start_matches('/');
    let p = match inside.strip_prefix("src/") {
        Some(x) => x,
        // a file with no package around it (a synced Kodehub layout): as before, what
        // follows the last `src/`
        None if package_dir.is_empty() && inside.contains("src/") => {
            inside.rsplit("src/").next().unwrap_or(inside)
        }
        None => inside,
    };
    let p = p.trim_end_matches(".rs");
    p.split('/')
        .filter(|s| !matches!(*s, "lib" | "main" | "mod"))
        // a binary may be named with a hyphen (`src/bin/core-gateway.rs`); a module is not
        .map(|s| s.replace('-', "_"))
        .collect::<Vec<_>>()
        .join("::")
}

/// Where a line and column of the parser are in the text, in bytes.
fn offset(src: &str, at: proc_macro2::LineColumn) -> usize {
    let mut from = 0;
    for (i, l) in src.split_inclusive('\n').enumerate() {
        if i + 1 == at.line {
            return from + l.char_indices().nth(at.column).map_or(l.len(), |x| x.0);
        }
        from += l.len();
    }
    src.len()
}

/// The bytes of the text a span covers.
fn range(src: &str, span: proc_macro2::Span) -> (usize, usize) {
    (offset(src, span.start()), offset(src, span.end()))
}

/// Where an item's own words begin, after its doc comments and attributes.
fn after_attrs(src: &str, attrs: &[syn::Attribute], start: usize) -> usize {
    let Some(end) = attrs.iter().map(|a| range(src, a.span()).1).max() else {
        return start;
    };
    end + src[end..].len() - src[end..].trim_start().len()
}

fn slice(src: &str, span: proc_macro2::Span) -> String {
    let (s, e) = (span.start(), span.end());
    let lines: Vec<&str> = src.lines().collect();
    if s.line == 0 || e.line == 0 || s.line > lines.len() {
        return String::new();
    }
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate().take(e.line).skip(s.line - 1) {
        let ln = i + 1;
        // spans count characters; a line with a character outside ASCII is cut by
        // characters, not bytes
        let at = |col: usize| l.char_indices().nth(col).map(|x| x.0).unwrap_or(l.len());
        let from = if ln == s.line { at(s.column) } else { 0 };
        let to = if ln == e.line { at(e.column) } else { l.len() };
        out.push_str(&l[from..to.max(from)]);
        if ln != e.line {
            out.push('\n');
        }
    }
    out
}

/// Strip one level of braces and dedent: the body format Kodehub versions store.
fn inner_block(block: &str) -> String {
    let t = block.trim();
    let t = t.strip_prefix('{').unwrap_or(t);
    let t = t.strip_suffix('}').unwrap_or(t);
    let lines: Vec<&str> = t.lines().collect();
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| {
            if l.len() >= indent && l.is_char_boundary(indent) {
                &l[indent..]
            } else {
                l.trim_start()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Code on one line: without its comments, since what follows `//` would become part of one.
fn on_one_line(code: &str) -> String {
    let mut out = String::new();
    let mut rest = code;
    let mut quoted = false;
    while let Some(c) = rest.chars().next() {
        if !quoted && rest.starts_with("//") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
            continue;
        }
        if !quoted && rest.starts_with("/*") {
            rest = rest.find("*/").map_or("", |i| &rest[i + 2..]);
            out.push(' ');
            continue;
        }
        if c == '"' {
            quoted = !quoted;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn idents(tokens: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut cur = String::new();
    for c in tokens.chars().chain(std::iter::once(' ')) {
        if c.is_alphanumeric() || c == '_' {
            cur.push(c);
        } else if !cur.is_empty() {
            if !cur.chars().next().unwrap().is_ascii_digit() && seen.insert(cur.clone()) {
                out.push(cur.clone());
            }
            cur.clear();
        }
    }
    out
}

/// One file of a single package with no name in front (as `kodehub import` of a
/// one-package repository reads it).
pub fn parse_rust(rel: &str, src: &str, package: &str) -> Result<Vec<Value>> {
    let module = rust_module(rel, "");
    let mut units = parse_rust_in(rel, src, package, &module, None)?;
    unique_ids(&mut units);
    resolve_members(&mut units);
    Ok(units)
}

/// What is kept of an item beside its signature and body.
struct ItemFacts {
    public: bool,
    is_test: bool,
    /// Outer attributes as written, without doc comments.
    attrs: Vec<String>,
    doc: String,
}

fn item_facts(src: &str, attrs: &[syn::Attribute], vis: Option<&syn::Visibility>) -> ItemFacts {
    let mut facts = ItemFacts {
        public: matches!(vis, Some(syn::Visibility::Public(_))),
        is_test: false,
        attrs: Vec::new(),
        doc: String::new(),
    };
    for a in attrs {
        if a.path().is_ident("doc") {
            if let syn::Meta::NameValue(nv) = &a.meta {
                if let syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(s),
                    ..
                }) = &nv.value
                {
                    if !facts.doc.is_empty() {
                        facts.doc.push('\n');
                    }
                    facts
                        .doc
                        .push_str(s.value().strip_prefix(' ').unwrap_or(&s.value()));
                }
            }
            continue;
        }
        if a.path().segments.last().is_some_and(|s| s.ident == "test") {
            facts.is_test = true;
        }
        facts.attrs.push(slice(src, a.span()));
    }
    facts
}

struct RustFile<'a> {
    rel: &'a str,
    src: &'a str,
    package: &'a str,
    /// The package name written in front of every unit name (a repository of several
    /// packages), or nothing.
    prefix: Option<&'a str>,
    out: Vec<Value>,
}

impl RustFile<'_> {
    fn name(&self, module: &str, item: &str) -> String {
        [self.prefix.unwrap_or(""), module, item]
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("::")
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        kind: &str,
        module: &str,
        item: &str,
        signature: String,
        body: String,
        facts: &ItemFacts,
        refs_from: &str,
        extra: Value,
        at: Value,
    ) {
        let name = self.name(module, item);
        let mut rust = json!({});
        if !facts.attrs.is_empty() {
            rust["attrs"] = json!(facts.attrs);
        }
        if !facts.doc.is_empty() {
            rust["doc"] = json!(facts.doc);
        }
        let mut u = json!({
            "id": name, "language": "rust", "kind": kind, "name": name,
            "package": self.package, "module": module, "file": self.rel, "decomposed": true,
            "signature": signature, "body": body,
            "visibility": if facts.public { "public" } else { "internal" },
            "references": idents(refs_from), "at": at,
        });
        if let Some(o) = extra.as_object() {
            for (k, v) in o {
                if k == "rust" {
                    if let Some(r) = v.as_object() {
                        for (rk, rv) in r {
                            rust[rk] = rv.clone();
                        }
                    }
                } else {
                    u[k] = v.clone();
                }
            }
        }
        if rust.as_object().is_some_and(|o| !o.is_empty()) {
            u["rust"] = rust;
        }
        self.out.push(u);
    }

    /// Everything between an item's name and its body: generics, parameters, the return
    /// type and a `where` clause, as written.
    fn fn_signature(&self, sig: &syn::Signature, block: &syn::Block) -> String {
        let whole = slice(self.src, sig.span());
        let name = sig.ident.to_string();
        let after = whole
            .find(&format!("fn {name}"))
            .map(|i| &whole[i + 3 + name.len()..])
            .unwrap_or("");
        let _ = block;
        on_one_line(after)
    }

    fn function(&mut self, module: &str, item: &str, f: FnParts, extra: Value) {
        let facts = item_facts(self.src, f.attrs, f.vis);
        let body = inner_block(&slice(self.src, f.block.span()));
        let mut signature = self.fn_signature(f.sig, f.block);
        let mut extra = extra;
        if f.sig.asyncness.is_some() {
            extra["rust"]["async"] = json!(true);
        }
        if f.sig.unsafety.is_some() {
            extra["rust"]["unsafe"] = json!(true);
        }
        let kind = if facts.is_test {
            // a test node has no signature (it takes nothing and returns nothing)
            signature = String::new();
            "test"
        } else {
            "function"
        };
        let refs = format!("{signature}\n{body}");
        let (from, to) = range(self.src, f.sig.span());
        let named = format!("fn {}", f.sig.ident);
        let sig = self.src[from..to]
            .find(&named)
            .map(|i| (from + i + named.len(), to));
        let block = range(self.src, f.block.span());
        let at = json!({"start": f.whole.0, "end": f.whole.1,
                        "decl": after_attrs(self.src, f.attrs, f.whole.0),
                        "sig": sig, "body": (block.0 + 1, block.1 - 1)});
        self.push(
            kind, module, item, signature, body, &facts, &refs, extra, at,
        );
    }

    /// A `struct`, `enum` or `trait`: the signature is what stands between the name and
    /// the braces (generics, bounds), the body what is inside them. A struct without
    /// braces (a tuple or unit struct) keeps its declaration in `rust.decl`.
    fn type_item(
        &mut self,
        kind: &str,
        module: &str,
        ident: &syn::Ident,
        attrs: &[syn::Attribute],
        vis: &syn::Visibility,
        span: proc_macro2::Span,
    ) {
        let facts = item_facts(self.src, attrs, Some(vis));
        let text = slice(self.src, span);
        let name = ident.to_string();
        let keyword = match kind {
            "class" => "struct",
            k => k,
        };
        let (start, end) = range(self.src, span);
        let mut at =
            json!({"start": start, "end": end, "decl": after_attrs(self.src, attrs, start)});
        let after = text
            .find(&format!("{keyword} {name}"))
            .map(|i| &text[i + keyword.len() + 1 + name.len()..])
            .unwrap_or("");
        let (signature, body, extra) = match after.find('{') {
            Some(open) if !after[..open].contains('(') && !after[..open].contains(';') => {
                // `after` is the end of the item's text, so its places count from the end
                if let (true, Some(close)) =
                    (self.src[start..end].ends_with(after), after.rfind('}'))
                {
                    let from = end - after.len();
                    at["sig"] = json!((from, from + after[..open].trim_end().len()));
                    at["body"] = json!((from + open + 1, from + close));
                }
                (
                    on_one_line(&after[..open]),
                    inner_block(&after[open..]),
                    json!({}),
                )
            }
            _ => (
                String::new(),
                String::new(),
                json!({"rust": {"decl": after.trim()}}),
            ),
        };
        self.push(
            kind, module, &name, signature, body, &facts, &text, extra, at,
        );
    }

    fn items(&mut self, module: &str, items: &[syn::Item]) {
        for item in items {
            match item {
                syn::Item::Fn(f) => self.function(
                    module,
                    &f.sig.ident.to_string(),
                    FnParts {
                        attrs: &f.attrs,
                        vis: Some(&f.vis),
                        sig: &f.sig,
                        block: &f.block,
                        whole: range(self.src, f.span()),
                    },
                    json!({}),
                ),
                syn::Item::Struct(s) => {
                    self.type_item("class", module, &s.ident, &s.attrs, &s.vis, s.span())
                }
                syn::Item::Enum(e) => {
                    self.type_item("enum", module, &e.ident, &e.attrs, &e.vis, e.span())
                }
                syn::Item::Trait(t) => {
                    self.type_item("trait", module, &t.ident, &t.attrs, &t.vis, t.span())
                }
                syn::Item::Impl(im) => {
                    let ty = type_name(&slice(self.src, im.self_ty.span()), &im.self_ty);
                    let of_trait = im
                        .trait_
                        .as_ref()
                        .and_then(|t| t.1.segments.last())
                        .map(|s| s.ident.to_string());
                    for it in &im.items {
                        if let syn::ImplItem::Fn(m) = it {
                            let mut extra = json!({"member_of_type": ty});
                            if let Some(t) = &of_trait {
                                extra["trait"] = json!(t);
                                extra["rust"]["impl_of"] = json!(t);
                            }
                            self.function(
                                module,
                                &format!("{ty}::{}", m.sig.ident),
                                FnParts {
                                    attrs: &m.attrs,
                                    // a trait's methods are as visible as the trait
                                    vis: if of_trait.is_some() {
                                        None
                                    } else {
                                        Some(&m.vis)
                                    },
                                    sig: &m.sig,
                                    block: &m.block,
                                    whole: range(self.src, m.span()),
                                },
                                extra,
                            );
                        }
                    }
                }
                // an inline module (`mod tests { … }`): its items, one module deeper
                syn::Item::Mod(m) => {
                    if let Some((_, inner)) = &m.content {
                        let deeper = if module.is_empty() {
                            m.ident.to_string()
                        } else {
                            format!("{module}::{}", m.ident)
                        };
                        self.items(&deeper, inner);
                    }
                }
                _ => {}
            }
        }
    }
}

struct FnParts<'a> {
    attrs: &'a [syn::Attribute],
    vis: Option<&'a syn::Visibility>,
    sig: &'a syn::Signature,
    block: &'a syn::Block,
    /// Where all of it is in the file, attributes included.
    whole: (usize, usize),
}

/// The name of the type an `impl` block is for: the last segment of its path without
/// generic arguments (`Foo<T>` is `Foo`, `crate::a::Bar` is `Bar`); any other type is
/// written with its letters and digits only.
fn type_name(text: &str, ty: &syn::Type) -> String {
    if let syn::Type::Path(p) = ty {
        if let Some(s) = p.path.segments.last() {
            return s.ident.to_string();
        }
    }
    let clean: String = text
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_matches('_').to_string();
    if clean.is_empty() {
        "impl".into()
    } else {
        clean
    }
}

fn parse_rust_in(
    rel: &str,
    src: &str,
    package: &str,
    module: &str,
    prefix: Option<&str>,
) -> Result<Vec<Value>> {
    let file = syn::parse_file(src)?;
    let mut f = RustFile {
        rel,
        src,
        package,
        prefix,
        out: Vec::new(),
    };
    f.items(module, &file.items);
    Ok(f.out)
}

const PY_PARSER: &str = r#"
import ast, json, sys, tokenize
root = sys.argv[1]
out = []
for rel in sys.argv[2:]:
    src = open(f"{root}/{rel}", encoding="utf-8", errors="replace", newline="").read()
    mod = rel[:-3].replace("/", ".")
    if mod.endswith(".__init__"):
        mod = mod[: -len(".__init__")]
    try:
        tree = ast.parse(src)
    except SyntaxError:
        out.append({"id": rel, "language": "python", "kind": "module", "name": rel, "file": rel,
                    "decomposed": False, "body": src, "signature": "", "references": [],
                    "at": {"start": 0, "end": len(src.encode())}})
        continue
    def refs(node):
        return sorted({n.id for n in ast.walk(node) if isinstance(n, ast.Name)} |
                      {n.attr for n in ast.walk(node) if isinstance(n, ast.Attribute)})
    def sig_of(fn):
        # what stands between the name and the colon, and where it is
        depth, start, notes = 0, None, []
        lines = src.split("\n")[fn.lineno - 1:]
        for t in tokenize.generate_tokens(iter([l + "\n" for l in lines]).__next__):
            if start is None:
                if t.type == tokenize.NAME and t.string == fn.name:
                    start = t.end
            elif t.type == tokenize.COMMENT:
                notes.append((t.start, t.end))
            elif t.type == tokenize.OP:
                if t.string in "([{":
                    depth += 1
                elif t.string in ")]}":
                    depth -= 1
                elif t.string == ":" and depth == 0:
                    def byte(p):
                        return starts[fn.lineno + p[0] - 2] + len(lines[p[0] - 1][:p[1]].encode())
                    a, b = byte(start), byte(t.start)
                    text, at = b"", a
                    for x, y in notes:
                        text += src.encode()[at:byte(x)]
                        at = byte(y)
                    return " ".join((text + src.encode()[at:b]).decode().split()), [a, b]
        return "()", None
    def body_of(fn):
        seg = ast.get_source_segment(src, fn) or ""
        lines = seg.split("\n")[fn.body[0].lineno - fn.lineno:] if fn.body else []
        import textwrap
        return textwrap.dedent("\n".join(lines)).strip()
    starts = [0]
    for l in src.encode().splitlines(keepends=True):
        starts.append(starts[-1] + len(l))
    def place(n):
        first = min([n.lineno] + [d.lineno for d in n.decorator_list])
        return {"start": starts[first - 1] + n.col_offset, "end": starts[n.end_lineno - 1] + n.end_col_offset}
    def place_fn(n):
        at = place(n)
        at["sig"] = sig_of(n)[1]
        b = n.body[0]
        if b.lineno > n.lineno:  # a body on the line of its `def` has no place of its own
            at["body"] = [starts[b.lineno - 1] + b.col_offset, at["end"]]
        return at
    if not any(isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)) for n in tree.body):
        # a script with no function or class of its own is kept whole
        if src.strip():
            out.append({"id": rel, "language": "python", "kind": "module", "name": rel, "file": rel,
                        "decomposed": False, "body": src, "signature": "", "references": [],
                    "at": {"start": 0, "end": len(src.encode())}})
        continue
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            out.append({"id": f"{mod}.{node.name}", "language": "python", "kind": "function",
                        "name": f"{mod}.{node.name}", "module": mod, "file": rel, "decomposed": True,
                        "signature": sig_of(node)[0], "body": body_of(node), "references": refs(node), "at": place_fn(node)})
        elif isinstance(node, ast.ClassDef):
            out.append({"id": f"{mod}.{node.name}", "language": "python", "kind": "class",
                        "name": f"{mod}.{node.name}", "module": mod, "file": rel, "decomposed": True,
                        "signature": "", "body": "", "references": refs(node), "at": place(node)})
            for m in node.body:
                if isinstance(m, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    out.append({"id": f"{mod}.{node.name}.{m.name}", "language": "python", "kind": "function",
                                "name": f"{mod}.{node.name}.{m.name}", "module": mod, "file": rel,
                                "decomposed": True, "signature": sig_of(m)[0], "body": body_of(m),
                                "member_of": f"{mod}.{node.name}", "references": refs(m), "at": place_fn(m)})
json.dump(out, sys.stdout)
"#;

fn parse_python(root: &Path, files: &[String]) -> Result<Vec<Value>> {
    let py = std::env::var("KODEHUB_PYTHON").unwrap_or_else(|_| "python3".into());
    let out = run(std::process::Command::new(py)
        .arg("-I")
        .arg("-c")
        .arg(PY_PARSER)
        .arg(root)
        .args(files))?;
    Ok(serde_json::from_str(&out)?)
}

fn summarize(units: &[Value]) -> Value {
    let mut by: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    for u in units {
        let group = u["package"]
            .as_str()
            .map(|p| format!("{p}::{}", u["module"].as_str().unwrap_or("")))
            .or_else(|| u["module"].as_str().map(str::to_string))
            .unwrap_or_else(|| u["file"].as_str().unwrap_or("").to_string());
        *by.entry(group)
            .or_default()
            .entry(u["kind"].as_str().unwrap_or("?").to_string())
            .or_default() += 1;
    }
    json!({"units": units.len(), "groups": by})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_units_are_functions_not_files() {
        let src = "use std::fmt;\n\npub struct Counter {\n    n: u32,\n}\n\nimpl Counter {\n    pub fn bump(&mut self) -> u32 {\n        self.n += 1;\n        self.n\n    }\n}\n\npub fn double(x: i32) -> i32 {\n    helper(x) * 2\n}\n\nfn helper(x: i32) -> i32 { x }\n";
        let u = parse_rust("src/lib.rs", src, "demo").unwrap();
        let names: Vec<&str> = u.iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["Counter", "Counter::bump", "double", "helper"]);
        let d = u.iter().find(|x| x["name"] == "double").unwrap();
        assert_eq!(d["signature"], "(x: i32) -> i32");
        assert_eq!(d["body"], "helper(x) * 2");
        assert!(d["references"]
            .as_array()
            .unwrap()
            .contains(&json!("helper")));
        let m = u.iter().find(|x| x["name"] == "Counter::bump").unwrap();
        // the type it belongs to, by that unit's id
        assert_eq!(m["member_of"], "Counter");
        assert_eq!(m["body"], "self.n += 1;\nself.n");
        assert_eq!(rust_module("crates/x/src/a/b.rs", "crates/x"), "a::b");
        assert_eq!(rust_module("src/lib.rs", ""), "");
        assert_eq!(
            rust_module("crates/x/tests/api.rs", "crates/x"),
            "tests::api"
        );
        assert_eq!(
            rust_module("crates/x/src/bin/core-gateway.rs", "crates/x"),
            "bin::core_gateway"
        );
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// A workspace of two packages, with tests, a trait implementation, and files in other
    /// languages: Rust is decomposed and named by package and module, tests are tests, and
    /// every other code file comes in whole with what it refers to.
    #[test]
    fn a_workspace_is_decomposed_and_other_languages_come_in_whole() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n",
        );
        write(
            root,
            "crates/alpha/Cargo.toml",
            "[package]\nname = \"my-alpha\"\n",
        );
        write(
            root,
            "crates/alpha/src/lib.rs",
            "//! Alpha.\n\n/// A client.\n///\n/// More.\npub struct Client(pub u32);\n\nimpl Client {\n    /// Make one.\n    pub fn new() -> Self { Client(0) }\n    pub async fn get(&self, k: &str) -> u32 { self.0 }\n}\n\nimpl Default for Client {\n    fn default() -> Self { Self::new() }\n}\n\npub mod inner {\n    pub fn helper() -> u32 { 1 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn makes_one() { assert_eq!(Client::new().0, 0); }\n    #[tokio::test]\n    async fn gets() { assert_eq!(Client::new().get(\"k\").await, 0); }\n}\n",
        );
        write(
            root,
            "crates/alpha/tests/api.rs",
            "#[test]\nfn from_outside() { assert!(true); }\n\nfn fixture() -> u32 { 2 }\n",
        );
        write(
            root,
            "crates/beta/Cargo.toml",
            "[package]\nname = \"beta\"\n",
        );
        write(
            root,
            "crates/beta/src/main.rs",
            "struct Client;\n\nfn main() { run(); }\n\nfn run() {}\n",
        );
        write(root, "app/src/App.tsx", "import { api } from \"./lib/api\";\nimport \"./theme.css\";\nexport const App = () => api();\n");
        write(root, "app/src/lib/api.ts", "export const api = () => 1;\n");
        write(root, "app/src/theme.css", "body { margin: 0 }\n");
        write(
            root,
            "scripts/up.sh",
            "#!/bin/sh\nkubectl apply -f deploy/hub.yaml\n",
        );
        write(root, "deploy/hub.yaml", "kind: Deployment\n");
        write(root, "tools/run.py", "import sys\nprint(sys.argv)\n");
        write(root, "README.md", "# not code\n");
        write(root, "Cargo.lock", "# not code\n");
        write(root, "logo.png", "\0");
        let units = parse_tree(root).unwrap();
        let by_id: BTreeMap<&str, &Value> = units
            .iter()
            .map(|u| (u["id"].as_str().unwrap(), u))
            .collect();
        let ids: Vec<&str> = by_id.keys().copied().collect();
        // names carry the package (hyphens as underscores) and the module; the two `Client`s
        // and the binary's `main` stay apart
        for id in [
            "my_alpha::Client",
            "my_alpha::Client::new",
            "my_alpha::Client::get",
            "my_alpha::Client::default",
            "my_alpha::inner::helper",
            "my_alpha::tests::makes_one",
            "my_alpha::tests::gets",
            "my_alpha::tests::api::from_outside",
            "my_alpha::tests::api::fixture",
            "beta::Client",
            "beta::main",
            "beta::run",
        ] {
            assert!(ids.contains(&id), "{id} missing from {ids:?}");
        }
        // a test is a test (with any test attribute), a helper in a test file is a function
        assert_eq!(by_id["my_alpha::tests::makes_one"]["kind"], "test");
        assert_eq!(by_id["my_alpha::tests::gets"]["kind"], "test");
        assert_eq!(by_id["my_alpha::tests::api::from_outside"]["kind"], "test");
        assert_eq!(by_id["my_alpha::tests::api::fixture"]["kind"], "function");
        // a method belongs to the type of its own package, and keeps what Rust said of it
        let get = by_id["my_alpha::Client::get"];
        assert_eq!(get["member_of"], "my_alpha::Client");
        assert_eq!(get["rust"]["async"], true);
        assert_eq!(get["visibility"], "public");
        assert_eq!(by_id["my_alpha::Client::default"]["trait"], "Default");
        assert_eq!(by_id["my_alpha::Client"]["kind"], "class");
        assert_eq!(
            by_id["my_alpha::Client"]["rust"]["doc"],
            "A client.\n\nMore."
        );
        assert_eq!(by_id["beta::run"]["visibility"], "internal");
        // other languages come in whole, named by their path, with what they refer to
        let app = by_id["app/src/App.tsx"];
        assert_eq!(app["kind"], "module");
        assert_eq!(app["language"], "typescript");
        assert_eq!(app["decomposed"], false);
        assert_eq!(
            app["references"],
            json!(["app/src/lib/api.ts", "app/src/theme.css"])
        );
        assert_eq!(
            by_id["scripts/up.sh"]["references"],
            json!(["deploy/hub.yaml"])
        );
        assert_eq!(by_id["scripts/up.sh"]["language"], "shell");
        assert_eq!(by_id["deploy/hub.yaml"]["language"], "yaml");
        assert_eq!(by_id["crates/beta/Cargo.toml"]["language"], "toml");
        // a Python script with no function of its own is kept whole too
        assert_eq!(by_id["tools/run.py"]["kind"], "module");
        // documents and lock files are nodes too; an image is kept with the files (D-194)
        for text in ["README.md", "Cargo.lock"] {
            assert!(ids.contains(&text), "{text} was not imported");
        }
        assert!(!ids.contains(&"logo.png"));
        assert!(read_tree(root)
            .unwrap()
            .files
            .iter()
            .any(|f| f["path"] == "logo.png"));
        // every id is used once
        assert_eq!(ids.len(), units.len());
    }

    /// In a Git work tree the files read are the ones Git tracks or would track: a new
    /// file that is not committed yet comes in, an ignored one does not.
    #[test]
    fn a_git_work_tree_gives_tracked_and_new_files_but_not_ignored_ones() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git = |args: &[&str]| {
            let o = std::process::Command::new("git")
                .current_dir(root)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        };
        write(root, ".gitignore", "target/\n");
        write(root, "scripts/run.sh", "echo committed\n");
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        write(root, "scripts/new.sh", "echo not committed yet\n");
        write(root, "target/out.sh", "echo build output\n");
        let units = parse_tree(root).unwrap();
        let ids: Vec<&str> = units.iter().map(|u| u["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec![".gitignore", "scripts/new.sh", "scripts/run.sh"]);
    }

    /// One package alone keeps the short names it always had.
    #[test]
    fn a_single_package_is_not_qualified() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "Cargo.toml", "[package]\nname = \"solo\"\n");
        write(
            dir.path(),
            "src/lib.rs",
            "pub fn double(x: i32) -> i32 { x * 2 }\n",
        );
        let units = parse_tree(dir.path()).unwrap();
        assert_eq!(units.len(), 2, "{units:?}");
        let double = units.iter().find(|u| u["name"] == "double").unwrap();
        assert_eq!(double["id"], "solo::double");
    }

    /// Write every unit back into its place from what the graph keeps of it, read the files
    /// again and expect the same units: nothing about a place is off by even a character.
    fn round_trip(root: &Path) -> usize {
        use kodehub_core::model::Kind;
        use kodehub_core::source::{rebuild, Now, Said, Span};
        let t = read_tree(root).unwrap();
        let said: BTreeMap<String, Said> = t
            .units
            .iter()
            .map(|u| {
                let text = |k: &str| u[k].as_str().unwrap_or_default().to_string();
                let s = Said {
                    name: text("name"),
                    kind: serde_json::from_value(u["kind"].clone()).unwrap(),
                    language: Language::from_name(&text("language")).unwrap(),
                    signature: text("signature"),
                    body: text("body"),
                    attributes: json!({"rust": u["rust"]}),
                };
                (text("id"), s)
            })
            .collect();
        let out = tempfile::tempdir().unwrap();
        let mut placed = 0;
        for f in &t.files {
            let path = f["path"].as_str().unwrap();
            let Some(text) = f["text"].as_str() else {
                continue;
            };
            let spans: Vec<Span> = serde_json::from_value(f["spans"].clone()).unwrap();
            placed += spans.len();
            assert_eq!(rebuild(text, &spans, |_| Now::Same).unwrap(), text);
            let new = rebuild(text, &spans, |id| {
                let now = said[id].clone();
                let mut was = now.clone();
                let of = spans.iter().find(|s| s.node == id).unwrap();
                if of.body.is_some() || now.kind == Kind::Module {
                    was.body = "\0".into();
                }
                if of.sig.is_some() && now.kind != Kind::Test {
                    was.signature = "\0".into();
                }
                if now.language == Language::Rust && now.kind != Kind::Module {
                    was.attributes["rust"]["doc"] = json!("\0");
                }
                Now::Changed {
                    was: Box::new(was),
                    now: Box::new(now),
                }
            })
            .unwrap_or_else(|e| panic!("{path}: {e}"));
            let to = out.path().join(path);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, new).unwrap();
        }
        assert_eq!(placed, t.units.len(), "every unit has a place");
        let again = read_tree(out.path()).unwrap();
        // a doc comment written as `/** */` or `#[doc]` comes back as `///`, and code whose
        // lines are cut differently is the same code
        let of = |t: &Tree| -> Vec<Value> {
            t.units
                .iter()
                .map(|u| {
                    let words = |v: &Value| {
                        v.as_str()
                            .unwrap_or("")
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                    };
                    json!([
                        u["id"],
                        u["kind"],
                        u["visibility"],
                        words(&u["signature"]),
                        words(&u["body"]),
                        u["rust"]["attrs"],
                        words(&u["rust"]["doc"])
                    ])
                })
                .collect()
        };
        let (a, b) = (of(&t), of(&again));
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x, y);
        }
        assert_eq!(a.len(), b.len());
        placed
    }

    #[test]
    fn every_unit_can_be_written_back_into_its_place() {
        let t = tempfile::tempdir().unwrap();
        let w = |p: &str, s: &str| {
            let p = t.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        w("Cargo.toml", "[package]\nname = \"demo\"\n");
        w("README.md", "# Demo\n\nWords.  \n\n\n");
        w("LICENSE", "MIT");
        w(".gitignore", "target\n");
        w("Cargo.lock", "# locked\n");
        w("src/only_consts.rs", "pub const A: u8 = 1;\n");
        w(
            "src/lib.rs",
            "//! \u{e9}t\u{e9}.\r\nuse std::fmt; const \u{3b1}: u8 = 1; /// One.\r\npub(crate) async fn one<T>(x: T) -> T where T: Copy { x }\r\n",
        );
        w(
            "src/shape.rs",
            "/// Doc.\n///\n/// More.\n#[derive(Debug)]\n// a note\npub struct S<T: Clone> { pub a: T }\npub struct Unit;\nstruct Pair(u8, u8);\n#[derive(Clone)]\nenum E { A, B }\ntrait T { fn t(&self) -> u8 { 1 } }\nimpl<T: Clone> S<T> {\n    /// M.\n    #[inline]\n    pub fn m(\n        &self, // here\n        n: u8,\n    ) -> u8 {\n        n\n    }\n    fn empty() {}\n}\nmacro_rules! x { () => {} }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn ok() {\n        let s = \"\u{e9}\";\n        assert!(!s.is_empty());\n    }\n}\n",
        );
        w(
            "tool/x.py",
            "import os\nLIMIT = 3\n\n@cache\ndef f(a: int = 1, *b, c={\"k\": 2}) -> dict[str, int]:\n    # why\n    \"\"\"\u{e9}\"\"\"\n    if a:\n        return {}\n    return {\"a\": 1}\n\nclass K(Base):\n    size = 1\n\n    async def go(self,  # me\n                 n):\n        return n\n",
        );
        assert_eq!(round_trip(t.path()), 18);
        let units = parse_tree(t.path()).unwrap();
        let f = units.iter().find(|u| u["id"] == "tool.x.f").unwrap();
        assert_eq!(
            f["signature"],
            "(a: int = 1, *b, c={\"k\": 2}) -> dict[str, int]"
        );
        // any repository on this machine: KODEHUB_ROUND_TRIP=<directory>
        if let Ok(dir) = std::env::var("KODEHUB_ROUND_TRIP") {
            eprintln!("{dir}: {} units", round_trip(Path::new(&dir)));
        }
    }

    #[test]
    fn every_file_is_kept_as_it_is_and_secrets_stay_out() {
        let t = tempfile::tempdir().unwrap();
        let w = |p: &str, s: &[u8]| {
            let p = t.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        w("a.js", b"x\r\n");
        w("icon.png", &[0x89, b'P', 0, 0xff]);
        w("empty.txt", b"");
        w(".env", b"KEY=1");
        w(".env.example", b"KEY=");
        w("latin.py", b"# \xe9\n");
        std::os::unix::fs::symlink("/etc/hosts", t.path().join("link.js")).unwrap();
        let r = read_tree(t.path()).unwrap();
        let file = |p: &str| r.files.iter().find(|f| f["path"] == p).cloned();
        assert_eq!(file("a.js").unwrap()["text"], "x\r\n");
        assert_eq!(file("icon.png").unwrap()["base64"], "iVAA/w==");
        assert_eq!(file("empty.txt").unwrap()["text"], "");
        assert!(file("latin.py").unwrap()["base64"].is_string());
        let link = file("link.js").unwrap();
        assert_eq!(
            (&link["mode"], &link["text"]),
            (&json!("120000"), &json!("/etc/hosts"))
        );
        assert!(file(".env").is_none());
        assert_eq!(r.left_out[0]["path"], ".env");
        let mut names: Vec<_> = r.units.iter().map(|u| u["id"].as_str().unwrap()).collect();
        names.sort();
        assert_eq!(names, [".env.example", "a.js"]);
    }
}
