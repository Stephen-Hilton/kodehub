//! Plan step S10, criterion 3: the whole workflow, end to end, through the gateway.
//!
//! One hub as it is deployed (`core-orchestrator` reachable only through `core-gateway`), in
//! recorded mode, on its own database, with the real `kodehub` and `kodehub-worker` binaries
//! and a local bare Git repository standing in for GitHub. No model is called and no model
//! credential is present. Every step asserts what the step is for, and the last step finds
//! an audit entry for each of them.
//!
//! (a) sign up, personal access token; (b) a project with its document, and no agent
//! started; (c) a context, container and component by hand, a requirement, a code node with
//! its unit test, release 0.1.0 with a label and a root hash; (d) a work item with a target
//! and acceptance tests; (e) `kodehub agent start -- <a shell command>` and its heartbeat;
//! (f) intro, next_work, claim, declare_intent and lock through the CLI's local MCP endpoint;
//! (g) checkout writes files and the manifest; (h) the script edits one file and hands it in
//! with a unit test; (i) the hub reviews and tests, the item is accepted and the release's
//! root hash changes, and a worker builds and runs the release's tests and reports them with
//! their platform; (j) the documentation agent writes the stale node's document; (k) the
//! release is complete, deployed up the ladder and frozen; then a hotfix, and a backup that
//! restores into an empty hub; (l) `kodehub sync push` makes exactly one commit tagged
//! `0.1.0` in the fixed layout; (m) a commit made in Git and `kodehub sync pull` make a work
//! item labelled `0.1.0` that changes no code; (n) the audit log.
mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::time::Duration;

use common::*;
use kodehub_agents::{EngineOptions, RecordedBackend};
use kodehub_server::orchestrator::AgentDispatcher;
use serde_json::{json, Value};

/// A caller of the hub: a bearer token, a project, and whether it is the web application
/// (a person's session is only a person's when it comes from the application's origin).
struct Caller<'a> {
    hub: &'a str,
    http: reqwest::Client,
    token: String,
    project: Option<String>,
    app: bool,
}

impl Caller<'_> {
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut r = self
            .http
            .request(m, format!("{}{}", self.hub, path))
            .bearer_auth(&self.token);
        if let Some(p) = &self.project {
            r = r.header("x-kodehub-project", p);
        }
        if self.app {
            r = r.header("Origin", "http://localhost:1420");
        }
        if let Some(b) = body {
            r = r.json(&b);
        }
        let resp = r.send().await.unwrap();
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (s, v) = self.call(method, path, body).await;
        assert!((200..300).contains(&s), "{method} {path} -> {s}: {v}");
        v
    }
}

fn bin(name: &str) -> PathBuf {
    let p = repo().join("target/debug").join(name);
    assert!(
        p.exists(),
        "{} is missing: run `cargo build --bins` (make build)",
        p.display()
    );
    p
}

/// The `kodehub` command with its own home and none of the caller's settings.
fn kodehub(home: &Path) -> Command {
    let mut c = Command::new(bin("kodehub"));
    for k in [
        "KODEHUB_SERVER_URL",
        "KODEHUB_TOKEN",
        "KODEHUB_PROJECT",
        "KODEHUB_MCP_URL",
        "KODEHUB_MCP_TOKEN",
        "KODEHUB_WORKDIR",
        "KODEHUB_PASSWORD",
        "KODEHUB_ARANGO_URL",
        "KODEHUB_ARANGO_PASSWORD",
        "KUBERNETES_SERVICE_HOST",
    ] {
        c.env_remove(k);
    }
    c.env("KODEHUB_HOME", home)
        .env("KODEHUB_BIN", bin("kodehub"));
    c
}

/// Run to the end, off the runtime the hub under test is answering on.
fn run(c: &mut Command) -> Output {
    tokio::task::block_in_place(|| c.output().expect("the command runs"))
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn must(o: Output) -> String {
    assert!(o.status.success(), "{}", text(&o));
    text(&o)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Dev",
            "-c",
            "user.email=dev@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

async fn wait_for<F, Fut>(what: &str, secs: u64, mut f: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let until = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < until {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("timed out waiting for: {what}");
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{} was not written: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}: {text}", path.display()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_whole_workflow_from_sign_up_to_git_and_back() {
    // The hub's own reviewer answers from a recording: one approval. Nothing else is scripted.
    let recording = Arc::new(
        RecordedBackend::from_value(&json!({"scenario": "s10-system", "responses": [
            {"role": "reviewer", "output": {"verdict": "approve", "summary": "reads well", "findings": []}},
            {"role": "tester", "output": {"change_log": "The two unit tests cover the changed function; it has no callers yet, so there is nothing to test one level up.", "actions": []}},
        ]}))
        .unwrap(),
    );
    let rec = recording.clone();
    let t = TestServer::start_behind_gateway_with("s10sys", move |st, url| {
        // the hub's own loops are driven by hand below, one step at a time
        st.dispatch = false;
        kodehub_server::install_agents(st, url, EngineOptions::default());
        let e = Arc::try_unwrap(st.engine.take().unwrap()).ok().unwrap();
        st.engine = Some(Arc::new(e.with_backend(rec)));
    })
    .await;
    assert_ne!(
        t.url, t.orchestrator_url,
        "callers come through the gateway"
    );
    let http = reqwest::Client::new();
    // no model credential is in play (CLAUDE.md: tests pass with none at all)
    assert!(std::env::var("KODEHUB_ANTHROPIC_API_KEY").is_err());

    // ------------------------------------------------------------------ (a) sign up, token
    let reg: Value = http
        .post(format!("{}/api/auth/register", t.url))
        .json(&json!({"username": "ada", "password": "correct-horse-battery"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ada_session = reg["token"].as_str().expect("signed up").to_string();
    let mut ada = Caller {
        hub: &t.url,
        http: http.clone(),
        token: ada_session.clone(),
        project: None,
        app: true,
    };
    let me = ada.ok("GET", "/api/me", None).await;
    assert_eq!(me["user"]["username"], "ada", "{me}");
    let agent_user = ada
        .ok("POST", "/api/agent-users", Some(json!({"name": "laptop"})))
        .await;
    let issued = ada
        .ok(
            "POST",
            "/api/tokens",
            Some(json!({"agent": agent_user["key"], "name": "cli", "permission": "write"})),
        )
        .await;
    let pat = issued["token"].as_str().expect("shown once").to_string();
    // stored only as a hash: listing the tokens never shows it again
    let listed = ada.ok("GET", "/api/tokens", None).await;
    assert!(!listed.to_string().contains(&pat), "{listed}");
    // no anonymous access, through the gateway or straight at the orchestrator
    let anon = http
        .get(format!("{}/api/projects", t.url))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status().as_u16(), 401);
    let direct = http
        .get(format!("{}/api/projects", t.orchestrator_url))
        .bearer_auth(&ada_session)
        .send()
        .await
        .unwrap();
    assert_eq!(
        direct.status().as_u16(),
        401,
        "the orchestrator serves only what came through the gateway"
    );

    // ------------------------------------------------------------------ (b) a project
    let created = ada
        .ok(
            "POST",
            "/api/projects",
            Some(json!({"name": "Ledger", "description": "Adds things up."})),
        )
        .await;
    let pid = created["id"].as_str().unwrap().to_string();
    assert!(
        created["kickoff"].is_null(),
        "creating a project starts no agents: {created}"
    );
    ada.project = Some(pid.clone());
    let items = ada.ok("GET", "/api/work-items", None).await;
    assert_eq!(items, json!([]), "no work is queued by creating a project");
    let doc = ada
        .ok("GET", &format!("/api/projects/{pid}/document"), None)
        .await;
    assert_eq!(doc["exists"], true, "the project has its document: {doc}");
    assert!(doc["html"].as_str().unwrap().contains("Ledger"), "{doc}");

    // ------------------------------------------------------------------ (c) design by hand
    let design = |level: &'static str, name: &'static str, parent: Option<String>| {
        let ada = &ada;
        async move {
            ada.ok(
                "POST",
                "/api/design/nodes",
                Some(json!({"level": level, "name": name, "parent": parent})),
            )
            .await["id"]
                .as_str()
                .unwrap()
                .to_string()
        }
    };
    let context = design("context", "Accounting", None).await;
    let container = design("container", "Ledger Service", Some(context.clone())).await;
    let component = design("component", "Arithmetic", Some(container.clone())).await;
    assert_eq!(context, format!("contexts/{pid}.accounting"));
    assert_eq!(component, format!("components/{pid}.arithmetic"));
    let requirement = ada
        .ok(
            "POST",
            "/api/requirements",
            Some(json!({"title": "Sums are exact", "statement": "Adding two amounts gives their exact sum.",
                        "applies_to": [component]})),
        )
        .await;
    let req_key = requirement["_key"].as_str().unwrap().to_string();
    let root_of_empty_release = ada.ok("GET", "/api/releases", None).await[0]["root_hash"]
        .as_str()
        .unwrap()
        .to_string();
    // the code node and its unit test, written by a person as a proposal and accepted whole
    let opened = ada
        .ok(
            "POST",
            "/api/proposals",
            Some(json!({"title": "First code", "intent": "add two amounts", "requirements": [req_key]})),
        )
        .await;
    let first = opened["_key"].as_str().unwrap().to_string();
    let p = |step: &str| format!("/api/work-items/{first}/proposal/{step}");
    // (driven by hand, one state at a time: nothing here is the engine's)
    ada.ok(
        "POST",
        &p("plan"),
        Some(json!({"plan": {"summary": "add and its test", "changes": []}})),
    )
    .await;
    for to in ["approved", "building"] {
        ada.ok("POST", &p("transition"), Some(json!({"to": to})))
            .await;
    }
    let code = ada
        .ok(
            "POST",
            &p("versions"),
            Some(
                json!({"display_name": "add", "kind": "function", "language": "rust",
                        "signature": "(a: i64, b: i64) -> i64", "body": "a + b",
                        "component": "arithmetic"}),
            ),
        )
        .await;
    assert_eq!(code["new"], true, "{code}");
    let test = ada
        .ok(
            "POST",
            &p("versions"),
            Some(json!({"display_name": "add_gives_the_exact_sum", "kind": "test", "language": "rust",
                        "signature": "", "body": "assert_eq!(add(2, 3), 5);",
                        "verifies": [req_key], "tests_for": ["add"], "component": "arithmetic"})),
        )
        .await;
    assert_eq!(test["tests_for"], json!([format!("{pid}.add")]), "{test}");
    ada.ok("POST", &p("transition"), Some(json!({"to": "reviewing"})))
        .await;
    ada.ok(
        "POST",
        &p("reviews"),
        Some(json!({"findings": [], "summary": "read by its author", "by": "human"})),
    )
    .await;
    let tested = ada.ok("POST", &p("test"), None).await;
    assert_eq!(tested["state"], "ready", "{tested}");
    let accepted = ada.ok("POST", &p("accept"), None).await;
    assert_eq!(accepted["accepted"], true, "{accepted}");
    // release 0.1.0: the label and the root hash are the hub's, and the hash covers the tree
    let releases = ada.ok("GET", "/api/releases", None).await;
    assert_eq!(releases.as_array().unwrap().len(), 1, "{releases}");
    let release = releases[0]["_key"].as_str().unwrap().to_string();
    assert_eq!(releases[0]["label"], "0.1.0");
    assert_eq!(releases[0]["state"], "open");
    let root_with_first_code = releases[0]["root_hash"].as_str().unwrap().to_string();
    assert_eq!(root_with_first_code.len(), 64);
    assert_ne!(
        root_with_first_code, root_of_empty_release,
        "accepting code changed the release's root hash"
    );
    let verified = ada
        .ok("GET", &format!("/api/releases/{release}/verify"), None)
        .await;
    assert_eq!(verified["ok"], true, "{verified}");
    let map = ada.ok("GET", "/api/map", None).await;
    let parent_of = |id: &str| {
        map["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap_or_else(|| panic!("{id} is on the Design graph"))["parent"]
            .clone()
    };
    assert_eq!(parent_of(&container), json!(context));
    assert_eq!(parent_of(&component), json!(container));
    assert_eq!(parent_of(&format!("code/{pid}.add")), json!(component));
    assert_eq!(
        parent_of(&format!("tests/{pid}.add_gives_the_exact_sum")),
        json!(component)
    );
    let coverage = ada.ok("GET", "/api/coverage", None).await;
    assert_eq!(coverage["requirements"][0]["status"], "pass", "{coverage}");

    // Accepting the first code queued the documentation agent for the nodes above it, which
    // had no document yet. It writes one node per run, from its recording: no model.
    let d = AgentDispatcher {
        store: t.store.clone(),
        engine: t.state.engine.clone().unwrap(),
        owner: "s10-dispatcher".into(),
        events: t.state.events.clone(),
    };
    let waiting = ada.ok("GET", "/api/work-items?state=queued", None).await;
    let waiting: Vec<&Value> = waiting
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["state"] == "queued")
        .collect();
    assert_eq!(waiting.len(), 3, "{waiting:?}");
    assert!(waiting.iter().all(|w| w["agent_type"] == "documentation"));
    for _ in 0..3 {
        assert!(d.tick().await.unwrap());
    }
    assert!(!d.tick().await.unwrap(), "nothing else is queued");
    let doc_state = |node: &str| {
        let (ada, node) = (&ada, node.to_string());
        async move {
            ada.ok("GET", "/api/documents/status", None).await[&node]["state"]
                .as_str()
                .unwrap_or("")
                .to_string()
        }
    };
    for node in [&component, &container, &context] {
        assert_eq!(doc_state(node).await, "current", "{node}");
    }

    // ------------------------------------------------------------------ (d) a work item
    // (the CLI's token queues it, as a person's agent may; an item names its target and its
    // acceptance tests, or the hub refuses it)
    let cli = Caller {
        hub: &t.url,
        http: http.clone(),
        token: pat.clone(),
        project: Some(pid.clone()),
        app: false,
    };
    let (s, refused) = cli
        .call(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement"})),
        )
        .await;
    assert_eq!(s, 400, "{refused}");
    let queued = cli
        .ok(
            "POST",
            "/api/work-items",
            Some(
                json!({"agent_type": "coding", "kind": "implement", "target": "code/add",
                        "task": {"description": "Refuse a sum that does not fit."},
                        "acceptance_tests": ["tests/add_gives_the_exact_sum"]}),
            ),
        )
        .await;
    let item = queued["_key"].as_str().unwrap().to_string();
    assert_eq!(queued["state"], "queued");
    assert_eq!(queued["target"], json!(format!("code/{pid}.add")));
    assert_eq!(
        queued["acceptance_tests"],
        json!([format!("tests/{pid}.add_gives_the_exact_sum")])
    );
    // a session that is not wrapped by the CLI cannot claim it
    let (s, v) = cli
        .call(
            "POST",
            "/api/workflow/claim",
            Some(json!({"work_item": item})),
        )
        .await;
    assert_eq!(s, 403, "{v}");

    // ------------------------------------------------------------------ (e) kodehub agent start
    ada.ok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/agent_heartbeat_secs"),
        Some(json!({"value": 1})),
    )
    .await;
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    {
        use std::io::Write;
        let mut child = kodehub(home.path())
            .args([
                "config",
                "set",
                "--hub",
                &t.url,
                "--token-stdin",
                "--project",
                &pid,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{pat}\n").as_bytes())
            .unwrap();
        let o = tokio::task::block_in_place(|| child.wait_with_output().unwrap());
        assert!(o.status.success(), "{}", text(&o));
    }
    // Any shell command is an agent. This one is a script: (f) the five workflow tools through
    // the CLI's local MCP endpoint, (g) checkout, (h) one file edited and a new unit test,
    // handed in with `submit_change`, and its own test report.
    let script = r#"set -e
K="$KODEHUB_BIN"
# the endpoint the agent is given is an MCP endpoint on this machine, and the only credential
# it holds is good for that endpoint alone
curl -sf -X POST -H "Authorization: Bearer $KODEHUB_MCP_TOKEN" -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' "$KODEHUB_MCP_URL" > tools.json
echo "$KODEHUB_MCP_URL" > endpoint.txt
env | grep -c '^KODEHUB_TOKEN=' > leaked.txt || true
"$K" tool intro '{}' > intro.json
"$K" tool next_work '{}' > next.json
"$K" tool claim "{\"work_item\": \"$ITEM\"}" > claim.json
"$K" tool declare_intent "{\"work_item\": \"$ITEM\", \"nodes\": [\"code/add\"], \"description\": \"refuse overflow\"}" > intent.json
"$K" tool lock "{\"nodes\": [\"components/arithmetic\"], \"work_item\": \"$ITEM\"}" > lock.json
"$K" --json checkout > checkout.json
# stay alive long enough for the hub to see heartbeats while the work is held
sleep 4
F="$(find src -name 'add.rs')"
sed -i.bak 's/a + b/a.checked_add(b).expect("the sum fits in an i64")/' "$F" && rm "$F.bak"
T="$(dirname "$(find tests -name 'add_gives_the_exact_sum.rs')")/add_handles_negative_amounts.rs"
"$K" new-file "$T" --component arithmetic --tests-for code/add --verifies "$REQ"
printf '#[test]\nfn add_handles_negative_amounts() {\n    assert_eq!(add(-2, 3), 1);\n}\n' > "$T"
"$K" tool submit_change "{\"work_item\": \"$ITEM\"}" > submit.json
"$K" tool report_test_results "{\"work_item\": \"$ITEM\", \"platform\": \"$PLATFORM\", \"results\": [{\"test\": \"add_handles_negative_amounts\", \"status\": \"passed\"}]}" > report.json
"#;
    let root_before_agent = root_with_first_code.clone();
    let child = kodehub(home.path())
        .env("SHELL", "/bin/sh")
        .env("ITEM", &item)
        .env("REQ", &req_key)
        .env("PLATFORM", std::env::consts::OS)
        .args(["agent", "start", "--name", "scripted", "--dir"])
        .arg(work.path())
        .arg("--")
        .arg(script)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let sessions = || async {
        cli.ok("GET", "/api/agent-sessions", None)
            .await
            .as_array()
            .unwrap()
            .clone()
    };
    wait_for("the agent's heartbeats at the hub", 20, || async {
        sessions()
            .await
            .first()
            .is_some_and(|s| s["heartbeats"].as_i64().unwrap_or(0) >= 3)
    })
    .await;
    let live = sessions().await.remove(0);
    let session = live["_key"].as_str().unwrap().to_string();
    assert_eq!(live["live"], true, "{live}");
    assert_eq!(live["name"], "scripted");
    assert!(live["pid"].is_i64(), "the CLI reports the agent's process");
    // while it sleeps it holds the claim and the lock, as this session
    let held = cli
        .ok("GET", &format!("/api/work-items/{item}"), None)
        .await;
    assert_eq!(held["state"], "claimed", "{held}");
    assert_eq!(held["owner"], json!(format!("agent_sessions/{session}")));
    let locks = cli.ok("GET", "/api/workflow/locks", None).await;
    assert_eq!(
        locks["locks"][0]["holder"],
        json!(format!("agent_sessions/{session}")),
        "{locks}"
    );
    assert_eq!(locks["locks"][0]["node"], json!(component));
    let done = tokio::task::block_in_place(|| child.wait_with_output().unwrap());
    assert!(done.status.success(), "the agent failed: {}", text(&done));
    assert!(
        !text(&done).contains(&pat),
        "no credential is printed: {}",
        text(&done)
    );
    let file = |name: &str| work.path().join(name);

    // ------------------------------------------------------------------ (f) the workflow tools
    let tools = read_json(&file("tools.json"));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .expect("an MCP tools/list answer")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for tool in [
        "intro",
        "next_work",
        "claim",
        "declare_intent",
        "lock",
        "checkout",
        "submit_change",
        "report_test_results",
    ] {
        assert!(names.contains(&tool), "{tool} is offered: {names:?}");
    }
    let endpoint = std::fs::read_to_string(file("endpoint.txt")).unwrap();
    assert!(
        endpoint.starts_with("http://127.0.0.1:") && !t.url.contains(endpoint.trim()),
        "the agent talks to the CLI on this machine, not to the hub: {endpoint}"
    );
    assert_eq!(
        std::fs::read_to_string(file("leaked.txt")).unwrap().trim(),
        "0",
        "the agent is never given the hub's credential"
    );
    let intro = read_json(&file("intro.json"));
    assert!(
        intro["text"].as_str().unwrap().contains("submit"),
        "{intro}"
    );
    let next = read_json(&file("next.json"));
    assert_eq!(next["work_item"]["_key"], json!(item), "{next}");
    assert_eq!(
        next["work_item"]["target"],
        json!(format!("code/{pid}.add"))
    );
    let claim = read_json(&file("claim.json"));
    assert_eq!(claim["work_item"]["_key"], json!(item), "{claim}");
    assert!(claim["lease_expires"].is_string());
    let intent = read_json(&file("intent.json"));
    assert_eq!(intent["decision"], "proceed", "{intent}");
    let lock = read_json(&file("lock.json"));
    assert_eq!(lock["locks"][0]["node"], json!(component), "{lock}");
    assert_eq!(lock["locks"][0]["work_item"], json!(item), "{lock}");

    // ------------------------------------------------------------------ (g) checkout
    let checkout = read_json(&file("checkout.json"));
    assert_eq!(checkout["files"].as_array().unwrap().len(), 2, "{checkout}");
    let manifest = kodehub_cli::files::Manifest::load(work.path());
    assert_eq!(manifest.files.len(), 2, "the two checked-out nodes");
    assert_eq!(
        manifest.new.len(),
        1,
        "the file added with new-file has no node until its proposal is accepted (D-132): {manifest:?}"
    );
    let (code_path, _) = manifest
        .files
        .iter()
        .find(|(_, e)| e.node == format!("code/{pid}.add"))
        .expect("the manifest maps a path to the code node");
    assert_eq!(code_path, "src/accounting/ledger-service/arithmetic/add.rs");
    let on_disk = std::fs::read_to_string(work.path().join(code_path)).unwrap();

    // ------------------------------------------------------------------ (h) submit_change
    assert!(on_disk.contains("checked_add"), "{on_disk}");
    let submit = read_json(&file("submit.json"));
    assert_eq!(submit["accepted"], true, "{submit}");
    assert_eq!(submit["changed"].as_array().unwrap().len(), 2, "{submit}");
    assert_eq!(
        read_json(&file("report.json")),
        json!({"recorded": 1, "passed": 1, "failed": 0})
    );

    // ------------------------------------------------------------------ (i) review, tests, accept
    // The hub takes it from here: its own blind review (the recording's one answer), every
    // affected test against the proposed code, then acceptance, all or nothing.
    wait_for(
        "the hub to review, test and accept the change",
        240,
        || async {
            let w = cli
                .ok("GET", &format!("/api/work-items/{item}"), None)
                .await;
            let p = cli
                .ok("GET", &format!("/api/work-items/{item}/proposal"), None)
                .await;
            assert!(
                !matches!(p["state"].as_str(), Some("rejected") | Some("escalated")),
                "{p}"
            );
            w["state"] == "done" && p["state"] == "accepted"
        },
    )
    .await;
    let reviews: Vec<_> = recording
        .calls()
        .into_iter()
        .filter(|c| c.role == kodehub_agents::Role::Reviewer)
        .collect();
    assert_eq!(
        reviews.len(),
        1,
        "one blind review, answered by the recording"
    );
    assert!(
        reviews[0].input.contains("checked_add"),
        "the reviewer was shown the proposed code"
    );
    let proposal = cli
        .ok("GET", &format!("/api/work-items/{item}/proposal"), None)
        .await;
    assert_eq!(proposal["accepted_by"], "orchestrator");
    assert_eq!(proposal["reviews"][0]["source"], "engine_reviewer");
    assert_eq!(
        proposal["submitted_session"],
        json!(format!("agent_sessions/{session}"))
    );
    assert_eq!(proposal["test_results"].as_array().unwrap().len(), 2);
    assert!(proposal["test_results"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["status"] == "pass"));
    assert_eq!(proposal["checks"]["orphans_ok"], true);
    let after = ada
        .ok("GET", &format!("/api/releases/{release}"), None)
        .await;
    let root_after_agent = after["root_hash"].as_str().unwrap().to_string();
    assert_ne!(
        root_after_agent, root_before_agent,
        "the accepted change is in the release: its root hash changed"
    );
    let add = cli.ok("GET", "/api/symbols/add", None).await;
    assert!(
        add["version"]["body"]
            .as_str()
            .unwrap()
            .contains("checked_add"),
        "{add}"
    );
    assert_eq!(add["history"].as_array().unwrap().len(), 2);
    // a worker (its own identity, no database or storage credential) builds the release's
    // tests and runs them, and reports each result with the platform it ran on
    let worker_user = ada
        .ok(
            "POST",
            "/api/agent-users",
            Some(json!({"name": "build farm", "worker": true})),
        )
        .await;
    let worker_token = ada
        .ok(
            "POST",
            "/api/tokens",
            Some(json!({"agent": worker_user["key"], "name": "worker", "permission": "write"})),
        )
        .await["token"]
        .as_str()
        .unwrap()
        .to_string();
    let test_now = ada
        .ok("POST", "/api/test-now", Some(json!({"target": "project"})))
        .await;
    assert_eq!(test_now["state"], "queued", "{test_now}");
    // the scheduler hands the request off as a test run (its loop is one tick here)
    let handed = kodehub_scheduler::Scheduler::new(t.store.clone(), "s10-scheduler".into())
        .tick()
        .await
        .unwrap();
    assert!(handed >= 1, "the scheduler queued the run");
    let scratch = tempfile::tempdir().unwrap();
    {
        let r = &t.state.runner;
        let mut c = tokio::process::Command::new(bin("kodehub-worker"));
        c.arg("serve").arg("--once").env_clear();
        for k in [
            "PATH",
            "HOME",
            "TMPDIR",
            "CARGO_HOME",
            "RUSTUP_HOME",
            "USER",
        ] {
            if let Ok(v) = std::env::var(k) {
                c.env(k, v);
            }
        }
        c.env("KODEHUB_HUB_URL", &t.url)
            .env("KODEHUB_WORKER_TOKEN", &worker_token)
            .env("KODEHUB_WORKER_SCRATCH", scratch.path())
            .env("KODEHUB_HOME", &r.home)
            .env("KODEHUB_CARGO_TARGET", &r.cargo_target)
            .env("KODEHUB_PYENV", &r.pyenv);
        let out = c.output().await.expect("kodehub-worker starts");
        assert!(
            out.status.success(),
            "worker failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let runs = ada.ok("GET", "/api/work-items", None).await;
    let run_item = runs
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["agent_type"] == "test_run")
        .expect("the test run")
        .clone();
    assert!(run_item["result"]["tests"].as_u64().unwrap() >= 1);
    let runs: Vec<&Value> = runs
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["agent_type"] == "test_run")
        .collect();
    assert!(runs.iter().any(|w| w["kind"] == "test_now"));
    assert!(
        runs.iter().any(|w| w["kind"] == "version_landed"),
        "the accepted versions were scheduled for their formal run"
    );
    for w in &runs {
        let r = &w["result"];
        assert_eq!(w["state"], "done", "{w}");
        assert_eq!(r["failed"], 0, "{w}");
        assert_eq!(r["platform"], json!(std::env::consts::OS), "{w}");
        assert_eq!(
            r["worker"],
            json!(format!(
                "remote_agents/{}",
                worker_user["key"].as_str().unwrap()
            ))
        );
    }
    let results = ada.ok("GET", "/api/tests/results", None).await;
    let formal: Vec<&Value> = results
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["formal"] == true)
        .collect();
    assert!(formal.len() >= 2, "{results}");
    for l in &formal {
        assert_eq!(l["status"], "pass", "{l}");
        assert_eq!(l["platform"], json!(std::env::consts::OS), "{l}");
        assert_eq!(l["run_by"], "worker");
        assert_eq!(l["worker_name"], "build farm");
        assert_eq!(l["closure_hash"].as_str().unwrap().len(), 64);
    }
    for test in ["add_gives_the_exact_sum", "add_handles_negative_amounts"] {
        assert!(formal.iter().any(|l| l["test_name"] == test), "{test}");
    }

    // ------------------------------------------------------------------ (j) documentation
    // the accepted change left the documents of the node and of everything above it stale...
    for node in [&component, &container, &context] {
        assert_eq!(doc_state(node).await, "stale", "{node}");
    }
    let stale = ada
        .ok("GET", &format!("/api/documents?node={component}"), None)
        .await;
    assert_eq!(stale["stale"], true, "{stale}");
    let first_revision = stale["version"].as_str().unwrap().to_string();
    // ...and queued the documentation agent for exactly those, and a test author for the next
    // level of tests
    let queued_now: Vec<Value> = ada
        .ok("GET", "/api/work-items", None)
        .await
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["state"] == "queued")
        .cloned()
        .collect();
    let mut kinds: Vec<(String, String)> = queued_now
        .iter()
        .map(|w| {
            (
                w["agent_type"].as_str().unwrap().to_string(),
                w["target"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        vec![
            ("documentation".to_string(), component.clone()),
            ("documentation".to_string(), container.clone()),
            ("documentation".to_string(), context.clone()),
            ("test_author".to_string(), format!("code/{pid}.add")),
        ]
    );
    let before = recording.calls().len();
    let mut ticks = 0;
    while d.tick().await.unwrap() {
        ticks += 1;
        assert!(ticks <= 4, "four items, one per run");
    }
    assert_eq!(ticks, 4);
    let calls = recording.calls();
    let labels: Vec<String> = calls[before..].iter().map(|c| c.label.clone()).collect();
    assert!(
        labels.contains(&format!("document {component}")),
        "{labels:?}"
    );
    assert_eq!(
        calls[before..]
            .iter()
            .filter(|c| c.role == kodehub_agents::Role::Documentation)
            .count(),
        3
    );
    for node in [&component, &container, &context] {
        assert_eq!(doc_state(node).await, "current", "{node}");
    }
    let fresh = ada
        .ok("GET", &format!("/api/documents?node={component}"), None)
        .await;
    assert_eq!(fresh["stale"], false, "{fresh}");
    assert_ne!(fresh["version"], json!(first_revision), "a new revision");
    assert_eq!(
        fresh["written_by"],
        json!(format!("agents/{pid}.documentation"))
    );
    assert_eq!(fresh["written_against"], fresh["current_version"]);
    let revisions = ada
        .ok(
            "GET",
            &format!("/api/documents/revisions?node={component}"),
            None,
        )
        .await;
    assert_eq!(revisions.as_array().unwrap().len(), 2, "{revisions}");
    let leftover = ada.ok("GET", "/api/work-items", None).await;
    assert!(
        leftover
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["state"] == "done"),
        "every work item ended done"
    );

    // ------------------------------------------------------------------ (k) complete, deployed, frozen
    let rel = ada
        .ok("GET", &format!("/api/releases/{release}"), None)
        .await;
    assert_eq!(rel["complete"], true, "{rel}");
    assert_eq!(
        (&rel["tests_passed"], &rel["use_cases_passed"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(rel["state"], "open");
    let deploy = |env: &'static str| {
        let (ada, release) = (&ada, release.clone());
        async move {
            ada.ok(
                "POST",
                "/api/deployments",
                Some(json!({"release": release, "environment": env})),
            )
            .await
        }
    };
    let state_of = |key: &str| {
        let (ada, key) = (&ada, key.to_string());
        async move { ada.ok("GET", &format!("/api/releases/{key}"), None).await }
    };
    // an agent's token never deploys
    let (s, v) = cli
        .call(
            "POST",
            "/api/deployments",
            Some(json!({"release": release, "environment": "dev"})),
        )
        .await;
    assert_eq!(s, 403, "{v}");
    // the lowest environment leaves the release open
    let dev = deploy("dev").await;
    assert_eq!(dev["deployed"], true, "{dev}");
    assert_eq!(state_of(&release).await["state"], "open");
    // not two environments up at once
    let (s, v) = ada
        .call(
            "POST",
            "/api/deployments",
            Some(json!({"release": release, "environment": "qa"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    // beyond the lowest environment: frozen, and the next release opens from the same tree
    let test_env = deploy("test").await;
    assert_eq!(test_env["deployed"], true, "{test_env}");
    let frozen = state_of(&release).await;
    assert_eq!(frozen["state"], "frozen", "{frozen}");
    assert_eq!(frozen["frozen_reason"], "deployed to test");
    assert_eq!(frozen["label"], "0.1.0");
    assert_eq!(
        frozen["root_hash"],
        json!(root_after_agent),
        "freezing changes nothing in the release"
    );
    let all = ada.ok("GET", "/api/releases", None).await;
    assert_eq!(all.as_array().unwrap().len(), 2, "{all}");
    assert_eq!(all[0]["label"], "0.1.1");
    assert_eq!(all[0]["state"], "open");
    assert_eq!(all[0]["current"], true);
    assert_eq!(all[0]["based_on"], frozen["_id"]);
    let next_release = all[0]["_key"].as_str().unwrap().to_string();
    // a frozen release takes no work (hard rule 4)
    let (s, v) = ada
        .call(
            "POST",
            "/api/proposals",
            Some(json!({"title": "too late", "release": frozen["_id"]})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    // up the ladder, each through its gate; production waits for a person
    for env in ["qa", "preprod"] {
        let d = deploy(env).await;
        assert_eq!(d["deployed"], true, "{env}: {d}");
        assert_eq!(d["deployment"]["gate"]["ok"], true, "{env}: {d}");
    }
    let prod = deploy("prod").await;
    assert_eq!(prod["awaiting_approval"], true, "{prod}");
    assert_eq!(prod["deployment"]["release_label"], "0.1.0");
    let prod_key = prod["deployment"]["_key"].as_str().unwrap().to_string();
    let (s, _) = cli
        .call(
            "POST",
            &format!("/api/deployments/{prod_key}/approve"),
            None,
        )
        .await;
    assert_eq!(s, 403, "an agent cannot approve production");
    let approved = ada
        .ok(
            "POST",
            &format!("/api/deployments/{prod_key}/approve"),
            None,
        )
        .await;
    assert_eq!(approved["deployed"], true, "{approved}");
    let everywhere = state_of(&release).await;
    assert_eq!(
        everywhere["running_in"],
        json!(["dev", "preprod", "prod", "qa", "test"]),
        "{everywhere}"
    );
    // production holds exactly one running release
    let envs = ada.ok("GET", "/api/environments", None).await;
    let prod_env = envs
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "prod")
        .unwrap();
    assert_eq!(
        prod_env["running"].as_array().unwrap().len(),
        1,
        "{prod_env}"
    );
    assert_eq!(prod_env["running"][0]["release_label"], "0.1.0");
    assert_eq!(
        ada.ok("GET", &format!("/api/releases/{release}/verify"), None)
            .await["ok"],
        true
    );

    // ------------------------------------------------------------------ a hotfix
    let hotfix = ada
        .ok("POST", &format!("/api/releases/{release}/hotfix"), None)
        .await;
    assert_eq!(hotfix["label"], "0.1.2", "{hotfix}");
    assert_eq!(hotfix["state"], "open");
    assert_eq!(hotfix["hotfix_of"], frozen["_id"]);
    assert_eq!(hotfix["based_on"], frozen["_id"]);
    assert_eq!(
        hotfix["root_hash"],
        json!(root_after_agent),
        "it starts from the frozen tree"
    );
    assert_eq!(
        state_of(&next_release).await["current"],
        true,
        "the next release stays the current one"
    );
    assert_eq!(state_of(&release).await["state"], "frozen");

    // ------------------------------------------------------------------ (l) kodehub sync push
    let tmp = tempfile::tempdir().unwrap();
    let bare = tmp.path().join("remote.git");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let sync_dir = tmp.path().join("sync");
    std::fs::create_dir_all(&sync_dir).unwrap();
    let remote = bare.display().to_string();
    let sync = |args: &[&str]| {
        run(kodehub(home.path())
            .env("KODEHUB_WORKDIR", &sync_dir)
            .current_dir(&sync_dir)
            .args(args)
            .stdin(Stdio::null()))
    };
    let plan = must(sync(&["sync", "plan"]));
    assert!(plan.contains("granularity: release"), "{plan}");
    assert!(plan.contains("ready: release 0.1.0"), "{plan}");
    assert!(
        plan.contains("wait: release 0.1.1: open") && plan.contains("wait: release 0.1.2: open"),
        "open releases wait: {plan}"
    );
    let pushed = must(sync(&["sync", "push", "--remote", &remote]));
    assert!(pushed.contains("push: release 0.1.0 -> commit"), "{pushed}");
    let commits = |refname: &str| -> Vec<String> {
        git(&bare, &["rev-list", refname])
            .lines()
            .map(str::to_string)
            .collect()
    };
    let after_push = commits("refs/heads/main");
    assert_eq!(after_push.len(), 1, "one sync is one commit");
    assert_eq!(git(&bare, &["tag", "-l"]).trim(), "0.1.0");
    assert_eq!(
        git(&bare, &["rev-list", "-n", "1", "0.1.0"]).trim(),
        after_push[0],
        "the commit is tagged with the release's label"
    );
    let mut tree: Vec<String> = git(&bare, &["ls-tree", "-r", "--name-only", "refs/heads/main"])
        .lines()
        .map(str::to_string)
        .collect();
    tree.sort();
    assert_eq!(
        tree,
        vec![
            ".kodehub/manifest.json",
            "README.md",
            "docs/0.1.0.md",
            "src/accounting/README.md",
            "src/accounting/ledger-service/README.md",
            "src/accounting/ledger-service/arithmetic/README.md",
            "src/accounting/ledger-service/arithmetic/add.rs",
            "tests/accounting/ledger-service/arithmetic/add_gives_the_exact_sum.rs",
            "tests/accounting/ledger-service/arithmetic/add_handles_negative_amounts.rs",
        ],
        "the fixed layout"
    );
    let show = |path: &str| git(&bare, &["show", &format!("refs/heads/main:{path}")]);
    let code_file = "src/accounting/ledger-service/arithmetic/add.rs";
    assert!(
        show(code_file).contains("checked_add"),
        "{}",
        show(code_file)
    );
    assert!(
        show("src/accounting/ledger-service/arithmetic/README.md").contains("Arithmetic"),
        "the component's document is its README"
    );
    let synced: kodehub_cli::files::Manifest =
        serde_json::from_str(&show(".kodehub/manifest.json")).unwrap();
    assert_eq!(synced.files[code_file].node, format!("code/{pid}.add"));
    // pushing again changes nothing: there is nothing new to sync
    let again = must(sync(&["sync", "push", "--remote", &remote]));
    assert_eq!(commits("refs/heads/main"), after_push, "{again}");

    // ------------------------------------------------------------------ (m) a commit made in Git
    let dev = tmp.path().join("dev");
    git(tmp.path(), &["clone", "-q", &remote, "dev"]);
    let edited = std::fs::read_to_string(dev.join(code_file))
        .unwrap()
        .replace("the sum fits in an i64", "the sum fits");
    std::fs::write(dev.join(code_file), &edited).unwrap();
    git(&dev, &["add", "-A"]);
    git(
        &dev,
        &["commit", "-q", "-m", "Shorten the overflow message"],
    );
    git(&dev, &["push", "-q", "origin", "HEAD:main"]);
    let dev_commit = git(&dev, &["rev-parse", "HEAD"]).trim().to_string();
    let version_before_pull =
        cli.ok("GET", "/api/symbols/add", None).await["version"]["_key"].clone();
    let pulled = must(sync(&["sync", "pull", "--remote", &remote]));
    assert!(
        pulled.contains("-> work item wi-") && pulled.contains("against release 0.1.0"),
        "{pulled}"
    );
    let items = ada.ok("GET", "/api/work-items", None).await;
    let git_items: Vec<&Value> = items
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["kind"] == "git_change")
        .collect();
    assert_eq!(git_items.len(), 1, "one commit, one work item");
    let git_item = git_items[0];
    assert_eq!(git_item["based_on_release"], "0.1.0", "{git_item}");
    assert_eq!(
        git_item["task"]["based_on"]["root_hash"],
        json!(root_after_agent)
    );
    assert_eq!(git_item["git"]["commit"], json!(dev_commit));
    assert_eq!(git_item["state"], "queued");
    assert_eq!(
        git_item["task"]["nodes"],
        json!([format!("code/{pid}.add")])
    );
    assert_eq!(git_item["task"]["files"].as_array().unwrap().len(), 1);
    assert_eq!(git_item["task"]["files"][0]["path"], json!(code_file));
    assert!(git_item["task"]["files"][0]["content"]
        .as_str()
        .unwrap()
        .contains("the sum fits\")"));
    // Kodehub's code did not change: the commit waits, as work, for the usual gates
    let now = cli.ok("GET", "/api/symbols/add", None).await;
    assert_eq!(now["version"]["_key"], version_before_pull);
    assert!(now["version"]["body"]
        .as_str()
        .unwrap()
        .contains("the sum fits in an i64"));
    assert_eq!(now["history"].as_array().unwrap().len(), 2);
    for key in [&release, &next_release] {
        assert_eq!(
            state_of(key).await["root_hash"],
            json!(root_after_agent),
            "no release changed"
        );
    }
    // pulling again makes no second item for the same commit
    must(sync(&["sync", "pull", "--remote", &remote]));
    let again = ada.ok("GET", "/api/work-items", None).await;
    assert_eq!(
        again
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["kind"] == "git_change")
            .count(),
        1
    );

    // ------------------------------------------------------------------ backup and restore
    // (the administrator's: `tester` is the first account of this hub)
    let dump = tempfile::tempdir().unwrap();
    let to = dump.path().join("backup");
    let refused = run(kodehub(home.path()).args(["backup", "--to", to.to_str().unwrap()]));
    assert!(
        !refused.status.success() && text(&refused).contains("administrator"),
        "an agent's token cannot back the hub up: {}",
        text(&refused)
    );
    let admin_home = tempfile::tempdir().unwrap();
    let admin = |hub: &str, args: &[&str]| {
        run(kodehub(admin_home.path())
            .env("KODEHUB_PASSWORD", "password123")
            .args(["--server", hub, "--json"])
            .args(args)
            .args(["--user", "tester"]))
    };
    let backed_up = admin(&t.url, &["backup", "--to", to.to_str().unwrap()]);
    assert!(backed_up.status.success(), "{}", text(&backed_up));
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(to.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["format"], "kodehub-hub-backup/1");
    assert!(to.join("db/code_versions.json").exists());
    let empty = TestServer::start_with("s10rst", |st, _| st.dispatch = false).await;
    let restored = admin(&empty.url, &["restore", "--from", to.to_str().unwrap()]);
    assert!(restored.status.success(), "{}", text(&restored));
    let report: Value = serde_json::from_slice(&restored.stdout).unwrap();
    assert_eq!(report["restored"], true, "{report}");
    // the restored hub is the backup: the account signs in, and the project is as it was
    let login: Value = http
        .post(format!("{}/api/auth/login", empty.url))
        .json(&json!({"username": "ada", "password": "correct-horse-battery"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ada2 = Caller {
        hub: &empty.url,
        http: http.clone(),
        token: login["token"].as_str().expect("ada signs in").to_string(),
        project: Some(pid.clone()),
        app: true,
    };
    let there = ada2.ok("GET", "/api/releases", None).await;
    let here = ada.ok("GET", "/api/releases", None).await;
    let summary = |v: &Value| -> Vec<(String, String, String)> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["label"].as_str().unwrap().to_string(),
                    r["state"].as_str().unwrap().to_string(),
                    r["root_hash"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    assert_eq!(summary(&there), summary(&here));
    assert_eq!(summary(&there).len(), 3);
    assert_eq!(
        ada2.ok("GET", &format!("/api/releases/{release}/verify"), None)
            .await["ok"],
        true,
        "the restored release still hashes to its root"
    );
    let add2 = ada2.ok("GET", "/api/symbols/add", None).await;
    assert_eq!(add2["version"]["_key"], now["version"]["_key"]);
    assert_eq!(
        add2["version"]["content_hash"],
        now["version"]["content_hash"]
    );
    let doc2 = ada2
        .ok("GET", &format!("/api/documents?node={component}"), None)
        .await;
    assert_eq!(doc2["version"], fresh["version"]);
    assert_eq!(
        ada2.ok("GET", "/api/work-items", None)
            .await
            .as_array()
            .unwrap()
            .len(),
        again.as_array().unwrap().len()
    );
    empty.stop().await;

    // ------------------------------------------------------------------ (n) the audit log
    // (read by the hub's administrator: sign-up and project creation belong to no project)
    let audit = t.uok("GET", "/api/audit?limit=2000", None).await;
    let entries = audit.as_array().unwrap();
    let logged = |action: &str, actor: &str| {
        entries.iter().any(|a| {
            let act = a["action"].as_str().unwrap_or("");
            let matches = match action.split_once('*') {
                Some((head, tail)) => act.starts_with(head) && act.ends_with(tail),
                None => act == action,
            };
            matches && a["actor"].as_str().unwrap_or("") == actor
        })
    };
    let (person, agent) = ("users/ada", "remote_agents/agent-ada-laptop");
    let worker = format!("remote_agents/{}", worker_user["key"].as_str().unwrap());
    let doc_agent = format!("agents/{pid}.documentation");
    let steps: Vec<(&str, &str, &str)> = vec![
        ("(a) sign up", "POST /api/auth/register", ""),
        ("(a) agent user", "POST /api/agent-users", person),
        ("(a) personal access token", "POST /api/tokens", person),
        ("(b) project", "POST /api/projects", person),
        ("(c) design nodes", "POST /api/design/nodes", person),
        ("(c) requirement", "POST /api/requirements", person),
        ("(c) proposal", "POST /api/proposals", person),
        (
            "(c) code and test",
            "POST /api/work-items/*/proposal/versions",
            person,
        ),
        (
            "(c) review",
            "POST /api/work-items/*/proposal/reviews",
            person,
        ),
        ("(c) tests", "POST /api/work-items/*/proposal/test", person),
        (
            "(c) acceptance",
            "POST /api/work-items/*/proposal/accept",
            person,
        ),
        ("(d) work item", "POST /api/work-items", agent),
        ("(e) agent session", "POST /api/agent-sessions", agent),
        (
            "(e) heartbeat",
            "POST /api/agent-sessions/*/heartbeat",
            agent,
        ),
        ("(f) claim", "POST /api/workflow/claim", agent),
        ("(f) declare_intent", "POST /api/workflow/intent", agent),
        ("(f) lock", "POST /api/workflow/locks", agent),
        ("(g) checkout", "POST /api/workflow/checkout", agent),
        ("(h) submit_change", "POST /api/workflow/submit", agent),
        ("(h) test report", "POST /api/workflow/test-results", agent),
        (
            "(i) accepted by the hub",
            "proposal.accepted",
            "internal/orchestrator",
        ),
        ("(i) test run requested", "POST /api/test-now", person),
        ("(i) worker claim", "POST /api/worker/claim", &worker),
        ("(i) worker artifact", "worker.artifact", &worker),
        ("(i) worker results", "POST /api/worker/complete", &worker),
        ("(j) document written", "document.written", &doc_agent),
        ("(k) deployments", "POST /api/deployments", person),
        (
            "(k) production approval",
            "POST /api/deployments/*/approve",
            person,
        ),
        ("hotfix", "POST /api/releases/*/hotfix", person),
        ("(l) sync export", "POST /api/sync/export", agent),
        ("(l) sync recorded", "POST /api/sync/record", agent),
        ("(m) sync pull", "POST /api/sync/pull", agent),
    ];
    for (step, action, actor) in &steps {
        assert!(
            logged(action, actor),
            "no audit entry for {step}: `{action}` by `{actor}`"
        );
    }
    // the accepted change is named, with the release it went into
    let accepted_entry = entries
        .iter()
        .find(|a| a["action"] == "proposal.accepted")
        .unwrap();
    assert_eq!(accepted_entry["detail"]["work_item"], json!(item));
    assert_eq!(accepted_entry["project"], json!(pid));
    assert_eq!(
        accepted_entry["detail"]["release"],
        json!(format!("releases/{release}"))
    );
    // five deployments, each one in the log
    assert_eq!(
        entries
            .iter()
            .filter(|a| a["action"] == "POST /api/deployments" && a["status"] == 200)
            .count(),
        5
    );
    // an agent's actions are told from its person's, and from the hub's own agents'
    let class_of = |actor: &str| -> Vec<&str> {
        let mut c: Vec<&str> = entries
            .iter()
            .filter(|a| a["actor"] == actor)
            .filter_map(|a| a["actor_class"].as_str())
            .collect();
        c.sort();
        c.dedup();
        c
    };
    assert_eq!(class_of(person), ["human"]);
    assert_eq!(class_of(agent), ["external_agent"]);
    assert_eq!(class_of(&doc_agent), ["containerized_agent"]);
    assert!(entries
        .iter()
        .filter(|a| a["actor"] == agent)
        .all(|a| a["on_behalf_of"] == person));
    // the project's owner reads the project's trail; no credential is in any of it
    let own = ada
        .ok("GET", &format!("/api/audit?project={pid}&limit=2000"), None)
        .await;
    assert!(own.as_array().unwrap().len() > 30);
    assert!(own
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["project"] == json!(pid)));
    for (what, secret) in [
        ("the personal access token", pat.as_str()),
        ("the session token", ada_session.as_str()),
        ("the worker's token", worker_token.as_str()),
        ("the password", "correct-horse-battery"),
    ] {
        let leak = entries.iter().find(|a| a.to_string().contains(secret));
        assert!(
            leak.is_none(),
            "{what} is in the audit log: {}",
            leak.unwrap()
        );
    }
    t.stop().await;
}

/// Found by `make fresh-up`: on a hub nobody has signed up to, the smoke test's account is
/// the first one, so it is the system admin, and it could not take itself away again. The
/// only account of a hub can be deleted, which leaves the hub as new; an admin of a hub
/// with other people stays.
#[tokio::test]
async fn the_only_account_of_a_hub_can_leave_it_as_new() {
    let t = TestServer::start("s10solo").await;
    let users = |t: &TestServer| {
        let url = format!("{}/api/auth/status", t.url);
        async move {
            reqwest::get(url)
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    assert_eq!(users(&t).await["has_users"], true);

    // with a second person, the admin stays
    let (s, other) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(json!({"username": "second", "password": "second-password-1"})),
        )
        .await;
    assert_eq!(s, 200, "{other}");
    assert_eq!(other["user"]["is_admin"], false);
    let (s, v) = t.ui("DELETE", "/api/me", None).await;
    assert_eq!(s, 409, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("while other people have accounts"),
        "{v}"
    );
    let second = other["token"].as_str().unwrap().to_string();
    let (s, v) = t.req_as(Some(&second), "DELETE", "/api/me", None).await;
    assert_eq!(s, 200, "{v}");

    // alone again, and still not while it owns a project it made
    let made = t
        .uok("POST", "/api/projects", Some(json!({"name": "Mine"})))
        .await;
    let (s, v) = t.ui("DELETE", "/api/me", None).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("still owns 1"), "{v}");
    let (s, v) = t
        .ui(
            "DELETE",
            &format!("/api/projects/{}", made["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(s, 200, "{v}");
    // A project that does not say who made it (every project written before `created_by`
    // was stamped) is not one the hub made: it still refuses the deletion, and so does one
    // made by somebody else and handed over. Only what the hub itself made is released.
    let old = t
        .uok("POST", "/api/projects", Some(json!({"name": "Old Work"})))
        .await;
    let created_by = |t: &TestServer, set: &'static str| {
        let db = t.store.db.clone();
        async move {
            let rows = db
                .aql_raw(
                    &format!(
                        "FOR p IN projects FILTER p.name == 'Old Work' UPDATE p WITH {set} IN projects OPTIONS {{keepNull: false}} RETURN [NEW.owner, NEW.created_by]"
                    ),
                    json!({}),
                )
                .await
                .unwrap();
            assert_eq!(rows.len(), 1, "{rows:?}");
            rows[0].clone()
        }
    };
    for (set, stamped) in [
        ("{created_by: null}", Value::Null),
        (
            "{created_by: 'users/somebody-else'}",
            json!("users/somebody-else"),
        ),
    ] {
        let row = created_by(&t, set).await;
        assert_eq!(row[1], stamped, "{row}");
        let (s, v) = t.ui("DELETE", "/api/me", None).await;
        assert_eq!(s, 409, "created_by {stamped}: {v}");
        assert!(v["error"].as_str().unwrap().contains("still owns 1"), "{v}");
        // refused means nothing was touched: the account is there and still owns it
        let (s, me) = t.ui("GET", "/api/me", None).await;
        assert_eq!(s, 200, "{me}");
        let row = created_by(&t, "{}").await;
        assert!(
            row[0].as_str().is_some_and(|o| o.starts_with("users/")),
            "the project kept its owner: {row}"
        );
    }
    let (s, v) = t
        .ui(
            "DELETE",
            &format!("/api/projects/{}", old["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(s, 200, "{v}");
    // the hub's built-in first project is one it inherited by being first, not one it made
    let builtin = t.uok("GET", "/api/projects", None).await;
    assert_eq!(builtin.as_array().unwrap().len(), 1, "{builtin}");
    let makers = t
        .store
        .db
        .aql_raw("FOR p IN projects RETURN p.created_by", json!({}))
        .await
        .unwrap();
    assert_eq!(makers, vec![json!("system")], "the hub made it");
    // then the account goes, and the hub is as it was before anyone signed up
    let (s, v) = t.ui("DELETE", "/api/me", None).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(users(&t).await["has_users"], false);
    let (s, _) = t.ui("GET", "/api/me", None).await;
    assert_eq!(s, 401);
    let (s, first) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(json!({"username": "newcomer", "password": "newcomer-password-1"})),
        )
        .await;
    assert_eq!(s, 200, "{first}");
    assert_eq!(first["user"]["is_admin"], true);
    // and inherits the built-in project, as the first account of a new hub does
    let token = first["token"].as_str().unwrap();
    let (s, mine) = t.req_as(Some(token), "GET", "/api/projects", None).await;
    assert_eq!(s, 200, "{mine}");
    assert_eq!(mine.as_array().unwrap().len(), 1, "{mine}");
    assert_eq!(mine[0]["id"], builtin[0]["id"]);
    assert_eq!(mine[0]["owner"], "users/newcomer");
    t.stop().await;
}
