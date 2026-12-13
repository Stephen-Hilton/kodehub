//! The workflow an outside agent follows (build spec A3.2, A3.3, A3.5, A4.5): agent sessions
//! and their heartbeat, next work and claim, intent, locks, checkout, submit, test results,
//! flags, and the signed public agent profiles. The MCP tools of the same names map onto
//! these routes, on the gateway's MCP service and on the CLI's local endpoint alike (C-29).
//!
//! Claim and lock are refused for a session the CLI did not start before they reach this
//! file: `auth::check` does it, in the gateway (C-28).

use std::collections::BTreeMap;

use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use kodehub_store::workflow::SubmitFile;
use kodehub_store::{Principal, Store};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::ProjectCtx;
use crate::error::{ApiError, ApiResult};
use crate::AppState;

fn wrapped(p: &Principal) -> Result<String, ApiError> {
    Store::require_wrapped(p).map_err(|_| ApiError::wrap_required())
}

// ---------------------------------------------------------------------- agent sessions

#[derive(Deserialize)]
pub struct StartSession {
    /// Process id of the agent on the CLI's machine.
    #[serde(default)]
    pub pid: Option<i64>,
    #[serde(default)]
    pub host: String,
    /// The agent command. Only its first word is kept.
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub name: String,
}

/// Open an agent session (the CLI calls this with its own credential before it starts the
/// agent). Answers the session credential once.
pub async fn start_session(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<StartSession>,
) -> ApiResult<Value> {
    let (token, session) = s
        .store
        .start_agent_session(
            &who,
            &p.id,
            &json!({"pid": b.pid, "host": b.host, "command": b.command, "name": b.name}),
        )
        .await?;
    s.events.emit(
        "agent.session",
        json!({"session": session["_key"], "state": "started", "agent": session["agent"]}),
    );
    Ok(Json(json!({
        "session": session["_key"], "token": token, "project": p.id,
        "heartbeat_secs": session["heartbeat_secs"], "lease_expires": session["lease_expires"],
    })))
}

pub async fn sessions(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(json!(s.store.list_agent_sessions(&p.id).await?)))
}

/// The session a call is about must be the caller's own.
fn own_session(who: &Principal, key: &str) -> Result<(), ApiError> {
    if who.session.as_deref() == Some(key) {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "an agent session's heartbeat and signals come from that session's own credential",
        ))
    }
}

#[derive(Deserialize, Default)]
pub struct Beat {
    /// The agent's process id, as the CLI sees it.
    #[serde(default)]
    pub pid: Option<i64>,
}

pub async fn heartbeat(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    Json(b): Json<Beat>,
) -> ApiResult<Value> {
    own_session(&who, &k)?;
    let v = s.store.session_heartbeat(&k, b.pid).await?;
    Ok(Json(json!({
        "session": k, "lease_expires": v["lease_expires"], "heartbeats": v["heartbeats"],
        "heartbeat_secs": v["heartbeat_secs"],
    })))
}

#[derive(Deserialize)]
pub struct Signal {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub detail: String,
}

/// An activity signal from an agent hook (C-1). Recorded; renews nothing.
pub async fn signal(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    Json(b): Json<Signal>,
) -> ApiResult<Value> {
    own_session(&who, &k)?;
    let kind = if b.kind.trim().is_empty() {
        "activity"
    } else {
        b.kind.trim()
    };
    let v = s.store.session_signal(&k, kind, &b.detail).await?;
    Ok(Json(
        json!({"session": k, "activity_count": v["activity_count"]}),
    ))
}

// ---------------------------------------------------------------------- the eight tools

pub async fn intro() -> ApiResult<Value> {
    Ok(Json(json!({
        "text": kodehub_store::workflow::intro_text(),
        "tools": kodehub_core::tools::WORKFLOW_TOOLS,
        "commands": [
            "kodehub agent start -- <agent command>",
            "kodehub new-file <path> --component <component>",
            "kodehub move-file <from> <to>",
            "kodehub checkout",
            "kodehub submit --work-item <key>",
        ],
    })))
}

#[derive(Deserialize, Default)]
pub struct NextQ {
    #[serde(default)]
    pub agent_type: Option<String>,
}

pub async fn next_work(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Query(q): Query<NextQ>,
) -> ApiResult<Value> {
    let session = who.session.as_ref().map(|k| format!("agent_sessions/{k}"));
    let w = s
        .store
        .next_work(
            &p.id,
            q.agent_type.as_deref().filter(|t| !t.is_empty()),
            session.as_deref(),
        )
        .await?;
    Ok(Json(json!({"work_item": w})))
}

#[derive(Deserialize, Default)]
pub struct Claim {
    #[serde(default)]
    pub work_item: Option<String>,
    #[serde(default)]
    pub agent_type: Option<String>,
    #[serde(default)]
    pub heartbeat: bool,
}

pub async fn claim(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Claim>,
) -> ApiResult<Value> {
    let sid = wrapped(&who)?;
    let session = s
        .store
        .agent_session(who.session.as_deref().unwrap_or(""))
        .await?;
    let beat = session["heartbeat_secs"].as_i64().unwrap_or(30);
    let item = b.work_item.as_deref().filter(|k| !k.is_empty());
    if b.heartbeat {
        let k = item.ok_or_else(|| ApiError::bad_request("name the work item to renew"))?;
        let lease = beat * kodehub_store::workflow::MISSED_HEARTBEATS;
        if !s
            .store
            .heartbeat(kodehub_store::key_of(k), &sid, lease)
            .await?
        {
            return Err(ApiError::conflict(format!(
                "work item {k} is not claimed by this session"
            )));
        }
        let w = s.store.work_item(kodehub_store::key_of(k)).await?;
        return Ok(Json(
            json!({"lease_expires": w["lease_expires"], "work_item": w, "heartbeat_secs": beat}),
        ));
    }
    let w = s
        .store
        .claim_for_session(
            &p.id,
            &sid,
            item,
            b.agent_type.as_deref().filter(|t| !t.is_empty()),
        )
        .await?;
    if let Some(w) = &w {
        s.events.emit(
            "work.claimed",
            json!({"key": w["_key"], "owner": sid, "agent": who.id()}),
        );
    }
    Ok(Json(json!({
        "lease_expires": w.as_ref().map(|w| w["lease_expires"].clone()),
        "work_item": w, "heartbeat_secs": beat,
    })))
}

#[derive(Deserialize)]
pub struct Intent {
    pub work_item: String,
    pub nodes: Vec<String>,
    #[serde(default)]
    pub description: String,
}

/// Declare what a work item will change; the answer is the overlap (other intents and other
/// sessions' locks on the same nodes).
pub async fn declare_intent(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Intent>,
) -> ApiResult<Value> {
    let key = kodehub_store::key_of(&b.work_item).to_string();
    let w = s.store.work_item(&key).await?;
    if w["project"] != json!(p.id) {
        return Err(ApiError::not_found(format!("work item {key}")));
    }
    let nodes: Vec<String> = b
        .nodes
        .iter()
        .map(|n| s.store.db.qid(n.trim()))
        .collect::<Result<_, _>>()?;
    // who else declared the same nodes (read before this intent is written)
    let mut overlaps: Vec<Value> = Vec::new();
    for o in s.store.list_intents(&p.id).await? {
        if o["work_item"] == json!(key) || o["state"] != "active" {
            continue;
        }
        let theirs = o["nodes"].as_array().cloned().unwrap_or_default();
        for n in nodes.iter().filter(|n| theirs.contains(&json!(n))) {
            overlaps.push(json!({"node": n, "work_item": o["work_item"],
                "holder": format!("work item {}", o["work_item"].as_str().unwrap_or(""))}));
        }
    }
    let mine = who.session.as_ref().map(|k| format!("agent_sessions/{k}"));
    for l in s.store.list_locks(&p.id).await? {
        if mine.as_deref() == l["holder"].as_str() {
            continue;
        }
        if nodes.contains(&l["node"].as_str().unwrap_or("").to_string()) {
            overlaps.push(
                json!({"node": l["node"], "work_item": l["work_item"], "holder": l["agent"]}),
            );
        }
    }
    let d = s
        .store
        .register_intent(&key, &nodes, &b.description, false)
        .await?;
    // which of the declared nodes to lock now: the decision model's recommendation (H-25)
    let recommended = s
        .store
        .recommend_locks(&p.id, mine.as_deref(), &nodes)
        .await?;
    Ok(Json(json!({
        "decision": d["decision"].as_str().unwrap_or("proceed"), "overlaps": overlaps,
        "detail": d, "recommended_locks": recommended,
    })))
}

#[derive(Deserialize)]
pub struct Lock {
    pub nodes: Vec<String>,
    #[serde(default)]
    pub work_item: Option<String>,
    #[serde(default)]
    pub extend: bool,
}

pub async fn lock(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Lock>,
) -> ApiResult<Value> {
    let sid = wrapped(&who)?;
    let locks = s
        .store
        .lock_nodes(
            &p.id,
            &sid,
            &who,
            &b.nodes,
            b.work_item.as_deref(),
            b.extend,
        )
        .await?;
    s.events.emit(
        "nodes.locked",
        json!({"holder": sid, "nodes": b.nodes, "agent": who.id()}),
    );
    Ok(Json(json!({"locks": locks})))
}

/// Who holds which node (open to every caller: locks are there to be seen, H-8).
pub async fn locks(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(json!({"locks": s.store.list_locks(&p.id).await?})))
}

#[derive(Deserialize, Default)]
pub struct Checkout {
    #[serde(default)]
    pub nodes: Vec<String>,
    #[serde(default)]
    pub have: BTreeMap<String, String>,
    #[serde(default)]
    pub root: Option<String>,
}

pub async fn checkout(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Checkout>,
) -> ApiResult<Value> {
    let sid = wrapped(&who)?;
    let mut have = BTreeMap::new();
    for (n, h) in &b.have {
        have.insert(s.store.db.qid(n)?, h.clone());
    }
    Ok(Json(
        s.store
            .checkout(&p.id, &sid, &b.nodes, &have, b.root.as_deref())
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct Submit {
    pub work_item: String,
    #[serde(default)]
    pub files: Vec<SubmitFile>,
    #[serde(default = "yes")]
    pub done: bool,
}

fn yes() -> bool {
    true
}

pub async fn submit(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Submit>,
) -> ApiResult<Value> {
    let sid = wrapped(&who)?;
    let v = s
        .store
        .submit_change(&p.id, &sid, &who, &b.work_item, &b.files, b.done)
        .await?;
    if v["state"] == "reviewing" {
        let key = kodehub_store::key_of(&b.work_item).to_string();
        s.events.emit(
            "proposal.updated",
            json!({"work_item": key, "state": "reviewing"}),
        );
        // review and tests take it from here (hard rule 6): the hub's own, or, for what
        // `hub_runs` leaves to the project, a review item and the project's worker's results
        s.execute_proposal(&key);
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct TestResults {
    pub work_item: String,
    pub results: Vec<Value>,
    #[serde(default)]
    pub platform: Option<String>,
}

pub async fn test_results(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<TestResults>,
) -> ApiResult<Value> {
    let sid = wrapped(&who)?;
    Ok(Json(
        s.store
            .report_test_results(&p.id, &sid, &b.work_item, &b.results, b.platform.as_deref())
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct Flag {
    pub node: String,
    pub reason: String,
    #[serde(default)]
    pub kind: String,
}

/// Mark a node as suspicious or needing follow-up: a work item about it is queued (H-7).
pub async fn flag(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Flag>,
) -> ApiResult<Value> {
    let w = s
        .store
        .flag_node(&p.id, &b.node, &b.reason, b.kind.trim(), &who.id())
        .await?;
    s.events.emit(
        "work.queued",
        json!({"key": w["_key"], "agent_type": w["agent_type"], "flag": b.node}),
    );
    Ok(Json(w))
}

// ---------------------------------------------------------------------- agent profiles

/// The public agent profiles this hub serves (C-5): every version of each, without bodies.
pub async fn profiles() -> ApiResult<Value> {
    let list: Vec<Value> = kodehub_core::profiles::shipped()
        .into_iter()
        .map(|p| json!({"name": p.name, "version": p.version, "title": p.title}))
        .collect();
    Ok(Json(json!({"profiles": list})))
}

#[derive(Deserialize, Default)]
pub struct ProfileQ {
    #[serde(default)]
    pub version: Option<String>,
}

/// One profile with its signature: the named version, or the newest.
pub async fn profile(Path(name): Path<String>, Query(q): Query<ProfileQ>) -> ApiResult<Value> {
    let version = q.version.as_deref().filter(|v| !v.is_empty());
    let p = kodehub_core::profiles::shipped_profile(&name, version).ok_or_else(|| {
        ApiError::not_found(match version {
            Some(v) => format!("agent profile {name}@{v}"),
            None => format!("agent profile {name}"),
        })
    })?;
    Ok(Json(json!(p)))
}
