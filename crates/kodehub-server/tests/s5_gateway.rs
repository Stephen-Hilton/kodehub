//! Build spec O-5 (Local form), H-21, A7: `core-gateway` is the single entry point. It
//! authenticates and authorizes every API and MCP call, for people and agents alike, and the
//! orchestrator behind it serves nothing that did not come through it.
//!
//! The existing API suites run through the same gateway with `make test-gateway`
//! (`KODEHUB_TEST_VIA_GATEWAY=1`), which is how "the same calls return the same results" is
//! shown; this file tests what only a gateway can get wrong.
mod common;

use common::*;
use futures::StreamExt;
use kodehub_server::gateway::Gateway;
use serde_json::{json, Value};

/// A gateway whose orchestrator does not exist: an answer other than 502 was the gateway's own.
async fn gateway_without_orchestrator(t: &TestServer) -> String {
    let dead = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_url = format!("http://{}", dead.local_addr().unwrap());
    drop(dead);
    let gl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", gl.local_addr().unwrap());
    let g = Gateway::new(t.store.clone(), &dead_url, None, GATEWAY_SECRET);
    tokio::spawn(async move { kodehub_server::gateway::serve(gl, g).await.unwrap() });
    url
}

async fn call(
    http: &reqwest::Client,
    method: &str,
    url: &str,
    token: Option<&str>,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (u16, Value, reqwest::header::HeaderMap) {
    let mut r = http.request(reqwest::Method::from_bytes(method.as_bytes()).unwrap(), url);
    if let Some(t) = token {
        r = r.bearer_auth(t);
    }
    for (k, v) in headers {
        r = r.header(*k, *v);
    }
    if let Some(b) = body {
        r = r.json(&b);
    }
    let resp = r.send().await.unwrap();
    let (status, h) = (resp.status().as_u16(), resp.headers().clone());
    let text = resp.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
        h,
    )
}

#[tokio::test]
async fn the_gateway_itself_refuses_people_and_agents() {
    let t = TestServer::start_behind_gateway("gwrefuse").await;
    let gw = gateway_without_orchestrator(&t).await;
    let http = reqwest::Client::new();

    // no credential, a wrong one, and a revoked session: 401 from the gateway
    let (s, v, _) = call(&http, "GET", &format!("{gw}/api/map"), None, &[], None).await;
    assert_eq!((s, v["kind"].as_str()), (401, Some("unauthorized")), "{v}");
    let (s, _, _) = call(
        &http,
        "GET",
        &format!("{gw}/api/map"),
        Some("khp_not-a-token"),
        &[],
        None,
    )
    .await;
    assert_eq!(s, 401);
    let (s, _, _) = call(
        &http,
        "GET",
        &format!("{gw}/api/events?token=nope"),
        None,
        &[],
        None,
    )
    .await;
    assert_eq!(s, 401, "the token in a WebSocket URL is checked too");

    // an agent's permissions are checked at the gateway: a remote agent may not deploy
    let (s, v, _) = call(
        &http,
        "POST",
        &format!("{gw}/api/deployments"),
        Some(&t.pat),
        &[],
        Some(json!({})),
    )
    .await;
    assert_eq!((s, v["kind"].as_str()), (403, Some("forbidden")), "{v}");

    // a person's permissions are checked at the gateway: bob has no access to tester's project
    let (_, reg) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(json!({"username": "bob", "password": "password123"})),
        )
        .await;
    let bob = reg["token"].as_str().unwrap().to_string();
    let project = t.store.project_id().unwrap();
    let (s, v, _) = call(
        &http,
        "GET",
        &format!("{gw}/api/requirements?project={project}"),
        Some(&bob),
        &[],
        None,
    )
    .await;
    assert_eq!((s, v["kind"].as_str()), (403, Some("forbidden")), "{v}");

    // MCP without a token: 401 from the gateway, pointing at the OAuth metadata
    let (s, _, h) = call(
        &http,
        "POST",
        &format!("{gw}/mcp"),
        None,
        &[],
        Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})),
    )
    .await;
    assert_eq!(s, 401);
    assert!(h["www-authenticate"]
        .to_str()
        .unwrap()
        .contains("/.well-known/oauth-protected-resource"));

    // an unknown Host or browser origin is turned away before anything else
    let (s, _, _) = call(
        &http,
        "GET",
        &format!("{gw}/api/map"),
        Some(&t.session),
        &[("Origin", "https://evil.example")],
        None,
    )
    .await;
    assert_eq!(s, 403);

    // calls that pass the check are forwarded (and only those reach for the orchestrator)
    for (token, path) in [
        (Some(t.session.as_str()), "/api/map"),
        (Some(t.pat.as_str()), "/api/map"),
        (None, "/health"),
    ] {
        let (s, v, _) = call(&http, "GET", &format!("{gw}{path}"), token, &[], None).await;
        assert_eq!(
            (s, v["kind"].as_str()),
            (502, Some("bad_gateway")),
            "{path}: {v}"
        );
    }
    // with no web application configured, other paths are not served at all
    let (s, _, _) = call(&http, "GET", &format!("{gw}/index.html"), None, &[], None).await;
    assert_eq!(s, 404);
    t.stop().await;
}

#[tokio::test]
async fn the_orchestrator_serves_only_what_came_through_the_gateway() {
    let t = TestServer::start_behind_gateway("gwonly").await;
    let http = reqwest::Client::new();
    let direct = &t.orchestrator_url;
    assert_ne!(direct, &t.url);

    // straight to the orchestrator: refused, with or without a valid credential
    for token in [None, Some(t.session.as_str()), Some(t.pat.as_str())] {
        let (s, v, _) = call(&http, "GET", &format!("{direct}/api/me"), token, &[], None).await;
        assert_eq!(
            (s, v["kind"].as_str()),
            (401, Some("gateway_required")),
            "{v}"
        );
    }
    let (s, _, _) = call(
        &http,
        "POST",
        &format!("{direct}/api/auth/login"),
        None,
        &[],
        Some(json!({"username": "tester", "password": "password123"})),
    )
    .await;
    assert_eq!(s, 401, "even sign-in goes through the gateway");
    let (s, _, _) = call(
        &http,
        "POST",
        &format!("{direct}/mcp"),
        Some(&t.pat),
        &[],
        Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})),
    )
    .await;
    assert_eq!(s, 401, "MCP too");
    // a verdict without the gateway's secret is worth nothing
    let me = t.store.authenticate(&t.session).await.unwrap();
    let forged = kodehub_server::auth::Verdict {
        principal: me,
        project: None,
    }
    .encode();
    let (s, _, _) = call(
        &http,
        "GET",
        &format!("{direct}/api/me"),
        None,
        &[("x-kodehub-auth", &forged)],
        None,
    )
    .await;
    assert_eq!(s, 401);
    let (s, _, _) = call(
        &http,
        "GET",
        &format!("{direct}/api/me"),
        None,
        &[("x-kodehub-auth", &forged), ("x-kodehub-gateway", "guess")],
        None,
    )
    .await;
    assert_eq!(s, 401);
    // the probe is all the orchestrator answers on its own
    let (s, v, _) = call(&http, "GET", &format!("{direct}/health"), None, &[], None).await;
    assert_eq!((s, v["status"].as_str()), (200, Some("ok")));

    // through the gateway a client cannot speak for the gateway: bob sends tester's verdict
    // and is still bob
    let (_, reg) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(json!({"username": "bob", "password": "password123"})),
        )
        .await;
    let bob = reg["token"].as_str().unwrap().to_string();
    let (s, v, _) = call(
        &http,
        "GET",
        &format!("{}/api/me", t.url),
        Some(&bob),
        &[
            ("x-kodehub-auth", &forged),
            ("x-kodehub-gateway", GATEWAY_SECRET),
        ],
        None,
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(v["principal"]["user"], "bob", "{v}");
    // and with no credential of his own the forged verdict gets him nothing
    let (s, _, _) = call(
        &http,
        "GET",
        &format!("{}/api/me", t.url),
        None,
        &[
            ("x-kodehub-auth", &forged),
            ("x-kodehub-gateway", GATEWAY_SECRET),
        ],
        None,
    )
    .await;
    assert_eq!(s, 401);
    t.stop().await;
}

#[tokio::test]
async fn api_mcp_and_events_work_through_the_gateway() {
    let t = TestServer::start_behind_gateway("gwpass").await;
    let http = reqwest::Client::new();

    // the events WebSocket is passed through after the same check
    let ws_url = t.url.replace("http://", "ws://") + "/api/events?token=" + &t.pat;
    let (mut ws, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();
    assert!(ws
        .next()
        .await
        .unwrap()
        .unwrap()
        .to_string()
        .contains("hello"));
    let bad = t.url.replace("http://", "ws://") + "/api/events?token=wrong";
    assert!(tokio_tungstenite::connect_async(&bad).await.is_err());

    // a person is who they are behind the gateway (the orchestrator takes the gateway's
    // verdict)
    let me = t.uok("GET", "/api/me", None).await;
    assert_eq!(
        (me["human"].clone(), me["principal"]["user"].clone()),
        (json!(true), json!("tester"))
    );

    // a write through the gateway lands, is scoped to its project, and reaches the socket
    let r = t
        .ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    assert!(r["symbols_created"].as_u64().unwrap() > 10);
    let ev = ws.next().await.unwrap().unwrap().to_string();
    assert!(ev.contains("node.changed"), "{ev}");
    let n = t
        .ok("GET", "/api/node?id=code/verify_credentials", None)
        .await;
    assert_eq!(n["display_name"], "verify_credentials");

    // a human-only action: the person in the app may, the agent may not, and a client cannot
    // claim to be the app
    let (s, v) = t
        .ui(
            "PATCH",
            "/api/settings/agents",
            Some(json!({"token_env": "ANTHROPIC_API_KEY"})),
        )
        .await;
    assert_eq!(
        s, 400,
        "the person reaches the handler (which refuses this value): {v}"
    );
    let (s, _, _) = call(
        &http,
        "PATCH",
        &format!("{}/api/settings/agents", t.url),
        Some(&t.pat),
        &[
            ("x-kodehub-ui", t.state.ui_token.as_str()),
            ("Origin", "http://localhost:1420"),
        ],
        Some(json!({"token_env": "ANTHROPIC_API_KEY"})),
    )
    .await;
    assert_eq!(s, 403);

    // MCP through the gateway: the tools call the API as the caller, through the gateway again
    let mcp = |body: Value| {
        let (http, url, tok) = (http.clone(), format!("{}/mcp", t.url), t.pat.clone());
        async move {
            http.post(url)
                .bearer_auth(tok)
                .json(&body)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let init = mcp(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}})).await;
    assert_eq!(init["result"]["serverInfo"]["name"], "kodehub");
    let list = mcp(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "list_requirements", "arguments": {}}})).await;
    assert_eq!(list["result"]["isError"], false, "{list}");
    assert!(list["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("R1 — Generic failure"));

    // every action is audited once, by the orchestrator, with the caller the gateway named
    let audit = t.uok("GET", "/api/audit", None).await;
    let seeds: Vec<&Value> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["action"] == "POST /api/seed")
        .collect();
    assert_eq!(seeds.len(), 1, "{seeds:?}");
    // (the test helper seeds as the person: a remote agent may not)
    assert_eq!(seeds[0]["actor_class"], "human", "{seeds:?}");
    assert_eq!(seeds[0]["status"], 200, "{seeds:?}");
    t.stop().await;
}

#[tokio::test]
async fn the_web_application_is_served_through_the_gateway() {
    let t = TestServer::start_behind_gateway("gwweb").await;
    // core-web: static files, index.html for the application's own routes
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), "<div id=\"root\"></div>").unwrap();
    std::fs::create_dir_all(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/app.js"), "console.log(1)").unwrap();
    let wl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web_url = format!("http://{}", wl.local_addr().unwrap());
    let web = kodehub_server::web_router(dir.path());
    tokio::spawn(async move { axum::serve(wl, web).await.unwrap() });
    let gl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw = format!("http://{}", gl.local_addr().unwrap());
    let g = Gateway::new(
        t.store.clone(),
        &t.orchestrator_url,
        Some(&web_url),
        GATEWAY_SECRET,
    );
    tokio::spawn(async move { kodehub_server::gateway::serve(gl, g).await.unwrap() });

    let http = reqwest::Client::new();
    let get = |p: &str| {
        let (http, u) = (http.clone(), format!("{gw}{p}"));
        async move {
            let r = http.get(u).send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    assert_eq!(get("/").await, (200, "<div id=\"root\"></div>".to_string()));
    assert_eq!(
        get("/assets/app.js").await,
        (200, "console.log(1)".to_string())
    );
    assert_eq!(get("/design/some/route").await.1, "<div id=\"root\"></div>");
    // the web container has no API: an API path never falls through to it
    let (s, body) = get("/api/map").await;
    assert_eq!(s, 401, "{body}");
    let (s, body) = get("/health").await;
    assert_eq!(s, 200);
    assert!(body.contains("\"connected\":true"), "{body}");
    t.stop().await;
}
