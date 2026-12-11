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
