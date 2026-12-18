//! The model proxy (D-180): Claude Code in a person's terminal pod reaches the model through
//! here, so an API key is used without ever entering the pod.
//!
//! Claude Code is started with `ANTHROPIC_BASE_URL=<proxy>/p/<project>` and
//! `ANTHROPIC_AUTH_TOKEN=<the pod's terminal session>`. For each request the proxy asks the hub
//! for the project's key, showing that session and its own secret (which no pod has); the hub
//! answers only for a live terminal session of a member. The request then goes to the model
//! provider with the key in place of the session, and the answer streams back unchanged.
//! Closing the terminal ends its session, and with it the use of the key. Nothing of a
//! request, an answer, a session or a key is logged.
//!
//! This runs in the hosted layer (`llm = true`): the hub itself never reaches a model.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::Router;
use futures::TryStreamExt;
use serde_json::json;

/// Where the provider's API is, unless `KODEHUB_MODEL_UPSTREAM` says otherwise.
pub const DEFAULT_UPSTREAM: &str = "https://api.anthropic.com";
/// The header the proxy proves itself to the hub with.
pub const PROXY_HEADER: &str = "x-kodehub-model-proxy";
/// Largest request body passed on.
const MAX_BODY: usize = 32 * 1024 * 1024;

pub struct ProxyConfig {
    /// The hub (its gateway).
    pub hub: String,
    /// The secret the hub knows the proxy by.
    pub secret: String,
    /// The model provider's API.
    pub upstream: String,
    pub http: reqwest::Client,
}

impl ProxyConfig {
    pub fn new(hub: &str, secret: &str, upstream: &str) -> anyhow::Result<Self> {
        Ok(Self {
            hub: hub.trim_end_matches('/').to_string(),
            secret: secret.to_string(),
            upstream: upstream.trim_end_matches('/').to_string(),
            http: reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(10))
                .build()?,
        })
    }
}

pub fn router(cfg: Arc<ProxyConfig>) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/p/{project}/{*rest}", any(forward))
        .with_state(cfg)
}

/// An error in the provider's own shape, so Claude Code shows its message.
fn error(status: StatusCode, kind: &str, message: &str) -> Response {
    (
        status,
        axum::Json(json!({"type": "error", "error": {"type": kind, "message": message}})),
    )
        .into_response()
}

fn valid_project(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 64
        && p.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The session the request was signed with: `Authorization: Bearer …` (Claude Code's
/// `ANTHROPIC_AUTH_TOKEN`), or `x-api-key`.
fn session_of(h: &HeaderMap) -> Option<String> {
    h.get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .or_else(|| h.get("x-api-key").and_then(|v| v.to_str().ok()))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Request headers not passed on: the session, hop-by-hop ones, and the encoding (the answer
/// is passed back as it comes).
fn passed_on(name: &HeaderName) -> bool {
    !matches!(
        name.as_str(),
        "host"
            | "authorization"
            | "x-api-key"
            | "content-length"
            | "connection"
            | "transfer-encoding"
            | "accept-encoding"
            | "cookie"
            | "proxy-authorization"
            | "x-kodehub-project"
    )
}

/// Why no key was given: the answer's status, kind and message.
type Refusal = (StatusCode, &'static str, String);

async fn key_for(cfg: &ProxyConfig, project: &str, session: &str) -> Result<String, Refusal> {
    let r = cfg
        .http
        .get(format!("{}/api/terminal/model-key", cfg.hub))
        .bearer_auth(session)
        .header("x-kodehub-project", project)
        .header(PROXY_HEADER, &cfg.secret)
        .send()
        .await
        .map_err(|_| {
            (
                StatusCode::BAD_GATEWAY,
                "api_error",
                "Kodehub could not be reached for the model key".to_string(),
            )
        })?;
    let status = r.status();
    let body: serde_json::Value = r.json().await.unwrap_or_default();
    if status.is_success() {
        if let Some(k) = body["key"].as_str().filter(|k| !k.is_empty()) {
            return Ok(k.to_string());
        }
    }
    let why = body["error"]
        .as_str()
        .or(body["message"].as_str())
        .unwrap_or("Kodehub did not give a model key for this terminal");
    Err(match status.as_u16() {
        401 | 403 | 404 => (
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            why.to_string(),
        ),
        _ => (StatusCode::BAD_GATEWAY, "api_error", why.to_string()),
    })
}

async fn forward(
    State(cfg): State<Arc<ProxyConfig>>,
    Path((project, rest)): Path<(String, String)>,
    req: Request,
) -> Response {
    if !valid_project(&project) || !rest.starts_with("v1/") {
        return error(
            StatusCode::NOT_FOUND,
            "not_found_error",
            "no such model endpoint",
        );
    }
    let Some(session) = session_of(req.headers()) else {
        return error(
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            "sign the request with the terminal's Kodehub session",
        );
    };
    let key = match key_for(&cfg, &project, &session).await {
        Ok(k) => k,
        Err((status, kind, why)) => return error(status, kind, &why),
    };
    let (parts, body) = req.into_parts();
    let body = match axum::body::to_bytes(body, MAX_BODY).await {
        Ok(b) => b,
        Err(_) => {
            return error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_too_large",
                "the request is too large",
            )
        }
    };
    let mut url = format!("{}/{rest}", cfg.upstream);
    if let Some(q) = parts.uri.query() {
        url.push('?');
        url.push_str(q);
    }
    let mut out = cfg.http.request(parts.method, url).body(body);
    for (n, v) in parts.headers.iter() {
        if passed_on(n) {
            out = out.header(n, v);
        }
    }
    let Ok(key) = HeaderValue::from_str(&key) else {
        return error(
            StatusCode::BAD_GATEWAY,
            "api_error",
            "the stored model key is not usable",
        );
    };
    let up = match out.header("x-api-key", key).send().await {
        Ok(r) => r,
        Err(_) => {
            return error(
                StatusCode::BAD_GATEWAY,
                "api_error",
                "the model provider could not be reached",
            )
        }
    };
    let mut resp = Response::builder().status(up.status().as_u16());
    for (n, v) in up.headers() {
        if !matches!(
            n.as_str(),
            "content-length" | "transfer-encoding" | "connection"
        ) {
            resp = resp.header(n, v);
        }
    }
    let stream = up.bytes_stream().map_err(std::io::Error::other);
    resp.body(Body::from_stream(stream))
        .unwrap_or_else(|_| error(StatusCode::BAD_GATEWAY, "api_error", "bad answer"))
}

/// Run the proxy until the process is stopped.
pub async fn serve(cfg: ProxyConfig, port: u16) -> anyhow::Result<()> {
    let app = router(Arc::new(cfg));
    let l = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!("model proxy listening on :{port}");
    axum::serve(l, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn spawn(app: Router) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{a}")
    }

    #[tokio::test]
    async fn a_terminal_session_is_traded_for_the_key_outside_the_pod() {
        // the hub: answers only the proxy's secret with a live terminal session
        let hub = spawn(Router::new().route(
            "/api/terminal/model-key",
            get(|h: HeaderMap| async move {
                let ok = h.get(PROXY_HEADER).is_some_and(|v| v == "proxy-secret")
                    && h.get("authorization")
                        .is_some_and(|v| v == "Bearer ses_terminal")
                    && h.get("x-kodehub-project").is_some_and(|v| v == "ui_test");
                if ok {
                    (StatusCode::OK, axum::Json(json!({"key": "sk-real-key"})))
                } else {
                    (
                        StatusCode::FORBIDDEN,
                        axum::Json(
                            json!({"error": "only a terminal session uses the model proxy"}),
                        ),
                    )
                }
            }),
        ))
        .await;
        // the provider: says which key and headers reached it, and streams its answer
        let upstream = spawn(Router::new().route(
            "/v1/messages",
            axum::routing::post(|h: HeaderMap, body: String| async move {
                let seen = json!({
                    "key": h.get("x-api-key").and_then(|v| v.to_str().ok()),
                    "auth": h.get("authorization").and_then(|v| v.to_str().ok()),
                    "version": h.get("anthropic-version").and_then(|v| v.to_str().ok()),
                    "body": body,
                });
                (
                    [("content-type", "text/event-stream")],
                    format!("event: seen\ndata: {seen}\n\n"),
                )
            }),
        ))
        .await;
        let cfg = ProxyConfig::new(&hub, "proxy-secret", &upstream).unwrap();
        let proxy = spawn(router(Arc::new(cfg))).await;
        let c = reqwest::Client::new();
        let r = c
            .post(format!("{proxy}/p/ui_test/v1/messages?beta=true"))
            .bearer_auth("ses_terminal")
            .header("anthropic-version", "2023-06-01")
            .body(r#"{"model":"m","messages":[]}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["content-type"], "text/event-stream");
        let text = r.text().await.unwrap();
        let seen: serde_json::Value =
            serde_json::from_str(text.lines().nth(1).unwrap().trim_start_matches("data: "))
                .unwrap();
        assert_eq!(
            seen["key"], "sk-real-key",
            "the key is put in on the way out"
        );
        assert!(
            seen["auth"].is_null(),
            "the terminal session goes no further"
        );
        assert_eq!(seen["version"], "2023-06-01");
        assert_eq!(seen["body"], r#"{"model":"m","messages":[]}"#);

        // anything else is refused in the provider's own error shape
        let r = c
            .post(format!("{proxy}/p/ui_test/v1/messages"))
            .bearer_auth("ses_other")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
        let e: serde_json::Value = r.json().await.unwrap();
        assert_eq!(e["error"]["type"], "authentication_error");
        let r = c
            .post(format!("{proxy}/p/ui_test/v1/messages"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
        let r = c
            .get(format!("{proxy}/p/ui_test/other"))
            .bearer_auth("ses_terminal")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404);
    }
}
