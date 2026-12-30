//! Build spec step S7, workers (A1/A2):
//!
//! - C-23, O-4, O-6: `kodehub-worker serve` is its own service. It takes build and test work
//!   from the hub through the API, runs it in ephemeral containers (here the local runtime:
//!   the same entrypoint as a subprocess), and uploads artifacts (by closure hash) and
//!   results through the API only. It is started here with no database and no storage
//!   credential in its environment, and a full build-and-test cycle completes.
//! - O-7: every test result has `platform`; a target passes only with a passing result from
//!   its platform; a result reported from outside by a worker or CI token is accepted.
//! - O-8: results and artifacts record the authenticated worker, the platform and the closure
//!   hash; with `required_worker` set, promotion waits for a result from that worker.
//! - H-28 via O-7: a release that targets linux and macos is complete only after a passing
//!   result from each.
mod common;

use common::*;
use serde_json::{json, Value};

/// A worker identity: an agent user marked as a worker, with its own token.
async fn worker_token(t: &TestServer, name: &str) -> (String, String) {
    let agent = t
        .uok(
            "POST",
            "/api/agent-users",
            Some(json!({"name": name, "worker": true})),
        )
        .await;
    assert_eq!(agent["worker"], true, "{agent}");
    let tok = t
        .uok(
            "POST",
            "/api/tokens",
            Some(json!({"agent": agent["key"], "name": "worker", "permission": "write"})),
        )
        .await;
    (
        tok["token"].as_str().unwrap().to_string(),
        format!("remote_agents/{}", agent["key"].as_str().unwrap()),
    )
}

async fn queue_test_run(t: &TestServer) -> String {
    let p = t.store.project_id().unwrap();
    let w = t
        .store
        .enqueue(&kodehub_store::queue::NewWorkItem {
            project: p,
            agent_type: "test_run".into(),
            kind: "test_now".into(),
            target: Some("project".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    w["_key"].as_str().unwrap().to_string()
}

/// Start `kodehub-worker serve --once` with an environment that holds the hub's address, the
/// worker's own token, and nothing about the database or the object store.
fn worker_command(
    t: &TestServer,
    token: &str,
    scratch: &std::path::Path,
) -> tokio::process::Command {
    let r = &t.state.runner;
    let mut c = tokio::process::Command::new(repo().join("target/debug/kodehub-worker"));
    c.arg("serve").arg("--once").env_clear();
    for k in [
        "PATH",
        "HOME",
        "TMPDIR",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "USER",
    ] {
        if let Ok(v) = std::env::var(k) {
            c.env(k, v);
        }
    }
    c.env("KODEHUB_HUB_URL", &t.url)
        .env("KODEHUB_WORKER_TOKEN", token)
        .env("KODEHUB_WORKER_SCRATCH", scratch)
        // where the build container keeps its toolchain caches (not a credential)
        .env("KODEHUB_HOME", &r.home)
        .env("KODEHUB_CARGO_TARGET", &r.cargo_target)
        .env("KODEHUB_PYENV", &r.pyenv);
    c
}

async fn run_worker(t: &TestServer, token: &str, scratch: &std::path::Path) {
    let cmd = worker_command(t, token, scratch);
    // the point of the test: no database and no object-store credential reaches the worker
    for (k, _) in cmd.as_std().get_envs() {
        let k = k.to_string_lossy();
        assert!(
            !k.contains("ARANGO") && !k.contains("STORAGE"),
            "{k} must not be in a worker's environment"
        );
    }
    let mut cmd = cmd;
    let out = cmd.output().await.expect("kodehub-worker starts");
    assert!(
        out.status.success(),
        "worker failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn a_worker_with_no_database_or_storage_credential_builds_and_tests_through_the_api() {
    // build and test work is left to workers: the hub's own loop is not running in tests
    let t = TestServer::start_with("s7worker", |st, _| st.dispatch = false).await;
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let (token, worker_id) = worker_token(&t, "build farm").await;
    let scratch = tempfile::tempdir().unwrap();

    // only a worker reaches the worker routes: not a coding agent's token, not a person,
    // not an agent session
    let (s, v) = t.req("POST", "/api/worker/claim", Some(json!({}))).await;
    assert_eq!(
        (s, v["kind"].as_str()),
        (403, Some("worker_required")),
        "{v}"
    );
    let (s, v) = t.ui("POST", "/api/worker/claim", Some(json!({}))).await;
    assert_eq!(
        (s, v["kind"].as_str()),
        (403, Some("worker_required")),
        "{v}"
    );
    let (_, opened) = t
        .req_as(
            Some(&token),
            "POST",
            "/api/agent-sessions",
            Some(json!({"pid": 1, "host": "h", "command": "agent", "name": "w"})),
        )
        .await;
    if let Some(session_token) = opened["token"].as_str() {
        let (s, _) = t
            .req_as(
                Some(session_token),
                "POST",
                "/api/worker/claim",
                Some(json!({})),
            )
            .await;
        assert_eq!(s, 403, "an agent session is not a worker");
    }
    let (s, _) = t
        .req_as(None, "POST", "/api/worker/claim", Some(json!({})))
        .await;
    assert_eq!(s, 401);
    // nothing to do yet
    let (s, v) = t
        .req_as(Some(&token), "POST", "/api/worker/claim", Some(json!({})))
        .await;
    assert_eq!((s, &v["work"]), (200, &Value::Null), "{v}");

    // a worker that was handed a database or storage credential refuses to start
    let mut bad = worker_command(&t, &token, scratch.path());
    bad.env("KODEHUB_ARANGO_PASSWORD", "x");
    let out = bad.output().await.unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("holds no database or object-store credential"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // a full cycle: claim, build in a container, upload by closure hash, test, report
    let item = queue_test_run(&t).await;
    run_worker(&t, &token, scratch.path()).await;
    let done = t.store.work_item(&item).await.unwrap();
    assert_eq!(done["state"], "done", "{done}");
    let r = &done["result"];
    assert_eq!(r["tests"], 9, "{r}");
    assert_eq!((&r["passed"], &r["failed"]), (&json!(9), &json!(0)), "{r}");
    assert_eq!(r["bundles_built"], 2);
    assert_eq!(r["runtime"], "local");
    assert_eq!(r["worker"], json!(worker_id));
    let platform = std::env::consts::OS;
    assert_eq!(r["platform"], json!(platform));
    // the plan the worker was handed is on the work item: bundles by closure hash
    let plan = &done["worker_plan"];
    assert_eq!(plan["worker"], json!(worker_id));
    assert_eq!(plan["bundles"].as_array().unwrap().len(), 2);

    // O-7, O-8: every result records the platform, the authenticated worker and the closure
    // hash it ran at
    let logs = t
        .store
        .aql(
            "FOR l IN @@test_logs FILTER l.work_item == @w RETURN l",
            json!({"w": item}),
        )
        .await
        .unwrap();
    assert_eq!(logs.len(), 9);
    let g = t.store.load_code_graph().await.unwrap();
    for l in &logs {
        assert_eq!(l["platform"], json!(platform), "{l}");
        assert_eq!(l["worker"], json!(worker_id));
        assert_eq!(l["worker_name"], "build farm");
        assert_eq!(l["status"], "pass");
        assert_eq!(l["formal"], true);
        assert_eq!(l["run_by"], "worker");
        let key = kodehub_store::key_of(l["test"].as_str().unwrap());
        assert_eq!(
            l["closure_hash"],
            json!(g.closure_hash(key).unwrap()),
            "recorded at the closure hash the hub planned"
        );
    }
    // the artifacts are in the hub's object store, keyed by closure hash, and each build
    // records the worker that made it
    let builds = t
        .store
        .aql(
            "FOR b IN @@builds FILTER b.storage_key != null RETURN b",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(builds.len(), 2);
    let storage = kodehub_storage::StorageClient::from_env_or_local(&t.state.runner.home);
    for b in &builds {
        assert_eq!(b["worker"], json!(worker_id), "{b}");
        let hash = b["closure_hash"].as_str().unwrap();
        let key = b["storage_key"].as_str().unwrap();
        assert!(key.contains(hash), "{key} is addressed by its closure hash");
        assert!(storage.exists(kodehub_storage::BUCKET, key).await.unwrap());
    }
    let uploads = t
        .store
        .db
        .aql_raw(
            "FOR a IN audit_log FILTER a.action == 'worker.artifact' RETURN a",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(uploads.len(), 2, "each upload is in the audit log");
    assert!(uploads.iter().all(|a| a["actor"] == json!(worker_id)
        || a["by"] == json!(worker_id)
        || a.to_string().contains(&worker_id)));
    // nothing is left in the worker's scratch space
    let left: Vec<_> = walk(scratch.path());
    assert!(left.is_empty(), "scratch is cleaned: {left:?}");

    // built once, tested many times: the next run downloads the artifacts through the API
    let item2 = queue_test_run(&t).await;
    run_worker(&t, &token, scratch.path()).await;
    let r2 = t.store.work_item(&item2).await.unwrap()["result"].clone();
    assert_eq!(
        (&r2["bundles_built"], &r2["bundles_reused"]),
        (&json!(0), &json!(2)),
        "{r2}"
    );
    assert_eq!(r2["passed"], 9);

    // a claim is the claimer's: another worker cannot fetch its artifacts or report for it
    let (other, _) = worker_token(&t, "other farm").await;
    let item3 = queue_test_run(&t).await;
    let (_, c) = t
        .req_as(
            Some(&token),
            "POST",
            "/api/worker/claim",
            Some(json!({"platform": platform})),
        )
        .await;
    assert_eq!(c["work"]["work_item"], json!(item3), "{c}");
    let b0 = &c["work"]["bundles"][0];
    assert_eq!(b0["exists"], true);
    assert!(c["work"]["graph"]["symbols"].is_object());
    let art = format!(
        "/api/worker/artifacts/{}?work_item={item3}&language={}",
        b0["bundle"].as_str().unwrap(),
        b0["language"].as_str().unwrap()
    );
    let (s, _) = t.req_as(Some(&other), "GET", &art, None).await;
    assert_eq!(s, 409);
    let (s, _) = t
        .req_as(
            Some(&other),
            "POST",
            "/api/worker/complete",
            Some(json!({"work_item": item3, "bundles": []})),
        )
        .await;
    assert_eq!(s, 409);
    let (s, _) = t.req_as(Some(&token), "GET", &art, None).await;
    assert_eq!(s, 200);
    let (s, _) = t
        .req_as(
            Some(&token),
            "GET",
            &format!(
                "/api/worker/artifacts/{}?work_item={item3}&language=rust",
                "0".repeat(64)
            ),
            None,
        )
        .await;
    assert_eq!(s, 404, "only the artifacts of the claimed work");
    // a worker that reports nothing has passed nothing: every planned test is recorded failed
    let (s, v) = t
        .req_as(
            Some(&token),
            "POST",
            "/api/worker/complete",
            Some(json!({"work_item": item3, "bundles": []})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((&v["passed"], &v["failed"]), (&json!(0), &json!(9)), "{v}");
    // a claim can be given back
    let item4 = queue_test_run(&t).await;
    let (_, c) = t
        .req_as(Some(&token), "POST", "/api/worker/claim", Some(json!({})))
        .await;
    assert_eq!(c["work"]["work_item"], json!(item4));
    let (s, v) = t
        .req_as(
            Some(&token),
            "POST",
            "/api/worker/heartbeat",
            Some(json!({"work_item": item4})),
        )
        .await;
    assert_eq!((s, &v["held"]), (200, &json!(true)));
    let (s, _) = t
        .req_as(
            Some(&token),
            "POST",
            "/api/worker/fail",
            Some(json!({"work_item": item4, "error": "the node went away"})),
        )
        .await;
    assert_eq!(s, 200);
    assert_eq!(t.store.work_item(&item4).await.unwrap()["state"], "failed");
    t.stop().await;
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

/// One result per test of the open release, as a CI system would report them.
async fn all_results(t: &TestServer, status: &str) -> Vec<Value> {
    let g = t.store.load_code_graph().await.unwrap();
    g.symbols
        .values()
        .filter(|s| s.kind == kodehub_core::model::Kind::Test)
        .map(|s| json!({"test": s.display_name, "status": status, "output": "from CI", "duration_ms": 12}))
        .collect()
}

#[tokio::test]
async fn results_carry_their_platform_and_worker_and_a_release_needs_each_target() {
    let t = TestServer::start_with("s7platform", |st, _| st.dispatch = false).await;
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let pid = t.store.project_id().unwrap();
    let (ci, ci_id) = worker_token(&t, "mac ci").await;
    let (linux, linux_id) = worker_token(&t, "linux ci").await;
    let release = || async { t.ok("GET", "/api/releases/0.1.0", None).await };

    // the release targets linux and macos (H-28)
    let container = t.q("containers/auth-service");
    t.uok(
        "PUT",
        "/api/build-targets",
        Some(json!({"node": container, "build_targets": ["linux", "macos"]})),
    )
    .await;

    // O-7: a result reported from outside needs a worker or CI token, and a platform
    let results = all_results(&t, "pass").await;
    let body = json!({"platform": "linux", "results": results});
    let (s, v) = t.req("POST", "/api/test-results", Some(body.clone())).await;
    assert_eq!(
        (s, v["kind"].as_str()),
        (403, Some("worker_required")),
        "{v}"
    );
    let (s, _) = t.ui("POST", "/api/test-results", Some(body.clone())).await;
    assert_eq!(s, 403, "a person does not report formal results by hand");
    let (s, v) = t
        .req_as(
            Some(&linux),
            "POST",
            "/api/test-results",
            Some(json!({"platform": "", "results": results})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    assert!(v["error"]
        .as_str()
        .unwrap()
        .contains("platform is required"));

    // linux passes: accepted, recorded with the worker, the platform and the closure hash
    let (s, v) = t
        .req_as(Some(&linux), "POST", "/api/test-results", Some(body))
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["recorded"].as_array().unwrap().len(), 9, "{v}");
    assert_eq!(v["refused"], json!([]));
    assert_eq!(
        (&v["platform"], &v["worker"]),
        (&json!("linux"), &json!(linux_id))
    );
    let logs = t
        .store
        .aql("FOR l IN @@test_logs RETURN l", json!({}))
        .await
        .unwrap();
    assert_eq!(logs.len(), 9);
    let g = t.store.load_code_graph().await.unwrap();
    for l in &logs {
        assert_eq!(l["platform"], "linux");
        assert_eq!(l["worker"], json!(linux_id));
        assert_eq!(l["external"], true);
        assert_eq!(l["formal"], true);
        let key = kodehub_store::key_of(l["test"].as_str().unwrap());
        assert_eq!(l["closure_hash"], json!(g.closure_hash(key).unwrap()));
    }
    // H-28: linux alone does not complete a release that also targets macos
    let r = release().await;
    assert_eq!(r["tests_passed"], true, "{r}");
    assert_eq!(
        r["complete"], false,
        "a Linux pass does not satisfy macOS: {r}"
    );
    let targets = r["build_targets"].as_array().unwrap();
    assert!(
        targets
            .iter()
            .filter(|x| x["platform"] == "linux")
            .all(|x| x["ok"] == true),
        "{r}"
    );
    assert!(
        targets
            .iter()
            .filter(|x| x["platform"] == "macos")
            .all(|x| x["ok"] == false && x["tests_passed"] == false),
        "{r}"
    );

    // a result for other code (another closure hash), an unknown test and a bad status are
    // refused one by one, and say why
    let (s, v) = t
        .req_as(
            Some(&ci),
            "POST",
            "/api/test-results",
            Some(json!({"platform": "macOS", "results": [
                {"test": "test_valid_login_succeeds", "status": "pass", "closure_hash": "0000"},
                {"test": "no_such_test", "status": "pass"},
                {"test": "test_valid_login_succeeds", "status": "maybe"},
            ]})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["recorded"], json!([]));
    assert_eq!(v["refused"].as_array().unwrap().len(), 3, "{v}");
    assert!(v["refused"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("other code"));
    assert_eq!(release().await["complete"], false);

    // macos fails first: still not complete; then passes: complete
    let (s, _) = t
        .req_as(
            Some(&ci),
            "POST",
            "/api/test-results",
            Some(json!({"platform": "macos", "results": all_results(&t, "fail").await})),
        )
        .await;
    assert_eq!(s, 200);
    assert_eq!(release().await["complete"], false);
    // (the linux results are reported again, so linux is the latest pass there too)
    for (tok, platform) in [(&linux, "linux"), (&ci, "macos")] {
        let (s, v) = t
            .req_as(
                Some(tok),
                "POST",
                "/api/test-results",
                Some(json!({"platform": platform, "results": all_results(&t, "pass").await})),
            )
            .await;
        assert_eq!(s, 200, "{v}");
    }
    let r = release().await;
    assert_eq!(
        r["complete"], true,
        "a passing result from each target: {r}"
    );
    assert!(r["build_targets"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["ok"] == true));
    // every result ever recorded has a platform
    let without = t
        .store
        .aql(
            "FOR l IN @@test_logs FILTER l.kind != 'run' AND l.platform == null RETURN l._key",
            json!({}),
        )
        .await
        .unwrap();
    assert!(without.is_empty(), "every test result has a platform");

    // O-8: the project requires results from one named worker before promotion
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/required_worker"),
        Some(json!({"value": "internal/core-worker"})),
    )
    .await;
    let d = t
        .uok(
            "POST",
            "/api/deployments",
            Some(json!({"release": "0.1.0", "environment": "dev"})),
        )
        .await;
    assert_eq!(
        d["deployed"], true,
        "the lowest environment is not a promotion: {d}"
    );
    let (s, v) = t
        .ui(
            "POST",
            "/api/deployments",
            Some(json!({"release": "0.1.0", "environment": "test"})),
        )
        .await;
    assert_eq!(s, 409, "{v}");
    let msg = v["error"].as_str().unwrap();
    assert!(
        msg.contains("requires test results from the worker internal/core-worker")
            && msg.contains("9 test(s)"),
        "{msg}"
    );
    assert_eq!(release().await["state"], "open", "nothing was promoted");
    // the same policy naming the worker whose results exist lets the promotion through
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/required_worker"),
        Some(json!({"value": ci_id})),
    )
    .await;
    let d = t
        .uok(
            "POST",
            "/api/deployments",
            Some(json!({"release": "0.1.0", "environment": "test"})),
        )
        .await;
    assert_eq!(d["deployed"], true, "{d}");
    assert_eq!(release().await["state"], "frozen");
    t.stop().await;
}

#[tokio::test]
async fn the_installations_own_worker_token_opens_the_worker_routes_and_nothing_else() {
    let secret = "core-worker-test-token-0123456789abcdef";
    std::env::set_var("KODEHUB_WORKER_TOKEN", secret);
    let t = TestServer::start_with("s7builtin", |st, _| st.dispatch = false).await;
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let item = queue_test_run(&t).await;
    let (s, c) = t
        .req_as(
            Some(secret),
            "POST",
            "/api/worker/claim",
            Some(json!({"platform": "linux"})),
        )
        .await;
    assert_eq!(s, 200, "{c}");
    assert_eq!(c["work"]["work_item"], json!(item));
    assert_eq!(c["work"]["platform"], "linux");
    assert_eq!(
        t.store.work_item(&item).await.unwrap()["owner"],
        "worker:internal/core-worker"
    );
    // it reads and writes nothing else
    for (m, path) in [
        ("GET", "/api/symbols"),
        ("GET", "/api/me"),
        ("POST", "/api/work-items"),
        ("GET", "/api/hub/dump"),
    ] {
        let (s, v) = t.req_as(Some(secret), m, path, Some(json!({}))).await;
        assert_eq!(s, 403, "{m} {path}: {v}");
    }
    // a wrong token is no token
    let (s, _) = t
        .req_as(
            Some("core-worker-test-token-0123456789abcdeX"),
            "POST",
            "/api/worker/claim",
            Some(json!({})),
        )
        .await;
    assert_eq!(s, 401);
    // D-193: asking and finding nothing is not an audit entry, however often; one record says when
    let asked = || async {
        t.store
            .aql(
                "FOR a IN audit_log FILTER a.action == 'POST /api/worker/claim' RETURN a",
                json!({}),
            )
            .await
            .unwrap()
            .len()
    };
    let before = asked().await;
    let mut last = String::new();
    for _ in 0..3 {
        let (s, v) = t
            .req_as(Some(secret), "POST", "/api/worker/claim", Some(json!({})))
            .await;
        assert_eq!((s, &v["work"]), (200, &Value::Null), "{v}");
        let at = t.uok("GET", "/api/ops/status", None).await["worker_checked_at"]
            .as_str()
            .expect("the time of the last check")
            .to_string();
        assert!(at > last, "{at} after {last}");
        last = at;
    }
    assert_eq!(asked().await, before);
    let records = t
        .store
        .aql(
            "FOR m IN meta FILTER m._key == 'worker_check' RETURN m",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    // a check that finds work is an entry
    queue_test_run(&t).await;
    let (_, v) = t
        .req_as(Some(secret), "POST", "/api/worker/claim", Some(json!({})))
        .await;
    assert!(v["work"]["work_item"].is_string(), "{v}");
    assert_eq!(asked().await, before + 1);
    std::env::remove_var("KODEHUB_WORKER_TOKEN");
    t.stop().await;
}
