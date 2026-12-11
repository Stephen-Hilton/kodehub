//! Spec §11.4–11.5, as the build spec changed them (O-2, O-12; decisions.md D-125): cluster
//! care sleeps when all is well and is rules, never a model: work held back by a cap queues
//! no agent to "tune" the caps. A test budget too small for the default cadence stretches
//! the tiers while the daily project run is kept.
mod common;

use common::*;
use kodehub_agents::EngineOptions;
use kodehub_server::ops::OrchestrationAgent;
use serde_json::json;

#[tokio::test]
async fn cluster_care_is_rules_and_budget_thins_the_cadence() {
    let t = TestServer::start_with("s11sys", |st, _| {
        st.dispatch = false;
        kodehub_server::install_agents(st, "http://127.0.0.1:1", EngineOptions::default());
    })
    .await;
    let o = OrchestrationAgent::new(
        &t.url,
        &kodehub_server::auth::orchestration_token().unwrap(),
    );
    let pid = t.store.project_id().unwrap();
    // all is well: back to sleep
    assert!(o.tick().await.unwrap().is_empty());
    // coding work held back by a cap of 0: a person set that cap, and it stays. No agent is
    // queued to second-guess it, and there is no `sysadmin` agent type to queue
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/agent_caps"),
        Some(json!({"value": {"coding": 0}})),
    )
    .await;
    for i in 0..3 {
        // queued by a person: an agent must name acceptance tests (H-6, D-098)
        t.uok("POST", "/api/work-items", Some(json!({"agent_type": "coding", "kind": "implement", "target": format!("symbols/s{i}")}))).await;
    }
    assert!(o.tick().await.unwrap().is_empty());
    let items = t.store.list_work_items(Some(&pid), None, 50).await.unwrap();
    assert_eq!(items.len(), 3);
    assert!(items.iter().all(|w| w["agent_type"] == "coding"));
    let (s, v) = t
        .ui(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "sysadmin", "kind": "tune_caps"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    let app = t.uok("GET", "/api/scopes/app/settings", None).await;
    assert!(app["stored"]["agent_caps"].is_null(), "{app}");

    // a tiny test budget stretches the tiers, never the daily run
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    t.ok("POST", "/api/tests/run", None).await;
    std::env::set_var("KODEHUB_CLUSTER_CPUS", "1");
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/test_budget_pct"),
        Some(json!({"value": 0.001})),
    )
    .await;
    let scheds = t.ok("POST", "/api/schedules/replan", None).await;
    let comp = scheds
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["level"] == "component")
        .expect("a component schedule");
    assert!(comp["interval_secs"].as_i64().unwrap() > 7200, "{comp}");
    let daily = scheds
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["target"] == "project")
        .unwrap();
    assert_eq!(daily["interval_secs"], 86400);
    t.stop().await;
}
