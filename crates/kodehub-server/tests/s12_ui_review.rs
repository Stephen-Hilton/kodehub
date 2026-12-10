//! UI review of Dec 1, 2026 (D-065): a person builds the Design graph directly (nodes, design
//! relationships, use cases beside the node they exercise), and a new project starts no agents
//! until a person starts the build.
mod common;

use common::*;
use serde_json::{json, Value};

#[tokio::test]
async fn design_graph_editing_and_explicit_kickoff() {
    let t = TestServer::start("s12").await;
    let p = t
        .uok(
            "POST",
            "/api/projects",
            Some(json!({"name": "Shop", "contexts": ["Web System"]})),
        )
        .await;
    let pid = p["id"].as_str().unwrap().to_string();
    assert!(
        p["kickoff"].is_null(),
        "creating a project starts no agents"
    );
    let q = |path: &str| {
        format!(
            "{path}{}project={pid}",
            if path.contains('?') { "&" } else { "?" }
        )
    };

    // nodes a person adds are placed at once (no approval), each inside the right parent
    let ctx = t
        .uok(
            "POST",
            &q("/api/design/nodes"),
            Some(json!({"level": "context", "name": "Payments"})),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let ctr = t
        .uok(
            "POST",
            &q("/api/design/nodes"),
            Some(json!({"level": "container", "name": "Ledger", "parent": ctx})),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (s, _) = t
        .ui(
            "POST",
            &q("/api/design/nodes"),
            Some(json!({"level": "component", "name": "Bad", "parent": ctx})),
        )
        .await;
    assert_eq!(s, 400, "a component goes inside a container");
    let (s, _) = t
        .ui(
            "POST",
            &q("/api/design/nodes"),
            Some(json!({"level": "code", "name": "f", "parent": ctr})),
        )
        .await;
    assert_eq!(s, 400, "code is written by agents");
    assert_eq!(
        t.ok("GET", &q("/api/approvals"), None)
            .await
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // a design relationship and a use case on the container
    let web = format!("contexts/{}", pid_key(&pid, "web-system"));
    t.uok(
        "POST",
        &q("/api/edges/interacts_with"),
        Some(json!({"from": ctr, "to": web, "data": {"label": "records payments for"}})),
    )
    .await;
    let uc = t
        .ok(
            "POST",
            &q("/api/use-cases"),
            Some(json!({"name": "pays for a basket", "description": "a receipt", "nodes": [ctr]})),
        )
        .await;
    assert_eq!(uc["nodes"], json!([ctr]));

    let map = t.ok("GET", &q("/api/map"), None).await;
    let nodes = map["nodes"].as_array().unwrap();
    let find = |id: &str| nodes.iter().find(|n| n["id"] == id).cloned();
    assert_eq!(
        find(&ctr).unwrap()["parent"],
        json!(ctx),
        "placed in its context"
    );
    let ucn: Value = nodes
        .iter()
        .find(|n| n["level"] == "use_case")
        .cloned()
        .expect("the use case is on the Design graph");
    assert_eq!(
        ucn["parent"],
        json!(ctr),
        "drawn inside the node it exercises"
    );
    let edges = map["edges"].as_array().unwrap();
    assert!(edges.iter().any(|e| e["kind"] == "interacts_with"
        && e["source"] == ctr
        && e["target"] == web
        && e["label"] == "records payments for"));
    assert!(edges.iter().any(|e| e["kind"] == "exercises"));

    // removing the relationship
    t.uok(
        "DELETE",
        &q(&format!("/api/edges/interacts_with?from={ctr}&to={web}")),
        None,
    )
    .await;
    let map = t.ok("GET", &q("/api/map"), None).await;
    assert!(!map["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["kind"] == "interacts_with"));

    // the build starts when a person says so, once: architect, then a planner per context
    let k = t
        .uok("POST", &format!("/api/projects/{pid}/kickoff"), None)
        .await;
    assert_eq!(k["contexts"].as_array().unwrap().len(), 2);
    assert_eq!(k["kickoff"].as_array().unwrap().len(), 3);
    let (s, _) = t
        .ui("POST", &format!("/api/projects/{pid}/kickoff"), None)
        .await;
    assert_eq!(s, 409);

    // the engagement setting is gone; the cadence is validated
    let (s, _) = t
        .ui(
            "PUT",
            &format!("/api/scopes/project:{pid}/settings/test_cadence"),
            Some(json!({"value": {"component_hours": 0}})),
        )
        .await;
    assert_eq!(s, 400);
    let st = t
        .uok("GET", &format!("/api/scopes/project:{pid}/settings"), None)
        .await;
    assert!(st["resolved"].get("human_engagement").is_none());
    assert_eq!(st["resolved"]["kickoff"]["value"], json!(false));
    t.stop().await;
}

/// Node keys carry the project prefix (`<project>.<local>`).
fn pid_key(pid: &str, local: &str) -> String {
    format!("{pid}.{local}")
}
