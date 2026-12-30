//! Workers and externally reported results (build spec A1/A2: O-4, O-6, O-7, O-8).
//!
//! A **worker** takes build and test work from the hub through the API, runs it in ephemeral
//! containers on its own machine or cluster, and hands the artifacts and results back through
//! the API. It holds no database or object-store credential. Two identities are workers:
//!
//! - the installation's own `core-worker` (the hub and the worker share one token), and
//! - a remote agent flagged `worker` (a customer's worker, or the token a customer's CI uses
//!   to report results from a platform Kodehub cannot run: a Mac, for example).
//!
//! Every result and artifact records the authenticated identity, the platform and the closure
//! hash (O-8). A project may require results from one named worker before a release is
//! promoted (`required_worker`).

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::identity::{AuthVia, Permission, Principal, UserKind, REMOTE_AGENTS};
use crate::{key_of, Result, Store, StoreError};

/// The name of the installation's own worker (`internal/core-worker`).
pub const CORE_WORKER: &str = "core-worker";

/// Where the last time the installation's worker asked for work is kept: `meta/worker_check`.
const WORKER_CHECK: &str = "worker_check";

/// The principal of the installation's own worker.
pub fn core_worker_principal() -> Principal {
    Principal {
        user: CORE_WORKER.into(),
        kind: UserKind::Agent,
        acts_for: None,
        via: AuthVia::Internal,
        scope: None,
        is_admin: false,
        display_name: "the installation's worker".into(),
        token_id: None,
        session: None,
    }
}

/// True for the installation's own worker.
pub fn is_core_worker(p: &Principal) -> bool {
    p.kind == UserKind::Agent
        && p.via == AuthVia::Internal
        && p.user == CORE_WORKER
        && p.token_id.is_none()
}

impl Store {
    /// The worker behind a call, as `(id, name)`: the installation's worker, or a remote
    /// agent flagged `worker` using its own token (never an agent session: an agent that
    /// writes code does not report the formal results of that code).
    pub async fn worker_identity(&self, p: &Principal) -> Result<Option<(String, String)>> {
        if is_core_worker(p) {
            return Ok(Some((p.id(), p.display_name.clone())));
        }
        if !p.is_remote_agent() || p.session.is_some() {
            return Ok(None);
        }
        let agent = self.g_get(REMOTE_AGENTS, &p.user).await?;
        Ok(agent
            .filter(|a| a["worker"] == true && a["disabled"] != true)
            .map(|a| {
                (
                    p.id(),
                    a["display_name"].as_str().unwrap_or(&p.user).to_string(),
                )
            }))
    }

    /// The installation's worker has just asked for work (D-193): one record, written over each
    /// time. A remote worker has its own `last_seen_at`.
    pub async fn worker_checked(&self, by: &Principal) -> Result<()> {
        if !is_core_worker(by) {
            return Ok(());
        }
        self.g_aql(
            "UPSERT {_key: @k} INSERT {_key: @k, at: @now} UPDATE {at: @now} IN @@m",
            json!({"@m": crate::schema::META, "k": WORKER_CHECK, "now": now_iso()}),
        )
        .await?;
        Ok(())
    }

    /// When the installation's worker last asked for work, if it ever did.
    pub async fn worker_checked_at(&self) -> Result<Option<String>> {
        Ok(self
            .g_get(crate::schema::META, WORKER_CHECK)
            .await?
            .and_then(|d| d["at"].as_str().map(str::to_string)))
    }

    /// Claim the next test run for a worker, among the projects it may write.
    pub async fn claim_for_worker(
        &self,
        by: &Principal,
        owner: &str,
        lease_secs: i64,
    ) -> Result<Option<Value>> {
        for w in self.claimable(&["test_run".to_string()], 50).await? {
            let project = w["project"].as_str().unwrap_or_default();
            if self.project_permission(by, project).await? < Some(Permission::Write) {
                continue;
            }
            if self.claims_stopped(project).await.unwrap_or(None).is_some() {
                continue;
            }
            // the installation's own worker runs the tests of projects whose testing the
            // installation runs (F-1); a customer's worker is not held back by that
            if is_core_worker(by) && !self.hub_runs(project).await?.testing {
                continue;
            }
            if let Some(claimed) = self.try_claim(&w, owner, lease_secs).await? {
                if is_core_worker(by) {
                    // run by this installation itself: its compute is metered (F-5)
                    let mut claimed = claimed;
                    let key = claimed["_key"].as_str().unwrap_or_default().to_string();
                    self.g_patch(crate::queue::WORK_ITEMS, &key, &json!({"hub_run": true}))
                        .await?;
                    claimed["hub_run"] = json!(true);
                    return Ok(Some(claimed));
                }
                return Ok(Some(claimed));
            }
        }
        Ok(None)
    }

    /// The project's `required_worker` policy as a worker id (`remote_agents/<key>` or
    /// `internal/core-worker`), or `None` when none is required.
    pub async fn required_worker(&self, project: &str) -> Result<Option<String>> {
        let v = self.setting(project, "required_worker").await?;
        let name = v.as_str().unwrap_or("").trim().to_string();
        if name.is_empty() {
            return Ok(None);
        }
        Ok(Some(if name.contains('/') || name == CORE_WORKER {
            if name == CORE_WORKER {
                format!("internal/{CORE_WORKER}")
            } else {
                name
            }
        } else {
            format!("{REMOTE_AGENTS}/{name}")
        }))
    }

    /// The tests of a release that have no passing formal result from the required worker at
    /// the version and closure hash they have in that release (O-8). Empty = the policy is
    /// met (or there is none).
    pub async fn missing_from_required_worker(&self, release: &str) -> Result<Vec<String>> {
        let project = self
            .db
            .project()
            .ok_or_else(|| StoreError::Invalid("no project selected".into()))?;
        let Some(worker) = self.required_worker(&project).await? else {
            return Ok(vec![]);
        };
        let view = self.view(Some(release)).await?;
        let pairs: Vec<Value> = view
            .g
            .symbols
            .values()
            .filter(|s| s.kind == kodehub_core::model::Kind::Test)
            .map(|s| {
                json!({"t": s.id, "name": s.display_name, "v": s.version,
                       "c": view.g.closure_hash(&s.id).unwrap_or_default()})
            })
            .collect();
        let missing = self
            .aql(
                "FOR p IN @pairs
                   LET run = FIRST(FOR r IN @@test_logs FILTER r.test_version == p.v
                       AND r.closure_hash == p.c AND r.worker == @w
                       AND r.formal != false AND r.kind != 'run'
                       SORT r.ran_at DESC LIMIT 1 RETURN r.status)
                   FILTER run != 'pass' RETURN p.name",
                json!({"pairs": pairs, "w": worker}),
            )
            .await?;
        Ok(missing
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect())
    }

    /// Refuse a promotion the `required_worker` policy does not allow yet.
    pub async fn check_required_worker(&self, release: &str) -> Result<()> {
        let missing = self.missing_from_required_worker(release).await?;
        if missing.is_empty() {
            return Ok(());
        }
        let project = self.db.project().unwrap_or_default();
        let worker = self.required_worker(&project).await?.unwrap_or_default();
        let shown: Vec<&str> = missing.iter().take(5).map(String::as_str).collect();
        Err(StoreError::Invariant(format!(
            "this project requires test results from the worker {worker} before a release is \
             promoted (setting required_worker): {} test(s) have no passing result from it yet \
             ({}{})",
            missing.len(),
            shown.join(", "),
            if missing.len() > shown.len() {
                ", …"
            } else {
                ""
            }
        )))
    }

    /// Record formal test results reported from outside a test run the hub handed out (a
    /// customer's CI, a worker on a platform Kodehub cannot run; O-7). Each result is recorded
    /// against the version and closure hash the test has in the open release: a result that
    /// says it ran at another closure hash is for other code and is refused. Returns
    /// `{recorded, refused}`.
    ///
    /// With `work_item`, the results are for a change that was handed in and is not accepted
    /// yet: each is recorded against the version and closure hash the test has with that
    /// work item's proposed versions applied. Where the installation does not run the
    /// project's tests, these are the formal results hard rule 6 asks for (D-162).
    pub async fn report_external_results(
        &self,
        worker: &(String, String),
        platform: &str,
        results: &[Value],
        work_item: Option<&str>,
    ) -> Result<Value> {
        let platform = crate::releases::platform_name(platform)?;
        let g = match work_item {
            Some(wi) => {
                let p = self.get_proposal(wi).await?;
                if matches!(p["state"].as_str(), Some("accepted" | "rejected")) {
                    return Err(StoreError::Conflict(format!(
                        "the change of work item {} is {}: report against the release (leave `work_item` out)",
                        key_of(wi),
                        p["state"].as_str().unwrap_or("")
                    )));
                }
                self.overlay_graph(wi).await?.0
            }
            None => self.load_code_graph().await?,
        };
        let nowhere = match work_item {
            Some(wi) => format!(
                "no such test in the open release or in the change of work item {}",
                key_of(wi)
            ),
            None => "no such test in the open release".to_string(),
        };
        let by_name: std::collections::BTreeMap<&str, &str> = g
            .symbols
            .values()
            .filter(|s| s.kind == kodehub_core::model::Kind::Test)
            .map(|s| (s.display_name.as_str(), s.id.as_str()))
            .collect();
        let mut recorded = Vec::new();
        let mut refused = Vec::new();
        for r in results {
            let named = r["test"].as_str().or(r["id"].as_str()).unwrap_or("");
            let key = key_of(named);
            let id = if g.symbols.contains_key(key) {
                Some(key)
            } else {
                by_name.get(named).copied()
            };
            let Some(sym) = id
                .and_then(|k| g.symbols.get(k))
                .filter(|s| s.kind == kodehub_core::model::Kind::Test)
            else {
                refused.push(json!({"test": named, "reason": nowhere}));
                continue;
            };
            let closure = g.closure_hash(&sym.id).unwrap_or_default();
            if let Some(c) = r["closure_hash"].as_str() {
                if c != closure {
                    refused.push(json!({"test": named, "closure_hash": closure,
                        "reason": if work_item.is_some() {
                            "the result is for other code: the closure hash it names is not the test's closure hash with this change applied"
                        } else {
                            "the result is for other code: the closure hash it names is not the test's closure hash in the open release"
                        }}));
                    continue;
                }
            }
            let status = match r["status"].as_str() {
                Some("pass" | "passed" | "ok") => "pass",
                Some("fail" | "failed" | "error") => "fail",
                _ => {
                    refused.push(json!({"test": named, "reason": "status is pass or fail"}));
                    continue;
                }
            };
            let output: String = r["output"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(20_000)
                .collect();
            let log = self
                .record_test_log(
                    json!({
                        "test": sym.id, "test_name": sym.display_name, "test_version": sym.version,
                        "closure_hash": closure, "status": status, "output": output,
                        "duration_ms": r["duration_ms"].as_i64().unwrap_or(0),
                        "formal": true, "run_by": "external", "external": true,
                        "platform": platform, "worker": worker.0, "worker_name": worker.1,
                        "work_item": work_item.map(key_of),
                    }),
                    None,
                )
                .await?;
            // the code was built where it was tested: on a platform the component targets,
            // that build is recorded too (who, where, at which closure hash; no artifact,
            // it never came to Kodehub), so the target can be seen as built (H-28)
            if self
                .platform_if_targeted(std::slice::from_ref(&sym.version), &platform)
                .await?
                .is_some()
            {
                let members: Vec<String> = g
                    .closure(std::slice::from_ref(&sym.id), false)
                    .map(|m| m.into_values().collect())
                    .unwrap_or_default();
                self.record_build(
                    &closure,
                    &format!("{}-external", sym.language.as_str()),
                    json!({"status": "external", "platform": platform, "worker": worker.0,
                           "worker_name": worker.1}),
                    &members,
                    None,
                )
                .await?;
            }
            recorded.push(
                json!({"test": sym.id, "name": sym.display_name, "status": status,
                                 "closure_hash": closure, "log": log["_id"]}),
            );
        }
        // a full report from outside is the scheduled run of a project this installation
        // does not test: the run that waits in the queue for a worker is done by it
        let finished = match work_item {
            None => self.finish_waiting_runs(&g, &worker.0, &platform).await?,
            Some(_) => vec![],
        };
        Ok(
            json!({"platform": platform, "worker": worker.0, "recorded": recorded,
                  "refused": refused, "work_item": work_item.map(key_of),
                  "finished_runs": finished}),
        )
    }

    /// Scheduled and requested test runs of the whole project that wait in the queue while
    /// the installation does not test the project (`hub_runs.testing` false) are finished by
    /// results reported from outside, once every test of the open release has a formal
    /// result from outside at its current version and closure hash, newer than the run's
    /// request. Returns the keys of the runs finished.
    async fn finish_waiting_runs(
        &self,
        g: &kodehub_core::graph::CodeGraph,
        worker: &str,
        platform: &str,
    ) -> Result<Vec<String>> {
        let project = self.db.require_project()?;
        if self.hub_runs(&project).await?.testing {
            return Ok(vec![]);
        }
        let waiting = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.state == 'queued'
                     AND w.agent_type == 'test_run' AND w.target == 'project'
                   SORT w.created_at RETURN w",
                json!({"@w": crate::queue::WORK_ITEMS, "p": project}),
            )
            .await?;
        if waiting.is_empty() {
            return Ok(vec![]);
        }
        let pairs: Vec<Value> = g
            .symbols
            .values()
            .filter(|s| s.kind == kodehub_core::model::Kind::Test)
            .map(|s| json!({"v": s.version, "c": g.closure_hash(&s.id).unwrap_or_default()}))
            .collect();
        let mut done = Vec::new();
        for w in waiting {
            let since = w["created_at"].as_str().unwrap_or("");
            let row = self
                .aql(
                    "LET runs = (FOR p IN @pairs
                       RETURN FIRST(FOR r IN @@test_logs FILTER r.test_version == p.v
                           AND r.closure_hash == p.c AND r.external == true AND r.formal != false
                           AND r.kind != 'run' AND r.ran_at >= @since
                           SORT r.ran_at DESC LIMIT 1 RETURN r.status))
                     RETURN {total: LENGTH(runs), missing: LENGTH(runs[* FILTER CURRENT == null]),
                             passed: LENGTH(runs[* FILTER CURRENT == 'pass'])}",
                    json!({"pairs": pairs, "since": since}),
                )
                .await?
                .into_iter()
                .next()
                .unwrap_or(Value::Null);
            let total = row["total"].as_u64().unwrap_or(0);
            if total == 0 || row["missing"].as_u64().unwrap_or(1) > 0 {
                continue;
            }
            let key = w["_key"].as_str().unwrap_or_default().to_string();
            let owner = format!("external:{worker}");
            if self.try_claim(&w, &owner, 300).await?.is_none() {
                continue;
            }
            let passed = row["passed"].as_u64().unwrap_or(0);
            self.complete_work_item(
                &key,
                &owner,
                json!(format!(
                    "tested from outside by {worker} on {platform}: {passed} of {total} passed"
                )),
                json!({"tested": "project", "external": true, "worker": worker,
                       "platform": platform, "tests": total, "passed": passed,
                       "failed": total - passed}),
            )
            .await?;
            done.push(key);
        }
        Ok(done)
    }
}
