//! The timeline through the HTTP API (D-186): the map at any time, and restoring from it, in a
//! project with nothing but its first open release.
mod common;

use common::*;
use serde_json::{json, Value};

fn node<'a>(map: &'a Value, label: &str) -> Option<&'a Value> {
    map["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["label"] == label)
}

async fn now() -> String {
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    let t = kodehub_core::model::now_iso();
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    t
}

#[tokio::test]
async fn the_map_at_any_time_and_back() {
    let t = TestServer::start("timeline").await;
    let add = |level: &str, name: &str, parent: Value| {
        t.uok(
            "POST",
            "/api/design/nodes",
            Some(json!({"level": level, "name": name, "parent": parent})),
        )
    };
    let empty = now().await;
    let ctx = add("context", "Billing", Value::Null).await;
    let con = add("container", "api", ctx["id"].clone()).await;
    let comp = add("component", "invoices", con["id"].clone()).await;
    let full = now().await;
    let releases = t.ok("GET", "/api/releases", None).await;
    assert_eq!(releases.as_array().unwrap().len(), 1);

    t.uok(
        "POST",
        "/api/design/nodes/expire",
        Some(json!({"id": con["id"]})),
    )
    .await;
    let live = t.ok("GET", "/api/map", None).await;
    assert!(node(&live, "Billing").is_some());
    assert!(node(&live, "api").is_none() && node(&live, "invoices").is_none());

    // then: everything; before: nothing. The same time in another zone is the same time
    let old = t.ok("GET", &format!("/api/map?at={full}"), None).await;
    for l in ["Billing", "api", "invoices"] {
        assert!(node(&old, l).is_some(), "{l}");
    }
    assert_eq!(node(&old, "api").unwrap()["gone"], true);
    assert_eq!(node(&old, "Billing").unwrap()["gone"], false);
    assert_eq!(old["moment"]["at"], json!(full));
    assert_eq!(old["release"]["current"], false);
    let before = t.ok("GET", &format!("/api/map?at={empty}"), None).await;
    assert_eq!(before["nodes"], json!([]));

    let line = t.ok("GET", "/api/timeline", None).await;
    assert!(line["start"].as_str().unwrap() <= empty.as_str());
    let notes: Vec<&str> = line["moments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["note"].as_str())
        .collect();
    assert!(notes.contains(&"Expired api"), "{notes:?}");

    let r = t
        .uok(
            "POST",
            "/api/design/nodes/restore",
            Some(json!({"id": con["id"], "at": full})),
        )
        .await;
    assert_eq!(r["restored"], 2);
    let live = t.ok("GET", "/api/map", None).await;
    assert_eq!(node(&live, "api").unwrap()["parent"], ctx["id"]);
    assert_eq!(node(&live, "invoices").unwrap()["parent"], con["id"]);
    assert!(node(&live, "invoices").unwrap()["expired_at"].is_null());
    let _ = comp;
}
