//! Build spec O-5, O-1, O-9 (plan step S9, criteria 1 and 2): a gateway in forward mode.
//!
//! A customer's own cluster has a `core-gateway` that forwards to the hosted core. It accepts
//! the same calls and returns the same results as the core's own gateway; the core alone
//! grants locks and claims; and a write counts only when the core confirmed it.
//!
//! The existing API suites run through a forwarding gateway with `make test-forward`
//! (`KODEHUB_TEST_VIA_FORWARD=1`); this file tests what only forwarding can get wrong.
mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::*;
use futures::StreamExt;
use kodehub_server::gateway::Gateway;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn call(
    http: &reqwest::Client,
    method: &str,
    url: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (u16, Value) {
    let mut r = http.request(reqwest::Method::from_bytes(method.as_bytes()).unwrap(), url);
    if let Some(t) = token {
        r = r.bearer_auth(t);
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

/// What the CLI does before it starts an agent: a session credential, through `gw`.
async fn wrap(http: &reqwest::Client, gw: &str, pat: &str, name: &str) -> (String, String) {
    let (s, v) = call(
        http,
        "POST",
        &format!("{gw}/api/agent-sessions"),
        Some(pat),
        Some(json!({"pid": 1, "host": name, "command": "agent", "name": name})),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    (
        v["token"].as_str().unwrap().to_string(),
        v["session"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn a_forwarding_gateway_answers_as_the_cores_own_gateway_does() {
    let t = TestServer::start_behind_forward("s9fwd").await;
    assert_ne!(
        t.url, t.gateway_url,
        "callers come through a second gateway"
    );
    // the forwarding gateway holds no database: it cannot own a lock, a claim or a node
    assert!(Gateway::forwarding(&t.gateway_url, None).store.is_none());
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let http = reqwest::Client::new();
    let (fwd, core) = (t.url.as_str(), t.gateway_url.as_str());

    // reads: the same status and the same body, whichever gateway is asked
    for path in [
        "/api/map",
        "/api/requirements",
        "/api/symbols",
        "/api/releases",
        "/api/workflow/intro",
        "/api/queue/stats",
        "/api/ontology",
        "/api/me",
        "/api/nodes/nope",
        "/api/symbols/does-not-exist",
    ] {
        let a = call(&http, "GET", &format!("{fwd}{path}"), Some(&t.pat), None).await;
        let b = call(&http, "GET", &format!("{core}{path}"), Some(&t.pat), None).await;
        assert_eq!(
            a.0, b.0,
            "{path}: status through the forwarder and the core"
        );
        assert_eq!(a.1, b.1, "{path}: body through the forwarder and the core");
    }
    // refusals are the core's, unchanged: no credential, a bad one, a remote agent deploying
    for (method, path, token, want) in [
        ("GET", "/api/map", None, 401),
        ("GET", "/api/map", Some("khp_not-a-token"), 401),
        ("POST", "/api/deployments", Some(t.pat.as_str()), 403),
        ("POST", "/api/workflow/claim", Some(t.pat.as_str()), 403),
    ] {
        let body = (method == "POST").then(|| json!({}));
        let a = call(&http, method, &format!("{fwd}{path}"), token, body.clone()).await;
        let b = call(&http, method, &format!("{core}{path}"), token, body).await;
        assert_eq!(a.0, want, "{method} {path}: {}", a.1);
        assert_eq!(a, b, "{method} {path}");
    }
    // a client cannot speak for a gateway through the forwarder either
    let r = http
        .get(format!("{fwd}/api/map"))
        .header("x-kodehub-gateway", GATEWAY_SECRET)
        .header(
            "x-kodehub-auth",
            "eyJwcmluY2lwYWwiOnsidXNlciI6InRlc3RlciJ9fQ==",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401, "reserved headers are dropped");

    // a write made through the forwarder is in the core, and read back through either
    let (s, v) = call(
        &http,
        "POST",
        &format!("{fwd}/api/requirements"),
        Some(&t.pat),
        Some(
            json!({"_key": "s9-forwarded", "title": "Made through a forwarding gateway",
                    "statement": "The hosted core stores what the customer's gateway forwards."}),
        ),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    for gw in [fwd, core] {
        let (s, v) = call(
            &http,
            "GET",
            &format!("{gw}/api/requirements/s9-forwarded"),
            Some(&t.pat),
            None,
        )
        .await;
        assert_eq!(s, 200, "{v}");
        assert_eq!(v["title"], "Made through a forwarding gateway", "{v}");
    }

    // MCP: the same tool list, and a tool call answered by the core
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let a = call(
        &http,
        "POST",
        &format!("{fwd}/mcp"),
        Some(&t.pat),
        Some(list.clone()),
    )
    .await;
    let b = call(
        &http,
        "POST",
        &format!("{core}/mcp"),
        Some(&t.pat),
        Some(list),
    )
    .await;
    assert_eq!(a.0, 200, "{}", a.1);
    assert!(a.1["result"]["tools"].as_array().unwrap().len() > 10);
    assert_eq!(a, b, "the MCP tool list through the forwarder and the core");
    let (s, v) = call(
        &http,
        "POST",
        &format!("{fwd}/mcp"),
        Some(&t.pat),
        Some(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                    "params": {"name": "intro", "arguments": {}}})),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_ne!(v["result"]["isError"], true, "{v}");
    let (s, _) = call(&http, "POST", &format!("{fwd}/mcp"), None, Some(json!({}))).await;
    assert_eq!(
        s, 401,
        "MCP without a token is refused by the core's gateway"
    );

    // events stream through both gateways (a WebSocket is passed on as it is)
    let ws_url = format!(
        "{}/api/events?token={}",
        fwd.replace("http://", "ws://"),
        t.session
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();
    t.state.events.emit("s9.forward", json!({"n": 1}));
    let mut seen = false;
    for _ in 0..20 {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
            .await
            .expect("an event within five seconds");
        let Some(Ok(m)) = msg else { break };
        if m.to_text().is_ok_and(|x| x.contains("s9.forward")) {
            seen = true;
            break;
        }
    }
    assert!(seen, "the event reached the client through the forwarder");
    t.stop().await;
}

#[tokio::test]
async fn locks_and_claims_are_granted_by_the_core_alone() {
    // two customer clusters, each with its own forwarding gateway, one hosted core
    let t = TestServer::start_with("s9locks", |st, _| st.dispatch = false).await;
    let core = if t.gateway_url == t.orchestrator_url {
        t.url.clone()
    } else {
        t.gateway_url.clone()
    };
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let gw_a = TestServer::forwarding_gateway(&core).await;
    let gw_b = TestServer::forwarding_gateway(&core).await;
    let http = reqwest::Client::new();
    let item = t
        .ok(
            "POST",
            "/api/work-items",
            Some(
                json!({"agent_type": "coding", "kind": "implement", "target": "code/hash_password",
                        "acceptance_tests": ["tests/test_hashes_are_salted_argon2id"]}),
            ),
        )
        .await["_key"]
        .as_str()
        .unwrap()
        .to_string();
    let (tok_a, ses_a) = wrap(&http, &gw_a, &t.pat, "machine-a").await;
    let (tok_b, ses_b) = wrap(&http, &gw_b, &t.pat, "machine-b").await;

    // both agents ask for the same item at the same moment, each through its own gateway
    let claim = |gw: String, tok: String| {
        let (http, item) = (http.clone(), item.clone());
        async move {
            call(
                &http,
                "POST",
                &format!("{gw}/api/workflow/claim"),
                Some(&tok),
                Some(json!({"work_item": item})),
            )
            .await
        }
    };
    let (a, b) = tokio::join!(
        claim(gw_a.clone(), tok_a.clone()),
        claim(gw_b.clone(), tok_b.clone())
    );
    let won: Vec<bool> = [&a, &b].iter().map(|r| r.0 == 200).collect();
    assert_eq!(
        won.iter().filter(|w| **w).count(),
        1,
        "exactly one claim is granted: {a:?} {b:?}"
    );
    let (winner_gw, winner_tok, winner_ses, loser_gw, loser_tok) = if won[0] {
        (&gw_a, &tok_a, &ses_a, &gw_b, &tok_b)
    } else {
        (&gw_b, &tok_b, &ses_b, &gw_a, &tok_a)
    };
    let loser = if won[0] { &b } else { &a };
    assert_eq!(loser.0, 409, "{loser:?}");
    assert_eq!(
        t.store.work_item(&item).await.unwrap()["owner"],
        json!(format!("agent_sessions/{winner_ses}")),
        "the core holds the claim"
    );

    // the lock: granted to the claim's holder, refused to the other, and both gateways show
    // the same holder because there is one set of locks
    let (s, v) = call(
        &http,
        "POST",
        &format!("{winner_gw}/api/workflow/locks"),
        Some(winner_tok),
        Some(json!({"nodes": ["code/hash_password"], "work_item": item})),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = call(
        &http,
        "POST",
        &format!("{loser_gw}/api/workflow/locks"),
        Some(loser_tok),
        Some(json!({"nodes": ["code/hash_password"]})),
    )
    .await;
    assert!(
        s == 409 || s == 423,
        "the second lock is refused by the core: {s} {v}"
    );
    let seen_a = call(
        &http,
        "GET",
        &format!("{gw_a}/api/workflow/locks"),
        Some(&t.pat),
        None,
    )
    .await;
    let seen_b = call(
        &http,
        "GET",
        &format!("{gw_b}/api/workflow/locks"),
        Some(&t.pat),
        None,
    )
    .await;
    assert_eq!(seen_a, seen_b);
    let locks = seen_a.1["locks"].as_array().unwrap();
    assert_eq!(locks.len(), 1, "{locks:?}");
    assert!(
        locks[0].to_string().contains(winner_ses.as_str()),
        "{locks:?}"
    );
    t.stop().await;
}

/// A link to the core that can be cut. While it is cut, connections already open are dropped,
/// and a new one is accepted, its request read, and closed before anything reaches the core,
/// as when the core dies in the middle of a call. `calls` counts the requests that were cut.
struct Link {
    url: String,
    cut: tokio::sync::watch::Sender<bool>,
    calls: Arc<AtomicUsize>,
}

async fn cuttable_link(core: &str) -> Link {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let (cut, is_cut) = tokio::sync::watch::channel(false);
    let calls = Arc::new(AtomicUsize::new(0));
    let target = core.trim_start_matches("http://").to_string();
    let n = calls.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut down, _)) = l.accept().await else {
                return;
            };
            let (target, mut is_cut, n) = (target.clone(), is_cut.clone(), n.clone());
            tokio::spawn(async move {
                if *is_cut.borrow() {
                    // take the request, answer nothing
                    let mut buf = [0u8; 4096];
                    let _ = down.read(&mut buf).await;
                    n.fetch_add(1, Ordering::SeqCst);
                    let _ = down.shutdown().await;
                    return;
                }
                if let Ok(mut up) = tokio::net::TcpStream::connect(&target).await {
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut down, &mut up) => {}
                        _ = is_cut.wait_for(|c| *c) => {}
                    }
                }
            });
        }
    });
    Link { url, cut, calls }
}

#[tokio::test]
async fn a_write_the_core_did_not_confirm_is_an_error_and_nothing_is_stored() {
    let t = TestServer::start_behind_gateway("s9cut").await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let link = cuttable_link(&t.gateway_url).await;
    let cuts = link.calls.clone();
    let gw = TestServer::forwarding_gateway(&link.url).await;
    // every request opens its own connection, so a cut link is seen at once
    let http = reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()
        .unwrap();
    let req = |id: &str| {
        json!({"_key": id, "title": format!("Requirement {id}"),
               "statement": "A write counts only when the core confirmed it."})
    };
    let audit_rows = || async {
        t.store
            .db
            .aql_raw("RETURN LENGTH(audit_log)", json!({}))
            .await
            .unwrap()[0]
            .as_u64()
            .unwrap()
    };

    // the link is up: the write is confirmed and stored
    let (s, v) = call(
        &http,
        "POST",
        &format!("{gw}/api/requirements"),
        Some(&t.pat),
        Some(req("s9-confirmed")),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let before = t.ok("GET", "/api/requirements", None).await;
    let audit_before = audit_rows().await;

    // the core goes away in the middle of the next write
    link.cut.send(true).unwrap();
    let (s, v) = call(
        &http,
        "POST",
        &format!("{gw}/api/requirements"),
        Some(&t.pat),
        Some(req("s9-lost")),
    )
    .await;
    assert_eq!(s, 502, "the client is told the write did not happen: {v}");
    assert_eq!(v["kind"], "core_unreachable", "{v}");
    assert_eq!(v["confirmed"], false, "{v}");
    assert!(v["error"].as_str().unwrap().contains("did not confirm"));
    assert_eq!(
        cuts.load(Ordering::SeqCst),
        1,
        "a write is sent once, never again by the gateway"
    );
    // a read is asked twice before the gateway gives up
    let (s, v) = call(
        &http,
        "GET",
        &format!("{gw}/api/requirements"),
        Some(&t.pat),
        None,
    )
    .await;
    assert_eq!((s, v["kind"].as_str()), (502, Some("core_unreachable")));
    assert_eq!(cuts.load(Ordering::SeqCst), 3, "one write and two reads");
    // a claim cannot be granted without the core (O-10's reservoir is not built: D-073)
    let (s, v) = call(
        &http,
        "POST",
        &format!("{gw}/api/workflow/claim"),
        Some(&t.pat),
        Some(json!({})),
    )
    .await;
    assert_eq!(s, 502, "no claim is granted by a gateway on its own: {v}");

    // nothing was stored: the core, asked directly, has exactly what it had
    let after = t.ok("GET", "/api/requirements", None).await;
    assert_eq!(before, after);
    let (s, _) = t.req("GET", "/api/requirements/s9-lost", None).await;
    assert_eq!(s, 404);
    assert_eq!(
        audit_rows().await,
        audit_before,
        "no action reached the core"
    );

    // the link comes back: the same write, sent again by the caller, is made once
    link.cut.send(false).unwrap();
    let (s, v) = call(
        &http,
        "POST",
        &format!("{gw}/api/requirements"),
        Some(&t.pat),
        Some(req("s9-lost")),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (s, _) = t.req("GET", "/api/requirements/s9-lost", None).await;
    assert_eq!(s, 200);

    // a core that is not there at all
    let dead = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_url = format!("http://{}", dead.local_addr().unwrap());
    drop(dead);
    let gw = TestServer::forwarding_gateway(&dead_url).await;
    let (s, v) = call(
        &http,
        "POST",
        &format!("{gw}/api/requirements"),
        Some(&t.pat),
        Some(req("s9-nowhere")),
    )
    .await;
    assert_eq!((s, v["kind"].as_str()), (502, Some("core_unreachable")));
    t.stop().await;
}

#[tokio::test]
async fn one_core_serves_several_people_and_agents_under_their_roles_and_audits_each_action() {
    // O-1, O-9: one hosted core, reached from two machines; an owner, a contributor with
    // write access, a reader, and an agent. Roles apply to all of them; every action is
    // in the audit log under the name of who made it.
    let t = TestServer::start_behind_forward("s9team").await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let other_machine = TestServer::forwarding_gateway(&t.gateway_url).await;
    let http = reqwest::Client::new();
    let project = t.store.project_id().unwrap();
    let mut tokens = std::collections::BTreeMap::new();
    for (name, permission) in [("wendy", "write"), ("rita", "read")] {
        let (s, v) = call(
            &http,
            "POST",
            &format!("{other_machine}/api/auth/register"),
            None,
            Some(json!({"username": name, "password": "password123"})),
        )
        .await;
        assert_eq!(s, 200, "{v}");
        tokens.insert(name, v["token"].as_str().unwrap().to_string());
        t.uok(
            "PUT",
            &format!("/api/projects/{project}/shares"),
            Some(json!({"grantee": format!("user:{name}"), "permission": permission})),
        )
        .await;
    }
    let scoped = |path: &str| format!("{other_machine}{path}?project={project}");
    let new_req = |id: &str| json!({"_key": id, "title": format!("Requirement {id}"), "statement": "Shared work."});

    // the contributor writes; the reader reads and is refused a write; a stranger sees nothing
    let (s, v) = call(
        &http,
        "POST",
        &scoped("/api/requirements"),
        Some(&tokens["wendy"]),
        Some(new_req("s9-by-wendy")),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = call(
        &http,
        "GET",
        &scoped("/api/requirements/s9-by-wendy"),
        Some(&tokens["rita"]),
        None,
    )
    .await;
    assert_eq!(s, 200, "a reader sees what the contributor wrote: {v}");
    let (s, v) = call(
        &http,
        "POST",
        &scoped("/api/requirements"),
        Some(&tokens["rita"]),
        Some(new_req("s9-by-rita")),
    )
    .await;
    assert_eq!((s, v["kind"].as_str()), (403, Some("forbidden")), "{v}");
    let (_, v) = call(
        &http,
        "POST",
        &format!("{other_machine}/api/auth/register"),
        None,
        Some(json!({"username": "sam", "password": "password123"})),
    )
    .await;
    let sam = v["token"].as_str().unwrap().to_string();
    let (s, _) = call(&http, "GET", &scoped("/api/requirements"), Some(&sam), None).await;
    assert_eq!(s, 403, "no share, no access");

    // the agent works under the agent's rules: it adds work, and may not deploy
    let (s, v) = call(
        &http,
        "POST",
        &format!("{other_machine}/api/work-items"),
        Some(&t.pat),
        Some(
            json!({"agent_type": "coding", "kind": "implement", "target": "code/hash_password",
                    "acceptance_tests": ["tests/test_hashes_are_salted_argon2id"]}),
        ),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    let (s, _) = call(
        &http,
        "POST",
        &format!("{other_machine}/api/deployments"),
        Some(&t.pat),
        Some(json!({"release": "r1", "environment": "dev"})),
    )
    .await;
    assert_eq!(s, 403);

    // every action above is in the core's audit log, with its actor and its outcome
    let log = t.uok("GET", "/api/audit?limit=500", None).await;
    let rows = log
        .as_array()
        .or(log["entries"].as_array())
        .unwrap()
        .clone();
    let has = |who: &str, action: &str, status: u64| {
        rows.iter().any(|r| {
            r.to_string().contains(who)
                && r["action"].as_str().is_some_and(|a| a.starts_with(action))
                && r["status"].as_u64() == Some(status)
        })
    };
    assert!(
        has("wendy", "POST /api/requirements", 200),
        "the contributor's write: {rows:?}"
    );
    assert!(
        has("mcp", "POST /api/work-items", 200),
        "the agent's work item"
    );
    assert!(has("tester", "PUT /api/projects/", 200), "the shares");
    assert!(has("tester", "POST /api/seed", 200), "the owner's import");
    // refusals are made before the hub acts, so the refused calls changed nothing
    let (s, _) = t.req("GET", "/api/requirements/s9-by-rita", None).await;
    assert_eq!(s, 404);
    t.stop().await;
}
