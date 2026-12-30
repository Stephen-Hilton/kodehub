//! The routes of the orchestration agent (build spec O-2, O-12): operational metadata, the
//! six cluster actions and their log. `auth::check` lets the agent's token reach these and
//! nothing else.

use axum::extract::{Query, State};
use axum::{Extension, Json};
use kodehub_store::identity::Principal;
use kodehub_store::ops::is_orchestration_agent;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::AppState;

fn agent_or_admin(who: &Principal) -> Result<(), ApiError> {
    if is_orchestration_agent(who) || (who.is_human() && who.is_admin) {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "operational metadata is read by the orchestration agent and by administrators of the installation",
        ))
    }
}

/// Container health, resource use, queue depth, lock and lease counts, error rates, and what
/// the settings ask for. No code, diff, prompt, document or test output.
pub async fn metrics(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
) -> ApiResult<Value> {
    agent_or_admin(&who)?;
    let mut m = s.store.ops_metrics().await?;
    if let Some(c) = &s.cluster {
        match c.containers().await {
            Ok(list) => m["containers"] = json!(list),
            Err(e) => m["containers_error"] = json!(e.to_string()),
        }
    }
    Ok(Json(m))
}

#[derive(Deserialize)]
pub struct LogQ {
    pub limit: Option<usize>,
}

/// The log of the agent's actions, newest first.
pub async fn actions(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Query(q): Query<LogQ>,
) -> ApiResult<Value> {
    agent_or_admin(&who)?;
    Ok(Json(json!(
        s.store.ops_actions(q.limit.unwrap_or(100)).await?
    )))
}

#[derive(Deserialize)]
pub struct Act {
    pub action: String,
    #[serde(default)]
    pub params: Value,
}

/// Take one of the six actions. Only the orchestration agent calls this: people act by
/// changing a setting, which the agent sees.
pub async fn act(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Act>,
) -> ApiResult<Value> {
    if !is_orchestration_agent(&who) {
        return Err(ApiError::forbidden(
            "cluster actions are taken by the orchestration agent; change a setting (for example `pause all work`) and it acts on it",
        ));
    }
    if !kodehub_store::ops::ACTIONS.contains(&b.action.as_str()) {
        return Err(ApiError::bad_request(format!(
            "`{}` is not an action of the orchestration agent (one of {})",
            b.action,
            kodehub_store::ops::ACTIONS.join(", ")
        )));
    }
    if b.action == "restart_container" {
        // the cluster runtime restarts it; the action is logged either way
        let name = b.params["name"].as_str().unwrap_or("").to_string();
        let done = match &s.cluster {
            None => Err("this installation has no cluster to restart containers in".to_string()),
            Some(_) if name.is_empty() => {
                Err("restart_container names a container (`name`)".into())
            }
            Some(c) => c.restart(&name).await.map_err(|e| e.to_string()),
        };
        return match done {
            Ok(()) => Ok(Json(
                s.store
                    .log_ops_action(&b.action, &b.params, true, json!({"restarted": name}))
                    .await?,
            )),
            Err(e) => {
                s.store
                    .log_ops_action(&b.action, &b.params, false, json!({"error": e}))
                    .await?;
                Err(ApiError::bad_request(e))
            }
        };
    }
    let done = s.store.ops_act(&b.action, &b.params).await?;
    if b.action == "set_claiming" {
        s.events
            .emit("ops.claiming", json!({"paused": done["result"]["paused"]}));
    }
    Ok(Json(done))
}

#[derive(Deserialize)]
pub struct StatusQ {
    pub project: Option<String>,
}

/// Whether new work is being claimed, for the installation and for one project the caller
/// can read: what the web application shows next to the `pause all work` setting.
pub async fn status(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Query(q): Query<StatusQ>,
) -> ApiResult<Value> {
    let state = s.store.ops_state().await?;
    let app = &state["paused"]["app"];
    let mut out = json!({
        "claiming": if app.is_null() { "open" } else { "paused" },
        "paused": {"app": !app.is_null(), "since": app["since"]},
        "worker_checked_at": s.store.worker_checked_at().await?,
    });
    if let Some(p) = q.project.filter(|p| !p.is_empty()) {
        if !is_orchestration_agent(&who) && s.store.project_permission(&who, &p).await?.is_none() {
            return Err(ApiError::forbidden(format!("no access to project `{p}`")));
        }
        let own = &state["paused"][format!("project:{p}")];
        let stopped = s.store.claims_stopped(&p).await?;
        out["project"] = json!({
            "id": p, "paused": !own.is_null(), "since": own["since"],
            "claiming": if stopped.is_some() { "stopped" } else { "open" },
            "why": stopped,
        });
    }
    Ok(Json(out))
}
