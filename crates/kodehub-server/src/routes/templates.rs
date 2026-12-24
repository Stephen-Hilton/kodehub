//! Templates (UI review 18.5, D-184): save a C4 subtree for reuse, find templates by words or by
//! idea, and bring them into a project by link or by copy.

use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use kodehub_store::{Permission, Principal};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::ProjectCtx;
use crate::error::ApiResult;
use crate::ApiError;
use crate::AppState;

fn person(who: &Principal) -> Result<(), ApiError> {
    if !who.is_human() {
        return Err(ApiError::forbidden(
            "templates are saved and brought in by people",
        ));
    }
    Ok(())
}

fn writer(who: &Principal, p: &ProjectCtx) -> Result<(), ApiError> {
    person(who)?;
    if p.permission < Permission::Write {
        return Err(ApiError::forbidden(
            "bringing templates in needs write access to the project",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct SaveBody {
    pub node: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// `me`, or `orgs/<id>` for an organization's template.
    pub owner: String,
    pub allow_link: bool,
    pub allow_clone: bool,
}

pub async fn save(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<ProjectCtx>,
    Json(b): Json<SaveBody>,
) -> ApiResult<Value> {
    person(&who)?;
    let owner = if b.owner == "me" || b.owner.is_empty() {
        format!("users/{}", who.user)
    } else {
        b.owner.clone()
    };
    let t = s
        .store
        .save_template(
            &who,
            &p.id,
            &b.node,
            &b.title,
            &b.description,
            &owner,
            b.allow_link,
            b.allow_clone,
        )
        .await?;
    Ok(Json(t))
}

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub q: String,
    pub level: Option<String>,
    /// words, ideas or both (the default).
    pub mode: Option<String>,
    pub limit: Option<usize>,
}

pub async fn search(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<ProjectCtx>,
    Query(q): Query<SearchQuery>,
) -> ApiResult<Value> {
    person(&who)?;
    let r = s
        .store
        .search_templates(
            &who,
            &p.id,
            &q.q,
            q.level.as_deref(),
            q.mode.as_deref().unwrap_or("both"),
            q.limit.unwrap_or(40),
        )
        .await?;
    Ok(Json(json!(r)))
}

pub async fn get_one(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(key): Path<String>,
) -> ApiResult<Value> {
    person(&who)?;
    Ok(Json(kodehub_store::templates::public(
        &s.store.template_for(&who, &key).await?,
    )))
}

/// Whose templates the caller may save: themself and their organizations.
pub async fn owners(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
) -> ApiResult<Value> {
    person(&who)?;
    let mut v = vec![json!({"id": "me", "label": "My template"})];
    for o in s.store.orgs_of(&who.user).await? {
        let k = o["_key"].as_str().or(o["id"].as_str()).unwrap_or_default();
        let id = if k.starts_with("orgs/") {
            k.to_string()
        } else {
            format!("orgs/{k}")
        };
        v.push(
            json!({"id": id, "label": format!("{}'s template", o["name"].as_str().unwrap_or(k))}),
        );
    }
    Ok(Json(json!(v)))
}

#[derive(Deserialize)]
pub struct ImportBody {
    pub picks: Vec<Value>,
}

pub async fn import(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<ProjectCtx>,
    Json(b): Json<ImportBody>,
) -> ApiResult<Value> {
    writer(&who, &p)?;
    if b.picks.is_empty() {
        return Err(ApiError::bad_request("choose at least one template"));
    }
    let out = s.store.import_templates(&who, &p.id, &b.picks).await?;
    s.events.emit(
        "node.changed",
        json!({"change": "templates", "count": out.len()}),
    );
    Ok(Json(json!({"imported": out})))
}

pub async fn links(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(json!(s.store.project_links(&p.id).await?)))
}

#[derive(Deserialize)]
pub struct RelinkBody {
    /// The version to link: a release of the template's project.
    pub release: String,
}

/// Move a link to another version of its template.
pub async fn relink(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<ProjectCtx>,
    Path(key): Path<String>,
    Json(b): Json<RelinkBody>,
) -> ApiResult<Value> {
    writer(&who, &p)?;
    let out = s.store.relink(&who, &p.id, &key, &b.release).await?;
    s.events
        .emit("node.changed", json!({"change": "link version"}));
    Ok(Json(out))
}

/// Delete a template and its versions; refused while a project links to it.
pub async fn remove(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(key): Path<String>,
) -> ApiResult<Value> {
    person(&who)?;
    Ok(Json(s.store.delete_template(&who, &key).await?))
}

pub async fn link_to_clone(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<ProjectCtx>,
    Path(key): Path<String>,
) -> ApiResult<Value> {
    writer(&who, &p)?;
    let out = s.store.link_to_clone(&p.id, &key).await?;
    s.events
        .emit("node.changed", json!({"change": "link cloned"}));
    Ok(Json(out))
}

pub async fn unlink(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<ProjectCtx>,
    Path(key): Path<String>,
) -> ApiResult<Value> {
    writer(&who, &p)?;
    s.store.unlink(&who, &p.id, &key).await?;
    s.events.emit("node.changed", json!({"change": "unlinked"}));
    Ok(Json(json!({"unlinked": key})))
}
