//! Bug reports and test validity (UI review 17, D-178): a reported bug becomes a test, and the
//! test review agent keeps the tests valid. The work itself is in `kodehub_store::bugs`.

use axum::extract::State;
use axum::{Extension, Json};
use kodehub_store::Principal;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::ProjectCtx;
use crate::error::ApiResult;
use crate::AppState;

#[derive(Deserialize)]
pub struct BugReport {
    pub title: String,
    pub report: String,
    #[serde(default)]
    pub node: Option<String>,
}

/// Report a bug: it is queued for the test author agent, which writes a test that reproduces
/// it at the right level of the C4 graph.
pub async fn report(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<BugReport>,
) -> ApiResult<Value> {
    let w = s
        .store
        .report_bug(&p.id, &b.title, &b.report, b.node.as_deref(), &who.id())
        .await?;
    s.events.emit(
        "work.queued",
        json!({"key": w["_key"], "agent_type": w["agent_type"]}),
    );
    Ok(Json(w))
}

/// The project's bug tests, with the state of each.
pub async fn list(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(s.store.bug_tests().await?)))
}

/// Ask the test review agent to check the tests now.
pub async fn review(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
) -> ApiResult<Value> {
    let w = s
        .store
        .queue_test_review(&p.id, "asked for", &who.id())
        .await?;
    if let Some(w) = &w {
        s.events.emit(
            "work.queued",
            json!({"key": w["_key"], "agent_type": w["agent_type"]}),
        );
    }
    Ok(Json(
        json!({"queued": w.as_ref().map(|w| w["_key"].clone()),
                   "already_queued": w.is_none()}),
    ))
}
