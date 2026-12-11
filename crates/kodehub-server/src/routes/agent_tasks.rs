//! The tasks of Kodehub's own agents (build spec F-2): a `hosted-agent` takes its task and
//! hands its answer back here, through the gateway, like any other client. Only the token
//! the task was started with opens it; to every other caller the task does not exist.

use axum::extract::{Path, State};
use axum::{Extension, Json};
use kodehub_store::identity::AuthVia;
use kodehub_store::Principal;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::AppState;

/// The id of the task token behind a call: a short-lived internal token, nothing else.
fn task_token(p: &Principal) -> Result<&str, ApiError> {
    match (&p.token_id, p.via) {
        (Some(id), AuthVia::Internal) => Ok(id),
        _ => Err(ApiError::forbidden(
            "an agent task is taken and answered by the agent it was started for",
        )),
    }
}

pub async fn take(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let token = task_token(&p)?;
    Ok(Json(s.store.take_agent_task(&id, Some(token)).await?))
}

pub async fn answer(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
    Json(result): Json<Value>,
) -> ApiResult<Value> {
    let token = task_token(&p)?;
    s.store.answer_agent_task(&id, Some(token), result).await?;
    Ok(Json(json!({"ok": true})))
}
