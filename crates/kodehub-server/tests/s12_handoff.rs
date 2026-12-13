//! Plan step S12 (the UAT), D-162 and D-163: what happens to a change handed in through the
//! CLI in a project whose review role and tests this installation does not run
//! (`hub_runs`: build spec A6).
//!
//! - The hub's own review agent is not started. A `review` work item is queued; a session
//!   other than the one that handed the change in claims it and answers through
//!   `POST /api/work-items/{key}/proposal/reviews`. That review counts for hard rule 6; an
//!   advisory one from anyone else does not.
//! - The formal results are the ones the project's own worker reports for the proposed
//!   versions (`POST /api/test-results` with `work_item`). With them the change is accepted
//!   into the release, all or nothing.
//! - A change sent back (a finding, a failed test) goes into the queue again for the
//!   project's own coding agent; its checkout holds the change as it was handed in.
//! - Handing in releases the locks taken for the work item.
//! - With blind review off, the reviewing state is skipped (spec §5.8).
//! - A new work item names the requirements of its target up to its context, not every
//!   requirement above it; a new file named like its neighbours gets its node's whole name.
//! - A full report from outside finishes the scheduled project run that waits for a worker.
mod common;

use std::time::Duration;

use common::*;
use serde_json::{json, Value};

/// A project this installation neither reviews, codes nor tests for.
async fn server(prefix: &str) -> TestServer {
    // the engine is there (it moves a proposal from state to state), its dispatcher is not:
    // nothing here is claimed by the hub's own agents, and no model is ever called
    let t = TestServer::start_with(prefix, |st, url| {
        st.dispatch = false;
        kodehub_server::install_agents(st, url, Default::default());
    })
    .await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    setting(
        &t,
        "hub_runs",
        json!({"testing": false, "build_release": false, "agent_roles": []}),
    )
    .await;
    t
}

async fn setting(t: &TestServer, key: &str, value: Value) {
    let pid = t.store.project_id().unwrap();
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/{key}"),
        Some(json!({"value": value})),
    )
    .await;
}

/// What the CLI does before it starts an agent. Returns (session credential, session id).
async fn wrap(t: &TestServer, name: &str) -> (String, String) {
    let (s, v) = t
        .req(
            "POST",
            "/api/agent-sessions",
            Some(json!({"pid": 4242, "host": "test", "command": "agent", "name": name})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    (
        v["token"].as_str().unwrap().to_string(),
        format!("agent_sessions/{}", v["session"].as_str().unwrap()),
    )
}

async fn call(t: &TestServer, token: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let body = if method == "GET" { None } else { Some(body) };
    t.req_as(Some(token), method, path, body).await
}

async fn ok(t: &TestServer, token: &str, method: &str, path: &str, body: Value) -> Value {
    let (s, v) = call(t, token, method, path, body).await;
    assert_eq!(s, 200, "{method} {path}: {v}");
    v
}

/// A worker identity of the project (an agent user marked as a worker) and its token.
async fn worker(t: &TestServer) -> (String, String) {
    let agent = t
        .uok(
            "POST",
            "/api/agent-users",
            Some(json!({"name": "project ci", "worker": true})),
        )
        .await;
    let tok = t
        .uok(
            "POST",
            "/api/tokens",
            Some(json!({"agent": agent["key"], "name": "ci", "permission": "write"})),
        )
        .await;
    (
        tok["token"].as_str().unwrap().to_string(),
        format!("remote_agents/{}", agent["key"].as_str().unwrap()),
    )
}

async fn wait_for<F, Fut>(what: &str, mut f: F) -> Value
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<Value>>,
{
    let until = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < until {
        if let Some(v) = f().await {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    panic!("timed out waiting for: {what}");
}

async fn proposal(t: &TestServer, item: &str) -> Value {
    t.ok("GET", &format!("/api/work-items/{item}/proposal"), None)
        .await
}

/// Wait until the proposal is in `state` (and, for `reviewing`, has its review item).
async fn proposal_in(t: &TestServer, item: &str, state: &str) -> Value {
    wait_for(&format!("the proposal of {item} to be {state}"), || async {
        let p = proposal(t, item).await;
        assert!(
            p["error"].is_null(),
            "the proposal stopped: {} {}",
            p["error"],
            p["activity"]
        );
        let settled = p["state"] == state
            && (state != "reviewing" || p["review_item"].is_string())
            && (state != "testing" || p["waiting_for"] == "test_results");
        settled.then_some(p)
    })
    .await
}

const NEW_TEST: &str =
    "tests/authentication/auth-service/password-hashing/check_password_accepts_the_right_one.rs";

/// Session `token` claims `item`, locks the component, edits `check_password` (adding
/// `marker`) and hands it in with a new unit test. Returns the checkout it worked from.
async fn hand_in(t: &TestServer, token: &str, item: &str, marker: &str) -> Value {
    ok(
        t,
        token,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": item}),
    )
    .await;
    ok(
        t,
        token,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["components/password-hashing"], "work_item": item}),
    )
    .await;
    let out = ok(t, token, "POST", "/api/workflow/checkout", json!({})).await;
    let code = out["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["node"] == json!(t.q("code/check_password")))
        .unwrap()
        .clone();
    let edited = json!({"node": code["node"], "path": code["path"],
        "content": code["content"].as_str().unwrap().replacen('{', &format!("{{\n    let {marker} = true;"), 1)});
    let mut files = vec![edited];
    if !out["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["path"] == NEW_TEST)
    {
        files.push(json!({"path": NEW_TEST,
            "content": "#[test]\nfn check_password_accepts_the_right_one() {\n    let h = hash_password(\"pw\");\n    assert!(check_password(\"pw\", &h));\n}\n",
            "component": "password-hashing", "tests_for": ["code/check_password"], "verifies": ["r2-hashed-storage"]}));
    }
    let v = ok(
        t,
        token,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": files}),
    )
    .await;
    assert_eq!(v["accepted"], true, "{v}");
    assert_eq!(v["state"], "reviewing", "{v}");
    out
}

async fn queue(t: &TestServer) -> String {
    let w = t
        .ok(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement",
                        "target": "components/password-hashing",
                        "acceptance_tests": ["tests/test_hashes_are_salted_argon2id"],
                        "priority": 50, "task": {"note": "s12"}})),
        )
        .await;
    w["_key"].as_str().unwrap().to_string()
}

/// Every affected test of the change, reported with `status`.
async fn results_for(t: &TestServer, item: &str, status: &str) -> Vec<Value> {
    let c = t
        .ok(
            "GET",
            &format!("/api/work-items/{item}/proposal/checks"),
            None,
        )
        .await;
    let affected = c["checks"]["affected_tests"].as_array().unwrap().clone();
    assert!(!affected.is_empty(), "{c}");
    affected
        .iter()
        .map(|k| json!({"test": format!("tests/{}", k.as_str().unwrap()), "status": status, "output": "cargo test"}))
        .collect()
}

async fn body_in_release(t: &TestServer, node: &str) -> String {
    let tree = t.store.tree(None).await.unwrap();
    let v = t
        .store
        .get_node(tree.version(&t.q(node)).unwrap())
        .await
        .unwrap();
    v["body"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_is_reviewed_by_the_projects_own_agent_tested_by_its_worker_and_accepted() {
    let t = server("s12accept").await;
    let item = queue(&t).await;
    let (a, a_session) = wrap(&t, "coder").await;
    let (b, b_session) = wrap(&t, "reviewer").await;
    let (ci, ci_id) = worker(&t).await;
    let root_before = t.ok("GET", "/api/releases", None).await[0]["root_hash"].clone();

    hand_in(&t, &a, &item, "_checked").await;

    // the hub's own review agent is not started: a review item is queued instead, and
    // nothing is recorded as a review that ran, let alone as one that failed
    let p = proposal_in(&t, &item, "reviewing").await;
    assert_eq!(p["reviews"], json!([]), "{p}");
    assert!(p["error"].is_null(), "{p}");
    assert_eq!(p["waiting_for"], "review");
    let said: Vec<&str> = p["activity"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["message"].as_str())
        .collect();
    assert!(
        !said
            .iter()
            .any(|m| m.contains("failed") || m.contains("Stopped")),
        "{said:?}"
    );
    assert!(
        said.iter().any(|m| m.contains("own review agent")),
        "{said:?}"
    );
    let review_key = p["review_item"].as_str().unwrap().to_string();
    let review = t.store.work_item(&review_key).await.unwrap();
    assert_eq!(
        (
            review["agent_type"].as_str(),
            review["kind"].as_str(),
            review["state"].as_str()
        ),
        (Some("review"), Some("review_change"), Some("queued"))
    );
    assert_eq!(review["task"]["proposal"], json!(item));
    assert_eq!(review["target"], json!(t.q("components/password-hashing")));
    assert!(review["task"]["instructions"]
        .as_str()
        .unwrap()
        .contains("submit_review"));
    // asked again, the same item is given back (one review per state of the change)
    t.ok(
        "POST",
        &format!("/api/work-items/{item}/proposal/run"),
        None,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(proposal(&t, &item).await["review_item"], json!(review_key));

    // handing in released the locks taken for the work item
    assert_eq!(
        t.ok("GET", "/api/workflow/locks", None).await["locks"],
        json!([]),
        "the session edits these nodes no more"
    );

    // blind: the session that handed the change in is not offered its review, and cannot
    // take it by name
    let next = ok(&t, &a, "GET", "/api/workflow/next", json!({})).await;
    assert!(next["work_item"].is_null(), "{next}");
    let (s, v) = call(
        &t,
        &a,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": review_key}),
    )
    .await;
    assert_eq!(s, 409, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("another session"),
        "{v}"
    );

    // only the session that holds the review item answers it: not a remote agent's token,
    // not the author's session, not another session before it has claimed the item
    let pass = json!({"findings": [], "summary": "looks fine to me"});
    let path = format!("/api/work-items/{item}/proposal/reviews");
    let (s, v) = t.req("POST", &path, Some(pass.clone())).await;
    assert_eq!(s, 403, "{v}");
    for session in [&a, &b] {
        let (s, v) = call(&t, session, "POST", &path, pass.clone()).await;
        assert_eq!(s, 409, "{v}");
        assert!(
            v["error"]
                .as_str()
                .unwrap()
                .contains("claim the review work item"),
            "{v}"
        );
    }
    let p = proposal(&t, &item).await;
    assert_eq!(
        (&p["state"], &p["reviews"]),
        (&json!("reviewing"), &json!([]))
    );
    let c = t
        .ok(
            "GET",
            &format!("/api/work-items/{item}/proposal/checks"),
            None,
        )
        .await;
    assert_eq!(c["checks"]["review_ok"], false, "{c}");

    // the other session is offered the review, takes it, reads the change and answers
    let next = ok(&t, &b, "GET", "/api/workflow/next", json!({})).await;
    assert_eq!(next["work_item"]["_key"], json!(review_key), "{next}");
    ok(
        &t,
        &b,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": review_key}),
    )
    .await;
    let seen = ok(
        &t,
        &b,
        "GET",
        &format!("/api/work-items/{item}/proposal"),
        json!({}),
    )
    .await;
    assert_eq!(seen["proposals"].as_object().unwrap().len(), 2);
    let r = ok(
        &t,
        &b,
        "POST",
        &format!("/api/work-items/{item}/proposal/reviews"),
        json!({"summary": "does what was asked", "findings": [
            {"severity": "minor", "location": "check_password", "finding": "the binding is unused"}]}),
    )
    .await;
    assert_eq!(r["source"], "project_reviewer", "{r}");
    assert_eq!(r["by"], json!(b_session));
    assert_eq!(r["passes"], true);
    let done = t.store.work_item(&review_key).await.unwrap();
    assert_eq!(done["state"], "done", "{done}");

    // the review passed: the change waits for the project's worker, and says which tests
    let p = proposal_in(&t, &item, "testing").await;
    let missing = p["missing_tests"].as_array().unwrap();
    assert!(
        missing.contains(&json!("check_password_accepts_the_right_one")),
        "{p}"
    );
    assert_eq!(
        t.store.work_item(&item).await.unwrap()["state"],
        "in_review"
    );
    assert_eq!(
        t.ok("GET", "/api/releases", None).await[0]["root_hash"],
        root_before,
        "nothing is in the release yet"
    );

    // only a worker reports formal results; the new test is not in the open release, so a
    // report without the work item cannot be about this change
    let results = results_for(&t, &item, "pass").await;
    let body = json!({"platform": "macos", "work_item": item, "results": results});
    let (s, _) = t.req("POST", "/api/test-results", Some(body.clone())).await;
    assert_eq!(s, 403, "an agent's token is not a worker's");
    let v = ok(
        &t,
        &ci,
        "POST",
        "/api/test-results",
        json!({"platform": "macos", "results": [
        {"test": "check_password_accepts_the_right_one", "status": "pass"}]}),
    )
    .await;
    assert_eq!(v["recorded"], json!([]), "{v}");
    assert!(v["refused"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("no such test in the open release"));
    // a result that names another closure hash is for other code
    let v = ok(&t, &ci, "POST", "/api/test-results", json!({"platform": "macos", "work_item": item,
        "results": [{"test": "check_password_accepts_the_right_one", "status": "pass", "closure_hash": "0000"}]}))
    .await;
    assert_eq!(v["recorded"], json!([]), "{v}");
    assert!(v["refused"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("with this change applied"));
    assert_eq!(proposal(&t, &item).await["state"], "testing");

    // the worker reports every affected test for the proposed versions: accepted
    let v = ok(&t, &ci, "POST", "/api/test-results", body).await;
    assert_eq!(v["refused"], json!([]), "{v}");
    assert_eq!(v["recorded"].as_array().unwrap().len(), results.len());
    assert_eq!(v["work_item"], json!(item));
    let p = wait_for("the change to be accepted", || async {
        let p = proposal(&t, &item).await;
        assert!(p["error"].is_null(), "{p}");
        (p["state"] == "accepted").then_some(p)
    })
    .await;
    let (g, _) = (t.store.load_code_graph().await.unwrap(), ());
    let logs = t
        .store
        .aql(
            "FOR l IN @@test_logs FILTER l.work_item == @w RETURN l",
            json!({"w": item}),
        )
        .await
        .unwrap();
    assert_eq!(logs.len(), results.len());
    for l in &logs {
        assert_eq!(
            (&l["formal"], &l["external"], &l["platform"], &l["worker"]),
            (&json!(true), &json!(true), &json!("macos"), &json!(ci_id))
        );
        // what was tested is exactly what was accepted: the closure hash of the result is
        // the test's closure hash in the release now
        let key = kodehub_store::key_of(l["test"].as_str().unwrap());
        assert_eq!(l["closure_hash"], json!(g.closure_hash(key).unwrap()));
    }
    assert!(body_in_release(&t, "code/check_password")
        .await
        .starts_with("let _checked = true;"));
    assert!(g
        .symbols
        .values()
        .any(|s| s.display_name == "check_password_accepts_the_right_one"));
    assert_ne!(
        t.ok("GET", "/api/releases", None).await[0]["root_hash"],
        root_before,
        "the release moved"
    );
    let last = p["reviews"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["source"], "project_reviewer");
    let w = wait_for("the work item to be done", || async {
        let w = t.store.work_item(&item).await.unwrap();
        (w["state"] == "done").then_some(w)
    })
    .await;
    assert_eq!(w["submitted_by"], json!(a_session));
    // the worker's results are the tests of the versions that landed: no run "on landing"
    // is asked for where this installation would not run it (D-163)
    let project = t.store.project_id().unwrap();
    let landed = t
        .store
        .db
        .aql_raw(
            "FOR x IN schedule_triggers FILTER x.project == @p AND x.kind == 'version_landed' RETURN x",
            json!({"p": project}),
        )
        .await
        .unwrap();
    assert_eq!(landed, Vec::<Value>::new());
    t.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_sent_back_returns_to_the_projects_coding_agent_with_the_change_checked_out() {
    let t = server("s12rework").await;
    let item = queue(&t).await;
    let (a, _) = wrap(&t, "coder").await;
    let (b, _) = wrap(&t, "reviewer").await;
    let (ci, _) = worker(&t).await;
    hand_in(&t, &a, &item, "_first").await;
    let first = proposal_in(&t, &item, "reviewing").await["review_item"]
        .as_str()
        .unwrap()
        .to_string();
    ok(
        &t,
        &b,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": first}),
    )
    .await;
    let r = ok(
        &t,
        &b,
        "POST",
        &format!("/api/work-items/{item}/proposal/reviews"),
        json!({"summary": "not yet", "findings": [
            {"severity": "blocking", "location": "check_password", "finding": "name the binding for what it holds"}]}),
    )
    .await;
    assert_eq!(r["passes"], false, "{r}");

    // the hub's coding agent does not rewrite the change: the item is in the queue again
    // for the project's own, with the finding
    let w = wait_for("the work item to come back", || async {
        let w = t.store.work_item(&item).await.unwrap();
        (w["state"] == "queued").then_some(w)
    })
    .await;
    assert_eq!(
        w["task"]["rework"]["findings"][0]["finding"],
        "name the binding for what it holds"
    );
    assert_eq!(w["task"]["note"], "s12", "the original task is kept");
    assert_eq!(
        w["history"].as_array().unwrap().last().unwrap()["outcome"],
        "rework_requested"
    );
    let p = proposal(&t, &item).await;
    assert_eq!(
        (&p["state"], &p["rounds"], &p["waiting_for"]),
        (&json!("building"), &json!(1), &json!("rework"))
    );
    assert!(p["error"].is_null(), "{p}");

    // a third session takes it up: its checkout is the change as handed in, new test included
    let (c, _) = wrap(&t, "coder two").await;
    let next = ok(&t, &c, "GET", "/api/workflow/next", json!({})).await;
    assert_eq!(next["work_item"]["_key"], json!(item), "{next}");
    let out = hand_in(&t, &c, &item, "_second").await;
    let files = out["files"].as_array().unwrap();
    let code = files
        .iter()
        .find(|f| f["node"] == json!(t.q("code/check_password")))
        .unwrap();
    assert!(
        code["content"]
            .as_str()
            .unwrap()
            .contains("let _first = true;"),
        "{code}"
    );
    assert_eq!(code["proposed"], true);
    let test = files.iter().find(|f| f["path"] == NEW_TEST).unwrap();
    assert_eq!(
        (&test["new"], &test["proposed"]),
        (&json!(true), &json!(true))
    );
    assert!(test["content"]
        .as_str()
        .unwrap()
        .contains("fn check_password_accepts_the_right_one()"));

    // handed in again: a new review item for the change as it is now; the first is done
    let p = proposal_in(&t, &item, "reviewing").await;
    let second = p["review_item"].as_str().unwrap().to_string();
    assert_ne!(second, first);
    assert!(p["rework"].is_null(), "{p}");
    assert_eq!(p["proposals"].as_object().unwrap().len(), 2, "{p}");
    let code_p = p["proposals"]
        .as_object()
        .unwrap()
        .values()
        .find(|x| x["kind"] != "test")
        .unwrap();
    let body = code_p["body"].as_str().unwrap();
    assert!(
        body.contains("let _second = true;") && body.contains("let _first = true;"),
        "the rework is on top of the change as handed in: {body}"
    );
    // the session that reworked it does not review it either
    let (s, _) = call(
        &t,
        &c,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": second}),
    )
    .await;
    assert_eq!(s, 409);
    ok(
        &t,
        &b,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": second}),
    )
    .await;
    let r = ok(
        &t,
        &b,
        "POST",
        &format!("/api/work-items/{item}/proposal/reviews"),
        json!({"summary": "resolved", "findings": []}),
    )
    .await;
    assert_eq!(r["passes"], true, "{r}");
    proposal_in(&t, &item, "testing").await;

    // a failing result from the worker sends it back the same way...
    let failing = results_for(&t, &item, "fail").await;
    ok(
        &t,
        &ci,
        "POST",
        "/api/test-results",
        json!({"platform": "linux", "work_item": item, "results": failing}),
    )
    .await;
    let w = wait_for("the work item to come back after the tests", || async {
        let w = t.store.work_item(&item).await.unwrap();
        (w["state"] == "queued").then_some(w)
    })
    .await;
    assert!(
        w["task"]["rework"]["failures"]
            .as_str()
            .unwrap()
            .contains("check_password_accepts_the_right_one"),
        "{w}"
    );
    assert_eq!(proposal(&t, &item).await["state"], "building");
    assert!(
        !body_in_release(&t, "code/check_password")
            .await
            .contains("_first"),
        "nothing reached the release"
    );
    t.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_blind_review_off_the_reviewing_state_is_skipped() {
    let t = server("s12noreview").await;
    setting(&t, "blind_review", json!(false)).await;
    let item = queue(&t).await;
    let (a, _) = wrap(&t, "coder").await;
    let (ci, _) = worker(&t).await;
    hand_in(&t, &a, &item, "_checked").await;
    let p = proposal_in(&t, &item, "testing").await;
    assert!(p["review_item"].is_null(), "no review is queued: {p}");
    assert_eq!(p["reviews"], json!([]));
    let results = results_for(&t, &item, "pass").await;
    ok(
        &t,
        &ci,
        "POST",
        "/api/test-results",
        json!({"platform": "linux", "work_item": item, "results": results}),
    )
    .await;
    wait_for("the change to be accepted", || async {
        let p = proposal(&t, &item).await;
        assert!(p["error"].is_null(), "{p}");
        (p["state"] == "accepted").then_some(p)
    })
    .await;
    t.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_item_names_the_requirements_up_to_its_context_and_a_new_file_its_whole_name() {
    let t = server("s12names").await;
    // a requirement of the whole project, as a hard rule or a decision is
    let project = t.store.project_id().unwrap();
    t.ok(
        "POST",
        "/api/requirements",
        Some(
            json!({"_key": "hr-everywhere", "title": "A rule of the whole project",
            "statement": "Every change keeps to it.", "kind": "technical",
            "applies_to": [format!("projects/{project}")]}),
        ),
    )
    .await;
    // `check_password` has no test and no requirement of its own. Its component has one
    // requirement (r2) and its context two (r1, r2): the item names those, and not what
    // applies to the whole project.
    let w = t
        .ok(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement", "target": "code/check_password"})),
        )
        .await;
    assert_eq!(
        w["acceptance_tests"],
        json!([
            t.q("requirements/r1-generic-failure"),
            t.q("requirements/r2-hashed-storage")
        ]),
        "{w}"
    );
    // a node with tests and requirements of its own names exactly those
    let w2 = t
        .ok(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement", "target": "code/hash_password"})),
        )
        .await;
    assert_eq!(
        w2["acceptance_tests"],
        json!([
            t.q("requirements/r1-generic-failure"),
            t.q("requirements/r2-hashed-storage"),
            t.q("tests/test_hashes_are_salted_argon2id")
        ]),
        "{w2}"
    );
    // a target with nothing nearer (the project itself) takes the project's requirements
    let w3 = t
        .ok(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement", "target": format!("projects/{project}")})),
        )
        .await;
    assert_eq!(
        w3["acceptance_tests"],
        json!([t.q("requirements/hr-everywhere")]),
        "{w3}"
    );
    // what applies further up still applies: it is inherited, as before
    let inherited = t
        .ok(
            "GET",
            &format!("/api/cascade?node={}", t.q("code/check_password")),
            None,
        )
        .await;
    let keys: Vec<&str> = inherited["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["key"].as_str())
        .collect();
    assert!(
        keys.iter().any(|k| k.ends_with("r1-generic-failure")),
        "{inherited}"
    );

    // a new file named like its neighbours (`<package>__<module>__<item>.rs`) gets its
    // node's whole name, the name an import of the repository gives the item
    let item = w["_key"].as_str().unwrap().to_string();
    let (a, _) = wrap(&t, "coder").await;
    ok(
        &t,
        &a,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": item}),
    )
    .await;
    ok(
        &t,
        &a,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["components/password-hashing"], "work_item": item}),
    )
    .await;
    let out = ok(&t, &a, "POST", "/api/workflow/checkout", json!({})).await;
    let code = out["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["node"] == json!(t.q("code/check_password")))
        .unwrap()
        .clone();
    let v = ok(&t, &a, "POST", "/api/workflow/submit", json!({"work_item": item, "files": [
        {"node": code["node"], "path": code["path"],
         "content": code["content"].as_str().unwrap().replacen('{', "{\n    let _named = true;", 1)},
        {"path": "tests/authentication/auth-service/password-hashing/auth__hashing__tests__accepts_the_right_one.rs",
         "content": "#[test]\nfn accepts_the_right_one() {\n    assert!(check_password(\"pw\", &hash_password(\"pw\")));\n}\n",
         "component": "password-hashing", "tests_for": ["code/check_password"], "verifies": ["r2-hashed-storage"]},
    ]}))
    .await;
    assert_eq!(v["accepted"], true, "{v}");
    let p = proposal(&t, &item).await;
    let test = p["proposals"]
        .as_object()
        .unwrap()
        .values()
        .find(|x| x["kind"] == "test")
        .unwrap();
    assert_eq!(
        test["display_name"],
        "auth::hashing::tests::accepts_the_right_one"
    );
    t.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_full_report_from_outside_finishes_the_project_run_that_waits_for_a_worker() {
    let t = server("s12runs").await;
    let pid = t.store.project_id().unwrap();
    let (ci, ci_id) = worker(&t).await;
    let run = t
        .store
        .enqueue(&kodehub_store::queue::NewWorkItem {
            project: pid.clone(),
            agent_type: "test_run".into(),
            kind: "scheduled_project".into(),
            target: Some("project".into()),
            ..Default::default()
        })
        .await
        .unwrap()["_key"]
        .as_str()
        .unwrap()
        .to_string();
    let g = t.store.load_code_graph().await.unwrap();
    let all: Vec<Value> = g
        .symbols
        .values()
        .filter(|s| s.kind == kodehub_core::model::Kind::Test)
        .map(|s| json!({"test": s.display_name, "status": "pass"}))
        .collect();
    // half a report finishes nothing
    let v = ok(
        &t,
        &ci,
        "POST",
        "/api/test-results",
        json!({"platform": "macos", "results": all[..all.len() / 2]}),
    )
    .await;
    assert_eq!(v["finished_runs"], json!([]), "{v}");
    assert_eq!(t.store.work_item(&run).await.unwrap()["state"], "queued");
    // the rest does: the run is done, by the worker that reported, with the tally
    let v = ok(
        &t,
        &ci,
        "POST",
        "/api/test-results",
        json!({"platform": "macos", "results": all[all.len() / 2..]}),
    )
    .await;
    assert_eq!(v["finished_runs"], json!([run]), "{v}");
    let w = t.store.work_item(&run).await.unwrap();
    assert_eq!(w["state"], "done", "{w}");
    assert_eq!(
        (
            &w["result"]["external"],
            &w["result"]["worker"],
            &w["result"]["tests"],
            &w["result"]["passed"]
        ),
        (
            &json!(true),
            &json!(ci_id),
            &json!(all.len()),
            &json!(all.len())
        )
    );

    // where the installation tests the project itself, a report from outside is one more
    // result and the run stays the hub's own
    setting(
        &t,
        "hub_runs",
        json!({"testing": true, "build_release": true, "agent_roles": null}),
    )
    .await;
    let own = t
        .store
        .enqueue(&kodehub_store::queue::NewWorkItem {
            project: pid,
            agent_type: "test_run".into(),
            kind: "scheduled_project".into(),
            target: Some("project".into()),
            ..Default::default()
        })
        .await
        .unwrap()["_key"]
        .as_str()
        .unwrap()
        .to_string();
    let v = ok(
        &t,
        &ci,
        "POST",
        "/api/test-results",
        json!({"platform": "macos", "results": all}),
    )
    .await;
    assert_eq!(v["finished_runs"], json!([]), "{v}");
    assert_eq!(t.store.work_item(&own).await.unwrap()["state"], "queued");
    t.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_review_agent_that_could_not_be_started_is_not_a_review_that_failed() {
    // this installation reviews for the project itself, and has no model credential
    let t = TestServer::start_with("s12blocked", |st, url| {
        st.dispatch = false;
        kodehub_server::install_agents(st, url, Default::default());
    })
    .await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    std::env::remove_var("KODEHUB_ANTHROPIC_API_KEY");
    setting(&t, "agent_backend", json!("api")).await;
    let item = queue(&t).await;
    let (a, _) = wrap(&t, "coder").await;
    hand_in(&t, &a, &item, "_checked").await;
    let p = wait_for("the hub's review to stop", || async {
        let p = proposal(&t, &item).await;
        p["error"].is_string().then_some(p)
    })
    .await;
    assert!(p["error"].as_str().unwrap().starts_with("blocked: "), "{p}");
    assert_eq!(p["state"], "reviewing");
    assert_eq!(p["reviews"], json!([]), "no review ran");
    assert!(
        p["review_item"].is_null(),
        "the hub reviews this project itself"
    );
    let said: Vec<&str> = p["activity"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["message"].as_str())
        .collect();
    assert!(
        said.contains(&"blind review round 1: not run (the agent could not be started)"),
        "{said:?}"
    );
    assert!(!said.iter().any(|m| m.contains("failed")), "{said:?}");
    t.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_level_of_the_test_cadence_can_be_turned_off_but_never_the_project_run() {
    let t = server("s12cadence").await;
    let pid = t.store.project_id().unwrap();
    let (ci, _) = worker(&t).await;
    // the project's tests pass (reported from outside), so its nodes are ready for test
    let g = t.store.load_code_graph().await.unwrap();
    let all: Vec<Value> = g
        .symbols
        .values()
        .filter(|s| s.kind == kodehub_core::model::Kind::Test)
        .map(|s| json!({"test": s.display_name, "status": "pass"}))
        .collect();
    ok(
        &t,
        &ci,
        "POST",
        "/api/test-results",
        json!({"platform": "linux", "results": all}),
    )
    .await;
    let enabled = |scheds: &Value, level: &str| {
        scheds
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["level"] == level && s["enabled"] == true)
            .count()
    };
    t.uok("POST", "/api/schedules/replan", None).await;
    let before = t.ok("GET", "/api/schedules", None).await;
    assert!(enabled(&before, "component") > 0, "{before}");
    assert_eq!(enabled(&before, "project"), 1);

    // the project run cannot be turned off; the levels between code and the project can
    let path = format!("/api/scopes/project:{pid}/settings/test_cadence");
    let (s, v) = t
        .ui(
            "PUT",
            &path,
            Some(json!({"value": {"project_hours": "off"}})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    t.uok(
        "PUT",
        &path,
        Some(
            json!({"value": {"code": "on_landing", "component_hours": "off",
                              "container_hours": "off", "context_hours": 12, "project_hours": 24}}),
        ),
    )
    .await;
    t.uok("POST", "/api/schedules/replan", None).await;
    let after = t.ok("GET", "/api/schedules", None).await;
    assert_eq!(enabled(&after, "component"), 0, "{after}");
    assert_eq!(enabled(&after, "container"), 0, "{after}");
    assert_eq!(enabled(&after, "context"), enabled(&before, "context"));
    assert_eq!(enabled(&after, "backup"), enabled(&before, "backup"));
    assert_eq!(
        enabled(&after, "project"),
        1,
        "the daily run is always kept"
    );
    let off = after
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["level"] == "component")
        .unwrap();
    assert_eq!(
        off["disabled_reason"],
        "this level is off in the test cadence"
    );
    // back on: the schedules run again
    t.uok(
        "PUT",
        &path,
        Some(
            json!({"value": {"code": "on_landing", "component_hours": 2, "container_hours": 4,
                              "context_hours": 12, "project_hours": 24}}),
        ),
    )
    .await;
    t.uok("POST", "/api/schedules/replan", None).await;
    let again = t.ok("GET", "/api/schedules", None).await;
    assert_eq!(enabled(&again, "component"), enabled(&before, "component"));
    t.stop().await;
}
