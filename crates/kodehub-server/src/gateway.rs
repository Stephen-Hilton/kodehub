//! `core-gateway`: the single entry point into a hub (build spec O-5, A7).
//!
//! Every API and MCP call enters here. The gateway authenticates the caller and authorizes the
//! call (`auth::check`: sessions, tokens, what an agent may write, the permission on the
//! project), for people and agents alike (H-21), and only then routes it to a service in the
//! same cluster:
//!
//! - `/api/*`, `/mcp`, `/oauth/*`, `/.well-known/*`, `/health` → `core-orchestrator`
//! - everything else → `core-web` (the admin web application's static files)
//!
//! It is a proxy, not a second orchestrator: it holds no queue, lock or claim. The orchestrator
//! accepts a call only with the secret the two share (`auth::GATEWAY_SECRET`) and takes the
//! caller's identity from the gateway's verdict (`auth::GATEWAY_AUTH`), so authentication stays
//! inside the gateway. WebSockets (`/api/events`, the terminal) are passed through after the
//! same check.
//!
//! **Forward mode** (O-5, a customer's own ephemeral cluster with a hosted core): the gateway is
//! given the address of the hosted core instead of local services, and passes every API and MCP
//! call on to it, credential and all. The core's own gateway authenticates and authorizes the
//! call, so authentication stays inside a gateway, and the core stays the single owner of the
//! graph, the queue, the locks and the claims. A forwarding gateway opens no database and keeps
//! no state, so there is nothing it could commit by itself: a write has succeeded only when
//! the core's answer came back. A write the core did not answer is reported as an error and is
//! never sent a second time (the caller reads the state again and decides). Reads are tried
//! twice.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use kodehub_store::Store;
use serde_json::json;

use crate::auth::{self, Gate};

/// Largest request body the gateway passes on (audio for transcription, restores).
const MAX_BODY: usize = 512 * 1024 * 1024;

#[derive(Clone)]
pub struct Gateway {
    /// Sessions, tokens and permissions are read here; nothing else is. A forwarding gateway
    /// has none: the hosted core's gateway does the check.
    pub store: Option<Store>,
    /// Base URL of `core-orchestrator` (empty in forward mode).
    pub orchestrator: String,
    /// Forward mode: base URL of the hosted core (its gateway).
    pub core: Option<String>,
    /// Base URL of `core-web`; without one, only the API and MCP are served.
    pub web: Option<String>,
    /// The secret shared with the orchestrator.
    pub secret: Arc<String>,
    /// Browser origins allowed to call the API.
    pub origins: Arc<Vec<String>>,
    http: reqwest::Client,
}

impl Gateway {
    pub fn new(store: Store, orchestrator: &str, web: Option<&str>, secret: &str) -> Self {
        Gateway {
            store: Some(store),
            orchestrator: orchestrator.trim_end_matches('/').to_string(),
            core: None,
            web: web.map(|w| w.trim_end_matches('/').to_string()),
            secret: Arc::new(secret.to_string()),
            origins: Arc::new(crate::default_origins()),
            http: client(),
        }
    }

    /// A gateway in forward mode (O-5): everything goes to the hosted core at `core`. It has
    /// no database and shares no secret with an orchestrator. `web`: a `core-web` in this
    /// cluster; without one the web application is the core's too.
    pub fn forwarding(core: &str, web: Option<&str>) -> Self {
        Gateway {
            store: None,
            orchestrator: String::new(),
            core: Some(core.trim_end_matches('/').to_string()),
            web: web.map(|w| w.trim_end_matches('/').to_string()),
            secret: Arc::new(String::new()),
            origins: Arc::new(crate::default_origins()),
            http: client(),
        }
    }
}

fn client() -> reqwest::Client {
    // redirects belong to the caller; an upgrade needs HTTP/1.1
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .http1_only()
        .build()
        .expect("http client")
}

/// What a call is passed on to.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Upstream {
    Orchestrator,
    Web,
    /// The hosted core (forward mode).
    Core,
}

impl Upstream {
    fn name(self) -> &'static str {
        match self {
            Upstream::Orchestrator => "core-orchestrator",
            Upstream::Web => "core-web",
            Upstream::Core => "the hosted core",
        }
    }
}

/// True for a call that changes nothing, which may be sent again when it was not answered.
pub fn safe_to_repeat(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// Where a path is served.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Route {
    Orchestrator,
    Web,
}

/// The routing table of a Local gateway.
pub fn route(path: &str) -> Route {
    if path == "/health"
        || path == "/mcp"
        || path.starts_with("/api/")
        || path.starts_with("/oauth/")
        || path.starts_with("/.well-known/")
    {
        Route::Orchestrator
    } else {
        Route::Web
    }
}

/// Headers that describe one connection and are never passed on.
const HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// Headers only the gateway (or the server behind it) may set.
const RESERVED: &[&str] = &["x-kodehub-ui", auth::GATEWAY_SECRET, auth::GATEWAY_AUTH];

fn is_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONNECTION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("upgrade"))
        && headers.contains_key(header::UPGRADE)
}

fn bad_gateway(what: &str, e: impl std::fmt::Display) -> Response {
    (
        StatusCode::BAD_GATEWAY,
        axum::Json(
            json!({"error": format!("{what} is not reachable: {e}"), "kind": "bad_gateway"}),
        ),
    )
        .into_response()
}

/// The hosted core did not answer a forwarded call. Nothing is committed by a forwarding
/// gateway, and a write is not sent again.
fn core_unreachable(write: bool, e: impl std::fmt::Display) -> Response {
    let what = if write {
        "the hosted core did not confirm this change, so it is not reported as made; this \
         gateway stores nothing and has not sent it again. Read the state before trying again"
    } else {
        "the hosted core is not reachable"
    };
    (
        StatusCode::BAD_GATEWAY,
        axum::Json(
            json!({"error": format!("{what}: {e}"), "kind": "core_unreachable",
                          "confirmed": false}),
        ),
    )
        .into_response()
}

async fn handle(State(g): State<Gateway>, mut req: Request) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    // only known Host names and browser origins (as the server did before there was a gateway)
    let probe = method == Method::GET && path == "/health";
    if let Some(h) = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
    {
        if !probe && !crate::host_allowed(h) {
            return (StatusCode::FORBIDDEN, "host not allowed").into_response();
        }
    }
    if let Some(o) = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
    {
        if !crate::origin_allowed(&g.origins, o) {
            return (StatusCode::FORBIDDEN, "origin not allowed").into_response();
        }
    }
    // a client never speaks for the gateway or the UI
    for h in RESERVED {
        req.headers_mut().remove(*h);
    }
    if route(&path) == Route::Web {
        return match (&g.web, &g.core) {
            (Some(web), _) => forward(&g, Upstream::Web, &web.clone(), req, None).await,
            // no web application in this cluster: the hosted core serves its own
            (None, Some(core)) => forward(&g, Upstream::Core, &core.clone(), req, None).await,
            (None, None) => StatusCode::NOT_FOUND.into_response(),
        };
    }
    // forward mode: the hosted core's gateway checks the caller; this one keeps no accounts
    let Some(store) = g.store.clone() else {
        let Some(core) = g.core.clone() else {
            return StatusCode::NOT_FOUND.into_response();
        };
        return forward(&g, Upstream::Core, &core, req, None).await;
    };
    // a CORS preflight carries no credential; the orchestrator's CORS layer answers it
    let preflight = method == Method::OPTIONS
        && req
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD);
    let mut verdict = None;
    if path == "/mcp" {
        // MCP: the bearer token is checked here; the tools then call the API as the caller,
        // through this gateway again
        let token = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(|t| t.trim().to_string());
        let who = match token {
            Some(t) => auth::authenticate_mcp(&store, &t).await,
            None => Err(StatusCode::UNAUTHORIZED),
        };
        match who {
            Ok(_) => {}
            Err(StatusCode::FORBIDDEN) => return auth::mcp_forbidden(),
            Err(_) => return crate::routes::oauth::mcp_unauthorized(req.headers()),
        }
    } else if !preflight {
        match auth::check(&store, &method, &path, req.uri().query(), req.headers()).await {
            Gate::Public => {}
            Gate::Refused(r) => return *r,
            Gate::Allowed(v) => verdict = Some(v.encode()),
        }
    }
    let orchestrator = g.orchestrator.clone();
    forward(&g, Upstream::Orchestrator, &orchestrator, req, verdict).await
}

/// Send the request to `base` and return its response, passing a protocol upgrade (a
/// WebSocket) through as a byte stream. `verdict` is set for calls to the orchestrator that the
/// gateway has authenticated.
async fn forward(
    g: &Gateway,
    to: Upstream,
    base: &str,
    mut req: Request,
    verdict: Option<String>,
) -> Response {
    let to_orchestrator = to == Upstream::Orchestrator;
    let what = to.name();
    let pq = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".into());
    let upgrade = is_upgrade(req.headers());
    let client_upgrade = if upgrade {
        req.extensions_mut().remove::<hyper::upgrade::OnUpgrade>()
    } else {
        None
    };
    let (parts, body) = req.into_parts();
    let mut headers = HeaderMap::new();
    for (k, v) in &parts.headers {
        let name = k.as_str();
        if name == "content-length" || (HOP.contains(&name) && !upgrade) {
            continue;
        }
        // the caller's Host is kept: the server builds its public URLs from it
        headers.append(k.clone(), v.clone());
    }
    if to_orchestrator {
        if let Ok(v) = HeaderValue::from_str(&g.secret) {
            headers.insert(HeaderName::from_static(auth::GATEWAY_SECRET), v);
        }
        if let Some(v) = verdict.and_then(|v| HeaderValue::from_str(&v).ok()) {
            headers.insert(HeaderName::from_static(auth::GATEWAY_AUTH), v);
        }
    }
    let body = match axum::body::to_bytes(body, MAX_BODY).await {
        Ok(b) => b,
        Err(_) => return (StatusCode::PAYLOAD_TOO_LARGE, "request body too large").into_response(),
    };
    let send = || {
        g.http
            .request(parts.method.clone(), format!("{base}{pq}"))
            .headers(headers.clone())
            .body(body.clone())
            .send()
    };
    let mut sent = send().await;
    // a read the hosted core did not answer is asked once more; a write never is (O-5: the
    // core alone commits, and a change must not be made twice)
    let repeatable = to == Upstream::Core && safe_to_repeat(&parts.method) && !upgrade;
    if sent.is_err() && repeatable {
        sent = send().await;
    }
    let upstream = match sent {
        Ok(r) => r,
        Err(e) if to == Upstream::Core => {
            return core_unreachable(!safe_to_repeat(&parts.method), e)
        }
        Err(e) => return bad_gateway(what, e),
    };
    let status = upstream.status();
    let mut out = Response::builder().status(status);
    let switching = status == StatusCode::SWITCHING_PROTOCOLS;
    if let Some(h) = out.headers_mut() {
        for (k, v) in upstream.headers() {
            if HOP.contains(&k.as_str()) && !switching {
                continue;
            }
            h.append(k.clone(), v.clone());
        }
    }
    if switching {
        let Some(client_upgrade) = client_upgrade else {
            return bad_gateway(what, "unexpected protocol switch");
        };
        tokio::spawn(async move {
            let (Ok(up), Ok(down)) = (upstream.upgrade().await, client_upgrade.await) else {
                return;
            };
            let mut down = hyper_util::rt::TokioIo::new(down);
            let mut up = up;
            let _ = tokio::io::copy_bidirectional(&mut down, &mut up).await;
        });
        return out
            .body(Body::empty())
            .unwrap_or_else(|e| bad_gateway(what, e));
    }
    let resp: axum::http::Response<reqwest::Body> = upstream.into();
    out.body(Body::new(resp.into_body()))
        .unwrap_or_else(|e| bad_gateway(what, e))
}

pub fn router(g: Gateway) -> Router {
    Router::new().fallback(handle).with_state(g)
}

/// Serve on an already-bound listener (used by the binary and tests).
pub async fn serve(listener: tokio::net::TcpListener, g: Gateway) -> std::io::Result<()> {
    axum::serve(listener, router(g)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_and_mcp_go_to_the_orchestrator_everything_else_to_web() {
        for p in [
            "/health",
            "/mcp",
            "/api/map",
            "/api/events",
            "/oauth/token",
            "/.well-known/oauth-protected-resource",
        ] {
            assert_eq!(route(p), Route::Orchestrator, "{p}");
        }
        for p in [
            "/",
            "/index.html",
            "/assets/app.js",
            "/apix",
            "/mcp/x",
            "/healthz",
        ] {
            assert_eq!(route(p), Route::Web, "{p}");
        }
    }

    #[test]
    fn upgrades_are_recognised() {
        let mut h = HeaderMap::new();
        assert!(!is_upgrade(&h));
        h.insert(
            header::CONNECTION,
            HeaderValue::from_static("keep-alive, Upgrade"),
        );
        assert!(!is_upgrade(&h), "needs an Upgrade header too");
        h.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        assert!(is_upgrade(&h));
    }

    #[test]
    fn clients_cannot_set_the_gateways_headers() {
        assert!(RESERVED.contains(&"x-kodehub-gateway"));
        assert!(RESERVED.contains(&"x-kodehub-auth"));
        assert!(RESERVED.contains(&"x-kodehub-ui"));
    }
}
