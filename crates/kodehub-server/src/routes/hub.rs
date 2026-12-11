//! Whole-hub backup and restore (H-30), rollback (H-19, H-20), agent guardrails (H-23), the
//! decision model (H-24, H-25) and lock negotiation (H-11 to H-13).
//!
//! Backup and restore go through the API like everything else: `kodehub backup` reads the
//! dump from here and writes it where the person says (a folder or an S3-compatible store);
//! `kodehub restore` sends a dump here, and the hub loads it only when it is empty. Both are
//! for the installation's administrator.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use kodehub_storage::dump::{DumpTarget, FORMAT};
use kodehub_storage::BUCKET;
use kodehub_store::rollback::Rollback;
use kodehub_store::{Principal, Store};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::ProjectCtx;
use crate::error::{ApiError, ApiResult};
use crate::AppState;

/// The administrator, signed in as a person (the web application, or the CLI signed in with
/// the administrator's account). Never an agent.
fn admin(p: &Principal) -> Result<(), ApiError> {
    if p.is_human() && p.is_admin {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "backing up and restoring the whole hub is for the installation's administrator, \
             signed in as a person",
        ))
    }
}

// ---------------------------------------------------------------------- backup

/// What a dump of this hub holds: every collection and every object.
pub async fn dump_listing(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
) -> ApiResult<Value> {
    admin(&p)?;
    let collections: Vec<Value> = s
        .store
        .dump_collections()
        .await?
        .into_iter()
        .map(|(name, edge)| json!({"name": name, "kind": if edge { "edge" } else { "document" }}))
        .collect();
    let objects: Vec<Value> = s
        .store
        .dump_objects()
        .await?
        .into_iter()
        .map(|o| json!({"bucket": BUCKET, "key": o.key, "size": o.size}))
        .collect();
    Ok(Json(json!({
        "format": FORMAT, "source": s.store.db.cfg.database, "at": kodehub_core::model::now_iso(),
        "collections": collections, "objects": objects,
        "destination": kodehub_store::hubdump::public_destination(&s.store.backup_destination().await?),
        "last_backup": s.store.last_hub_backup().await?,
    })))
}

/// Every document of one collection, as the dump stores it.
pub async fn dump_collection(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    admin(&p)?;
    if !s
        .store
        .dump_collections()
        .await?
        .iter()
        .any(|(n, _)| *n == name)
    {
        return Err(ApiError::not_found(format!("collection {name}")));
    }
    let (_, bytes) = s.store.dump_collection_bytes(&name).await?;
    Ok(bytes.into_response())
}

#[derive(Deserialize)]
pub struct ObjectQ {
    pub key: String,
}

/// One object of the object store.
pub async fn dump_object(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Query(q): Query<ObjectQ>,
) -> Result<Response, ApiError> {
    admin(&p)?;
    if q.key.starts_with(kodehub_store::hubdump::STAGING_PREFIX) {
        return Err(ApiError::not_found("no such object"));
    }
    match s
        .store
        .object_storage()
        .get(BUCKET, &q.key)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
    {
        Some(b) => Ok(b.into_response()),
        None => Err(ApiError::not_found("no such object")),
    }
}

/// Back the whole hub up now, to the destination the Configuration graph's backup node
/// names (a folder or an S3-compatible store).
pub async fn backup_now(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
) -> ApiResult<Value> {
    admin(&p)?;
    match s.store.backup_hub_to_destination().await? {
        Some(v) => Ok(Json(v)),
        None => Err(ApiError::bad_request(
            "no destination for whole-hub backups is set: choose a folder or an S3-compatible \
             store on the backup node of the Configuration graph, or run `kodehub backup --to`",
        )),
    }
}

// ---------------------------------------------------------------------- restore

fn staging(s: &AppState, id: &str) -> Result<std::path::PathBuf, ApiError> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::not_found("no such restore"));
    }
    Ok(s.runner.home.join("restore").join(id))
}

/// Begin a restore. Refused (409) when the hub is not empty.
pub async fn restore_begin(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
) -> ApiResult<Value> {
    admin(&p)?;
    if let Some(why) = s.store.hub_not_empty(Some(&p.user)).await? {
        return Err(ApiError::conflict(format!(
            "a backup is restored only into an empty hub, and this one is not: {why}"
        )));
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let dir = staging(&s, &id)?;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({"restore": id, "format": FORMAT})))
}

#[derive(Deserialize)]
pub struct EntryQ {
    /// The entry's name in the dump: `manifest.json`, `db/<collection>.json`,
    /// `objects/<bucket>/<key>`.
    pub name: String,
}

/// Send one entry of the dump. Nothing is loaded until `apply`.
pub async fn restore_entry(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
    Query(q): Query<EntryQ>,
    body: Bytes,
) -> ApiResult<Value> {
    admin(&p)?;
    let dir = staging(&s, &id)?;
    if !dir.is_dir() {
        return Err(ApiError::not_found("no such restore"));
    }
    let size = body.len();
    DumpTarget::Folder(dir)
        .put(&q.name, body)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(json!({"received": q.name, "bytes": size})))
}

/// Check the dump against its manifest and load it. Afterwards the hub is the backup: sign
/// in with an account the backup holds.
pub async fn restore_apply(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    admin(&p)?;
    let dir = staging(&s, &id)?;
    if !dir.is_dir() {
        return Err(ApiError::not_found("no such restore"));
    }
    let res = s
        .store
        .restore_hub(&DumpTarget::Folder(dir.clone()), Some(&p.user))
        .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let out = res?;
    tracing::warn!(
        "the hub was restored from a backup taken at {} by {}",
        out["backup_at"],
        p.user
    );
    Ok(Json(out))
}

// ---------------------------------------------------------------------- rollback

#[derive(Deserialize)]
pub struct RollbackBody {
    /// The agent whose work is rolled back (`remote_agents/<key>`).
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub work_items: Vec<String>,
    #[serde(default)]
    pub since: Option<String>,
    /// `flag` (keep dependent changes, flag and retest them) or `revert`; default: the
    /// project's `rollback_mode`.
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub reason: String,
}

/// Roll back an agent's accepted work (H-19, H-20). A person's decision.
pub async fn rollback(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    headers: axum::http::HeaderMap,
    Json(b): Json<RollbackBody>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    let out = s
        .store
        .rollback_work(&Rollback {
            project: p.id.clone(),
            agent: b.agent,
            work_items: b.work_items,
            since: b.since,
            mode: b.mode,
            by: who.id(),
            reason: if b.reason.trim().is_empty() {
                "rolled back by a person".into()
            } else {
                b.reason.trim().to_string()
            },
        })
        .await?;
    s.events.emit("node.changed", json!({"change": "rollback"}));
    s.events.emit("queue.changed", json!({}));
    Ok(Json(out))
}

pub async fn rollbacks(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(json!({
        "rollbacks": s.store.list_rollbacks(&p.id).await?,
        "mode": s.store.setting(&p.id, "rollback_mode").await?,
    })))
}

// ---------------------------------------------------------------------- guardrails

/// The guardrails of this project: the limits in force, the suspended agents, the caller's
/// own usage (for an agent), and the decision model in use.
pub async fn guardrails(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
) -> ApiResult<Value> {
    let mut limits = serde_json::Map::new();
    for k in [
        "agent_rate_limit",
        "agent_write_quota",
        "circuit_breaker_failures",
        "circuit_breaker_window_minutes",
        "rollback_mode",
        "negotiation_rounds",
        "required_worker",
    ] {
        limits.insert(k.into(), s.store.setting(&p.id, k).await?);
    }
    let usage = match Store::guarded_agent(&who) {
        Some(a) => s.store.agent_usage(&a).await?,
        None => Value::Null,
    };
    Ok(Json(json!({
        "limits": limits,
        "suspended": s.store.list_suspensions(Some(&p.id)).await?,
        "usage": usage,
        "decision_model": s.store.decisions.status(),
    })))
}

#[derive(Deserialize)]
pub struct AgentBody {
    pub agent: String,
}

/// Lift an agent's suspension. A person's decision.
pub async fn resume_agent(
    State(s): State<AppState>,
    Extension(_p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    headers: axum::http::HeaderMap,
    Json(b): Json<AgentBody>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    let lifted = s.store.lift_suspension(&b.agent, &who).await?;
    Ok(Json(json!({"agent": b.agent, "resumed": lifted})))
}

// ---------------------------------------------------------------------- negotiation

#[derive(Deserialize)]
pub struct OpenNegotiation {
    /// The node the caller needs and another agent has locked.
    pub node: String,
    #[serde(default)]
    pub work_item: Option<String>,
    /// The outcome the caller would like (one of the five).
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub message: String,
}

fn session_id(who: &Principal) -> Result<String, ApiError> {
    Store::require_wrapped(who).map_err(|_| ApiError::wrap_required())
}

/// A blocked agent asks the holder of a node what it is doing (H-11).
pub async fn open_negotiation(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<OpenNegotiation>,
) -> ApiResult<Value> {
    let session = session_id(&who)?;
    let n = s
        .store
        .open_lock_negotiation(
            &p.id,
            &session,
            &who,
            &b.node,
            b.work_item.as_deref(),
            b.outcome.as_deref(),
            &b.message,
        )
        .await?;
    s.events.emit(
        "negotiation.changed",
        json!({"negotiation": n["_key"], "state": n["state"]}),
    );
    Ok(Json(n))
}

/// The negotiations of the project; for an agent session, the ones it is a side of first.
pub async fn negotiations(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(json!({
        "negotiations": s.store.list_negotiations(&p.id).await?,
        "outcomes": kodehub_core::decision::NEGOTIATION_OUTCOMES
            .iter()
            .map(|o| json!({"outcome": o, "means": kodehub_core::decision::outcome_text(o)}))
            .collect::<Vec<_>>(),
        "max_rounds": kodehub_store::negotiation::MAX_ROUNDS,
    })))
}

pub async fn negotiation(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    Ok(Json(s.store.negotiation(&p.id, &k).await?))
}

#[derive(Deserialize)]
pub struct Respond {
    /// Accept the outcome the hub recommends.
    #[serde(default)]
    pub accept: bool,
    /// Or name one of the five outcomes.
    #[serde(default)]
    pub outcome: Option<String>,
}

/// One side answers: accept the recommendation, or name an outcome (H-12, H-13).
pub async fn respond(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    Json(b): Json<Respond>,
) -> ApiResult<Value> {
    let session = session_id(&who)?;
    let n = s
        .store
        .negotiation_respond(&p.id, &k, &session, b.outcome.as_deref(), b.accept)
        .await?;
    s.events.emit(
        "negotiation.changed",
        json!({"negotiation": k, "state": n["state"]}),
    );
    if n["state"] != "open" {
        s.events.emit("queue.changed", json!({}));
    }
    Ok(Json(n))
}
