//! The orchestration agent (build spec O-2, O-12): the one agent that looks after the cluster.
//!
//! It is deterministic rules and no model. It is a client of the hub like any other: it reads
//! `GET /api/ops/metrics` (operational metadata only) with its own token, decides with
//! `decide`, and acts with `POST /api/ops/actions`, which takes exactly the six actions of
//! O-12 and logs each one. Its token opens nothing else: every route that serves code, diffs,
//! prompts, documents or test output refuses it (403), and so does MCP.
//!
//! Most actions are driven by settings. A person sets "pause all work" in the web
//! application; the next time the agent looks, what is asked for differs from what is in
//! effect, and it pauses claiming. It starts in `core-orchestrator` (A7, P-2).

use std::time::Duration;

use chrono::{DateTime, Utc};
use kodehub_runner::jobs::Kubernetes;
use serde_json::{json, Value};

/// The containers of an installation and the restart of one.
#[async_trait::async_trait]
pub trait Cluster: Send + Sync {
    /// Health and resource metadata of each container: name, workload, phase, ready,
    /// restarts. Never logs, never contents.
    async fn containers(&self) -> anyhow::Result<Vec<Value>>;
    async fn restart(&self, name: &str) -> anyhow::Result<()>;
}

/// The Kubernetes namespace the hub runs in.
pub struct KubernetesCluster(pub Kubernetes);

/// What the orchestration agent sees of one pod.
pub fn pod_metadata(pod: &Value, now: DateTime<Utc>) -> Value {
    let statuses = pod["status"]["containerStatuses"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let ready = !statuses.is_empty() && statuses.iter().all(|c| c["ready"] == true);
    let restarts: u64 = statuses
        .iter()
        .filter_map(|c| c["restartCount"].as_u64())
        .sum();
    let waiting = statuses
        .iter()
        .find_map(|c| c["state"]["waiting"]["reason"].as_str())
        .map(str::to_string);
    let labels = &pod["metadata"]["labels"];
    let ephemeral =
        !labels["job-name"].is_null() || !labels["batch.kubernetes.io/job-name"].is_null();
    let not_ready_secs = pod["status"]["conditions"]
        .as_array()
        .and_then(|cs| cs.iter().find(|c| c["type"] == "Ready"))
        .filter(|c| c["status"] != "True")
        .and_then(|c| c["lastTransitionTime"].as_str())
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| (now - t.with_timezone(&Utc)).num_seconds().max(0));
    let phase = pod["status"]["phase"].as_str().unwrap_or("Unknown");
    // a service container that keeps crashing, or runs but has not been ready for minutes
    let unhealthy = !ephemeral
        && (waiting.as_deref() == Some("CrashLoopBackOff")
            || (phase == "Running" && !ready && not_ready_secs.is_some_and(|s| s > 300)));
    json!({
        "name": pod["metadata"]["name"],
        "workload": labels["app"].as_str().or(labels["kodehub/role"].as_str()),
        "layer": labels["kodehub/layer"],
        "ephemeral": ephemeral,
        "phase": phase,
        "ready": ready,
        "restarts": restarts,
        "waiting": waiting,
        "not_ready_secs": not_ready_secs,
        "healthy": !unhealthy,
    })
}

#[async_trait::async_trait]
impl Cluster for KubernetesCluster {
    async fn containers(&self) -> anyhow::Result<Vec<Value>> {
        let now = Utc::now();
        Ok(self
            .0
            .list_pods()
            .await?
            .iter()
            .map(|p| pod_metadata(p, now))
            .collect())
    }
    async fn restart(&self, name: &str) -> anyhow::Result<()> {
        Ok(self.0.delete_pod(name).await?)
    }
}

/// One action the rules decided on.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub action: &'static str,
    pub params: Value,
}

fn act(action: &'static str, params: Value) -> Action {
    Action { action, params }
}

/// Share of a budget at which the agent lowers the agent caps of the project to one of each.
pub const BUDGET_SLOW_AT: f64 = 0.8;
/// A container is restarted at most once in this many minutes.
pub const RESTART_EVERY_MINUTES: i64 = 10;
/// After this many restarts in a day the agent stops restarting and tells people.
pub const RESTARTS_BEFORE_ALERT: usize = 3;
/// Share of failed calls (with at least `ERROR_MIN_CALLS` calls) that raises an alert.
pub const ERROR_RATE_ALERT: f64 = 0.2;
pub const ERROR_MIN_CALLS: u64 = 20;

fn at(v: &Value) -> Option<DateTime<Utc>> {
    v.as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&Utc))
}

/// The rules. Pure: the same metrics give the same actions. It never asks a model.
pub fn decide(m: &Value) -> Vec<Action> {
    let now = at(&m["at"]).unwrap_or_else(Utc::now);
    let recent = m["recent_actions"].as_array().cloned().unwrap_or_default();
    let done_since = |action: &str, field: &str, value: &str, minutes: i64| -> usize {
        recent
            .iter()
            .filter(|a| {
                a["action"] == action
                    && a["params"][field] == value
                    && at(&a["at"]).is_some_and(|t| t > now - chrono::Duration::minutes(minutes))
            })
            .count()
    };
    let alert_once = |out: &mut Vec<Action>, about: String, minutes: i64, params: Value| {
        if done_since("raise_alert", "about", &about, minutes) == 0 {
            let mut p = params;
            p["about"] = json!(about);
            out.push(act("raise_alert", p));
        }
    };
    let mut out = Vec::new();

    // 1. pause or resume claiming: what people asked for against what is in effect
    let paused = m["in_effect"]["paused"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut asked: Vec<String> = m["asked"]["pause"]["projects"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| p.as_str().map(|p| format!("project:{p}")))
                .collect()
        })
        .unwrap_or_default();
    if m["asked"]["pause"]["app"] == true {
        asked.push("app".into());
    }
    asked.sort();
    for scope in &asked {
        if !paused.contains_key(scope) {
            out.push(act(
                "set_claiming",
                json!({"scope": scope, "claiming": "paused", "reason": "the setting `pause all work` is on"}),
            ));
        }
    }
    for scope in paused.keys() {
        if !asked.contains(scope) {
            out.push(act(
                "set_claiming",
                json!({"scope": scope, "claiming": "resumed", "reason": "the setting `pause all work` is off"}),
            ));
        }
    }

    // 2. scale the ephemeral side, by container type
    for kind in kodehub_store::ops::CONTAINER_KINDS {
        let want = m["asked"]["ephemeral_containers"][kind].as_u64();
        let have = m["in_effect"]["container_limits"][kind].as_u64();
        if want != have {
            out.push(act(
                "scale_containers",
                json!({"type": kind, "limit": want}),
            ));
        }
    }

    // 3. agent caps within the budget: slow a project that has nearly spent its budget, and
    //    give the caps back when it has room again
    for b in m["budgets"].as_array().cloned().unwrap_or_default() {
        let (Some(project), Some(fraction)) = (b["project"].as_str(), b["fraction"].as_f64())
        else {
            continue;
        };
        let lowered = b["caps_lowered"] == true;
        let scope = format!("project:{project}");
        if (BUDGET_SLOW_AT..1.0).contains(&fraction) && !lowered {
            let caps: serde_json::Map<String, Value> = kodehub_store::queue::AGENT_TYPES
                .iter()
                .map(|t| (t.to_string(), json!(1)))
                .collect();
            out.push(act(
                "adjust_caps",
                json!({"scope": scope, "agent_caps": caps,
                       "reason": format!("{:.0}% of the budget is spent", fraction * 100.0)}),
            ));
        } else if fraction < BUDGET_SLOW_AT && lowered {
            out.push(act(
                "adjust_caps",
                json!({"scope": scope, "agent_caps": null, "reason": "the budget has room again"}),
            ));
        }
        if fraction >= 1.0 {
            alert_once(
                &mut out,
                format!("budget:{project}"),
                24 * 60,
                json!({"project": project, "severity": "warning",
                       "message": "The project has reached its budget: no new work is claimed, and work in progress finishes. Raise the budget to continue."}),
            );
        }
    }

    // 4. restart unhealthy containers, and say so when restarting does not help
    for c in m["containers"].as_array().cloned().unwrap_or_default() {
        let Some(name) = c["name"].as_str() else {
            continue;
        };
        if c["healthy"] != false {
            continue;
        }
        let workload = c["workload"].as_str().unwrap_or(name);
        if done_since("restart_container", "workload", workload, 24 * 60) >= RESTARTS_BEFORE_ALERT {
            alert_once(
                &mut out,
                format!("container:{workload}"),
                24 * 60,
                json!({"severity": "critical",
                       "message": format!("The container `{workload}` stays unhealthy after {RESTARTS_BEFORE_ALERT} restarts.")}),
            );
        } else if done_since(
            "restart_container",
            "workload",
            workload,
            RESTART_EVERY_MINUTES,
        ) == 0
        {
            out.push(act(
                "restart_container",
                json!({"name": name, "workload": workload,
                       "reason": c["waiting"].as_str().unwrap_or("not ready")}),
            ));
        }
    }

    // 5. backups: the schedule runs them; one that is twice overdue is triggered here
    for b in m["backups"].as_array().cloned().unwrap_or_default() {
        let (Some(project), Some(hours)) = (b["project"].as_str(), b["every_hours"].as_f64())
        else {
            continue;
        };
        let last = at(&b["last_done_at"]).or_else(|| at(&b["project_created_at"]));
        let overdue = last.is_some_and(|t| (now - t).num_seconds() as f64 > hours * 2.0 * 3600.0);
        if overdue && b["open"].as_u64().unwrap_or(0) == 0 {
            out.push(act(
                "trigger_backup",
                json!({"project": project, "reason": "the last backup is more than twice its interval old"}),
            ));
        }
    }

    // 6. the hub is failing calls
    let (calls, rate) = (
        m["errors"]["calls"].as_u64().unwrap_or(0),
        m["errors"]["rate"].as_f64().unwrap_or(0.0),
    );
    if calls >= ERROR_MIN_CALLS && rate >= ERROR_RATE_ALERT {
        alert_once(
            &mut out,
            "error_rate".into(),
            60,
            json!({"severity": "critical",
                   "message": format!("{:.0}% of the hub's calls failed in the last {} minutes.",
                                      rate * 100.0, m["errors"]["window_minutes"].as_u64().unwrap_or(10))}),
        );
    }
    out
}

/// The agent: a hub address and its token. Nothing else: no database, no storage.
#[derive(Clone)]
pub struct OrchestrationAgent {
    hub: String,
    token: String,
    http: reqwest::Client,
}

impl OrchestrationAgent {
    pub fn new(hub: &str, token: &str) -> Self {
        OrchestrationAgent {
            hub: hub.trim_end_matches('/').to_string(),
            token: token.to_string(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
        }
    }

    /// Look once and act: the actions taken, as the hub logged them.
    pub async fn tick(&self) -> anyhow::Result<Vec<Value>> {
        let m: Value = self
            .http
            .get(format!("{}/api/ops/metrics", self.hub))
            .bearer_auth(&self.token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let mut done = Vec::new();
        for a in decide(&m) {
            let r = self
                .http
                .post(format!("{}/api/ops/actions", self.hub))
                .bearer_auth(&self.token)
                .json(&json!({"action": a.action, "params": a.params}))
                .send()
                .await?;
            let status = r.status();
            let body: Value = r.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                // the hub logged the failed action; the next look decides again
                tracing::warn!(
                    "orchestration agent: {} refused: {}",
                    a.action,
                    body["error"]
                );
                continue;
            }
            done.push(body);
        }
        Ok(done)
    }

    pub fn spawn(self, every_secs: u64) {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(every_secs.max(1))).await;
                if let Err(e) = self.tick().await {
                    tracing::warn!("orchestration agent: {e:#}");
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Value {
        json!({
            "at": "2026-01-10T12:00:00.000Z",
            "containers": [], "budgets": [], "backups": [], "recent_actions": [],
            "errors": {"window_minutes": 10, "calls": 100, "failed": 0, "rate": 0.0},
            "asked": {"pause": {"app": false, "projects": []}, "ephemeral_containers": {}},
            "in_effect": {"paused": {}, "container_limits": {}},
        })
    }

    #[test]
    fn nothing_to_do_when_all_is_well() {
        assert_eq!(decide(&base()), vec![]);
    }

    #[test]
    fn pause_and_resume_follow_the_setting() {
        let mut m = base();
        m["asked"]["pause"] = json!({"app": true, "projects": ["p1"]});
        let a = decide(&m);
        assert_eq!(a.len(), 2);
        assert!(a
            .iter()
            .all(|a| a.action == "set_claiming" && a.params["claiming"] == "paused"));
        assert_eq!(a[0].params["scope"], "app");
        assert_eq!(a[1].params["scope"], "project:p1");
        // in effect: nothing more to do
        m["in_effect"]["paused"] = json!({"app": {}, "project:p1": {}});
        assert_eq!(decide(&m), vec![]);
        // cleared: resumed
        m["asked"]["pause"] = json!({"app": false, "projects": ["p1"]});
        let a = decide(&m);
        assert_eq!(a.len(), 1);
        assert_eq!(
            a[0].params,
            json!({"scope": "app", "claiming": "resumed", "reason": "the setting `pause all work` is off"})
        );
    }

    #[test]
    fn container_limits_follow_the_setting() {
        let mut m = base();
        m["asked"]["ephemeral_containers"] = json!({"agent": 4, "test": null});
        m["in_effect"]["container_limits"] = json!({"build": 2});
        let a = decide(&m);
        assert_eq!(
            a,
            vec![
                act("scale_containers", json!({"type": "build", "limit": null})),
                act("scale_containers", json!({"type": "agent", "limit": 4})),
            ]
        );
    }

    #[test]
    fn caps_are_lowered_near_the_budget_and_given_back() {
        let mut m = base();
        m["budgets"] = json!([{"project": "p", "fraction": 0.85, "caps_lowered": false}]);
        let a = decide(&m);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].action, "adjust_caps");
        assert_eq!(a[0].params["scope"], "project:p");
        assert_eq!(a[0].params["agent_caps"]["coding"], 1);
        m["budgets"][0]["caps_lowered"] = json!(true);
        assert_eq!(decide(&m), vec![]);
        m["budgets"][0]["fraction"] = json!(0.3);
        let a = decide(&m);
        assert_eq!(a[0].params["agent_caps"], Value::Null);
        // at the budget: an alert, once a day
        m["budgets"] = json!([{"project": "p", "fraction": 1.2, "caps_lowered": false}]);
        let a = decide(&m);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].action, "raise_alert");
        assert_eq!(a[0].params["about"], "budget:p");
        m["recent_actions"] = json!([{"at": "2026-01-10T03:00:00.000Z", "action": "raise_alert",
                                      "params": {"about": "budget:p"}}]);
        assert_eq!(decide(&m), vec![]);
    }

    #[test]
    fn an_unhealthy_container_is_restarted_then_reported() {
        let mut m = base();
        m["containers"] = json!([
            {"name": "core-web-1", "workload": "core-web", "healthy": true},
            {"name": "core-storage-abc", "workload": "core-storage", "healthy": false, "waiting": "CrashLoopBackOff"},
        ]);
        let a = decide(&m);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].action, "restart_container");
        assert_eq!(a[0].params["name"], "core-storage-abc");
        // just restarted: wait
        let restart = |t: &str| json!({"at": t, "action": "restart_container", "params": {"workload": "core-storage"}});
        m["recent_actions"] = json!([restart("2026-01-10T11:55:00.000Z")]);
        assert_eq!(decide(&m), vec![]);
        // ten minutes on: again
        m["recent_actions"] = json!([restart("2026-01-10T11:40:00.000Z")]);
        assert_eq!(decide(&m)[0].action, "restart_container");
        // three restarts in a day did not help: people are told, and it is left alone
        m["recent_actions"] = json!([
            restart("2026-01-10T11:40:00.000Z"),
            restart("2026-01-10T10:00:00.000Z"),
            restart("2026-01-10T09:00:00.000Z")
        ]);
        let a = decide(&m);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].action, "raise_alert");
        assert_eq!(a[0].params["about"], "container:core-storage");
    }

    #[test]
    fn an_overdue_backup_is_triggered_and_failing_calls_raise_an_alert() {
        let mut m = base();
        m["backups"] = json!([
            {"project": "fresh", "every_hours": 24, "last_done_at": "2026-01-10T01:00:00.000Z", "open": 0},
            {"project": "late", "every_hours": 24, "last_done_at": "2026-01-07T01:00:00.000Z", "open": 0},
            {"project": "queued", "every_hours": 24, "last_done_at": "2026-01-07T01:00:00.000Z", "open": 1},
            {"project": "new", "every_hours": 24, "last_done_at": null, "project_created_at": "2026-01-10T00:00:00.000Z", "open": 0},
        ]);
        let a = decide(&m);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].action, "trigger_backup");
        assert_eq!(a[0].params["project"], "late");
        let mut m = base();
        m["errors"] = json!({"window_minutes": 10, "calls": 50, "failed": 20, "rate": 0.4});
        let a = decide(&m);
        assert_eq!(a[0].action, "raise_alert");
        assert_eq!(a[0].params["about"], "error_rate");
        m["errors"] = json!({"window_minutes": 10, "calls": 5, "failed": 5, "rate": 1.0});
        assert_eq!(decide(&m), vec![], "too few calls to judge");
    }

    #[test]
    fn the_rules_use_only_the_six_actions() {
        let mut m = base();
        m["asked"]["pause"]["app"] = json!(true);
        m["asked"]["ephemeral_containers"] = json!({"agent": 1});
        m["budgets"] =
            json!([{"project": "p", "fraction": 0.9}, {"project": "q", "fraction": 2.0}]);
        m["containers"] = json!([{"name": "x", "workload": "x", "healthy": false}]);
        m["backups"] = json!([{"project": "p", "every_hours": 1, "last_done_at": "2026-01-01T00:00:00Z", "open": 0}]);
        m["errors"] = json!({"calls": 100, "rate": 0.9});
        let a = decide(&m);
        let mut kinds: Vec<&str> = a.iter().map(|a| a.action).collect();
        kinds.sort();
        kinds.dedup();
        let mut six = kodehub_store::ops::ACTIONS.to_vec();
        six.sort();
        assert_eq!(kinds, six);
    }

    #[test]
    fn a_pod_is_seen_as_health_metadata_only() {
        let now = at(&json!("2026-01-10T12:00:00Z")).unwrap();
        let pod = json!({
            "metadata": {"name": "core-storage-0", "labels": {"app": "core-storage", "kodehub/layer": "core"},
                         "annotations": {"note": "not passed on"}},
            "spec": {"containers": [{"env": [{"name": "SECRET", "value": "s3cr3t"}]}]},
            "status": {"phase": "Running",
                       "conditions": [{"type": "Ready", "status": "False", "lastTransitionTime": "2026-01-10T11:00:00Z"}],
                       "containerStatuses": [{"ready": false, "restartCount": 7,
                                              "state": {"waiting": {"reason": "CrashLoopBackOff", "message": "back-off"}}}]},
        });
        let c = pod_metadata(&pod, now);
        assert_eq!(c["healthy"], false);
        assert_eq!(c["restarts"], 7);
        assert_eq!(c["workload"], "core-storage");
        let text = c.to_string();
        assert!(
            !text.contains("s3cr3t") && !text.contains("not passed on"),
            "{text}"
        );
        // a finished job's pod is not a service to restart
        let job = json!({"metadata": {"name": "j", "labels": {"job-name": "j"}},
                         "status": {"phase": "Failed", "containerStatuses": [{"ready": false, "restartCount": 0}]}});
        assert_eq!(pod_metadata(&job, now)["healthy"], true);
    }
}
