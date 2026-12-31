//! Releases, environments and deployments (D-059, D-060, D-076; doc 06). A release is the
//! project-level snapshot; deploying it into an environment goes through the environment
//! agent's gates.

use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use kodehub_agents::environments::EnvironmentAgent;
use kodehub_store::Principal;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::AppState;

fn agent_err(e: kodehub_agents::AgentError) -> ApiError {
    match e {
        kodehub_agents::AgentError::Store(s) => s.into(),
        kodehub_agents::AgentError::Runner(r) => r.into(),
        other => ApiError::bad_request(other.to_string()),
    }
}

/// Run the environment agent to its end even when the caller hangs up: a deployment that is
/// left halfway would stay `running` for good.
async fn to_the_end<F>(f: F) -> Result<Value, ApiError>
where
    F: std::future::Future<Output = kodehub_agents::Result<Value>> + Send + 'static,
{
    kodehub_store::spawn_scoped(f)
        .await
        .map_err(|e| ApiError::bad_request(format!("the deployment stopped: {e}")))?
        .map_err(agent_err)
}

fn agent(s: &AppState) -> EnvironmentAgent<'_> {
    EnvironmentAgent {
        store: &s.store,
        runner: &s.runner,
    }
}

// ---------------------------------------------------------------------- releases

/// A client never writes the properties Kodehub computes (`label`, `root_hash`, …; N-3).
fn refuse_sys_fields(body: &Value) -> Result<(), ApiError> {
    if let Some(k) = body.as_object().and_then(|o| {
        o.keys()
            .find(|k| kodehub_store::releases::RELEASE_SYS_FIELDS.contains(&k.as_str()))
    }) {
        return Err(ApiError::bad_request(format!(
            "`{k}` of a release is set by Kodehub and cannot be written"
        )));
    }
    Ok(())
}

/// The properties of a release a caller may write (build spec B4.6, H-17).
const RELEASE_FIELDS: &[&str] = &[
    "addresses",
    "promotion",
    "name",
    "major",
    "minor",
    "patch",
    "prerelease",
    "build_metadata",
    "version",
];

/// A body with a property a release does not have is refused, not silently ignored (N-2).
fn refuse_unknown_fields(body: &Value, also: &[&str]) -> Result<(), ApiError> {
    let Some(o) = body.as_object() else {
        return Err(ApiError::bad_request("a release is given as an object"));
    };
    if let Some(k) = o
        .keys()
        .find(|k| !RELEASE_FIELDS.contains(&k.as_str()) && !also.contains(&k.as_str()))
    {
        return Err(ApiError::bad_request(format!(
            "`{k}` is not a property of a release. A release takes: {}{}",
            RELEASE_FIELDS.join(", "),
            also.iter().map(|a| format!(", {a}")).collect::<String>(),
        )));
    }
    Ok(())
}

/// `version` is the whole label as text: `1.2.3`, `1.2.3-beta.1+win`, or the short form
/// `1.2.3a` (read as the pre-release `a`, D-077). It is taken apart into the stored label
/// properties here and is not stored itself. Returns whether the body named one.
fn label_from_version(body: &mut Value) -> Result<bool, ApiError> {
    let Some(o) = body.as_object_mut() else {
        return Ok(false);
    };
    let Some(v) = o.remove("version") else {
        return Ok(false);
    };
    let Some(text) = v.as_str() else {
        return Err(ApiError::bad_request(
            "`version` of a release is text such as 1.2.3 or 1.2.3-beta.1",
        ));
    };
    if let Some(k) = ["major", "minor", "patch", "prerelease", "build_metadata"]
        .iter()
        .find(|k| o.contains_key(**k))
    {
        return Err(ApiError::bad_request(format!(
            "give either `version` or the separate label properties, not both (`{k}`)"
        )));
    }
    let l = kodehub_core::semver::ReleaseLabel::parse(text).map_err(ApiError::bad_request)?;
    o.insert("major".into(), json!(l.major));
    o.insert("minor".into(), json!(l.minor));
    o.insert("patch".into(), json!(l.patch));
    if let Some(p) = l.prerelease {
        o.insert("prerelease".into(), json!(p));
    }
    if let Some(b) = l.build_metadata {
        o.insert("build_metadata".into(), json!(b));
    }
    Ok(true)
}

/// Every release, newest first by semantic-versioning order, with where it runs.
pub async fn list_releases(State(s): State<AppState>) -> ApiResult<Vec<Value>> {
    Ok(Json(s.store.releases_overview().await?))
}

/// One release (by key, id or label) with its label, state, root hash, where it runs and
/// whether its tests, use cases and build targets have all passed.
pub async fn get_release(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    let id = s.store.resolve_release(&k).await?;
    Ok(Json(s.store.get_release(&id).await?))
}

#[derive(Deserialize, Default)]
pub struct NewReleaseBody {
    #[serde(flatten)]
    pub release: kodehub_store::releases::NewRelease,
    /// Make it the project's current release (default true).
    #[serde(default)]
    pub make_current: Option<bool>,
}

/// Open the next release on the stream: the open release before it is frozen and its
/// unfinished work moves into the new one (B3, D-142). `based_on` a frozen release opens a
/// hotfix of it instead. Label numbers left out are filled from the previous release and saved.
pub async fn create_release(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    body: Option<Json<Value>>,
) -> ApiResult<Value> {
    let mut raw = body.map(|b| b.0).unwrap_or_else(|| json!({}));
    refuse_sys_fields(&raw)?;
    refuse_unknown_fields(&raw, &["based_on", "make_current"])?;
    label_from_version(&mut raw)?;
    // what it addresses and when it is promoted are written once the release exists (15.2)
    let mut plan = json!({});
    for k in ["addresses", "promotion"] {
        if let Some(v) = raw.as_object_mut().and_then(|o| o.remove(k)) {
            plan[k] = v;
        }
    }
    let mut b: NewReleaseBody =
        serde_json::from_value(raw).map_err(|e| ApiError::bad_request(e.to_string()))?;
    // the project's first release exists before the next one is opened
    s.store.current_release().await?;
    b.release.based_on = match &b.release.based_on {
        Some(x) => Some(s.store.resolve_release(x).await?),
        // the next release on the stream follows its head (B3, D-142)
        None => s.store.stream_head().await?,
    };
    let hotfix = match &b.release.based_on {
        Some(x) => s.store.get_node(x).await?["state"] == "frozen",
        None => false,
    };
    if !hotfix && b.make_current == Some(false) {
        return Err(ApiError::bad_request(
            "the next release on the stream is always the current one: opening it freezes \
             the release before it (one stream, no branches); `make_current` only applies \
             to a hotfix of a frozen release",
        ));
    }
    let v = s.store.create_release_with(&b.release, &who.id()).await?;
    if plan.as_object().is_some_and(|o| !o.is_empty()) {
        s.store
            .update_release(v["_id"].as_str().unwrap_or_default(), &plan, &who.id())
            .await?;
    }
    if hotfix && b.make_current.unwrap_or(true) {
        s.store
            .set_current_release(v["_id"].as_str().unwrap_or_default())
            .await?;
    }
    s.events.emit("release.changed", json!({"id": v["_id"]}));
    // a new release starts with a check that its tests are all still valid (review 17.2)
    if let Some(p) = s.store.db.project() {
        let why = format!("release {} opened", v["label"].as_str().unwrap_or("?"));
        if let Ok(Some(w)) = s.store.queue_test_review(&p, &why, &who.id()).await {
            s.events.emit(
                "work.queued",
                json!({"key": w["_key"], "agent_type": w["agent_type"]}),
            );
        }
    }
    Ok(Json(
        s.store
            .get_release(v["_id"].as_str().unwrap_or_default())
            .await?,
    ))
}

/// Rename or relabel an open release. `label` and `root_hash` are computed, never written.
pub async fn patch_release(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    Json(patch): Json<Value>,
) -> ApiResult<Value> {
    let mut patch = patch;
    refuse_sys_fields(&patch)?;
    refuse_unknown_fields(&patch, &[])?;
    if label_from_version(&mut patch)? {
        // a whole label replaces the old one: a suffix the new label leaves out is removed
        for k in ["prerelease", "build_metadata"] {
            if patch.get(k).is_none() {
                patch[k] = Value::Null;
            }
        }
    }
    let id = s.store.resolve_release(&k).await?;
    s.store.update_release(&id, &patch, &who.id()).await?;
    s.events
        .emit("release.changed", json!({"id": id, "change": "relabelled"}));
    Ok(Json(s.store.get_release(&id).await?))
}

/// Approve a release candidate as released (UI review 15.2, D-176): its promotion rule is met,
/// and the person is its approver (or a project admin when it names none). It is frozen.
pub async fn approve_release(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    let id = s.store.resolve_release(&k).await?;
    s.store.approve_release(&id, &who.id()).await?;
    s.events
        .emit("release.changed", json!({"id": id, "change": "approved"}));
    Ok(Json(s.store.get_release(&id).await?))
}

/// Recompute a release's root hash from its tree and compare it with the stored one.
pub async fn verify_release(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    let id = s.store.resolve_release(&k).await?;
    Ok(Json(s.store.verify_release(&id).await?))
}

#[derive(Deserialize, Default)]
pub struct FreezeBody {
    #[serde(default)]
    pub reason: Option<String>,
}

/// Freeze a release (a milestone): it never changes again.
pub async fn freeze_release(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    body: Option<Json<FreezeBody>>,
) -> ApiResult<Value> {
    let reason = body
        .and_then(|b| b.0.reason)
        .unwrap_or_else(|| "frozen by hand".into());
    let id = s.store.resolve_release(&k).await?;
    s.store.freeze_release(&id, &who.id(), &reason).await?;
    s.events
        .emit("release.changed", json!({"id": id, "change": "frozen"}));
    Ok(Json(s.store.get_release(&id).await?))
}

/// Make an open release the default for new work.
pub async fn make_current(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    let id = s.store.resolve_release(&k).await?;
    s.store.set_current_release(&id).await?;
    s.events
        .emit("release.changed", json!({"id": id, "change": "current"}));
    Ok(Json(s.store.get_release(&id).await?))
}

#[derive(Deserialize, Default)]
pub struct HotfixBody {
    #[serde(default)]
    pub name: Option<String>,
}

/// A hotfix of a frozen release: a new open release `based_on` it, starting from its tree.
pub async fn hotfix(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    body: Option<Json<HotfixBody>>,
) -> ApiResult<Value> {
    let b = body.map(|b| b.0).unwrap_or_default();
    let id = s.store.resolve_release(&k).await?;
    let v = s
        .store
        .create_hotfix(&id, b.name.as_deref(), &who.id())
        .await?;
    s.events.emit(
        "release.changed",
        json!({"id": v["_id"], "hotfix_of": v["hotfix_of"]}),
    );
    Ok(Json(
        s.store
            .get_release(v["_id"].as_str().unwrap_or_default())
            .await?,
    ))
}

pub async fn diff(
    State(s): State<AppState>,
    Path((a, b)): Path<(String, String)>,
) -> ApiResult<Value> {
    let (a, b) = (
        s.store.resolve_release(&a).await?,
        s.store.resolve_release(&b).await?,
    );
    Ok(Json(s.store.diff_releases(&a, &b).await?))
}

pub async fn trace(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    let id = s.store.resolve_release(&k).await?;
    Ok(Json(s.store.release_trace(&id).await?))
}

// ---------------------------------------------------------------------- build targets

#[derive(Deserialize)]
pub struct NodeQuery {
    pub node: String,
}

/// The build targets of a container or component, with where the value comes from.
pub async fn get_build_targets(
    State(s): State<AppState>,
    Query(q): Query<NodeQuery>,
) -> ApiResult<Value> {
    Ok(Json(s.store.effective_build_targets(&q.node).await?))
}

#[derive(Deserialize)]
pub struct BuildTargetsBody {
    pub node: String,
    /// A list of platforms (`linux`, `macos`, `windows`), or null to inherit again.
    #[serde(default)]
    pub build_targets: Option<Value>,
}

/// Declare the platforms a compiled container or component is built for (H-28).
pub async fn put_build_targets(
    State(s): State<AppState>,
    Json(b): Json<BuildTargetsBody>,
) -> ApiResult<Value> {
    let v = s
        .store
        .set_build_targets(&b.node, b.build_targets.as_ref().filter(|v| !v.is_null()))
        .await?;
    s.events
        .emit("node.changed", json!({"id": b.node, "change": "updated"}));
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct BisectBody {
    pub good: String,
    pub bad: String,
    #[serde(default)]
    pub test: Option<String>,
}

pub async fn bisect(State(s): State<AppState>, Json(b): Json<BisectBody>) -> ApiResult<Value> {
    Ok(Json(
        agent(&s)
            .bisect(&b.good, &b.bad, b.test.as_deref())
            .await
            .map_err(agent_err)?,
    ))
}

// ---------------------------------------------------------------------- environments

pub async fn environments(State(s): State<AppState>) -> ApiResult<Vec<Value>> {
    Ok(Json(s.store.environments().await?))
}

// ---------------------------------------------------------------------- deployments

#[derive(Deserialize)]
pub struct DeploymentsQuery {
    #[serde(default)]
    pub environment: Option<String>,
}

pub async fn list_deployments(
    State(s): State<AppState>,
    Query(q): Query<DeploymentsQuery>,
) -> ApiResult<Vec<Value>> {
    Ok(Json(
        s.store.list_deployments(q.environment.as_deref()).await?,
    ))
}

pub async fn get_deployment(State(s): State<AppState>, Path(k): Path<String>) -> ApiResult<Value> {
    Ok(Json(s.store.get_deployment(&k).await?))
}

#[derive(Deserialize)]
pub struct DeployBody {
    pub release: String,
    pub environment: String,
    /// `promote` (default; ordered: one environment up at a time) or `hotfix` (straight into
    /// the environment it fixes).
    #[serde(default)]
    pub reason: Option<String>,
}

/// Deploy a release into an environment (gated). Production waits for a human.
pub async fn deploy(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<DeployBody>,
) -> ApiResult<Value> {
    let reason = b.reason.unwrap_or_else(|| "promote".into());
    let ordered = reason == "promote";
    let release = s.store.resolve_release(&b.release).await?;
    let (st, env, by) = (s.clone(), b.environment.clone(), who.id());
    let v = to_the_end(async move {
        agent(&st)
            .deploy(&release, &env, &by, &reason, ordered)
            .await
    })
    .await?;
    s.events.emit(
        "env.deployed",
        json!({"environment": b.environment, "release": b.release,
               "deployed": v["deployed"]}),
    );
    Ok(Json(v))
}

/// A human approves a production deployment; it then runs.
pub async fn approve(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    if !crate::from_ui(&s, &headers) {
        return Err(ApiError {
            status: axum::http::StatusCode::FORBIDDEN,
            kind: "human_only",
            message: "production deployments are approved by a human in the app".into(),
        });
    }
    let (st, key, by) = (s.clone(), k.clone(), who.id());
    let v = to_the_end(async move { agent(&st).approve_and_run(&key, &by).await }).await?;
    s.events.emit(
        "env.deployed",
        json!({"deployment": k, "deployed": v["deployed"]}),
    );
    Ok(Json(v))
}

/// Retry a failed deployment (a cloud hiccup): a new attempt, logged like the first.
pub async fn retry(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    let (st, key, by) = (s.clone(), k.clone(), who.id());
    let v = to_the_end(async move { agent(&st).run(&key, &by).await }).await?;
    s.events.emit(
        "env.deployed",
        json!({"deployment": k, "deployed": v["deployed"]}),
    );
    Ok(Json(v))
}

/// Running a deployment's scripts is for a person, or an agent user a person made a worker.
async fn runs_scripts(s: &AppState, who: &Principal) -> Result<(), ApiError> {
    if (who.is_human() && who.session.is_none()) || s.store.worker_identity(who).await?.is_some() {
        return Ok(());
    }
    Err(ApiError::forbidden(
        "a deployment's scripts are run by a person, or by an agent user marked as a worker",
    ))
}

/// A machine of the customer's takes a deployment that waits for one (D-190): the answer is
/// the scripts to run there. It takes nothing else, and no stored credential.
pub async fn take(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    runs_scripts(&s, &who).await?;
    let v = agent(&s).take(&k, &who.id()).await.map_err(agent_err)?;
    s.events.emit("env.deployed", json!({"deployment": k}));
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct ReportBody {
    /// How a deployment this caller took ended. Left out: only values are added.
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub steps: Vec<Value>,
    /// Values measured elsewhere, such as a share of traffic. Kept with the deployment;
    /// Kodehub does not act on them.
    #[serde(default)]
    pub values: serde_json::Map<String, Value>,
}

/// Report on a deployment: how the scripts on the customer's machine ended, or values someone
/// measured.
pub async fn report(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
    Json(b): Json<ReportBody>,
) -> ApiResult<Value> {
    let size = serde_json::to_string(&(&b.steps, &b.values)).map_or(0, |t| t.len());
    if size > 256 * 1024 {
        return Err(ApiError::bad_request("a report is at most 256 KB"));
    }
    if !b.values.is_empty() {
        s.store
            .deploy_log(
                &k,
                "reported",
                "ok",
                json!({"by": who.id(), "values": b.values}),
            )
            .await?;
    }
    let v = match b.ok {
        Some(ok) => {
            runs_scripts(&s, &who).await?;
            let (st, key, by) = (s.clone(), k.clone(), who.id());
            let detail = json!({"by": by, "steps": b.steps});
            to_the_end(async move { agent(&st).report(&key, ok, detail, &by).await }).await?
        }
        None if b.values.is_empty() => {
            return Err(ApiError::bad_request(
                "a report says how the deployment ended (`ok`), or gives `values`",
            ))
        }
        None => json!({"deployment": s.store.get_deployment(&k).await?}),
    };
    s.events.emit("env.deployed", json!({"deployment": k}));
    Ok(Json(v))
}

/// A person gives up on a deployment that has not ended. What a script already did stays done.
pub async fn cancel(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    Extension(who): Extension<Principal>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    let (st, key, by) = (s.clone(), k.clone(), who.id());
    let v = to_the_end(async move { agent(&st).cancel(&key, &by).await }).await?;
    s.events.emit("env.deployed", json!({"deployment": k}));
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct ScriptBody {
    /// `before`, `deploy` or `after`.
    pub step: String,
    pub script: String,
}

/// An agent writes a deploy script (D-190). It runs only once a person who may change the
/// environments has read it and put it to use, on the Configuration graph.
pub async fn propose_script(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(env): Path<String>,
    Json(b): Json<ScriptBody>,
) -> ApiResult<Value> {
    s.store
        .propose_script(&env, &b.step, Some(&b.script), &who.id())
        .await?;
    s.events.emit(
        "env.deployed",
        json!({"environment": env, "proposed": b.step}),
    );
    Ok(Json(json!({"proposed": b.step, "environment": env,
               "next": "a person reads it on the Configuration graph and uses or discards it"})))
}

/// A person is done with a proposed script (it was put to use, or it is discarded).
pub async fn discard_script(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    Extension(who): Extension<Principal>,
    Path((env, step)): Path<(String, String)>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    s.store.propose_script(&env, &step, None, &who.id()).await?;
    Ok(Json(json!({"ok": true})))
}

/// Roll an environment back to the release it ran before (gated).
pub async fn rollback(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    Extension(who): Extension<Principal>,
    Path(env): Path<String>,
) -> ApiResult<Value> {
    crate::require_ui(&s, &headers)?;
    let (st, e, by) = (s.clone(), env.clone(), who.id());
    let v = to_the_end(async move { agent(&st).rollback(&e, &by).await }).await?;
    s.events.emit(
        "env.deployed",
        json!({"environment": env, "rollback": true, "release": v["rolled_back_to"]}),
    );
    Ok(Json(v))
}

// ---------------------------------------------------------------------- delivery (F-6, F-7)

/// Download a release: the release record, the project as files, and its built artifacts,
/// as one tar archive. Everything is handed back to the customer by default.
pub async fn download_release(
    State(s): State<AppState>,
    Path(k): Path<String>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let a = s.store.release_archive(&k).await?;
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "application/x-tar".to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", a.file_name),
            ),
        ],
        a.bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct SourceQ {
    /// Say what it would hold instead: how many files, which differ from what was imported.
    #[serde(default)]
    pub check: bool,
}

/// The repository of an imported project at a release, as a tar archive: the files that were
/// imported, with every change since written into its place (D-194).
pub async fn release_source(
    State(s): State<AppState>,
    Path(k): Path<String>,
    axum::extract::Query(q): axum::extract::Query<SourceQ>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let release = (k != "current").then_some(k.as_str());
    let t = s.store.source_tree(release).await?.ok_or_else(|| {
        ApiError::not_found("this project was not brought in from a repository with its files")
    })?;
    if q.check {
        let bytes: usize = t.files.iter().map(|f| f.bytes.len()).sum();
        return Ok(Json(
            json!({"files": t.files.len(), "bytes": bytes, "changed": t.changed,
                              "problems": t.problems}),
        )
        .into_response());
    }
    if !t.problems.is_empty() {
        return Err(ApiError::conflict(format!(
            "some changes cannot be written into the repository's files: {}",
            t.problems.join("; ")
        )));
    }
    let kind = (axum::http::header::CONTENT_TYPE, "application/x-tar");
    Ok(([kind], t.tar()?).into_response())
}

/// What the download of a release holds (the archive's manifest), without the bytes.
pub async fn release_contents(
    State(s): State<AppState>,
    Path(k): Path<String>,
) -> ApiResult<Value> {
    let a = s.store.release_archive(&k).await?;
    Ok(Json(
        json!({"file_name": a.file_name, "bytes": a.bytes.len(), "manifest": a.manifest}),
    ))
}

#[derive(Deserialize)]
pub struct DeployerBody {
    pub kind: String,
    #[serde(default)]
    pub address: Option<String>,
}

/// Point a deployer at this cluster's namespace or at a target the customer names (F-7).
/// A person who administers the project decides where its releases go.
pub async fn put_deployer(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<crate::auth::ProjectCtx>,
    Path(k): Path<String>,
    Json(b): Json<DeployerBody>,
) -> ApiResult<Value> {
    if !who.is_human() || p.permission < kodehub_store::Permission::Admin {
        return Err(ApiError::forbidden(
            "where a project's releases are deployed is set by a person who administers the project",
        ));
    }
    Ok(Json(
        s.store
            .set_deployer(&k, &b.kind, b.address.as_deref())
            .await?,
    ))
}
