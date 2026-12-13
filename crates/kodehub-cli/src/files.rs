//! Checked-out files and which node each one is (build spec A4.1, C-3, C-6, C-7).
//!
//! The CLI keeps three signals and treats the first as authoritative:
//!
//! 1. the **manifest** (`.kodehub/manifest.json` in the working directory): path → node id;
//! 2. a **hidden tag** on the file, the extended attribute `user.kodehub.node`. It is only a
//!    hint, because many editors save by writing a new file and renaming it, which drops it;
//! 3. the file's **identity on disk** (its inode), and a **content-similarity** match that
//!    pairs a file that vanished with a new one that is nearly the same.
//!
//! `new-file` and `move-file` keep the manifest right when the agent uses them. When it does
//! not, `collect` matches what it can with signals 2 and 3 and asks about the rest: nothing
//! is submitted while a file is unexplained.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kodehub_core::nodefile::{file_hash, merkle_root, similarity};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The CLI's own directory inside a working directory.
pub const DIR: &str = ".kodehub";
/// The extended attribute that names a file's node.
pub const XATTR: &str = "user.kodehub.node";
/// Two files this alike (0 to 1) are taken to be the same file, deleted and written again.
pub const SIMILAR: f64 = 0.8;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub node: String,
    /// Hash of the file as it was checked out.
    pub hash: String,
    /// The node version the file shows.
    #[serde(default)]
    pub version: String,
    /// The file's inode when it was checked out (0 where the system has none).
    #[serde(default)]
    pub inode: u64,
    /// A generated, read-only file of the Git sync: an edit to it is rejected (C-17).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated: bool,
    /// What the file is in the Git sync's layout: code, test, module, doc, readme, release_doc.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NewEntry {
    /// The component the new node belongs to.
    pub component: String,
    #[serde(default)]
    pub tests_for: Vec<String>,
    #[serde(default)]
    pub verifies: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    /// Path (relative to the working directory, `/` separated) → the node it is.
    pub files: BTreeMap<String, Entry>,
    /// Files added with `new-file` that have no node yet.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub new: BTreeMap<String, NewEntry>,
    /// In a repository the Git sync writes: the exact release the files show (C-20).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<Value>,
    /// In a repository the Git sync writes: folder → the context, container or component
    /// it is (A4.3), so a file added in Git is known to belong to that component.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dirs: BTreeMap<String, String>,
}

impl Manifest {
    pub fn path(workdir: &Path) -> PathBuf {
        workdir.join(DIR).join("manifest.json")
    }

    pub fn load(workdir: &Path) -> Manifest {
        std::fs::read_to_string(Self::path(workdir))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, workdir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(workdir.join(DIR))?;
        std::fs::write(
            Self::path(workdir),
            serde_json::to_string_pretty(self).expect("manifest serialises") + "\n",
        )
    }
}

fn inode_of(path: &Path) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).map(|m| m.ino()).unwrap_or(0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        0
    }
}

/// Tag a file with its node. Best effort: not every file system keeps extended attributes.
fn set_hint(path: &Path, node: &str) {
    #[cfg(unix)]
    {
        let _ = xattr::set(path, XATTR, node.as_bytes());
    }
    #[cfg(not(unix))]
    {
        let _ = (path, node);
    }
}

fn hint_of(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        xattr::get(path, XATTR)
            .ok()
            .flatten()
            .and_then(|b| String::from_utf8(b).ok())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// A path inside the working directory, as the manifest writes it. Refuses anything that
/// would leave the directory.
pub fn relative(workdir: &Path, path: &Path) -> Result<String, String> {
    let rel = if path.is_absolute() {
        path.strip_prefix(workdir)
            .map_err(|_| format!("{} is outside {}", path.display(), workdir.display()))?
            .to_path_buf()
    } else {
        path.to_path_buf()
    };
    let mut parts: Vec<String> = Vec::new();
    for c in rel.components() {
        match c {
            std::path::Component::Normal(p) => parts.push(p.to_string_lossy().to_string()),
            std::path::Component::CurDir => {}
            _ => {
                return Err(format!(
                    "{} is outside the working directory",
                    path.display()
                ))
            }
        }
    }
    if parts.is_empty() || parts[0] == DIR {
        return Err(format!("{} is not a source file path", path.display()));
    }
    Ok(parts.join("/"))
}

fn base_path(workdir: &Path, hash: &str) -> PathBuf {
    workdir.join(DIR).join("base").join(hash)
}

/// What the CLI tells the hub it already holds (H-9): for every tracked file, node → the hash
/// of what is on disk now, and the Merkle root over them. The hub answers with the files
/// that differ; one that differs because it was edited here is then kept, not overwritten
/// (`write_checkout`).
pub fn have(workdir: &Path) -> (BTreeMap<String, String>, String) {
    let m = Manifest::load(workdir);
    let mut out = BTreeMap::new();
    for (path, e) in &m.files {
        if let Ok(text) = std::fs::read_to_string(workdir.join(path)) {
            out.insert(e.node.clone(), file_hash(&text));
        }
    }
    let root = merkle_root(&out);
    (out, root)
}

/// The file added here with `new-file` that a node the hub sends is: the one at the path the
/// hub names, or else the one that reads as the same item (same language, same name). A node
/// has no file here before it is accepted, so this is how the two meet afterwards.
fn added_here(workdir: &Path, m: &Manifest, path: &str, content: &str) -> Option<String> {
    if m.new.contains_key(path) {
        return Some(path.to_string());
    }
    let language = kodehub_core::nodefile::language_of(path)?;
    let name = kodehub_core::nodefile::parse(language, content)?.name;
    m.new
        .keys()
        .find(|p| {
            kodehub_core::nodefile::language_of(p) == Some(language)
                && std::fs::read_to_string(workdir.join(p))
                    .ok()
                    .and_then(|t| kodehub_core::nodefile::parse(language, &t))
                    .is_some_and(|f| f.name == name)
        })
        .cloned()
}

/// What a checkout wrote.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Written {
    /// Files downloaded and written.
    pub written: Vec<String>,
    /// Files the hub sent that were not written because the local file has edits.
    pub kept: Vec<String>,
    /// Nodes whose file was already here (nothing was transferred for them).
    pub unchanged: usize,
}

/// Write the files a checkout returned into the working directory and record them in the
/// manifest, each with its tag and inode. A file edited locally is never overwritten.
pub fn write_checkout(workdir: &Path, result: &Value) -> Result<Written, String> {
    let mut m = Manifest::load(workdir);
    let mut out = Written {
        unchanged: result["unchanged"].as_array().map(|a| a.len()).unwrap_or(0),
        ..Default::default()
    };
    let io = |e: std::io::Error| e.to_string();
    for f in result["files"].as_array().cloned().unwrap_or_default() {
        let (Some(node), Some(path), Some(content)) = (
            f["node"].as_str(),
            f["path"].as_str(),
            f["content"].as_str(),
        ) else {
            continue;
        };
        // the path this node already has here wins over the hub's suggestion (it may have
        // been moved with `move-file`)
        let known = m
            .files
            .iter()
            .find(|(_, e)| e.node == node)
            .map(|(p, _)| p.clone());
        // a file added here with `new-file` and since accepted comes back as a node: the
        // file that is here becomes that node's file, where it is, and is new no longer
        let was_new = match known {
            Some(_) => None,
            None => added_here(workdir, &m, path, content),
        };
        let rel = match known.or_else(|| was_new.clone()) {
            Some(p) => p,
            None => relative(workdir, Path::new(path))?,
        };
        let full = workdir.join(&rel);
        let hash = file_hash(content);
        if was_new.is_some() {
            m.new.remove(&rel);
            let on_disk = std::fs::read_to_string(&full).unwrap_or_default();
            if file_hash(&on_disk) != hash {
                // edited since it was submitted: the edit stays and is a change to the node
                let base = base_path(workdir, &hash);
                if let Some(d) = base.parent() {
                    std::fs::create_dir_all(d).map_err(io)?;
                }
                std::fs::write(&base, content).map_err(io)?;
                set_hint(&full, node);
                m.files.insert(
                    rel.clone(),
                    Entry {
                        node: node.to_string(),
                        hash,
                        version: f["version"].as_str().unwrap_or("").to_string(),
                        inode: inode_of(&full),
                        ..Default::default()
                    },
                );
                out.kept.push(rel);
                continue;
            }
        }
        if let (Some(e), Ok(on_disk)) = (m.files.get(&rel), std::fs::read_to_string(&full)) {
            if file_hash(&on_disk) != e.hash && file_hash(&on_disk) != hash {
                out.kept.push(rel);
                continue;
            }
        }
        if let Some(d) = full.parent() {
            std::fs::create_dir_all(d).map_err(io)?;
        }
        std::fs::write(&full, content).map_err(io)?;
        set_hint(&full, node);
        let base = base_path(workdir, &hash);
        if let Some(d) = base.parent() {
            std::fs::create_dir_all(d).map_err(io)?;
        }
        std::fs::write(&base, content).map_err(io)?;
        m.files.insert(
            rel.clone(),
            Entry {
                node: node.to_string(),
                hash,
                version: f["version"].as_str().unwrap_or("").to_string(),
                inode: inode_of(&full),
                ..Default::default()
            },
        );
        out.written.push(rel);
    }
    // A file the hub says it holds exactly as it is here (H-9) is no longer an edit, however
    // it got that way (an edit submitted from here and since accepted): what is on disk is
    // the node's file now, so a later submit does not send it again. Which version that is
    // the hub did not say.
    for node in result["unchanged"].as_array().into_iter().flatten() {
        let Some((rel, e)) = m
            .files
            .iter_mut()
            .find(|(_, e)| Some(e.node.as_str()) == node.as_str())
        else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(workdir.join(rel)) else {
            continue;
        };
        let hash = file_hash(&text);
        if hash != e.hash {
            let base = base_path(workdir, &hash);
            if let Some(d) = base.parent() {
                std::fs::create_dir_all(d).map_err(io)?;
            }
            std::fs::write(&base, &text).map_err(io)?;
            e.hash = hash;
            e.version.clear();
        }
    }
    m.save(workdir).map_err(io)?;
    Ok(out)
}

/// `kodehub new-file`: register a file that will become a new node of a component (C-6).
/// The file is created empty when it is not there yet.
pub fn new_file(
    workdir: &Path,
    path: &Path,
    component: &str,
    tests_for: &[String],
    verifies: &[String],
) -> Result<String, String> {
    let rel = relative(workdir, path)?;
    if kodehub_core::nodefile::language_of(&rel).is_none() {
        return Err(format!(
            "{rel}: a node file is a Rust (.rs) or Python (.py) file"
        ));
    }
    let mut m = Manifest::load(workdir);
    if m.files.contains_key(&rel) {
        return Err(format!(
            "{rel} is already the file of {}",
            m.files[&rel].node
        ));
    }
    let full = workdir.join(&rel);
    if !full.exists() {
        if let Some(d) = full.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&full, "").map_err(|e| e.to_string())?;
    }
    m.new.insert(
        rel.clone(),
        NewEntry {
            component: component.to_string(),
            tests_for: tests_for.to_vec(),
            verifies: verifies.to_vec(),
        },
    );
    m.save(workdir).map_err(|e| e.to_string())?;
    Ok(rel)
}

/// `kodehub move-file`: rename or move a file and keep it the same node (C-6). Also accepts
/// a move that was already made on disk.
pub fn move_file(workdir: &Path, from: &Path, to: &Path) -> Result<(String, String), String> {
    let (from_rel, to_rel) = (relative(workdir, from)?, relative(workdir, to)?);
    let mut m = Manifest::load(workdir);
    if !m.files.contains_key(&from_rel) && !m.new.contains_key(&from_rel) {
        return Err(format!(
            "{from_rel} is not a file the CLI knows. Use `kodehub new-file` for a new file"
        ));
    }
    if m.files.contains_key(&to_rel) || m.new.contains_key(&to_rel) {
        return Err(format!("{to_rel} is already another node's file"));
    }
    let (src, dst) = (workdir.join(&from_rel), workdir.join(&to_rel));
    if src.exists() {
        if dst.exists() {
            return Err(format!("{to_rel} already exists"));
        }
        if let Some(d) = dst.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&src, &dst).map_err(|e| e.to_string())?;
    } else if !dst.exists() {
        return Err(format!("neither {from_rel} nor {to_rel} exists"));
    }
    if let Some(mut e) = m.files.remove(&from_rel) {
        e.inode = inode_of(&dst);
        set_hint(&dst, &e.node);
        m.files.insert(to_rel.clone(), e);
    }
    if let Some(n) = m.new.remove(&from_rel) {
        m.new.insert(to_rel.clone(), n);
    }
    m.save(workdir).map_err(|e| e.to_string())?;
    Ok((from_rel, to_rel))
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.')
            || matches!(name.as_str(), "target" | "node_modules" | "__pycache__")
        {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk(root, &p, out);
        } else if ft.is_file() && kodehub_core::nodefile::language_of(&name).is_some() {
            if let Ok(rel) = p.strip_prefix(root) {
                out.push(
                    rel.components()
                        .map(|c| c.as_os_str().to_string_lossy().to_string())
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
    }
    out.sort();
}

/// What a scan of the working directory found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Collected {
    /// Files to submit (`path`, `content`, and `node` or `component`), changed ones only.
    pub files: Vec<Value>,
    /// Nodes whose file is as it was checked out.
    pub unchanged: Vec<String>,
    /// Files the CLI could not explain (`file`, `question`). Nothing is submitted while
    /// there are any.
    pub questions: Vec<Value>,
    /// Files matched to a node without the manifest: (old path, new path, signal).
    pub matched: Vec<(String, String, &'static str)>,
}

/// Work out which nodes changed (C-3) and match files the manifest does not know (C-7):
/// first by the tag on the file, then by its inode, then by how alike its content is to a
/// file that vanished. The manifest is updated for every match. `only` limits the scan to
/// some paths (one file at a time, H-14).
pub fn collect(workdir: &Path, only: &[String]) -> Result<Collected, String> {
    let mut m = Manifest::load(workdir);
    let mut out = Collected::default();
    let mut on_disk = Vec::new();
    walk(workdir, workdir, &mut on_disk);
    let vanished: Vec<String> = m
        .files
        .keys()
        .filter(|p| !workdir.join(p).is_file())
        .cloned()
        .collect();
    let unknown: Vec<String> = on_disk
        .iter()
        .filter(|p| !m.files.contains_key(*p) && !m.new.contains_key(*p))
        .cloned()
        .collect();
    let mut still_gone: Vec<String> = vanished.clone();
    for u in &unknown {
        let full = workdir.join(u);
        let text = std::fs::read_to_string(&full).unwrap_or_default();
        // 2: the tag, when the node it names lost its file
        let by_hint = hint_of(&full).and_then(|node| {
            still_gone
                .iter()
                .find(|p| m.files[*p].node == node)
                .cloned()
        });
        // 3a: the same file on disk under a new name
        let ino = inode_of(&full);
        let by_inode = || {
            still_gone
                .iter()
                .find(|p| ino != 0 && m.files[*p].inode == ino)
                .cloned()
        };
        // 3b: nearly the same content as a file that is gone
        let by_content = || {
            let mut best: Option<(f64, String)> = None;
            for p in &still_gone {
                let base = std::fs::read_to_string(base_path(workdir, &m.files[p].hash))
                    .unwrap_or_default();
                let s = similarity(&base, &text);
                if s >= SIMILAR && best.as_ref().is_none_or(|(b, _)| s > *b) {
                    best = Some((s, p.clone()));
                }
            }
            best.map(|(_, p)| p)
        };
        let found = by_hint
            .map(|p| (p, "tag"))
            .or_else(|| by_inode().map(|p| (p, "inode")))
            .or_else(|| by_content().map(|p| (p, "content")));
        match found {
            Some((old, signal)) => {
                let mut e = m.files.remove(&old).expect("vanished entry");
                e.inode = ino;
                set_hint(&full, &e.node);
                m.files.insert(u.clone(), e);
                still_gone.retain(|p| *p != old);
                out.matched.push((old, u.clone(), signal));
            }
            // a file in a language kept whole (JSON, YAML, a shell script) that nobody
            // registered is not code handed in: an agent's own notes and its harness's
            // settings lie in the working directory too. Such a file becomes a node only
            // through `kodehub new-file`. Source in a decomposed language is always asked
            // about, as before.
            None if !matches!(
                kodehub_core::nodefile::language_of(u),
                Some(kodehub_core::model::Language::Rust | kodehub_core::model::Language::Python)
            ) => {}
            None => out.questions.push(json!({
                "file": u,
                "question": format!(
                    "the CLI does not know {u}. If it is new, run `kodehub new-file {u} --component <component>`. If it is another file renamed, run `kodehub move-file <old path> {u}`. If it should not be submitted, remove it"
                ),
            })),
        }
    }
    for p in &still_gone {
        out.questions.push(json!({
            "file": p,
            "question": format!(
                "the file of {} is gone ({p}). A node is not deleted by deleting its file. If you moved it, run `kodehub move-file {p} <new path>`; to get it back, run `kodehub checkout`",
                m.files[p].node
            ),
        }));
    }
    m.save(workdir).map_err(|e| e.to_string())?;
    let wanted = |p: &String| only.is_empty() || only.contains(p);
    for (path, e) in m.files.iter().filter(|(p, _)| wanted(p)) {
        let Ok(text) = std::fs::read_to_string(workdir.join(path)) else {
            continue;
        };
        if file_hash(&text) == e.hash {
            out.unchanged.push(e.node.clone());
        } else {
            out.files
                .push(json!({"path": path, "content": text, "node": e.node}));
        }
    }
    for (path, n) in m.new.iter().filter(|(p, _)| wanted(p)) {
        match std::fs::read_to_string(workdir.join(path)) {
            Ok(text) if !text.trim().is_empty() => out.files.push(json!({
                "path": path, "content": text, "component": n.component,
                "tests_for": n.tests_for, "verifies": n.verifies,
            })),
            Ok(_) => out.questions.push(json!({
                "file": path,
                "question": format!("{path} was added with `kodehub new-file` but is empty. Write it, or remove it")
            })),
            Err(_) => out.questions.push(json!({
                "file": path,
                "question": format!("{path} was added with `kodehub new-file` but is not there. If you moved it, run `kodehub move-file {path} <new path>`")
            })),
        }
    }
    for o in only {
        if !m.files.contains_key(o) && !m.new.contains_key(o) {
            out.questions.push(json!({
                "file": o,
                "question": format!("the CLI does not know {o}. Run `kodehub new-file {o} --component <component>` first")
            }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOUBLE: &str = "fn double(x: i32) -> i32 {\n    helper(x) * 2\n}\n";
    const LOGIN: &str = "fn login(user: &str, password: &str) -> bool {\n    let stored = lookup(user);\n    let given = hash(password);\n    let ok = stored == given;\n    audit(user, ok);\n    ok\n}\n";

    fn checked_out() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let w = write_checkout(
            d.path(),
            &json!({"files": [
                {"node": "code/p.double", "path": "src/core/api/math/double.rs", "hash": file_hash(DOUBLE), "version": "code_versions/p.v1", "content": DOUBLE},
                {"node": "code/p.login", "path": "src/core/api/auth/login.rs", "hash": file_hash(LOGIN), "version": "code_versions/p.v2", "content": LOGIN},
            ], "unchanged": []}),
        )
        .unwrap();
        assert_eq!(w.written.len(), 2);
        d
    }

    #[test]
    fn checkout_writes_ordinary_files_with_manifest_tag_and_inode() {
        let d = checked_out();
        let file = d.path().join("src/core/api/math/double.rs");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), DOUBLE);
        let m = Manifest::load(d.path());
        let e = &m.files["src/core/api/math/double.rs"];
        assert_eq!(e.node, "code/p.double");
        assert_eq!(e.hash, file_hash(DOUBLE));
        assert_eq!(e.version, "code_versions/p.v1");
        #[cfg(unix)]
        {
            assert_ne!(e.inode, 0);
            assert_eq!(e.inode, inode_of(&file));
            // the tag is a hint: present on file systems that keep extended attributes
            if let Some(h) = hint_of(&file) {
                assert_eq!(h, "code/p.double");
            }
        }
        // nothing edited: nothing to submit, nothing to ask
        let c = collect(d.path(), &[]).unwrap();
        assert!(c.files.is_empty() && c.questions.is_empty(), "{c:?}");
        assert_eq!(c.unchanged.len(), 2);
        // and what the CLI says it holds is exactly those two files
        let (h, root) = have(d.path());
        assert_eq!(h.len(), 2);
        assert_eq!(root, merkle_root(&h));
    }

    #[test]
    fn an_edited_file_is_the_only_one_submitted() {
        let d = checked_out();
        let file = d.path().join("src/core/api/math/double.rs");
        std::fs::write(&file, DOUBLE.replace("* 2", "* 3")).unwrap();
        let c = collect(d.path(), &[]).unwrap();
        assert_eq!(c.files.len(), 1, "{c:?}");
        assert_eq!(c.files[0]["node"], "code/p.double");
        assert_eq!(c.files[0]["path"], "src/core/api/math/double.rs");
        assert!(c.files[0]["content"].as_str().unwrap().contains("* 3"));
        assert_eq!(c.unchanged, vec!["code/p.login".to_string()]);
        // an edited file is not offered as something the hub could "match", and a second
        // checkout does not overwrite it
        let (h, _) = have(d.path());
        assert_ne!(h["code/p.double"], file_hash(DOUBLE));
        let w = write_checkout(
            d.path(),
            &json!({"files": [{"node": "code/p.double", "path": "src/core/api/math/double.rs", "hash": "x", "version": "v9", "content": "fn double(x: i32) -> i32 {\n    0\n}\n"}], "unchanged": ["code/p.login"]}),
        )
        .unwrap();
        assert_eq!(w.kept, vec!["src/core/api/math/double.rs".to_string()]);
        assert!(std::fs::read_to_string(&file).unwrap().contains("* 3"));
    }

    /// What lies in the working directory beside the checked-out files: a file in a
    /// language kept whole is left alone until `kodehub new-file` names it; source in a
    /// decomposed language is asked about.
    #[test]
    fn an_unregistered_whole_file_is_left_alone_and_unregistered_source_is_asked_about() {
        let d = checked_out();
        std::fs::write(d.path().join("notes.json"), "{\"mine\": true}\n").unwrap();
        std::fs::write(d.path().join("run.sh"), "echo mine\n").unwrap();
        let c = collect(d.path(), &[]).unwrap();
        assert!(c.questions.is_empty(), "{c:?}");
        assert!(c.files.is_empty(), "{c:?}");
        // registered, the same file is handed in
        new_file(d.path(), &d.path().join("run.sh"), "math", &[], &[]).unwrap();
        let c = collect(d.path(), &[]).unwrap();
        assert!(c.questions.is_empty(), "{c:?}");
        assert_eq!(c.files.len(), 1, "{c:?}");
        assert_eq!(c.files[0]["path"], "run.sh");
        // a Rust file nobody registered is a question
        std::fs::write(d.path().join("src/extra.rs"), "fn extra() {}\n").unwrap();
        let c = collect(d.path(), &[]).unwrap();
        assert_eq!(c.questions.len(), 1, "{c:?}");
        assert_eq!(c.questions[0]["file"], "src/extra.rs");
    }

    #[cfg(unix)]
    #[test]
    fn a_rename_without_the_command_is_matched_by_inode() {
        let d = checked_out();
        let from = d.path().join("src/core/api/math/double.rs");
        let to = d.path().join("src/core/api/math/twice.rs");
        // the tag is removed first, so the inode is the signal that has to work
        let _ = xattr::remove(&from, XATTR);
        std::fs::rename(&from, &to).unwrap();
        std::fs::write(&to, "fn twice(x: i32) -> i32 {\n    x + x\n}\n").unwrap();
        let _ = xattr::remove(&to, XATTR);
        let c = collect(d.path(), &[]).unwrap();
        assert!(c.questions.is_empty(), "{c:?}");
        assert_eq!(
            c.matched,
            vec![(
                "src/core/api/math/double.rs".to_string(),
                "src/core/api/math/twice.rs".to_string(),
                "inode"
            )]
        );
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0]["node"], "code/p.double", "still the same node");
        let m = Manifest::load(d.path());
        assert!(m.files.contains_key("src/core/api/math/twice.rs"));
        assert!(!m.files.contains_key("src/core/api/math/double.rs"));
    }

    #[cfg(unix)]
    #[test]
    fn a_delete_and_recreate_is_matched_by_content_similarity() {
        let d = checked_out();
        let from = d.path().join("src/core/api/auth/login.rs");
        let to = d.path().join("src/core/api/auth/sign_in.rs");
        // what an editor or an agent does: a new file with nearly the same text, the old gone.
        // A placeholder holds the old inode so the new file cannot be given it again.
        let text = LOGIN.replace("audit(user, ok);", "audit(user, ok);\n    count(ok);");
        let hold = d.path().join("hold.tmp");
        std::fs::rename(&from, &hold).unwrap();
        std::fs::write(&to, &text).unwrap();
        let m = Manifest::load(d.path());
        assert_ne!(inode_of(&to), m.files["src/core/api/auth/login.rs"].inode);
        assert!(hint_of(&to).is_none(), "a new file carries no tag");
        let c = collect(d.path(), &[]).unwrap();
        assert!(c.questions.is_empty(), "{c:?}");
        assert_eq!(c.matched.len(), 1);
        assert_eq!(c.matched[0].2, "content");
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0]["node"], "code/p.login");
        assert_eq!(c.files[0]["path"], "src/core/api/auth/sign_in.rs");
    }

    #[cfg(unix)]
    #[test]
    fn the_tag_pairs_a_copied_file_with_its_node() {
        let d = checked_out();
        let from = d.path().join("src/core/api/math/double.rs");
        if hint_of(&from).is_none() {
            eprintln!("this file system keeps no extended attributes: nothing to test");
            return;
        }
        // a new file (new inode) with different text, carrying the old file's tag
        let to = d.path().join("src/core/api/math/other.rs");
        std::fs::write(&to, "fn other() -> u8 {\n    7\n}\n").unwrap();
        xattr::set(&to, XATTR, b"code/p.double").unwrap();
        std::fs::rename(&from, d.path().join("hold.tmp")).unwrap();
        let c = collect(d.path(), &[]).unwrap();
        assert_eq!(c.matched.len(), 1, "{c:?}");
        assert_eq!(c.matched[0].2, "tag");
        assert_eq!(c.files[0]["node"], "code/p.double");
    }

    #[test]
    fn an_unknown_file_stops_the_submission_with_a_question_naming_it() {
        let d = checked_out();
        std::fs::write(
            d.path().join("src/core/api/math/extra.rs"),
            "fn extra() -> u8 {\n    1\n}\n",
        )
        .unwrap();
        let c = collect(d.path(), &[]).unwrap();
        assert_eq!(c.questions.len(), 1, "{c:?}");
        assert_eq!(c.questions[0]["file"], "src/core/api/math/extra.rs");
        let q = c.questions[0]["question"].as_str().unwrap();
        assert!(
            q.contains("kodehub new-file src/core/api/math/extra.rs"),
            "{q}"
        );
        assert!(q.contains("kodehub move-file"), "{q}");
        // files that are not source, and the CLI's own directory, are not asked about
        std::fs::write(d.path().join("notes.txt"), "x").unwrap();
        assert_eq!(collect(d.path(), &[]).unwrap().questions.len(), 1);
        // answered with new-file: it is submitted as a new node of that component
        new_file(
            d.path(),
            Path::new("src/core/api/math/extra.rs"),
            "math",
            &[],
            &[],
        )
        .unwrap();
        let c = collect(d.path(), &[]).unwrap();
        assert!(c.questions.is_empty(), "{c:?}");
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0]["component"], "math");
        assert!(c.files[0].get("node").is_none());
    }

    #[test]
    fn a_deleted_file_is_asked_about_not_taken_as_a_deleted_node() {
        let d = checked_out();
        std::fs::remove_file(d.path().join("src/core/api/math/double.rs")).unwrap();
        let c = collect(d.path(), &[]).unwrap();
        assert!(c.files.is_empty());
        assert_eq!(c.questions.len(), 1);
        assert_eq!(c.questions[0]["file"], "src/core/api/math/double.rs");
        assert!(c.questions[0]["question"]
            .as_str()
            .unwrap()
            .contains("code/p.double"));
    }

    #[test]
    fn new_file_and_move_file_keep_the_manifest() {
        let d = checked_out();
        // new-file creates and registers; move-file renames a tracked file and a new one
        let rel = new_file(
            d.path(),
            Path::new("tests/core/api/math/double_test.rs"),
            "math",
            &["code/p.double".into()],
            &["r1".into()],
        )
        .unwrap();
        assert_eq!(rel, "tests/core/api/math/double_test.rs");
        assert!(d.path().join(&rel).exists());
        move_file(
            d.path(),
            Path::new(&rel),
            Path::new("tests/core/api/math/doubles.rs"),
        )
        .unwrap();
        move_file(
            d.path(),
            Path::new("src/core/api/math/double.rs"),
            Path::new("src/core/api/math/arith/double.rs"),
        )
        .unwrap();
        let m = Manifest::load(d.path());
        assert_eq!(
            m.files["src/core/api/math/arith/double.rs"].node,
            "code/p.double"
        );
        assert_eq!(
            m.new["tests/core/api/math/doubles.rs"].tests_for,
            vec!["code/p.double".to_string()]
        );
        assert!(d.path().join("src/core/api/math/arith/double.rs").exists());
        assert!(!d.path().join("src/core/api/math/double.rs").exists());
        // the moved file is unchanged, so nothing is submitted for it; the empty new file is
        // asked about
        let c = collect(d.path(), &[]).unwrap();
        assert!(c.files.is_empty(), "{c:?}");
        assert_eq!(c.questions.len(), 1);
        assert!(c.questions[0]["question"]
            .as_str()
            .unwrap()
            .contains("is empty"));
        // refusals
        assert!(new_file(d.path(), Path::new("../outside.rs"), "math", &[], &[]).is_err());
        assert!(new_file(d.path(), Path::new("notes.txt"), "math", &[], &[]).is_err());
        assert!(new_file(d.path(), Path::new(".kodehub/x.rs"), "math", &[], &[]).is_err());
        assert!(move_file(d.path(), Path::new("nope.rs"), Path::new("x.rs")).is_err());
        assert!(move_file(
            d.path(),
            Path::new("src/core/api/math/arith/double.rs"),
            Path::new("src/core/api/auth/login.rs")
        )
        .is_err());
    }

    #[test]
    fn an_edit_the_hub_now_holds_is_not_submitted_again() {
        let d = checked_out();
        let file = d.path().join("src/core/api/math/double.rs");
        let edited = DOUBLE.replace("* 2", "* 2 // checked");
        std::fs::write(&file, &edited).unwrap();
        assert_eq!(collect(d.path(), &[]).unwrap().files.len(), 1);
        // submitted and accepted: at the next checkout the hub has what is here. The other
        // file was edited too and the hub does not have that, so it sends its own and the
        // edit is kept and still to be submitted
        let login = d.path().join("src/core/api/auth/login.rs");
        std::fs::write(&login, LOGIN.replace("audit(user, ok);", "")).unwrap();
        let (have, _) = have(d.path());
        assert_eq!(have["code/p.double"], file_hash(&edited));
        let w = write_checkout(
            d.path(),
            &json!({"files": [{"node": "code/p.login", "path": "src/core/api/auth/login.rs", "hash": file_hash(LOGIN), "version": "code_versions/p.v2", "content": LOGIN}],
                    "unchanged": ["code/p.double"]}),
        )
        .unwrap();
        assert_eq!(w.kept, vec!["src/core/api/auth/login.rs".to_string()]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        let m = Manifest::load(d.path());
        assert_eq!(
            m.files["src/core/api/math/double.rs"].hash,
            file_hash(&edited)
        );
        assert_eq!(m.files["src/core/api/auth/login.rs"].hash, file_hash(LOGIN));
        let c = collect(d.path(), &[]).unwrap();
        assert_eq!(c.unchanged, vec!["code/p.double".to_string()]);
        assert_eq!(c.files.len(), 1, "{c:?}");
        assert_eq!(c.files[0]["node"], "code/p.login");
    }

    #[test]
    fn a_new_file_becomes_its_nodes_file_at_the_checkout_after_it_was_accepted() {
        const TEST_V1: &str = "#[test]\nfn double_works() {\n    assert_eq!(double(2), 4);\n}\n";
        const TEST_V2: &str = "#[test]\nfn double_works() {\n    assert_eq!(double(2), 4);\n    assert_eq!(double(0), 0);\n}\n";
        const OTHER: &str = "#[test]\nfn login_works() {\n    assert!(login(\"a\", \"b\"));\n}\n";
        let hub = |content: &str| {
            json!({"files": [{"node": "tests/p.double_works", "path": "tests/core/api/math/double_works.rs",
                              "hash": file_hash(content), "version": "test_versions/p.t1", "content": content}],
                   "unchanged": ["code/p.double", "code/p.login"]})
        };
        let add = |d: &Path, rel: &str, text: &str| {
            new_file(d, Path::new(rel), "math", &["code/p.double".into()], &[]).unwrap();
            std::fs::write(d.join(rel), text).unwrap();
        };
        // submitted any number of times before it is accepted, it is sent as new each time:
        // it has no node yet, and the hub keeps one proposal per name
        let d = checked_out();
        add(d.path(), "tests/mine/doubles.rs", TEST_V1);
        add(d.path(), "tests/mine/logins.rs", OTHER);
        for _ in 0..2 {
            let c = collect(d.path(), &[]).unwrap();
            assert!(c.questions.is_empty(), "{c:?}");
            assert_eq!(c.files.len(), 2);
            assert!(c
                .files
                .iter()
                .all(|f| f["component"] == "math" && f["node"].is_null()));
        }
        // accepted: the next checkout sends the node. The file that is here is its file, in
        // the place the agent chose, and nothing is written a second time
        let w = write_checkout(d.path(), &hub(TEST_V1)).unwrap();
        assert_eq!(w.written, vec!["tests/mine/doubles.rs".to_string()]);
        assert!(!d
            .path()
            .join("tests/core/api/math/double_works.rs")
            .exists());
        let m = Manifest::load(d.path());
        assert_eq!(
            m.files["tests/mine/doubles.rs"].node,
            "tests/p.double_works"
        );
        assert_eq!(m.files["tests/mine/doubles.rs"].hash, file_hash(TEST_V1));
        assert_eq!(
            m.new.keys().collect::<Vec<_>>(),
            vec!["tests/mine/logins.rs"],
            "the other new file is still new"
        );
        let c = collect(d.path(), &[]).unwrap();
        assert_eq!(c.files.len(), 1, "only the file that is still new: {c:?}");
        assert_eq!(c.files[0]["path"], "tests/mine/logins.rs");
        assert!(c.unchanged.contains(&"tests/p.double_works".to_string()));
        // an edit made to it afterwards is a change to that node, not a second new node
        std::fs::write(d.path().join("tests/mine/doubles.rs"), TEST_V2).unwrap();
        let c = collect(d.path(), &["tests/mine/doubles.rs".to_string()]).unwrap();
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0]["node"], "tests/p.double_works");

        // edited after it was submitted and before the checkout: the edit is kept, and it is
        // a change to the node (at the hub's own path too, where it would be overwritten)
        for rel in [
            "tests/mine/doubles.rs",
            "tests/core/api/math/double_works.rs",
        ] {
            let d = checked_out();
            add(d.path(), rel, TEST_V2);
            let w = write_checkout(d.path(), &hub(TEST_V1)).unwrap();
            assert_eq!(w.kept, vec![rel.to_string()]);
            assert!(w.written.is_empty());
            assert_eq!(
                std::fs::read_to_string(d.path().join(rel)).unwrap(),
                TEST_V2
            );
            let m = Manifest::load(d.path());
            assert!(m.new.is_empty());
            assert_eq!(m.files[rel].node, "tests/p.double_works");
            let c = collect(d.path(), &[]).unwrap();
            assert!(c.questions.is_empty(), "{c:?}");
            assert_eq!(c.files.len(), 1);
            assert_eq!(c.files[0]["node"], "tests/p.double_works");
            assert_eq!(c.files[0]["content"], TEST_V2);
        }
    }

    #[test]
    fn one_file_at_a_time() {
        let d = checked_out();
        std::fs::write(
            d.path().join("src/core/api/math/double.rs"),
            DOUBLE.replace("* 2", "* 4"),
        )
        .unwrap();
        std::fs::write(
            d.path().join("src/core/api/auth/login.rs"),
            LOGIN.replace("ok\n}", "!ok\n}"),
        )
        .unwrap();
        let c = collect(d.path(), &["src/core/api/auth/login.rs".to_string()]).unwrap();
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0]["node"], "code/p.login");
        let c = collect(d.path(), &[]).unwrap();
        assert_eq!(c.files.len(), 2);
    }
}
