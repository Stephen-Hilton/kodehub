//! The hub's side of the Git sync (build spec A4.2 to A4.4). The Kodehub CLI runs Git on the
//! customer's machine; these routes answer what is ready, what the repository looks like,
//! and take what the CLI found. No route here, and nothing in the hub, runs Git (C-19).

use std::collections::BTreeMap;

use axum::extract::State;
use axum::{Extension, Json};
use kodehub_store::Principal;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::ProjectCtx;
use crate::error::ApiResult;
use crate::AppState;

/// What is ready to sync at the project's granularity, and what waits and why.
pub async fn plan(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(s.store.sync_plan(&p.id).await?))
}

#[derive(Deserialize, Default)]
pub struct Export {
    /// A release key or label; the current release when left out.
    #[serde(default)]
    pub release: Option<String>,
    /// Path → hash of the files the caller already holds.
    #[serde(default)]
    pub have: BTreeMap<String, String>,
    /// The start of a timer run's window.
    #[serde(default)]
    pub since: Option<String>,
}

/// The project as the fixed repository layout, each path with its node (the manifest).
pub async fn export(State(s): State<AppState>, Json(b): Json<Export>) -> ApiResult<Value> {
    Ok(Json(
        s.store
            .sync_export(b.release.as_deref(), &b.have, b.since.as_deref())
            .await?,
    ))
}

/// The CLI reports a push, or how far it has read the remote.
pub async fn record(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Value>,
) -> ApiResult<Value> {
    let state = s.store.record_sync(&p.id, &who.id(), &b).await?;
    s.events.emit(
        "git.synced",
        json!({"kind": b["kind"], "label": b["label"], "commit": b["commit"]}),
    );
    Ok(Json(state))
}

/// A commit found in Git becomes a work item labelled with the release it was based on.
/// No code changes here (C-20).
pub async fn pull(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Value>,
) -> ApiResult<Value> {
    let out = s.store.sync_pull(&p.id, &who.id(), &b).await?;
    if out["existing"] == false && out["work_item"].is_string() {
        s.events.emit(
            "work_item.queued",
            json!({"work_item": out["work_item"], "kind": "git_change",
                   "based_on_release": out["based_on_release"]}),
        );
    }
    Ok(Json(out))
}

#[derive(serde::Deserialize)]
pub struct GitDecision {
    /// `apply`, `adapt` or `reject`.
    pub decision: String,
    #[serde(default)]
    pub reason: String,
    /// For `adapt`: `[{path, content}]`, what each differing file should read now.
    #[serde(default)]
    pub files: Vec<Value>,
}

/// Decide a change found in Git: apply it, adapt it or reject it (C-20). Apply and adapt queue
/// coding work that goes through the usual gates; the `git_change` item itself is then done.
pub async fn decide_change(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    axum::extract::Path(work_item): axum::extract::Path<String>,
    Json(b): Json<GitDecision>,
) -> ApiResult<Value> {
    if p.permission < kodehub_store::identity::Permission::Write {
        return Err(crate::error::ApiError::forbidden(
            "`write` access is required",
        ));
    }
    let key = kodehub_store::key_of(&work_item).to_string();
    let w = s.store.work_item(&key).await?;
    // an item another agent holds is that agent's to decide
    let mine = who
        .session
        .as_ref()
        .map(|x| format!("{}/{x}", kodehub_store::workflow::AGENT_SESSIONS));
    if w["state"] == "claimed" && w["owner"].as_str() != mine.as_deref() {
        return Err(kodehub_store::StoreError::Conflict(format!(
            "work item {key} is claimed by {}: its holder decides it",
            w["owner"].as_str().unwrap_or("another agent")
        ))
        .into());
    }
    let out = s
        .store
        .decide_git_change(&p.id, &key, &b.decision, &b.reason, &b.files, &who.id())
        .await?;
    let result = json!({"git_decision": out, "change_log": b.reason});
    match (&mine, w["state"].as_str()) {
        (Some(owner), Some("claimed")) => {
            s.store
                .complete_work_item(&key, owner, json!(b.reason), result)
                .await?;
        }
        _ => {
            // decided by a person (or an agent that did not claim it): nothing is left to do
            s.store
                .patch_work_item(
                    &key,
                    json!({"state": "done", "done_at": kodehub_core::model::now_iso(),
                           "done_with": who.id(), "result": result}),
                )
                .await?;
        }
    }
    s.events.emit("work.updated", json!({"work_item": key}));
    if let Some(q) = out["queued"].as_str() {
        s.events.emit(
            "work_item.queued",
            json!({"work_item": q, "kind": kodehub_store::gitsync::GIT_APPLY_KIND}),
        );
    }
    Ok(Json(out))
}
