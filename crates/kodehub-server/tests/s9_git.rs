//! S9 acceptance: Git import creates functions (not files) as code nodes through an import agent's
//! mapping; re-import is refused; the seed project round-trips through a repository; a
//! project's database backup restores alone.
//!
//! Since build spec C-19 the hub never reaches into Git: the CLI reads the repository on the
//! customer's machine (`kodehub import`, `kodehub_cli::import::scan`) and sends the parsed
//! units, and the way out is the CLI's Git sync (`kodehub sync push`, covered in full by
//! `s8_git_sync.rs`).
mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};

use common::*;
use kodehub_agents::{AgentBackend, AgentOutput, AgentTask, EngineOptions};
use kodehub_server::orchestrator::AgentDispatcher;
use serde_json::json;

fn sh(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
}

fn fixture_repo(dir: &Path) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::create_dir_all(dir.join("web")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/lib.rs"),
        "pub struct Counter {\n    pub n: u32,\n}\n\nimpl Counter {\n    pub fn bump(&mut self) -> u32 {\n        self.n += 1;\n        self.n\n    }\n}\n\npub fn double(x: i32) -> i32 {\n    helper(x) * 2\n}\n\nfn helper(x: i32) -> i32 {\n    x\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("app/util.py"),
        "def greet(name):\n    return f\"hi {name}\"\n\nclass Cart:\n    def total(self, items):\n        return sum(items)\n",
    )
    .unwrap();
    std::fs::write(dir.join("web/index.js"), "export const x = 1;\n").unwrap();
    sh(dir, &["init", "-q", "-b", "main"]);
    sh(
        dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "add",
            "-A",
        ],
    );
    sh(
        dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            "init",
        ],
    );
}

/// The import agent: map Rust units to one component, Python to another.
struct ImportAgent {
    seen: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl AgentBackend for ImportAgent {
    fn name(&self) -> &str {
        "scripted"
    }
    async fn run(&self, task: &AgentTask) -> kodehub_agents::Result<AgentOutput> {
        self.seen.lock().unwrap().push(task.label.clone());
        let import = regex::Regex::new(r#""import":"(imp-[0-9a-f]+)""#)
            .unwrap()
            .captures(&task.input.replace([' ', '\n'], ""))
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        let json = json!({"change_log": "one context, one container, two components", "actions": [{
        "type": "import_mapping", "import": import,
        "contexts": [{"name": "Demo"}],
        "containers": [{"name": "demo-lib", "parent": "Demo"}],
        "components": [
            {"name": "math", "parent": "demo-lib", "units": ["demo::"]},
            {"name": "py-util", "parent": "demo-lib", "units": ["app.util"]}
        ]}]});
        Ok(AgentOutput {
            text: json.to_string(),
            json,
            transcript: vec![],
            backend: "scripted".into(),
            model: "m".into(),
            duration_ms: 0,
            usage: json!({}),
        })
    }
}

#[tokio::test]
async fn import_maps_functions_export_round_trips_backups_restore() {
    let agent = Arc::new(ImportAgent {
        seen: Mutex::new(vec![]),
    });
    let a2 = agent.clone();
    let t = TestServer::start_with("s9", move |st, _| {
        st.dispatch = false;
        kodehub_server::install_agents(st, "http://127.0.0.1:1", EngineOptions::default());
        let e = Arc::try_unwrap(st.engine.take().unwrap()).ok().unwrap();
        st.engine = Some(Arc::new(e.with_backend(a2)));
    })
    .await;
    let d = AgentDispatcher {
        store: t.store.clone(),
        engine: t.state.engine.clone().unwrap(),
        owner: "agents".into(),
        events: t.state.events.clone(),
    };
    let pid = t.store.project_id().unwrap();
    let src = tempfile::tempdir().unwrap();
    fixture_repo(src.path());

    // import: the CLI parses the repository where it is, the hub stages the units, the
    // import agent maps them, and its work item's proposal is accepted
    let scanned = kodehub_cli::import::scan(src.path().to_str().unwrap(), None).unwrap();
    assert!(scanned["repo_url"].as_str().unwrap().starts_with("file://"));
    assert_eq!(
        scanned["commit"].as_str().unwrap().len(),
        40,
        "{}",
        scanned["commit"]
    );
    let queued = t.ok("POST", "/api/git/import", Some(scanned.clone())).await;
    assert!(queued["staged"].as_u64().unwrap() >= 7, "{queued}");
    // no container job clones anything: the only work queued is the import agent's
    let items = t.store.list_work_items(Some(&pid), None, 50).await.unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["agent_type"], "import");
    assert!(d.tick().await.unwrap(), "the import agent ran");
    let ia = t
        .store
        .list_work_items(Some(&pid), None, 50)
        .await
        .unwrap()
        .into_iter()
        .find(|w| w["agent_type"] == "import")
        .unwrap();
    assert_eq!(ia["state"], "done", "{ia}");
    // functions, methods and classes are code nodes — files are not
    let syms: Vec<String> = t
        .store
        .aql(
            "FOR s IN UNION((FOR x IN @@code RETURN x), (FOR x IN @@tests RETURN x))
               SORT s.display_name RETURN s.display_name",
            json!({}),
        )
        .await
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    for want in [
        "double",
        "helper",
        "Counter",
        "Counter::bump",
        "app.util.greet",
        "app.util.Cart",
        "app.util.Cart.total",
    ] {
        assert!(
            syms.contains(&want.to_string()),
            "missing {want} in {syms:?}"
        );
    }
    assert!(
        !syms
            .iter()
            .any(|s| s.ends_with(".rs") || s.ends_with(".py")),
        "{syms:?}"
    );
    // the imported code is in the current release
    let dbl = t.ok("GET", "/api/symbols/double", None).await;
    assert_eq!(dbl["version"]["body"], "helper(x) * 2");
    let tree = t.store.tree(None).await.unwrap();
    assert!(tree.version(dbl["node"].as_str().unwrap()).is_some());
    // the C4 mapping, a generated requirement per component, no orphans; the JavaScript file
    // is not decomposed and comes in whole, as one `module` code node
    for n in [
        "contexts/demo",
        "containers/demo-lib",
        "components/math",
        "components/py-util",
    ] {
        assert!(t.store.get_node(n).await.is_ok(), "{n}");
    }
    assert!(t.store.orphans().await.unwrap().is_empty());
    let whole = t
        .ok("GET", "/api/symbols/javascript-web-index.js", None)
        .await;
    assert_eq!(whole["symbol"]["kind"], "module", "{whole}");
    assert_eq!(whole["symbol"]["language"], "javascript");
    assert_eq!(whole["version"]["body"], "export const x = 1;");
    assert_eq!(whole["version"]["attributes"]["decomposed"], false);
    assert_eq!(
        whole["version"]["attributes"]["imported_from"],
        "web/index.js"
    );
    // the mapping did not name it: it lands in a component of its own, in view
    let home = t
        .store
        .aql(
            "FOR e IN @@contains FILTER e._to == @n AND STARTS_WITH(e._from, 'components/')
               RETURN DOCUMENT(e._from).name",
            json!({"n": whole["node"]}),
        )
        .await
        .unwrap();
    assert_eq!(home, vec![json!("unmapped imported code")]);
    let staged = t
        .store
        .aql(
            "FOR u IN @@import_staging FILTER u.state != 'source' COLLECT s = u.state WITH COUNT INTO n RETURN [s, n]",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(staged.len(), 1, "{staged:?}");
    assert_eq!(staged[0][0], "imported");
    assert!(t.ok("GET", "/api/invariants", None).await["ok"] == true);
    // importing the same repository again is refused: later changes come in through the sync
    let (s, v) = t.ui("POST", "/api/git/import", Some(scanned)).await;
    assert_eq!(s, 409, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("kodehub sync pull"),
        "{v}"
    );

    // export round trip: the seed project, in a second project, to a bare repository
    let p2 = t
        .uok("POST", "/api/projects", Some(json!({"name": "Seeded"})))
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let q = |path: &str| format!("{path}?project={p2}");
    t.ok("POST", &q("/api/seed"), Some(json!({"path": seed_path()})))
        .await;
    let bare = tempfile::tempdir().unwrap();
    sh(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
    let burl = bare.path().display().to_string();
    // the CLI pushes (timer granularity: the seed's tests have not been run)
    let (st, v) = t
        .ui(
            "PUT",
            &format!("/api/scopes/project:{p2}/settings/git_sync_granularity"),
            Some(json!({"value": "timer"})),
        )
        .await;
    assert_eq!(st, 200, "{v}");
    let mut cli = kodehub_cli::Client::new(&t.url);
    cli.token = Some(t.pat.clone());
    cli.project = Some(p2.clone());
    let work = tempfile::tempdir().unwrap();
    let opts = kodehub_cli::sync::SyncOpts {
        remote: Some(burl.clone()),
        branch: Some("main".into()),
        dir: None,
    };
    let ex = kodehub_cli::sync::push(&cli, &opts, work.path())
        .await
        .unwrap();
    assert!(ex["pushed"][0]["commit"].is_string(), "{ex}");
    let clone = tempfile::tempdir().unwrap();
    sh(clone.path(), &["clone", "-q", &burl, "out"]);
    let out = clone.path().join("out");
    let files = walkdir(out.join("src"));
    let lib = files
        .iter()
        .find(|f| f.ends_with("/verify_credentials.rs"))
        .unwrap_or_else(|| panic!("{files:?}"));
    let lib = std::fs::read_to_string(lib).unwrap();
    assert!(lib.contains("fn verify_credentials"), "{lib}");
    assert!(out.join("README.md").exists());
    assert!(std::fs::read_to_string(out.join("README.md"))
        .unwrap()
        .contains("Explore the code"));
    assert!(files.iter().any(|f| f.ends_with(".py")), "{files:?}");
    // a second run inside the timer's interval pushes nothing
    let ex2 = kodehub_cli::sync::push(&cli, &opts, work.path())
        .await
        .unwrap();
    assert_eq!(ex2["pushed"], json!([]), "{ex2}");
    // …and the pushed repository imports back: the seed's functions are found again
    let p3 = t
        .uok("POST", "/api/projects", Some(json!({"name": "Round trip"})))
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let back = kodehub_cli::import::scan(out.to_str().unwrap(), None).unwrap();
    t.ok("POST", &format!("/api/git/import?project={p3}"), Some(back))
        .await;
    let staged = t
        .store
        .for_project(&p3)
        .aql("FOR u IN @@import_staging RETURN u.name", json!({}))
        .await
        .unwrap();
    // (one file per node in the A4.3 layout, so a function's name carries its folders)
    assert!(
        staged
            .iter()
            .any(|n| n.as_str().unwrap().ends_with("::verify_credentials")),
        "{staged:?}"
    );
    assert!(
        staged
            .iter()
            .any(|n| n.as_str().unwrap().ends_with(".login")),
        "{staged:?}"
    );

    // a project's database backup restores alone, as a new project
    let b = t.uok("POST", &q("/api/backups"), None).await;
    let key = b["key"].as_str().unwrap().to_string();
    assert!(key.starts_with(&format!("projects/{p2}/backups/")));
    std::env::set_var("KODEHUB_STORAGE_URL", "");
    let r = t
        .uok(
            "POST",
            "/api/projects/restore",
            Some(json!({"key": key, "name": "Restored"})),
        )
        .await;
    let p4 = r["project"].as_str().unwrap().to_string();
    let count = |p: &str| {
        let s = t.store.for_project(p);
        async move {
            s.aql(
                "RETURN [COUNT(FOR x IN @@code RETURN 1), COUNT(FOR x IN @@tests RETURN 1),
                         COUNT(FOR x IN @@code_versions RETURN 1), COUNT(FOR x IN @@contains RETURN 1)]",
                json!({}),
            )
                .await
                .unwrap()[0]
                .clone()
        }
    };
    assert_eq!(count(&p4).await, count(&p2).await);
    assert!(t
        .store
        .for_project(&p4)
        .check_invariants()
        .await
        .unwrap()
        .is_empty());
    t.stop().await;
}

/// Where nothing in the hub can map an import (Local, with no model credential), the person
/// importing says where each file goes: `kodehub import --mapping`. The hub applies it in
/// the same request, as that person, with no agent and no model. Tests come in as tests
/// and hang from what they exercise; files in other languages come in whole and can be
/// checked out and changed like any node.
#[tokio::test]
async fn the_importer_supplies_the_mapping_when_no_agent_can() {
    let t = TestServer::start("s9map").await;
    let pid = t.store.project_id().unwrap();
    let src = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(src.path().join("tests")).unwrap();
    std::fs::write(
        src.path().join("tests/api.rs"),
        "#[test]\nfn doubles() {\n    assert_eq!(demo::double(2), 4);\n}\n\n#[test]\nfn starts() {\n    assert!(true);\n}\n",
    )
    .unwrap();
    // a type and a function whose names differ only in case
    std::fs::create_dir_all(src.path().join("src")).unwrap();
    std::fs::write(
        src.path().join("src/shape.rs"),
        "pub struct Area {\n    pub w: u32,\n}\n\npub fn area() -> u32 {\n    1\n}\n",
    )
    .unwrap();
    fixture_repo(src.path());
    let mut scanned = kodehub_cli::import::scan(src.path().to_str().unwrap(), None).unwrap();
    let mapping = json!({
    "contexts": [{"name": "Demo", "description": "The demo."}],
    "containers": [{"name": "demo-lib", "parent": "Demo", "description": "The library."}],
    "components": [
        {"name": "math", "parent": "demo-lib", "description": "Arithmetic.",
         "units": ["src/lib.rs", "src/shape.rs", "Cargo.toml"]},
        {"name": "math-tests", "parent": "demo-lib", "units": ["tests/api.rs"],
         "exercises": ["math"]},
        {"name": "py-util", "parent": "demo-lib", "units": ["app.util"]},
        {"name": "web", "parent": "demo-lib", "units": ["web/index.js"]}
    ]});
    scanned["mapping"] = mapping;
    // an agent may not: a mapping places code, and that is a person's call here
    let (s, v) = t
        .req("POST", "/api/git/import", Some(scanned.clone()))
        .await;
    assert_eq!(s, 403, "{v}");
    let done = t
        .uok("POST", "/api/git/import", Some(scanned.clone()))
        .await;
    assert_eq!(done["state"], "done", "{done}");
    // the JavaScript file and the manifest come in whole; nothing was left unmapped
    assert_eq!(done["applied"]["opaque"], 2, "{done}");
    assert_eq!(done["applied"]["imported"], 11, "{done}");
    assert_eq!(done["applied"]["components"].as_array().unwrap().len(), 4);
    // one work item, finished, never offered to an agent
    let items = t.store.list_work_items(Some(&pid), None, 50).await.unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["state"], "done", "{}", items[0]);
    assert_eq!(items[0]["proposal"]["state"], "accepted");
    // the descriptions the mapping gave are on the nodes
    let math = t.store.get_node("components/math").await.unwrap();
    assert_eq!(math["description"], "Arithmetic.");
    // a test is a test node. One that names the code it calls hangs from that code; one
    // that names none hangs from the component the mapping said its tests exercise
    let tested_from = |key: &'static str| {
        let t = &t;
        async move {
            let test = t.ok("GET", &format!("/api/symbols/{key}"), None).await;
            assert_eq!(test["symbol"]["kind"], "test", "{test}");
            t.store
                .aql(
                    "FOR e IN @@tested_with FILTER e._to == @t RETURN e._from",
                    json!({"t": test["node"]}),
                )
                .await
                .unwrap()
        }
    };
    let double = t.ok("GET", "/api/symbols/double", None).await;
    assert_eq!(
        tested_from("tests-api-doubles").await,
        vec![double["node"].clone()]
    );
    assert_eq!(
        tested_from("tests-api-starts").await,
        vec![json!(math["_id"])]
    );
    // it calls what it names, and the method belongs to its type
    let edges = t
        .store
        .aql(
            "LET calls = (FOR e IN @@calls RETURN [DOCUMENT(e._from).display_name, DOCUMENT(e._to).display_name])
             LET members = (FOR e IN @@member_of RETURN [DOCUMENT(e._from).display_name, DOCUMENT(e._to).display_name])
             RETURN {calls, members}",
            json!({}),
        )
        .await
        .unwrap();
    let calls = edges[0]["calls"].as_array().unwrap();
    assert!(calls.contains(&json!(["double", "helper"])), "{calls:?}");
    assert!(
        calls.contains(&json!(["tests::api::doubles", "double"])),
        "{calls:?}"
    );
    let members = edges[0]["members"].as_array().unwrap();
    assert!(
        members.contains(&json!(["Counter::bump", "Counter"])),
        "{members:?}"
    );
    assert!(
        members.contains(&json!(["app.util.Cart.total", "app.util.Cart"])),
        "{members:?}"
    );
    assert!(t.store.orphans().await.unwrap().is_empty());
    assert!(t.ok("GET", "/api/invariants", None).await["ok"] == true);
    // the whole file is a node with a file form: it is in a checkout under its own name
    let js = t
        .ok("GET", "/api/symbols/javascript-web-index.js", None)
        .await;
    assert_eq!(js["symbol"]["kind"], "module");
    let tree = t.store.tree(None).await.unwrap();
    let file = t
        .store
        .node_file(&tree, js["node"].as_str().unwrap())
        .await
        .unwrap()
        .expect("a whole file has a file form");
    assert_eq!(
        file["path"], "src/demo/demo-lib/web/web__index.js",
        "{file}"
    );
    assert_eq!(file["content"], "export const x = 1;\n");
    // two nodes of one component named alike but for case are two files on any file
    // system: the second says so in its name, the same way in every checkout
    let mut paths = Vec::new();
    for key in ["shape-Area", "shape-area"] {
        let node = t.ok("GET", &format!("/api/symbols/{key}"), None).await;
        let file = t
            .store
            .node_file(&tree, node["node"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
        paths.push(file["path"].as_str().unwrap().to_string());
    }
    assert_eq!(
        paths,
        [
            "src/demo/demo-lib/math/shape__Area.rs",
            "src/demo/demo-lib/math/shape__area~2.rs"
        ]
    );
    // a second import of the same repository is refused, mapping or not
    let (s, v) = t.ui("POST", "/api/git/import", Some(scanned)).await;
    assert_eq!(s, 409, "{v}");
    t.stop().await;
}

fn walkdir(d: std::path::PathBuf) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&d) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walkdir(p));
            } else {
                out.push(p.display().to_string());
            }
        }
    }
    out
}
