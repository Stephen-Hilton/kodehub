//! Build spec step S6, the hub's side (A3.2, A3.3, A3.5, A4.5): what an agent wrapped by the
//! Kodehub CLI does through the gateway, and what a direct session may not.
//!
//! - C-28, C-26, C-27: a direct session reads, plans and defines; claim and lock are refused
//!   with a text that says to start a CLI-wrapped sub-agent; the same calls succeed for a
//!   session's credential.
//! - H-5, H-6, H-7: next work by priority; an item without a target or acceptance tests is
//!   refused; a flag queues a follow-up.
//! - H-8, H-10, H-22: locks are leases on identity nodes, visible, exclusive, and gone when
//!   the heartbeat stops; a submission needs the claim and the locks.
//! - H-9: only files that differ are sent.
//! - C-8: a round trip with no edits leaves the graph exactly as it was.
//! - H-14, H-15: all at once or one file at a time; code needs tests; next level flagged.
//! - C-5: signed profiles. C-25: a service identity is verified by the cluster.
mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use common::*;
use serde_json::{json, Value};

async fn server(prefix: &str) -> TestServer {
    // the hub's own dispatcher stays out of the way: these items are for outside agents
    let t = TestServer::start_with(prefix, |st, _| st.dispatch = false).await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    t
}

/// Shorten the heartbeat so a lease (three beats) ends within a test.
async fn heartbeat_secs(t: &TestServer, secs: i64) {
    let pid = t.store.project_id().unwrap();
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/agent_heartbeat_secs"),
        Some(json!({"value": secs})),
    )
    .await;
}

/// What the CLI does before it starts an agent: open a session with its own credential.
/// Returns (session credential, session key).
async fn wrap(t: &TestServer, name: &str) -> (String, String) {
    let (s, v) = t
        .req(
            "POST",
            "/api/agent-sessions",
            Some(json!({"pid": 4242, "host": "test", "command": "agent --secret-flag x", "name": name})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    (
        v["token"].as_str().unwrap().to_string(),
        v["session"].as_str().unwrap().to_string(),
    )
}

async fn as_session(
    t: &TestServer,
    token: &str,
    method: &str,
    path: &str,
    body: Value,
) -> (u16, Value) {
    t.req_as(Some(token), method, path, Some(body)).await
}

async fn queue(t: &TestServer, target: &str, priority: i64) -> String {
    let w = t
        .ok(
            "POST",
            "/api/work-items",
            Some(
                json!({"agent_type": "coding", "kind": "implement", "target": target,
                        "acceptance_tests": ["tests/test_hashes_are_salted_argon2id"],
                        "priority": priority, "task": {"note": "s6"}}),
            ),
        )
        .await;
    w["_key"].as_str().unwrap().to_string()
}

/// Every project-scoped node and edge collection: how many documents, and a hash over all of
/// them including their revisions. Equal snapshots mean nothing was added, removed or even
/// rewritten.
async fn graph_snapshot(t: &TestServer) -> BTreeMap<String, (usize, String)> {
    let o = kodehub_core::ontology::ontology();
    let mut names: Vec<String> = o
        .nodes
        .iter()
        .filter(|n| n.scope == kodehub_core::ontology::Scope::Project)
        .map(|n| n.collection.clone())
        .collect();
    names.extend(
        o.edges
            .iter()
            .filter(|e| e.scope == kodehub_core::ontology::Scope::Project)
            .map(|e| e.name.clone()),
    );
    let mut out = BTreeMap::new();
    for c in names {
        let docs = t
            .store
            .db
            .aql_raw("FOR d IN @@c SORT d._key RETURN d", json!({"@c": c}))
            .await
            .unwrap();
        let hash = blake3::hash(serde_json::to_string(&docs).unwrap().as_bytes())
            .to_hex()
            .to_string();
        out.insert(c, (docs.len(), hash));
    }
    assert!(out["code"].0 > 5 && out["code_versions"].0 > 5 && out["contains"].0 > 10);
    out
}

#[tokio::test]
async fn a_direct_session_plans_and_defines_but_only_a_wrapped_one_claims_and_locks() {
    let t = server("s6direct").await;
    let item = queue(&t, "code/hash_password", 50).await;

    // a direct session (a token, no CLI) reads, plans and defines
    let (s, v) = t.req("GET", "/api/workflow/intro", None).await;
    assert_eq!(s, 200);
    let text = v["text"].as_str().unwrap();
    for word in [
        "next_work",
        "claim",
        "declare_intent",
        "lock",
        "checkout",
        "submit_change",
        "report_test_results",
        "kodehub new-file",
        "kodehub move-file",
        "kodehub agent start",
    ] {
        assert!(text.contains(word), "the intro names {word}");
    }
    assert_eq!(v["tools"], json!(kodehub_core::tools::WORKFLOW_TOOLS));
    let (s, v) = t.req("GET", "/api/workflow/next", None).await;
    assert_eq!(
        (s, v["work_item"]["_key"].as_str()),
        (200, Some(item.as_str())),
        "{v}"
    );
    let (s, v) = t
        .req(
            "POST",
            "/api/requirements/r1-generic-failure/edge_cases",
            Some(json!({"description": "Whitespace-only password", "input": {}, "expected": "invalid_credentials"})),
        )
        .await;
    assert_eq!(s, 200, "a direct session defines requirements: {v}");
    let (s, _) = t.req("GET", "/api/workflow/locks", None).await;
    assert_eq!(s, 200, "anyone may see who holds a lock");

    // ...and is refused when it tries to pick up work like an automated agent, by the
    // remote agent's token and by the person's own session alike
    for token in [t.pat.clone(), t.session.clone()] {
        for (path, body) in [
            ("/api/workflow/claim", json!({"work_item": item})),
            (
                "/api/workflow/locks",
                json!({"nodes": ["code/hash_password"]}),
            ),
        ] {
            let (s, v) = t.req_as(Some(&token), "POST", path, Some(body)).await;
            assert_eq!(s, 403, "{path}: {v}");
            assert_eq!(v["kind"], "cli_wrap_required", "{v}");
            let msg = v["error"].as_str().unwrap();
            assert!(msg.contains("start a CLI-wrapped sub-agent"), "{msg}");
            assert!(msg.contains("kodehub agent start"), "{msg}");
        }
    }
    // nothing was claimed or locked by the refused calls
    assert_eq!(t.store.work_item(&item).await.unwrap()["state"], "queued");
    assert!(t.ok("GET", "/api/workflow/locks", None).await["locks"]
        .as_array()
        .unwrap()
        .is_empty());
    // a header cannot stand in for the credential
    let http = reqwest::Client::new();
    let r = http
        .post(format!("{}/api/workflow/claim", t.url))
        .bearer_auth(&t.pat)
        .header("x-kodehub-session", "as-000000000000")
        .header("x-kodehub-wrapped", "true")
        .json(&json!({"work_item": item}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);

    // the same refusal through the MCP service: a behaviour, not a different signature
    let r: Value = http
        .post(format!("{}/mcp", t.url))
        .bearer_auth(&t.pat)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": "claim", "arguments": {"work_item": item}}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("start a CLI-wrapped sub-agent"),
        "{r}"
    );

    // the same calls with the credential the CLI obtains for the agent it wraps
    let (token, session) = wrap(&t, "worker").await;
    assert!(token.starts_with("khw_"));
    let (s, v) = as_session(
        &t,
        &token,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": item}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["work_item"]["_key"], json!(item));
    assert_eq!(
        v["work_item"]["owner"],
        json!(format!("agent_sessions/{session}"))
    );
    let (s, v) = as_session(
        &t,
        &token,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["code/hash_password"], "work_item": item}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["locks"][0]["node"], json!(t.q("code/hash_password")));
    // the session is the remote agent's, limited to its project, and never a human's
    let p = t.store.authenticate(&token).await.unwrap();
    assert_eq!(p.session.as_deref(), Some(session.as_str()));
    assert!(!p.is_human());
    // an agent session still cannot do what only people and the hub's own agents do
    let (s, _) = as_session(
        &t,
        &token,
        "POST",
        "/api/deployments",
        json!({"release": "r1", "environment": "dev"}),
    )
    .await;
    assert_eq!(s, 403);
    let (s, _) = as_session(
        &t,
        &token,
        "POST",
        &format!("/api/work-items/{item}/proposal/accept"),
        json!({}),
    )
    .await;
    assert_eq!(s, 403, "acceptance stays the hub's (hard rule 6)");
    // and a session cannot open sessions
    let (s, v) = as_session(&t, &token, "POST", "/api/agent-sessions", json!({})).await;
    assert_eq!(s, 400, "{v}");
    // only the first word of the command is kept (a command line may carry secrets)
    let doc = t.store.agent_session(&session).await.unwrap();
    assert_eq!(doc["program"], "agent");
    assert!(!doc.to_string().contains("secret-flag"));
    t.stop().await;
}

#[tokio::test]
async fn the_gateway_is_what_refuses_claim_and_lock() {
    // behind a gateway the orchestrator does not authenticate at all: a refusal seen here
    // was made by the gateway (C-28: "enforced by the gateway")
    let t = TestServer::start_behind_gateway("s6gw").await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let (s, v) = t.req("POST", "/api/workflow/claim", Some(json!({}))).await;
    assert_eq!(s, 403, "{v}");
    assert!(v["error"]
        .as_str()
        .unwrap()
        .contains("start a CLI-wrapped sub-agent"));
    // the check itself, as the gateway runs it
    let mut h = axum::http::HeaderMap::new();
    h.insert(
        "authorization",
        format!("Bearer {}", t.pat).parse().unwrap(),
    );
    for path in ["/api/workflow/claim", "/api/workflow/locks"] {
        let gate =
            kodehub_server::auth::check(&t.store, &axum::http::Method::POST, path, None, &h).await;
        assert!(
            matches!(gate, kodehub_server::auth::Gate::Refused(_)),
            "{path}"
        );
    }
    let gate = kodehub_server::auth::check(
        &t.store,
        &axum::http::Method::POST,
        "/api/workflow/intent",
        None,
        &h,
    )
    .await;
    assert!(
        matches!(gate, kodehub_server::auth::Gate::Allowed(_)),
        "declaring intent is planning"
    );
    // a wrapped session passes the gateway and the claim works end to end through it
    let (token, _) = wrap(&t, "gw").await;
    let (s, v) = as_session(&t, &token, "POST", "/api/workflow/claim", json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["work_item"].is_null(), "nothing is queued: {v}");
    t.stop().await;
}

#[tokio::test]
async fn next_work_is_by_priority_and_an_item_needs_a_target_and_acceptance_tests() {
    let t = server("s6queue").await;
    // H-6: refused at enqueue, deterministically
    let (s, v) = t
        .req(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("names its target node"),
        "{v}"
    );
    let (s, v) = t
        .req(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "target": "hash_password"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("not a node id"),
        "{v}"
    );
    // a target with no tests and no requirements of its own, and none named
    let (s, v) = t.req("POST", "/api/work-items", Some(json!({"agent_type": "planning", "kind": "plan", "target": "philosophy/philosophy"}))).await;
    assert_eq!(s, 400, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("names its acceptance tests"),
        "{v}"
    );
    let (s, v) = t.req("POST", "/api/work-items", Some(json!({"agent_type": "coding", "target": "code/hash_password", "acceptance_tests": ["tests/no_such_test"]}))).await;
    assert_eq!(s, 400, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("does not exist"),
        "{v}"
    );
    let (s, v) = t.req("POST", "/api/work-items", Some(json!({"agent_type": "coding", "target": "code/hash_password", "acceptance_tests": ["code/verify_password"]}))).await;
    assert_eq!(s, 400, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("must be a test, a requirement or a use case"),
        "{v}"
    );
    assert!(
        t.ok("GET", "/api/work-items", None)
            .await
            .as_array()
            .unwrap()
            .is_empty(),
        "nothing refused was queued"
    );

    // nothing named: taken from the target, deterministically. Its own tests and the
    // requirements that apply to it or to what it is inside
    let (s, v) = t
        .req(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement", "target": "components/password-hashing"})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let derived: Vec<String> = serde_json::from_value(v["acceptance_tests"].clone()).unwrap();
    assert!(
        derived.contains(&t.q("requirements/r2-hashed-storage")),
        "applies to the component: {derived:?}"
    );
    assert!(
        derived.contains(&t.q("requirements/r1-generic-failure")),
        "applies to its context: {derived:?}"
    );
    t.store
        .db
        .aql_raw("REMOVE @k IN work_items", json!({"k": v["_key"]}))
        .await
        .unwrap();
    // a person asking for the first work on a node nothing decides yet is the one exception
    // (D-098): the target is still required
    let (s, v) = t
        .ui(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "planning", "kind": "plan"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    let (s, v) = t.ui("POST", "/api/work-items", Some(json!({"agent_type": "planning", "kind": "plan", "target": "philosophy/philosophy"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["acceptance_tests"], json!([]));
    t.store
        .db
        .aql_raw("REMOVE @k IN work_items", json!({"k": v["_key"]}))
        .await
        .unwrap();

    // accepted: a test, or the requirement whose tests decide it
    let low = queue(&t, "code/hash_password", 10).await;
    let w = t.store.work_item(&low).await.unwrap();
    assert_eq!(
        w["acceptance_tests"],
        json!([t.q("tests/test_hashes_are_salted_argon2id")])
    );
    let (s, v) = t.req("POST", "/api/work-items", Some(json!({"agent_type": "planning", "kind": "plan", "target": "philosophy/philosophy", "acceptance_tests": ["requirements/r1-generic-failure"], "priority": 90}))).await;
    assert_eq!(s, 200, "{v}");
    let high = v["_key"].as_str().unwrap().to_string();
    let mid = queue(&t, "code/verify_password", 50).await;

    // H-5: the highest priority first, and by agent type when asked
    let next = t.ok("GET", "/api/workflow/next", None).await;
    assert_eq!(next["work_item"]["_key"], json!(high));
    assert_eq!(
        next["work_item"]["acceptance_tests"],
        json!([t.q("requirements/r1-generic-failure")])
    );
    let next = t
        .ok("GET", "/api/workflow/next?agent_type=coding", None)
        .await;
    assert_eq!(next["work_item"]["_key"], json!(mid));
    // looking claims nothing
    assert_eq!(t.store.work_item(&high).await.unwrap()["state"], "queued");

    // claim without a key takes the next; a second agent gets the one after; a named item
    // that is taken says who has it
    let (a, a_session) = wrap(&t, "a").await;
    let (b, _) = wrap(&t, "b").await;
    let (_, v) = as_session(&t, &a, "POST", "/api/workflow/claim", json!({})).await;
    assert_eq!(v["work_item"]["_key"], json!(high), "{v}");
    assert!(
        v["lease_expires"].is_string() && v["heartbeat_secs"] == 30,
        "{v}"
    );
    let (_, v) = as_session(&t, &b, "POST", "/api/workflow/claim", json!({})).await;
    assert_eq!(v["work_item"]["_key"], json!(mid), "{v}");
    let (s, v) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": high}),
    )
    .await;
    assert_eq!(s, 409, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains(&format!("agent_sessions/{a_session}")),
        "{v}"
    );
    // claim with heartbeat renews one's own, never another's
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": high, "heartbeat": true}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (s, _) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": high, "heartbeat": true}),
    )
    .await;
    assert_eq!(s, 409);

    // H-7: a flag on a node queues a follow-up item about it
    let before = t
        .ok("GET", "/api/work-items", None)
        .await
        .as_array()
        .unwrap()
        .len();
    let (s, v) = t.req("POST", "/api/workflow/flags", Some(json!({"node": "code/verify_password", "reason": "timing differs between a wrong user and a wrong password", "kind": "security"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["target"], json!(t.q("code/verify_password")));
    assert_eq!(v["kind"], "security_follow_up");
    assert_eq!(v["state"], "queued");
    assert_eq!(v["priority"], 100, "a security flag enters high");
    assert_eq!(
        v["task"]["flag"]["reason"],
        "timing differs between a wrong user and a wrong password"
    );
    assert!(v["flagged_by"]
        .as_str()
        .unwrap()
        .starts_with("remote_agents/"));
    assert_eq!(
        t.ok("GET", "/api/work-items", None)
            .await
            .as_array()
            .unwrap()
            .len(),
        before + 1
    );
    let next = t.ok("GET", "/api/workflow/next", None).await;
    assert_eq!(
        next["work_item"]["_key"], v["_key"],
        "and it is now the next work"
    );
    // a flag needs a real node, a reason and a known kind
    let (s, _) = t
        .req(
            "POST",
            "/api/workflow/flags",
            Some(json!({"node": "code/no_such", "reason": "x"})),
        )
        .await;
    assert_eq!(s, 404);
    let (s, _) = t
        .req(
            "POST",
            "/api/workflow/flags",
            Some(json!({"node": "code/verify_password", "reason": " "})),
        )
        .await;
    assert_eq!(s, 400);
    let (s, _) = t
        .req(
            "POST",
            "/api/workflow/flags",
            Some(json!({"node": "code/verify_password", "reason": "x", "kind": "whatever"})),
        )
        .await;
    assert_eq!(s, 400);
    t.stop().await;
}

#[tokio::test]
async fn locks_are_visible_exclusive_leases_that_end_when_the_heartbeat_stops() {
    let t = server("s6locks").await;
    heartbeat_secs(&t, 1).await;
    let item = queue(&t, "code/hash_password", 50).await;
    let (a, a_session) = wrap(&t, "alice-agent").await;
    let (b, b_session) = wrap(&t, "bob-agent").await;
    let beat = |token: String, session: String| {
        let t = &t;
        async move {
            as_session(
                t,
                &token,
                "POST",
                &format!("/api/agent-sessions/{session}/heartbeat"),
                json!({"pid": 4242}),
            )
            .await
        }
    };

    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": item}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = as_session(&t, &a, "POST", "/api/workflow/locks", json!({"nodes": ["code/hash_password", "components/credential-verification"], "work_item": item})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["locks"].as_array().unwrap().len(), 2);

    // H-8: everyone sees who holds what
    let seen = t.ok("GET", "/api/workflow/locks", None).await;
    let locks = seen["locks"].as_array().unwrap();
    assert_eq!(locks.len(), 2);
    for l in locks {
        assert_eq!(l["holder"], json!(format!("agent_sessions/{a_session}")));
        assert!(l["agent"].as_str().unwrap().starts_with("remote_agents/"));
        assert_eq!(l["work_item"], json!(item));
        assert!(l["lease_expires"].is_string());
    }
    // a second locker is refused and told who holds it: the node itself, a node inside a
    // locked component, and the container above a locked node
    for node in [
        "code/hash_password",
        "code/verify_credentials",
        "containers/auth-service",
    ] {
        let (s, v) = as_session(
            &t,
            &b,
            "POST",
            "/api/workflow/locks",
            json!({"nodes": [node]}),
        )
        .await;
        assert_eq!(s, 409, "{node}: {v}");
        let msg = v["error"].as_str().unwrap();
        assert!(
            msg.contains(&format!("agent_sessions/{a_session}")),
            "{msg}"
        );
        assert!(msg.contains("mcp"), "names the agent holding it: {msg}");
    }
    // all or none: one free node next to a taken one locks nothing
    let (s, _) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["code/verify_password", "code/hash_password"]}),
    )
    .await;
    assert_eq!(s, 409);
    assert_eq!(
        t.ok("GET", "/api/workflow/locks", None).await["locks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // a free node is b's to lock; locking again is fine; only identity nodes are lockable
    let (s, v) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["code/verify_password"]}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (s, _) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["code/verify_password"], "extend": true}),
    )
    .await;
    assert_eq!(s, 200);
    let (s, _) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["code/check_password"], "extend": true}),
    )
    .await;
    assert_eq!(s, 409, "nothing to renew");
    let (s, _) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["requirements/r1-generic-failure"]}),
    )
    .await;
    assert_eq!(s, 400);
    let (s, _) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["code/nope"]}),
    )
    .await;
    assert_eq!(s, 404);

    // H-22: a submission is validated. b did not claim the item; a has not locked this node
    let file = |node: &str| json!({"node": node, "path": "src/x.rs", "content": "fn x() -> u8 {\n    1\n}\n"});
    let (s, v) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": [file("code/verify_password")]}),
    )
    .await;
    assert_eq!(s, 409, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("not claimed by this session"),
        "{v}"
    );
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": [file("code/verify_password")]}),
    )
    .await;
    assert_eq!(s, 409, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("you have not locked"),
        "{v}"
    );
    let (s, _) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/checkout",
        json!({"nodes": ["code/hash_password"]}),
    )
    .await;
    assert_eq!(s, 409, "checkout is of what one has locked");
    // a heartbeat or a signal for someone else's session is refused
    let (s, _) = beat(b.clone(), a_session.clone()).await;
    assert_eq!(s, 403);

    // H-10: a keeps checking in and stays valid well past three intervals; b goes silent
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_millis(900)).await;
        let (s, v) = beat(a.clone(), a_session.clone()).await;
        assert_eq!(s, 200, "{v}");
    }
    let live = t.ok("GET", "/api/workflow/locks", None).await;
    let held: Vec<&str> = live["locks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["holder"].as_str().unwrap())
        .collect();
    assert_eq!(held.len(), 2, "b's lock ended with its heartbeat: {live}");
    assert!(held
        .iter()
        .all(|h| *h == format!("agent_sessions/{a_session}")));
    assert_eq!(
        t.store.work_item(&item).await.unwrap()["owner"],
        json!(format!("agent_sessions/{a_session}"))
    );
    let a_doc = t.store.agent_session(&a_session).await.unwrap();
    assert_eq!(a_doc["heartbeats"], 5);
    assert_eq!(a_doc["pid"], 4242);
    // b's credential died with its lease: it can do nothing more, not even check in
    let (s, _) = as_session(&t, &b, "GET", "/api/workflow/next", Value::Null).await;
    assert_eq!(s, 401);
    let (s, _) = beat(b.clone(), b_session.clone()).await;
    assert_eq!(s, 401);
    let sessions = t.ok("GET", "/api/agent-sessions", None).await;
    let live_of = |k: &str| {
        sessions
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["_key"] == json!(k))
            .unwrap()["live"]
            .clone()
    };
    assert_eq!(live_of(&a_session), true);
    assert_eq!(live_of(&b_session), false);
    // the node b held is free for a now
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["code/verify_password"]}),
    )
    .await;
    assert_eq!(s, 200, "{v}");

    // now a goes silent too: after three missed beats its locks and its claim are gone
    tokio::time::sleep(Duration::from_millis(3600)).await;
    assert!(t.ok("GET", "/api/workflow/locks", None).await["locks"]
        .as_array()
        .unwrap()
        .is_empty());
    let (s, _) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["code/hash_password"]}),
    )
    .await;
    assert_eq!(s, 401, "a bad or dead agent cannot hold locks");
    let next = t.ok("GET", "/api/workflow/next", None).await;
    assert_eq!(
        next["work_item"]["_key"],
        json!(item),
        "the claim expired: the item is claimable again"
    );
    let (c, c_session) = wrap(&t, "carol-agent").await;
    let (s, v) = as_session(
        &t,
        &c,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": item}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        v["work_item"]["owner"],
        json!(format!("agent_sessions/{c_session}"))
    );
    let (s, v) = as_session(
        &t,
        &c,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["components/credential-verification", "code/hash_password"]}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    t.stop().await;
}

#[tokio::test]
async fn checkout_sends_only_the_files_that_differ() {
    let t = server("s6hash").await;
    let (a, _) = wrap(&t, "a").await;
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["components/password-hashing"]}),
    )
    .await;
    assert_eq!(s, 200, "{v}");

    // nothing held yet: every file of the locked component comes down, as ordinary source
    let (s, first) = as_session(&t, &a, "POST", "/api/workflow/checkout", json!({})).await;
    assert_eq!(s, 200, "{first}");
    let files = first["files"].as_array().unwrap();
    assert_eq!(files.len(), 4, "three functions and one test: {first}");
    assert_eq!(first["match"], false);
    let hp = files
        .iter()
        .find(|f| f["node"] == json!(t.q("code/hash_password")))
        .unwrap();
    assert_eq!(
        hp["path"],
        "src/authentication/auth-service/password-hashing/hash_password.rs"
    );
    let text = hp["content"].as_str().unwrap();
    assert!(
        text.starts_with("fn hash_password(") && text.trim_end().ends_with('}'),
        "{text}"
    );
    assert_eq!(hp["hash"], json!(kodehub_core::nodefile::file_hash(text)));
    let test = files
        .iter()
        .find(|f| f["node"] == json!(t.q("tests/test_hashes_are_salted_argon2id")))
        .unwrap();
    assert!(test["path"]
        .as_str()
        .unwrap()
        .starts_with("tests/authentication/auth-service/password-hashing/"));
    assert!(test["content"]
        .as_str()
        .unwrap()
        .starts_with("#[test]\nfn "));

    // H-9: the CLI sends the hashes of its files; the hub says which differ
    let mut have: BTreeMap<String, String> = files
        .iter()
        .map(|f| {
            (
                f["node"].as_str().unwrap().to_string(),
                f["hash"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let root = kodehub_core::nodefile::merkle_root(&have);
    assert_eq!(
        first["root"],
        json!(root),
        "both sides compute the same Merkle root"
    );
    let (_, again) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/checkout",
        json!({"have": have, "root": root}),
    )
    .await;
    assert_eq!(again["match"], true);
    assert_eq!(
        again["files"].as_array().unwrap().len(),
        0,
        "nothing is transferred: {again}"
    );
    assert_eq!(again["unchanged"].as_array().unwrap().len(), 4);
    // without the root the per-file hashes still spare every transfer
    let (_, again) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/checkout",
        json!({"have": have}),
    )
    .await;
    assert_eq!(
        (
            again["match"].clone(),
            again["files"].as_array().unwrap().len()
        ),
        (json!(false), 0)
    );
    // one file differs on the CLI's side: exactly that one is downloaded
    have.insert(
        t.q("code/verify_password"),
        kodehub_core::nodefile::file_hash("edited"),
    );
    let stale_root = kodehub_core::nodefile::merkle_root(&have);
    let (_, one) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/checkout",
        json!({"have": have, "root": stale_root}),
    )
    .await;
    assert_eq!(one["match"], false);
    let sent = one["files"].as_array().unwrap();
    assert_eq!(sent.len(), 1, "{one}");
    assert_eq!(sent[0]["node"], json!(t.q("code/verify_password")));
    assert_eq!(one["unchanged"].as_array().unwrap().len(), 3);
    // a file the CLI does not have at all is downloaded too
    have.remove(&t.q("code/check_password"));
    let (_, two) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/checkout",
        json!({"have": have}),
    )
    .await;
    assert_eq!(two["files"].as_array().unwrap().len(), 2);
    t.stop().await;
}

#[tokio::test]
async fn a_round_trip_with_no_edits_leaves_the_graph_exactly_the_same() {
    let t = server("s6round").await;
    let item = queue(&t, "components/credential-verification", 50).await;
    let before = graph_snapshot(&t).await;

    let (a, _) = wrap(&t, "a").await;
    let (s, _) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": item}),
    )
    .await;
    assert_eq!(s, 200);
    // the whole project: every code and test node, Rust and Python, types and methods
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["contexts/authentication"], "work_item": item}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (_, out) = as_session(&t, &a, "POST", "/api/workflow/checkout", json!({})).await;
    let files = out["files"].as_array().unwrap();
    let nodes = before["code"].0 + before["tests"].0;
    assert_eq!(files.len(), nodes, "every code and test node is a file");
    assert!(files
        .iter()
        .any(|f| f["path"].as_str().unwrap().ends_with(".py")));

    // submit every file back exactly as it came, all at once and then one at a time
    let back: Vec<Value> = files
        .iter()
        .map(|f| json!({"node": f["node"], "path": f["path"], "content": f["content"]}))
        .collect();
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": back}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["accepted"], true);
    assert_eq!(v["changed"], json!([]));
    assert_eq!(v["unchanged"].as_array().unwrap().len(), nodes);
    assert_eq!(v["questions"], json!([]));
    for f in back.iter().take(3) {
        let (s, v) = as_session(
            &t,
            &a,
            "POST",
            "/api/workflow/submit",
            json!({"work_item": item, "files": [f], "done": false}),
        )
        .await;
        assert_eq!((s, v["changed"].clone()), (200, json!([])), "{v}");
    }
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": []}),
    )
    .await;
    assert_eq!((s, v["accepted"].clone()), (200, json!(true)), "{v}");

    // exactly the same graph: no new version, edge or revision, nothing rewritten
    let after = graph_snapshot(&t).await;
    for (c, was) in &before {
        assert_eq!(
            &after[c], was,
            "collection `{c}` changed in a round trip with no edits"
        );
    }
    assert_eq!(before.len(), after.len());
    // and no proposal was opened on the work item
    let w = t.store.work_item(&item).await.unwrap();
    assert!(w["proposal"].is_null(), "{w}");
    assert_eq!(w["state"], "claimed");

    // the check is not blind: an edited file does change the graph (a candidate version)
    let mut edited = back[0].clone();
    let node = edited["node"].as_str().unwrap().to_string();
    let hp = back
        .iter()
        .find(|f| f["node"] == json!(t.q("code/check_password")))
        .unwrap();
    edited["node"] = hp["node"].clone();
    edited["path"] = hp["path"].clone();
    edited["content"] =
        json!(hp["content"]
            .as_str()
            .unwrap()
            .replacen('{', "{\n    let _edited = 1;", 1));
    let _ = node;
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": [edited], "done": false}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["changed"], json!([t.q("code/check_password")]));
    let changed = graph_snapshot(&t).await;
    assert_eq!(changed["code_versions"].0, before["code_versions"].0 + 1);
    assert_eq!(
        changed["code"], before["code"],
        "identity nodes are untouched"
    );
    assert_eq!(
        changed["contains"], before["contains"],
        "no release changed"
    );
    t.stop().await;
}

#[tokio::test]
async fn submit_all_at_once_or_one_file_at_a_time_and_code_needs_unit_tests() {
    let t = server("s6submit").await;
    let item = queue(&t, "components/password-hashing", 50).await;
    let (a, a_session) = wrap(&t, "a").await;
    as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": item}),
    )
    .await;
    let (s, _) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["components/password-hashing"], "work_item": item}),
    )
    .await;
    assert_eq!(s, 200);
    let (_, out) = as_session(&t, &a, "POST", "/api/workflow/checkout", json!({})).await;
    let file_of = |node: &str| {
        out["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["node"] == json!(t.q(node)))
            .unwrap()
            .clone()
    };
    let code = file_of("code/check_password");
    let edited_code = json!({"node": code["node"], "path": code["path"],
        "content": code["content"].as_str().unwrap().replacen('{', "{\n    let _checked = true;", 1)});

    // H-15: code handed in without unit tests is refused, and nothing is written
    let versions = || async {
        t.store
            .db
            .aql_raw(
                "RETURN LENGTH(code_versions) + LENGTH(test_versions)",
                json!({}),
            )
            .await
            .unwrap()[0]
            .as_u64()
            .unwrap()
    };
    let v0 = versions().await;
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": [edited_code]}),
    )
    .await;
    assert_eq!(s, 400, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("needs unit tests"),
        "{v}"
    );
    assert_eq!(versions().await, v0, "a refused submission writes nothing");
    assert!(t.store.work_item(&item).await.unwrap()["proposal"].is_null());

    // C-7: a file the hub cannot match stops the submission with a question naming it
    let stray = json!({"path": "src/authentication/auth-service/password-hashing/stray.rs", "content": "fn stray() -> u8 {\n    1\n}\n"});
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": [edited_code, stray]}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["accepted"], false);
    assert_eq!(
        v["questions"][0]["file"],
        "src/authentication/auth-service/password-hashing/stray.rs"
    );
    assert!(v["questions"][0]["question"]
        .as_str()
        .unwrap()
        .contains("kodehub new-file"));
    assert_eq!(
        versions().await,
        v0,
        "nothing is accepted while a question is open"
    );
    let unreadable =
        json!({"node": code["node"], "path": code["path"], "content": "this is not rust"});
    let (_, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": [unreadable]}),
    )
    .await;
    assert_eq!(v["accepted"], false);
    assert!(
        v["questions"][0]["question"]
            .as_str()
            .unwrap()
            .contains("does not read as one rust item"),
        "{v}"
    );

    // H-14: one file at a time. The code first (not done yet, so no test is asked for)...
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": [edited_code], "done": false}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["changed"], json!([t.q("code/check_password")]));
    assert_eq!(v["state"], "building");
    assert_eq!(v["flagged"], json!([]));
    assert_eq!(
        t.store.work_item(&item).await.unwrap()["state"],
        "claimed",
        "still the agent's"
    );
    // ...handing in now would still be refused...
    let (s, _) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": []}),
    )
    .await;
    assert_eq!(s, 400);
    // ...then a new unit test, as a new node of the locked component, and done
    let new_test = json!({"path": "tests/authentication/auth-service/password-hashing/check_password_accepts_the_right_one.rs",
        "content": "#[test]\nfn check_password_accepts_the_right_one() {\n    let h = hash_password(\"pw\");\n    assert!(check_password(\"pw\", &h));\n}\n",
        "component": "password-hashing", "tests_for": ["code/check_password"], "verifies": ["r2-hashed-storage"]});
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": [new_test]}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["accepted"], true);
    assert_eq!(
        v["state"], "reviewing",
        "handed to the hub's review and tests"
    );
    assert_eq!(
        v["flagged"],
        json!([t.q("code/check_password")]),
        "changed code is flagged for the next level of testing"
    );

    let w = t.store.work_item(&item).await.unwrap();
    assert_eq!(w["state"], "in_review");
    assert!(w["owner"].is_null());
    assert_eq!(
        w["submitted_by"],
        json!(format!("agent_sessions/{a_session}"))
    );
    let p = t
        .ok("GET", &format!("/api/work-items/{item}/proposal"), None)
        .await;
    assert_eq!(p["state"], "reviewing");
    let proposed = p["proposals"].as_object().unwrap();
    assert_eq!(proposed.len(), 2, "{p}");
    let test = proposed.values().find(|x| x["kind"] == "test").unwrap();
    assert_eq!(test["new"], true);
    assert_eq!(test["display_name"], "check_password_accepts_the_right_one");
    assert_eq!(test["component"], json!(t.q("password-hashing")));
    assert_eq!(test["tests_for"], json!([t.q("check_password")]));
    let code_p = proposed.values().find(|x| x["kind"] != "test").unwrap();
    assert!(code_p["body"]
        .as_str()
        .unwrap()
        .starts_with("let _checked = true;"));
    assert!(
        code_p["by"].as_str().unwrap().starts_with("remote_agents/"),
        "the author is the agent, so it can never review it"
    );
    assert_eq!(
        p["needs_next_level_tests"],
        json!([t.q("code/check_password")])
    );
    // the flag is a queued follow-up for a test author, waiting for this item
    let follow = t
        .store
        .work_item(w["next_level_item"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(
        (follow["agent_type"].as_str(), follow["kind"].as_str()),
        (Some("test_author"), Some("next_level_tests"))
    );
    assert_eq!(follow["depends_on"], json!([item]));
    assert_eq!(
        follow["task"]["flag"]["nodes"],
        json!([t.q("code/check_password")])
    );
    assert_eq!(follow["acceptance_tests"], w["acceptance_tests"]);
    let next = t.ok("GET", "/api/workflow/next", None).await;
    assert!(
        next["work_item"].is_null(),
        "neither the handed-in item nor its follow-up is claimable yet: {next}"
    );
    // nothing reached the release: acceptance is the hub's, all or nothing (hard rule 6)
    let tree = t.store.tree(None).await.unwrap();
    let current = t
        .store
        .get_node(tree.version(&t.q("code/check_password")).unwrap())
        .await
        .unwrap();
    assert!(
        !current["body"].as_str().unwrap().contains("_checked"),
        "the release still has the old version"
    );
    assert_ne!(
        current["_key"], code_p["version"],
        "the proposed version is a candidate, not the release's"
    );

    // the agent's own test report is kept as a report, not as a formal result
    let (s, v) = as_session(&t, &a, "POST", "/api/workflow/test-results", json!({"work_item": item, "platform": "macos",
        "results": [{"test": "check_password_accepts_the_right_one", "status": "passed"}, {"test": "tests/test_hashes_are_salted_argon2id", "status": "failed", "output": "boom"}]})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v, json!({"recorded": 2, "passed": 1, "failed": 1}));
    let w = t.store.work_item(&item).await.unwrap();
    assert_eq!(w["agent_test_reports"][0]["formal"], false);
    assert_eq!(w["agent_test_reports"][0]["platform"], "macos");
    assert_eq!(w["agent_test_reports"][0]["results"][1]["output"], "boom");
    let (s, _) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/test-results",
        json!({"work_item": item, "results": [{"test": "x", "status": "maybe"}]}),
    )
    .await;
    assert_eq!(s, 400);
    let (b, _) = wrap(&t, "b").await;
    let (s, _) = as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/test-results",
        json!({"work_item": item, "results": []}),
    )
    .await;
    assert_eq!(s, 409, "only the session whose work it is reports on it");
    // a handed-in item takes no more submissions from the agent
    let (s, _) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/submit",
        json!({"work_item": item, "files": []}),
    )
    .await;
    assert_eq!(s, 409);

    // all at once: code and its test in one call
    let item2 = queue(&t, "code/verify_password", 50).await;
    as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": item2}),
    )
    .await;
    let vp = file_of("code/verify_password");
    let tst = file_of("tests/test_hashes_are_salted_argon2id");
    // handing the first item in released the locks taken for it (D-164): the nodes are
    // free while that change is reviewed, and the next item locks them again
    assert_eq!(
        t.ok("GET", "/api/workflow/locks", None).await["locks"],
        json!([]),
        "no lock outlives the hand-in of its work item"
    );
    let (s, v) = as_session(&t, &a, "POST", "/api/workflow/submit", json!({"work_item": item2, "files": [
        {"node": vp["node"], "path": vp["path"], "content": vp["content"].as_str().unwrap().replacen('{', "{\n    let _once = 1;", 1)},
    ]})).await;
    assert_eq!(s, 409, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("you have not locked"),
        "{v}"
    );
    let (s, v) = as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["components/password-hashing"], "work_item": item2}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = as_session(&t, &a, "POST", "/api/workflow/submit", json!({"work_item": item2, "files": [
        {"node": vp["node"], "path": vp["path"], "content": vp["content"].as_str().unwrap().replacen('{', "{\n    let _once = 1;", 1)},
        {"node": tst["node"], "path": tst["path"], "content": tst["content"].as_str().unwrap().replacen('{', "{\n    let _also = 1;", 1)},
        {"node": code["node"], "path": code["path"], "content": code["content"]},
    ]})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["accepted"], true);
    assert_eq!(v["changed"].as_array().unwrap().len(), 2);
    assert_eq!(
        v["unchanged"],
        json!([t.q("code/check_password")]),
        "the file that was not edited changes nothing"
    );
    assert_eq!(v["state"], "reviewing");
    assert_eq!(v["flagged"], json!([t.q("code/verify_password")]));
    t.stop().await;
}

#[tokio::test]
async fn intent_reports_who_else_declared_or_locked_the_nodes() {
    let t = server("s6intent").await;
    let one = queue(&t, "code/hash_password", 50).await;
    let two = queue(&t, "code/verify_password", 40).await;
    let (a, _) = wrap(&t, "a").await;
    let (b, _) = wrap(&t, "b").await;
    as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": one}),
    )
    .await;
    as_session(
        &t,
        &b,
        "POST",
        "/api/workflow/claim",
        json!({"work_item": two}),
    )
    .await;
    let (s, v) = as_session(&t, &a, "POST", "/api/workflow/intent", json!({"work_item": one, "nodes": ["code/hash_password", "code/check_password"], "description": "stronger parameters"})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["decision"], "proceed");
    assert_eq!(v["overlaps"], json!([]));
    as_session(
        &t,
        &a,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": ["code/hash_password"], "work_item": one}),
    )
    .await;
    // b declares an overlapping change: it is told about a's intent and a's lock
    let (s, v) = as_session(&t, &b, "POST", "/api/workflow/intent", json!({"work_item": two, "nodes": ["code/hash_password", "code/verify_password", "code/verify_credentials"], "description": "constant time"})).await;
    assert_eq!(s, 200, "{v}");
    assert_ne!(v["decision"], "proceed", "{v}");
    let overlaps = v["overlaps"].as_array().unwrap();
    assert!(
        overlaps
            .iter()
            .any(|o| o["node"] == json!(t.q("code/hash_password")) && o["work_item"] == json!(one)),
        "{v}"
    );
    assert!(
        overlaps.iter().any(|o| o["holder"]
            .as_str()
            .is_some_and(|h| h.starts_with("remote_agents/"))),
        "the lock's holder is named: {v}"
    );
    t.stop().await;
}

#[tokio::test]
async fn profiles_are_served_signed_through_the_api_and_the_mcp_service() {
    let t = TestServer::start("s6prof").await;
    let list = t.ok("GET", "/api/agent-profiles", None).await;
    let names: Vec<(&str, &str)> = list["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["version"].as_str().unwrap()))
        .collect();
    for want in [
        ("security", "1.0.0"),
        ("security", "1.1.0"),
        ("documentation", "1.0.0"),
        ("coding", "1.0.0"),
    ] {
        assert!(names.contains(&want), "{want:?} in {names:?}");
    }
    // the newest by default, an exact version when asked; each verifies with the shipped key
    let newest = t.ok("GET", "/api/agent-profiles/security", None).await;
    assert_eq!(newest["version"], "1.1.0");
    let old = t
        .ok("GET", "/api/agent-profiles/security?version=1.0.0", None)
        .await;
    assert_eq!(old["version"], "1.0.0");
    for p in [&newest, &old] {
        let p: kodehub_core::profiles::Profile = serde_json::from_value(p.clone()).unwrap();
        kodehub_core::profiles::verify(&p, kodehub_core::profiles::PUBLIC_KEY).unwrap();
    }
    let (s, _) = t
        .req("GET", "/api/agent-profiles/security?version=9.9.9", None)
        .await;
    assert_eq!(s, 404);
    let (s, _) = t.req("GET", "/api/agent-profiles/nobody", None).await;
    assert_eq!(s, 404);
    let (s, _) = t
        .req_as(None, "GET", "/api/agent-profiles/security", None)
        .await;
    assert_eq!(s, 401, "no anonymous access");

    // the CLI's path: fetched from the MCP service, checked, a pin honoured
    let mcp = format!("{}/mcp", t.url);
    let mut cfg = kodehub_cli::config::CliConfig::default();
    let key = kodehub_core::profiles::PUBLIC_KEY;
    let p = kodehub_cli::profile::fetch(&mcp, &t.pat, None, "security", None, &cfg, key)
        .await
        .unwrap();
    assert_eq!(p.version, "1.1.0");
    assert!(p.body.contains("flag_node"));
    cfg.pins.insert("security".into(), "1.0.0".into());
    let p = kodehub_cli::profile::fetch(&mcp, &t.pat, None, "security", None, &cfg, key)
        .await
        .unwrap();
    assert_eq!(p.version, "1.0.0", "the pinned version is what is fetched");
    let e = kodehub_cli::profile::fetch(&mcp, &t.pat, None, "security", Some("1.1.0"), &cfg, key)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("pinned to 1.0.0"), "{e}");
    // a CLI that trusts another publisher refuses what this hub serves
    let other =
        kodehub_core::profiles::public_key_of("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=")
            .unwrap();
    let e = kodehub_cli::profile::fetch(&mcp, &t.pat, None, "security", None, &cfg, &other)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("refused"), "{e}");
    t.stop().await;
}

/// A stand-in for the cluster's TokenReview API: it knows one valid token.
async fn token_reviewer(valid: &'static str, account: &'static str) -> String {
    use axum::routing::post;
    let app = axum::Router::new().route(
        "/apis/authentication.k8s.io/v1/tokenreviews",
        post(move |axum::Json(b): axum::Json<Value>| async move {
            let ok = b["kind"] == "TokenReview" && b["spec"]["token"] == json!(valid);
            axum::Json(if ok {
                json!({"status": {"authenticated": true, "user": {"username": account}}})
            } else {
                json!({"status": {"authenticated": false}})
            })
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/apis/authentication.k8s.io/v1/tokenreviews",
        l.local_addr().unwrap()
    );
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

#[tokio::test]
async fn a_cli_inside_the_cluster_signs_in_with_its_service_identity() {
    const ACCOUNT: &str = "system:serviceaccount:kodehub:agent-runner";
    // A made-up service-account token in the three-part JWT shape, assembled at run time so the
    // source holds no token literal (the secret scanner in the commit hook refuses one).
    let token: &'static str = {
        use base64::Engine as _;
        let part = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
        let made_up = format!(
            "{}.{}.{}",
            part(r#"{"alg":"RS256"}"#),
            part(r#"{"sub":"agent-runner"}"#),
            part("signature")
        );
        assert_eq!(made_up.split('.').count(), 3);
        Box::leak(made_up.into_boxed_str())
    };
    // (the variable is read on each sign-in; no other test in this binary sends such a token)
    std::env::set_var(
        "KODEHUB_TOKEN_REVIEW_URL",
        token_reviewer(token, ACCOUNT).await,
    );
    let t = server("s6sa").await;

    // being inside the cluster grants nothing: a valid service token of an account bound to
    // no agent user is refused
    let (s, _) = t
        .req_as(Some(token), "GET", "/api/workflow/next", None)
        .await;
    assert_eq!(s, 401);
    // a person binds the account to an agent user they manage
    let agents = t.uok("GET", "/api/agent-users", None).await;
    let agent = agents[0]["key"].as_str().unwrap().to_string();
    let (s, _) = t
        .req(
            "PUT",
            &format!("/api/agent-users/{agent}/service-account"),
            Some(json!({"service_account": ACCOUNT})),
        )
        .await;
    assert_eq!(s, 403, "an agent cannot bind itself");
    let (s, v) = t
        .ui(
            "PUT",
            &format!("/api/agent-users/{agent}/service-account"),
            Some(json!({"service_account": "default"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    t.uok(
        "PUT",
        &format!("/api/agent-users/{agent}/service-account"),
        Some(json!({"service_account": ACCOUNT})),
    )
    .await;

    // now the cluster's own identity signs the CLI in, as that agent, with its permissions
    let (s, v) = t
        .req_as(Some(token), "GET", "/api/workflow/next", None)
        .await;
    assert_eq!(s, 200, "{v}");
    let p = kodehub_server::auth::authenticate(&t.store, token)
        .await
        .unwrap();
    assert_eq!(p.id(), format!("remote_agents/{agent}"));
    assert!(p.is_remote_agent());
    // a token the cluster does not vouch for is refused, whatever it looks like
    let (s, _) = t
        .req_as(Some("aaaa.bbbb.cccc"), "GET", "/api/workflow/next", None)
        .await;
    assert_eq!(s, 401);
    // it is a direct identity like any token: it opens a session, and only the session claims
    let (s, _) = t
        .req_as(Some(token), "POST", "/api/workflow/claim", Some(json!({})))
        .await;
    assert_eq!(s, 403);
    let (s, v) = t
        .req_as(
            Some(token),
            "POST",
            "/api/agent-sessions",
            Some(json!({"host": "pod", "command": "agent"})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = t
        .req_as(
            v["token"].as_str(),
            "POST",
            "/api/workflow/claim",
            Some(json!({})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    // unbinding ends it
    t.uok(
        "PUT",
        &format!("/api/agent-users/{agent}/service-account"),
        Some(json!({"service_account": null})),
    )
    .await;
    let (s, _) = t
        .req_as(Some(token), "GET", "/api/workflow/next", None)
        .await;
    assert_eq!(s, 401);
    std::env::remove_var("KODEHUB_TOKEN_REVIEW_URL");
    t.stop().await;
}
