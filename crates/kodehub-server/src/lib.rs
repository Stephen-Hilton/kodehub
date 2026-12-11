//! Kodehub HTTP server: the graph API over HTTP + WebSocket events (doc 01, doc 04).

pub mod auth;
pub mod error;
pub mod events;
pub mod gateway;
pub mod ops;
pub mod orchestrator;
pub mod routes;

use std::sync::Arc;

use axum::Router;
use kodehub_core::config::Config;
use kodehub_runner::Runner;
use kodehub_store::Store;
use tokio::sync::RwLock;
use tower_http::cors::CorsLayer;

pub use error::ApiError;
pub use events::Events;

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub runner: Runner,
    pub events: Events,
    pub config: Arc<RwLock<Config>>,
    /// Agent engine (orchestrator, coder, reviewer, tester).
    pub engine: Option<Arc<kodehub_agents::Engine>>,
    /// Static UI files to serve at `/` (built app), if any.
    pub static_dir: Option<std::path::PathBuf>,
    /// Browser origins allowed to call the API.
    pub origins: Arc<Vec<String>>,
    /// Per-launch secret given only to the UI; required on every human-only route (final #8).
    pub ui_token: Arc<String>,
    /// Spawn the agent dispatcher when serving (tests drive it by hand).
    pub dispatch: bool,
    /// One-time prod approvals issued to the UI: id → (release, issued).
    pub approvals:
        Arc<std::sync::Mutex<std::collections::HashMap<String, (String, std::time::Instant)>>>,
    /// Set when this hub runs behind `core-gateway` (build spec O-5): the secret the two share.
    /// The gateway authenticates and authorizes; this server then refuses every call that
    /// does not carry the secret. `None` = no gateway (`make dev`, tests): the server checks.
    pub gateway_secret: Option<Arc<String>>,
    /// The containers of this installation, as its cluster reports them, and the one thing
    /// the orchestration agent does to one: restart it (build spec O-12). `None` = no
    /// cluster (a hub on a laptop): there is nothing to report or restart.
    pub cluster: Option<Arc<dyn ops::Cluster>>,
    /// Run the orchestration agent every this many seconds (`None`: tests drive it by hand).
    pub ops_secs: Option<u64>,
}

impl AppState {
    pub fn new(store: Store, runner: Runner, config: Config) -> Self {
        // objects (build artifacts, large source bodies) go where the runner's do
        store.set_object_storage(kodehub_storage::StorageClient::from_env_or_local(
            &runner.home,
        ));
        AppState {
            store,
            runner,
            events: Events::new(),
            config: Arc::new(RwLock::new(config)),
            engine: None,
            static_dir: None,
            origins: Arc::new(default_origins()),
            ui_token: Arc::new(format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            )),
            approvals: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            dispatch: true,
            gateway_secret: None,
            cluster: None,
            ops_secs: None,
        }
    }
}

/// Default browser origins: the Tauri app and the Vite dev / e2e ports. More can be added with
/// `KODEHUB_UI_ORIGINS` (comma-separated); the server's own origin is added at startup.
pub fn default_origins() -> Vec<String> {
    let mut v: Vec<String> = [
        "tauri://localhost",
        "http://tauri.localhost",
        "https://tauri.localhost",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for port in [1420, 1421, 1431] {
        v.push(format!("http://localhost:{port}"));
        v.push(format!("http://127.0.0.1:{port}"));
    }
    if let Ok(extra) = std::env::var("KODEHUB_UI_ORIGINS") {
        v.extend(
            extra
                .split(',')
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty()),
        );
    }
    v
}

/// Exact-match origin allowlist (review M6 #16: not every localhost port).
pub fn origin_allowed(allowed: &[String], origin: &str) -> bool {
    let o = origin.trim_end_matches('/');
    allowed.iter().any(|a| a == o)
}

/// Extra Host names to serve (`KODEHUB_ALLOWED_HOSTS`, comma-separated): in-cluster service
/// names such as `kodehub-server`.
fn extra_hosts() -> &'static Vec<String> {
    static H: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    H.get_or_init(|| {
        std::env::var("KODEHUB_ALLOWED_HOSTS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    })
}

/// Only loopback Host headers (and configured service names) are served (defeats DNS
/// rebinding).
pub fn host_allowed(host: &str) -> bool {
    let h = if host.starts_with('[') {
        host.split(']')
            .next()
            .map(|x| format!("{x}]"))
            .unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    matches!(h.as_str(), "localhost" | "127.0.0.1" | "[::1]")
        || extra_hosts().iter().any(|x| *x == h.to_ascii_lowercase())
}

/// True when the request carries the per-launch UI secret (`x-kodehub-ui` header, or `ui=`
/// query parameter for WebSockets, which cannot set headers). Human-only actions require it:
/// reviews that count, plan approval, escalations, prod approvals, chat Apply, requirement edits,
/// rollback, settings and the terminal. MCP/CLI/agent requests never have it.
pub fn from_ui(state: &AppState, headers: &axum::http::HeaderMap) -> bool {
    let presented = headers
        .get("x-kodehub-ui")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    constant_eq(presented.as_bytes(), state.ui_token.as_bytes())
}

pub(crate) fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// 403 unless the caller is the UI.
pub fn require_ui(state: &AppState, headers: &axum::http::HeaderMap) -> Result<(), ApiError> {
    if from_ui(state, headers) {
        Ok(())
    } else {
        Err(ApiError {
            status: axum::http::StatusCode::FORBIDDEN,
            kind: "human_only",
            message: "this action is reserved for a human in the Kodehub app".into(),
        })
    }
}

/// A person directing the project: a human in the app, or a remote agent acting for one
/// (D-061). Internal agents never pass: they propose requirement changes for human approval.
pub fn require_person(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    who: &kodehub_store::Principal,
) -> Result<(), ApiError> {
    if who.is_remote_agent() {
        return Ok(());
    }
    require_ui(state, headers)
}

/// Serve index.html (sign-in happens in the UI; no secret is injected).
async fn index_with_token(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let Some(dir) = state.static_dir.clone() else {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    };
    match std::fs::read_to_string(dir.join("index.html")) {
        Ok(html) => axum::response::Html(html).into_response(),
        Err(_) => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

async fn origin_guard(
    axum::extract::State(state): axum::extract::State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    // liveness/readiness probes come by pod IP; health reveals nothing and changes nothing
    let probe = req.method() == axum::http::Method::GET && req.uri().path() == "/health";
    if let Some(h) = req
        .headers()
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
    {
        if !probe && !host_allowed(h) {
            return (axum::http::StatusCode::FORBIDDEN, "host not allowed").into_response();
        }
    }
    if let Some(o) = req
        .headers()
        .get(axum::http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
    {
        if !origin_allowed(&state.origins, o) {
            return (axum::http::StatusCode::FORBIDDEN, "origin not allowed").into_response();
        }
    }
    next.run(req).await
}

pub fn router(state: AppState) -> Router {
    use tower_http::cors::{AllowOrigin, Any};
    let static_dir = state.static_dir.clone();
    let state_for_index = state.clone();
    let origins = state.origins.clone();
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(move |o, _| {
            o.to_str()
                .map(|o| origin_allowed(&origins, o))
                .unwrap_or(false)
        }))
        .allow_methods(Any)
        .allow_headers(Any);
    let mut r = routes::api()
        .with_state(state.clone())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::auth_guard,
        ))
        .layer(cors)
        .layer(axum::middleware::from_fn_with_state(state, origin_guard));
    if let Some(dir) = static_dir {
        let index = axum::routing::get(index_with_token).with_state(state_for_index);
        r = r
            .route_service("/", index.clone())
            .route_service("/index.html", index.clone())
            .fallback_service(tower_http::services::ServeDir::new(&dir).fallback(index));
    }
    r
}

/// The admin web application alone (`core-web`): static files, every unknown path answered
/// with `index.html` (the application routes in the browser), and a health probe.
pub fn web_router(dir: &std::path::Path) -> Router {
    let index = tower_http::services::ServeFile::new(dir.join("index.html"));
    Router::new()
        .route(
            "/web-health",
            axum::routing::get(|| async { axum::Json(serde_json::json!({"status": "ok"})) }),
        )
        .fallback_service(tower_http::services::ServeDir::new(dir).fallback(index))
}

/// Serve on an already-bound listener (used by main and tests).
pub async fn serve(listener: tokio::net::TcpListener, state: AppState) -> std::io::Result<()> {
    // agent work items are dispatched by this server (spec §4): ephemeral agent tasks, caps
    // enforced by the claim; `KODEHUB_AGENT_DISPATCH=off` disables it
    if let Some(engine) = state.engine.clone().filter(|_| state.dispatch) {
        if std::env::var("KODEHUB_AGENT_DISPATCH").as_deref() != Ok("off") {
            orchestrator::AgentDispatcher {
                store: state.store.clone(),
                engine,
                owner: format!("agents-{}", &uuid::Uuid::new_v4().simple().to_string()[..6]),
                events: state.events.clone(),
            }
            .spawn();
        }
    }
    routes::settings::spawn_object_store_sync(&state);
    // the orchestration agent (build spec O-2, O-12): rules, on a timer, through the API
    if let Some(every) = state.ops_secs {
        let hub = std::env::var("KODEHUB_INTERNAL_URL")
            .ok()
            .filter(|u| !u.is_empty())
            .or_else(|| listener.local_addr().ok().map(|a| format!("http://{a}")));
        match (hub, auth::orchestration_token()) {
            (Some(hub), Some(token)) => ops::OrchestrationAgent::new(&hub, &token).spawn(every),
            _ => tracing::warn!(
                "the orchestration agent is not running: set KODEHUB_ORCHESTRATION_TOKEN \
                 (32 characters or more) on the hub and its gateway"
            ),
        }
    }
    axum::serve(listener, router(state)).await
}

/// The `kodehub` CLI on this machine: `KODEHUB_BIN`, else the one next to this program.
pub fn kodehub_cli_bin() -> std::path::PathBuf {
    std::env::var_os("KODEHUB_BIN")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            let dir = exe.parent()?;
            [dir.join("kodehub"), dir.join("../kodehub")]
                .into_iter()
                .find(|p| p.exists())
        })
        .unwrap_or_else(|| std::path::PathBuf::from("kodehub"))
}

/// Build the agent engine and attach it to the state.
pub fn install_agents(state: &mut AppState, server_url: &str, opts: kodehub_agents::EngineOptions) {
    let events = state.events.clone();
    let emit: kodehub_agents::Emitter =
        Arc::new(move |kind: &str, data: serde_json::Value| events.emit(kind, data));
    // the hub calls no model: agent tasks go to `hosted-agent` processes, which reach the hub
    // at `server_url` (the gateway when there is one)
    let engine = kodehub_agents::Engine::new(
        state.store.clone(),
        state.runner.clone(),
        state.config.clone(),
        server_url.to_string(),
        emit,
        opts,
    );
    state.engine = Some(Arc::new(engine));
}

impl AppState {
    /// A requirement was edited by a human: queue the coding work (spec §4.4). The agent
    /// dispatcher opens and drives the work item's proposal.
    pub fn requirement_edited(&self, key: &str, by: &str) {
        if self.engine.is_none() {
            return;
        }
        let Some(project) = kodehub_store::request_project().or_else(|| self.store.project_id())
        else {
            return;
        };
        let (store, k, b, ev) = (
            self.store.clone(),
            key.to_string(),
            by.to_string(),
            self.events.clone(),
        );
        kodehub_store::spawn_scoped(async move {
            let w = store
                .enqueue(&kodehub_store::queue::NewWorkItem {
                    target: Some(format!(
                        "requirements/{}",
                        kodehub_store::arango::qualify(&project, kodehub_store::key_of(&k))
                    )),
                    project,
                    agent_type: "coding".into(),
                    kind: "requirement_changed".into(),
                    priority: kodehub_store::queue::PRIORITY_HIGH,
                    task: serde_json::json!({"requirement": k, "edited_by": b}),
                    requested_by: Some(b.clone()),
                    ..Default::default()
                })
                .await;
            match w {
                Ok(w) => ev.emit("work.queued", serde_json::json!({"key": w["_key"], "requirement": k})),
                Err(err) => ev.emit("agent.activity", serde_json::json!({"role": "orchestrator", "error": err.to_string(), "requirement": k})),
            }
        });
    }

    /// Run (or resume) a work item's proposal workflow in the background.
    pub fn execute_proposal(&self, key: &str) {
        if let Some(e) = self.engine.clone() {
            let (k, ev) = (key.to_string(), self.events.clone());
            let store = self.store.clone();
            kodehub_store::spawn_scoped(async move {
                match e.execute(&k).await {
                    Err(err) => {
                        ev.emit("agent.activity", serde_json::json!({"role": "orchestrator", "error": err.to_string(), "work_item": k}));
                    }
                    Ok(_) => {
                        // a work item parked on its proposal (a human-approved plan, a manual
                        // edit) settles now
                        if let Ok(p) = store.get_proposal(&k).await {
                            match p["state"].as_str() {
                                Some("accepted") => {
                                    let _ = store.settle_proposal_item(&k, true, "accepted").await;
                                }
                                Some("rejected") | Some("escalated") => {
                                    let _ = store
                                        .settle_proposal_item(
                                            &k,
                                            false,
                                            p["state"].as_str().unwrap_or(""),
                                        )
                                        .await;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn origins_and_hosts() {
        let allowed = default_origins();
        let ok = |o: &str| origin_allowed(&allowed, o);
        assert!(ok("http://localhost:1420"));
        assert!(ok("tauri://localhost"));
        assert!(
            !ok("http://localhost:9999"),
            "arbitrary local ports are not trusted"
        );
        assert!(!ok("https://evil.example"));
        assert!(!ok("null"));
        assert!(host_allowed("127.0.0.1:7878"));
        assert!(host_allowed("localhost"));
        assert!(host_allowed("[::1]:7878"));
        assert!(!host_allowed("evil.example:7878"));
        assert!(!host_allowed("127.0.0.1.nip.io"));
    }
}
