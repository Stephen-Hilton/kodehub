//! Build step S9, criterion 6 (build spec F-2, F-3): `hosted-agent` is one program run with a
//! role; it is a client of the hub with a token that reaches no more than a customer's agent
//! (a direct database or storage call with it fails); and the model is chosen per role.
#[path = "../../kodehub-server/tests/common/mod.rs"]
mod common;

use std::sync::{Arc, Mutex};

use common::*;
use kodehub_agents::{AgentBackend, AgentOutput, AgentTask, EngineOptions, Role};
use kodehub_store::Permission;
use serde_json::{json, Value};

fn task(label: &str) -> AgentTask {
    AgentTask {
        role: Role::Reviewer,
        system: "You review.".into(),
        input: "TASK-PROMPT: review the change".into(),
        schema: json!({"type": "object"}),
        model: "default-model".into(),
        work_item: Some("wi-1".into()),
        label: label.into(),
        api_token: None,
        project: None,
    }
}

async fn hand_out(t: &TestServer, role: &str) -> (String, String) {
    let pid = t.store.project_id().unwrap();
    let token = t
        .store
        .issue_internal_token(role, &pid, "wi-1", Permission::Read, 600)
        .await
        .unwrap();
    let id = t
        .store
        .put_agent_task(
            &pid,
            role,
            &token,
            json!({"task": task("review round 1"), "backend": "recorded", "recording": "test",
                   "recorded_output": {"verdict": "pass", "findings": []}}),
        )
        .await
        .unwrap();
    (id, token)
}

/// Start the one program as the job runtime does: a short environment and nothing else.
fn agent(
    t: &TestServer,
    role: &str,
    id: &str,
    token: &str,
    extra: &[(&str, &str)],
) -> (bool, String) {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_hosted-agent"));
    c.args(["--role", role, "--task", id, "--hub", &t.url])
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("KODEHUB_AGENT_TOKEN", token);
    for (k, v) in extra {
        c.env(k, v);
    }
    let out = c.output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn every_api_route() -> Vec<String> {
    let src =
        std::fs::read_to_string(repo().join("crates/kodehub-server/src/routes/mod.rs")).unwrap();
    let mut out = Vec::new();
    let mut rest = src.as_str();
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_program_run_with_a_role_takes_its_task_and_answers_through_the_api() {
    let t = TestServer::start_with("s9agent", |st, _| st.dispatch = false).await;
    let (id, token) = hand_out(&t, "review").await;

    // the task opens to its own token and to nobody else
    let (_, other_token) = hand_out(&t, "review").await;
    for (who, tok) in [
        ("another agent task's token", other_token.as_str()),
        ("a customer's agent", t.pat.as_str()),
        ("a signed-in administrator", t.session.as_str()),
    ] {
        let (s, v) = t
            .req_as(Some(tok), "GET", &format!("/api/agent-tasks/{id}"), None)
            .await;
        assert!(s == 404 || s == 403, "{who}: {s} {v}");
        assert!(!v.to_string().contains("TASK-PROMPT"), "{who}: {v}");
        let (s, _) = t
            .req_as(
                Some(tok),
                "POST",
                &format!("/api/agent-tasks/{id}/result"),
                Some(json!({"ok": true, "output": {}})),
            )
            .await;
        assert!(s == 404 || s == 403, "{who}: {s}");
    }
    let (s, _) = t
        .req_as(None, "GET", &format!("/api/agent-tasks/{id}"), None)
        .await;
    assert_eq!(s, 401);

    // started with another role than the task's: it does not do the work
    let (wrong_id, wrong_token) = hand_out(&t, "review").await;
    let (ok, err) = agent(&t, "coding", &wrong_id, &wrong_token, &[]);
    assert!(!ok && err.contains("started as `coding`"), "{err}");
    let r = t.store.agent_task_result(&wrong_id).await.unwrap().unwrap();
    assert_eq!(r["ok"], false);
    // a role that is not one of the image's roles: it does not start
    let (ok, err) = agent(&t, "sysadmin", &id, &token, &[]);
    assert!(!ok && err.contains("unknown role"), "{err}");
    // handed the hub's own data or secrets: it refuses to start, and touches nothing
    for private in [
        "KODEHUB_ARANGO_PASSWORD",
        "KODEHUB_ARANGO_URL",
        "KODEHUB_STORAGE_TOKEN",
        "KODEHUB_SECRET_KEY",
        "KODEHUB_GATEWAY_SECRET",
    ] {
        let (ok, err) = agent(&t, "review", &id, &token, &[(private, "x")]);
        assert!(!ok && err.contains(private), "{private}: {err}");
        assert!(!err.contains(&token), "the token is never printed");
    }
    assert!(t.store.agent_task_result(&id).await.unwrap().is_none());

    // the same program, started as the task's role: takes the task, answers, exits
    let (ok, err) = agent(&t, "review", &id, &token, &[]);
    assert!(ok, "{err}");
    let r = t
        .store
        .agent_task_result(&id)
        .await
        .unwrap()
        .expect("an answer");
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["output"]["json"]["verdict"], "pass");
    // answered once: the same token cannot take it again or answer twice
    let (s, _) = t
        .req_as(Some(&token), "GET", &format!("/api/agent-tasks/{id}"), None)
        .await;
    assert_eq!(s, 409);
    let (s, _) = t
        .req_as(
            Some(&token),
            "POST",
            &format!("/api/agent-tasks/{id}/result"),
            Some(json!({"ok": true})),
        )
        .await;
    assert_eq!(s, 409);
    // one image for every role: the image holds this one program, and a job names the role
    let dockerfile =
        std::fs::read_to_string(repo().join("deploy/images/hosted-agent.Dockerfile")).unwrap();
    assert!(dockerfile.contains("/hosted-agent"), "{dockerfile}");
    let spec = kodehub_runner::jobs::JobSpec {
        kind: "agent".into(),
        container_type: Some("security".into()),
        input_key: "at-1".into(),
        output_key: String::new(),
        timeout: std::time::Duration::from_secs(60),
        env: vec![],
        secret_env: vec![],
        name: "security-at-1".into(),
        resources: None,
    };
    assert_eq!(
        kodehub_runner::jobs::agent_command(&spec),
        ["hosted-agent", "--role", "security", "--task", "at-1"]
    );
    t.stop().await;
}

#[tokio::test]
async fn its_token_reaches_no_more_than_a_customers_agent_and_no_database_or_storage() {
    let t = TestServer::start_with("s9agentacl", |st, _| st.dispatch = false).await;
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let (_, token) = hand_out(&t, "coding").await;

    // it reads the graph as any agent with read access does
    let (s, v) = t.req_as(Some(&token), "GET", "/api/symbols", None).await;
    assert_eq!(s, 200, "{v}");
    // every route of the hub: wherever a customer's agent (a token with write access) is
    // refused, this token is refused too
    let mut compared = 0;
    for path in every_api_route() {
        if path.starts_with("/api/agent-tasks/") {
            continue; // its own task, opened by its own token only (above)
        }
        let (customer, _) = t.req_as(Some(&t.pat), "GET", &path, None).await;
        let (own, v) = t.req_as(Some(&token), "GET", &path, None).await;
        if customer == 401 || customer == 403 {
            assert!(
                own == 401 || own == 403,
                "GET {path}: a customer's agent gets {customer}, Kodehub's agent {own}: {v}"
            );
        }
        compared += 1;
    }
    assert!(compared > 150, "{compared}");
    // it writes nothing itself: its work is submitted by the workflow, under the same rules
    for (method, path, body) in [
        ("POST", "/api/manual-edit", json!({})),
        ("POST", "/api/seed", json!({"path": seed_path()})),
        (
            "POST",
            "/api/work-items",
            json!({"agent_type": "coding", "kind": "x"}),
        ),
        (
            "POST",
            "/api/requirements",
            json!({"_key": "r1", "title": "t", "statement": "s"}),
        ),
        (
            "PUT",
            "/api/scopes/app/settings/pause_all_work",
            json!({"value": true}),
        ),
        ("POST", "/api/releases/x/freeze", json!({})),
        ("POST", "/api/deployments", json!({})),
        ("POST", "/api/worker/claim", json!({})),
        ("POST", "/api/test-results", json!({})),
        (
            "POST",
            "/api/credentials",
            json!({"scope": "app", "kind": "api_key", "secret": "x"}),
        ),
        (
            "POST",
            "/api/ops/actions",
            json!({"action": "raise_alert", "params": {"message": "x"}}),
        ),
        ("POST", "/api/hub/backup", json!({})),
    ] {
        let (s, v) = t.req_as(Some(&token), method, path, Some(body)).await;
        let refused = s == 403
            || s == 404
            || (s == 400 && v["error"].as_str().is_some_and(|e| e.contains("may not")));
        assert!(refused, "{method} {path} → {s}: {v}");
    }
    let app = t.uok("GET", "/api/scopes/app/settings", None).await;
    assert!(app["stored"]["pause_all_work"].is_null(), "{app}");
    // stored credentials: it sees what a customer's agent sees, which is none of them
    t.uok("POST", "/api/credentials", Some(json!({"scope": "user:tester", "kind": "api_key", "secret": "sk-ant-api03-not-for-agents"})))
        .await;
    for scope in [
        "app",
        "user:tester",
        &format!("project:{}", t.store.project_id().unwrap()),
    ] {
        let (cs, cv) = t
            .req_as(
                Some(&t.pat),
                "GET",
                &format!("/api/credentials?scope={scope}"),
                None,
            )
            .await;
        let (s, v) = t
            .req_as(
                Some(&token),
                "GET",
                &format!("/api/credentials?scope={scope}"),
                None,
            )
            .await;
        assert!(!v.to_string().contains("not-for-agents"), "{v}");
        assert!(
            s == cs || (400..500).contains(&s),
            "{scope}: {s} against a customer's agent's {cs}"
        );
        if s == 200 {
            assert!(
                v.as_array()
                    .is_some_and(|a| a.len() <= cv.as_array().map_or(0, |c| c.len())),
                "{scope}: {v} against {cv}"
            );
        }
    }
    for path in ["/api/hub/dump", "/api/ops/metrics", "/api/audit"] {
        let (s, v) = t.req_as(Some(&token), "GET", path, None).await;
        assert_eq!(s, 403, "GET {path}: {v}");
    }

    // a direct call to the database with it fails
    let arango = std::env::var("KODEHUB_ARANGO_URL").expect("the tests name the database");
    let http = reqwest::Client::new();
    for path in [
        "/_api/version",
        "/_api/database",
        "/_db/_system/_api/collection",
    ] {
        let r = http
            .get(format!("{arango}{path}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 401, "{path}");
        let r = http
            .get(format!("{arango}{path}"))
            .basic_auth("hosted-agent", Some(&token))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 401, "{path}");
    }
    // and so does a direct call to storage
    let dir = std::env::temp_dir().join(format!(
        "s9-agent-storage-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let storage = kodehub_storage::Storage::new(
        kodehub_storage::Mode::Local,
        Some(kodehub_storage::LocalBackend { root: dir.clone() }),
        None,
        Some("the-storage-services-own-secret".into()),
    )
    .unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let storage_url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(l, kodehub_storage::server::router(storage))
            .await
            .unwrap()
    });
    let own = kodehub_storage::StorageClient::new(
        &storage_url,
        Some("the-storage-services-own-secret".into()),
    );
    own.put(
        kodehub_storage::BUCKET,
        "projects/p/artifact",
        b"built".to_vec(),
    )
    .await
    .unwrap();
    let theirs = kodehub_storage::StorageClient::new(&storage_url, Some(token.clone()));
    assert!(theirs
        .get(kodehub_storage::BUCKET, "projects/p/artifact")
        .await
        .is_err());
    assert!(theirs
        .put(kodehub_storage::BUCKET, "projects/p/planted", b"x".to_vec())
        .await
        .is_err());
    let none = kodehub_storage::StorageClient::new(&storage_url, None);
    assert!(none
        .get(kodehub_storage::BUCKET, "projects/p/artifact")
        .await
        .is_err());
    let _ = std::fs::remove_dir_all(&dir);
    t.stop().await;
}

/// Records the model each task was run with.
#[derive(Default)]
struct Seen(Mutex<Vec<(String, String)>>);

#[async_trait::async_trait]
impl AgentBackend for Seen {
    fn name(&self) -> &str {
        "seen"
    }
    async fn run(&self, task: &AgentTask) -> kodehub_agents::Result<AgentOutput> {
        self.0.lock().unwrap().push((
            kodehub_agents::current_agent_type().unwrap_or_default(),
            task.model.clone(),
        ));
        Ok(AgentOutput {
            text: "{}".into(),
            json: json!({}),
            transcript: vec![],
            backend: "seen".into(),
            model: task.model.clone(),
            duration_ms: 0,
            usage: json!({}),
        })
    }
}

#[tokio::test]
async fn the_model_is_chosen_per_role() {
    let seen = Arc::new(Seen::default());
    let s2 = seen.clone();
    let t = TestServer::start_with("s9model", move |st, url| {
        st.dispatch = false;
        kodehub_server::install_agents(st, url, EngineOptions::default());
        let e = Arc::try_unwrap(st.engine.take().unwrap()).ok().unwrap();
        st.engine = Some(Arc::new(e.with_backend(s2)));
    })
    .await;
    let pid = t.store.project_id().unwrap();
    let engine = t.state.engine.clone().unwrap();
    let run = |agent_type: &'static str| {
        let engine = engine.clone();
        let pid = pid.clone();
        async move {
            kodehub_store::with_project(pid, engine.run_task(task("step"), agent_type))
                .await
                .unwrap();
        }
    };
    // nobody chose: the task keeps the model it was built with
    run("review").await;
    // the customer chooses a model for two of the roles
    for (role, model) in [
        ("review", "model-for-review"),
        ("coding", "model-for-coding"),
    ] {
        t.uok(
            "PUT",
            &format!("/api/agent-types/{role}"),
            Some(json!({"model": model})),
        )
        .await;
    }
    run("review").await;
    run("coding").await;
    run("planning").await;
    // and one for every role that has none of its own
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/agent_model"),
        Some(json!({"value": "model-for-the-rest"})),
    )
    .await;
    run("planning").await;
    run("security").await;
    run("review").await;
    let seen: Vec<(String, String)> = seen.0.lock().unwrap().clone();
    let expect: Vec<(String, String)> = [
        ("review", "default-model"),
        ("review", "model-for-review"),
        ("coding", "model-for-coding"),
        ("planning", "default-model"),
        ("planning", "model-for-the-rest"),
        ("security", "model-for-the-rest"),
        ("review", "model-for-review"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(seen, expect);
    let _: Value = json!(null);
    t.stop().await;
}
