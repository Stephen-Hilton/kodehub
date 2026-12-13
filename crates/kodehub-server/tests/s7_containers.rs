//! S7 acceptance: build and test containers (local runtime: the same `kodehub-worker` entrypoint
//! as a subprocess), shell tests, build once / test many, formal runs, new failures become
//! high-priority rework, and failures already present at the baseline are not blamed.
mod common;

use common::*;
use kodehub_runner::jobs::JobRuntime;
use kodehub_server::orchestrator::Orchestrator;
use kodehub_store::queue::NewWorkItem;
use serde_json::json;

fn orchestrator(t: &TestServer, objects: &std::path::Path) -> Orchestrator {
    let r = t.state.runner.clone();
    let storage = format!("file://{}", objects.display());
    Orchestrator {
        store: t.store.clone(),
        runner: r.clone(),
        storage: kodehub_storage::StorageClient::new(&storage, None),
        jobs: JobRuntime::Local {
            worker: repo().join("target/debug/kodehub-worker"),
            env: vec![
                ("KODEHUB_HOME".into(), r.home.display().to_string()),
                (
                    "KODEHUB_CARGO_TARGET".into(),
                    r.cargo_target.display().to_string(),
                ),
                ("KODEHUB_PYENV".into(), r.pyenv.display().to_string()),
                ("KODEHUB_STORAGE_URL".into(), storage),
            ],
        },
        owner: "orch-test".into(),
        events: t.state.events.clone(),
    }
}

async fn run_item(t: &TestServer, o: &Orchestrator, target: &str) -> serde_json::Value {
    let p = t.store.project_id().unwrap();
    let w = t
        .store
        .enqueue(&NewWorkItem {
            project: p,
            agent_type: "test_run".into(),
            kind: "test_now".into(),
            target: Some(target.into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        o.tick().await.unwrap(),
        "the orchestrator claimed the test run"
    );
    let done = t
        .store
        .work_item(w["_key"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(done["state"], "done", "{done}");
    done["result"].clone()
}

#[tokio::test]
async fn containers_build_once_test_many_and_rework_new_failures() {
    let t = TestServer::start("s7c").await;
    let objects = tempfile::tempdir().unwrap();
    let o = orchestrator(&t, objects.path());
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;

    // whole project: one bundle per language is built, every test runs from it
    let r1 = run_item(&t, &o, "project").await;
    assert_eq!(r1["tests"], 9, "{r1}");
    assert_eq!(r1["failed"], 0, "{r1}");
    assert_eq!(r1["bundles_built"], 2);
    assert_eq!(r1["runtime"], "local");
    // the bundles are in storage, keyed by closure; build nodes link (`build_of`) to the
    // versions they were built from: every test and everything in the tests' closures
    let arts = t
        .store
        .aql(
            "FOR a IN @@builds FILTER a.storage_key != null RETURN a",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(arts.len(), 2);
    assert!(arts.iter().all(|a| a["closure_hash"].is_string()));
    let links = t
        .store
        .aql(
            "RETURN COUNT(FOR x IN @@build_of FILTER STARTS_WITH(x._to, 'test_versions/') RETURN 1)",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(links[0], 9);
    let code_links = t
        .store
        .aql(
            "RETURN COUNT(FOR x IN @@build_of FILTER STARTS_WITH(x._to, 'code_versions/') RETURN 1)",
            json!({}),
        )
        .await
        .unwrap();
    assert!(code_links[0].as_u64().unwrap() > 0);
    // formal runs are recorded
    let formal = t
        .store
        .aql(
            "FOR r IN @@test_logs FILTER r.formal == true AND r.kind == 'test' RETURN r",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(formal.len(), 9);

    // built once, tested many times: the second run reuses both bundles
    let r2 = run_item(&t, &o, "project").await;
    assert_eq!(r2["bundles_built"], 0);
    assert_eq!(r2["bundles_reused"], 2);
    // a component runs only the tests that reach code beneath it (here the Rust tests, which
    // all go through verify_credentials → verify_password), from the already-built bundle
    let rc = run_item(&t, &o, "components/password-hashing").await;
    assert_eq!(rc["tests"], 5, "{rc}");
    assert_eq!(rc["bundles_built"], 0);
    assert_eq!(rc["bundles"].as_array().unwrap().len(), 1);

    // a broken helper: new failures become high-priority rework items, once
    let d = t.ok("GET", "/api/symbols/verify_password", None).await;
    let content = kodehub_core::model::VersionContent {
        kind: kodehub_core::model::Kind::Function,
        language: kodehub_core::model::Language::Rust,
        signature: d["version"]["signature"].as_str().unwrap().into(),
        body: "let _ = (password, hash);\nfalse".into(),
        attributes: json!({}),
    };
    t.store
        .write_version("verify_password", &content, "test")
        .await
        .unwrap();
    let r3 = run_item(&t, &o, "project").await;
    assert!(r3["failed"].as_u64().unwrap() > 0);
    assert_eq!(r3["bundles_built"], 1, "only the Rust bundle changed");
    let regressions = r3["regressions"].as_array().unwrap().clone();
    assert!(!regressions.is_empty());
    let p = t.store.project_id().unwrap();
    let rework: Vec<_> = t
        .store
        .list_work_items(Some(&p), Some("queued"), 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|w| w["kind"] == "fix_failure")
        .collect();
    assert_eq!(rework.len(), regressions.len());
    assert!(rework
        .iter()
        .all(|w| w["priority"] == 100 && w["agent_type"] == "coding"));
    let r4 = run_item(&t, &o, "project").await;
    assert!(
        r4["regressions"].as_array().unwrap().is_empty(),
        "already failing: not new"
    );

    // baseline: a proposal that does not fix the helper is not blamed for its failures
    let cs = t
        .ok(
            "POST",
            "/api/proposals",
            Some(json!({"title": "tweak", "intent": "x"})),
        )
        .await;
    let k = cs["_key"].as_str().unwrap().to_string();
    let vc = t.ok("GET", "/api/symbols/verify_credentials", None).await;
    t.ok("POST", &format!("/api/work-items/{k}/proposal/versions"), Some(json!({
        "symbol": "verify_credentials",
        "signature": vc["version"]["signature"], "body": format!("// tweak\n{}", vc["version"]["body"].as_str().unwrap()),
    }))).await;
    t.ok("POST", &format!("/api/work-items/{k}/proposal/test"), None)
        .await;
    let checks = t
        .ok("GET", &format!("/api/work-items/{k}/proposal/checks"), None)
        .await["checks"]
        .clone();
    let pre = checks["preexisting_failures"].as_array().unwrap();
    assert!(!pre.is_empty(), "{checks}");
    assert!(
        checks["failing_tests"].as_array().unwrap().is_empty(),
        "{checks}"
    );
    t.stop().await;
}

/// Code that came in whole from a repository and that the hub cannot build (names qualified
/// by package and module do not make one flat crate) fails its formal run, and the failure
/// is recorded. It is not a regression: no rework is queued, on the first run or later.
#[tokio::test]
async fn code_that_never_built_fails_without_queueing_rework() {
    let t = TestServer::start("s7nb").await;
    let objects = tempfile::tempdir().unwrap();
    let o = orchestrator(&t, objects.path());
    let unit = |name: &str, kind: &str, body: &str, refs: serde_json::Value| {
        json!({"id": name, "name": name, "language": "rust", "kind": kind, "package": "ws",
               "module": "m", "file": "crates/ws/src/m.rs", "decomposed": true,
               "signature": if kind == "test" { "()" } else { "() -> u32" },
               "body": body, "visibility": "public", "references": refs})
    };
    let done = t
        .uok(
            "POST",
            "/api/git/import",
            Some(json!({
                "repo_url": "file:///tmp/ws", "commit": "0".repeat(40),
                "units": [
                    unit("ws::m::one", "function", "1", json!([])),
                    unit("ws::m::tests::one_is_one", "test", "assert_eq!(one(), 1);", json!(["one"])),
                ],
                "mapping": {
                    "contexts": [{"name": "Ws"}],
                    "containers": [{"name": "ws-lib", "parent": "Ws"}],
                    "components": [{"name": "m", "parent": "ws-lib", "units": ["crates/ws/src/m.rs"]}],
                },
            })),
        )
        .await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["applied"]["imported"], 2, "{done}");

    let fix_items = || async {
        let p = t.store.project_id().unwrap();
        t.store
            .list_work_items(Some(&p), None, 100)
            .await
            .unwrap()
            .into_iter()
            .filter(|w| w["kind"] == "fix_failure")
            .count()
    };
    for round in 1..=2 {
        let r = run_item(&t, &o, "project").await;
        assert_eq!(r["tests"], 1, "round {round}: {r}");
        assert_eq!(r["failed"], 1, "round {round}: {r}");
        assert!(
            r["regressions"].as_array().unwrap().is_empty(),
            "round {round}: never built, so not a regression: {r}"
        );
        assert_eq!(fix_items().await, 0, "round {round}");
    }
    // the failure is on record, with the build's own words
    let logs = t
        .store
        .aql(
            "FOR r IN @@test_logs FILTER r.formal == true AND r.kind == 'test' RETURN r",
            json!({}),
        )
        .await
        .unwrap();
    assert!(!logs.is_empty());
    assert!(logs.iter().all(
        |l| l["status"] == "fail" && l["output"].as_str().unwrap().starts_with("build failed")
    ));
    t.stop().await;
}
