//! Authentication, request-scoped project selection and the audit trail (spec §6, §13A).
//!
//! Every `/api/*` call needs a bearer token (`Authorization: Bearer …`, or `?token=` for
//! WebSockets, which cannot set headers), except sign-in, registration and health. The project
//! comes from `x-kodehub-project` (or `?project=`), falling back to the caller's default; the
//! caller must hold at least `read` (GET) or `write` (anything else) on it. The handler then runs
//! with that project as the request scope, so concurrent requests never share a project.
//!
//! The check itself is `check`. A hub with a gateway (build spec O-5) runs it in the gateway,
//! which hands the orchestrator its verdict; the orchestrator then serves nothing that did not
//! come through the gateway. A hub without one (`make dev`, tests) runs it here.
//!
//! Human-only actions keep their v0.05 check (`require_ui`): this layer strips any
//! client-supplied `x-kodehub-ui` header and sets it only for a human signed in with a session,
//! so agents (external or containerized) can never perform them.

use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kodehub_store::identity::Permission;
use kodehub_store::{Principal, Store};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::AppState;

/// Routes reachable without a token.
const PUBLIC: &[&str] = &[
    "/api/health",
    "/api/auth/login",
    "/api/auth/register",
    "/api/auth/status",
];

/// Route prefixes that are not about one project (no project scope is applied).
const UNSCOPED: &[&str] = &[
    "/api/auth/",
    "/api/me",
    "/api/projects",
    "/api/orgs",
    "/api/agent-users",
    "/api/tokens",
    "/api/scopes/",
    "/api/credentials",
    "/api/audit",
    "/api/users",
    // speech-to-text runs before a project exists (the new-project form)
    "/api/transcribe",
    // the ontology, hubs and cluster-wide nodes are not about one project (A10)
    "/api/ontology",
    "/api/hubs",
    "/api/cluster",
    "/api/global/",
    // the object store belongs to the installation (A7)
    "/api/object-store",
];

/// The only writes a remote agent may make (D-061): add work items, edit requirements and use
/// cases, start tests and runs, talk to the agents. Never code, builds, releases or deploys.
const REMOTE_AGENT_WRITES: &[&str] = &[
    "/api/work-items",
    "/api/requirements",
    "/api/use-cases",
    "/api/tests/run",
    "/api/test-now",
    "/api/run",
    "/api/chat",
    // a customer's own agents write documents under the same rules (DOC-8)
    "/api/documents",
    "/api/query",
    "/api/traverse",
    "/api/auth/logout",
];

/// True when a remote agent may make this (non-GET) call.
pub fn remote_agent_may_write(path: &str) -> bool {
    // a work item's proposal is driven by Kodehub's own agents and humans, never a remote
    // agent — it may create and follow work items only
    if path.starts_with("/api/work-items/") && path.contains("/proposal") {
        return false;
    }
    REMOTE_AGENT_WRITES
        .iter()
        .any(|p| path == *p || path.starts_with(&format!("{p}/")))
}

/// The selected project for a request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectCtx {
    pub id: String,
    pub permission: Permission,
}

fn query_param(q: Option<&str>, name: &str) -> Option<String> {
    q?.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

fn unauthorized(msg: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(json!({"error": msg, "kind": "unauthorized"})),
    )
        .into_response()
}

fn forbidden(msg: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        axum::Json(json!({"error": msg, "kind": "forbidden"})),
    )
        .into_response()
}

/// Pick the project for a request: explicit, else the caller's default, else the only project
/// an internal token is bound to, else the first visible project.
async fn choose_project(
    store: &Store,
    p: &Principal,
    explicit: Option<String>,
) -> Result<Option<String>, Box<Response>> {
    if let Some(x) = explicit.filter(|x| !x.is_empty()) {
        return Ok(Some(x));
    }
    if let Some(ps) = p.scope.as_ref().and_then(|sc| sc.projects.as_ref()) {
        if ps.len() == 1 {
            return Ok(Some(ps[0].clone()));
        }
    }
    let user = kodehub_store::settings::human_of(p);
    if let Ok(u) = store.get_user(&user).await {
        if let Some(d) = u["default_project"].as_str() {
            if matches!(store.project_permission(p, d).await, Ok(Some(_))) {
                return Ok(Some(d.to_string()));
            }
        }
    }
    match store.visible_projects(p).await {
        Ok(v) => Ok(v.first().and_then(|x| x["id"].as_str()).map(str::to_string)),
        Err(e) => Err(Box::new(crate::ApiError::from(e).into_response())),
    }
}

/// The project an unscoped route is about, for the audit trail
/// (`/api/projects/{id}/…`, `/api/scopes/project:{id}/…`).
fn project_in_path(path: &str) -> Option<String> {
    if let Some(rest) = path.strip_prefix("/api/projects/") {
        let id = rest.split('/').next()?;
        return (!id.is_empty() && id != "contexts").then(|| id.to_string());
    }
    let rest = path.strip_prefix("/api/scopes/project:")?;
    Some(rest.split('/').next()?.to_string())
}

/// Who is calling and which project the call is about: the outcome of authentication and
/// authorization. The gateway works it out and hands it to the orchestrator (`GATEWAY_AUTH`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Verdict {
    pub principal: Principal,
    pub project: Option<ProjectCtx>,
}

/// The outcome of the check on one request.
pub enum Gate {
    /// No credential is needed (sign-in, registration, health, anything outside `/api/`).
    Public,
    Allowed(Box<Verdict>),
    Refused(Box<Response>),
}

/// Header carrying the secret the gateway and the orchestrator share. A request without it is
/// not from the gateway, and an orchestrator behind a gateway refuses it.
pub const GATEWAY_SECRET: &str = "x-kodehub-gateway";
/// Header carrying the gateway's `Verdict` (base64 JSON). Only read next to a valid
/// `GATEWAY_SECRET`; the gateway removes any copy a client sends.
pub const GATEWAY_AUTH: &str = "x-kodehub-auth";

impl Verdict {
    pub fn encode(&self) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .encode(serde_json::to_vec(self).unwrap_or_default())
    }
    pub fn decode(s: &str) -> Option<Verdict> {
        use base64::Engine as _;
        let raw = base64::engine::general_purpose::STANDARD.decode(s).ok()?;
        serde_json::from_slice(&raw).ok()
    }
}

/// Authentication and authorization of one request (spec §6, §13A; build spec O-5, H-21):
/// the session or token, what a remote agent may write, and the caller's permission on the
/// project. People and agents go through the same check. It runs in the gateway; a hub
/// without a gateway (`make dev`, tests) runs it in the server itself.
pub async fn check(
    store: &Store,
    method: &Method,
    path: &str,
    query: Option<&str>,
    headers: &axum::http::HeaderMap,
) -> Gate {
    if !path.starts_with("/api/") || PUBLIC.contains(&path) {
        return Gate::Public;
    }
    let refuse = |r: Response| Gate::Refused(Box::new(r));
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|t| t.trim().to_string())
        .or_else(|| query_param(query, "token"));
    let Some(token) = token else {
        return refuse(unauthorized("sign in required"));
    };
    let principal = match store.authenticate(&token).await {
        Ok(p) => p,
        Err(_) => return refuse(unauthorized("invalid or expired token")),
    };
    if principal.is_remote_agent() && method != Method::GET && !remote_agent_may_write(path) {
        return refuse(forbidden(
            "remote agents add work items, edit requirements and start tests; \
             code, builds and deployments are changed only by Kodehub's internal agents",
        ));
    }
    let needs_project = !UNSCOPED.iter().any(|u| path.starts_with(u));
    let mut project: Option<ProjectCtx> = None;
    if needs_project {
        let explicit = headers
            .get("x-kodehub-project")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .or_else(|| query_param(query, "project"));
        let id = match choose_project(store, &principal, explicit).await {
            Ok(Some(id)) => id,
            Ok(None) => return refuse(forbidden("no project: create one or ask for access")),
            Err(r) => return Gate::Refused(r),
        };
        let perm = match store.project_permission(&principal, &id).await {
            Ok(Some(p)) => p,
            Ok(None) => return refuse(forbidden(&format!("no access to project `{id}`"))),
            Err(e) => return refuse(crate::ApiError::from(e).into_response()),
        };
        let need = if method == Method::GET {
            Permission::Read
        } else {
            Permission::Write
        };
        // reading endpoints that use POST for a query body
        let read_post = matches!(
            path,
            "/api/query" | "/api/traverse" | "/api/releases/bisect" | "/api/documents/render"
        );
        if perm < need && !(read_post && perm >= Permission::Read) {
            return refuse(forbidden(&format!(
                "`{}` access to project `{id}` is required",
                need.as_str()
            )));
        }
        project = Some(ProjectCtx {
            id: id.clone(),
            permission: perm,
        });
    }
    Gate::Allowed(Box::new(Verdict { principal, project }))
}

/// True when the request carries the secret of this hub's gateway.
fn from_gateway(secret: &str, headers: &axum::http::HeaderMap) -> bool {
    let presented = headers
        .get(GATEWAY_SECRET)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    crate::constant_eq(presented.as_bytes(), secret.as_bytes())
}

pub async fn auth_guard(State(s): State<AppState>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    // the client may never assert "I am the UI" itself
    req.headers_mut().remove("x-kodehub-ui");
    let gate = match &s.gateway_secret {
        // behind a gateway: the gateway has authenticated and authorized the call, and nothing
        // that did not come through it is served (probes excepted: health reveals nothing)
        Some(secret) => {
            if method == Method::GET && path == "/health" {
                Gate::Public
            } else if !from_gateway(secret, req.headers()) {
                return (
                    StatusCode::UNAUTHORIZED,
                    axum::Json(json!({"error": "calls to this hub go through its gateway",
                                      "kind": "gateway_required"})),
                )
                    .into_response();
            } else {
                let verdict = req
                    .headers()
                    .get(GATEWAY_AUTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(Verdict::decode);
                match verdict {
                    Some(v) => Gate::Allowed(Box::new(v)),
                    None if !path.starts_with("/api/") || PUBLIC.contains(&path.as_str()) => {
                        Gate::Public
                    }
                    None => return unauthorized("sign in required"),
                }
            }
        }
        None => check(&s.store, &method, &path, req.uri().query(), req.headers()).await,
    };
    req.headers_mut().remove(GATEWAY_SECRET);
    req.headers_mut().remove(GATEWAY_AUTH);
    let Verdict { principal, project } = match gate {
        Gate::Refused(r) => return *r,
        Gate::Public => {
            let resp = next.run(req).await;
            if method != Method::GET && path.starts_with("/api/auth/") {
                let _ = s
                    .store
                    .audit(
                        None,
                        None,
                        &format!("{method} {path}"),
                        resp.status().as_u16(),
                        json!({}),
                    )
                    .await;
            }
            return resp;
        }
        Gate::Allowed(v) => *v,
    };
    if principal.is_human() {
        if let Ok(v) = HeaderValue::from_str(&s.ui_token) {
            req.headers_mut().insert("x-kodehub-ui", v);
        }
    }
    req.extensions_mut().insert(principal.clone());
    if let Some(p) = &project {
        req.extensions_mut().insert(p.clone());
    }
    // new documents are stamped with who made the call (`created_by`, N-8)
    let actor = principal.id();
    let resp = match &project {
        Some(p) => {
            kodehub_store::with_actor(
                actor,
                kodehub_store::with_project(p.id.clone(), next.run(req)),
            )
            .await
        }
        None => kodehub_store::with_actor(actor, next.run(req)).await,
    };
    if method != Method::GET {
        let _ = s
            .store
            .audit(
                Some(&principal),
                project
                    .as_ref()
                    .map(|p| p.id.clone())
                    .or_else(|| project_in_path(&path))
                    .as_deref(),
                &format!("{method} {path}"),
                resp.status().as_u16(),
                json!({}),
            )
            .await;
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn query_params() {
        assert_eq!(
            query_param(Some("a=1&token=x"), "token").as_deref(),
            Some("x")
        );
        assert_eq!(query_param(Some("tokens=x"), "token"), None);
        assert_eq!(query_param(None, "token"), None);
        assert_eq!(
            project_in_path("/api/projects/abc/shares").as_deref(),
            Some("abc")
        );
        assert_eq!(
            project_in_path("/api/scopes/project:abc/settings/x").as_deref(),
            Some("abc")
        );
        assert_eq!(project_in_path("/api/scopes/org:x/settings"), None);
        assert!(remote_agent_may_write("/api/work-items"));
        assert!(remote_agent_may_write("/api/requirements/r1/edge_cases"));
        assert!(!remote_agent_may_write("/api/work-items/x/proposal/accept"));
        assert!(!remote_agent_may_write("/api/requirementsx"));
        assert!(remote_agent_may_write("/api/documents"));
        assert!(!remote_agent_may_write("/api/environments/prod/promote"));
        assert!(!remote_agent_may_write("/api/deployments"));
        assert!(!remote_agent_may_write(
            "/api/work-items/x/proposal/versions"
        ));
    }
}
