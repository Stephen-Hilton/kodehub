//! Schedules and triggers (spec §3.3, §5.7, §11.3, §11.5).
//!
//! A schedule fires on a timer: when `next_due` passes, a scheduler replica claims it with the
//! same claim-and-lease protocol as work items, turns it into a `test_run` work item, and sets
//! `next_due` from the time it actually ran, so the plan balances itself. Triggers fire on
//! events (a version landed, *Test now*): a trigger record is claimed exactly once.
//!
//! Default cadence (application defaults, layered settings): code on landing, components every
//! 2 h, containers 4 h, contexts 12 h, the whole project 24 h. Runs are spread over the
//! interval by a stable offset per node. Only nodes that are ready for test or live are
//! scheduled (spec §14.4); the daily project run is always kept. A level set to `"off"` in
//! `test_cadence` has no schedules (the project run cannot be turned off). A schedule
//! whose last run still waits in the queue unclaimed queues no second one (D-163).

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::queue::{NewWorkItem, PRIORITY_HIGH, PRIORITY_NORMAL};
use crate::{Result, Store, StoreError};

pub const SCHEDULES: &str = "schedules";
/// `disabled_reason` of a schedule a person paused (`set_schedule_enabled`).
pub const PAUSED: &str = "paused";
pub const TRIGGERS: &str = "schedule_triggers";

fn ts(t: chrono::DateTime<chrono::Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn parse(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&chrono::Utc))
}

/// Stable offset in [0, interval) so equal intervals do not all fire on the hour (spec §11.5).
pub fn spread_offset(key: &str, interval_secs: i64) -> i64 {
    if interval_secs <= 0 {
        return 0;
    }
    let h = blake3::hash(key.as_bytes());
    let n = u64::from_le_bytes(h.as_bytes()[..8].try_into().unwrap());
    (n % interval_secs as u64) as i64
}

/// Schedules are project-scoped (docs/ontology.md): `<project>.<hash of the target>`.
fn schedule_key(project: &str, target: &str) -> String {
    crate::arango::qualify(
        project,
        &blake3::hash(format!("{project}|{target}").as_bytes()).to_hex()[..24],
    )
}

impl Store {
    /// Create or update a timer schedule for a test target.
    pub async fn upsert_schedule(
        &self,
        project: &str,
        target: &str,
        level: &str,
        interval_secs: i64,
        source: &str,
    ) -> Result<Value> {
        self.upsert_action_schedule(
            project,
            target,
            level,
            interval_secs,
            source,
            "test_run",
            Value::Null,
        )
        .await
    }

    /// A timer schedule for any deterministic action: `test_run`, `backup`.
    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_action_schedule(
        &self,
        project: &str,
        target: &str,
        level: &str,
        interval_secs: i64,
        source: &str,
        action: &str,
        task: Value,
    ) -> Result<Value> {
        if interval_secs < 60 {
            return Err(StoreError::Invalid(
                "schedules run at most once a minute".into(),
            ));
        }
        let key = schedule_key(project, target);
        let existing = self.g_get(SCHEDULES, &key).await?;
        let now = chrono::Utc::now();
        let next_due = match &existing {
            // keep the phase when only the interval changes: next run = last run + interval
            Some(e) => e["last_run"]
                .as_str()
                .and_then(parse)
                .map(|l| l + chrono::Duration::seconds(interval_secs))
                .unwrap_or_else(|| {
                    now + chrono::Duration::seconds(spread_offset(&key, interval_secs))
                }),
            None => now + chrono::Duration::seconds(spread_offset(&key, interval_secs)),
        };
        // a schedule a person paused stays paused when the cadence is planned again: the
        // plan decides which schedules exist and how often they run, not whether a person
        // wants one of them
        let paused = existing
            .as_ref()
            .is_some_and(|e| e["disabled_reason"] == PAUSED);
        let doc = json!({
            "_key": key, "project": project, "target": target, "level": level,
            "interval_secs": interval_secs, "next_due": ts(next_due),
            "last_run": existing.as_ref().map(|e| e["last_run"].clone()).unwrap_or(Value::Null),
            "owner": null, "lease_expires": null, "enabled": !paused,
            "disabled_reason": if paused { json!(PAUSED) } else { Value::Null },
            "source": source,
            "always": level == "project", "action": action, "task": task,
            "updated_at": now_iso(),
        });
        let ps = self.for_project(project);
        ps.db.upsert(SCHEDULES, &doc, None).await?;
        // what the schedule acts on (`targets`), and the project owns it
        let sid = format!("{SCHEDULES}/{key}");
        let target_id = if target.contains('/') {
            ps.db.qid(target)?
        } else {
            crate::c4::project_node_of(project)
        };
        ps.own(&sid).await?;
        ps.db
            .insert_ignore(
                "targets",
                &json!({"_key": crate::edge_key("targets", &sid, &target_id),
                        "_from": sid, "_to": target_id}),
                None,
            )
            .await?;
        ps.db.get(SCHEDULES, &key, None).await
    }

    pub async fn list_schedules(&self, project: &str) -> Result<Vec<Value>> {
        self.g_aql(
            "FOR s IN @@s FILTER s.project == @p SORT s.level, s.target RETURN UNSET(s, '_rev')",
            json!({"@s": SCHEDULES, "p": project}),
        )
        .await
    }

    pub async fn set_schedule_enabled(
        &self,
        project: &str,
        key: &str,
        enabled: bool,
    ) -> Result<Value> {
        let s = self
            .g_get(SCHEDULES, key)
            .await?
            .filter(|s| s["project"] == project)
            .ok_or_else(|| StoreError::NotFound(format!("schedule {key}")))?;
        if !enabled && s["always"] == true {
            return Err(StoreError::Invalid(
                "the daily full-project run is always kept (spec §11.3)".into(),
            ));
        }
        let reason = if enabled { Value::Null } else { json!(PAUSED) };
        self.g_patch(
            SCHEDULES,
            key,
            &json!({"enabled": enabled, "disabled_reason": reason}),
        )
        .await
    }

    /// (Re)build a project's default cadence from the `test_cadence` setting: one schedule per
    /// component / container / context that is ready for test or live, and the project run.
    /// Schedules for nodes that are no longer eligible are disabled (the project run never).
    pub async fn ensure_default_schedules(&self, project: &str) -> Result<Vec<Value>> {
        let cad = self.setting(project, "test_cadence").await?;
        // a level a project turned off (`"off"`) counts as 0 hours here: no schedules
        let hours = |k: &str, d: f64| {
            if cad[k] == "off" {
                0.0
            } else {
                cad[k].as_f64().unwrap_or(d)
            }
        };
        let levels = [
            ("components", "component", hours("component_hours", 2.0)),
            ("containers", "container", hours("container_hours", 4.0)),
            ("contexts", "context", hours("context_hours", 12.0)),
        ];
        let lifecycle =
            crate::with_project(project.to_string(), async { self.node_lifecycle().await }).await?;
        // spec §11.5: turn the test budget into a concrete plan — if the estimated test time per
        // day exceeds `test_budget_pct` of the cluster, the non-daily tiers are thinned
        // (intervals stretched); the daily project run is always kept
        let scale = self
            .test_budget_scale(project, &levels)
            .await
            .unwrap_or(1.0);
        let levels = levels.map(|(c, l, h)| (c, l, h * scale));
        // a node's own timer wins over its level's (UI review 14.1, D-175): hours, or off
        let own = self.setting(project, "test_node_schedules").await?;
        let own_hours = |id: &str| -> Option<Option<f64>> {
            match &own[id] {
                Value::Null => None,
                v if v == "off" => Some(None),
                v => v.as_f64().filter(|h| *h * 3600.0 >= 60.0).map(Some),
            }
        };
        let mut eligible = Vec::new();
        let mut off: Vec<&str> = Vec::new();
        let mut off_nodes: Vec<String> = Vec::new();
        for (coll, level, h) in levels {
            // off: the project does not run this level on a timer (the daily project run
            // still tests everything beneath it, spec §11.3)
            if h <= 0.0 {
                off.push(level);
            }
            for (id, l) in &lifecycle {
                if !id.starts_with(&format!("{coll}/")) {
                    continue;
                }
                let st = l["state"].as_str().unwrap_or("planned");
                if !matches!(st, "ready_for_test" | "live") {
                    continue;
                }
                match own_hours(id) {
                    Some(Some(mine)) => eligible.push((id.clone(), level, (mine * 3600.0) as i64)),
                    Some(None) => off_nodes.push(id.clone()),
                    None if h > 0.0 => eligible.push((id.clone(), level, (h * 3600.0) as i64)),
                    None => {}
                }
            }
        }
        // code with a timer of its own (code is otherwise tested when it lands)
        if let Some(m) = own.as_object() {
            for (id, v) in m {
                if id.starts_with("code/") || id.starts_with("tests/") {
                    if let Some(h) = v.as_f64().filter(|h| *h * 3600.0 >= 60.0) {
                        eligible.push((id.clone(), "code", (h * 3600.0) as i64));
                    }
                }
            }
        }
        // the daily full-project run is always kept: never off, never rarer than daily
        let project_hours = own_hours("project")
            .flatten()
            .or(Some(hours("project_hours", 24.0)))
            .filter(|h| *h > 0.0)
            .unwrap_or(24.0);
        let project_secs = ((project_hours * 3600.0).min(24.0 * 3600.0) as i64).max(60);
        let mut out = vec![
            self.upsert_schedule(project, "project", "project", project_secs, "default")
                .await?,
        ];
        // off-site backup of the graph (spec §3.4). The Git sync has no hub schedule: the CLI
        // runs it, timer included (build spec C-19, D-116)
        let backup_h = self
            .setting(project, "db_backup_hours")
            .await?
            .as_f64()
            .unwrap_or(24.0);
        if backup_h > 0.0 {
            out.push(
                self.upsert_action_schedule(
                    project,
                    "backup",
                    "backup",
                    ((backup_h * 3600.0) as i64).max(3600),
                    "default",
                    "backup",
                    Value::Null,
                )
                .await?,
            );
        }
        let mut keep: std::collections::BTreeSet<String> =
            eligible.iter().map(|(id, _, _)| id.clone()).collect();
        keep.insert("backup".into());
        for (id, level, secs) in eligible {
            out.push(
                self.upsert_schedule(project, &id, level, secs, "default")
                    .await?,
            );
        }
        // nodes that fell back to planned / in build are not tested
        self.g_aql(
            "FOR s IN @@s FILTER s.project == @p AND s.always != true AND s.target NOT IN @keep
                 AND s.disabled_reason != @paused
               UPDATE s WITH {enabled: false, disabled_reason: s.target IN @off_nodes
                   ? 'off for this node' : s.level IN @off
                   ? 'this level is off in the test cadence' : 'not ready for test'} IN @@s",
            json!({"@s": SCHEDULES, "p": project, "keep": keep.into_iter().collect::<Vec<_>>(),
                   "paused": PAUSED, "off": off, "off_nodes": off_nodes}),
        )
        .await?;
        Ok(out)
    }

    /// A passing test run of `scope` counts for every scheduled node inside it (UI review 14.3,
    /// D-175): their next run is counted from now, so a container is not tested again an hour
    /// after the project run that tested it. Off with the `test_parent_runs_count` setting.
    pub async fn credit_schedules(
        &self,
        project: &str,
        scope: &str,
        work_item: &str,
    ) -> Result<usize> {
        if self.setting(project, "test_parent_runs_count").await? == json!(false) {
            return Ok(0);
        }
        let ps = self.for_project(project);
        let inside: Vec<String> = if scope == "project" || scope.starts_with("projects/") {
            Vec::new()
        } else {
            let root = ps.db.qid(scope)?;
            ps.aql(
                "FOR v IN 0..8 OUTBOUND @n @@contains RETURN v._id",
                json!({"n": root}),
            )
            .await?
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
        };
        let whole = inside.is_empty();
        let schedules = self.list_schedules(project).await?;
        let now = chrono::Utc::now();
        let mut n = 0;
        for s in schedules {
            if s["action"].as_str().unwrap_or("test_run") != "test_run" || s["enabled"] != true {
                continue;
            }
            let target = s["target"].as_str().unwrap_or_default();
            let qualified = if target.contains('/') {
                ps.db.qid(target).unwrap_or_else(|_| target.to_string())
            } else {
                target.to_string()
            };
            let covered =
                target != scope && ((whole && target != "project") || inside.contains(&qualified));
            if !covered {
                continue;
            }
            let interval = s["interval_secs"].as_i64().unwrap_or(3600);
            self.g_patch(
                SCHEDULES,
                s["_key"].as_str().unwrap_or_default(),
                &json!({"last_run": ts(now), "next_due": ts(now + chrono::Duration::seconds(interval)),
                        "credited_by": work_item}),
            )
            .await?;
            n += 1;
        }
        Ok(n)
    }

    /// How much to stretch the tiered intervals so tests fit the budget (≥ 1.0). Capacity is the
    /// cluster's CPU-seconds per day (`KODEHUB_CLUSTER_CPUS`, else this machine's parallelism);
    /// a run's cost is the average formal run time of the project's tests (60 s when unknown).
    pub async fn test_budget_scale(
        &self,
        project: &str,
        levels: &[(&str, &str, f64)],
    ) -> Result<f64> {
        let pct = self
            .setting(project, "test_budget_pct")
            .await?
            .as_f64()
            .unwrap_or(30.0);
        let cpus = std::env::var("KODEHUB_CLUSTER_CPUS")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| n.get() as f64)
                    .unwrap_or(2.0)
            });
        let budget = (pct / 100.0) * cpus * 86400.0;
        let ps = self.for_project(project);
        let cost = ps
            .aql(
                "RETURN AVG(FOR r IN @@test_logs FILTER r.formal == true AND r.kind != 'run' SORT r.ran_at DESC LIMIT 200 RETURN r.duration_ms)",
                json!({}),
            )
            .await?
            .first()
            .and_then(Value::as_f64)
            .map(|ms| (ms / 1000.0).max(1.0))
            .unwrap_or(60.0);
        let counts = ps
            .aql(
                "RETURN {components: COUNT(FOR x IN @@components RETURN 1),
                         containers: COUNT(FOR x IN @@containers RETURN 1),
                         contexts: COUNT(FOR x IN @@contexts RETURN 1)}",
                json!({}),
            )
            .await?
            .into_iter()
            .next()
            .unwrap_or(json!({}));
        let demand: f64 = levels
            .iter()
            .filter(|(_, _, h)| *h > 0.0)
            .map(|(coll, _, h)| counts[*coll].as_f64().unwrap_or(0.0) * (24.0 / h.max(0.01)) * cost)
            .sum();
        // the daily run is outside the budget; only the tiers are scaled
        Ok(if demand > budget && budget > 0.0 {
            demand / budget
        } else {
            1.0
        })
    }

    /// How often a schedule runs, in seconds (`None` when it is gone).
    pub async fn schedule_interval(&self, key: &str) -> Result<Option<i64>> {
        Ok(self
            .g_get(SCHEDULES, key)
            .await?
            .and_then(|s| s["interval_secs"].as_i64()))
    }

    /// Claim due schedules (claim-and-lease) and turn each into a `test_run` work item. Safe to
    /// run on several scheduler replicas at once: each due run fires exactly once.
    pub async fn fire_due_schedules(&self, owner: &str, lease_secs: i64) -> Result<Vec<Value>> {
        let now = now_iso();
        let due = self
            .g_aql(
                "FOR s IN @@s FILTER s.enabled == true AND s.next_due <= @now
                   AND (s.owner == null OR s.lease_expires < @now)
                   SORT s.next_due LIMIT 100 RETURN s",
                json!({"@s": SCHEDULES, "now": now}),
            )
            .await?;
        let mut fired = Vec::new();
        for s in due {
            let claimed = self
                .g_aql(
                    "LET d = DOCUMENT(@@s, @k) FILTER d._rev == @rev AND d.next_due <= @now
                     UPDATE d WITH {owner: @o, lease_expires: @until} IN @@s OPTIONS {ignoreRevs: false}
                     RETURN NEW",
                    json!({"@s": SCHEDULES, "k": s["_key"], "rev": s["_rev"], "now": now, "o": owner,
                           "until": ts(chrono::Utc::now() + chrono::Duration::seconds(lease_secs))}),
                )
                .await;
            let claimed = match claimed {
                Ok(r) => r.into_iter().next(),
                Err(e) if crate::queue::is_conflict(&e) => None,
                Err(e) => return Err(e),
            };
            let Some(s) = claimed else { continue };
            let project = s["project"].as_str().unwrap_or_default().to_string();
            let action = s["action"].as_str().unwrap_or("test_run").to_string();
            // the run this schedule queued last still waits, unclaimed (the project's tests
            // are left to a worker of its own, and none took it): a second one would only
            // wait beside it. The schedule moves on and says how often that happened.
            if let Some(last) = s["last_work_item"].as_str() {
                let waiting = self
                    .g_get(crate::queue::WORK_ITEMS, last)
                    .await?
                    .is_some_and(|w| w["state"] == "queued");
                if waiting {
                    let ran = chrono::Utc::now();
                    let interval = s["interval_secs"].as_i64().unwrap_or(3600);
                    self.g_patch(
                        SCHEDULES,
                        s["_key"].as_str().unwrap_or_default(),
                        &json!({"owner": null, "lease_expires": null,
                                "next_due": ts(ran + chrono::Duration::seconds(interval)),
                                "waiting_since": if s["waiting_since"].is_string() {
                                    s["waiting_since"].clone()
                                } else {
                                    s["last_run"].clone()
                                },
                                "skipped": s["skipped"].as_i64().unwrap_or(0) + 1}),
                    )
                    .await?;
                    continue;
                }
            }
            let task = if action == "test_run" {
                json!({"scope": s["target"], "schedule": s["_key"], "formal": true})
            } else {
                s["task"].clone()
            };
            let item = self
                .enqueue(&NewWorkItem {
                    project,
                    agent_type: action,
                    kind: format!("scheduled_{}", s["level"].as_str().unwrap_or("node")),
                    target: s["target"].as_str().map(str::to_string),
                    priority: PRIORITY_NORMAL,
                    task,
                    requested_by: Some(format!("scheduler:{owner}")),
                    ..Default::default()
                })
                .await?;
            let ran = chrono::Utc::now();
            let interval = s["interval_secs"].as_i64().unwrap_or(3600);
            self.g_patch(
                SCHEDULES,
                s["_key"].as_str().unwrap_or_default(),
                &json!({"owner": null, "lease_expires": null, "last_run": ts(ran),
                        "next_due": ts(ran + chrono::Duration::seconds(interval)),
                        "last_work_item": item["_key"], "runs": s["runs"].as_i64().unwrap_or(0) + 1,
                        "waiting_since": null}),
            )
            .await?;
            fired.push(item);
        }
        Ok(fired)
    }

    /// Record an event trigger (version landed, Test now). Fired once by a scheduler replica.
    pub async fn trigger(
        &self,
        project: &str,
        kind: &str,
        target: &str,
        by: &str,
    ) -> Result<Value> {
        self.g_insert(
            TRIGGERS,
            &json!({"project": project, "kind": kind, "target": target, "by": by,
                    "state": "queued", "owner": null, "created_at": now_iso()}),
        )
        .await
    }

    /// Claim and fire queued triggers: each becomes a high-priority `test_run` work item.
    pub async fn fire_triggers(&self, owner: &str) -> Result<Vec<Value>> {
        let queued = self
            .g_aql(
                "FOR t IN @@t FILTER t.state == 'queued' SORT t.created_at LIMIT 100 RETURN t",
                json!({"@t": TRIGGERS}),
            )
            .await?;
        let mut fired = Vec::new();
        for t in queued {
            let won = self
                .g_aql(
                    "LET d = DOCUMENT(@@t, @k) FILTER d._rev == @rev AND d.state == 'queued'
                     UPDATE d WITH {state: 'fired', owner: @o, fired_at: @now} IN @@t OPTIONS {ignoreRevs: false}
                     RETURN NEW",
                    json!({"@t": TRIGGERS, "k": t["_key"], "rev": t["_rev"], "o": owner, "now": now_iso()}),
                )
                .await;
            let won = match won {
                Ok(r) => !r.is_empty(),
                Err(e) if crate::queue::is_conflict(&e) => false,
                Err(e) => return Err(e),
            };
            if !won {
                continue;
            }
            let item = self
                .enqueue(&NewWorkItem {
                    project: t["project"].as_str().unwrap_or_default().into(),
                    agent_type: "test_run".into(),
                    kind: t["kind"].as_str().unwrap_or("trigger").into(),
                    target: t["target"].as_str().map(str::to_string),
                    priority: PRIORITY_HIGH,
                    task: json!({"scope": t["target"], "trigger": t["_key"], "formal": true}),
                    requested_by: t["by"].as_str().map(str::to_string),
                    ..Default::default()
                })
                .await?;
            self.g_patch(
                TRIGGERS,
                t["_key"].as_str().unwrap_or_default(),
                &json!({"work_item": item["_key"]}),
            )
            .await?;
            fired.push(item);
        }
        Ok(fired)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_spread_and_are_stable() {
        let a = spread_offset("a", 7200);
        assert_eq!(a, spread_offset("a", 7200));
        assert!((0..7200).contains(&a));
        let distinct: std::collections::BTreeSet<i64> = (0..50)
            .map(|i| spread_offset(&format!("n{i}"), 7200) / 600)
            .collect();
        assert!(
            distinct.len() > 6,
            "spread over the interval, not one hour mark"
        );
    }
}
