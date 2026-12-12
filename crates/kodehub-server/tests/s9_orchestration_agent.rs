//! Build step S9, criterion 3 (build spec O-2, O-12): the orchestration agent is rules with
//! exactly six actions, each logged; "pause all work" set in the settings stops new claims
//! and clearing it resumes them; and its credential reads operational metadata and is
//! refused, endpoint by endpoint, on everything else.
mod common;

use std::sync::{Arc, Mutex};

use common::*;
use kodehub_server::ops::{Cluster, OrchestrationAgent};
use serde_json::{json, Value};

fn token() -> String {
    kodehub_server::auth::orchestration_token().expect("a hub without a gateway has one")
}

async fn coding_item(t: &TestServer, i: usize) -> String {
    let w = t
        .uok(
            "POST",
            "/api/work-items",
            Some(
                json!({"agent_type": "coding", "kind": "implement", "target": format!("code/s{i}"),
                        "task": {"instructions": "PROMPT-MARKER implement the thing"}}),
            ),
        )
        .await;
    w["_key"].as_str().unwrap().to_string()
}

async fn claim(t: &TestServer, owner: &str) -> Option<Value> {
    t.store
        .claim_next(owner, &["coding".to_string()], 600)
        .await
        .unwrap()
}

/// Every `/api/...` path the hub serves, read from the router's source, with `x` for each
/// path parameter.
fn every_api_route() -> Vec<String> {
    let src =
        std::fs::read_to_string(repo().join("crates/kodehub-server/src/routes/mod.rs")).unwrap();
    let re = regex_lite(&src);
    assert!(
        re.len() > 150,
        "the router's routes were not found: {}",
        re.len()
    );
    re
}

fn regex_lite(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(i) = rest.find("\"/api/") {
        let tail = &rest[i + 1..];
        let end = tail.find('"').unwrap();
        let mut path = String::new();
        let mut in_param = false;
        for c in tail[..end].chars() {
            match c {
                '{' => {
                    in_param = true;
                    path.push('x');
                }
                '}' => in_param = false,
                _ if in_param => {}
                c => path.push(c),
            }
        }
        out.push(path);
        rest = &tail[end..];
    }
    out.sort();
    out.dedup();
    out
}

#[tokio::test]
async fn its_credential_reads_operational_metadata_and_is_refused_everything_else() {
    let t = TestServer::start("s9opsacl").await;
    let pid = t.store.project_id().unwrap();
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    t.ok(
        "POST",
        "/api/requirements",
        Some(json!({"_key": "r-secret", "title": "REQ-MARKER", "statement": "STATEMENT-MARKER"})),
    )
    .await;
    coding_item(&t, 0).await;
    let tok = token();

    // what it may read: counts, rates and names
    let (s, m) = t.req_as(Some(&tok), "GET", "/api/ops/metrics", None).await;
    assert_eq!(s, 200, "{m}");
    let mut keys: Vec<&str> = m.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "asked",
            "at",
            "backups",
            "budgets",
            "containers",
            "errors",
            "in_effect",
            "leases",
            "locks",
            "queue",
            "recent_actions",
            "resources"
        ],
        "operational metadata only"
    );
    assert_eq!(m["queue"]["queued"], 1);
    let text = m.to_string();
    for marker in [
        "PROMPT-MARKER",
        "REQ-MARKER",
        "STATEMENT-MARKER",
        "fn ",
        "def ",
        "instructions",
    ] {
        assert!(
            !text.contains(marker),
            "`{marker}` in the agent's metrics: {text}"
        );
    }
    for path in [
        "/api/ops/actions",
        "/api/ops/status",
        &format!("/api/ops/status?project={pid}"),
    ] {
        let (s, v) = t.req_as(Some(&tok), "GET", path, None).await;
        assert_eq!(s, 200, "{path}: {v}");
    }

    // everything else: 403, endpoint by endpoint. Every route of the router, by each method.
    let mut refused = 0;
    for path in every_api_route() {
        if path.starts_with("/api/ops/")
            || [
                "/api/health",
                "/api/auth/login",
                "/api/auth/register",
                "/api/auth/status",
            ]
            .contains(&path.as_str())
        {
            continue;
        }
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            let (s, v) = t.req_as(Some(&tok), method, &path, Some(json!({}))).await;
            assert_eq!(s, 403, "{method} {path} → {s}: {v}");
            refused += 1;
        }
    }
    assert!(refused > 700, "{refused}");
    // the kinds of content the spec names, each by a real, existing address
    let sym = t.ok("GET", "/api/symbols", None).await;
    let sym_key = sym[0]["key"]
        .as_str()
        .or(sym[0]["_key"].as_str())
        .unwrap_or("x")
        .to_string();
    for (what, method, path, body) in [
        ("code", "GET", format!("/api/symbols/{sym_key}"), None),
        ("code", "GET", "/api/symbols".to_string(), None),
        (
            "code",
            "POST",
            "/api/query".to_string(),
            Some(json!({"collection": "symbols"})),
        ),
        (
            "code",
            "POST",
            "/api/traverse".to_string(),
            Some(json!({"start": format!("projects/{pid}")})),
        ),
        ("code", "GET", format!("/api/node?id=projects/{pid}"), None),
        (
            "code",
            "POST",
            "/api/workflow/checkout".to_string(),
            Some(json!({})),
        ),
        ("diffs", "GET", "/api/releases/a/diff/b".to_string(), None),
        ("diffs", "GET", "/api/proposals".to_string(), None),
        ("diffs", "GET", "/api/timeline".to_string(), None),
        ("prompts", "GET", "/api/work-items".to_string(), None),
        ("prompts", "GET", "/api/chat".to_string(), None),
        ("prompts", "GET", "/api/agent-tasks/x".to_string(), None),
        ("prompts", "GET", "/api/agent-types".to_string(), None),
        (
            "documents",
            "GET",
            format!("/api/projects/{pid}/document"),
            None,
        ),
        (
            "documents",
            "GET",
            "/api/documents/children".to_string(),
            None,
        ),
        (
            "documents",
            "POST",
            "/api/documents/render".to_string(),
            Some(json!({})),
        ),
        ("documents", "GET", "/api/requirements".to_string(), None),
        ("test output", "GET", "/api/tests/results".to_string(), None),
        ("test output", "GET", "/api/runs".to_string(), None),
        (
            "test output",
            "POST",
            "/api/worker/claim".to_string(),
            Some(json!({})),
        ),
        ("history", "GET", "/api/audit".to_string(), None),
        ("secrets", "GET", "/api/credentials".to_string(), None),
        ("the whole hub", "GET", "/api/hub/dump".to_string(), None),
        (
            "settings",
            "PUT",
            "/api/scopes/app/settings/pause_all_work".to_string(),
            Some(json!({"value": true})),
        ),
    ] {
        let (s, v) = t.req_as(Some(&tok), method, &path, body).await;
        assert_eq!(s, 403, "{what}: {method} {path} → {s}: {v}");
    }
    // MCP: every tool reads or writes the graph, so the endpoint itself is closed to it
    let http = reqwest::Client::new();
    let r = http
        .post(format!("{}/mcp", t.url))
        .bearer_auth(&tok)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);

    // and the other way: nobody else takes cluster actions, and agents do not read the metrics
    let act = json!({"action": "set_claiming", "params": {"scope": "app", "claiming": "paused"}});
    let (s, _) = t.ui("POST", "/api/ops/actions", Some(act.clone())).await;
    assert_eq!(s, 403, "an administrator acts by changing a setting");
    let (s, _) = t.req("POST", "/api/ops/actions", Some(act)).await;
    assert_eq!(s, 403);
    let (s, _) = t.req("GET", "/api/ops/metrics", None).await;
    assert_eq!(s, 403);
    let (s, _) = t.req_as(None, "GET", "/api/ops/metrics", None).await;
    assert_eq!(s, 401);
    let (s, _) = t.ui("GET", "/api/ops/metrics", None).await;
    assert_eq!(s, 200, "an administrator of the installation may look");
    // the list of actions is fixed: anything else is refused, and nothing happened
    for other in [
        "read_code",
        "delete_project",
        "run_query",
        "set_setting",
        "",
    ] {
        let (s, v) = t
            .req_as(
                Some(&tok),
                "POST",
                "/api/ops/actions",
                Some(json!({"action": other, "params": {}})),
            )
            .await;
        assert_eq!(s, 400, "{other}: {v}");
    }
    assert!(t.store.ops_actions(10).await.unwrap().is_empty());
    assert!(claim(&t, "o").await.is_some(), "nothing was paused");
    t.stop().await;
}

#[tokio::test]
async fn pause_all_work_stops_new_claims_and_clearing_it_resumes() {
    let t = TestServer::start_with("s9opspause", |st, _| st.dispatch = false).await;
    let pid = t.store.project_id().unwrap();
    let agent = OrchestrationAgent::new(&t.url, &token());
    for i in 0..4 {
        coding_item(&t, i).await;
    }
    // all is well: the agent looks and does nothing
    assert!(agent.tick().await.unwrap().is_empty());
    let running = claim(&t, "runner").await.expect("work is claimed");
    let running = running["_key"].as_str().unwrap().to_string();

    // a person sets "pause all work" in the web application's settings
    t.uok(
        "PUT",
        "/api/scopes/app/settings/pause_all_work",
        Some(json!({"value": true})),
    )
    .await;
    // the agent sees the change and acts on it
    let done = agent.tick().await.unwrap();
    assert_eq!(done.len(), 1, "{done:?}");
    assert_eq!(done[0]["action"], "set_claiming");
    assert_eq!(done[0]["params"]["claiming"], "paused");
    assert_eq!(done[0]["by"], "internal/orchestration-agent");
    assert!(agent.tick().await.unwrap().is_empty(), "already in effect");

    // no new work is claimed, by any path
    assert!(claim(&t, "o").await.is_none());
    let next = t.ok("GET", "/api/workflow/next", None).await;
    assert!(next["work_item"].is_null(), "{next}");
    let st = t
        .uok("GET", &format!("/api/ops/status?project={pid}"), None)
        .await;
    assert_eq!(st["claiming"], "paused");
    assert_eq!(st["project"]["claiming"], "stopped");
    assert!(
        st["project"]["why"].as_str().unwrap().contains("paused"),
        "{st}"
    );
    // work already claimed finishes
    assert!(t.store.heartbeat(&running, "runner", 600).await.unwrap());
    t.store
        .complete_work_item(&running, "runner", json!("done"), json!({}))
        .await
        .unwrap();

    // cleared: the agent resumes claiming
    t.uok("DELETE", "/api/scopes/app/settings/pause_all_work", None)
        .await;
    let done = agent.tick().await.unwrap();
    assert_eq!(done.len(), 1, "{done:?}");
    assert_eq!(done[0]["params"]["claiming"], "resumed");
    assert!(claim(&t, "o").await.is_some());
    let st = t
        .uok("GET", &format!("/api/ops/status?project={pid}"), None)
        .await;
    assert_eq!(st["claiming"], "open");
    assert_eq!(st["project"]["claiming"], "open");

    // one project alone can be paused too
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/pause_all_work"),
        Some(json!({"value": true})),
    )
    .await;
    let done = agent.tick().await.unwrap();
    assert_eq!(done[0]["params"]["scope"], format!("project:{pid}"));
    assert!(claim(&t, "o").await.is_none());
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/pause_all_work"),
        Some(json!({"value": false})),
    )
    .await;
    agent.tick().await.unwrap();
    assert!(claim(&t, "o").await.is_some());

    // every action is in the agent's log and in the audit trail, under its own identity
    let log = t.uok("GET", "/api/ops/actions", None).await;
    let log = log.as_array().unwrap();
    assert_eq!(log.len(), 4, "{log:?}");
    assert!(log
        .iter()
        .all(|a| a["action"] == "set_claiming" && a["ok"] == true && a["at"].is_string()));
    let audit = t.uok("GET", "/api/audit?limit=200", None).await;
    let by_agent: Vec<&Value> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["actor"] == "internal/orchestration-agent")
        .collect();
    assert_eq!(by_agent.len(), 4, "{by_agent:?}");
    assert!(by_agent
        .iter()
        .all(|a| a["action"] == "POST /api/ops/actions" && a["status"] == 200));
    t.stop().await;
}

/// A cluster with one container that keeps crashing.
#[derive(Default)]
struct FakeCluster {
    restarted: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl Cluster for FakeCluster {
    async fn containers(&self) -> anyhow::Result<Vec<Value>> {
        Ok(vec![
            json!({"name": "core-web-7d9", "workload": "core-web", "healthy": true, "restarts": 0}),
            json!({"name": "core-storage-0", "workload": "core-storage", "healthy": false,
                   "waiting": "CrashLoopBackOff", "restarts": 9}),
        ])
    }
    async fn restart(&self, name: &str) -> anyhow::Result<()> {
        self.restarted.lock().unwrap().push(name.to_string());
        Ok(())
    }
}

#[tokio::test]
async fn each_of_the_six_actions_is_carried_out_and_logged() {
    let cluster = Arc::new(FakeCluster::default());
    let c = cluster.clone();
    let t = TestServer::start_with("s9opssix", move |st, _| {
        st.dispatch = false;
        st.cluster = Some(c);
    })
    .await;
    let pid = t.store.project_id().unwrap();
    let tok = token();
    let agent = OrchestrationAgent::new(&t.url, &tok);
    for i in 0..4 {
        coding_item(&t, i).await;
    }

    // restart_container: the unhealthy one, once (not again within ten minutes)
    let done = agent.tick().await.unwrap();
    assert_eq!(done.len(), 1, "{done:?}");
    assert_eq!(done[0]["action"], "restart_container");
    assert_eq!(
        *cluster.restarted.lock().unwrap(),
        vec!["core-storage-0".to_string()]
    );
    assert!(agent.tick().await.unwrap().is_empty());
    let (s, m) = t.req_as(Some(&tok), "GET", "/api/ops/metrics", None).await;
    assert_eq!(s, 200);
    assert_eq!(m["containers"].as_array().unwrap().len(), 2);

    // scale_containers: one agent container at a time, set for the installation
    t.uok(
        "PUT",
        "/api/scopes/app/settings/ephemeral_containers",
        Some(json!({"value": {"agent": 1}})),
    )
    .await;
    let done = agent.tick().await.unwrap();
    assert_eq!(done.len(), 1, "{done:?}");
    assert_eq!(done[0]["action"], "scale_containers");
    assert_eq!(done[0]["params"], json!({"type": "agent", "limit": 1}));
    let first = claim(&t, "a").await.expect("one runs");
    assert!(
        claim(&t, "b").await.is_none(),
        "the second waits for a container"
    );
    t.store
        .complete_work_item(
            first["_key"].as_str().unwrap(),
            "a",
            json!("done"),
            json!({}),
        )
        .await
        .unwrap();
    t.uok(
        "DELETE",
        "/api/scopes/app/settings/ephemeral_containers",
        None,
    )
    .await;
    let done = agent.tick().await.unwrap();
    assert_eq!(done[0]["params"], json!({"type": "agent", "limit": null}));
    let (s, v) = t
        .ui(
            "PUT",
            "/api/scopes/app/settings/ephemeral_containers",
            Some(json!({"value": {"gpu": 2}})),
        )
        .await;
    assert_eq!(s, 400, "{v}");

    // adjust_caps: 85% of the budget is spent → one agent of each type; never above the
    // hard limit a person set
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/budget_usd"),
        Some(json!({"value": 1.0})),
    )
    .await;
    // 0.85 USD at the estimated price of a sonnet-class model (3 USD / M input tokens)
    t.store
        .record_usage(&pid, None, "coding", "claude-sonnet-5-5", 283_334, 0)
        .await
        .unwrap();
    let done = agent.tick().await.unwrap();
    assert_eq!(done.len(), 1, "{done:?}");
    assert_eq!(done[0]["action"], "adjust_caps");
    let s = t
        .uok("GET", &format!("/api/scopes/project:{pid}/settings"), None)
        .await;
    assert_eq!(s["stored"]["agent_caps"]["coding"], 1, "{s}");
    assert!(agent.tick().await.unwrap().is_empty());
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/agent_caps_hard_limit"),
        Some(json!({"value": 2})),
    )
    .await;
    let (st, v) = t
        .req_as(
            Some(&tok),
            "POST",
            "/api/ops/actions",
            Some(json!({"action": "adjust_caps", "params": {"scope": format!("project:{pid}"), "agent_caps": {"coding": 50}}})),
        )
        .await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(
        v["result"]["agent_caps"]["coding"], 2,
        "the human limit holds"
    );

    // raise_alert: the budget is reached → people are told, once
    t.store
        .record_usage(&pid, None, "coding", "claude-sonnet-5-5", 100_000, 0)
        .await
        .unwrap();
    let done = agent.tick().await.unwrap();
    let alerts: Vec<&Value> = done
        .iter()
        .filter(|a| a["action"] == "raise_alert")
        .collect();
    assert_eq!(alerts.len(), 1, "{done:?}");
    let notes = t.store.notifications(Some(&pid), true).await.unwrap();
    assert!(
        notes
            .iter()
            .any(|n| n["kind"] == "ops_alert" && n["message"].as_str().unwrap().contains("budget")),
        "{notes:?}"
    );
    assert!(agent
        .tick()
        .await
        .unwrap()
        .iter()
        .all(|a| a["action"] != "raise_alert"));

    // trigger_backup: queued once
    let (st, v) = t
        .req_as(
            Some(&tok),
            "POST",
            "/api/ops/actions",
            Some(json!({"action": "trigger_backup", "params": {"project": pid}})),
        )
        .await;
    assert_eq!(st, 200, "{v}");
    let backups: Vec<Value> = t
        .store
        .list_work_items(Some(&pid), None, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|w| w["agent_type"] == "backup")
        .collect();
    assert_eq!(backups.len(), 1);
    let (_, v) = t
        .req_as(
            Some(&tok),
            "POST",
            "/api/ops/actions",
            Some(json!({"action": "trigger_backup", "params": {"project": pid}})),
        )
        .await;
    assert_eq!(v["result"]["already_queued"], true);

    // set_claiming, by the setting
    t.uok(
        "PUT",
        "/api/scopes/app/settings/pause_all_work",
        Some(json!({"value": true})),
    )
    .await;
    agent.tick().await.unwrap();

    // a failed action is logged as failed
    let (st, _) = t
        .req_as(
            Some(&tok),
            "POST",
            "/api/ops/actions",
            Some(json!({"action": "scale_containers", "params": {"type": "gpu", "limit": 1}})),
        )
        .await;
    assert_eq!(st, 400);

    // the log holds all six, and nothing else
    let log = t.store.ops_actions(100).await.unwrap();
    let mut kinds: Vec<&str> = log.iter().filter_map(|a| a["action"].as_str()).collect();
    kinds.sort();
    kinds.dedup();
    let mut six = kodehub_store::ops::ACTIONS.to_vec();
    six.sort();
    assert_eq!(kinds, six);
    assert!(log
        .iter()
        .any(|a| a["ok"] == false && a["params"]["type"] == "gpu"));
    assert!(log
        .iter()
        .all(|a| a["by"] == "internal/orchestration-agent" && a["at"].is_string()));
    // cluster care queued no agent and called no model
    assert!(t
        .store
        .list_work_items(Some(&pid), None, 50)
        .await
        .unwrap()
        .iter()
        .all(|w| ["coding", "backup"].contains(&w["agent_type"].as_str().unwrap())));
    t.stop().await;
}
