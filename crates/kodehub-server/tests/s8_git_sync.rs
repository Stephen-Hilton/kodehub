//! Build spec A4.2 to A4.4 (C-4, C-9 to C-21): the bidirectional Git sync, run by the CLI
//! against local bare repositories (no network).
//!
//! The hub in these tests never runs Git: every `git` call below is the test playing a
//! developer, or `kodehub_cli::sync` playing the CLI on the customer's machine.
mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use common::*;
use kodehub_cli::files::Manifest;
use kodehub_cli::sync::SyncOpts;
use kodehub_core::model::{Kind, Language, VersionContent};
use kodehub_store::NewSymbol;
use serde_json::{json, Value};

// ---------------------------------------------------------------------- helpers

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Dev",
            "-c",
            "user.email=dev@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.symlinks=true",
        ])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// A bare repository standing in for GitHub, and the places the CLI and a developer work in.
struct Remote {
    _tmp: tempfile::TempDir,
    bare: PathBuf,
    /// The CLI's working directory (its clone goes under `.kodehub/sync/`).
    work: PathBuf,
    /// A developer's clone.
    dev: PathBuf,
}

impl Remote {
    fn new() -> Remote {
        let tmp = tempfile::tempdir().unwrap();
        let bare = tmp.path().join("remote.git");
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "-q", "--bare", "-b", "main"]);
        let work = tmp.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let dev = tmp.path().join("dev");
        Remote {
            _tmp: tmp,
            bare,
            work,
            dev,
        }
    }
    fn url(&self) -> String {
        self.bare.display().to_string()
    }
    fn opts(&self) -> SyncOpts {
        SyncOpts {
            remote: Some(self.url()),
            branch: Some("main".into()),
            dir: None,
        }
    }
    /// Commits on the remote's main branch, newest first.
    fn commits(&self) -> Vec<String> {
        let out = std::process::Command::new("git")
            .current_dir(&self.bare)
            .args(["rev-list", "refs/heads/main"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_string)
            .collect()
    }
    /// Every path of the remote's head with its file mode.
    fn tree(&self) -> BTreeMap<String, String> {
        git(&self.bare, &["ls-tree", "-r", "refs/heads/main"])
            .lines()
            .filter_map(|l| {
                let (meta, path) = l.split_once('\t')?;
                Some((
                    path.to_string(),
                    meta.split(' ').next().unwrap_or("").to_string(),
                ))
            })
            .collect()
    }
    fn file(&self, path: &str) -> String {
        git(&self.bare, &["show", &format!("refs/heads/main:{path}")])
    }
    fn manifest(&self) -> Manifest {
        serde_json::from_str(&self.file(".kodehub/manifest.json")).unwrap()
    }
    /// The developer's clone, at the remote's head.
    fn dev_clone(&self) -> PathBuf {
        if self.dev.exists() {
            git(&self.dev, &["pull", "-q", "--ff-only"]);
        } else {
            git(
                self.bare.parent().unwrap(),
                &["clone", "-q", &self.url(), "dev"],
            );
        }
        self.dev.clone()
    }
    fn dev_commit(&self, message: &str) -> String {
        git(&self.dev, &["add", "-A"]);
        git(&self.dev, &["commit", "-q", "-m", message]);
        git(&self.dev, &["push", "-q", "origin", "HEAD:main"]);
        git(&self.dev, &["rev-parse", "HEAD"]).trim().to_string()
    }
}

/// The CLI as a customer runs it: its own token, the hub's address, the project.
fn cli(t: &TestServer) -> kodehub_cli::Client {
    let mut c = kodehub_cli::Client::new(&t.url);
    c.token = Some(t.pat.clone());
    c.project = t.store.project_id();
    c
}

async fn seeded(prefix: &str) -> TestServer {
    let t = TestServer::start(prefix).await;
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    t
}

/// Record a formal pass for every test of the current release, except `skip`.
async fn pass_all_but(t: &TestServer, skip: &[&str]) {
    let g = t.store.load_code_graph().await.unwrap();
    for sym in g.symbols.values() {
        if sym.kind != Kind::Test || skip.iter().any(|s| sym.id.ends_with(s)) {
            continue;
        }
        let doc = json!({"test": sym.id, "test_version": sym.version,
                         "closure_hash": g.closure_hash(&sym.id).unwrap(),
                         "status": "pass", "formal": true, "output": "ok"});
        t.store.record_test_log(doc, None).await.unwrap();
    }
}

async fn current_key(t: &TestServer) -> String {
    let id = t.store.current_release().await.unwrap();
    kodehub_store::key_of(&id).to_string()
}

async fn freeze_current(t: &TestServer) {
    let k = current_key(t).await;
    t.uok("POST", &format!("/api/releases/{k}/freeze"), None)
        .await;
}

async fn set_project(t: &TestServer, key: &str, value: Value) -> (u16, Value) {
    let pid = t.store.project_id().unwrap();
    t.ui(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/{key}"),
        Some(json!({"value": value})),
    )
    .await
}

async fn counts(t: &TestServer) -> Value {
    t.store
        .aql(
            "RETURN {code: COUNT(FOR x IN @@code_versions RETURN 1),
                     tests: COUNT(FOR x IN @@test_versions RETURN 1),
                     docs: COUNT(FOR x IN @@doc_versions RETURN 1),
                     contains: COUNT(FOR x IN @@contains RETURN 1),
                     has_version: COUNT(FOR x IN @@has_version RETURN 1)}",
            json!({}),
        )
        .await
        .unwrap()[0]
        .clone()
}

async fn git_items(t: &TestServer) -> Vec<Value> {
    let pid = t.store.project_id().unwrap();
    let mut v: Vec<Value> = t
        .store
        .list_work_items(Some(&pid), None, 500)
        .await
        .unwrap()
        .into_iter()
        .filter(|w| w["kind"] == "git_change")
        .collect();
    v.sort_by(|a, b| a["created_at"].as_str().cmp(&b["created_at"].as_str()));
    v
}

async fn body_of(t: &TestServer, symbol: &str) -> String {
    t.ok("GET", &format!("/api/symbols/{symbol}"), None).await["version"]["body"]
        .as_str()
        .unwrap()
        .to_string()
}

/// An agent changes a node inside Kodehub (the store's own write path, not Git).
async fn hub_edit(t: &TestServer, symbol: &str, body: &str) {
    let g = t.store.load_code_graph().await.unwrap();
    let mut content = g
        .version(&g.symbol(&t.q(symbol)).unwrap().version)
        .unwrap()
        .clone();
    content.body = body.to_string();
    let out = t
        .store
        .write_version(symbol, &content, "users/tester")
        .await
        .unwrap();
    assert!(out.changed, "{symbol} took a new version");
}

fn path_of(m: &Manifest, node_suffix: &str) -> String {
    let hits: Vec<&String> = m
        .files
        .iter()
        .filter(|(_, e)| {
            e.node.ends_with(node_suffix) && matches!(e.kind.as_str(), "code" | "test")
        })
        .map(|(p, _)| p)
        .collect();
    assert_eq!(hits.len(), 1, "one path for {node_suffix}: {hits:?}");
    hits[0].clone()
}

// ---------------------------------------------------------------------- C-9, C-11, C-12

#[tokio::test]
async fn granularity_is_one_layered_setting_with_six_levels_and_a_fifteen_minute_timer() {
    let t = seeded("s8set").await;
    let pid = t.store.project_id().unwrap();
    // the default: every release, patches included
    let plan = t.ok("GET", "/api/sync/plan", None).await;
    assert_eq!(plan["granularity"], "release", "{plan}");
    assert_eq!(plan["timer_minutes"], 15);
    assert_eq!(plan["remote"], Value::Null);

    // the six levels, and nothing else: syncing on every change is not offered
    for level in [
        "major_release",
        "minor_release",
        "release",
        "context",
        "container",
        "timer",
    ] {
        let (s, v) = set_project(&t, "git_sync_granularity", json!(level)).await;
        assert_eq!(s, 200, "{level}: {v}");
        assert_eq!(
            t.ok("GET", "/api/sync/plan", None).await["granularity"],
            json!(level)
        );
    }
    for no in ["change", "every_change", "code", "component", "always"] {
        let (s, v) = set_project(&t, "git_sync_granularity", json!(no)).await;
        assert_eq!(s, 400, "`{no}` must be refused: {v}");
    }

    // the timer: 15-minute steps, 15 the minimum
    for ok in [15, 30, 45, 60] {
        let (s, v) = set_project(&t, "git_sync_timer_minutes", json!(ok)).await;
        assert_eq!(s, 200, "{ok}: {v}");
    }
    for bad in [
        json!(10),
        json!(20),
        json!(0),
        json!(14),
        json!(-15),
        json!("15"),
        json!(22.5),
    ] {
        let (s, v) = set_project(&t, "git_sync_timer_minutes", bad.clone()).await;
        assert_eq!(s, 400, "{bad} must be refused: {v}");
    }
    let plan = t.ok("GET", "/api/sync/plan", None).await;
    assert_eq!(plan["timer"]["minutes"], 60, "{plan}");

    // layers resolve as other settings do: app, then the owner (a user here), then the project
    let clear = |key: &'static str| {
        let t = &t;
        let pid = pid.clone();
        async move {
            let (s, _) = t
                .ui(
                    "DELETE",
                    &format!("/api/scopes/project:{pid}/settings/{key}"),
                    None,
                )
                .await;
            assert_eq!(s, 200);
        }
    };
    clear("git_sync_granularity").await;
    let (s, v) = t
        .ui(
            "PUT",
            "/api/scopes/user:tester/settings/git_sync_granularity",
            Some(json!({"value": "minor_release"})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        t.ok("GET", "/api/sync/plan", None).await["granularity"],
        "minor_release",
        "the owner's setting reaches the project"
    );
    let (s, _) = set_project(&t, "git_sync_granularity", json!("context")).await;
    assert_eq!(s, 200);
    assert_eq!(
        t.ok("GET", "/api/sync/plan", None).await["granularity"],
        "context",
        "the project's own setting wins"
    );
    let scope = t
        .uok("GET", &format!("/api/scopes/project:{pid}/settings"), None)
        .await;
    assert_eq!(
        scope["resolved"]["git_sync_granularity"]["value"], "context",
        "{scope}"
    );

    // an organization sets it for the projects it owns
    let org = t
        .uok("POST", "/api/orgs", Some(json!({"name": "Acme"})))
        .await;
    let okey = org["org"]["_key"]
        .as_str()
        .or(org["_key"].as_str())
        .or(org["key"].as_str())
        .unwrap_or("acme")
        .to_string();
    let p2 = t
        .uok(
            "POST",
            "/api/projects",
            Some(json!({"name": "Org owned", "org": okey})),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (s, v) = t
        .ui(
            "PUT",
            &format!("/api/scopes/org:{okey}/settings/git_sync_granularity"),
            Some(json!({"value": "major_release"})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        t.uok("GET", &format!("/api/sync/plan?project={p2}"), None)
            .await["granularity"],
        "major_release"
    );
    // …and the user's setting does not leak into the organization's project
    assert_eq!(
        t.store.setting(&p2, "git_sync_granularity").await.unwrap(),
        "major_release"
    );

    // the repository address is a setting too, and never carries a credential
    let (s, v) = set_project(
        &t,
        "git_sync_remote",
        json!({"repo_url": "https://someone:hunter2@example.invalid/a/b.git", "branch": "main"}),
    )
    .await;
    assert_eq!(s, 400, "{v}");
    // the token-only form GitHub accepts is a credential as well, as is any user part of a
    // web address; none of them is stored or handed out by the plan
    for bad in [
        "https://ghp_FAKEFAKEFAKEFAKE1234@github.com/a/b.git",
        "https://x-access-token:ghp_FAKEFAKE@github.com/a/b.git",
        "HTTPS://ghp_FAKEFAKEFAKEFAKE1234@github.com/a/b.git",
        "http://ghp_FAKEFAKE@example.invalid/a/b.git",
        "ssh://git:ghp_FAKEFAKE@example.invalid/a/b.git",
    ] {
        let (s, v) = set_project(
            &t,
            "git_sync_remote",
            json!({"repo_url": bad, "branch": "main"}),
        )
        .await;
        assert_eq!(s, 400, "{bad}: {v}");
        assert!(
            v.to_string().contains("must not carry a password or token"),
            "{v}"
        );
    }
    assert_eq!(
        t.store.setting(&pid, "git_sync_remote").await.unwrap(),
        Value::Null,
        "a refused address is not kept"
    );
    let plan = t
        .ok("GET", &format!("/api/sync/plan?project={pid}"), None)
        .await;
    assert_eq!(plan["project"], pid.as_str(), "{plan}");
    assert_eq!(plan["remote"], Value::Null, "{plan}");
    assert!(!plan.to_string().contains("ghp_FAKE"), "{plan}");
    let all = t
        .uok("GET", &format!("/api/scopes/project:{pid}/settings"), None)
        .await;
    assert!(!all.to_string().contains("ghp_FAKE"));
    for ok in [
        "ssh://git@example.invalid/a/b.git",
        "git@example.invalid:a/b.git",
        "https://example.invalid/a/b.git",
    ] {
        let (s, v) = set_project(
            &t,
            "git_sync_remote",
            json!({"repo_url": ok, "branch": "main"}),
        )
        .await;
        assert_eq!(s, 200, "{ok}: {v}");
    }
    let plan = t
        .ok("GET", &format!("/api/sync/plan?project={pid}"), None)
        .await;
    assert_eq!(plan["project"], pid.as_str(), "{plan}");
    assert_eq!(
        plan["remote"],
        json!({"repo_url": "https://example.invalid/a/b.git", "branch": "main"}),
        "{plan}"
    );
    t.stop().await;
}

// ---------------------------------------------------------------------- C-4, C-19

#[tokio::test]
async fn the_hub_never_runs_git() {
    // no hub crate starts `git`, and none links a Git library. A `repository` job reads one for
    // a new project in a container of its own, with the CLI's reader (D-191)
    let hub = [
        "kodehub-server",
        "kodehub-store",
        "kodehub-runner",
        "kodehub-worker",
        "kodehub-scheduler",
        "kodehub-storage",
        "kodehub-core",
        "kodehub-render",
    ];
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let starts_git = regex::Regex::new(r#"Command::new\(\s*"git"\s*\)|\bgit2::|\bgix::"#).unwrap();
    for c in hub {
        let root = repo().join("crates").join(c);
        let mut files = Vec::new();
        walk(&root.join("src"), &mut files);
        assert!(!files.is_empty(), "{c} has sources");
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            assert!(
                !starts_git.is_match(&text),
                "{} runs Git: the hub never does (C-19)",
                f.display()
            );
        }
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        for lib in ["git2", "gix", "gitoxide"] {
            assert!(
                !manifest.lines().any(|l| l.trim_start().starts_with(lib)),
                "{c} depends on {lib}"
            );
        }
    }
    // the sync lives in the CLI
    let cli_sync = std::fs::read_to_string(repo().join("crates/kodehub-cli/src/sync.rs")).unwrap();
    assert!(starts_git.is_match(&cli_sync), "the CLI is what runs Git");

    // the server-side jobs are gone: their routes refuse and say what to run instead
    let t = seeded("s8nogit").await;
    let (s, v) = t
        .ui(
            "POST",
            "/api/git/export",
            Some(json!({"repo_url": "file:///nowhere"})),
        )
        .await;
    assert_eq!(s, 410, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("kodehub sync push"),
        "{v}"
    );
    let (s, v) = t
        .ui(
            "POST",
            "/api/git/import",
            Some(json!({"repo_url": "file:///nowhere"})),
        )
        .await;
    assert_eq!(s, 400, "a repository address alone is refused: {v}");
    assert!(
        v["error"].as_str().unwrap().contains("kodehub import"),
        "{v}"
    );
    // no container work type is a Git job, and no schedule plans one
    assert!(!kodehub_store::queue::CONTAINER_TYPES
        .iter()
        .any(|c| c.contains("git")));
    assert!(!kodehub_server::orchestrator::CONTAINER_WORK
        .iter()
        .any(|c| c.contains("git")));
    let pid = t.store.project_id().unwrap();
    t.uok("POST", "/api/schedules/replan", None).await;
    let schedules = t.ok("GET", "/api/schedules", None).await;
    assert!(
        !schedules.to_string().contains("git_"),
        "no Git schedule for {pid}: {schedules}"
    );
    t.stop().await;
}

// ---------------------------------------------------------------------- C-10, C-13 to C-18

#[tokio::test]
async fn a_complete_release_is_pushed_as_one_tagged_commit_in_the_fixed_layout() {
    let t = seeded("s8push").await;
    let c = cli(&t);
    let r = Remote::new();
    // a context with a document a person wrote, so its README is its document
    let ctx = t.q("contexts/authentication");
    t.store
        .write_document(
            &ctx,
            &kodehub_store::docs::DocWrite {
                body: "# Authentication\n\nProves who a user is.\n\n## Parts\n\n::children\n"
                    .into(),
                by: "users/tester".into(),
                human: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    // open: nothing syncs, and the plan says why
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(plan["push"], json!([]), "{plan}");
    assert!(
        plan["waiting"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("open"),
        "{plan}"
    );
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"], json!([]), "{out}");
    assert!(r.commits().is_empty(), "an open release is not synced");

    // frozen, but one test has not passed: it still waits
    pass_all_but(&t, &["test_wrong_password_is_invalid"]).await;
    freeze_current(&t).await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(plan["push"], json!([]), "{plan}");
    assert!(
        plan["waiting"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("1 test(s) have not passed"),
        "{plan}"
    );
    kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert!(
        r.commits().is_empty(),
        "an incomplete release is not synced"
    );

    // complete: it syncs, as exactly one commit, tagged with the label
    pass_all_but(&t, &[]).await;
    let before = counts(&t).await;
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(out["pushed"][0]["kind"], "release");
    assert_eq!(out["pushed"][0]["label"], "0.1.0");
    let commits = r.commits();
    assert_eq!(commits.len(), 1, "one sync is one commit");
    assert_eq!(out["pushed"][0]["commit"], json!(commits[0]));
    let tag = git(&r.bare, &["rev-list", "-n", "1", "refs/tags/0.1.0"]);
    assert_eq!(
        tag.trim(),
        commits[0],
        "the release's commit carries its label as a tag"
    );
    let msg = git(&r.bare, &["log", "-1", "--format=%B", &commits[0]]);
    assert!(msg.starts_with("Release 0.1.0"), "{msg}");
    assert!(msg.contains("Kodehub-Sync: release 0.1.0"), "{msg}");

    // the layout of A4.3
    let tree = r.tree();
    let paths: BTreeSet<&str> = tree.keys().map(String::as_str).collect();
    for want in [
        "README.md",
        "docs/0.1.0.md",
        "src/authentication/README.md",
        "src/authentication/auth-service/README.md",
        "src/authentication/auth-service/password-hashing/README.md",
        "src/authentication/auth-service/password-hashing/hash_password.rs",
        "src/authentication/auth-service/credential-verification/verify_credentials.rs",
        "tests/authentication/auth-service/credential-verification/test_wrong_password_is_invalid.rs",
        ".kodehub/manifest.json",
    ] {
        assert!(paths.contains(want), "missing {want} in {paths:#?}");
    }
    // tests mirror src: every tests/ folder is a src/ folder
    for p in paths.iter().filter(|p| p.starts_with("tests/")) {
        let dir = p.rsplit_once('/').unwrap().0.replacen("tests/", "src/", 1);
        assert!(
            paths.contains(format!("{dir}/README.md").as_str()),
            "{p} mirrors no src folder"
        );
    }
    // code nodes get no README of their own, and nothing else sits at the top
    for p in &paths {
        let top = p.split('/').next().unwrap();
        assert!(
            ["README.md", "docs", "src", "tests", ".kodehub"].contains(&top),
            "unexpected {p}"
        );
    }
    // no symlink anywhere (C-17)
    assert!(tree.values().all(|mode| mode != "120000"), "{tree:?}");

    // the project's document is the root README: it says "explore the code" and links to the
    // contexts with plain links; nothing is expanded in place (C-14, C-16)
    let readme = r.file("README.md");
    assert!(readme.contains("Explore the code"), "{readme}");
    assert!(
        readme.contains("- [Authentication](src/authentication/README.md)"),
        "{readme}"
    );
    assert!(!readme.contains("::children"), "{readme}");
    // a context's README is its document, with its containers as relative links
    let ctx_readme = r.file("src/authentication/README.md");
    assert!(ctx_readme.contains("Proves who a user is."), "{ctx_readme}");
    assert!(
        ctx_readme.contains("- [auth-service](auth-service/README.md)"),
        "{ctx_readme}"
    );
    assert!(!ctx_readme.contains("::children"), "{ctx_readme}");
    assert_eq!(
        kodehub_core::gitsync::readme_to_body(&ctx_readme),
        "# Authentication\n\nProves who a user is.\n\n## Parts\n\n::children\n",
        "the README maps back to the document body exactly"
    );
    // a component's README links to its code files
    let comp = r.file("src/authentication/auth-service/password-hashing/README.md");
    assert!(comp.contains("(hash_password.rs)"), "{comp}");
    // the release document, under docs/, linking back up to the contexts
    let rel_doc = r.file("docs/0.1.0.md");
    assert!(
        rel_doc.contains("(../src/authentication/README.md)"),
        "{rel_doc}"
    );
    // a code file is the node's source
    let code = r.file("src/authentication/auth-service/password-hashing/hash_password.rs");
    assert!(
        code.contains("fn hash_password(password: &str) -> String"),
        "{code}"
    );
    assert!(code.contains("SaltString::generate"), "{code}");

    // the manifest: every path maps to its node, each node is written at one path (C-17, C-18)
    let m = r.manifest();
    assert_eq!(m.release.as_ref().unwrap()["label"], "0.1.0");
    let tracked: BTreeSet<&str> = m.files.keys().map(String::as_str).collect();
    let in_tree: BTreeSet<&str> = paths
        .iter()
        .copied()
        .filter(|p| *p != ".kodehub/manifest.json")
        .collect();
    assert_eq!(tracked, in_tree, "the manifest covers the layout exactly");
    let mut by_node: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (p, e) in &m.files {
        if matches!(e.kind.as_str(), "code" | "test" | "module") {
            by_node.entry(&e.node).or_default().push(p);
        }
    }
    let g = t.store.load_code_graph().await.unwrap();
    assert_eq!(
        by_node.len(),
        g.symbols.len(),
        "every code and test node has a file"
    );
    assert!(
        by_node.values().all(|v| v.len() == 1),
        "a node is written once: {by_node:?}"
    );
    assert_eq!(
        m.files["src/authentication/auth-service/password-hashing/hash_password.rs"].node,
        t.q("code/hash_password")
    );
    assert_eq!(m.files["README.md"].node, t.store.project_node().unwrap());
    assert_eq!(m.files["src/authentication/README.md"].node, ctx);
    assert_eq!(m.files["src/authentication/README.md"].kind, "doc");
    assert_eq!(
        m.dirs["src/authentication/auth-service/password-hashing"],
        t.q("components/password-hashing")
    );
    // a node with no document gets a generated README, marked read-only
    let gen = &m.files["src/authentication/auth-service/README.md"];
    assert!(gen.generated, "{gen:?}");
    assert!(kodehub_core::gitsync::is_generated(
        &r.file("src/authentication/auth-service/README.md")
    ));
    assert!(!m.files["src/authentication/README.md"].generated);

    // the hub remembers the push; pushing wrote nothing to the graph
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(plan["state"]["last_commit"], json!(commits[0]), "{plan}");
    assert_eq!(plan["releases"][0]["pushed"], true, "{plan}");
    assert_eq!(counts(&t).await, before, "a push writes no version");

    // push then pull with no edits changes nothing in either system
    let again = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(again["pushed"], json!([]), "{again}");
    assert_eq!(again["pulled"]["items"], json!([]), "{again}");
    let pulled = kodehub_cli::sync::pull(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(pulled["pulled"]["items"], json!([]), "{pulled}");
    assert_eq!(r.commits(), commits, "no new commit");
    assert_eq!(counts(&t).await, before, "no new version");
    assert!(git_items(&t).await.is_empty(), "no work item");
    // a fresh clone of the CLI (another machine) finds the same: nothing to do
    let elsewhere = tempfile::tempdir().unwrap();
    let again = kodehub_cli::sync::push(&c, &r.opts(), elsewhere.path())
        .await
        .unwrap();
    assert_eq!(again["pushed"], json!([]), "{again}");
    assert_eq!(again["pulled"]["items"], json!([]), "{again}");
    assert_eq!(r.commits(), commits);
    t.stop().await;
}

#[tokio::test]
async fn major_and_minor_granularity_let_through_only_their_releases() {
    let t = seeded("s8gran").await;
    let c = cli(&t);
    let r = Remote::new();
    pass_all_but(&t, &[]).await;
    // 0.1.0 frozen and complete; freezing opens the next release, which becomes 0.1.1, then
    // 0.2.0, then 1.0.0, each frozen and complete in turn
    freeze_current(&t).await;
    for relabel in [
        None,
        Some(json!({"minor": 2, "patch": 0})),
        Some(json!({"major": 1, "minor": 0, "patch": 0})),
    ] {
        let k = current_key(&t).await;
        if let Some(body) = relabel {
            t.uok("PATCH", &format!("/api/releases/{k}"), Some(body))
                .await;
        }
        freeze_current(&t).await;
    }
    let labels = |plan: &Value| -> Vec<String> {
        plan["push"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["label"].as_str().unwrap().to_string())
            .collect()
    };
    set_project(&t, "git_sync_granularity", json!("major_release")).await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(labels(&plan), ["1.0.0"], "{plan}");
    set_project(&t, "git_sync_granularity", json!("minor_release")).await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(labels(&plan), ["0.1.0", "0.2.0", "1.0.0"], "{plan}");
    set_project(&t, "git_sync_granularity", json!("release")).await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(
        labels(&plan),
        ["0.1.0", "0.1.1", "0.2.0", "1.0.0"],
        "{plan}"
    );

    // at minor: three syncs, three commits, three tags, oldest first
    set_project(&t, "git_sync_granularity", json!("minor_release")).await;
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"].as_array().unwrap().len(), 3, "{out}");
    assert_eq!(r.commits().len(), 3, "one commit per release synced");
    let mut tags: Vec<String> = git(&r.bare, &["tag", "--list"])
        .lines()
        .map(str::to_string)
        .collect();
    tags.sort();
    assert_eq!(tags, ["0.1.0", "0.2.0", "1.0.0"]);
    let docs: Vec<String> = r
        .tree()
        .into_keys()
        .filter(|p| p.starts_with("docs/"))
        .collect();
    assert_eq!(
        docs,
        [
            "docs/0.1.0.md",
            "docs/0.1.1.md",
            "docs/0.2.0.md",
            "docs/1.0.0.md"
        ],
        "one release document per release label"
    );
    // going finer afterwards does not push an older release over a newer one
    set_project(&t, "git_sync_granularity", json!("release")).await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(labels(&plan), Vec::<String>::new(), "{plan}");
    t.stop().await;
}

// ---------------------------------------------------------------------- C-17, C-18, C-20

#[tokio::test]
async fn the_nine_ten_eleven_noon_example() {
    let t = seeded("s8noon").await;
    let c = cli(&t);
    let r = Remote::new();
    let k = current_key(&t).await;
    t.uok(
        "PATCH",
        &format!("/api/releases/{k}"),
        Some(json!({"major": 1, "minor": 2, "patch": 0})),
    )
    .await;
    pass_all_but(&t, &[]).await;
    freeze_current(&t).await;

    // 9:00, the Kodehub CLI pushes release 1.2.0 from Kodehub to GitHub
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"][0]["label"], "1.2.0", "{out}");
    let pushed = r.commits()[0].clone();
    let m = r.manifest();
    let login = path_of(&m, "verify_credentials");
    let hasher = path_of(&m, ".hash_password");
    let original = body_of(&t, "verify_credentials").await;

    // 10:00, a developer edits the login code directly in GitHub. The same commit also
    // renames a file, edits a generated README, adds a symlink, and adds a licence
    let dev = r.dev_clone();
    let text = std::fs::read_to_string(dev.join(&login)).unwrap();
    let edited = text.replacen("{\n", "{\n    // rate limit before anything else\n", 1);
    assert_ne!(text, edited);
    std::fs::write(dev.join(&login), &edited).unwrap();
    let moved = hasher.replace("hash_password.rs", "hash_secret.rs");
    git(&dev, &["mv", &hasher, &moved]);
    let generated = "src/authentication/auth-service/README.md";
    assert!(m.files[generated].generated);
    std::fs::write(dev.join(generated), "# I rewrote this on GitHub\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        "verify_credentials.rs",
        dev.join(&login).with_file_name("alias.rs"),
    )
    .unwrap();
    std::fs::write(dev.join("LICENSE"), "MIT\n").unwrap();
    let dev_commit = r.dev_commit("Rate limit the login\n\nSeen in production.");

    // 11:00, a Kodehub agent edits the same login code inside Kodehub, and Kodehub moves on
    // to release 1.2.1
    let next = t
        .ok(
            "GET",
            &format!("/api/releases/{}", current_key(&t).await),
            None,
        )
        .await;
    assert_eq!(
        (&next["label"], &next["state"]),
        (&json!("1.2.1"), &json!("open")),
        "{next}"
    );
    let agent_body = format!("{original}\n// the agent's own change");
    hub_edit(&t, "verify_credentials", &agent_body).await;
    let before = counts(&t).await;
    assert!(git_items(&t).await.is_empty());

    // noon, the Kodehub CLI checks GitHub and sees the developer's commit
    let out = kodehub_cli::sync::pull(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    let items = out["pulled"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{out}");
    assert_eq!(items[0]["commit"], json!(dev_commit));
    assert_eq!(items[0]["based_on_release"], "1.2.0", "{out}");

    // Kodehub has a work item labelled with the exact release the change was made against,
    // while Kodehub itself is on 1.2.1
    let made = git_items(&t).await;
    assert_eq!(made.len(), 1, "{made:?}");
    let w = &made[0];
    assert_eq!(w["based_on_release"], "1.2.0", "{w}");
    assert_eq!(w["task"]["based_on_release"], "1.2.0");
    assert_eq!(w["task"]["based_on"]["key"], json!(k));
    assert_eq!(w["task"]["current_release"]["label"], "1.2.1");
    assert_eq!(w["git"]["commit"], json!(dev_commit));
    assert_eq!(w["git"]["parent"], json!(pushed));
    assert!(w["git"]["author"]
        .as_str()
        .unwrap()
        .contains("dev@example.invalid"));
    assert_eq!(w["state"], "queued");
    assert_eq!(w["kind"], "git_change");
    assert_eq!(
        w["agent_type"], "architect",
        "an agent decides: apply, adapt or reject"
    );
    assert!(
        w["title"]
            .as_str()
            .unwrap()
            .contains("against release 1.2.0"),
        "{w}"
    );
    assert!(
        w["title"]
            .as_str()
            .unwrap()
            .contains("Rate limit the login"),
        "{w}"
    );
    assert!(w["task"]["note"]
        .as_str()
        .unwrap()
        .contains("tests and use cases must pass"));
    // it goes into the open release like any other work
    assert_eq!(
        w["release"],
        json!(t.store.current_release().await.unwrap())
    );

    // what it carries: the edit, mapped to its node; the rename, still the same node (C-18)
    let files = w["task"]["files"].as_array().unwrap();
    let by_path = |p: &str| files.iter().find(|f| f["path"] == json!(p)).cloned();
    assert_eq!(files.len(), 2, "{files:?}");
    let f = by_path(&login).expect("the edited login file");
    assert_eq!(f["action"], "modified");
    assert_eq!(f["node"], json!(t.q("code/verify_credentials")));
    assert_eq!(f["content"], json!(edited));
    let f = by_path(&moved).expect("the renamed file");
    assert_eq!(f["action"], "renamed");
    assert_eq!(f["from"], json!(hasher));
    assert_eq!(
        f["node"],
        json!(t.q("code/hash_password")),
        "a rename maps back to its node"
    );
    // what it refuses: the edit to a generated copy, and the symlink (C-17). The licence is
    // not Kodehub's file and is left alone
    let rejected: BTreeSet<&str> = w["task"]["rejected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["path"].as_str().unwrap())
        .collect();
    assert!(rejected.contains(generated), "{rejected:?}");
    #[cfg(unix)]
    assert!(
        rejected.iter().any(|p| p.ends_with("/alias.rs")),
        "{rejected:?}"
    );
    assert!(!w["task"].to_string().contains("LICENSE"), "{w}");

    // Kodehub did not overwrite its own code: the login is still the agent's, in 1.2.1, and
    // the pull wrote no version at all
    assert_eq!(body_of(&t, "verify_credentials").await, agent_body.trim());
    assert_eq!(counts(&t).await, before, "a pull writes no version");
    // 1.2.0 is still what it was
    let v120 = t
        .ok("GET", &format!("/api/releases/{k}/verify"), None)
        .await;
    assert_eq!(v120["ok"], true, "{v120}");

    // checking again finds nothing new, and the same commit handed in twice is the same item
    let out = kodehub_cli::sync::pull(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pulled"]["items"], json!([]), "{out}");
    let (s, v) = t
        .req(
            "POST",
            "/api/sync/pull",
            Some(json!({"commit": dev_commit, "based_on_release": "1.2.0",
                        "files": [{"path": login, "action": "modified",
                                   "node": t.q("code/verify_credentials"), "content": edited}]})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["existing"], true, "{v}");
    assert_eq!(git_items(&t).await.len(), 1);

    // a change must name the release it was based on, and that release must exist
    for (body, want) in [
        (json!({"commit": "abcdef1234", "files": []}), 400),
        (
            json!({"commit": "abcdef1234", "based_on_release": "9.9.9", "files": []}),
            404,
        ),
        (json!({"based_on_release": "1.2.0", "files": []}), 400),
    ] {
        let (s, v) = t.req("POST", "/api/sync/pull", Some(body.clone())).await;
        assert_eq!(s, want, "{body}: {v}");
    }

    // when 1.2.1 is complete it is pushed on top of the developer's commit: Kodehub is the
    // source of truth, and Git keeps the developer's commit in its history
    pass_all_but(&t, &[]).await;
    freeze_current(&t).await;
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"][0]["label"], "1.2.1", "{out}");
    let commits = r.commits();
    assert_eq!(commits.len(), 3);
    assert_eq!(commits[1], dev_commit);
    assert!(r.file(&login).contains("the agent's own change"));
    assert!(!r.file(&login).contains("rate limit before anything else"));
    let tree = r.tree();
    assert!(
        tree.contains_key(&hasher),
        "the node is back at its one path"
    );
    assert!(!tree.contains_key(&moved));
    assert!(
        tree.contains_key("LICENSE"),
        "a file that is not Kodehub's stays"
    );
    assert!(kodehub_core::gitsync::is_generated(&r.file(generated)));
    assert_eq!(r.manifest().release.unwrap()["label"], "1.2.1");
    // …and the sync's own commit is not mistaken for a developer's
    let out = kodehub_cli::sync::pull(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pulled"]["items"], json!([]), "{out}");
    assert_eq!(git_items(&t).await.len(), 1);
    t.stop().await;
}

// ---------------------------------------------------------------------- C-21

#[tokio::test]
async fn two_hundred_files_two_changed_make_an_item_of_two() {
    let t = seeded("s8two").await;
    let c = cli(&t);
    let r = Remote::new();
    let comp = t.q("components/password-hashing");
    for i in 0..200 {
        let name = format!("bulk_fn_{i:03}");
        t.store
            .create_symbol(
                &NewSymbol {
                    key: Some(name.clone()),
                    display_name: name,
                    kind: Kind::Function,
                    language: Language::Rust,
                    visibility: Default::default(),
                    tags: vec![],
                    description: None,
                    parent: Some(comp.clone()),
                },
                &VersionContent {
                    kind: Kind::Function,
                    language: Language::Rust,
                    signature: "() -> u32".into(),
                    body: format!("{i}"),
                    attributes: json!({}),
                },
                "users/tester",
            )
            .await
            .unwrap();
    }
    pass_all_but(&t, &[]).await;
    freeze_current(&t).await;
    kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    let m = r.manifest();
    let bulk: Vec<String> = m
        .files
        .keys()
        .filter(|p| p.contains("/bulk_fn_"))
        .cloned()
        .collect();
    assert_eq!(bulk.len(), 200);
    let before = counts(&t).await;

    // a later check: 200 files come in, 198 with the same path and hash as before
    let dev = r.dev_clone();
    for p in &bulk {
        // every file is rewritten (touched); only two get different content
        let text = std::fs::read_to_string(dev.join(p)).unwrap();
        std::fs::write(dev.join(p), &text).unwrap();
    }
    let changed = [bulk[7].clone(), bulk[123].clone()];
    for p in &changed {
        let text = std::fs::read_to_string(dev.join(p)).unwrap();
        std::fs::write(
            dev.join(p),
            text.replace("-> u32 {\n", "-> u32 {\n    // changed in Git\n"),
        )
        .unwrap();
    }
    r.dev_commit("Two of two hundred");
    let out = kodehub_cli::sync::pull(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pulled"]["items"].as_array().unwrap().len(), 1, "{out}");
    let items = git_items(&t).await;
    assert_eq!(items.len(), 1);
    let mut named: Vec<String> = items[0]["task"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_string())
        .collect();
    named.sort();
    assert_eq!(
        named, changed,
        "the item names exactly the two changed files"
    );
    assert_eq!(
        counts(&t).await,
        before,
        "no new version for any of the 200"
    );

    // the hub itself matches by path and hash: handed all 200, it keeps the 2 that differ
    let dev = r.dev_clone();
    let files: Vec<Value> = bulk
        .iter()
        .map(|p| {
            json!({"path": p, "action": "modified", "node": m.files[p].node,
                   "base_hash": m.files[p].hash,
                   "content": std::fs::read_to_string(dev.join(p)).unwrap()})
        })
        .collect();
    let (s, v) = t
        .req(
            "POST",
            "/api/sync/pull",
            Some(json!({"commit": "00000000000000000000000000000000000000aa",
                        "based_on_release": "0.1.0", "message": "all two hundred",
                        "files": files})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["files"], 2, "{v}");
    assert_eq!(v["skipped"].as_array().unwrap().len(), 198, "{v}");
    let items = git_items(&t).await;
    assert_eq!(items.len(), 2);
    assert_eq!(items[1]["task"]["files"].as_array().unwrap().len(), 2);
    assert_eq!(counts(&t).await, before);

    // a commit that puts a file back to what the manifest holds changes nothing: no item
    for p in &changed {
        let text = std::fs::read_to_string(dev.join(p)).unwrap();
        std::fs::write(dev.join(p), text.replace("    // changed in Git\n", "")).unwrap();
    }
    r.dev_commit("Put them back");
    let out = kodehub_cli::sync::pull(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    let it = &out["pulled"]["items"][0];
    assert_eq!(it["work_item"], Value::Null, "{out}");
    assert_eq!(it["skipped"].as_array().unwrap().len(), 2, "{out}");
    assert_eq!(git_items(&t).await.len(), 2);
    assert_eq!(counts(&t).await, before);
    t.stop().await;
}

// ---------------------------------------------------------------------- C-10 (context, container)

/// A second context with one container, one component, one function and its test.
async fn add_storage_context(t: &TestServer) {
    let ctx = t
        .store
        .create_planned_node(&json!({"level": "context", "name": "Data storage",
                                     "key": "data-storage", "description": "Keeps the data."}))
        .await
        .unwrap();
    let cont = t
        .store
        .create_planned_node(&json!({"level": "container", "name": "store-service",
                                     "key": "store-service", "parent": ctx}))
        .await
        .unwrap();
    let comp = t
        .store
        .create_planned_node(&json!({"level": "component", "name": "rows", "key": "rows",
                                     "parent": cont}))
        .await
        .unwrap();
    for (key, kind, sig, body) in [
        ("put_row", Kind::Function, "(x: u32) -> u32", "x + 1"),
        ("test_put_row", Kind::Test, "", "assert_eq!(put_row(1), 2);"),
    ] {
        t.store
            .create_symbol(
                &NewSymbol {
                    key: Some(key.into()),
                    display_name: key.into(),
                    kind,
                    language: Language::Rust,
                    visibility: Default::default(),
                    tags: vec![],
                    description: None,
                    parent: Some(comp.clone()),
                },
                &VersionContent {
                    kind,
                    language: Language::Rust,
                    signature: sig.into(),
                    body: body.into(),
                    attributes: json!({}),
                },
                "users/tester",
            )
            .await
            .unwrap();
    }
    t.store.sync_tree("users/tester").await.unwrap();
    // the test exercises the function, so a change to the function makes the test stale
    let (from, to) = (t.q("tests/test_put_row"), t.q("code/put_row"));
    t.store
        .db
        .insert_ignore(
            "calls",
            &json!({"_key": kodehub_store::edge_key("calls", &from, &to),
                    "_from": from, "_to": to}),
            None,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_finished_context_syncs_while_an_unfinished_one_waits() {
    let t = seeded("s8ctx").await;
    let c = cli(&t);
    let r = Remote::new();
    add_storage_context(&t).await;
    set_project(&t, "git_sync_granularity", json!("context")).await;

    // data storage passes all its tests; authentication does not yet
    let g = t.store.load_code_graph().await.unwrap();
    let auth_tests: Vec<String> = g
        .symbols
        .values()
        .filter(|s| s.kind == Kind::Test && !s.id.ends_with("test_put_row"))
        .map(|s| s.id.clone())
        .collect();
    assert!(!auth_tests.is_empty());
    let skip: Vec<&str> = auth_tests.iter().map(String::as_str).collect();
    pass_all_but(&t, &skip).await;

    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    let ready: Vec<&str> = plan["push"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(ready, ["Data storage"], "{plan}");
    assert_eq!(
        plan["waiting"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["kind"] == "context")
            .count(),
        1,
        "{plan}"
    );
    let waits = plan["waiting"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["kind"] == "context")
        .unwrap();
    assert_eq!(waits["name"], "Authentication", "{plan}");

    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(r.commits().len(), 1, "one sync, one commit");
    let msg = git(&r.bare, &["log", "-1", "--format=%s", "refs/heads/main"]);
    assert!(msg.contains("Context complete: Data storage"), "{msg}");
    assert!(
        git(&r.bare, &["tag", "--list"]).trim().is_empty(),
        "only a release is tagged"
    );
    let tree = r.tree();
    assert!(
        tree.contains_key("src/data-storage/store-service/rows/put_row.rs"),
        "{tree:?}"
    );
    assert!(tree.contains_key("tests/data-storage/store-service/rows/test_put_row.rs"));
    assert!(tree.contains_key("src/data-storage/README.md"));
    assert!(tree.contains_key("README.md"));
    assert!(
        !tree.keys().any(|p| p.starts_with("src/authentication/")
            || p.starts_with("tests/authentication/")),
        "the unfinished context waits: {tree:?}"
    );
    assert!(!r
        .manifest()
        .files
        .keys()
        .any(|p| p.contains("/authentication/")));

    // nothing changed: a second run makes no commit
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"][0]["commit"], Value::Null, "{out}");
    assert_eq!(r.commits().len(), 1);

    // authentication finishes: it goes ahead in a commit of its own
    pass_all_but(&t, &[]).await;
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    let made: Vec<&Value> = out["pushed"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["commit"].is_string())
        .collect();
    assert_eq!(made.len(), 1, "{out}");
    assert_eq!(made[0]["name"], "Authentication");
    assert_eq!(r.commits().len(), 2);
    assert!(r
        .tree()
        .contains_key("src/authentication/auth-service/password-hashing/hash_password.rs"));

    // a change inside a context whose test then fails keeps that context's files as they are
    hub_edit(&t, "put_row", "x + 2").await;
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert!(
        out["waiting"].to_string().contains("Data storage"),
        "the changed context waits for its tests: {out}"
    );
    assert!(r
        .file("src/data-storage/store-service/rows/put_row.rs")
        .contains("x + 1"));

    // container granularity completes containers the same way
    set_project(&t, "git_sync_granularity", json!("container")).await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    let ready: Vec<&str> = plan["push"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(ready, ["auth-service"], "{plan}");
    assert!(
        plan["waiting"].to_string().contains("store-service"),
        "{plan}"
    );
    assert_eq!(plan["push"][0]["dir"], "authentication/auth-service");
    t.stop().await;
}

/// C-15, C-16: a sync at container granularity also writes the README of the context the
/// container sits in, so every folder it makes has its README and the top README's
/// "explore the code" links lead to files that are in the repository.
#[tokio::test]
async fn a_container_sync_carries_the_readme_of_its_context() {
    let t = seeded("s8cr").await;
    let c = cli(&t);
    let r = Remote::new();
    set_project(&t, "git_sync_granularity", json!("container")).await;
    pass_all_but(&t, &[]).await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(plan["push"][0]["kind"], "container", "{plan}");
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert!(out["pushed"][0]["commit"].is_string(), "{out}");
    let tree = r.tree();
    for path in [
        "README.md",
        "src/authentication/README.md",
        "src/authentication/auth-service/README.md",
    ] {
        assert!(tree.contains_key(path), "{path} is missing: {tree:?}");
    }
    // every link of the top README into the repository leads to a file that is there
    let top = r.file("README.md");
    assert!(top.contains("](src/authentication/README.md)"), "{top}");
    let mut links = 0;
    for part in top.split("](").skip(1) {
        let target = part.split(')').next().unwrap_or_default();
        if target.starts_with("src/") || target.starts_with("docs/") {
            links += 1;
            assert!(
                tree.contains_key(target),
                "README.md links to {target}, which is not in the repository: {tree:?}"
            );
        }
    }
    assert!(links >= 1, "{top}");
    // every folder under src/ that the sync made has its README (C-15)
    let folders: std::collections::BTreeSet<String> = tree
        .keys()
        .filter(|p| p.starts_with("src/"))
        .filter_map(|p| p.rsplit_once('/').map(|x| x.0.to_string()))
        .flat_map(|d| {
            let parts: Vec<&str> = d.split('/').collect();
            (2..=parts.len().min(4))
                .map(|n| parts[..n].join("/"))
                .collect::<Vec<_>>()
        })
        .collect();
    for d in &folders {
        assert!(
            tree.contains_key(&format!("{d}/README.md")),
            "{d} has no README.md: {tree:?}"
        );
    }
    // a second run changes nothing
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"][0]["commit"], Value::Null, "{out}");
    t.stop().await;
}

/// C-10: a context or container is complete only when its use cases pass as well as its
/// tests. Here every test inside the unit passes, and the unit still waits, because a live
/// use case that exercises it is proved by a test that has not passed.
#[tokio::test]
async fn a_context_or_container_waits_for_a_use_case_that_has_not_passed() {
    let t = seeded("s8uc").await;
    let c = cli(&t);
    let r = Remote::new();
    add_storage_context(&t).await;
    set_project(&t, "git_sync_granularity", json!("context")).await;
    let current = t.store.current_release().await.unwrap();
    let unit = |units: &[Value], name: &str| -> Value {
        units
            .iter()
            .find(|u| u["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("no unit {name}: {units:?}"))
    };

    // a use case that exercises the storage container, proved by a sign-in test that lives
    // in the other context
    let before = t.store.sync_units(&current, "container").await.unwrap();
    let container = unit(&before, "store-service")["node"]
        .as_str()
        .unwrap()
        .to_string();
    let uc = t
        .store
        .create_use_case(
            json!({"name": "A signed-in user stores a row",
                   "description": "After signing in, a row is kept.",
                   "tests": ["test_valid_login_succeeds"], "nodes": [container]}),
            "users/tester",
        )
        .await
        .unwrap();
    let uc_key = uc["_key"].as_str().unwrap().to_string();

    // every test inside data storage passes; the sign-in tests have not run
    let g = t.store.load_code_graph().await.unwrap();
    let others: Vec<String> = g
        .symbols
        .values()
        .filter(|s| s.kind == Kind::Test && !s.id.ends_with("test_put_row"))
        .map(|s| s.id.clone())
        .collect();
    let skip: Vec<&str> = others.iter().map(String::as_str).collect();
    pass_all_but(&t, &skip).await;

    // a draft use case holds nothing back
    let units = t.store.sync_units(&current, "context").await.unwrap();
    assert_eq!(unit(&units, "Data storage")["complete"], true, "{units:?}");

    // live, it does: the context's own tests all pass, its use case does not
    t.store
        .set_use_case_state(&uc_key, "live", "users/tester")
        .await
        .unwrap();
    t.store
        .use_case_verdict(&uc_key, true, json!([]), "no conflicts", "architect")
        .await
        .unwrap();
    let units = t.store.sync_units(&current, "context").await.unwrap();
    let storage = unit(&units, "Data storage");
    assert_eq!(storage["complete"], false, "{storage}");
    assert_eq!(storage["tests_not_passed"], json!([]), "{storage}");
    let waiting_for = storage["use_cases_not_passed"].as_array().unwrap();
    assert_eq!(waiting_for.len(), 1, "{storage}");
    assert_eq!(waiting_for[0]["name"], "A signed-in user stores a row");
    // the use case exercises nothing in the other context, so it is not counted there
    assert_eq!(
        unit(&units, "Authentication")["use_cases_not_passed"],
        json!([]),
        "{units:?}"
    );
    // the container it exercises waits for the same reason
    let containers = t.store.sync_units(&current, "container").await.unwrap();
    let store_service = unit(&containers, "store-service");
    assert_eq!(store_service["complete"], false, "{store_service}");
    assert_eq!(
        store_service["use_cases_not_passed"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // the plan says why, and the push commits nothing
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(plan["push"], json!([]), "{plan}");
    let waits = plan["waiting"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["name"] == "Data storage")
        .unwrap_or_else(|| panic!("data storage should wait: {plan}"));
    assert_eq!(
        waits["reason"], "0 test(s) and 1 use case(s) have not passed",
        "{plan}"
    );
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"], json!([]), "{out}");
    assert!(
        r.commits().is_empty(),
        "nothing is synced before it is complete"
    );

    // the test that proves the use case passes: the context is complete and is synced
    pass_all_but(&t, &[]).await;
    let units = t.store.sync_units(&current, "context").await.unwrap();
    let storage = unit(&units, "Data storage");
    assert_eq!(storage["complete"], true, "{storage}");
    assert_eq!(storage["use_cases_not_passed"], json!([]));
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    let names: Vec<&str> = out["pushed"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["commit"].is_string())
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Data storage"), "{out}");
    assert!(r
        .tree()
        .contains_key("src/data-storage/store-service/rows/put_row.rs"));
    t.stop().await;
}

// ---------------------------------------------------------------------- C-11

#[tokio::test]
async fn the_timer_commits_what_changed_since_the_last_run_with_an_overlap() {
    let t = seeded("s8timer").await;
    let c = cli(&t);
    let r = Remote::new();
    let pid = t.store.project_id().unwrap();
    set_project(&t, "git_sync_granularity", json!("timer")).await;
    set_project(&t, "git_sync_timer_minutes", json!(15)).await;

    // the first run is due at once and commits the project as it stands (no test has run:
    // the timer syncs code as it changes, which is why the UI warns against it)
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(plan["timer"]["due"], true, "{plan}");
    assert_eq!(plan["timer"]["minutes"], 15);
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"][0]["kind"], "timer", "{out}");
    assert_eq!(r.commits().len(), 1);
    assert!(
        git(&r.bare, &["tag", "--list"]).trim().is_empty(),
        "a timer commit is not a release"
    );

    // inside the interval nothing runs, whatever changes
    hub_edit(&t, "hash_password", "todo!(\"first\")").await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(plan["timer"]["due"], false, "{plan}");
    assert_eq!(plan["push"], json!([]));
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"], json!([]), "{out}");
    assert_eq!(
        r.commits().len(),
        1,
        "not flooded: at most one commit per interval"
    );

    // sixteen minutes later (the hub's record of the last run is moved back)
    let set_last = |at: chrono::DateTime<chrono::Utc>| {
        let t = &t;
        let pid = pid.clone();
        async move {
            t.store
                .db
                .aql_raw(
                    "UPDATE @k WITH {last_timer_at: @at} IN git_sync",
                    json!({"k": pid, "at": at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)}),
                )
                .await
                .unwrap();
        }
    };
    let now = chrono::Utc::now();
    let last = now - chrono::Duration::minutes(16);
    set_last(last).await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(plan["timer"]["due"], true, "{plan}");
    // the window starts a little before the last run
    let since = plan["push"][0]["since"].as_str().unwrap().to_string();
    let since_t = chrono::DateTime::parse_from_rfc3339(&since).unwrap();
    assert_eq!(
        (last - since_t.with_timezone(&chrono::Utc)).num_seconds(),
        kodehub_core::gitsync::TIMER_OVERLAP_SECS
    );
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    let pushed = &out["pushed"][0];
    let m = r.manifest();
    let hash_path = path_of(&m, ".hash_password");
    assert_eq!(
        pushed["written"],
        json!([hash_path]),
        "only what changed: {out}"
    );
    assert_eq!(r.commits().len(), 2, "one run, one commit");
    let touched: Vec<String> = git(
        &r.bare,
        &[
            "diff",
            "--name-only",
            "refs/heads/main~1",
            "refs/heads/main",
        ],
    )
    .lines()
    .map(str::to_string)
    .collect();
    assert_eq!(
        touched,
        [".kodehub/manifest.json".to_string(), hash_path.clone()],
        "the commit holds the change since the last run"
    );
    assert!(r.file(&hash_path).contains("todo!(\"first\")"));
    // the run moved the hub's clock to when it read
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    assert_eq!(plan["timer"]["due"], false, "{plan}");
    assert!(out["pushed"][0]["as_of"].is_string(), "{out}");
    assert_eq!(plan["timer"]["last_run"], out["pushed"][0]["as_of"]);

    // the overlap: a change accepted just before the last run is looked at again; one long
    // before it is not
    hub_edit(&t, "verify_password", "todo!(\"inside the overlap\")").await;
    hub_edit(&t, "hash_password", "todo!(\"long before\")").await;
    let stamp = |symbol: &'static str, at: chrono::DateTime<chrono::Utc>| {
        let t = &t;
        async move {
            let node = t.q(&format!("code/{symbol}"));
            let v = t.store.version_in(&node, None).await.unwrap().unwrap();
            let at = at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            t.store
                .aql(
                    "FOR e IN @@has_version FILTER e._to == @v
                       UPDATE e WITH {accepted_at: @at} IN @@has_version",
                    json!({"v": v, "at": at}),
                )
                .await
                .unwrap();
            t.store
                .aql(
                    "UPDATE PARSE_IDENTIFIER(@v).key WITH {created_at: @at} IN @@code_versions",
                    json!({"v": v, "at": at}),
                )
                .await
                .unwrap();
        }
    };
    let last = chrono::Utc::now() - chrono::Duration::minutes(16);
    stamp("verify_password", last - chrono::Duration::seconds(60)).await;
    stamp("hash_password", last - chrono::Duration::seconds(600)).await;
    set_last(last).await;
    let plan = kodehub_cli::sync::plan(&c).await.unwrap();
    let since = plan["push"][0]["since"].as_str().unwrap();
    let ex = t
        .ok(
            "POST",
            "/api/sync/export",
            Some(json!({"since": since, "have": {}})),
        )
        .await;
    let window: Vec<&str> = ex["changed_since"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    let vp = path_of(&m, ".verify_password");
    assert!(
        window.contains(&vp.as_str()),
        "inside the overlap: {window:?}"
    );
    assert!(
        !window.contains(&hash_path.as_str()),
        "long before: {window:?}"
    );
    // content is what decides a commit, so the older change is not lost either
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    let mut written: Vec<String> = out["pushed"][0]["written"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().to_string())
        .collect();
    written.sort();
    let mut want = vec![hash_path.clone(), vp.clone()];
    want.sort();
    assert_eq!(written, want, "{out}");
    assert_eq!(r.commits().len(), 3);
    assert!(out["pushed"][0]["changed_since"].to_string().contains(&vp));

    // a run with nothing changed makes no commit, and still moves the clock
    set_last(chrono::Utc::now() - chrono::Duration::minutes(31)).await;
    let out = kodehub_cli::sync::push(&c, &r.opts(), &r.work)
        .await
        .unwrap();
    assert_eq!(out["pushed"][0]["commit"], Value::Null, "{out}");
    assert_eq!(r.commits().len(), 3);
    assert_eq!(
        kodehub_cli::sync::plan(&c).await.unwrap()["timer"]["due"],
        false
    );
    t.stop().await;
}

// ---------------------------------------------------------------------- a customer's own token

#[tokio::test]
async fn the_sync_runs_under_the_cli_s_token_and_stays_inside_its_project() {
    let t = seeded("s8auth").await;
    // no credential: refused
    let (s, _) = t.req_as(None, "GET", "/api/sync/plan", None).await;
    assert_eq!(s, 401);
    let (s, _) = t
        .req_as(None, "POST", "/api/sync/pull", Some(json!({})))
        .await;
    assert_eq!(s, 401);
    // the CLI's token (an agent user's) may plan, export, record and hand in a change
    let (s, v) = t.req("GET", "/api/sync/plan", None).await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = t.req("POST", "/api/sync/export", Some(json!({}))).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["path"] == "README.md" && f["content"].is_string()));
    // an open release cannot be recorded as synced, and a commit id must be one
    let (s, v) = t
        .req(
            "POST",
            "/api/sync/record",
            Some(json!({"kind": "release", "label": "0.1.0", "commit": "abcdef1234"})),
        )
        .await;
    assert_eq!(s, 409, "{v}");
    let (s, v) = t
        .req(
            "POST",
            "/api/sync/record",
            Some(json!({"kind": "timer", "commit": "not a commit"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    // a path that leaves the repository is refused
    let (s, v) = t
        .req(
            "POST",
            "/api/sync/pull",
            Some(json!({"commit": "abcdef1234", "based_on_release": "0.1.0",
                        "files": [{"path": "../outside.rs", "action": "added", "content": "x"}]})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    // the state the hub keeps holds no credential of the repository
    let (s, _) = t
        .req(
            "POST",
            "/api/sync/record",
            Some(json!({"kind": "pull", "commit": "abcdef1234",
                        "remote": "https://someone:hunter2@example.invalid/a.git", "branch": "main"})),
        )
        .await;
    assert_eq!(s, 200);
    let plan = t.ok("GET", "/api/sync/plan", None).await;
    assert_eq!(
        plan["state"]["remote"], "https://example.invalid/a.git",
        "{plan}"
    );
    assert!(!plan.to_string().contains("hunter2"));
    // a password may itself contain an `@`: no part of it is kept, in the state or on the
    // work item a pulled commit becomes
    let leaky = "https://someone:p@ss-SECRETTAIL@example.invalid/a.git";
    let (s, v) = t
        .req(
            "POST",
            "/api/sync/record",
            Some(
                json!({"kind": "pull", "commit": "abcdef1235", "remote": leaky,
                        "branch": "main"}),
            ),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let plan = t.ok("GET", "/api/sync/plan", None).await;
    assert_eq!(
        plan["state"]["remote"], "https://example.invalid/a.git",
        "{plan}"
    );
    let (s, v) = t
        .req(
            "POST",
            "/api/sync/pull",
            Some(json!({"commit": "abcdef1236", "based_on_release": "0.1.0",
                        "message": "A change from Git", "remote": leaky, "branch": "main",
                        "files": [{"path": "notes/from-git.txt", "action": "added",
                                   "content": "a note\n"}]})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["files"], 1, "{v}");
    let items = git_items(&t).await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["git"]["remote"], "https://example.invalid/a.git");
    assert_eq!(
        items[0]["task"]["git"]["remote"],
        "https://example.invalid/a.git"
    );
    let listed = t.ok("GET", "/api/work-items", None).await;
    let plan = t.ok("GET", "/api/sync/plan", None).await;
    for (what, text) in [
        ("the pull's answer", v.to_string()),
        ("the work item", items[0].to_string()),
        ("the queue", listed.to_string()),
        ("the plan", plan.to_string()),
    ] {
        for part in ["SECRETTAIL", "p@ss", "ss-", "someone"] {
            assert!(!text.contains(part), "{what} holds `{part}`: {text}");
        }
    }
    t.stop().await;
}

// ---------------------------------------------------------------------- the `kodehub` command

/// `kodehub <args>` as a customer runs it: its own home, the hub's address, a token, a project.
async fn kodehub(
    t: &TestServer,
    work: &Path,
    args: &[&str],
    password: Option<&str>,
) -> (bool, String) {
    let bin = repo().join("target/debug/kodehub");
    assert!(
        bin.exists(),
        "{} is missing: run `cargo build --bins`",
        bin.display()
    );
    let mut c = std::process::Command::new(bin);
    for k in [
        "KODEHUB_MCP_URL",
        "KODEHUB_MCP_TOKEN",
        "KUBERNETES_SERVICE_HOST",
        "KODEHUB_PASSWORD",
    ] {
        c.env_remove(k);
    }
    c.env("KODEHUB_HOME", work.join("home"))
        .env("KODEHUB_WORKDIR", work)
        .env("KODEHUB_SERVER_URL", &t.url)
        .env("KODEHUB_TOKEN", &t.pat)
        .env("KODEHUB_PROJECT", t.store.project_id().unwrap())
        .args(args)
        .stdin(std::process::Stdio::null());
    if let Some(p) = password {
        c.env("KODEHUB_PASSWORD", p);
    }
    // the hub under test runs on this test's runtime: wait for the command off it
    let out = tokio::task::spawn_blocking(move || c.output().unwrap())
        .await
        .unwrap();
    (
        out.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kodehub_sync_and_import_are_commands_of_the_cli() {
    let t = seeded("s8cmd").await;
    let r = Remote::new();
    let url = r.url();
    set_project(&t, "git_sync_granularity", json!("timer")).await;

    // plan: what is ready, and the warning that goes with the timer
    let (ok, out) = kodehub(&t, &r.work, &["sync", "plan"], None).await;
    assert!(ok, "{out}");
    assert!(out.contains("granularity: timer"), "{out}");
    assert!(out.contains("not recommended"), "{out}");
    assert!(out.contains("ready: timer"), "{out}");

    // with no repository named anywhere the CLI says what is missing
    let (ok, out) = kodehub(&t, &r.work, &["sync", "push"], None).await;
    assert!(!ok, "{out}");
    assert!(out.contains("--remote"), "{out}");

    // push: one commit on the remote
    let (ok, out) = kodehub(&t, &r.work, &["sync", "push", "--remote", &url], None).await;
    assert!(ok, "{out}");
    assert!(out.contains("push: timer run -> commit"), "{out}");
    assert_eq!(r.commits().len(), 1);
    // the clone is the CLI's own, under its working directory
    let pid = t.store.project_id().unwrap();
    assert!(r
        .work
        .join(".kodehub/sync")
        .join(&pid)
        .join(".git")
        .exists());

    // a developer commits; `sync pull` hands it to the hub as a work item
    let dev = r.dev_clone();
    let m = r.manifest();
    let p = path_of(&m, ".hash_password");
    let text = std::fs::read_to_string(dev.join(&p)).unwrap();
    std::fs::write(dev.join(&p), text.replace("{\n", "{\n    // from Git\n")).unwrap();
    r.dev_commit("Comment the hasher");
    let (ok, out) = kodehub(&t, &r.work, &["sync", "pull", "--remote", &url], None).await;
    assert!(ok, "{out}");
    assert!(out.contains("-> work item wi-"), "{out}");
    assert!(out.contains("against release 0.1.0"), "{out}");
    assert_eq!(git_items(&t).await.len(), 1);

    // the repository can also come from the project's setting; `run` pulls and pushes once
    let (s, v) = set_project(
        &t,
        "git_sync_remote",
        json!({"repo_url": url, "branch": "main"}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (ok, out) = kodehub(&t, &r.work, &["--json", "sync", "run"], None).await;
    assert!(ok, "{out}");
    let v: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    assert_eq!(v["granularity"], "timer", "{v}");
    assert_eq!(v["pushed"], json!([]), "inside the timer's interval: {v}");
    assert_eq!(
        r.commits().len(),
        2,
        "the developer's commit and the first sync"
    );

    // import: the CLI reads a repository here and sends its units. An agent's token may not
    // start an import; a person may
    let src = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(src.path().join("src")).unwrap();
    std::fs::write(
        src.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("src/lib.rs"),
        "pub fn double(x: i32) -> i32 {\n    x * 2\n}\n\npub fn triple(x: i32) -> i32 {\n    x * 3\n}\n",
    )
    .unwrap();
    let dir = src.path().to_str().unwrap().to_string();
    let (ok, out) = kodehub(&t, &r.work, &["import", &dir], None).await;
    assert!(!ok, "{out}");
    assert!(out.contains("403"), "{out}");
    let (ok, out) = kodehub(
        &t,
        &r.work,
        &["import", &dir, "--user", "tester"],
        Some("password123"),
    )
    .await;
    assert!(ok, "{out}");
    // the two functions, and the package's manifest, which comes in whole (D-152)
    assert!(out.contains("3 code unit(s) sent"), "{out}");
    let staged = t
        .store
        .aql(
            "FOR u IN @@import_staging FILTER u.state != 'source' SORT u.name RETURN u.name",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(
        staged,
        [json!("Cargo.toml"), json!("double"), json!("triple")]
    );
    t.stop().await;
}
