//! The ontology, hubs and inherited properties over HTTP (build spec A10).
//!
//! - `GET /api/ontology` returns the ontology **as stored in the graph** (N-1): the documents of
//!   `ontology_node_types` and `ontology_edge_types`. MCP `get_ontology` is the same call.
//! - `/api/hubs…` lists hubs, creates child hubs, sets hub defaults and moves members (N-14 to
//!   N-19). Changing hubs is for the system admin.
//! - `/api/inherited` (project nodes) and `/api/global/inherited` (orgs, users, remote agents,
//!   projects) read an inherited property with where its value comes from, set it, or clear
//!   it (N-5).

use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use kodehub_core::ontology::{
    assemble, ontology, Rule, EDGE_TYPES_COLLECTION, NODE_TYPES_COLLECTION,
};
use kodehub_store::identity::Permission;
use kodehub_store::Principal;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::AppState;

fn admin(p: &Principal) -> Result<(), ApiError> {
    if p.is_admin && p.is_human() {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "only the system admin changes hubs and cluster defaults",
        ))
    }
}

/// The stored ontology (N-1).
pub async fn get(State(s): State<AppState>) -> ApiResult<Value> {
    let read = |c: &'static str| {
        let s = s.clone();
        async move {
            s.store
                .db
                .aql_raw("FOR d IN @@c RETURN d", json!({"@c": c}))
                .await
        }
    };
    let nodes = read(NODE_TYPES_COLLECTION).await?;
    let edges = read(EDGE_TYPES_COLLECTION).await?;
    Ok(Json(assemble(nodes, edges)))
}

#[derive(Deserialize)]
pub struct HubQuery {
    #[serde(default)]
    pub kind: Option<String>,
}

pub async fn hubs(State(s): State<AppState>, Query(q): Query<HubQuery>) -> ApiResult<Value> {
    let hubs = s.store.list_hubs(q.kind.as_deref()).await?;
    let cluster = s.store.cluster().await?;
    Ok(Json(json!({
        "cluster": {"id": cluster["_id"], "type": "cluster", "name": cluster["name"],
                    "defaults": cluster.get("defaults").cloned().unwrap_or(json!({}))},
        "hubs": hubs,
    })))
}

#[derive(Deserialize)]
pub struct NewHub {
    /// The parent hub's key (`users`, `users.sales`).
    pub parent: String,
    #[serde(default)]
    pub kind: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub defaults: Option<Value>,
}

pub async fn create_hub(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<NewHub>,
) -> ApiResult<Value> {
    admin(&p)?;
    Ok(Json(
        s.store
            .create_hub(
                &b.parent,
                b.kind.as_deref(),
                &b.name,
                b.description.as_deref(),
                b.defaults.as_ref(),
            )
            .await?,
    ))
}

pub async fn patch_hub(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(key): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult<Value> {
    admin(&p)?;
    Ok(Json(s.store.update_hub(&key, &b).await?))
}

pub async fn hub_members(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(key): Path<String>,
) -> ApiResult<Value> {
    // the refusal for work_queue and audit_logs comes first: it is not a matter of permission
    let hub = s.store.get_hub(&key).await?;
    kodehub_store::hubs::refuse_unwalkable(&hub)?;
    admin(&p)?;
    Ok(Json(json!({
        "hub": key, "member_count": hub["member_count"],
        "members": s.store.hub_members(&key, 500).await?,
    })))
}

#[derive(Deserialize)]
pub struct MoveMember {
    /// The member's id (`users/bob`).
    pub member: String,
}

pub async fn move_member(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(key): Path<String>,
    Json(b): Json<MoveMember>,
) -> ApiResult<Value> {
    admin(&p)?;
    s.store.move_member(&b.member, &key).await?;
    Ok(Json(json!({"member": b.member, "hub": key})))
}

pub async fn cluster(State(s): State<AppState>) -> ApiResult<Value> {
    let c = s.store.cluster().await?;
    Ok(Json(json!({
        "id": c["_id"], "type": "cluster", "name": c["name"],
        "defaults": c.get("defaults").cloned().unwrap_or(json!({})),
    })))
}

#[derive(Deserialize)]
pub struct Defaults {
    pub defaults: Value,
}

pub async fn put_cluster_defaults(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<Defaults>,
) -> ApiResult<Value> {
    admin(&p)?;
    let c = s.store.set_cluster_defaults(&b.defaults).await?;
    Ok(Json(json!({
        "id": c["_id"], "type": "cluster", "name": c["name"],
        "defaults": c.get("defaults").cloned().unwrap_or(json!({})),
    })))
}

#[derive(Deserialize)]
pub struct IdQuery {
    pub id: String,
}

#[derive(Deserialize)]
pub struct SetInherited {
    pub id: String,
    pub property: String,
    /// The explicit value; `null` (or left out) clears it and restores inheritance.
    #[serde(default)]
    pub value: Option<Value>,
}

fn collection_of(id: &str) -> Result<&str, ApiError> {
    id.split_once('/')
        .map(|x| x.0)
        .ok_or_else(|| ApiError::bad_request(format!("`{id}` is not a node id (collection/key)")))
}

/// A project node's inherited properties (the request's project scope applies).
pub async fn inherited(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult<Value> {
    let coll = collection_of(&q.id)?;
    if !kodehub_store::arango::is_project_collection(coll) {
        return Err(ApiError::bad_request(format!(
            "`{coll}` is not a project node type: use /api/global/inherited"
        )));
    }
    Ok(Json(s.store.inherited(&q.id).await?))
}

pub async fn put_inherited(
    State(s): State<AppState>,
    Json(b): Json<SetInherited>,
) -> ApiResult<Value> {
    let coll = collection_of(&b.id)?;
    if !kodehub_store::arango::is_project_collection(coll) {
        return Err(ApiError::bad_request(format!(
            "`{coll}` is not a project node type: use /api/global/inherited"
        )));
    }
    let value = b.value.filter(|v| !v.is_null());
    Ok(Json(
        s.store
            .set_inherited(&b.id, &b.property, value.as_ref())
            .await?,
    ))
}

/// May `p` read (or, with `write`, set) inherited properties of the global node `id`?
async fn global_access(s: &AppState, p: &Principal, id: &str, write: bool) -> Result<(), ApiError> {
    let (coll, key) = id
        .split_once('/')
        .ok_or_else(|| ApiError::bad_request(format!("`{id}` is not a node id")))?;
    let o = ontology();
    let known = o
        .node(coll)
        .is_some_and(|t| t.props.iter().any(|p| p.rule == Rule::Inh));
    if !known || kodehub_store::arango::is_project_collection(coll) {
        return Err(ApiError::bad_request(format!(
            "`{coll}` is not a global node type with inherited properties"
        )));
    }
    if p.is_admin && p.is_human() {
        return Ok(());
    }
    let ok = match coll {
        "users" => p.kind == kodehub_store::identity::UserKind::Human && p.user == key,
        "remote_agents" => {
            (p.is_remote_agent() && p.user == key && !write)
                || s.store
                    .list_agent_users(p)
                    .await?
                    .iter()
                    .any(|a| a["key"] == key)
        }
        "orgs" => {
            let role = s.store.org_role(key, &p.user).await?;
            if write {
                role.as_deref() == Some("admin") && p.is_human()
            } else {
                role.is_some()
            }
        }
        "projects" => {
            let need = if write {
                Permission::Admin
            } else {
                Permission::Read
            };
            s.store
                .project_permission(p, key)
                .await?
                .is_some_and(|have| have >= need)
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(ApiError::forbidden(format!("no access to `{id}`")))
    }
}

/// An org's, user's, remote agent's or project's inherited properties.
pub async fn global_inherited(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Query(q): Query<IdQuery>,
) -> ApiResult<Value> {
    global_access(&s, &p, &q.id, false).await?;
    Ok(Json(s.store.inherited(&q.id).await?))
}

pub async fn put_global_inherited(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<SetInherited>,
) -> ApiResult<Value> {
    global_access(&s, &p, &b.id, true).await?;
    let value = b.value.filter(|v| !v.is_null());
    Ok(Json(
        s.store
            .set_inherited(&b.id, &b.property, value.as_ref())
            .await?,
    ))
}
