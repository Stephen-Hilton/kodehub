//! Work queue, schedules, triggers, intents and spend (spec §3.3, §4.4, §5.7, §10, §12.2).

use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use kodehub_store::queue::NewWorkItem;
use kodehub_store::Principal;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::ProjectCtx;
use crate::error::{ApiError, ApiResult};
use crate::AppState;

#[derive(Deserialize, Default)]
pub struct ListQ {
    pub state: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

pub async fn list(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Query(q): Query<ListQ>,
) -> ApiResult<Value> {
    Ok(Json(json!(
        s.store
            .list_work_items(Some(&p.id), q.state.as_deref(), q.limit.unwrap_or(200))
            .await?
    )))
}

pub async fn stats(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    let mut v = s.store.queue_stats(&p.id).await?;
    v["spend"] = s.store.project_spend(&p.id).await?;
    v["in_progress"] = json!(s.store.in_progress_by_node(&p.id).await?);
    // the login the agents use by default: its name and kind, and a subscription's last
    // reported usage limits (UI review 11.4); never the secret
    let backend = s.store.setting(&p.id, "agent_backend").await?;
    let backend = backend.as_str().unwrap_or("claude_code").to_string();
    v["backend"] = json!(backend);
    v["login"] = match backend.as_str() {
        "api" | "claude_code" => json!(s
            .store
            .model_credential_info(&p.id, &backend, None)
            .await
            .ok()
            .flatten()),
        _ => Value::Null,
    };
    Ok(Json(v))
}

/// The prompt an agent type actually starts with in this project: what Kodehub ships, and the
/// same after every layer's changes (D-188). Read-only.
pub async fn agent_type_prompt(
    State(s): State<AppState>,
    Path(name): Path<String>,
) -> ApiResult<Value> {
    let doc = s.store.agent(&name).await?;
    Ok(Json(json!({
        "name": name,
        "builtin": kodehub_agents::roles::base_of(&doc),
        "full": kodehub_agents::roles::system_for(&s.store, &doc).await?,
    })))
}

/// One agent type at one scope (`app`, `user:…`, `org:…`, `project:…`): the prompt it is given
/// (`inherited`), this scope's own change of it (`own`), the result, what each layer did, and
/// the model, backend and login with the layer each comes from (D-188).
pub async fn agent_layer(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path((scope, name)): Path<(String, String)>,
) -> ApiResult<Value> {
    if !s.store.can_view_scope(&who, &scope).await? {
        return Err(ApiError::forbidden("you may not see this scope"));
    }
    let doc = match scope.strip_prefix("project:") {
        Some(p) => s.store.for_project(p).agent(&name).await?,
        None => {
            let b = kodehub_store::agents::BUILTIN
                .iter()
                .find(|b| b.name == name)
                .ok_or_else(|| ApiError::not_found(format!("built-in agent type {name}")))?;
            json!({"name": b.name, "builtin": true, "prompt_file": b.prompt,
                   "description": b.description})
        }
    };
    let base = kodehub_agents::roles::base_of(&doc);
    let said = s.store.agent_layers(&scope).await?;
    let runs_on = said.runs_on(&doc);
    let layers = said.prompt(&doc);
    let own = layers.last().filter(|(l, _)| *l == scope).cloned();
    let above = &layers[..layers.len() - usize::from(own.is_some())];
    let (inherited, _) = kodehub_store::agent_layers::compose_prompt(&base, above);
    let (full, said) = kodehub_store::agent_layers::compose_prompt(&base, &layers);
    Ok(Json(json!({
        "name": name, "scope": scope, "description": doc["description"],
        "inherited": inherited, "own": own.map(|(_, e)| e), "full": full, "layers": said,
        "runs_on": runs_on,
        "can_edit": s.store.can_manage_scope(&who, &scope).await?,
    })))
}

/// Change what one scope says about a built-in agent type: `prompt` (a change, or null to use
/// what it inherits), `model`, `backend`, `credential` (null: inherit).
pub async fn put_agent_layer(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path((scope, name)): Path<(String, String)>,
    Json(b): Json<Value>,
) -> ApiResult<Value> {
    s.store.set_agent_layer(&who, &scope, &name, &b).await?;
    agent_layer(State(s), Extension(who), Path((scope, name))).await
}

#[derive(Deserialize)]
pub struct NewItem {
    pub agent_type: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub priority: Option<i64>,
    #[serde(default)]
    pub task: Value,
    /// Ids of the tests, requirements or use cases that decide the work is done (H-6).
    #[serde(default)]
    pub acceptance_tests: Vec<String>,
}

/// Queue work by hand (humans and their external agents; containerized agents go through the
/// orchestrator).
pub async fn create(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<NewItem>,
) -> ApiResult<Value> {
    // every item names a target node and its acceptance tests; the check is deterministic
    // (H-6). Acceptance tests left out are taken from the target's own tests and requirements.
    let acceptance_tests = s
        .store
        .check_new_work(b.target.as_deref(), &b.acceptance_tests, who.is_human())
        .await?;
    let w = s
        .store
        .enqueue(&NewWorkItem {
            project: p.id.clone(),
            agent_type: b.agent_type,
            kind: b.kind,
            acceptance_tests,
            target: b.target.as_deref().map(|t| s.store.db.qid(t)).transpose()?,
            priority: b.priority.unwrap_or(kodehub_store::queue::PRIORITY_NORMAL),
            task: b.task,
            requested_by: Some(who.id()),
            ..Default::default()
        })
        .await?;
    s.events.emit(
        "work.queued",
        json!({"key": w["_key"], "agent_type": w["agent_type"]}),
    );
    Ok(Json(w))
}

pub async fn get(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    let mut w = s.store.work_item(&k).await?;
    if w["project"] != json!(p.id) {
        return Err(ApiError::not_found(format!("work item {k}")));
    }
    w["type"] = json!("work_item");
    Ok(Json(w))
}

pub async fn cancel(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    let _owned = get(State(s.clone()), Extension(p), Path(k.clone())).await?;
    Ok(Json(s.store.cancel_work_item(&k, &who.id()).await?))
}

// ---------------------------------------------------------------------- schedules

pub async fn schedules(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(json!(s.store.list_schedules(&p.id).await?)))
}

#[derive(Deserialize)]
pub struct NewSchedule {
    pub target: String,
    #[serde(default = "node")]
    pub level: String,
    pub interval_secs: i64,
}

fn node() -> String {
    "node".into()
}

pub async fn create_schedule(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Json(b): Json<NewSchedule>,
) -> ApiResult<Value> {
    Ok(Json(
        s.store
            .upsert_schedule(
                &p.id,
                &if b.target == "project" {
                    b.target.clone()
                } else {
                    s.store.db.qid(&b.target)?
                },
                &b.level,
                b.interval_secs,
                "manual",
            )
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct Enabled {
    pub enabled: bool,
}

pub async fn schedule_enabled(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Path(k): Path<String>,
    Json(b): Json<Enabled>,
) -> ApiResult<Value> {
    Ok(Json(
        s.store.set_schedule_enabled(&p.id, &k, b.enabled).await?,
    ))
}

/// Rebuild the default cadence from settings and node lifecycles now.
pub async fn replan(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(json!(s.store.ensure_default_schedules(&p.id).await?)))
}

#[derive(Deserialize)]
pub struct TestNow {
    /// A node id, or `project` for the whole project.
    pub target: String,
}

/// The *Test now* button (spec §3.3): an event trigger the scheduler fires at once.
pub async fn test_now(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<TestNow>,
) -> ApiResult<Value> {
    let target = if b.target == "project" {
        b.target.clone()
    } else {
        s.store.db.qid(&b.target)?
    };
    if target != "project" {
        s.store.get_node(&target).await?;
    }
    let t = s
        .store
        .trigger(&p.id, "test_now", &target, &who.id())
        .await?;
    s.events.emit(
        "test.requested",
        json!({"target": target, "trigger": t["_key"]}),
    );
    Ok(Json(t))
}

pub async fn intents(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(json!({
        "intents": s.store.list_intents(&p.id).await?,
        "negotiations": s.store.list_negotiations(&p.id).await?,
    })))
}

pub async fn spend(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(s.store.project_spend(&p.id).await?))
}

/// What the project used, by module (build spec A6, F-5).
pub async fn metering(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(s.store.metering(&p.id).await?))
}

// ---------------------------------------------------------------------- approvals & notifications

#[derive(Deserialize, Default)]
pub struct StateQ {
    pub state: Option<String>,
}

pub async fn approvals(State(s): State<AppState>, Query(q): Query<StateQ>) -> ApiResult<Value> {
    Ok(Json(json!(
        s.store.list_approvals(q.state.as_deref()).await?
    )))
}

#[derive(Deserialize)]
pub struct Decide {
    pub approve: bool,
    #[serde(default)]
    pub note: String,
}

/// Requirement changes and new contexts are a human's call (spec §4.5, §7.3).
pub async fn decide(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    Json(b): Json<Decide>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    let v = s
        .store
        .decide_approval(&k, b.approve, &who.id(), &b.note)
        .await?;
    s.events
        .emit("approval.decided", json!({"key": k, "approve": b.approve}));
    Ok(Json(v))
}

#[derive(Deserialize, Default)]
pub struct NotifQ {
    #[serde(default)]
    pub unread: bool,
}

pub async fn notifications(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Query(q): Query<NotifQ>,
) -> ApiResult<Value> {
    Ok(Json(json!(
        s.store.notifications(Some(&p.id), q.unread).await?
    )))
}

pub async fn read_notification(
    State(s): State<AppState>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    s.store.mark_notification_read(&k).await?;
    Ok(Json(json!({"read": k})))
}

/// After a human cleared an external blocker (e.g. added a credential), requeue blocked work.
pub async fn unblock(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    Ok(Json(
        json!({"requeued": s.store.unblock_work_items(&p.id).await?}),
    ))
}

// ---------------------------------------------------------------------- agent types

/// The project's agent types (built-in and custom) with their permissions, and the catalogue
/// of permissions an agent type can hold (D-062).
pub async fn agent_types(State(s): State<AppState>) -> ApiResult<Value> {
    let mut agents = s.store.list_agents().await?;
    // what each runs on and how its prompt is changed, from every layer (D-188)
    if let Some(p) = s.store.project_id() {
        let layers = s.store.agent_layers(&format!("project:{p}")).await?;
        for a in &mut agents {
            let base = kodehub_agents::roles::base_of(a);
            let (_, said) = kodehub_store::agent_layers::compose_prompt(&base, &layers.prompt(a));
            a["runs_on"] = layers.runs_on(a);
            a["prompt_layers"] = json!(said);
        }
    }
    let catalogue: Vec<Value> = kodehub_store::agents::PERMISSIONS
        .iter()
        .map(|(n, d)| json!({"name": n, "description": d}))
        .collect();
    Ok(Json(json!({"agents": agents, "permissions": catalogue})))
}

/// Create a custom agent type (e.g. a policy agent: `custom:policy`) or change one, built-in
/// or custom: start-up `prompt`, `permissions`, `description`, `model`.
/// `instructions` is accepted as the v0.1 name of a custom type's prompt.
pub async fn put_agent_type(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(name): Path<String>,
    Json(mut b): Json<Value>,
) -> ApiResult<Value> {
    let name = name.trim().to_string();
    let builtin = kodehub_store::agents::BUILTIN
        .iter()
        .any(|x| x.name == name);
    let name = if builtin || name.starts_with("custom:") {
        name
    } else {
        format!("custom:{}", kodehub_store::slug(&name))
    };
    if b.get("prompt").is_none() {
        if let Some(i) = b.get("instructions").cloned() {
            b["prompt"] = i;
        }
    }
    if !builtin
        && s.store.agent(&name).await.is_err()
        && b["prompt"].as_str().unwrap_or("").trim().is_empty()
    {
        return Err(ApiError::bad_request(
            "a custom agent needs a name and a prompt",
        ));
    }
    Ok(Json(s.store.put_agent(&name, &b, &who.id()).await?))
}

// ---------------------------------------------------------------------- git import

#[derive(Deserialize)]
pub struct GitImport {
    pub repo_url: String,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub summary: Value,
    /// The code units the CLI parsed out of the repository on the customer's machine.
    #[serde(default)]
    pub units: Option<Vec<Value>>,
    /// Every file of the repository as it is, and where each unit is in it (D-194).
    #[serde(default)]
    pub files: Vec<Value>,
    /// The C4 mapping, when the person who imports supplies it (`kodehub import --mapping`):
    /// contexts, containers, and components with the units of each. The hub then places
    /// the code at once and no import agent is asked.
    #[serde(default)]
    pub mapping: Option<Value>,
}

/// One-time import of a repository into this project (spec §13.1). The hub never clones
/// (build spec C-19): the CLI reads the repository where it runs (`kodehub import`) and sends
/// the parsed units here. They are staged and the import agent is asked for the C4 mapping.
/// Bringing in later changes of the same repository is the Git sync's pull, not a second
/// import.
pub async fn git_import(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<GitImport>,
) -> ApiResult<Value> {
    Ok(Json(bring_in(&s, &s.store, &p.id, &who, b).await?))
}

/// The import itself, into `project` through `store` (scoped to it).
pub(crate) async fn bring_in(
    s: &AppState,
    store: &kodehub_store::Store,
    project: &str,
    who: &Principal,
    b: GitImport,
) -> Result<Value, ApiError> {
    let url = kodehub_store::gitsync::redact_url(b.repo_url.trim());
    if url.is_empty() {
        return Err(ApiError::bad_request("repo_url is required"));
    }
    let Some(units) = b.units else {
        return Err(ApiError::bad_request(
            "the hub does not reach into Git: run `kodehub import <directory or repository>` \
             on your machine, which reads the repository there and sends its code units",
        ));
    };
    if units.is_empty() {
        return Err(ApiError::bad_request("the repository has no code units"));
    }
    let earlier = s
        .store
        .list_work_items(Some(project), None, 2000)
        .await?
        .into_iter()
        .any(|w| {
            w["agent_type"] == "import"
                && w["task"]["repo_url"] == json!(url)
                && w["state"] != "failed"
                && w["state"] != "cancelled"
        });
    if earlier {
        return Err(ApiError::conflict(
            "this repository was already imported; later changes come in through `kodehub sync pull`",
        ));
    }
    let brief: Vec<Value> = units
        .iter()
        .map(|u| json!({"id": u["id"], "kind": u["kind"], "language": u["language"], "file": u["file"],
                        "package": u["package"], "module": u["module"], "decomposed": u["decomposed"]}))
        .collect();
    // the units are staged before the item exists, so the import agent never finds none
    let import = kodehub_store::new_key("imp");
    let meta = json!({"repo_url": url, "commit": b.commit});
    let staged = store.stage_import(&import, &meta, &units).await?;
    store.stage_source(&import, &b.files).await?;
    // a mapping from the importer is applied by the hub in this request, under the caller's
    // name: only a person may do the import agent's work this way
    let own_mapping = match &b.mapping {
        Some(m) if m.is_object() => {
            if !who.is_human() {
                return Err(ApiError::forbidden(
                    "a mapping sent with the import is applied under a person's name: sign in as one, or leave the mapping to the import agent",
                ));
            }
            true
        }
        Some(_) => {
            return Err(ApiError::bad_request(
                "mapping is an object: {contexts, containers, components}",
            ))
        }
        None => false,
    };
    let me = who.id();
    let w = store
        .enqueue(&NewWorkItem {
            project: project.to_string(),
            agent_type: "import".into(),
            kind: "map_import".into(),
            target: Some(kodehub_store::c4::project_node_of(project)),
            priority: kodehub_store::queue::PRIORITY_NORMAL,
            task: json!({"import": import, "repo_url": url, "commit": b.commit,
                         "summary": b.summary, "units": brief,
                         "note": if own_mapping { "mapped by the person who imported" }
                                 else { "answer with one import_mapping action naming this import" }}),
            requested_by: Some(me.clone()),
            claimed_by: own_mapping.then(|| me.clone()),
            ..Default::default()
        })
        .await?;
    let key = w["_key"].as_str().unwrap_or_default().to_string();
    if let (true, Some(mut mapping)) = (own_mapping, b.mapping) {
        mapping["import"] = json!(import);
        let applied = match store.apply_import_mapping(&mapping, &key, &me).await {
            Ok(a) => a,
            Err(e) => {
                // nothing of a refused mapping stays in the queue as work for an agent
                let _ = store.cancel_work_item(&key, &me).await;
                return Err(e.into());
            }
        };
        store
            .complete_work_item(
                &key,
                &me,
                json!(format!(
                    "Imported {url}: {} code and test node(s) and {} whole file(s), placed with the importer's own mapping.",
                    applied["imported"], applied["opaque"]
                )),
                applied.clone(),
            )
            .await?;
        s.events.emit(
            "node.changed",
            json!({"change": "imported", "work_item": key}),
        );
        return Ok(json!({"work_item": key, "import": import, "staged": staged,
                              "state": "done", "applied": applied}));
    }
    Ok(
        json!({"work_item": w["_key"], "import": import, "staged": staged,
                   "state": w["state"]}),
    )
}

/// The server-side Git mirror is gone (build spec C-19): the CLI syncs.
pub async fn git_export() -> ApiError {
    ApiError::gone(
        "the hub does not push to Git: run `kodehub sync push` (or `kodehub sync run`) on your \
         machine. See GET /api/sync/plan for what is ready to sync",
    )
}

// ---------------------------------------------------------------------- database backups

/// Back up this project's graph into storage (hybrid mode ships it off-site).
pub async fn backup(
    State(s): State<AppState>,
    Extension(p): Extension<ProjectCtx>,
) -> ApiResult<Value> {
    let dump = s.store.export_project(&p.id).await?;
    let storage = kodehub_storage::StorageClient::from_env_or_local(&s.runner.home);
    let key = format!("projects/{}/backups/db-{}.json", p.id, chrono_like_now());
    let bytes = serde_json::to_vec(&dump).map_err(|e| ApiError::internal(e.to_string()))?;
    storage
        .put(kodehub_storage::BUCKET, &key, bytes.clone())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({
        "key": key, "bytes": bytes.len(),
        // where whole-hub backups go, and the last one (H-30)
        "destination": kodehub_store::hubdump::public_destination(&s.store.backup_destination().await?),
        "last_hub_backup": s.store.last_hub_backup().await?,
    })))
}

/// Where whole-hub backups go (nothing secret) and the last one made (H-30).
pub async fn backup_status(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!({
        "destination": kodehub_store::hubdump::public_destination(&s.store.backup_destination().await?),
        "last_hub_backup": s.store.last_hub_backup().await?,
    })))
}

fn chrono_like_now() -> String {
    kodehub_core::model::now_iso().replace([':', '.'], "-")
}

#[derive(Deserialize)]
pub struct Restore {
    pub key: String,
    pub name: String,
}

/// Restore one project alone from a backup, as a new project owned by the caller.
pub async fn restore(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Restore>,
) -> ApiResult<Value> {
    if !who.is_human() {
        return Err(ApiError::bad_request(
            "restores are started by a signed-in human",
        ));
    }
    let source = b.key.split('/').nth(1).unwrap_or_default().to_string();
    if s.store.project_permission(&who, &source).await? != Some(kodehub_store::Permission::Admin) {
        return Err(ApiError::bad_request(
            "restore needs admin access to the backed-up project",
        ));
    }
    let storage = kodehub_storage::StorageClient::from_env_or_local(&s.runner.home);
    let data = storage
        .get(kodehub_storage::BUCKET, &b.key)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found(format!("backup {}", b.key)))?;
    let dump: Value =
        serde_json::from_slice(&data).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let out = s
        .store
        .restore_project(
            &dump,
            &b.name,
            &kodehub_store::Owner::User(who.user.clone()),
        )
        .await?;
    Ok(Json(out))
}

// ---------------------------------------------------------------------- speech transcription

/// Speech to text for the philosophy document and requirements (spec §14.1): the audio goes to
/// storage, a transcription container runs a local Whisper model, the text comes back. No
/// browser speech service is used, so Chrome and Tauri's WebKit behave the same.
///
/// Not project-scoped: the philosophy is spoken in the new-project form, before the project
/// exists, so the audio and job files are kept under the speaking user.
pub async fn transcribe(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> ApiResult<Value> {
    if body.is_empty() {
        return Err(ApiError::bad_request("no audio"));
    }
    if body.len() > 25 * 1024 * 1024 {
        return Err(ApiError::bad_request("audio over 25 MB"));
    }
    let ct = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("audio/webm");
    let ext = match ct.split(';').next().unwrap_or("") {
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/ogg" => "ogg",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a",
        "audio/mpeg" => "mp3",
        _ => "webm",
    };
    let storage = kodehub_storage::StorageClient::from_env_or_local(&s.runner.home);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let user: String = who
        .user
        .rsplit('/')
        .next()
        .unwrap_or("unknown")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let base = format!("users/{user}/transcribe/{id}");
    let audio_key = format!("{base}/audio.{ext}");
    let in_key = format!("{base}/input.json");
    let out_key = format!("{base}/output.json");
    let err = |e: anyhow::Error| ApiError::internal(e.to_string());
    storage
        .put(kodehub_storage::BUCKET, &audio_key, body)
        .await
        .map_err(err)?;
    storage
        .put(
            kodehub_storage::BUCKET,
            &in_key,
            serde_json::to_vec(&json!({"audio_key": audio_key, "ext": ext})).unwrap_or_default(),
        )
        .await
        .map_err(err)?;
    let outcome = kodehub_runner::jobs::JobRuntime::from_env()
        .run(&kodehub_runner::jobs::JobSpec {
            kind: "transcribe".into(),
            container_type: None,
            input_key: in_key,
            output_key: out_key.clone(),
            timeout: std::time::Duration::from_secs(300),
            env: vec![],
            secret_env: vec![],
            name: format!("transcribe-{}", &id[..8]),
            resources: None,
        })
        .await?;
    let out: Value = match storage
        .get(kodehub_storage::BUCKET, &out_key)
        .await
        .map_err(err)?
    {
        Some(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        None => {
            return Err(ApiError::internal(format!(
                "transcription wrote no output: {}",
                outcome.logs
            )))
        }
    };
    if out["ok"] != true {
        return Err(ApiError::internal(
            out["error"]
                .as_str()
                .unwrap_or("transcription failed")
                .to_string(),
        ));
    }
    Ok(Json(json!({"text": out["text"]})))
}
