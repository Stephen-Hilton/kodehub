//! The routes a worker calls (build spec A1/A2: O-4, O-6, O-7, O-8).
//!
//! A worker takes build and test work from the hub here, runs it in ephemeral containers on
//! its own side, and hands artifacts (by closure hash) and results back here. It never holds
//! a database or object-store credential: these routes are its only way in. `auth::check`
//! lets only a worker identity reach them.
//!
//! - `POST /api/worker/claim`: the next test run, with everything needed to build and run it.
//! - `GET|PUT /api/worker/artifacts/{closure_hash}`: a bundle's artifact, down or up.
//! - `POST /api/worker/heartbeat`, `/complete`, `/fail`: the life of the claim.
//! - `POST /api/test-results`: results reported from outside (a customer's CI, a Mac); with
//!   `work_item`, for a change that was handed in and is not accepted yet.
//!
//! What a result is recorded against (test version, closure hash) is the hub's own plan,
//! saved on the work item when it was claimed: a worker cannot report on other code.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use kodehub_core::model::{now_iso, Language};
use kodehub_storage::BUCKET;
use kodehub_store::{Principal, Store};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::ProjectCtx;
use crate::error::{ApiError, ApiResult};
use crate::orchestrator::{
    BundlePlan, BundleReport, BundleTally, Orchestrator, Reporter, TestPlan,
};
use crate::AppState;

const LEASE_SECS: i64 = 1800;

fn owner_of(who: &Principal) -> String {
    format!("worker:{}", who.id())
}

async fn reporter(store: &Store, who: &Principal, external: bool) -> Result<Reporter, ApiError> {
    let (id, name) = store
        .worker_identity(who)
        .await?
        .ok_or_else(|| ApiError::forbidden("only a worker may call this"))?;
    Ok(Reporter {
        id,
        name,
        run_by: if external { "external" } else { "worker" }.into(),
        external,
    })
}

/// The claimed work item of this worker, with the plan it was handed.
async fn claimed(
    s: &AppState,
    who: &Principal,
    work_item: &str,
) -> Result<(Value, Vec<BundlePlan>), ApiError> {
    let key = kodehub_store::key_of(work_item);
    let w = s.store.work_item(key).await?;
    if w["state"] != "claimed" || w["owner"] != json!(owner_of(who)) {
        return Err(ApiError::conflict(format!(
            "work item {key} is not claimed by this worker (its lease may have run out)"
        )));
    }
    let bundles: Vec<BundlePlan> = serde_json::from_value(w["worker_plan"]["bundles"].clone())
        .map_err(|_| ApiError::conflict(format!("work item {key} has no worker plan")))?;
    Ok((w, bundles))
}

#[derive(Deserialize, Default)]
pub struct Claim {
    /// The operating system this worker builds and runs on (default: its own report of
    /// `linux`, `macos` or `windows`; empty = the hub's platform).
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub lease_secs: Option<i64>,
}

/// Take the next test run. `{work: null}` when there is none.
pub async fn claim(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    body: Option<Json<Claim>>,
) -> Result<Response, ApiError> {
    // the one record of when work was last looked for; losing it must not stop the work
    if let Err(e) = s.store.worker_checked(&who).await {
        tracing::warn!("the time of the worker's check was not written: {e}");
    }
    let b = body.map(|b| b.0).unwrap_or_default();
    let platform = if b.platform.trim().is_empty() {
        crate::orchestrator::hub_platform()
    } else {
        kodehub_store::releases::platform_name(&b.platform)?
    };
    let lease = b.lease_secs.unwrap_or(LEASE_SECS).clamp(60, 7200);
    let owner = owner_of(&who);
    // A run whose plan cannot be made (its project is gone, say) is failed and the next one
    // is taken: one bad item never stops a worker.
    let mut failed = false;
    for _ in 0..20 {
        let Some(w) = s.store.claim_for_worker(&who, &owner, lease).await? else {
            break;
        };
        let key = w["_key"].as_str().unwrap_or_default().to_string();
        let project = w["project"].as_str().unwrap_or_default().to_string();
        let target = w["target"].as_str().unwrap_or("project").to_string();
        let orch = Orchestrator::for_api(&s);
        let plan = kodehub_store::with_project(
            project.clone(),
            orch.plan_test_run(&project, &target, &platform, Some(&w)),
        )
        .await;
        let plan = match plan {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!("test run {key} cannot be planned: {e:#}");
                failed = true;
                let _ = s
                    .store
                    .fail_work_item(&key, &owner, &format!("{e:#}"), json!({}))
                    .await;
                continue;
            }
        };
        s.store
            .patch_work_item(
                &key,
                json!({"worker_plan": {"worker": who.id(), "platform": platform, "target": target,
                                       "tests": plan.tests, "skipped": plan.skipped,
                                       "bundles": plan.bundles, "at": now_iso()}}),
            )
            .await?;
        return Ok(Json(json!({"work": {
            "work_item": key, "project": project, "target": target, "platform": platform,
            "lease_secs": lease, "tests": plan.tests, "bundles": plan.bundles, "graph": plan.graph,
        }}))
        .into_response());
    }
    let mut none = Json(json!({"work": null})).into_response();
    if !failed {
        none.extensions_mut().insert(crate::auth::NothingHappened);
    }
    Ok(none)
}

#[derive(Deserialize)]
pub struct ArtifactQ {
    pub work_item: String,
    pub language: Language,
}

fn planned<'a>(
    bundles: &'a [BundlePlan],
    hash: &str,
    language: Language,
) -> Result<&'a BundlePlan, ApiError> {
    bundles
        .iter()
        .find(|b| b.bundle == hash && b.language == language)
        .ok_or_else(|| ApiError::not_found(format!("artifact {hash} is not part of this work")))
}

/// Download a bundle's artifact (built once, tested many times).
pub async fn get_artifact(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(hash): Path<String>,
    Query(q): Query<ArtifactQ>,
) -> Result<Response, ApiError> {
    let (_, bundles) = claimed(&s, &who, &q.work_item).await?;
    let b = planned(&bundles, &hash, q.language)?;
    let storage = Orchestrator::for_api(&s).storage;
    match storage
        .get(BUCKET, &b.artifact_key)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
    {
        Some(bytes) => Ok(bytes.into_response()),
        None => Err(ApiError::not_found(format!(
            "artifact {hash} is not built yet"
        ))),
    }
}

/// Upload the artifact a worker built, addressed by its closure hash.
pub async fn put_artifact(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Path(hash): Path<String>,
    Query(q): Query<ArtifactQ>,
    body: Bytes,
) -> ApiResult<Value> {
    let (w, bundles) = claimed(&s, &who, &q.work_item).await?;
    let b = planned(&bundles, &hash, q.language)?;
    if body.is_empty() {
        return Err(ApiError::bad_request("the artifact is empty"));
    }
    let size = body.len();
    let storage = Orchestrator::for_api(&s).storage;
    storage
        .put(BUCKET, &b.artifact_key, body)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let _ = s
        .store
        .audit(
            Some(&who),
            w["project"].as_str(),
            "worker.artifact",
            200,
            json!({"closure_hash": hash, "language": q.language, "bytes": size,
                   "work_item": w["_key"], "platform": w["worker_plan"]["platform"]}),
        )
        .await;
    Ok(Json(
        json!({"stored": true, "closure_hash": hash, "bytes": size}),
    ))
}

#[derive(Deserialize)]
pub struct Item {
    pub work_item: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub lease_secs: Option<i64>,
}

pub async fn heartbeat(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Item>,
) -> ApiResult<Value> {
    let key = kodehub_store::key_of(&b.work_item).to_string();
    let ok = s
        .store
        .heartbeat(
            &key,
            &owner_of(&who),
            b.lease_secs.unwrap_or(LEASE_SECS).clamp(60, 7200),
        )
        .await?;
    Ok(Json(json!({"work_item": key, "held": ok})))
}

/// The worker could not do the work (its own infrastructure failed): back to the queue.
pub async fn fail(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Item>,
) -> ApiResult<Value> {
    let key = kodehub_store::key_of(&b.work_item).to_string();
    let reason: String = b.error.chars().take(4000).collect();
    let next = s
        .store
        .fail_work_item(&key, &owner_of(&who), &reason, json!({}))
        .await?;
    Ok(Json(json!({"work_item": key, "retry": next["_key"]})))
}

#[derive(Deserialize)]
pub struct BundleDone {
    pub bundle: String,
    pub language: Language,
    #[serde(flatten)]
    pub report: BundleReport,
}

#[derive(Deserialize)]
pub struct Complete {
    pub work_item: String,
    /// How the worker ran its containers (`kubernetes`, `local`).
    #[serde(default)]
    pub runtime: String,
    #[serde(default)]
    pub bundles: Vec<BundleDone>,
}

/// Hand in the results of a claimed test run. Each result is recorded with the worker's
/// identity, the platform it claimed for and the closure hash the hub planned (O-8).
pub async fn complete(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<Complete>,
) -> ApiResult<Value> {
    let (w, bundles) = claimed(&s, &who, &b.work_item).await?;
    let by = reporter(&s.store, &who, false).await?;
    let key = w["_key"].as_str().unwrap_or_default().to_string();
    let project = w["project"].as_str().unwrap_or_default().to_string();
    let target = w["worker_plan"]["target"]
        .as_str()
        .unwrap_or("project")
        .to_string();
    let platform = w["worker_plan"]["platform"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let orch = Orchestrator::for_api(&s);
    let runtime = if b.runtime.is_empty() {
        "worker"
    } else {
        b.runtime.as_str()
    }
    .to_string();
    let summary = kodehub_store::with_project(project.clone(), async {
        let g = orch.store.load_code_graph().await?;
        let (mut built, mut reused) = (0usize, 0usize);
        let mut tally = BundleTally::default();
        for plan in &bundles {
            let mut report = b
                .bundles
                .iter()
                .find(|d| d.bundle == plan.bundle && d.language == plan.language)
                .map(|d| d.report.clone())
                .unwrap_or_default();
            // the platform is the one the work was claimed for, whatever the report says
            report.platform = platform.clone();
            let stored = orch.storage.exists(BUCKET, &plan.artifact_key).await?;
            if report.build_log.is_none() && !stored {
                report.built = None;
                report.build_log =
                    Some("the worker reported results but uploaded no artifact".into());
            }
            if report.built.is_some() {
                built += 1;
            } else if report.build_log.is_none() {
                reused += 1;
            }
            tally.add(
                orch.record_bundle(&target, Some(&key), &g, plan, &report, &by)
                    .await?,
            );
        }
        let plan = TestPlan {
            target: target.clone(),
            tests: bundles.iter().map(|b| b.tests.len()).sum(),
            skipped: w["worker_plan"]["skipped"].as_u64().unwrap_or(0) as usize,
            bundles: bundles.clone(),
            graph: g,
        };
        let mut summary = orch
            .finish_test_run(&project, &plan, &tally, built, reused, &runtime)
            .await?;
        summary["worker"] = json!(by.id);
        summary["platform"] = json!(platform);
        anyhow::Ok(summary)
    })
    .await
    .map_err(|e| ApiError::internal(format!("{e:#}")))?;
    s.store
        .complete_work_item(
            &key,
            &owner_of(&who),
            json!({"tested": target}),
            summary.clone(),
        )
        .await?;
    kodehub_store::with_project(project, async {
        s.events
            .emit("test.result", json!({"work_item": key, "summary": summary}));
        s.events.emit("node.changed", json!({"change": "tests"}));
    })
    .await;
    Ok(Json(summary))
}

#[derive(Deserialize)]
pub struct External {
    /// The operating system the tests ran on. Required: the reporter is the only one who
    /// knows.
    pub platform: String,
    pub results: Vec<Value>,
    /// The work item whose handed-in change the tests ran on. Left out: the open release.
    #[serde(default)]
    pub work_item: Option<String>,
}

/// Formal test results reported from outside (O-7): a customer's CI, or a worker on a
/// platform the cluster cannot run (macOS is reported this way).
pub async fn external_results(
    State(s): State<AppState>,
    Extension(_p): Extension<ProjectCtx>,
    Extension(who): Extension<Principal>,
    Json(b): Json<External>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if b.platform.trim().is_empty() {
        return Err(ApiError::bad_request(
            "platform is required: the operating system the tests ran on (linux, macos, windows)",
        ));
    }
    if b.results.is_empty() || b.results.len() > 5000 {
        return Err(ApiError::bad_request("results: between 1 and 5000 results"));
    }
    let by = reporter(&s.store, &who, true).await?;
    let work_item = b.work_item.as_deref().filter(|k| !k.trim().is_empty());
    let out = s
        .store
        .report_external_results(&(by.id, by.name), &b.platform, &b.results, work_item)
        .await?;
    s.events.emit("node.changed", json!({"change": "tests"}));
    if let Some(k) = work_item {
        // a change that waits for these results moves on (hard rule 6, D-162)
        let key = kodehub_store::key_of(k).to_string();
        s.events
            .emit("proposal.updated", json!({"key": key, "tests": "reported"}));
        if s.store.get_proposal(&key).await?["state"] == "testing" {
            s.execute_proposal(&key);
        }
    }
    Ok((StatusCode::OK, Json(out)))
}
