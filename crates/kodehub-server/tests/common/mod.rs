#![allow(dead_code)]
use std::path::PathBuf;

use kodehub_core::config::Config;
use kodehub_runner::Runner;
use kodehub_server::AppState;
use kodehub_store::testutil::temp_store;
use kodehub_store::Store;
use serde_json::Value;

pub fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

pub fn runner() -> Runner {
    let base_dir = repo().join(".kode/test");
    let mut r = Runner::new(base_dir.join(format!("home-{}", uuid::Uuid::new_v4().simple())));
    r.cargo_target = base_dir.join("cargo-target");
    r.pyenv = base_dir.join("pyenv");
    std::fs::create_dir_all(&r.home).unwrap();
    r
}

/// The secret the test gateway and its orchestrator share.
pub const GATEWAY_SECRET: &str = "test-gateway-secret-0123456789";

pub struct TestServer {
    /// Where callers reach the hub: the server itself, or its gateway.
    pub url: String,
    /// The server behind the gateway (the same as `url` when there is no gateway).
    pub orchestrator_url: String,
    /// The hub's own gateway. The same as `url` unless callers come through a second gateway
    /// in forward mode.
    pub gateway_url: String,
    pub store: Store,
    pub state: AppState,
    http: reqwest::Client,
    /// Session token of the signed-in human (`tester`, the system admin).
    pub session: String,
    /// Personal access token of an external agent user acting for `tester`.
    pub pat: String,
}

impl TestServer {
    /// A key or id qualified for the store's active project (`x` → `<project>.x`,
    /// `symbols/x` → `symbols/<project>.x`).
    pub fn q(&self, x: &str) -> String {
        if x.contains('/') {
            self.store.db.qid(x).unwrap()
        } else {
            self.store.db.pkey(x).unwrap()
        }
    }

    pub async fn start(prefix: &str) -> TestServer {
        Self::start_with(prefix, |_, _| {}).await
    }

    /// `KODEHUB_TEST_VIA_GATEWAY=1` puts `core-gateway` in front of every test server, so a
    /// whole suite can be run through it (`make test-gateway`). `KODEHUB_TEST_VIA_FORWARD=1`
    /// adds a second gateway in forward mode in front of that one (`make test-forward`, build
    /// spec O-5): callers then reach the hub as a customer's cluster reaches a hosted core.
    pub async fn start_with(prefix: &str, f: impl FnOnce(&mut AppState, &str)) -> TestServer {
        let forward = std::env::var("KODEHUB_TEST_VIA_FORWARD").as_deref() == Ok("1");
        let via = forward || std::env::var("KODEHUB_TEST_VIA_GATEWAY").as_deref() == Ok("1");
        Self::start_inner(prefix, f, via, forward).await
    }

    /// A hub as deployed: `core-orchestrator` reachable only through `core-gateway`.
    pub async fn start_behind_gateway(prefix: &str) -> TestServer {
        Self::start_inner(prefix, |_, _| {}, true, false).await
    }

    /// The same, with the state adjusted before the hub starts (the closure is given the
    /// gateway's address).
    pub async fn start_behind_gateway_with(
        prefix: &str,
        f: impl FnOnce(&mut AppState, &str),
    ) -> TestServer {
        Self::start_inner(prefix, f, true, false).await
    }

    /// A hosted core (orchestrator behind its gateway) reached through a second gateway in
    /// forward mode, as from a customer's own cluster. `url` is the forwarding gateway.
    pub async fn start_behind_forward(prefix: &str) -> TestServer {
        Self::start_inner(prefix, |_, _| {}, true, true).await
    }

    /// One more gateway in forward mode in front of the hub at `core` (another customer
    /// cluster, another machine). Returns its address.
    pub async fn forwarding_gateway(core: &str) -> String {
        let fl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", fl.local_addr().unwrap());
        let g = kodehub_server::gateway::Gateway::forwarding(core, None);
        tokio::spawn(async move { kodehub_server::gateway::serve(fl, g).await.unwrap() });
        url
    }

    async fn start_inner(
        prefix: &str,
        f: impl FnOnce(&mut AppState, &str),
        gateway: bool,
        forward: bool,
    ) -> TestServer {
        let store = temp_store(prefix).await.expect("arangodb reachable");
        let mut cfg = Config::default();
        cfg.agents.backend = "recorded".into();
        let mut state = AppState::new(store.clone(), runner(), cfg);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let orchestrator_url = format!("http://{}", listener.local_addr().unwrap());
        let mut gateway_url = orchestrator_url.clone();
        let url = if gateway {
            let gl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", gl.local_addr().unwrap());
            state.gateway_secret = Some(std::sync::Arc::new(GATEWAY_SECRET.to_string()));
            let g = kodehub_server::gateway::Gateway::new(
                store.clone(),
                &orchestrator_url,
                None,
                GATEWAY_SECRET,
            );
            tokio::spawn(async move { kodehub_server::gateway::serve(gl, g).await.unwrap() });
            gateway_url = url.clone();
            if forward {
                Self::forwarding_gateway(&url).await
            } else {
                url
            }
        } else {
            orchestrator_url.clone()
        };
        f(&mut state, &url);
        let st = state.clone();
        tokio::spawn(async move { kodehub_server::serve(listener, st).await.unwrap() });
        let http = reqwest::Client::new();
        let reg: Value = http
            .post(format!("{url}/api/auth/register"))
            .json(&serde_json::json!({"username": "tester", "password": "password123"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let session = reg["token"].as_str().expect("registered").to_string();
        let agent: Value = http
            .post(format!("{url}/api/agent-users"))
            .bearer_auth(&session)
            .json(&serde_json::json!({"name": "mcp"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let tok: Value = http
            .post(format!("{url}/api/tokens"))
            .bearer_auth(&session)
            .json(
                &serde_json::json!({"agent": agent["key"], "name": "tests", "permission": "write"}),
            )
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let pat = tok["token"].as_str().expect("token issued").to_string();
        TestServer {
            url,
            orchestrator_url,
            gateway_url,
            store,
            state,
            http,
            session,
            pat,
        }
    }

    /// Request with an explicit bearer token (or none).
    pub async fn req_as(
        &self,
        token: Option<&str>,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut r = self.http.request(m, format!("{}{}", self.url, path));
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

    /// Request as an external agent (MCP / CLI): authenticated, but never human-only.
    pub async fn req(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut r = self
            .http
            .request(m, format!("{}{}", self.url, path))
            .bearer_auth(&self.pat);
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

    /// Request as the signed-in human in the app — needed for human-only actions.
    pub async fn ui(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut r = self
            .http
            .request(m, format!("{}{}", self.url, path))
            .header("Origin", "http://localhost:1420")
            .bearer_auth(&self.session);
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

    /// `ui()` that must succeed.
    pub async fn uok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (s, v) = self.ui(method, path, body).await;
        assert!((200..300).contains(&s), "{method} {path} (ui) → {s}: {v}");
        v
    }

    /// A call that must succeed, made by the remote agent when it may (D-061), otherwise by the
    /// signed-in human (code, builds and deploys are never a remote agent's).
    pub async fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let bare = path.split('?').next().unwrap_or(path);
        if method != "GET" && !kodehub_server::auth::remote_agent_may_write(bare) {
            return self.uok(method, path, body).await;
        }
        let (s, v) = self.req(method, path, body).await;
        assert!((200..300).contains(&s), "{method} {path} → {s}: {v}");
        v
    }

    pub async fn stop(self) {
        self.store.drop_db().await.unwrap();
    }
}

pub fn seed_path() -> String {
    repo().join("examples/auth-poc").to_string_lossy().into()
}
