//! Build step S9, criteria 5 and 7 (build spec A6, F-1, F-5): `hosted-ops` switches Core,
//! Testing, Build and release, Agents by role and Everything, and the standard bundles, and
//! refuses anything else; usage is metered per module; at the budget cap new claims stop and
//! running agents finish.
#[path = "../../kodehub-server/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::{json, Value};

/// Run the program as an operator would.
fn ops(t: &TestServer, args: &[&str]) -> (bool, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hosted-ops"))
        .args(args)
        .env("KODEHUB_HUB_URL", &t.url)
        .env("KODEHUB_OPS_TOKEN", &t.session)
        .output()
        .unwrap();
    (
        out.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

async fn queue(t: &TestServer, agent_type: &str) -> String {
    let pid = t.store.project_id().unwrap();
    let w = t
        .store
        .enqueue(&kodehub_store::queue::NewWorkItem {
            project: pid.clone(),
            agent_type: agent_type.into(),
            kind: "work".into(),
            target: Some(kodehub_store::c4::project_node_of(&pid)),
            requested_by: Some("users/tester".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    w["_key"].as_str().unwrap().to_string()
}

/// The kinds of work the installation's own dispatchers would take now, one item of each
/// kind being queued.
async fn hub_takes(t: &TestServer) -> Vec<String> {
    let mut out = Vec::new();
    for ty in [
        "test_run",
        "build",
        "backup",
        "planning",
        "architect",
        "coding",
        "test_author",
        "design",
        "documentation",
        "review",
        "security",
    ] {
        if let Some(w) = t
            .store
            .claim_next("hub", &[ty.to_string()], 600)
            .await
            .unwrap()
        {
            // put it back for the next look
            t.store
                .release_work_item(w["_key"].as_str().unwrap(), "hub", &[])
                .await
                .unwrap();
            out.push(ty.to_string());
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn modules_and_bundles_switch_what_kodehub_runs_and_anything_else_is_refused() {
    let t = TestServer::start_with("s9mods", |st, _| st.dispatch = false).await;
    let pid = t.store.project_id().unwrap();
    let scope = format!("project:{pid}");
    for ty in [
        "test_run",
        "build",
        "backup",
        "planning",
        "architect",
        "coding",
        "test_author",
        "design",
        "documentation",
        "review",
        "security",
    ] {
        queue(&t, ty).await;
    }
    let all = [
        "test_run",
        "build",
        "backup",
        "planning",
        "architect",
        "coding",
        "test_author",
        "design",
        "documentation",
        "review",
        "security",
    ];
    // never switched: the installation runs everything (Local)
    assert_eq!(hub_takes(&t).await, all);
    let (ok, out) = ops(&t, &["show", "--scope", &scope]);
    assert!(ok && out.contains("nothing chosen here"), "{out}");

    for (args, takes, says) in [
        // Core alone: the customer brings agents, tests and builds; the core keeps its backups
        (
            vec!["--bundle", "core"],
            vec!["backup"],
            "core (bundle core)",
        ),
        (
            vec!["--modules", "core,testing"],
            vec!["test_run", "backup", "test_author", "security"],
            "core, testing (bundle core_and_testing)",
        ),
        (
            vec!["--modules", "core,build_release"],
            vec!["build", "backup"],
            "core, build_release (outside the standard bundles)",
        ),
        (
            vec!["--bundle", "core_testing_and_build"],
            vec!["test_run", "build", "backup", "test_author", "security"],
            "core, testing, build_release (bundle core_testing_and_build)",
        ),
        (
            vec!["--modules", "core,agents:coding+review"],
            vec!["backup", "coding", "review"],
            "core, agents:coding+review (outside the standard bundles)",
        ),
        (
            vec!["--modules", "testing,agents:planning"],
            vec!["test_run", "backup", "planning", "test_author", "security"],
            "core, testing, agents:planning",
        ),
        (
            vec!["--modules", "everything"],
            all.to_vec(),
            "core, everything (bundle everything)",
        ),
        (
            vec!["--bundle", "everything"],
            all.to_vec(),
            "core, everything (bundle everything)",
        ),
    ] {
        let mut a = vec!["apply", "--scope", &scope];
        a.extend(args.iter());
        let (ok, out) = ops(&t, &a);
        assert!(ok, "{a:?}: {out}");
        assert!(out.contains(says), "{a:?}: {out}");
        assert_eq!(hub_takes(&t).await, takes, "{a:?}");
        let (ok, shown) = ops(&t, &["show", "--scope", &scope]);
        assert!(ok && shown.contains(says), "{shown}");
    }

    // not on the menu: refused, and nothing changes
    ops(&t, &["apply", "--scope", &scope, "--bundle", "core"]);
    for wrong in [
        vec!["--modules", "marketplace"],
        vec!["--modules", "core,gpu"],
        vec!["--modules", "agents:sysadmin"],
        vec!["--modules", "agents:custom:policy"],
        vec!["--modules", "agents"],
        vec!["--bundle", "enterprise"],
        vec!["--bundle", "core", "--modules", "testing"],
        vec![],
    ] {
        let mut a = vec!["apply", "--scope", &scope];
        a.extend(wrong.iter());
        let (ok, out) = ops(&t, &a);
        assert!(!ok, "{a:?} was accepted: {out}");
    }
    assert_eq!(hub_takes(&t).await, ["backup"]);
    // the hub itself refuses a value that is not the menu's, whoever sends it
    let (s, v) = t
        .ui(
            "PUT",
            &format!("/api/scopes/{scope}/settings/hub_runs"),
            Some(json!({"value": {"agent_roles": ["sysadmin"]}})),
        )
        .await;
    assert_eq!(s, 400, "{v}");

    // a module moves work, not rules (F-2): with only the core hosted the work is still in
    // the one queue, and the customer's own agent sees it there
    let next = t
        .ok("GET", "/api/workflow/next?agent_type=coding", None)
        .await;
    assert_eq!(next["work_item"]["agent_type"], "coding", "{next}");
    // the menu is printed without a hub
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hosted-ops"))
        .arg("modules")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    for name in [
        "core",
        "testing",
        "build_release",
        "agents",
        "everything",
        "core_and_testing",
        "core_testing_and_build",
        "security",
    ] {
        assert!(text.contains(name), "{name}: {text}");
    }
    // the operator's access is required, and is never echoed
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hosted-ops"))
        .args(["show"])
        .env("KODEHUB_HUB_URL", &t.url)
        .env_remove("KODEHUB_OPS_TOKEN")
        .output()
        .unwrap();
    assert!(!out.status.success());
    t.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn usage_is_metered_per_module_and_the_budget_cap_stops_new_claims() {
    let t = TestServer::start_with("s9meter", |st, _| st.dispatch = false).await;
    let pid = t.store.project_id().unwrap();
    let scope = format!("project:{pid}");
    let (ok, out) = ops(
        &t,
        &[
            "apply",
            "--scope",
            &scope,
            "--bundle",
            "everything",
            "--budget-usd",
            "1",
        ],
    );
    assert!(ok, "{out}");
    for ty in ["test_run", "build", "coding", "coding", "coding", "review"] {
        queue(&t, ty).await;
    }
    // the installation runs a test run and a build: their compute is metered by module
    for ty in ["test_run", "build"] {
        let w = t
            .store
            .claim_next("hub", &[ty.to_string()], 600)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(w["hub_run"], true);
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        t.store
            .complete_work_item(w["_key"].as_str().unwrap(), "hub", json!("ran"), json!({}))
            .await
            .unwrap();
    }
    // two agents are at work, and their model calls are metered under Agents, by role
    let a = t
        .store
        .claim_next("hub", &["coding".into()], 600)
        .await
        .unwrap()
        .unwrap();
    let b = t
        .store
        .claim_next("hub", &["review".into()], 600)
        .await
        .unwrap()
        .unwrap();
    t.store
        .record_usage(
            &pid,
            a["_key"].as_str(),
            "coding",
            "claude-sonnet-5-5",
            100_000,
            10_000,
        )
        .await
        .unwrap();
    t.store
        .record_usage(
            &pid,
            b["_key"].as_str(),
            "review",
            "claude-sonnet-5-5",
            50_000,
            1_000,
        )
        .await
        .unwrap();

    let m = t.uok("GET", "/api/usage", None).await;
    assert_eq!(m["by_module"]["testing"]["runs"], 1, "{m}");
    assert_eq!(m["by_module"]["build_release"]["runs"], 1, "{m}");
    assert!(m["by_module"]["testing"]["compute_secs"].as_f64().unwrap() > 0.0);
    assert_eq!(m["by_module"]["agents"]["calls"], 2);
    assert_eq!(m["by_module"]["agents"]["input_tokens"], 150_000);
    let roles: Vec<&str> = m["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["role"].as_str())
        .collect();
    assert_eq!(roles, ["coding", "review"]);
    assert_eq!(m["at_budget"], false);
    assert_eq!(m["budget_usd"], 1.0);
    let (ok, out) = ops(&t, &["usage", "--project", &pid]);
    assert!(ok, "{out}");
    let line = |module: &str| {
        out.lines()
            .find(|l| l.starts_with(module))
            .unwrap_or_else(|| panic!("{out}"))
            .to_string()
    };
    assert!(line("testing").contains(" 1 runs"), "{out}");
    assert!(line("build_release").contains(" 1 runs"), "{out}");
    assert!(line("agents").contains(" 2 model calls"), "{out}");
    assert!(
        out.contains("budget 1.00 USD") && !out.contains("reached"),
        "{out}"
    );

    // the cap is reached while both agents are still at work
    t.store
        .record_usage(
            &pid,
            a["_key"].as_str(),
            "coding",
            "claude-sonnet-5-5",
            200_000,
            10_000,
        )
        .await
        .unwrap();
    let m = t.uok("GET", "/api/usage", None).await;
    assert_eq!(m["at_budget"], true, "{m}");
    // new claims stop: the installation's own, a customer's worker's, a customer's agent's
    for ty in ["coding", "test_run", "build", "review"] {
        queue(&t, ty).await;
        assert!(
            t.store
                .claim_next("hub", &[ty.to_string()], 600)
                .await
                .unwrap()
                .is_none(),
            "{ty}"
        );
    }
    let next = t.ok("GET", "/api/workflow/next", None).await;
    assert!(next["work_item"].is_null(), "{next}");
    let st = t
        .uok("GET", &format!("/api/ops/status?project={pid}"), None)
        .await;
    assert_eq!(st["project"]["claiming"], "stopped");
    assert!(
        st["project"]["why"].as_str().unwrap().contains("budget"),
        "{st}"
    );
    // running agents finish: their leases renew and their work is accepted
    for (w, owner) in [(&a, "hub"), (&b, "hub")] {
        let key = w["_key"].as_str().unwrap();
        assert!(t.store.heartbeat(key, owner, 600).await.unwrap());
        let done = t
            .store
            .complete_work_item(key, owner, json!("finished"), json!({}))
            .await
            .unwrap();
        assert_eq!(done["state"], "done");
    }
    let (_, out) = ops(&t, &["usage", "--project", &pid]);
    assert!(
        out.contains("reached: no new work is claimed; running work finishes"),
        "{out}"
    );

    // more budget: work is claimed again
    let (ok, out) = ops(&t, &["budget", "--scope", &scope, "--usd", "50"]);
    assert!(ok, "{out}");
    assert!(t
        .store
        .claim_next("hub", &["coding".into()], 600)
        .await
        .unwrap()
        .is_some());
    let (ok, _) = ops(&t, &["budget", "--scope", &scope, "--usd", "-3"]);
    assert!(!ok);

    // the model for a role is the customer's choice (F-3)
    let (ok, out) = ops(
        &t,
        &[
            "model",
            "--project",
            &pid,
            "--role",
            "review",
            "--model",
            "claude-haiku-4-5",
        ],
    );
    assert!(ok, "{out}");
    let types = t.uok("GET", "/api/agent-types", None).await;
    let review: &Value = types["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "review")
        .unwrap();
    assert_eq!(review["model"], "claude-haiku-4-5");
    let (ok, _) = ops(
        &t,
        &[
            "model",
            "--project",
            &pid,
            "--role",
            "sysadmin",
            "--model",
            "x",
        ],
    );
    assert!(!ok);

    // …and so is the compute each role runs with: a named level, or any amounts (F-3)
    assert_eq!(t.store.agent_compute(&pid, "coding").await.unwrap(), None);
    let (ok, out) = ops(
        &t,
        &[
            "compute",
            "--project",
            &pid,
            "--role",
            "coding",
            "--level",
            "large",
        ],
    );
    assert!(ok, "{out}");
    let (ok, out) = ops(
        &t,
        &[
            "compute",
            "--project",
            &pid,
            "--role",
            "review",
            "--cpu",
            "3",
            "--memory",
            "6Gi",
        ],
    );
    assert!(ok, "{out}");
    let (ok, out) = ops(
        &t,
        &[
            "compute",
            "--project",
            &pid,
            "--role",
            "default",
            "--level",
            "small",
        ],
    );
    assert!(ok, "{out}");
    assert_eq!(
        t.store.agent_compute(&pid, "coding").await.unwrap(),
        Some(json!({"requests": {"cpu": "2", "memory": "4Gi"},
                    "limits": {"cpu": "2", "memory": "4Gi"}}))
    );
    assert_eq!(
        t.store
            .agent_compute(&pid, "review")
            .await
            .unwrap()
            .unwrap()["limits"],
        json!({"cpu": "3", "memory": "6Gi"})
    );
    // a role with no level of its own takes the default level
    assert_eq!(
        t.store
            .agent_compute(&pid, "planning")
            .await
            .unwrap()
            .unwrap()["requests"],
        json!({"cpu": "500m", "memory": "512Mi"})
    );
    // back to the default; a level that does not exist and a role that is not one are refused
    let (ok, out) = ops(
        &t,
        &[
            "compute",
            "--project",
            &pid,
            "--role",
            "coding",
            "--level",
            "none",
        ],
    );
    assert!(ok, "{out}");
    assert_eq!(
        t.store
            .agent_compute(&pid, "coding")
            .await
            .unwrap()
            .unwrap()["requests"]["cpu"],
        "500m"
    );
    for bad in [
        vec![
            "compute",
            "--project",
            &pid,
            "--role",
            "coding",
            "--level",
            "enormous",
        ],
        vec![
            "compute",
            "--project",
            &pid,
            "--role",
            "sysadmin",
            "--level",
            "large",
        ],
        vec![
            "compute",
            "--project",
            &pid,
            "--role",
            "coding",
            "--cpu",
            "2",
        ],
    ] {
        let (ok, out) = ops(&t, &bad);
        assert!(!ok, "{bad:?}: {out}");
    }
    t.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_keeps_the_hub_in_step_with_the_hosted_modules_settings() {
    let t = TestServer::start_with("s9serve", |st, _| st.dispatch = false).await;
    let dir =
        std::env::temp_dir().join(format!("hosted-modules-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("modules"), "core\n").unwrap();
    queue(&t, "coding").await;
    queue(&t, "test_run").await;
    let d = dir.to_string_lossy().to_string();
    let (ok, out) = ops(&t, &["serve", "--dir", &d, "--once"]);
    assert!(ok && out.contains("app: core (bundle core)"), "{out}");
    assert!(
        hub_takes(&t).await.is_empty(),
        "the core alone: the customer's side does the work"
    );
    // the checked-in ConfigMap of the hosted layer says the same thing
    let manifest =
        std::fs::read_to_string(repo().join("deploy/k8s/hosted/00-hosted-modules.yaml")).unwrap();
    assert!(manifest.contains("modules: \"core\""), "{manifest}");
    std::fs::write(dir.join("modules"), "core,testing").unwrap();
    std::fs::write(dir.join("budget_usd"), "250").unwrap();
    let (ok, out) = ops(&t, &["serve", "--dir", &d, "--once"]);
    assert!(ok, "{out}");
    assert_eq!(hub_takes(&t).await, ["test_run"]);
    let app = t.uok("GET", "/api/scopes/app/settings", None).await;
    assert_eq!(app["stored"]["budget_usd"], 250.0);
    std::fs::write(dir.join("modules"), "core,blockchain").unwrap();
    let (ok, out) = ops(&t, &["serve", "--dir", &d, "--once"]);
    assert!(!ok && out.contains("not a module"), "{out}");
    assert_eq!(
        hub_takes(&t).await,
        ["test_run"],
        "an unknown module changes nothing"
    );
    std::fs::remove_dir_all(&dir).unwrap();
    t.stop().await;
}
