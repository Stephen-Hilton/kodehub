//! Build spec Part B (releases and versions) through the HTTP API and the tool catalogue.
//!
//! Plan step S1 (docs/11-build-spec-audit-and-plan.md), criteria 2, 3, 4, 8, 9 and 10: label
//! fields and ordering of `GET /api/releases`, `label` and `root_hash` never client-written,
//! saved defaults, `verify`, candidate / frozen / hotfix, build targets, and what a release
//! exposes for the later Git sync (label, state, tests and use cases passed, complete).
mod common;

use common::*;
use serde_json::{json, Value};

async fn new_release(t: &TestServer, body: Value) -> Value {
    t.uok("POST", "/api/releases", Some(body)).await
}

async fn labels(t: &TestServer) -> Vec<String> {
    t.ok("GET", "/api/releases", None)
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["label"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn releases_api_labels_order_defaults_and_computed_fields() {
    let t = TestServer::start("b1api").await;
    // a new project has one open release, 0.1.0
    let all = t.ok("GET", "/api/releases", None).await;
    assert_eq!(all.as_array().unwrap().len(), 1);
    let first = &all[0];
    assert_eq!(first["label"], "0.1.0");
    assert_eq!(first["state"], "open");
    assert_eq!(first["current"], true);
    assert_eq!(first["root_hash"].as_str().unwrap().len(), 64);
    let first_key = first["_key"].as_str().unwrap().to_string();

    // no numbers: the previous patch plus one, saved
    let r = new_release(&t, json!({})).await;
    assert_eq!(
        (&r["major"], &r["minor"], &r["patch"]),
        (&json!(0), &json!(1), &json!(1))
    );
    assert_eq!(r["label"], "0.1.1");
    assert_eq!(r["current"], true, "a new release becomes the current one");
    assert_eq!(r["based_on"], first["_id"]);
    // only the minor: patch 0. Then out of order on purpose: 1.2.10 before 1.2.9
    assert_eq!(new_release(&t, json!({"minor": 2})).await["label"], "0.2.0");
    for (body, label) in [
        (json!({"major": 1, "minor": 2, "patch": 10}), "1.2.10"),
        (json!({"major": 1, "minor": 2, "patch": 9}), "1.2.9"),
        (
            json!({"major": 1, "minor": 2, "patch": 3, "prerelease": "beta.1"}),
            "1.2.3-beta.1",
        ),
        (
            json!({"major": 1, "minor": 2, "patch": 3, "build_metadata": "win", "name": "Winter"}),
            "1.2.3+win",
        ),
        (
            json!({"major": 1, "minor": 2, "patch": 2, "prerelease": "b"}),
            "1.2.2-b",
        ),
        (
            json!({"major": 1, "minor": 2, "patch": 2, "prerelease": "a"}),
            "1.2.2-a",
        ),
    ] {
        let r = new_release(&t, body.clone()).await;
        assert_eq!(r["label"], label, "{body}");
    }
    // newest first by semantic-versioning order: numbers as numbers, a pre-release before the
    // plain number, text alphabetically
    assert_eq!(
        labels(&t).await,
        vec![
            "1.2.10",
            "1.2.9",
            "1.2.3+win",
            "1.2.3-beta.1",
            "1.2.2-b",
            "1.2.2-a",
            "0.2.0",
            "0.1.1",
            "0.1.0"
        ]
    );
    // the next default follows the highest release, not the last one created
    assert_eq!(new_release(&t, json!({})).await["label"], "1.2.11");
    // build metadata is ignored when ordering, so `1.2.3+linux` is `1.2.3` again: refused
    let (s, v) = t
        .ui(
            "POST",
            "/api/releases",
            Some(json!({"major": 1, "minor": 2, "patch": 3, "build_metadata": "linux"})),
        )
        .await;
    assert_eq!(s, 409, "{v}");

    // `label` and `root_hash` are computed: a client cannot set them, on create or on patch
    for bad in [
        json!({"label": "9.9.9"}),
        json!({"major": 3, "label": "3.0.0"}),
        json!({"root_hash": "00"}),
        json!({"state": "frozen"}),
        json!({"frozen_at": "2026-01-01T00:00:00Z"}),
    ] {
        let (s, v) = t.ui("POST", "/api/releases", Some(bad.clone())).await;
        assert_eq!(s, 400, "{bad}: {v}");
        let (s, v) = t
            .ui(
                "PATCH",
                &format!("/api/releases/{first_key}"),
                Some(bad.clone()),
            )
            .await;
        assert_eq!(s, 400, "{bad}: {v}");
    }
    let (s, _) = t
        .ui("POST", "/api/releases", Some(json!({"patch": -1})))
        .await;
    assert_eq!(s, 400);
    let (s, _) = t
        .ui(
            "POST",
            "/api/releases",
            Some(json!({"prerelease": "no spaces"})),
        )
        .await;
    assert_eq!(s, 400);
    assert_eq!(
        labels(&t).await.len(),
        10,
        "nothing was created by the refused calls"
    );
    // releases are not writable through the generic node API either
    let (s, _) = t
        .ui(
            "PATCH",
            &format!("/api/nodes/releases/{first_key}"),
            Some(json!({"label": "9.9.9"})),
        )
        .await;
    assert!((400..500).contains(&s), "{s}");
    let (s, _) = t
        .ui(
            "POST",
            "/api/nodes/releases",
            Some(json!({"label": "9.9.9"})),
        )
        .await;
    assert!((400..500).contains(&s), "{s}");
    let (s, _) = t
        .ui(
            "POST",
            "/api/edges/has_release",
            Some(json!({"from": "projects/x", "to": first["_id"]})),
        )
        .await;
    assert!((400..500).contains(&s), "{s}");

    // the first release froze when the next one was opened (one stream, D-142): a frozen
    // release is not relabelled
    let (s, v) = t
        .ui(
            "PATCH",
            &format!("/api/releases/{first_key}"),
            Some(json!({"minor": 0, "patch": 7})),
        )
        .await;
    assert_eq!(s, 409, "{v}");
    assert_eq!(v["kind"], "immutable", "{v}");
    // relabelling an earlier open release (a hotfix of the first): its label is recomputed
    // and no other release's saved numbers move
    let hot = t
        .uok(
            "POST",
            &format!("/api/releases/{first_key}/hotfix"),
            Some(json!({})),
        )
        .await;
    assert_eq!(hot["state"], "open");
    let first_key = hot["_key"].as_str().unwrap().to_string();
    let before = t.ok("GET", "/api/releases", None).await;
    let p = t
        .uok(
            "PATCH",
            &format!("/api/releases/{first_key}"),
            Some(json!({"minor": 0, "patch": 7, "name": "First"})),
        )
        .await;
    assert_eq!(
        (&p["label"], &p["name"], &p["patch"]),
        (&json!("0.0.7"), &json!("First"), &json!(7))
    );
    assert_eq!(
        p["root_hash"], hot["root_hash"],
        "a relabel does not touch the root hash"
    );
    let after = t.ok("GET", "/api/releases", None).await;
    for b in before
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["_key"] != json!(first_key))
    {
        let a = after
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["_key"] == b["_key"])
            .unwrap();
        for k in ["major", "minor", "patch", "label"] {
            assert_eq!(a[k], b[k], "{k} of {}", b["_key"]);
        }
    }
    assert_eq!(labels(&t).await.last().map(String::as_str), Some("0.0.7"));
    // a release is addressed by key or by label
    let by_label = t.ok("GET", "/api/releases/1.2.3", None).await;
    assert_eq!(by_label["label"], "1.2.3+win");
    assert_eq!(by_label["name"], "Winter");
    let (s, _) = t.req("GET", "/api/releases/7.7.7", None).await;
    assert_eq!(s, 404);

    // the same through the tool catalogue (MCP and CLI are generated from it)
    let tools = kodehub_core::tools::catalog();
    for name in [
        "list_releases",
        "get_release",
        "new_release",
        "freeze_release",
        "verify_release",
    ] {
        let def = tools
            .iter()
            .find(|d| d.name == name)
            .unwrap_or_else(|| panic!("tool {name}"));
        assert!(
            def.path.starts_with("/api/releases"),
            "{name}: {}",
            def.path
        );
    }
    let new = tools.iter().find(|d| d.name == "new_release").unwrap();
    for f in [
        "major",
        "minor",
        "patch",
        "prerelease",
        "build_metadata",
        "name",
    ] {
        assert!(
            new.input_schema["properties"].get(f).is_some(),
            "new_release takes `{f}`"
        );
    }
    assert!(
        new.input_schema["properties"].get("label").is_none(),
        "the label is never an input"
    );
    let get = tools.iter().find(|d| d.name == "get_release").unwrap();
    let (m, path, body) = kodehub_core::tools::to_request(get, &json!({"release": "0.2.0"}));
    assert_eq!(
        (m.as_str(), path.as_str(), body),
        ("GET", "/api/releases/0.2.0", None)
    );
    t.stop().await;
}

/// Record a formal pass for every test of the current release.
async fn pass_all(t: &TestServer, platform: Option<&str>) {
    let g = t.store.load_code_graph().await.unwrap();
    for sym in g.symbols.values() {
        if sym.kind != kodehub_core::model::Kind::Test {
            continue;
        }
        let mut doc = json!({"test": sym.id, "test_version": sym.version,
                             "closure_hash": g.closure_hash(&sym.id).unwrap(),
                             "status": "pass", "formal": true, "output": "ok"});
        if let Some(p) = platform {
            doc["platform"] = json!(p);
        }
        t.store.record_test_log(doc, None).await.unwrap();
    }
}

#[tokio::test]
async fn a_release_exposes_label_state_and_whether_everything_passed() {
    let t = TestServer::start("b1sync").await;
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let all = t.ok("GET", "/api/releases", None).await;
    let key = all[0]["_key"].as_str().unwrap().to_string();
    let id = all[0]["_id"].as_str().unwrap().to_string();
    // by label, which must lead to the same release as its key
    async fn get(t: &TestServer) -> Value {
        t.ok("GET", "/api/releases/0.1.0", None).await
    }
    assert_eq!(get(&t).await["_key"], json!(key));

    // what the Git sync will read: label, state, tests_passed, use_cases_passed, complete
    let r = get(&t).await;
    for k in [
        "label",
        "state",
        "tests_passed",
        "use_cases_passed",
        "complete",
        "candidate",
        "root_hash",
    ] {
        assert!(
            r.get(k).is_some_and(|v| !v.is_null()),
            "GET /api/releases/{{key}} returns `{k}`: {r}"
        );
    }
    assert_eq!(
        (&r["label"], &r["state"]),
        (&json!("0.1.0"), &json!("open"))
    );
    // open and not all tests passed: the candidate release
    assert_eq!(
        (&r["tests_passed"], &r["candidate"], &r["complete"]),
        (&json!(false), &json!(true), &json!(false))
    );
    assert_eq!(r["tests"], 9);
    assert_eq!(r["tests_not_passed"].as_array().unwrap().len(), 9);

    // the root hash can be recomputed from the tree by anyone with read access
    let v = t
        .ok("GET", &format!("/api/releases/{key}/verify"), None)
        .await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["computed"], r["root_hash"]);
    assert_eq!(v["root_hash"], r["root_hash"]);
    assert!(v["versions"].as_u64().unwrap() > 20);
    assert_eq!(v["mismatches"], json!([]));

    // all tests pass: no longer a candidate; with no build targets, complete
    pass_all(&t, None).await;
    let r = get(&t).await;
    assert_eq!(
        (
            &r["tests_passed"],
            &r["use_cases_passed"],
            &r["candidate"],
            &r["complete"]
        ),
        (&json!(true), &json!(true), &json!(false), &json!(true)),
        "{r}"
    );
    assert_eq!(
        r["state"], "open",
        "candidate is not a stored state: open stays open"
    );

    // build targets: a container declares them, its components inherit, the API says from where
    let container = t.q("containers/auth-service");
    let component = t.q("components/password-hashing");
    let set = t
        .uok(
            "PUT",
            "/api/build-targets",
            Some(json!({"node": container, "build_targets": ["linux", "Windows"]})),
        )
        .await;
    assert_eq!(set["build_targets"], json!(["linux", "windows"]));
    let eff = t
        .ok("GET", &format!("/api/build-targets?node={component}"), None)
        .await;
    assert_eq!(eff["build_targets"], json!(["linux", "windows"]));
    assert_eq!(
        (&eff["inherited"], &eff["source"]),
        (&json!(true), &json!(container))
    );
    let (s, _) = t
        .ui(
            "PUT",
            "/api/build-targets",
            Some(json!({"node": container, "build_targets": "linux"})),
        )
        .await;
    assert_eq!(s, 400);
    // a remote agent may read them but never set them (builds are not a remote agent's, D-061)
    let (s, _) = t
        .req(
            "PUT",
            "/api/build-targets",
            Some(json!({"node": container, "build_targets": []})),
        )
        .await;
    assert_eq!(s, 403);
    // the release is now incomplete: two components × two declared targets, none built
    let r = get(&t).await;
    assert_eq!(r["tests_passed"], true);
    assert_eq!(r["complete"], false, "{r}");
    let rows = r["build_targets"].as_array().unwrap();
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(rows
        .iter()
        .all(|x| x["ok"] == false && x["inherited"] == true));
    // back to no targets: complete again
    t.uok(
        "PUT",
        "/api/build-targets",
        Some(json!({"node": container, "build_targets": null})),
    )
    .await;
    assert_eq!(get(&t).await["complete"], true);

    // freezing on the first deployment beyond the lowest environment still holds
    for (env, state) in [("dev", "open"), ("test", "frozen")] {
        let d = t
            .uok(
                "POST",
                "/api/deployments",
                Some(json!({"release": "0.1.0", "environment": env})),
            )
            .await;
        assert_eq!(d["deployed"], true, "{d}");
        assert_eq!(get(&t).await["state"], state, "after {env}");
    }
    let frozen = get(&t).await;
    assert!(frozen["frozen_at"].is_string());
    assert_eq!(frozen["candidate"], false);
    assert_eq!(frozen["running_in"], json!(["dev", "test"]));
    // a frozen release refuses edits
    let (s, v) = t
        .ui(
            "PATCH",
            &format!("/api/releases/{key}"),
            Some(json!({"name": "late"})),
        )
        .await;
    assert_eq!(s, 409, "{v}");
    assert_eq!(v["kind"], "immutable");
    // the stream moved on: 0.1.1 is open and current, based on the frozen release
    let next = t.ok("GET", "/api/releases/0.1.1", None).await;
    assert_eq!(
        (&next["state"], &next["current"], &next["based_on"]),
        (&json!("open"), &json!(true), &json!(id))
    );
    assert_eq!(
        next["root_hash"], frozen["root_hash"],
        "identical trees, equal root hashes"
    );
    // a hotfix is a new release based on the frozen one
    let hot = t
        .uok(
            "POST",
            "/api/releases/0.1.0/hotfix",
            Some(json!({"name": "login fix"})),
        )
        .await;
    assert_eq!(
        (&hot["label"], &hot["state"], &hot["based_on"]),
        (&json!("0.1.2"), &json!("open"), &json!(id))
    );
    assert_eq!(hot["hotfix_of"], json!(id));
    assert_eq!(hot["name"], "login fix");
    assert_eq!(labels(&t).await, vec!["0.1.2", "0.1.1", "0.1.0"]);
    // deployments name the release by label
    let deps = t.ok("GET", "/api/deployments", None).await;
    assert!(deps
        .as_array()
        .unwrap()
        .iter()
        .all(|d| d["release"] == json!(id) && d["release_label"] == "0.1.0"));
    // the map says which release it shows, by label
    let map = t.ok("GET", "/api/map", None).await;
    assert_eq!(map["release"]["label"], "0.1.1");
    t.stop().await;
}
