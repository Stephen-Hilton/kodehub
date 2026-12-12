//! Settings: agent backend, models and the headless-agent token selector. The selector only
//! ever stores and returns the *name* of an environment variable, never its value.

use axum::extract::State;
use axum::{Extension, Json};
use kodehub_core::config::Config;
use kodehub_store::Principal;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::AppState;

/// Names (never values) of env vars matching the pattern that are set and non-empty — asked of
/// the agent wrapper, which sources KODEHUB_ENV_FILE in its own process (decisions.md D-021).
pub fn available_token_vars(s: &AppState, pattern: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if s.engine.is_some() {
        // the agent program on this machine lists them (a laptop; the hub's own image has no
        // agent program, and a cluster has no developer tokens). It gets the short
        // environment every local agent gets, never the hub's.
        let mut cmd = std::process::Command::new(kodehub_runner::jobs::local_agent_bin());
        cmd.args(["token-names", pattern]).env_clear();
        for k in kodehub_runner::jobs::AGENT_INHERITS {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        if let Ok(out) = cmd.output() {
            names.extend(
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(String::from)
                    .filter(|l| !l.is_empty()),
            );
        }
    }
    if let Ok(re) = regex::Regex::new(pattern) {
        names.extend(std::env::vars_os().filter_map(|(k, v)| {
            let k = k.into_string().ok()?;
            (re.is_match(&k) && !v.is_empty()).then_some(k)
        }));
    }
    names.retain(|n| n != "ANTHROPIC_API_KEY");
    names.sort();
    names.dedup();
    names
}

fn view(s: &AppState, cfg: &Config) -> Value {
    json!({
        "agents": {
            "backend": cfg.agents.backend,
            "model": cfg.agents.model,
            "models": cfg.agents.models,
            "token_env": cfg.agents.token_env,
            "token_env_pattern": cfg.agents.token_env_pattern,
            "available_token_vars": available_token_vars(s, &cfg.agents.token_env_pattern),
            "api_key_configured": std::env::var_os("KODEHUB_ANTHROPIC_API_KEY").is_some_and(|v| !v.is_empty()),
            "recording": cfg.agents.recording,
        },
        "server": cfg.server,
    })
}

pub async fn get(State(s): State<AppState>) -> ApiResult<Value> {
    let cfg = s.config.read().await.clone();
    Ok(Json(view(&s, &cfg)))
}

/// The hub-wide configuration applies to every project of every user, so only the system
/// admin changes it. A project's own choice is its layered `agent_backend` setting.
fn hub_admin(who: &Principal) -> Result<(), ApiError> {
    if who.is_human() && who.is_admin {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "the hub-wide agent configuration is changed by the system admin; a project's \
             agent backend is its own setting (Configuration, the project node)",
        ))
    }
}

pub async fn put(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    headers: axum::http::HeaderMap,
    Json(mut cfg): Json<Config>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    hub_admin(&who)?;
    let mut w = s.config.write().await;
    // the allowed token-name pattern is a local config-file setting, not API-editable
    cfg.agents.token_env_pattern = w.agents.token_env_pattern.clone();
    validate(&cfg)?;
    *w = cfg;
    w.save().map_err(|e| ApiError::internal(e.to_string()))?;
    let c = w.clone();
    drop(w);
    Ok(Json(view(&s, &c)))
}

/// Patch agent settings, e.g. `{"token_env": "DEV2_TOKEN"}` or `{"backend": "recorded"}`.
pub async fn patch_agents(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    headers: axum::http::HeaderMap,
    Json(p): Json<Value>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    hub_admin(&who)?;
    let mut w = s.config.write().await;
    let mut cfg = w.clone();
    if let Some(v) = p.get("backend").and_then(Value::as_str) {
        cfg.agents.backend = v.into();
        if v == "recorded" {
            if let Some(e) = &s.engine {
                e.reset_recording();
            }
        }
    }
    if let Some(v) = p.get("model").and_then(Value::as_str) {
        cfg.agents.model = v.into();
    }
    if let Some(v) = p.get("token_env").and_then(Value::as_str) {
        cfg.agents.token_env = v.into();
    }
    if let Some(m) = p.get("models").and_then(Value::as_object) {
        for (k, v) in m {
            if let Some(v) = v.as_str() {
                cfg.agents.models.insert(k.clone(), v.into());
            }
        }
    }
    if let Some(v) = p.get("recording") {
        cfg.agents.recording = v.as_str().map(String::from);
    }
    validate(&cfg)?;
    *w = cfg;
    w.save().map_err(|e| ApiError::internal(e.to_string()))?;
    let c = w.clone();
    drop(w);
    s.events
        .emit("agent.activity", json!({"settings": "changed"}));
    Ok(Json(view(&s, &c)))
}

fn validate(cfg: &Config) -> Result<(), ApiError> {
    if !["claude_code", "api", "recorded"].contains(&cfg.agents.backend.as_str()) {
        return Err(ApiError::bad_request(
            "backend must be claude_code, api or recorded",
        ));
    }
    if !cfg.agents.token_env.is_empty() {
        if cfg.agents.token_env == "ANTHROPIC_API_KEY" {
            return Err(ApiError::bad_request(
                "ANTHROPIC_API_KEY may never be used by Kodehub",
            ));
        }
        let re = regex::Regex::new(&cfg.agents.token_env_pattern)
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
        if !re.is_match(&cfg.agents.token_env) {
            return Err(ApiError::bad_request(format!(
                "token_env `{}` does not match the allowed pattern {}",
                cfg.agents.token_env, cfg.agents.token_env_pattern
            )));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ the object store (A7)

/// Where this hub keeps objects: the saved choice (no secret), what the storage service is
/// doing right now, and which choices this installation offers.
pub async fn object_store(State(s): State<AppState>) -> ApiResult<Value> {
    let chosen = s.store.object_store().await?;
    let live = match s.store.object_storage().config().await {
        Ok(v) => v,
        Err(e) => json!({"service": true, "error": e.to_string()}),
    };
    Ok(Json(json!({"chosen": chosen, "live": live})))
}

/// Choose the object store (the system admin, in the app). The storage service switches first,
/// while it runs; only when it has accepted the new store is the choice saved. A store that
/// cannot be reached is refused and nothing changes.
pub async fn put_object_store(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::Extension(who): axum::Extension<kodehub_store::Principal>,
    Json(input): Json<Value>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    let choice = s.store.object_store_draft(&who, &input).await?;
    let live = s
        .store
        .object_storage()
        .configure(&choice)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let chosen = s.store.save_object_store(&who, &choice).await?;
    s.events
        .emit("settings.changed", json!({"key": "object_store"}));
    Ok(Json(json!({"chosen": chosen, "live": live})))
}

/// Keep the storage service in line with the saved choice: at start-up, and again whenever the
/// service has restarted (it starts as deployed and knows no customer bucket by itself).
pub fn spawn_object_store_sync(s: &AppState) {
    if !s.store.object_storage().is_service() {
        return;
    }
    let store = s.store.clone();
    tokio::spawn(async move {
        loop {
            match store.sync_object_store().await {
                Ok(true) => tracing::info!("object store: the storage service follows the setting"),
                Ok(false) => {}
                Err(e) => tracing::warn!("object store: {e}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        }
    });
}
