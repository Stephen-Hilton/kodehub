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
    // a worker serves every project it may write; each call names its work item (O-4)
    "/api/worker/",
    // backup and restore are about the whole hub (H-30)
    "/api/hub/",
    // an agent's task is opened by the task's own token, whatever its project (F-2)
    "/api/agent-tasks/",
    // cluster care is about the installation (O-2, O-12)
    "/api/ops/",
];

/// Calls only a worker identity may make (build spec O-4, O-8): taking build and test work,
/// moving artifacts, and reporting formal test results. A worker is the installation's own
/// `core-worker` or a remote agent flagged `worker` (a customer's worker or CI token).
pub fn worker_only(path: &str) -> bool {
    path.starts_with("/api/worker/") || path == "/api/test-results"
}

/// The token of the installation's own worker (`KODEHUB_WORKER_TOKEN`): a secret the hub and
/// its `core-worker` share, set by the deployment. It opens the worker routes and nothing
/// else. Unset (or shorter than 32 characters) = there is no built-in worker.
fn core_worker_token() -> Option<String> {
    std::env::var("KODEHUB_WORKER_TOKEN")
        .ok()
        .filter(|t| t.len() >= 32)
}

/// The token of the orchestration agent (build spec O-2). It opens the `/api/ops/` routes
/// (operational metadata and the six cluster actions) and nothing else. Set by the
/// deployment as `KODEHUB_ORCHESTRATION_TOKEN` (the hub and its gateway share it); a hub
/// without a gateway makes one up for itself each time it starts.
pub fn orchestration_token() -> Option<String> {
    static OWN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    match std::env::var("KODEHUB_ORCHESTRATION_TOKEN") {
        Ok(t) if t.len() >= 32 => Some(t),
        // behind a gateway the two must share it: without the variable there is no agent
        _ if std::env::var("KODEHUB_GATEWAY_SECRET").is_ok_and(|s| !s.is_empty()) => None,
        _ => Some(
            OWN.get_or_init(|| {
                format!(
                    "kho_{}{}",
                    uuid::Uuid::new_v4().simple(),
                    uuid::Uuid::new_v4().simple()
                )
            })
            .clone(),
        ),
    }
}

/// The routes of the orchestration agent: what it may see and do, and all it may.
pub fn ops_route(path: &str) -> bool {
    path.starts_with("/api/ops/")
}

/// True when the call counts as a write for an agent's quota and for a suspension: anything
/// that is not a read. The heartbeat that keeps a session alive is not a write.
fn counts_as_write(method: &Method, path: &str) -> bool {
    method != Method::GET
        && !matches!(
            path,
            "/api/query" | "/api/traverse" | "/api/releases/bisect" | "/api/documents/render"
        )
        && !path.ends_with("/heartbeat")
        && !path.ends_with("/signal")
}

fn guard_refusal(r: kodehub_store::guardrails::Refusal) -> Response {
    let status = if r.kind == "agent_suspended" {
        StatusCode::FORBIDDEN
    } else {
        StatusCode::TOO_MANY_REQUESTS
    };
    let mut resp = (
        status,
        axum::Json(json!({"error": r.message, "kind": r.kind, "retry_after": r.retry_after})),
    )
        .into_response();
    if r.retry_after > 0 {
        if let Ok(v) = HeaderValue::from_str(&r.retry_after.to_string()) {
            resp.headers_mut()
                .insert(axum::http::header::RETRY_AFTER, v);
        }
    }
    resp
}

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
    // the workflow of an agent the CLI wraps (build spec A4.5). Opening a session is open to
    // a remote agent's own token; claim and lock are then refused for anything but a
    // session's credential (`WRAPPED_ONLY`, C-28), and checkout and submit need its locks.
    "/api/agent-sessions",
    "/api/workflow",
    // the Git sync the CLI runs under its own token (build spec C-19): it reads the layout,
    // reports what it pushed, and hands in what it found in Git as a work item. None of
    // these changes code
    "/api/sync",
    // bringing in a repository as a new project of the person it acts for, when that person
    // approved the agent for all their projects; the route checks it (D-195)
    "/api/projects/from-repository",
];

/// Calls only a session wrapped by the Kodehub CLI may make (build spec C-28): claiming work
/// and locking nodes. Everything else a direct session does (reading, planning, defining
/// requirements, use cases and tests) stays open to it.
const WRAPPED_ONLY: &[&str] = &["/api/workflow/claim", "/api/workflow/locks"];

/// True when only a CLI-wrapped session may make this call.
pub fn wrapped_only(method: &Method, path: &str) -> bool {
    method != Method::GET && WRAPPED_ONLY.contains(&path)
}

/// Where a Kubernetes service-account token is verified: `KODEHUB_TOKEN_REVIEW_URL`, or the
/// cluster's own TokenReview API when this process runs inside one.
const SERVICE_ACCOUNT_DIR: &str = "/var/run/secrets/kubernetes.io/serviceaccount";

/// Have the cluster verify a service-account token; the account's name when it is valid.
async fn review_service_token(token: &str) -> Option<String> {
    let dir = std::path::Path::new(SERVICE_ACCOUNT_DIR);
    let url = match std::env::var("KODEHUB_TOKEN_REVIEW_URL") {
        Ok(u) if !u.is_empty() => u,
        _ if dir.join("token").exists() => {
            "https://kubernetes.default.svc/apis/authentication.k8s.io/v1/tokenreviews".into()
        }
        _ => return None,
    };
    let mut builder = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10));
    if let Ok(pem) = std::fs::read(dir.join("ca.crt")) {
        if let Ok(cert) = reqwest::Certificate::from_pem(&pem) {
            builder = builder.add_root_certificate(cert);
        }
    }
    let mut req = builder.build().ok()?.post(url).json(&json!({
        "apiVersion": "authentication.k8s.io/v1", "kind": "TokenReview",
        "spec": {"token": token},
    }));
    // the reviewer authenticates this hub by its own service account
    if let Ok(own) = std::fs::read_to_string(dir.join("token")) {
        req = req.bearer_auth(own.trim());
    }
    let v: serde_json::Value = req.send().await.ok()?.json().await.ok()?;
    if v["status"]["authenticated"] != true {
        return None;
    }
    v["status"]["user"]["username"].as_str().map(str::to_string)
}

/// Resolve a bearer token to a principal: one of Kodehub's own tokens, or, for a CLI inside
/// the cluster, the cluster's service identity (build spec C-25). Being inside the cluster
/// does not make a caller trusted: the cluster verifies the token, and the account must be
/// bound to an agent user.
pub async fn authenticate(store: &Store, token: &str) -> Option<Principal> {
    if let Some(w) = core_worker_token() {
        if crate::constant_eq(token.as_bytes(), w.as_bytes()) {
            return Some(kodehub_store::workers::core_worker_principal());
        }
    }
    if let Some(o) = orchestration_token() {
        if crate::constant_eq(token.as_bytes(), o.as_bytes()) {
            return Some(kodehub_store::ops::orchestration_principal());
        }
    }
    if token.starts_with("kh") {
        return store.authenticate(token).await.ok();
    }
    if token.matches('.').count() == 2 {
        let account = review_service_token(token).await?;
        return store.principal_for_service_account(&account).await.ok();
    }
    None
}

/// Who may open the MCP endpoint with this token. The orchestration agent and the
/// installation's worker may not: every MCP tool reads or writes the graph.
pub async fn authenticate_mcp(store: &Store, token: &str) -> Result<Principal, StatusCode> {
    match authenticate(store, token).await {
        None => Err(StatusCode::UNAUTHORIZED),
        Some(p) if kodehub_store::ops::is_orchestration_agent(&p) => Err(StatusCode::FORBIDDEN),
        Some(p) => Ok(p),
    }
}

/// The answer to an identity that may not use MCP at all.
pub fn mcp_forbidden() -> Response {
    forbidden("this identity has no access to the MCP service")
}

/// True when a remote agent may make this (non-GET) call.
/// `POST /api/work-items/{key}/proposal/reviews`: the answer to a review item.
pub fn is_review_answer(method: &Method, path: &str) -> bool {
    method == Method::POST
        && path
            .strip_prefix("/api/work-items/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(key, tail)| !key.is_empty() && tail == "proposal/reviews")
}

pub fn remote_agent_may_write(path: &str) -> bool {
    // a work item's proposal is driven by Kodehub's own agents and humans, never a remote
    // agent — it may create and follow work items only
    if path.starts_with("/api/work-items/") && path.contains("/proposal") {
        return false;
    }
    // a script it writes waits for a person, and values it measured change nothing; taking a
    // deployment to run it is refused by the route unless the agent is a worker (D-190)
    let on = |start: &str, ends: &[&str]| {
        path.strip_prefix(start)
            .and_then(|r| r.split_once('/'))
            .is_some_and(|(_, e)| ends.contains(&e))
    };
    if on("/api/environments/", &["scripts"]) || on("/api/deployments/", &["report", "take"]) {
        return true;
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
    let principal = match authenticate(store, &token).await {
        Some(p) => p,
        None => return refuse(unauthorized("invalid or expired token")),
    };
    // the orchestration agent sees operational metadata and acts through its six actions;
    // code, diffs, prompts, documents and test output are behind every other route, and it
    // is refused on all of them (build spec O-2: access control, not a promise)
    if kodehub_store::ops::is_orchestration_agent(&principal) {
        if ops_route(path) {
            return Gate::Allowed(Box::new(Verdict {
                principal,
                project: None,
            }));
        }
        return refuse(forbidden(
            "the orchestration agent reads operational metadata and takes cluster actions \
             (/api/ops/); it has no access to anything else",
        ));
    }
    // C-28: claim and lock only from a session the Kodehub CLI wraps, and the refusal says
    // what to do instead
    if wrapped_only(method, path) && principal.session.is_none() {
        return refuse(crate::ApiError::wrap_required().into_response());
    }
    // worker routes are for worker identities, and the installation's worker calls nothing
    // else (O-4, O-8)
    let worker_call = worker_only(path);
    if worker_call {
        match store.worker_identity(&principal).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                return refuse(
                    crate::ApiError {
                        status: StatusCode::FORBIDDEN,
                        kind: "worker_required",
                        message: "build and test work is taken, and formal test results are \
                                  reported, only by a worker: the installation's own worker, or \
                                  an agent user marked as a worker, with its own token"
                            .into(),
                    }
                    .into_response(),
                )
            }
            Err(e) => return refuse(crate::ApiError::from(e).into_response()),
        }
    } else if kodehub_store::workers::is_core_worker(&principal) {
        return refuse(forbidden(
            "the installation's worker takes build and test work; it calls nothing else",
        ));
    }
    // an agent session writes what a remote agent writes, whoever opened it
    let limited = principal.is_remote_agent() || principal.session.is_some();
    // one write to a proposal is an agent session's: the review of a change, by the session
    // that claimed its review item (a project whose own agents review, D-162). The route
    // refuses a session that does not hold that item.
    let review_answer = principal.session.is_some() && is_review_answer(method, path);
    if limited
        && method != Method::GET
        && !worker_call
        && !review_answer
        && !remote_agent_may_write(path)
    {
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
    // rate limit, write quota and suspension of an agent (H-23). Counted in the database, so
    // the gateway and every replica see the same numbers. A worker's own routes are not
    // counted: polling for work is its job.
    if !worker_call {
        if let Some(agent) = Store::guarded_agent(&principal) {
            let write = counts_as_write(method, path);
            match store
                .guard_call(project.as_ref().map(|p| p.id.as_str()), &agent, write)
                .await
            {
                Ok(Some(r)) => return refuse(guard_refusal(r)),
                Ok(None) => {}
                // the guardrail must not take the hub down with it
                Err(e) => tracing::warn!("guardrails: {agent} not counted: {e}"),
            }
        }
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

/// Put on a response when the call changed nothing and found nothing, so it is not written to the
/// audit log (D-193): a worker that asked for work when there was none.
#[derive(Clone)]
pub struct NothingHappened;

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
    // when a remote agent last called (A10.2 `remote_agents.last_seen_at`), at most one
    // write a minute
    if principal.is_remote_agent() {
        if let Err(e) = s.store.touch_agent_seen(&principal.user).await {
            tracing::debug!("last_seen_at of {} not written: {e}", principal.user);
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
    if method != Method::GET && resp.extensions().get::<NothingHappened>().is_none() {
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
        assert!(remote_agent_may_write("/api/projects/from-repository/read"));
        assert!(!remote_agent_may_write("/api/projects"));
        assert!(!remote_agent_may_write("/api/projects/x/shares"));
        assert!(remote_agent_may_write("/api/documents"));
        assert!(!remote_agent_may_write("/api/environments/prod/promote"));
        assert!(!remote_agent_may_write("/api/deployments"));
        assert!(!remote_agent_may_write(
            "/api/work-items/x/proposal/versions"
        ));
        // the workflow of a CLI-wrapped agent
        assert!(remote_agent_may_write("/api/agent-sessions"));
        assert!(remote_agent_may_write("/api/workflow/submit"));
        assert!(wrapped_only(&Method::POST, "/api/workflow/claim"));
        assert!(wrapped_only(&Method::POST, "/api/workflow/locks"));
        assert!(
            !wrapped_only(&Method::GET, "/api/workflow/locks"),
            "anyone may see who holds a lock"
        );
        assert!(!wrapped_only(&Method::POST, "/api/workflow/intent"));
        assert!(!wrapped_only(&Method::POST, "/api/requirements"));
        // worker routes, and what counts against an agent's write quota
        assert!(worker_only("/api/worker/claim"));
        assert!(worker_only("/api/test-results"));
        assert!(!worker_only("/api/tests/results"));
        assert!(!worker_only("/api/workflow/claim"));
        assert!(counts_as_write(&Method::POST, "/api/workflow/submit"));
        assert!(!counts_as_write(&Method::GET, "/api/symbols"));
        assert!(!counts_as_write(&Method::POST, "/api/query"));
        assert!(!counts_as_write(
            &Method::POST,
            "/api/agent-sessions/abc/heartbeat"
        ));
    }
}
