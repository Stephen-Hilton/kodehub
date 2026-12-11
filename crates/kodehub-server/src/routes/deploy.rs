//! Releases, environments and deployments (D-059, D-060, D-076; doc 06). A release is the
//! project-level snapshot; deploying it into an environment goes through the environment
//! agent's gates.

use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use kodehub_agents::environments::EnvironmentAgent;
use kodehub_store::Principal;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::AppState;

fn agent_err(e: kodehub_agents::AgentError) -> ApiError {
    match e {
        kodehub_agents::AgentError::Store(s) => s.into(),
        kodehub_agents::AgentError::Runner(r) => r.into(),
        other => ApiError::bad_request(other.to_string()),
    }
}

fn agent(s: &AppState) -> EnvironmentAgent<'_> {
    EnvironmentAgent {
        store: &s.store,
        runner: &s.runner,
    }
}

// ---------------------------------------------------------------------- releases

/// A client never writes the properties Kodehub computes (`label`, `root_hash`, …; N-3).
fn refuse_sys_fields(body: &Value) -> Result<(), ApiError> {
    if let Some(k) = body.as_object().and_then(|o| {
        o.keys()
            .find(|k| kodehub_store::releases::RELEASE_SYS_FIELDS.contains(&k.as_str()))
    }) {
        return Err(ApiError::bad_request(format!(
            "`{k}` of a release is set by Kodehub and cannot be written"
        )));
    }
    Ok(())
}

/// Every release, newest first by semantic-versioning order, with where it runs.
pub async fn list_releases(State(s): State<AppState>) -> ApiResult<Vec<Value>> {
    Ok(Json(s.store.releases_overview().await?))
}

/// One release (by key, id or label) with its label, state, root hash, where it runs and
/// whether its tests, use cases and build targets have all passed.
pub async fn get_release(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    let id = s.store.resolve_release(&k).await?;
    Ok(Json(s.store.get_release(&id).await?))
}

#[derive(Deserialize, Default)]
pub struct NewReleaseBody {
    #[serde(flatten)]
    pub release: kodehub_store::releases::NewRelease,
    /// Make it the project's current release (default true).
    #[serde(default)]
    pub make_current: Option<bool>,
}

/// Open a new release (the next one), starting from another's tree (default: the current
/// one). Label numbers left out are filled from the previous release and saved.
pub async fn create_release(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    body: Option<Json<Value>>,
) -> ApiResult<Value> {
    let raw = body.map(|b| b.0).unwrap_or_else(|| json!({}));
    refuse_sys_fields(&raw)?;
    let mut b: NewReleaseBody =
        serde_json::from_value(raw).map_err(|e| ApiError::bad_request(e.to_string()))?;
    b.release.based_on = Some(match &b.release.based_on {
        Some(x) => s.store.resolve_release(x).await?,
        None => s.store.current_release().await?,
    });
    let v = s.store.create_release_with(&b.release, &who.id()).await?;
    if b.make_current.unwrap_or(true) {
        s.store
            .set_current_release(v["_id"].as_str().unwrap_or_default())
            .await?;
    }
    s.events.emit("release.changed", json!({"id": v["_id"]}));
    Ok(Json(
        s.store
            .get_release(v["_id"].as_str().unwrap_or_default())
            .await?,
    ))
}

/// Rename or relabel an open release. `label` and `root_hash` are computed, never written.
pub async fn patch_release(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    Json(patch): Json<Value>,
) -> ApiResult<Value> {
    refuse_sys_fields(&patch)?;
    let id = s.store.resolve_release(&k).await?;
    s.store.update_release(&id, &patch, &who.id()).await?;
    s.events
        .emit("release.changed", json!({"id": id, "change": "relabelled"}));
    Ok(Json(s.store.get_release(&id).await?))
}

/// Recompute a release's root hash from its tree and compare it with the stored one.
pub async fn verify_release(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    let id = s.store.resolve_release(&k).await?;
    Ok(Json(s.store.verify_release(&id).await?))
}

#[derive(Deserialize, Default)]
pub struct FreezeBody {
    #[serde(default)]
    pub reason: Option<String>,
}

/// Freeze a release (a milestone): it never changes again.
pub async fn freeze_release(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    body: Option<Json<FreezeBody>>,
) -> ApiResult<Value> {
    let reason = body
        .and_then(|b| b.0.reason)
        .unwrap_or_else(|| "frozen by hand".into());
    let id = s.store.resolve_release(&k).await?;
    s.store.freeze_release(&id, &who.id(), &reason).await?;
    s.events
        .emit("release.changed", json!({"id": id, "change": "frozen"}));
    Ok(Json(s.store.get_release(&id).await?))
}

/// Make an open release the default for new work.
pub async fn make_current(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    let id = s.store.resolve_release(&k).await?;
    s.store.set_current_release(&id).await?;
    s.events
        .emit("release.changed", json!({"id": id, "change": "current"}));
    Ok(Json(s.store.get_release(&id).await?))
}

#[derive(Deserialize, Default)]
pub struct HotfixBody {
    #[serde(default)]
    pub name: Option<String>,
}

/// A hotfix of a frozen release: a new open release `based_on` it, starting from its tree.
pub async fn hotfix(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    body: Option<Json<HotfixBody>>,
) -> ApiResult<Value> {
    let b = body.map(|b| b.0).unwrap_or_default();
    let id = s.store.resolve_release(&k).await?;
    let v = s
        .store
        .create_hotfix(&id, b.name.as_deref(), &who.id())
        .await?;
    s.events.emit(
        "release.changed",
        json!({"id": v["_id"], "hotfix_of": v["hotfix_of"]}),
    );
    Ok(Json(
        s.store
            .get_release(v["_id"].as_str().unwrap_or_default())
            .await?,
    ))
}

pub async fn diff(
    State(s): State<AppState>,
    Path((a, b)): Path<(String, String)>,
) -> ApiResult<Value> {
    let (a, b) = (
        s.store.resolve_release(&a).await?,
        s.store.resolve_release(&b).await?,
    );
    Ok(Json(s.store.diff_releases(&a, &b).await?))
}

pub async fn trace(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    let id = s.store.resolve_release(&k).await?;
    Ok(Json(s.store.release_trace(&id).await?))
}

// ---------------------------------------------------------------------- build targets

#[derive(Deserialize)]
pub struct NodeQuery {
    pub node: String,
}

/// The build targets of a container or component, with where the value comes from.
pub async fn get_build_targets(
    State(s): State<AppState>,
    Query(q): Query<NodeQuery>,
) -> ApiResult<Value> {
    Ok(Json(s.store.effective_build_targets(&q.node).await?))
}

#[derive(Deserialize)]
pub struct BuildTargetsBody {
    pub node: String,
    /// A list of platforms (`linux`, `macos`, `windows`), or null to inherit again.
    #[serde(default)]
    pub build_targets: Option<Value>,
}

/// Declare the platforms a compiled container or component is built for (H-28).
pub async fn put_build_targets(
    State(s): State<AppState>,
    Json(b): Json<BuildTargetsBody>,
) -> ApiResult<Value> {
    let v = s
        .store
        .set_build_targets(&b.node, b.build_targets.as_ref().filter(|v| !v.is_null()))
        .await?;
    s.events
        .emit("node.changed", json!({"id": b.node, "change": "updated"}));
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct BisectBody {
    pub good: String,
    pub bad: String,
    #[serde(default)]
    pub test: Option<String>,
}

pub async fn bisect(State(s): State<AppState>, Json(b): Json<BisectBody>) -> ApiResult<Value> {
    Ok(Json(
        agent(&s)
            .bisect(&b.good, &b.bad, b.test.as_deref())
            .await
            .map_err(agent_err)?,
    ))
}

// ---------------------------------------------------------------------- environments

pub async fn environments(State(s): State<AppState>) -> ApiResult<Vec<Value>> {
    Ok(Json(s.store.environments().await?))
}

// ---------------------------------------------------------------------- deployments

#[derive(Deserialize)]
pub struct DeploymentsQuery {
    #[serde(default)]
    pub environment: Option<String>,
}

pub async fn list_deployments(
    State(s): State<AppState>,
    Query(q): Query<DeploymentsQuery>,
) -> ApiResult<Vec<Value>> {
    Ok(Json(
        s.store.list_deployments(q.environment.as_deref()).await?,
    ))
}

pub async fn get_deployment(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    Ok(Json(s.store.get_deployment(&k).await?))
}

#[derive(Deserialize)]
pub struct DeployBody {
    pub release: String,
    pub environment: String,
    /// `promote` (default; ordered: one environment up at a time) or `hotfix` (straight into
    /// the environment it fixes).
    #[serde(default)]
    pub reason: Option<String>,
}

/// Deploy a release into an environment (gated). Production waits for a human.
pub async fn deploy(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<DeployBody>,
) -> ApiResult<Value> {
    let reason = b.reason.unwrap_or_else(|| "promote".into());
    let ordered = reason == "promote";
    let release = s.store.resolve_release(&b.release).await?;
    let v = agent(&s)
        .deploy(&release, &b.environment, &who.id(), &reason, ordered)
        .await
        .map_err(agent_err)?;
    s.events.emit(
        "env.deployed",
        json!({"environment": b.environment, "release": b.release,
               "deployed": v["deployed"]}),
    );
    Ok(Json(v))
}

/// A human approves a production deployment; it then runs.
pub async fn approve(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    if !crate::from_ui(&s, &headers) {
        return Err(ApiError {
            status: axum::http::StatusCode::FORBIDDEN,
            kind: "human_only",
            message: "production deployments are approved by a human in the app".into(),
        });
    }
    let v = agent(&s)
        .approve_and_run(&k, &who.id())
        .await
        .map_err(agent_err)?;
    s.events.emit(
        "env.deployed",
        json!({"deployment": k, "deployed": v["deployed"]}),
    );
    Ok(Json(v))
}

/// Retry a failed deployment (a cloud hiccup): a new attempt, logged like the first.
pub async fn retry(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    let v = agent(&s).run(&k, &who.id()).await.map_err(agent_err)?;
    s.events.emit(
        "env.deployed",
        json!({"deployment": k, "deployed": v["deployed"]}),
    );
    Ok(Json(v))
}

/// Roll an environment back to the release it ran before (gated).
pub async fn rollback(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    Extension(who): Extension<Principal>,
    Path(env): Path<String>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    let v = agent(&s)
        .rollback(&env, &who.id())
        .await
        .map_err(agent_err)?;
    s.events.emit(
        "env.deployed",
        json!({"environment": env, "rollback": true, "release": v["rolled_back_to"]}),
    );
    Ok(Json(v))
}

// ---------------------------------------------------------------------- delivery (F-6, F-7)

/// Download a release: the release record, the project as files, and its built artifacts,
/// as one tar archive. Everything is handed back to the customer by default.
pub async fn download_release(
    State(s): State<AppState>,
    Path(k): Path<String>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let a = s.store.release_archive(&k).await?;
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "application/x-tar".to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", a.file_name),
            ),
        ],
        a.bytes,
    )
        .into_response())
}

/// What the download of a release holds (the archive's manifest), without the bytes.
pub async fn release_contents(
    State(s): State<AppState>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    let a = s.store.release_archive(&k).await?;
    Ok(Json(
        json!({"file_name": a.file_name, "bytes": a.bytes.len(), "manifest": a.manifest}),
    ))
}

#[derive(Deserialize)]
pub struct DeployerBody {
    pub kind: String,
    #[serde(default)]
    pub address: Option<String>,
}

/// Point a deployer at this cluster's namespace or at a target the customer names (F-7).
/// A person who administers the project decides where its releases go.
pub async fn put_deployer(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<crate::auth::ProjectCtx>,
    Path(k): Path<String>,
    Json(b): Json<DeployerBody>,
) -> ApiResult<Value> {
    if !who.is_human() || p.permission < kodehub_store::Permission::Admin {
        return Err(ApiError::forbidden(
            "where a project's releases are deployed is set by a person who administers the project",
        ));
    }
    Ok(Json(
        s.store
            .set_deployer(&k, &b.kind, b.address.as_deref())
            .await?,
    ))
}
