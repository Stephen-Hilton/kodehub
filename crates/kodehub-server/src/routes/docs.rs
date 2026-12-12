//! Documentation (build spec A11 and C6; docs/ontology.md `docs`).
//!
//! The project document is the project's front page: `GET /api/projects/{id}/document` reads
//! it by key (one document) and returns its cached, sanitised HTML. Node and release documents
//! are read one at a time, each with the titles of its children, so a page loads only what is
//! opened. Bodies are Markdown; they are sanitised when written and again when rendered.
//!
//! Who may write (DOC-5, DOC-8): a person; an internal agent whose type holds the
//! `write_documents` permission (the documentation agent, never the coding agent); and a
//! customer's own remote agent. Only a person's revision is "a human revision": any other
//! author's revision over a person's is kept as a proposal, which a person accepts or discards.

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::{Extension, Json};
use kodehub_store::docs::{DocWrite, DOC_AGENT, WRITE_DOCUMENTS};
use kodehub_store::identity::Permission;
use kodehub_store::Principal;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::AppState;

#[derive(Deserialize, Default)]
pub struct NodeQuery {
    #[serde(default)]
    pub node: Option<String>,
    /// Read through a release: a frozen one shows the revisions it pinned (DOC-15).
    #[serde(default)]
    pub release: Option<String>,
}

fn node_of(q: &NodeQuery) -> Result<&str, ApiError> {
    q.node.as_deref().filter(|n| !n.is_empty()).ok_or_else(|| {
        ApiError::bad_request(
            "`node` is required (for example components/x, releases/r1 or project)",
        )
    })
}

/// The project document: the project's README and front page (C6.1). One read of one document
/// by key; the HTML comes from the cache written with its current revision (C6.4).
pub async fn project_document(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    if s.store.project_permission(&who, &id).await?.is_none() {
        return Err(ApiError::forbidden(format!("no access to project `{id}`")));
    }
    let (mut view, cost) = s.store.for_project(&id).project_document().await?;
    view["cost"] = cost;
    view["project"] = json!(id);
    Ok(Json(view))
}

/// A node's, release's or the project's document with the titles of its children.
pub async fn get(State(s): State<AppState>, Query(q): Query<NodeQuery>) -> ApiResult<Value> {
    let node = node_of(&q)?;
    let release = match q.release.as_deref().filter(|r| !r.is_empty()) {
        Some(r) => Some(s.store.resolve_release(r).await?),
        None => None,
    };
    Ok(Json(s.store.document_of(node, release.as_deref()).await?))
}

/// One level of children of a documented node, from the graph (DOC-14, DOC-16).
pub async fn children(State(s): State<AppState>, Query(q): Query<NodeQuery>) -> ApiResult<Value> {
    let node = node_of(&q)?;
    let release = match q.release.as_deref().filter(|r| !r.is_empty()) {
        Some(r) => Some(s.store.resolve_release(r).await?),
        None => None,
    };
    Ok(Json(json!({
        "node": node,
        "children": s.store.document_children(node, release.as_deref()).await?,
    })))
}

/// Every revision of a document, newest first.
pub async fn revisions(State(s): State<AppState>, Query(q): Query<NodeQuery>) -> ApiResult<Value> {
    Ok(Json(json!(s.store.document_revisions(node_of(&q)?).await?)))
}

/// Documentation state per node, for the buttons on the graphs (C6.8).
pub async fn status(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(s.store.document_status().await?))
}

#[derive(Deserialize)]
pub struct WriteBody {
    pub node: String,
    pub body: String,
    /// The node version the text was written from (default: the node's current version).
    #[serde(default)]
    pub written_against: Option<String>,
    #[serde(default)]
    pub work_item: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Who is writing, and whether that is a person. An internal agent needs `write_documents`.
async fn author(s: &AppState, who: &Principal) -> Result<(String, bool), ApiError> {
    use kodehub_store::identity::{AuthVia, UserKind};
    match (who.kind, who.via) {
        (UserKind::Human, _) => Ok((who.id(), true)),
        (UserKind::Agent, AuthVia::Internal) => {
            if !s.store.agent_may(&who.user, WRITE_DOCUMENTS).await? {
                return Err(ApiError::forbidden(format!(
                    "the `{}` agent may not write documents: node documents are written by the \
                     `{DOC_AGENT}` agent, never by the agent that wrote the code (DOC-5)",
                    who.user
                )));
            }
            let doc = s.store.agent(&who.user).await?;
            Ok((doc["_id"].as_str().unwrap_or(&who.id()).to_string(), false))
        }
        (UserKind::Agent, _) => Ok((who.id(), false)),
    }
}

/// DOC-5 for an agent outside the hub: the agent that wrote the code does not document it.
/// Returns the documentation work item the write completes, when the caller's session holds
/// one for this node.
async fn remote_author_check(
    s: &AppState,
    who: &Principal,
    node: &str,
) -> Result<Option<String>, ApiError> {
    if !who.is_remote_agent() {
        return Ok(None);
    }
    s.store
        .remote_document_author(who, node)
        .await?
        .map_err(ApiError::forbidden)
}

/// A documentation work item a CLI-wrapped agent claimed is done once its document is
/// written: nothing else has to close it (DOC-8).
async fn finish_document_item(
    s: &AppState,
    who: &Principal,
    item: Option<String>,
    written: &Value,
) -> Result<(), ApiError> {
    let (Some(item), Some(session)) = (item, who.session.as_ref()) else {
        return Ok(());
    };
    let owner = format!("{}/{session}", kodehub_store::workflow::AGENT_SESSIONS);
    s.store
        .complete_work_item(
            &item,
            &owner,
            json!({"summary": format!("wrote the document of {}", written["node"].as_str().unwrap_or("the node"))}),
            json!({"document": written["id"], "version": written["version"],
                   "proposal": written.get("proposed").cloned().unwrap_or(Value::Null)}),
        )
        .await?;
    s.events.emit("work.updated", json!({"work_item": item}));
    Ok(())
}

fn write_of(b: WriteBody, by: String, human: bool) -> (String, DocWrite) {
    (
        b.node,
        DocWrite {
            body: b.body,
            by,
            human,
            written_against: b.written_against,
            work_item: b.work_item,
            reason: b.reason,
        },
    )
}

/// Create a node's document. A node has at most one: a second is refused with 409 (DOC-1).
pub async fn create(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<WriteBody>,
) -> ApiResult<Value> {
    let (by, human) = author(&s, &who).await?;
    let item = remote_author_check(&s, &who, &b.node).await?;
    let (node, w) = write_of(b, by, human);
    let mut v = s.store.create_document(&node, &w).await?;
    finish_document_item(&s, &who, item.clone(), &v).await?;
    if let Some(i) = item {
        v["completed_work_item"] = json!(i);
    }
    s.events
        .emit("document.changed", json!({"node": v["node"]}));
    Ok(Json(v))
}

/// Write a revision of a node's document (creating the document when there is none).
pub async fn put(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<WriteBody>,
) -> ApiResult<Value> {
    let (by, human) = author(&s, &who).await?;
    let item = remote_author_check(&s, &who, &b.node).await?;
    let (node, w) = write_of(b, by, human);
    let mut v = s.store.write_document(&node, &w).await?;
    finish_document_item(&s, &who, item.clone(), &v).await?;
    if let Some(i) = item {
        v["completed_work_item"] = json!(i);
    }
    s.events
        .emit("document.changed", json!({"node": v["node"]}));
    Ok(Json(v))
}

/// Retire a node's document (a person only).
pub async fn retire(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<NodeQuery>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    let node = node_of(&q)?;
    let d = s.store.retire_document(node).await?;
    s.events
        .emit("document.changed", json!({"node": d["node"]}));
    Ok(Json(d))
}

#[derive(Deserialize)]
pub struct RenderBody {
    pub body: String,
}

/// Render Markdown exactly as a saved document would be (the editor's preview): raw HTML
/// removed, output sanitised. Nothing is stored.
pub async fn render(Json(b): Json<RenderBody>) -> ApiResult<Value> {
    let clean = kodehub_core::markdown::sanitize_source(&b.body);
    Ok(Json(json!({
        "html": kodehub_core::markdown::render(&clean), "body": clean,
    })))
}

#[derive(Deserialize)]
pub struct DecideBody {
    pub version: String,
    pub accept: bool,
}

/// Accept or discard a revision proposed on top of a person's (a person only, C6.5).
pub async fn decide(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    headers: HeaderMap,
    Json(b): Json<DecideBody>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    let v = s
        .store
        .decide_document_proposal(&b.version, b.accept, &who.id())
        .await?;
    s.events
        .emit("document.changed", json!({"node": v["node"]}));
    Ok(Json(v))
}

/// Queue the documentation agent now for every missing or stale document (it otherwise runs
/// after each accepted work item).
pub async fn refresh(
    State(s): State<AppState>,
    Extension(ctx): Extension<crate::auth::ProjectCtx>,
) -> ApiResult<Value> {
    if ctx.permission < Permission::Write {
        return Err(ApiError::forbidden("`write` access is required"));
    }
    let queued = s.store.queue_documentation(None).await?;
    Ok(Json(json!({
        "queued": queued.iter().map(|w| json!({"work_item": w["_key"], "node": w["target"]})).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct ImageBody {
    /// The image bytes, base64. PNG, JPEG, GIF or WebP; the type is read from the bytes.
    pub data: String,
}

/// Upload an image for the project's documents into object storage (DOC-11). The answer
/// carries the reference to put in a document: `![alt](object:<name>)`.
pub async fn upload_image(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<ImageBody>,
) -> ApiResult<Value> {
    use base64::Engine as _;
    // whoever may write a document may add its pictures
    author(&s, &who).await?;
    let raw = b.data.split_once("base64,").map(|x| x.1).unwrap_or(&b.data);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw.trim())
        .map_err(|e| ApiError::bad_request(format!("`data` is not base64: {e}")))?;
    Ok(Json(s.store.put_document_image(bytes).await?))
}

/// A document image, from object storage. Its name is its content hash, so it never changes.
pub async fn image(
    State(s): State<AppState>,
    Path(name): Path<String>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let (bytes, media) = s.store.document_image(&name).await?;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, media),
            (
                axum::http::header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}
