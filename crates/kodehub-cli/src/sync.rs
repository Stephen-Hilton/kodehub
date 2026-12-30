//! Bidirectional Git sync, run here on the customer's machine (build spec C-4, C-19; A4.2 to
//! A4.4). The hub never runs Git: this module does, and talks to the hub only through its API.
//!
//! **Push.** The CLI asks the hub what is ready at the project's granularity
//! (`GET /api/sync/plan`), asks for the repository layout of each thing that is
//! (`POST /api/sync/export`), writes the files into its clone, and makes **one commit per
//! sync**. A release sync tags the commit with the release label. Then it tells the hub which
//! commit it pushed.
//!
//! **Pull.** The CLI looks at every commit on the remote it has not seen that it did not make
//! itself. For each, the files whose path and hash differ from the manifest the commit was made
//! on top of go to the hub (`POST /api/sync/pull`), labelled with the release that manifest
//! names. The hub makes a work item; it does not change its code.
//!
//! The manifest (`.kodehub/manifest.json`, committed with the files) maps every path to its
//! node, so a file renamed or moved in Git still maps back to the right node (C-18).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use kodehub_core::gitsync::{COMMIT_TRAILER, MANIFEST_PATH};
use kodehub_core::nodefile::file_hash;
use serde_json::{json, Value};

use crate::files::{Entry, Manifest};
use crate::Client;

/// Where and how to sync. Anything left out comes from the project's `git_sync_remote`
/// setting, then from defaults.
#[derive(Debug, Clone, Default)]
pub struct SyncOpts {
    /// The repository: anything `git` accepts (a URL, an SSH address, a path).
    pub remote: Option<String>,
    pub branch: Option<String>,
    /// The CLI's own clone. Default: `.kodehub/sync/<project>` under the working directory.
    pub dir: Option<PathBuf>,
}

pub(crate) fn git_cmd(dir: &Path) -> std::process::Command {
    let mut c = std::process::Command::new("git");
    c.current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        // the same result on every machine: no pager, no localised messages, no hooks of
        // the user's template directory deciding what a sync commits
        .env("LC_ALL", "C")
        .env("GIT_PAGER", "cat");
    c
}

/// Run `git` in `dir` and return what it printed. Fails with Git's own message.
pub fn git_out(dir: &Path, args: &[&str]) -> Result<String> {
    let out = git_cmd(dir)
        .args(args)
        .output()
        .context("cannot run `git`: is Git installed on this machine?")?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git_cmd(dir).args(args).output()?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

fn git_ok(dir: &Path, args: &[&str]) -> bool {
    git_cmd(dir)
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// The identity of the commits the sync makes (`KODEHUB_GIT_NAME` / `KODEHUB_GIT_EMAIL`
/// change it).
fn identity() -> (String, String) {
    (
        std::env::var("KODEHUB_GIT_NAME").unwrap_or_else(|_| "Kodehub".into()),
        std::env::var("KODEHUB_GIT_EMAIL").unwrap_or_else(|_| "sync@kodehub.invalid".into()),
    )
}

fn plain(what: &str, s: &str) -> Result<()> {
    if s.is_empty() || s.starts_with('-') {
        bail!("`{s}` is not a {what}");
    }
    Ok(())
}

/// The CLI's clone of the repository it syncs with.
pub struct Repo {
    pub dir: PathBuf,
    pub remote: String,
    pub branch: String,
}

impl Repo {
    /// Open (or make) the clone and bring it to the remote branch's head. The clone is the
    /// CLI's own: anything in it that is not on the remote is dropped.
    pub fn open(dir: &Path, remote: &str, branch: &str) -> Result<Repo> {
        plain("repository address", remote)?;
        plain("branch name", branch)?;
        std::fs::create_dir_all(dir)?;
        let r = Repo {
            dir: dir.to_path_buf(),
            remote: remote.to_string(),
            branch: branch.to_string(),
        };
        if !dir.join(".git").exists() {
            git_out(dir, &["init", "--quiet", "-b", branch])?;
            git_out(dir, &["remote", "add", "origin", remote])?;
        } else {
            git_out(dir, &["remote", "set-url", "origin", remote])?;
        }
        // never write a symlink, whatever the machine's default is (C-17)
        git_out(dir, &["config", "core.symlinks", "false"])?;
        git_out(dir, &["config", "core.autocrlf", "false"])?;
        r.refresh()?;
        Ok(r)
    }

    /// The repository address as it may leave this machine (to the hub, or into output): a
    /// credential given on `--remote` is used by Git here and goes no further.
    pub fn shown_remote(&self) -> String {
        kodehub_core::gitsync::redact_remote(&self.remote)
    }

    fn remote_ref(&self) -> String {
        format!("refs/remotes/origin/{}", self.branch)
    }

    /// Fetch the branch and its tags and put the working tree on its head.
    pub fn refresh(&self) -> Result<()> {
        let heads = git_out(
            &self.dir,
            &[
                "ls-remote",
                "--heads",
                "origin",
                &format!("refs/heads/{}", self.branch),
            ],
        )?;
        if heads.trim().is_empty() {
            return Ok(());
        }
        let spec = format!("+refs/heads/{}:{}", self.branch, self.remote_ref());
        git_out(&self.dir, &["fetch", "--quiet", "--tags", "origin", &spec])?;
        let target = self.remote_ref();
        git_out(
            &self.dir,
            &[
                "checkout",
                "--quiet",
                "--force",
                "-B",
                &self.branch,
                &target,
            ],
        )?;
        git_out(&self.dir, &["reset", "--quiet", "--hard", &target])?;
        git_out(&self.dir, &["clean", "--quiet", "-fd"])?;
        Ok(())
    }

    pub fn head(&self) -> Option<String> {
        git_out(&self.dir, &["rev-parse", "--verify", "--quiet", "HEAD"])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn show(&self, commit: &str, path: &str) -> Option<Vec<u8>> {
        git_bytes(&self.dir, &["show", &format!("{commit}:{path}")]).ok()
    }

    /// The manifest as it was committed at `commit`.
    pub fn manifest_at(&self, commit: &str) -> Option<Manifest> {
        let b = self.show(commit, MANIFEST_PATH)?;
        serde_json::from_slice(&b).ok()
    }

    fn message(&self, commit: &str) -> String {
        git_out(&self.dir, &["log", "-1", "--format=%B", commit]).unwrap_or_default()
    }
}

/// True when a commit message carries the trailer of a commit the sync made.
pub fn is_sync_message(message: &str) -> bool {
    let t = format!("{COMMIT_TRAILER}:");
    message.lines().any(|l| l.trim_start().starts_with(&t))
}

fn safe_join(dir: &Path, rel: &str) -> Result<PathBuf> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || rel
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == ".." || p == ".git")
    {
        bail!("`{rel}` is not a path inside the repository");
    }
    Ok(dir.join(rel))
}

/// Write one file of the layout. A symlink in the way is replaced by a regular file: the
/// layout holds none (C-17).
fn write_file(dir: &Path, rel: &str, content: &str) -> Result<()> {
    let full = safe_join(dir, rel)?;
    if let Some(p) = full.parent() {
        std::fs::create_dir_all(p)?;
    }
    if let Ok(md) = std::fs::symlink_metadata(&full) {
        if md.file_type().is_symlink() || md.is_dir() {
            if md.is_dir() {
                std::fs::remove_dir_all(&full)?;
            } else {
                std::fs::remove_file(&full)?;
            }
        }
    }
    std::fs::write(&full, content)?;
    Ok(())
}

fn remove_file(dir: &Path, rel: &str) {
    let Ok(full) = safe_join(dir, rel) else {
        return;
    };
    let _ = std::fs::remove_file(&full);
    // folders left empty go too, up to the repository's top
    let mut d = full.parent();
    while let Some(p) = d {
        if p == dir || std::fs::remove_dir(p).is_err() {
            break;
        }
        d = p.parent();
    }
}

/// Every file under `dir`, as repository paths.
fn walk_files(top: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            walk_files(top, &p, out);
        } else if let Ok(rel) = p.strip_prefix(top) {
            out.push(
                rel.components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
    }
}

/// Which files of an export one sync writes.
#[derive(Debug, Clone, PartialEq)]
enum Scope {
    /// Everything: a release, or a timer run.
    All,
    /// One context or container (its folder under `src/` and `tests/`), and the
    /// project-level files.
    Unit { field: &'static str, node: String },
}

impl Scope {
    /// `above`: the context a container unit sits in. Its own files (its README) travel with
    /// the container, so the folder above the container is never without its README and the
    /// top README's link to it leads somewhere (C-15, C-16).
    fn holds(&self, f: &Value, above: Option<&str>) -> bool {
        match self {
            Scope::All => true,
            Scope::Unit { field, node } => {
                f[*field] == json!(node)
                    || (f["context"].is_null() && f["container"].is_null())
                    || (*field == "container"
                        && f["container"].is_null()
                        && above.is_some_and(|a| f["context"] == json!(a)))
            }
        }
    }
    /// The context of a container unit, read from the files the export lists for it.
    fn above(&self, export: &Value) -> Option<String> {
        match self {
            Scope::Unit { field, node } if *field == "container" => export["files"]
                .as_array()?
                .iter()
                .find(|f| f["container"] == json!(node))
                .and_then(|f| f["context"].as_str().map(str::to_string)),
            _ => None,
        }
    }
    /// True when a path the manifest tracks is this scope's to delete.
    fn owns_path(&self, path: &str, dir: &str) -> bool {
        match self {
            Scope::All => true,
            Scope::Unit { .. } => {
                path.starts_with(&format!("src/{dir}/"))
                    || path.starts_with(&format!("tests/{dir}/"))
            }
        }
    }
}

/// What one sync did to the clone.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Applied {
    pub written: Vec<String>,
    pub removed: Vec<String>,
}

/// Write an export into the clone and bring the manifest in step.
fn apply_export(repo: &Repo, export: &Value, scope: &Scope, unit_dir: &str) -> Result<Applied> {
    let mut m = Manifest::load(&repo.dir);
    let mut out = Applied::default();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut paths_by_node: BTreeMap<String, String> = BTreeMap::new();
    let above = scope.above(export);
    for f in export["files"].as_array().cloned().unwrap_or_default() {
        let (Some(path), Some(node), Some(hash)) =
            (f["path"].as_str(), f["node"].as_str(), f["hash"].as_str())
        else {
            continue;
        };
        if !seen.insert(path.to_string()) {
            bail!("the hub's layout names `{path}` twice: one path stands for one node");
        }
        // one canonical path per node, for everything that is not a document of the node
        if matches!(f["kind"].as_str(), Some("code" | "test" | "module")) {
            if let Some(other) = paths_by_node.insert(node.to_string(), path.to_string()) {
                bail!("the hub's layout writes {node} at both `{other}` and `{path}`");
            }
        }
        if !scope.holds(&f, above.as_deref()) {
            continue;
        }
        if let Some(content) = f["content"].as_str() {
            let on_disk = std::fs::read_to_string(safe_join(&repo.dir, path)?).ok();
            if on_disk.as_deref() != Some(content) {
                write_file(&repo.dir, path, content)?;
                out.written.push(path.to_string());
            }
        } else if !safe_join(&repo.dir, path)?.is_file() {
            bail!("the hub left out `{path}`, which is not in the clone");
        }
        m.files.insert(
            path.to_string(),
            Entry {
                node: node.to_string(),
                hash: hash.to_string(),
                version: f["version"].as_str().unwrap_or("").to_string(),
                inode: 0,
                generated: f["generated"] == true,
                kind: f["kind"].as_str().unwrap_or("").to_string(),
            },
        );
    }
    // what the hub no longer has goes from the repository. `src/` and `tests/` are the graph
    // and nothing else: a file there that stands for no node (a file moved or added in Git,
    // which the hub has as a work item) is removed, so a node is never at two paths (C-17)
    let mut gone: BTreeSet<String> = m
        .files
        .keys()
        .filter(|p| !seen.contains(*p) && scope.owns_path(p, unit_dir))
        .cloned()
        .collect();
    for root in SOURCE_ROOTS {
        let mut on_disk = Vec::new();
        walk_files(
            &repo.dir,
            &repo.dir.join(root.trim_end_matches('/')),
            &mut on_disk,
        );
        gone.extend(on_disk.into_iter().filter(|p| {
            !seen.contains(p)
                && match scope {
                    Scope::All => true,
                    Scope::Unit { .. } => scope.owns_path(p, unit_dir),
                }
        }));
    }
    for p in gone {
        remove_file(&repo.dir, &p);
        m.files.remove(&p);
        out.removed.push(p);
    }
    m.new.clear();
    m.release = Some(json!({
        "key": export["release"]["key"], "label": export["release"]["label"],
        "root_hash": export["release"]["root_hash"], "project": export["project"],
    }));
    let dirs: BTreeMap<String, String> =
        serde_json::from_value(export["dirs"].clone()).unwrap_or_default();
    match scope {
        Scope::All => m.dirs = dirs,
        Scope::Unit { .. } => m.dirs.extend(dirs),
    }
    m.save(&repo.dir)?;
    Ok(out)
}

/// What the clone holds, by path, for the hub to leave out what is the same.
fn have(repo: &Repo) -> BTreeMap<String, String> {
    let m = Manifest::load(&repo.dir);
    let mut out = BTreeMap::new();
    for path in m.files.keys() {
        if let Ok(full) = safe_join(&repo.dir, path) {
            if let Ok(text) = std::fs::read_to_string(full) {
                out.insert(path.clone(), file_hash(&text));
            }
        }
    }
    out
}

/// Commit everything as one commit. `None` when there is nothing to commit, unless `always`
/// (a release has a commit of its own even when its files are what the repository holds).
fn commit(repo: &Repo, message: &str, always: bool) -> Result<Option<String>> {
    git_out(&repo.dir, &["add", "-A", "."])?;
    if !always && git_ok(&repo.dir, &["diff", "--cached", "--quiet"]) && repo.head().is_some() {
        return Ok(None);
    }
    let (name, email) = identity();
    git_out(
        &repo.dir,
        &[
            "-c",
            &format!("user.name={name}"),
            "-c",
            &format!("user.email={email}"),
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "--no-verify",
            "--allow-empty",
            "-m",
            message,
        ],
    )?;
    Ok(repo.head())
}

fn resolve(opts: &SyncOpts, plan: &Value, workdir: &Path) -> Result<(String, String, PathBuf)> {
    let remote = opts
        .remote
        .clone()
        .or_else(|| plan["remote"]["repo_url"].as_str().map(str::to_string))
        .ok_or_else(|| {
            anyhow!(
                "no repository to sync with: give --remote <url>, or set the project's \
                 `git_sync_remote` setting"
            )
        })?;
    let branch = opts
        .branch
        .clone()
        .or_else(|| plan["remote"]["branch"].as_str().map(str::to_string))
        .unwrap_or_else(|| "main".into());
    let project = plan["project"].as_str().unwrap_or("project");
    let dir = opts
        .dir
        .clone()
        .unwrap_or_else(|| workdir.join(crate::files::DIR).join("sync").join(project));
    Ok((remote, branch, dir))
}

/// The hub's plan for the project.
pub async fn plan(c: &Client) -> Result<Value> {
    c.call("GET", "/api/sync/plan", None).await
}

fn message_for(entry: &Value, export: &Value) -> String {
    let kind = entry["kind"].as_str().unwrap_or("");
    let label = export["release"]["label"].as_str().unwrap_or("");
    let root = export["release"]["root_hash"].as_str().unwrap_or("");
    let (subject, what) = match kind {
        "release" => (format!("Release {label}"), format!("release {label}")),
        "timer" => (
            format!(
                "Timer sync at {} (release {label}, in progress)",
                export["as_of"].as_str().unwrap_or("")
            ),
            format!("timer {label}"),
        ),
        k => (
            format!(
                "{} complete: {} (release {label})",
                if k == "context" {
                    "Context"
                } else {
                    "Container"
                },
                entry["name"].as_str().unwrap_or("")
            ),
            format!("{k} {}", entry["node"].as_str().unwrap_or("")),
        ),
    };
    format!("{subject}\n\n{COMMIT_TRAILER}: {what}\nKodehub-Release: {label}\nKodehub-Root-Hash: {root}\n")
}

/// Sync one thing the plan names: exactly one commit (none when a context, a container or a
/// timer run changed nothing), a tag for a release, a push, and a note to the hub.
async fn push_one(c: &Client, repo: &Repo, entry: &Value) -> Result<Value> {
    let kind = entry["kind"].as_str().unwrap_or("").to_string();
    let scope = match kind.as_str() {
        "context" => Scope::Unit {
            field: "context",
            node: entry["node"].as_str().unwrap_or("").to_string(),
        },
        "container" => Scope::Unit {
            field: "container",
            node: entry["node"].as_str().unwrap_or("").to_string(),
        },
        _ => Scope::All,
    };
    let export = c
        .call(
            "POST",
            "/api/sync/export",
            Some(&json!({"release": entry["release"], "have": have(repo),
                         "since": entry["since"]})),
        )
        .await?;
    let before = repo.head();
    let applied = apply_export(repo, &export, &scope, entry["dir"].as_str().unwrap_or(""))?;
    // a release always gets its own commit; anything else only when something changed
    let made = if kind == "release" || !applied.written.is_empty() || !applied.removed.is_empty() {
        commit(repo, &message_for(entry, &export), kind == "release")?
    } else {
        // nothing of this scope changed: put the manifest back as it was committed
        if before.is_some() {
            git_out(&repo.dir, &["checkout", "--quiet", "--", MANIFEST_PATH]).ok();
        }
        None
    };
    let mut tag = Value::Null;
    if let Some(sha) = &made {
        let mut refs = vec![format!("HEAD:refs/heads/{}", repo.branch)];
        if kind == "release" {
            let t = entry["tag"]
                .as_str()
                .or(entry["label"].as_str())
                .unwrap_or("")
                .to_string();
            plain("tag", &t)?;
            if git_ok(
                &repo.dir,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/tags/{t}"),
                ],
            ) {
                bail!("the repository already has a tag `{t}`: a release label is used once");
            }
            let (name, email) = identity();
            git_out(
                &repo.dir,
                &[
                    "-c",
                    &format!("user.name={name}"),
                    "-c",
                    &format!("user.email={email}"),
                    "-c",
                    "tag.gpgsign=false",
                    "tag",
                    "-a",
                    &t,
                    "-m",
                    &format!("Release {t}"),
                    sha,
                ],
            )?;
            refs.push(format!("refs/tags/{t}"));
            tag = json!(t);
        }
        let mut args: Vec<&str> = vec!["push", "--quiet", "--atomic", "origin"];
        args.extend(refs.iter().map(String::as_str));
        if let Err(e) = git_out(&repo.dir, &args) {
            // leave the clone as the remote is, so the next run starts clean
            if let Some(t) = tag.as_str() {
                git_out(&repo.dir, &["tag", "-d", t]).ok();
            }
            repo.refresh().ok();
            return Err(e.context("the push was refused; nothing was recorded"));
        }
    }
    let record = json!({
        "kind": kind, "label": entry["label"], "release": entry["release"], "tag": tag,
        "nodes": entry["node"], "commit": made, "pushed": made.is_some(),
        "remote": repo.shown_remote(), "branch": repo.branch, "as_of": export["as_of"],
        "files": applied.written.len() + applied.removed.len(),
    });
    c.call("POST", "/api/sync/record", Some(&record)).await?;
    Ok(json!({
        "kind": kind, "label": entry["label"], "node": entry["node"], "name": entry["name"],
        "commit": made, "tag": tag, "written": applied.written, "removed": applied.removed,
        "changed_since": export["changed_since"], "as_of": export["as_of"],
    }))
}

/// One changed path of a commit.
#[derive(Debug, Clone, PartialEq)]
struct Change {
    status: char,
    new_mode: String,
    path: String,
    /// The old path of a rename.
    from: Option<String>,
}

/// `git diff --raw -M -z <a> <b>`, parsed.
fn changes(repo: &Repo, from: &str, to: &str) -> Result<Vec<Change>> {
    let raw = git_bytes(
        &repo.dir,
        &["diff", "--raw", "-M", "-z", "--no-abbrev", from, to],
    )?;
    let text = String::from_utf8_lossy(&raw).to_string();
    let mut parts = text.split('\0');
    let mut out = Vec::new();
    while let Some(head) = parts.next() {
        if head.is_empty() {
            continue;
        }
        let f: Vec<&str> = head.trim_start_matches(':').split(' ').collect();
        if f.len() < 5 {
            continue;
        }
        let status = f[4].chars().next().unwrap_or('M');
        let first = parts.next().unwrap_or("").to_string();
        let (path, from) = if matches!(status, 'R' | 'C') {
            (parts.next().unwrap_or("").to_string(), Some(first))
        } else {
            (first, None)
        };
        out.push(Change {
            status,
            new_mode: f[1].to_string(),
            path,
            from,
        });
    }
    Ok(out)
}

const SOURCE_ROOTS: &[&str] = &["src/", "tests/"];

/// The component folder a new file was put in, from the manifest's folders.
fn component_of(m: &Manifest, path: &str) -> Option<String> {
    let rest = SOURCE_ROOTS
        .iter()
        .find_map(|r| path.strip_prefix(r))?
        .rsplit_once('/')?
        .0;
    let mut dir = format!("src/{rest}");
    loop {
        if let Some(n) = m.dirs.get(&dir) {
            return Some(n.clone());
        }
        dir = dir.rsplit_once('/')?.0.to_string();
        if dir == "src" {
            return None;
        }
    }
}

/// The files of one commit that differ from the manifest it was made on top of, as the hub's
/// pull takes them. A file whose path and hash are the manifest's is left out (C-21); an edit
/// to a generated file, and a symlink, are rejected (C-17).
fn commit_files(repo: &Repo, base: &Manifest, parent: &str, commit: &str) -> Result<Value> {
    let mut files: Vec<Value> = Vec::new();
    let mut rejected: Vec<Value> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    for ch in changes(repo, parent, commit)? {
        let path = ch.path.clone();
        let old = ch.from.clone().unwrap_or_else(|| path.clone());
        let entry = base.files.get(&old);
        if path == MANIFEST_PATH || old == MANIFEST_PATH || path.starts_with(".kodehub/") {
            rejected.push(json!({"path": path,
                "reason": "the manifest is generated by Kodehub and read-only"}));
            continue;
        }
        if entry.is_some_and(|e| e.generated) {
            rejected.push(json!({"path": path,
                "reason": "generated by Kodehub and read-only: edits to it are not taken"}));
            continue;
        }
        if ch.new_mode == "120000" {
            rejected.push(json!({"path": path,
                "reason": "a symlink: the layout holds none, a node is written once at one path"}));
            continue;
        }
        let tracked = entry.is_some();
        let in_source = SOURCE_ROOTS.iter().any(|r| path.starts_with(r));
        if !tracked && !in_source {
            // not Kodehub's file (a licence, a workflow, …): the repository may hold it
            continue;
        }
        if ch.status == 'D' {
            files.push(json!({"path": path, "action": "deleted",
                              "node": entry.map(|e| e.node.clone()),
                              "base_hash": entry.map(|e| e.hash.clone())}));
            continue;
        }
        let Some(bytes) = repo.show(commit, &path) else {
            continue;
        };
        let Ok(content) = String::from_utf8(bytes) else {
            rejected.push(json!({"path": path, "reason": "not a text file"}));
            continue;
        };
        let hash = file_hash(&content);
        let renamed = ch.status == 'R' && old != path;
        if !renamed && entry.is_some_and(|e| e.hash == hash) {
            skipped.push(path);
            continue;
        }
        let mut f = json!({
            "path": path, "content": content, "hash": hash,
            "action": if renamed { "renamed" } else if tracked { "modified" } else { "added" },
            "node": entry.map(|e| e.node.clone()),
            "base_hash": entry.map(|e| e.hash.clone()),
            "kind": entry.map(|e| e.kind.clone()),
        });
        if renamed {
            f["from"] = json!(old);
        }
        if !tracked {
            f["component"] = json!(component_of(base, &path));
        }
        files.push(f);
    }
    Ok(json!({"files": files, "rejected": rejected, "skipped": skipped}))
}

/// Carry what was committed in Git to the hub: one work item per commit the sync did not make,
/// labelled with the release that commit was based on. The hub's code does not change.
async fn pull_with(c: &Client, repo: &Repo, plan: &Value) -> Result<Value> {
    let Some(head) = repo.head() else {
        return Ok(
            json!({"head": null, "commits": 0, "items": [], "note": "the repository is empty"}),
        );
    };
    if repo.manifest_at(&head).is_none() {
        return Ok(json!({"head": head, "commits": 0, "items": [],
            "note": "this repository was not written by the Kodehub sync (no manifest): \
                     bring its code in once with `kodehub import`"}));
    }
    let ours: BTreeSet<String> = plan["state"]["pushes"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| p["commit"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let last = plan["state"]["last_commit"].as_str().unwrap_or("");
    let known =
        !last.is_empty() && git_ok(&repo.dir, &["merge-base", "--is-ancestor", last, &head]);
    let commits: Vec<String> = if known {
        git_out(
            &repo.dir,
            &[
                "rev-list",
                "--reverse",
                "--first-parent",
                &format!("{last}..{head}"),
            ],
        )?
        .lines()
        .map(str::to_string)
        .collect()
    } else {
        // nothing remembered: every commit since the last one the sync made
        let all: Vec<String> = git_out(&repo.dir, &["rev-list", "--first-parent", &head])?
            .lines()
            .map(str::to_string)
            .collect();
        let mut recent: Vec<String> = all
            .into_iter()
            .take_while(|sha| !ours.contains(sha) && !is_sync_message(&repo.message(sha)))
            .collect();
        recent.reverse();
        recent
    };
    let mut items: Vec<Value> = Vec::new();
    let mut seen = 0usize;
    for sha in &commits {
        let message = repo.message(sha);
        if ours.contains(sha) || is_sync_message(&message) {
            continue;
        }
        seen += 1;
        let parent = format!("{sha}^");
        if !git_ok(&repo.dir, &["rev-parse", "--verify", "--quiet", &parent]) {
            items.push(json!({"commit": sha, "work_item": null,
                              "note": "the first commit of the repository: nothing to compare with"}));
            continue;
        }
        let Some(base) = repo.manifest_at(&parent) else {
            items.push(json!({"commit": sha, "work_item": null,
                "note": "made before the first sync (no manifest): bring it in with `kodehub import`"}));
            continue;
        };
        let Some(label) = base
            .release
            .as_ref()
            .and_then(|r| r["label"].as_str())
            .map(str::to_string)
        else {
            items.push(json!({"commit": sha, "work_item": null,
                              "note": "the manifest names no release"}));
            continue;
        };
        let found = commit_files(repo, &base, &parent, sha)?;
        let meta = git_out(&repo.dir, &["log", "-1", "--format=%an <%ae>%n%cI", sha])?;
        let mut lines = meta.lines();
        let body = json!({
            "commit": sha,
            "parent": git_out(&repo.dir, &["rev-parse", &parent])?.trim(),
            "author": lines.next().unwrap_or(""),
            "committed_at": lines.next().unwrap_or(""),
            "message": message.trim(),
            "based_on_release": label,
            "based_on": base.release,
            "remote": repo.shown_remote(), "branch": repo.branch,
            "files": found["files"], "rejected": found["rejected"],
        });
        let mut r = if found["files"].as_array().is_some_and(|a| !a.is_empty()) {
            c.call("POST", "/api/sync/pull", Some(&body)).await?
        } else {
            json!({"work_item": null, "files": 0, "skipped": [], "rejected": found["rejected"],
                   "based_on_release": label})
        };
        r["commit"] = json!(sha);
        let mut skipped: Vec<Value> = found["skipped"].as_array().cloned().unwrap_or_default();
        skipped.extend(r["skipped"].as_array().cloned().unwrap_or_default());
        r["skipped"] = json!(skipped);
        r["paths"] = json!(found["files"]
            .as_array()
            .map(|a| a.iter().map(|f| f["path"].clone()).collect::<Vec<_>>())
            .unwrap_or_default());
        items.push(r);
    }
    if plan["state"]["last_commit"].as_str() != Some(head.as_str()) {
        c.call(
            "POST",
            "/api/sync/record",
            Some(
                &json!({"kind": "pull", "commit": head, "remote": repo.shown_remote(),
                         "branch": repo.branch}),
            ),
        )
        .await?;
    }
    Ok(json!({"head": head, "commits": seen, "items": items}))
}

/// `kodehub sync pull`: check the remote for commits and send them to the hub as work items.
pub async fn pull(c: &Client, opts: &SyncOpts, workdir: &Path) -> Result<Value> {
    let plan = plan(c).await?;
    let (remote, branch, dir) = resolve(opts, &plan, workdir)?;
    let repo = Repo::open(&dir, &remote, &branch)?;
    let pulled = pull_with(c, &repo, &plan).await?;
    Ok(json!({"remote": repo.shown_remote(), "branch": branch, "pulled": pulled}))
}

/// `kodehub sync push`: sync everything the plan says is ready, one commit each. What was
/// committed in Git since the last look is read first, so no commit is ever passed over.
pub async fn push(c: &Client, opts: &SyncOpts, workdir: &Path) -> Result<Value> {
    let first = plan(c).await?;
    let (remote, branch, dir) = resolve(opts, &first, workdir)?;
    let repo = Repo::open(&dir, &remote, &branch)?;
    let pulled = pull_with(c, &repo, &first).await?;
    let plan = plan(c).await?;
    let mut pushed: Vec<Value> = Vec::new();
    for entry in plan["push"].as_array().cloned().unwrap_or_default() {
        pushed.push(push_one(c, &repo, &entry).await?);
    }
    Ok(json!({
        "remote": repo.shown_remote(), "branch": branch, "granularity": plan["granularity"],
        "pulled": pulled, "pushed": pushed, "waiting": plan["waiting"],
    }))
}

/// `kodehub sync run`: pull and push now; with `watch`, again every `every_secs` seconds (the
/// hub's plan decides what is due, the timer included).
pub async fn run(
    c: &Client,
    opts: &SyncOpts,
    workdir: &Path,
    watch: bool,
    every_secs: u64,
    mut report: impl FnMut(&Value),
) -> Result<()> {
    loop {
        match push(c, opts, workdir).await {
            Ok(v) => report(&v),
            Err(e) if watch => report(&json!({"error": format!("{e:#}")})),
            Err(e) => return Err(e),
        }
        if !watch {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_secs(every_secs.max(5))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_credential_on_the_remote_stays_on_this_machine() {
        // what Git is given is the address as typed; what the hub and the output get is not
        for (given, shown) in [
            (
                "https://someone:p@ss-SECRETTAIL@example.invalid/a.git",
                "https://example.invalid/a.git",
            ),
            (
                "https://ghp_TOKEN@example.invalid/a.git",
                "https://example.invalid/a.git",
            ),
            ("/srv/git/a@b.git", "/srv/git/a@b.git"),
            ("git@example.invalid:a/b.git", "git@example.invalid:a/b.git"),
        ] {
            let repo = Repo {
                dir: PathBuf::from("."),
                remote: given.into(),
                branch: "main".into(),
            };
            assert_eq!(repo.remote, given);
            assert_eq!(repo.shown_remote(), shown, "{given}");
        }
    }

    #[test]
    fn a_sync_commit_is_known_by_its_trailer() {
        assert!(is_sync_message(
            "Release 1.2.0\n\nKodehub-Sync: release 1.2.0\n"
        ));
        assert!(!is_sync_message(
            "Fix the login\n\nMentions Kodehub-Sync in passing\n"
        ));
        assert!(!is_sync_message("Fix the login"));
    }

    #[test]
    fn paths_stay_inside_the_repository() {
        let d = Path::new("/tmp/r");
        assert!(safe_join(d, "src/a/b.rs").is_ok());
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "src/../../x",
            ".git/config",
            "a//b",
            "a\\b",
        ] {
            assert!(safe_join(d, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_new_file_belongs_to_the_component_whose_folder_it_is_in() {
        let mut m = Manifest::default();
        m.dirs.insert("src/auth".into(), "contexts/auth".into());
        m.dirs
            .insert("src/auth/api".into(), "containers/api".into());
        m.dirs
            .insert("src/auth/api/login".into(), "components/login".into());
        assert_eq!(
            component_of(&m, "src/auth/api/login/new_thing.rs").as_deref(),
            Some("components/login")
        );
        assert_eq!(
            component_of(&m, "tests/auth/api/login/test_new.rs").as_deref(),
            Some("components/login")
        );
        assert_eq!(
            component_of(&m, "src/auth/api/extra.rs").as_deref(),
            Some("containers/api")
        );
        assert_eq!(component_of(&m, "src/other/x.rs"), None);
        assert_eq!(component_of(&m, "LICENSE"), None);
    }

    #[test]
    fn a_scope_owns_only_its_folders() {
        let s = Scope::Unit {
            field: "context",
            node: "contexts/auth".into(),
        };
        assert!(s.owns_path("src/auth/api/x.rs", "auth"));
        assert!(s.owns_path("tests/auth/api/x.rs", "auth"));
        assert!(!s.owns_path("src/authz/x.rs", "auth"));
        assert!(!s.owns_path("README.md", "auth"));
        assert!(s.holds(
            &json!({"context": "contexts/auth", "container": null}),
            None
        ));
        assert!(!s.holds(
            &json!({"context": "contexts/store", "container": null}),
            None
        ));
        // project-level files travel with any unit
        assert!(s.holds(&json!({"context": null, "container": null}), None));
        // a container carries the files of the context above it (its README), and nothing of
        // another context or another container
        let c = Scope::Unit {
            field: "container",
            node: "containers/api".into(),
        };
        let export = json!({"files": [
            {"context": "contexts/auth", "container": null, "path": "src/auth/README.md"},
            {"context": "contexts/auth", "container": "containers/api", "path": "src/auth/api/README.md"},
        ]});
        let above = c.above(&export);
        assert_eq!(above.as_deref(), Some("contexts/auth"));
        let ctx_readme = json!({"context": "contexts/auth", "container": null});
        assert!(c.holds(&ctx_readme, above.as_deref()));
        assert!(!c.holds(&ctx_readme, None));
        assert!(!c.holds(
            &json!({"context": "contexts/store", "container": null}),
            above.as_deref()
        ));
        assert!(!c.holds(
            &json!({"context": "contexts/auth", "container": "containers/db"}),
            above.as_deref()
        ));
        assert_eq!(s.above(&export), None);
        assert!(Scope::All.owns_path("anything", ""));
    }
}
