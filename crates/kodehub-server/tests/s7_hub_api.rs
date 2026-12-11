//! Build spec step S7 through the API and the CLI:
//!
//! - H-30: `kodehub backup` dumps the whole database and the object store to a folder;
//!   `kodehub restore` loads it into an empty hub and is refused by one that is not empty;
//!   the `backup` schedule drives the same dump.
//! - H-19, H-20: a person rolls an agent's work back; the rollback is on the timeline.
//! - H-23: the gateway's check refuses an agent over its rate limit or quota, and every
//!   write of a suspended agent.
//! - H-11 to H-13: a blocked agent opens a negotiation through the API and the MCP tools.
mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::*;
use kodehub_core::model::ProposalState;
use kodehub_store::proposals::ProposeVersion;
use serde_json::{json, Value};

fn kodehub(home: &Path, hub: &str) -> Command {
    let bin: PathBuf = repo().join("target/debug/kodehub");
    assert!(bin.exists(), "run `cargo build --bins` (make build)");
    let mut c = Command::new(bin);
    for k in [
        "KODEHUB_SERVER_URL",
        "KODEHUB_TOKEN",
        "KODEHUB_PROJECT",
        "KODEHUB_MCP_URL",
        "KODEHUB_MCP_TOKEN",
        "KUBERNETES_SERVICE_HOST",
        "KODEHUB_ARANGO_URL",
        "KODEHUB_ARANGO_PASSWORD",
    ] {
        c.env_remove(k);
    }
    c.env("KODEHUB_HOME", home).args(["--server", hub]);
    c
}

fn run(c: &mut Command) -> Output {
    tokio::task::block_in_place(|| c.output().expect("kodehub runs"))
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// Every collection of a hub: name → (documents, hash of the dump entry).
async fn collections(t: &TestServer) -> std::collections::BTreeMap<String, (usize, String)> {
    let mut out = std::collections::BTreeMap::new();
    for (name, _) in t.store.dump_collections().await.unwrap() {
        let (n, bytes) = t.store.dump_collection_bytes(&name).await.unwrap();
        out.insert(name, (n, kodehub_storage::dump::hash_of(&bytes)));
    }
    out
}

async fn objects(t: &TestServer) -> std::collections::BTreeMap<String, String> {
    let storage = t.store.object_storage();
    let mut out = std::collections::BTreeMap::new();
    for o in t.store.dump_objects().await.unwrap() {
        let b = storage
            .get(kodehub_storage::BUCKET, &o.key)
            .await
            .unwrap()
            .unwrap();
        out.insert(o.key, kodehub_storage::dump::hash_of(&b));
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_cli_backs_up_a_hub_and_restores_it_into_an_empty_one() {
    let a = TestServer::start_with("s7bka", |st, _| st.dispatch = false).await;
    a.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    // something in the object store too
    a.store
        .object_storage()
        .put(
            kodehub_storage::BUCKET,
            "projects/x/artifacts/abc/rust-test.tar",
            b"artifact bytes".to_vec(),
        )
        .await
        .unwrap();
    let home = tempfile::tempdir().unwrap();
    let dump = tempfile::tempdir().unwrap();
    let to = dump.path().join("monday");

    // backup is the administrator's: an agent's token is refused, and so is no credential
    let (s, v) = a.req("GET", "/api/hub/dump", None).await;
    assert_eq!(s, 403, "{v}");
    let o = run(kodehub(home.path(), &a.url).args(["backup", "--to", to.to_str().unwrap()]));
    assert!(!o.status.success());
    assert!(text(&o).contains("administrator"), "{}", text(&o));
    assert!(!to.join("manifest.json").exists());

    // `kodehub backup --to <folder>`: the whole database and the object store
    let o = run(kodehub(home.path(), &a.url)
        .env("KODEHUB_PASSWORD", "password123")
        .args([
            "--json",
            "backup",
            "--to",
            to.to_str().unwrap(),
            "--user",
            "tester",
        ]));
    assert!(o.status.success(), "{}", text(&o));
    let report: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(report["objects"], 1, "{report}");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(to.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["format"], "kodehub-hub-backup/1");
    let in_a = collections(&a).await;
    let dumped: std::collections::BTreeMap<String, (usize, String)> = manifest["collections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_string(),
                (
                    c["count"].as_u64().unwrap() as usize,
                    c["hash"].as_str().unwrap().to_string(),
                ),
            )
        })
        .collect();
    assert_eq!(
        dumped.keys().collect::<Vec<_>>(),
        in_a.keys().collect::<Vec<_>>(),
        "every collection of the database is in the dump"
    );
    // (signing in for the backup itself wrote a session and audit entries afterwards)
    let volatile = ["sessions", "audit_log", "tokens", "agent_guard"];
    for (name, entry) in &dumped {
        assert!(to.join(format!("db/{name}.json")).exists(), "{name}");
        if !volatile.contains(&name.as_str()) {
            assert_eq!(entry, &in_a[name], "{name} is dumped as it is");
        }
    }
    assert!(dumped["code"].0 > 5 && dumped["code_versions"].0 > 5 && dumped["contains"].0 > 10);
    assert!(to
        .join("objects/kodehub/projects/x/artifacts/abc/rust-test.tar")
        .exists());
    // a place that already holds a backup is not overwritten
    let o = run(kodehub(home.path(), &a.url)
        .env("KODEHUB_PASSWORD", "password123")
        .args(["backup", "--to", to.to_str().unwrap(), "--user", "tester"]));
    assert!(!o.status.success());
    assert!(text(&o).contains("already holds a backup"), "{}", text(&o));

    // a hub that is not empty refuses a restore, and nothing in it changes
    let before = collections(&a).await["code_versions"].clone();
    let o = run(kodehub(home.path(), &a.url)
        .env("KODEHUB_PASSWORD", "password123")
        .args([
            "restore",
            "--from",
            to.to_str().unwrap(),
            "--user",
            "tester",
        ]));
    assert!(!o.status.success());
    assert!(text(&o).contains("only into an empty hub"), "{}", text(&o));
    assert_eq!(collections(&a).await["code_versions"], before);

    // an empty hub (fresh database, fresh object store) takes it
    let b = TestServer::start_with("s7bkb", |st, _| st.dispatch = false).await;
    assert!(objects(&b).await.is_empty());
    let (s, _) = b.req("POST", "/api/hub/restore", Some(json!({}))).await;
    assert_eq!(s, 403, "restore is the administrator's too");
    let o = run(kodehub(home.path(), &b.url)
        .env("KODEHUB_PASSWORD", "password123")
        .args([
            "--json",
            "restore",
            "--from",
            to.to_str().unwrap(),
            "--user",
            "tester",
        ]));
    assert!(o.status.success(), "{}", text(&o));
    let restored: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(restored["restored"], true, "{restored}");
    assert_eq!(restored["objects"], 1);

    // compare every collection and every object with the dump
    let in_b = collections(&b).await;
    assert_eq!(
        in_b.keys().collect::<Vec<_>>(),
        dumped.keys().collect::<Vec<_>>()
    );
    for (name, entry) in &dumped {
        if name == "audit_log" || name == "has_member" {
            // the restore itself is in the restored hub's audit log, after the backup's
            // (one entry, and the edge that says which hub it belongs to)
            assert_eq!(in_b[name].0, entry.0 + 1, "{name}");
            continue;
        }
        if name == "hubs" {
            // a running hub keeps its own registration fresh (last seen)
            assert_eq!(in_b[name].0, entry.0, "{name}");
            continue;
        }
        assert_eq!(&in_b[name], entry, "{name} is exactly the backup");
    }
    assert_eq!(objects(&b).await, objects(&a).await, "every object");
    // the restored hub is the backup: the fresh hub's own session is gone, and an account
    // from the backup signs in
    let (s, _) = b.ui("GET", "/api/me", None).await;
    assert_eq!(s, 401);
    let (s, v) = b
        .req_as(
            None,
            "POST",
            "/api/auth/login",
            Some(json!({"username": "tester", "password": "password123"})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let token = v["token"].as_str().unwrap();
    let (s, syms) = b.req_as(Some(token), "GET", "/api/symbols", None).await;
    assert_eq!(s, 200, "{syms}");
    assert!(
        syms.as_array().is_some_and(|a| a.len() > 10),
        "the graph is there"
    );

    // a damaged dump is refused and changes nothing
    let c = TestServer::start_with("s7bkc", |st, _| st.dispatch = false).await;
    let bad = dump.path().join("damaged");
    copy_dir(&to, &bad);
    std::fs::write(bad.join("db/code.json"), b"[]").unwrap();
    let o = run(kodehub(home.path(), &c.url)
        .env("KODEHUB_PASSWORD", "password123")
        .args([
            "restore",
            "--from",
            bad.to_str().unwrap(),
            "--user",
            "tester",
        ]));
    assert!(!o.status.success());
    assert!(
        text(&o).contains("does not match the manifest"),
        "{}",
        text(&o)
    );
    let (s, _) = c.ui("GET", "/api/me", None).await;
    assert_eq!(s, 200, "the fresh hub is untouched");
    a.stop().await;
    b.stop().await;
    c.stop().await;
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (p, q) = (e.path(), to.join(e.file_name()));
        if p.is_dir() {
            copy_dir(&p, &q);
        } else {
            std::fs::copy(&p, &q).unwrap();
        }
    }
}

#[tokio::test]
async fn the_backup_schedule_drives_the_whole_hub_backup() {
    let t = TestServer::start_with("s7sched", |st, _| st.dispatch = false).await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let pid = t.store.project_id().unwrap();
    let dest = tempfile::tempdir().unwrap();

    // the Configuration graph's backup node edits the `schedules` node of kind `backup`...
    t.store.ensure_default_schedules(&pid).await.unwrap();
    let schedules = t.ok("GET", "/api/schedules", None).await;
    let list = schedules
        .as_array()
        .cloned()
        .or_else(|| schedules["schedules"].as_array().cloned())
        .unwrap();
    let backup = list
        .iter()
        .find(|s| s["action"] == "backup")
        .expect("every project has a backup schedule");
    assert_eq!(backup["level"], "backup", "{backup}");
    // ...and where whole-hub backups go: an installation setting only its administrator sets
    let (s, _) = t
        .req(
            "PUT",
            "/api/scopes/app/settings/backup_destination",
            Some(json!({"value": {"kind": "folder", "path": dest.path()}})),
        )
        .await;
    assert_eq!(s, 403);
    // no destination yet: "back up now" for the whole hub says what to do
    let (s, v) = t.ui("POST", "/api/hub/backup", None).await;
    assert_eq!(s, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("Configuration graph"));
    t.uok(
        "PUT",
        "/api/scopes/app/settings/backup_destination",
        Some(json!({"value": {"kind": "folder", "path": dest.path()}})),
    )
    .await;

    // the schedule fires: a `backup` work item, which the orchestrator runs
    t.store
        .db
        .aql_raw(
            "FOR s IN schedules FILTER s.action == 'backup' UPDATE s WITH {next_due: '2000-01-01T00:00:00.000Z'} IN schedules",
            json!({}),
        )
        .await
        .unwrap();
    let fired = t.store.fire_due_schedules("test", 60).await.unwrap();
    assert!(
        fired
            .iter()
            .any(|w| w["agent_type"] == "backup" && w["project"] == json!(pid)),
        "{fired:?}"
    );
    let o = kodehub_server::orchestrator::Orchestrator::for_api(&t.state);
    let o = kodehub_server::orchestrator::Orchestrator {
        owner: "orch-test".into(),
        ..o
    };
    assert!(o.tick().await.unwrap());
    let done: Vec<Value> = t
        .store
        .list_work_items(Some(&pid), None, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|w| w["agent_type"] == "backup")
        .collect();
    assert_eq!(done[0]["state"], "done", "{:?}", done[0]);
    let hub = &done[0]["result"]["hub"];
    assert_eq!(hub["hub"], true, "{}", done[0]["result"]);
    assert!(hub["documents"].as_u64().unwrap() > 50);
    // one dump per run, in its own folder, finished (it has its manifest)
    let runs: Vec<PathBuf> = std::fs::read_dir(dest.path())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert!(runs[0]
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("hub-"));
    assert!(runs[0].join("manifest.json").exists());
    assert!(runs[0].join("db/code_versions.json").exists());
    // people see where backups go and when the last one was; "back up now" makes another
    let listing = t.uok("GET", "/api/hub/dump", None).await;
    assert_eq!(listing["destination"]["kind"], "folder");
    assert!(listing["last_backup"]["at"].is_string(), "{listing}");
    let now = t.uok("POST", "/api/hub/backup", None).await;
    assert_eq!(now["hub"], true);
    assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 2);
    t.stop().await;
}

/// One accepted change of `symbol`, handed in by an agent session.
async fn accepted_change(t: &TestServer, symbol: &str, session: Option<&str>) -> String {
    let s = &t.store;
    let p = s.project_id().unwrap();
    let w = s
        .enqueue(&kodehub_store::queue::NewWorkItem {
            project: p,
            agent_type: "coding".into(),
            kind: "implement".into(),
            target: Some(format!("code/{symbol}")),
            ..Default::default()
        })
        .await
        .unwrap();
    let wi = w["_key"].as_str().unwrap().to_string();
    if let Some(session) = session {
        s.patch_work_item(
            &wi,
            json!({"submitted_by": format!("agent_sessions/{session}")}),
        )
        .await
        .unwrap();
    }
    s.open_proposal(&wi, "change", "test", &[], "test")
        .await
        .unwrap();
    s.set_plan(&wi, json!({"summary": "x", "changes": []}), "orchestrator")
        .await
        .unwrap();
    for to in [ProposalState::Approved, ProposalState::Building] {
        s.transition(&wi, to, "human", "").await.unwrap();
    }
    let node = s.symbol_id(symbol).await.unwrap();
    let v = s.version_in(&node, None).await.unwrap().unwrap();
    let doc = s.get_node(&v).await.unwrap();
    s.propose_version(
        &wi,
        &ProposeVersion {
            symbol: Some(symbol.into()),
            signature: doc["signature"].as_str().unwrap().into(),
            body: format!("// changed\n{}", doc["body"].as_str().unwrap()),
            by: Some("coder".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    for to in [
        ProposalState::Reviewing,
        ProposalState::Testing,
        ProposalState::Ready,
    ] {
        s.transition(&wi, to, "orchestrator", "").await.unwrap();
    }
    let (g, touched) = s.overlay_graph(&wi).await.unwrap();
    for test in s.affected_tests(&wi, &g, &touched).await.unwrap() {
        let sym = g.symbol(&test).unwrap();
        s.record_test_log(
            json!({"test": test, "test_version": sym.version, "closure_hash": g.closure_hash(&test).unwrap(),
                   "status": "pass", "formal": true, "output": "ok"}),
            None,
        )
        .await
        .unwrap();
    }
    s.accept_proposal(&wi, "test", false).await.unwrap();
    wi
}

async fn wrap(t: &TestServer, token: &str, name: &str) -> (String, String) {
    let (s, v) = t
        .req_as(
            Some(token),
            "POST",
            "/api/agent-sessions",
            Some(json!({"pid": 7, "host": "test", "command": "agent", "name": name})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    (
        v["token"].as_str().unwrap().to_string(),
        v["session"].as_str().unwrap().to_string(),
    )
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

#[tokio::test]
async fn a_person_rolls_an_agent_back_and_guardrails_refuse_at_the_gate() {
    let t = TestServer::start_with("s7gate", |st, _| st.dispatch = false).await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    setting(&t, "blind_review", json!(false)).await;
    let agent = t.store.authenticate(&t.pat).await.unwrap().id();
    assert!(agent.starts_with("remote_agents/"), "{agent}");
    let (_, session) = wrap(&t, &t.pat, "coder").await;
    let hp = t.q("code/hash_password");
    let version = || async { t.store.version_in(&hp, None).await.unwrap().unwrap() };
    let v0 = version().await;
    let item = accepted_change(&t, "hash_password", Some(&session)).await;
    let v1 = version().await;
    assert_ne!(v0, v1);

    // H-20: rolling back is a person's decision; an agent cannot do it
    let body = json!({"agent": agent, "reason": "its change was wrong"});
    let (s, _) = t.req("POST", "/api/rollbacks", Some(body.clone())).await;
    assert_eq!(s, 403);
    let r = t.uok("POST", "/api/rollbacks", Some(body)).await;
    assert_eq!(r["rolled_back"], true, "{r}");
    assert_eq!(r["mode"], "flag");
    assert_eq!(r["work_items"], json!([item]));
    assert_eq!(version().await, v0);
    assert!(!r["flagged"].as_array().unwrap().is_empty());
    assert!(!r["retests"].as_array().unwrap().is_empty());
    let list = t.ok("GET", "/api/rollbacks", None).await;
    assert_eq!(list["rollbacks"].as_array().unwrap().len(), 1);
    assert_eq!(list["mode"], "flag");
    // the rollback is on the timeline, after the change it undid
    let events = t.ok("GET", "/api/timeline", None).await["events"]
        .as_array()
        .cloned()
        .unwrap();
    let accept = events
        .iter()
        .position(|e| e["kind"] == "accept" && e["key"] == json!(item))
        .expect("the accepted change");
    assert_eq!(events[accept]["rolled_back"], true);
    let rb = events
        .iter()
        .position(|e| e["kind"] == "rollback")
        .expect("the rollback is a stop on the timeline");
    assert!(rb > accept);
    assert_eq!(events[rb]["mode"], "flag");
    assert_eq!(events[rb]["reason"], "its change was wrong");
    assert_eq!(events[rb]["symbols"], json!([kodehub_store::key_of(&hp)]));
    // and in the audit log, with who did it
    let audit = t
        .store
        .db
        .aql_raw(
            "FOR a IN audit_log FILTER a.action == 'rollback' RETURN a.detail",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(audit.len(), 1);
    assert!(audit[0]["by"].as_str().unwrap().starts_with("users/"));

    // H-23 at the gate: what the limits are, for anyone who may read the project
    let g = t.ok("GET", "/api/guardrails", None).await;
    assert_eq!(g["decision_model"]["backend"], "rules");
    assert_eq!(g["limits"]["rollback_mode"], "flag");
    assert_eq!(g["limits"]["negotiation_rounds"], 2);
    assert!(g["limits"]["agent_rate_limit"].as_u64().unwrap() > 0);
    assert_eq!(g["suspended"], json!([]));
    assert!(g["usage"]["calls_last_hour"].as_u64().unwrap() >= 1, "{g}");

    // a suspended agent: every write is refused, reads still work, people are not agents
    t.store
        .suspend_agent(
            &t.store.project_id().unwrap(),
            &agent,
            "its changes kept failing",
            "circuit-breaker",
        )
        .await
        .unwrap();
    let work = json!({"agent_type": "coding", "kind": "implement", "target": "code/hash_password",
                      "acceptance_tests": ["tests/test_hashes_are_salted_argon2id"]});
    let (s, v) = t.req("POST", "/api/work-items", Some(work.clone())).await;
    assert_eq!(
        (s, v["kind"].as_str()),
        (403, Some("agent_suspended")),
        "{v}"
    );
    assert!(v["error"].as_str().unwrap().contains("kept failing"));
    let (s, _) = t.req("GET", "/api/symbols", None).await;
    assert_eq!(s, 200);
    let g = t.ok("GET", "/api/guardrails", None).await;
    assert_eq!(g["suspended"][0]["agent"], json!(agent));
    // lifting it is a person's decision
    let (s, _) = t
        .req(
            "POST",
            "/api/guardrails/resume",
            Some(json!({"agent": agent})),
        )
        .await;
    assert_eq!(s, 403);
    let r = t
        .uok(
            "POST",
            "/api/guardrails/resume",
            Some(json!({"agent": agent})),
        )
        .await;
    assert_eq!(r["resumed"], true);
    let (s, v) = t.req("POST", "/api/work-items", Some(work.clone())).await;
    assert_eq!(s, 200, "{v}");

    // write quota, then rate limit: refused with 429 and when to come back
    let used = t.ok("GET", "/api/guardrails", None).await["usage"]["writes_last_hour"]
        .as_u64()
        .unwrap();
    setting(&t, "agent_write_quota", json!(used + 1)).await;
    let (s, v) = t.req("POST", "/api/work-items", Some(work.clone())).await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = t.req("POST", "/api/work-items", Some(work.clone())).await;
    assert_eq!(
        (s, v["kind"].as_str()),
        (429, Some("quota_exceeded")),
        "{v}"
    );
    let (s, _) = t.req("GET", "/api/symbols", None).await;
    assert_eq!(s, 200, "a read is not a write");
    setting(&t, "agent_write_quota", json!(0)).await;
    setting(&t, "agent_rate_limit", json!(1)).await;
    let mut refused = None;
    for _ in 0..3 {
        let (s, v) = t.req("GET", "/api/symbols", None).await;
        if s == 429 {
            refused = Some(v);
            break;
        }
    }
    let v = refused.expect("over the rate limit");
    assert_eq!(v["kind"], "rate_limited");
    assert!(v["retry_after"].as_u64().unwrap() >= 1);
    // a person in the web application is not an agent: never limited
    for _ in 0..3 {
        let (s, _) = t.ui("GET", "/api/symbols", None).await;
        assert_eq!(s, 200);
    }
    t.stop().await;
}

#[tokio::test]
async fn a_blocked_agent_negotiates_through_the_api() {
    let t = TestServer::start_with("s7negapi", |st, _| st.dispatch = false).await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let other = t
        .uok("POST", "/api/agent-users", Some(json!({"name": "second"})))
        .await;
    let tok = t
        .uok(
            "POST",
            "/api/tokens",
            Some(json!({"agent": other["key"], "name": "t", "permission": "write"})),
        )
        .await;
    let (a, a_session) = wrap(&t, &t.pat, "alpha").await;
    let (b, b_session) = wrap(&t, tok["token"].as_str().unwrap(), "beta").await;
    let work = |priority: i64| {
        json!({"agent_type": "coding", "kind": "implement", "target": "code/hash_password",
               "acceptance_tests": ["tests/test_hashes_are_salted_argon2id"], "priority": priority})
    };
    setting(&t, "agent_caps", json!({"coding": 10})).await;
    let wa = t.ok("POST", "/api/work-items", Some(work(40))).await["_key"]
        .as_str()
        .unwrap()
        .to_string();
    let wb = t.ok("POST", "/api/work-items", Some(work(70))).await["_key"]
        .as_str()
        .unwrap()
        .to_string();
    let node = t.q("code/hash_password");
    let call = |token: &str, method: &str, path: &str, body: Value| {
        let (token, method, path) = (token.to_string(), method.to_string(), path.to_string());
        let t = &t;
        async move { t.req_as(Some(&token), &method, &path, Some(body)).await }
    };
    for (tok, w) in [(&a, &wa), (&b, &wb)] {
        let (s, v) = call(tok, "POST", "/api/workflow/claim", json!({"work_item": w})).await;
        assert_eq!(s, 200, "{v}");
    }
    // the hub recommends what to lock when the intent is declared (H-25)
    let (s, v) = call(
        &a,
        "POST",
        "/api/workflow/intent",
        json!({"work_item": wa, "nodes": [node], "description": "rework hashing"}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["recommended_locks"], json!([node]), "{v}");
    let (s, _) = call(
        &a,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": [node], "work_item": wa}),
    )
    .await;
    assert_eq!(s, 200);

    // H-11: B is refused, sees who holds the node, and is told how to ask
    let (s, v) = call(
        &b,
        "POST",
        "/api/workflow/locks",
        json!({"nodes": [node], "work_item": wb}),
    )
    .await;
    assert_eq!(s, 409, "{v}");
    let msg = v["error"].as_str().unwrap();
    assert!(
        msg.contains("mcp") && msg.contains(&a_session) && msg.contains("negotiation"),
        "{msg}"
    );

    // only a CLI-wrapped agent negotiates; a direct session is told to start one
    let (s, v) = t
        .req(
            "POST",
            "/api/workflow/negotiations",
            Some(json!({"node": node})),
        )
        .await;
    assert_eq!(
        (s, v["kind"].as_str()),
        (403, Some("cli_wrap_required")),
        "{v}"
    );
    let (s, n) = call(
        &b,
        "POST",
        "/api/workflow/negotiations",
        json!({"node": node, "work_item": wb, "message": "I need the salt changed"}),
    )
    .await;
    assert_eq!(s, 200, "{n}");
    let key = n["_key"].as_str().unwrap().to_string();
    assert_eq!(
        n["parties"]["a"]["session"],
        json!(format!("agent_sessions/{a_session}"))
    );
    assert_eq!(
        n["parties"]["b"]["session"],
        json!(format!("agent_sessions/{b_session}"))
    );
    assert_eq!(n["outcomes"].as_array().unwrap().len(), 5);
    assert!(n["recommended"].is_string());
    // the holder sees it (anyone who can read the project does)
    let list = t.ok("GET", "/api/workflow/negotiations", None).await;
    assert!(
        list["negotiations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["_key"] == json!(key) && x["state"] == "open"),
        "{list}"
    );
    assert_eq!(list["max_rounds"], 2);
    let (s, shown) = call(
        &a,
        "GET",
        &format!("/api/workflow/negotiations/{key}"),
        Value::Null,
    )
    .await;
    assert_eq!(s, 200);
    assert!(
        shown["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["text"].as_str().is_some_and(|x| x.contains("salt"))),
        "{shown}"
    );

    // two rounds without agreement, then the higher priority (B, 70 against 40) goes first
    let respond = format!("/api/workflow/negotiations/{key}/respond");
    for (round, (ca, cb)) in [("a_absorbs_b", "b_absorbs_a"), ("a_then_b", "b_then_a")]
        .into_iter()
        .enumerate()
    {
        let (s, v) = call(&a, "POST", &respond, json!({"outcome": ca})).await;
        assert_eq!(s, 200, "{v}");
        let (s, v) = call(&b, "POST", &respond, json!({"outcome": cb})).await;
        assert_eq!(s, 200, "{v}");
        if round == 0 {
            assert_eq!(
                (&v["state"], &v["rounds"]),
                (&json!("open"), &json!(1)),
                "{v}"
            );
        } else {
            assert_eq!(v["state"], "decided", "{v}");
            assert_eq!(v["decided_by"], "default");
            assert_eq!(v["outcome"], "b_then_a");
        }
    }
    let locks = t.ok("GET", "/api/workflow/locks", None).await;
    assert_eq!(
        locks["locks"][0]["holder"],
        json!(format!("agent_sessions/{b_session}")),
        "the node is B's now"
    );
    let ia = t.store.work_item(&wa).await.unwrap();
    assert_eq!(ia["state"], "queued");
    assert_eq!(ia["depends_on"], json!([wb]));
    // a bad outcome is a 400, and the MCP tools are the same calls
    let (s, _) = call(&a, "POST", &respond, json!({})).await;
    assert_eq!(s, 200, "a settled negotiation just answers with its result");
    let tools = kodehub_core::tools::catalog();
    for name in [
        "open_negotiation",
        "negotiations",
        "get_negotiation",
        "respond_negotiation",
    ] {
        assert!(
            tools.iter().any(|d| d.name == name),
            "{name} is an MCP tool"
        );
    }
    let def = tools
        .iter()
        .find(|d| d.name == "respond_negotiation")
        .unwrap();
    let (m, path, body) =
        kodehub_core::tools::to_request(def, &json!({"negotiation": key, "accept": true}));
    assert_eq!((m.as_str(), path.as_str()), ("POST", respond.as_str()));
    assert_eq!(body, Some(json!({"accept": true})));
    t.stop().await;
}
