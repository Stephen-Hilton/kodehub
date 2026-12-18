//! The orchestration agent's side of the store (build spec O-2, O-12) and what the installation
//! itself runs (A6, F-1).
//!
//! The orchestration agent tends the cluster. It is deterministic rules, and it acts only
//! through the six actions of O-12, each of which is written to `ops_actions`:
//!
//! | action              | what it does here                                                  |
//! | ------------------- | ------------------------------------------------------------------ |
//! | `scale_containers`  | sets how many ephemeral containers of a type may run at one time   |
//! | `adjust_caps`       | sets agent concurrency caps (never above the human hard limit)     |
//! | `restart_container` | restarts one unhealthy container (done by the cluster runtime)     |
//! | `set_claiming`      | pauses or resumes claiming new work, for the hub or one project    |
//! | `trigger_backup`    | queues a backup                                                    |
//! | `raise_alert`       | leaves a notice for people                                         |
//!
//! Most are driven by settings: a person changes `pause_all_work` or `ephemeral_containers` in
//! the web application, the agent sees the difference between what is asked for and what is in
//! effect, and acts. What is in effect lives in `meta/ops` and is what the claim paths read.
//!
//! What the agent may see is `ops_metrics`: counts, ages, rates and names of containers and
//! projects. No code, no diff, no prompt, no document, no test output.

use std::collections::BTreeMap;

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::identity::{AuthVia, Principal, UserKind};
use crate::queue::{AGENT_TYPES, WORK_ITEMS};
use crate::{Result, Store, StoreError};

/// The log of the orchestration agent's actions (a system collection).
pub const OPS_ACTIONS: &str = "ops_actions";
/// The identity of the orchestration agent.
pub const ORCHESTRATION_AGENT: &str = "orchestration-agent";
/// The six actions of O-12. Nothing else.
pub const ACTIONS: [&str; 6] = [
    "scale_containers",
    "adjust_caps",
    "restart_container",
    "set_claiming",
    "trigger_backup",
    "raise_alert",
];
/// The types of ephemeral container the agent scales.
pub const CONTAINER_KINDS: [&str; 3] = ["build", "test", "agent"];
/// The roles of the Agents module (A6), as agent types.
pub const AGENT_ROLES: [&str; 9] = [
    "planning",
    "architect",
    "coding",
    "test_author",
    "test_review",
    "design",
    "documentation",
    "review",
    "security",
];

/// The principal of the orchestration agent: an internal identity that is no person's and no
/// project's.
pub fn orchestration_principal() -> Principal {
    Principal {
        user: ORCHESTRATION_AGENT.into(),
        kind: UserKind::Agent,
        acts_for: None,
        via: AuthVia::Internal,
        scope: None,
        is_admin: false,
        display_name: "the orchestration agent".into(),
        token_id: None,
        session: None,
    }
}

/// True for the orchestration agent.
pub fn is_orchestration_agent(p: &Principal) -> bool {
    p.kind == UserKind::Agent
        && p.via == AuthVia::Internal
        && p.user == ORCHESTRATION_AGENT
        && p.token_id.is_none()
}

/// What the installation itself runs for a project (A6): its own test runs, its own compile
/// and deploy, and which agent roles. The default is everything (Local; Hosted, everything).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubRuns {
    pub testing: bool,
    pub build_release: bool,
    /// `None` = every role.
    pub agent_roles: Option<Vec<String>>,
}

impl HubRuns {
    pub fn everything() -> Self {
        HubRuns {
            testing: true,
            build_release: true,
            agent_roles: None,
        }
    }

    pub fn from_value(v: &Value) -> Self {
        HubRuns {
            testing: v["testing"].as_bool().unwrap_or(true),
            build_release: v["build_release"].as_bool().unwrap_or(true),
            agent_roles: v["agent_roles"].as_array().map(|a| {
                a.iter()
                    .filter_map(|r| r.as_str().map(str::to_string))
                    .collect()
            }),
        }
    }

    /// True when the installation's own agents do work of this agent type. The `import`
    /// agent and a project's own `custom:` types go with the planning role: they exist only
    /// where Kodehub's agents plan the project.
    pub fn runs_agent(&self, agent_type: &str) -> bool {
        let Some(roles) = &self.agent_roles else {
            return true;
        };
        let role = if agent_type == "import" || agent_type.starts_with("custom:") {
            "planning"
        } else {
            agent_type
        };
        roles.iter().any(|r| r == role)
    }
}

/// Check a `hub_runs` setting value.
pub fn check_hub_runs(v: &Value) -> std::result::Result<(), String> {
    let Some(m) = v.as_object() else {
        return Err("must be {testing, build_release, agent_roles}".into());
    };
    for (k, x) in m {
        match k.as_str() {
            "testing" | "build_release" if x.is_boolean() => {}
            "agent_roles" if x.is_null() => {}
            "agent_roles" => {
                let Some(a) = x.as_array() else {
                    return Err("agent_roles must be a list of roles, or null for all".into());
                };
                for r in a {
                    match r.as_str() {
                        Some(r) if AGENT_ROLES.contains(&r) => {}
                        _ => {
                            return Err(format!(
                                "`{r}` is not an agent role (one of {})",
                                AGENT_ROLES.join(", ")
                            ))
                        }
                    }
                }
            }
            "testing" | "build_release" => return Err(format!("`{k}` must be true or false")),
            other => return Err(format!("unknown part `{other}`")),
        }
    }
    Ok(())
}

/// Check an `ephemeral_containers` setting value: a limit per container type, null = none.
pub fn check_container_limits(v: &Value) -> std::result::Result<(), String> {
    let Some(m) = v.as_object() else {
        return Err("must map container types (build, test, agent) to a limit or null".into());
    };
    for (k, x) in m {
        if !CONTAINER_KINDS.contains(&k.as_str()) {
            return Err(format!(
                "unknown container type `{k}` (one of build, test, agent)"
            ));
        }
        if !(x.is_null() || x.as_u64().is_some()) {
            return Err(format!(
                "`{k}` must be a whole number of containers, or null for no limit"
            ));
        }
    }
    Ok(())
}

/// The container type a kind of queued work needs, when it needs one of the installation's.
pub fn container_kind_of(agent_type: &str) -> Option<&'static str> {
    if agent_type == "test_run" {
        Some("test")
    } else if agent_type == "build" {
        Some("build")
    } else if AGENT_TYPES.contains(&agent_type) || agent_type.starts_with("custom:") {
        Some("agent")
    } else {
        None
    }
}

fn ops_key() -> &'static str {
    "ops"
}

impl Store {
    /// What is in effect: `{paused: {<scope>: {since, reason}}, container_limits: {…}}`.
    pub async fn ops_state(&self) -> Result<Value> {
        Ok(self
            .g_get(crate::schema::META, ops_key())
            .await?
            .unwrap_or_else(|| json!({"paused": {}, "container_limits": {}})))
    }

    async fn put_ops_state(&self, patch: Value) -> Result<()> {
        if self.g_get(crate::schema::META, ops_key()).await?.is_none() {
            self.g_insert(
                crate::schema::META,
                &json!({"_key": ops_key(), "paused": {}, "container_limits": {}}),
            )
            .await?;
        }
        self.g_aql(
            "UPDATE @k WITH @p IN @@m OPTIONS {mergeObjects: false}",
            json!({"@m": crate::schema::META, "k": ops_key(), "p": patch}),
        )
        .await?;
        Ok(())
    }

    /// Why a project claims no new work right now, if it does not: the orchestration agent
    /// paused claiming (a person asked for it in the settings), or the project is at its
    /// budget (F-5). Work already claimed is not touched: running agents finish.
    pub async fn claims_stopped(&self, project: &str) -> Result<Option<String>> {
        let state = self.ops_state().await?;
        if !state["paused"]["app"].is_null() {
            return Ok(Some(
                "all work is paused on this hub (the setting `pause all work`): no new work is claimed"
                    .into(),
            ));
        }
        if !state["paused"][format!("project:{project}")].is_null() {
            return Ok(Some(
                "work is paused for this project (the setting `pause all work`): no new work is claimed"
                    .into(),
            ));
        }
        if self.project_at_budget(project).await.unwrap_or(false) {
            return Ok(Some(
                "the project is at its budget: no new work is claimed".into(),
            ));
        }
        Ok(None)
    }

    /// What the installation itself runs for a project (the `hub_runs` setting).
    pub async fn hub_runs(&self, project: &str) -> Result<HubRuns> {
        Ok(HubRuns::from_value(
            &self.setting(project, "hub_runs").await?,
        ))
    }

    /// The limit on ephemeral containers of one type, when the agent has set one.
    pub fn container_limit(state: &Value, kind: &str) -> Option<u64> {
        state["container_limits"][kind].as_u64()
    }

    /// Operational metadata, and nothing else: what the orchestration agent sees (O-2).
    /// `containers` is filled in by the caller from the cluster runtime.
    pub async fn ops_metrics(&self) -> Result<Value> {
        let now = chrono::Utc::now();
        let iso = |t: chrono::DateTime<chrono::Utc>| {
            t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        let queue = self
            .g_aql(
                "FOR w IN @@w FILTER w.state IN ['queued', 'claimed', 'blocked']
                   COLLECT state = w.state, type = w.agent_type WITH COUNT INTO n
                   RETURN {state, type, n}",
                json!({"@w": WORK_ITEMS}),
            )
            .await?;
        let count = |state: &str| -> u64 {
            queue
                .iter()
                .filter(|r| r["state"] == state)
                .filter_map(|r| r["n"].as_u64())
                .sum()
        };
        let one = |rows: Vec<Value>| rows.first().and_then(Value::as_u64).unwrap_or(0);
        let locks = one(self
            .g_aql(
                "RETURN LENGTH(FOR l IN @@l FILTER l.lease_expires > @now RETURN 1)",
                json!({"@l": crate::workflow::LOCKS, "now": iso(now)}),
            )
            .await?);
        let sessions = one(self
            .g_aql(
                "RETURN LENGTH(FOR s IN @@s FILTER s.lease_expires > @now AND s.ended_at == null RETURN 1)",
                json!({"@s": crate::workflow::AGENT_SESSIONS, "now": iso(now)}),
            )
            .await?);
        let claims = one(self
            .g_aql(
                "RETURN LENGTH(FOR w IN @@w FILTER w.state == 'claimed' AND w.lease_expires > @now RETURN 1)",
                json!({"@w": WORK_ITEMS, "now": iso(now)}),
            )
            .await?);
        // error rate: calls the hub answered with a server error, over the last ten minutes
        let window = 10;
        let since = iso(now - chrono::Duration::minutes(window));
        let calls = self
            .g_aql(
                "LET rows = (FOR a IN @@a FILTER a.at >= @since RETURN a.status)
                 RETURN {calls: LENGTH(rows), failed: LENGTH(rows[* FILTER CURRENT >= 500])}",
                json!({"@a": crate::audit::AUDIT, "since": since}),
            )
            .await?
            .into_iter()
            .next()
            .unwrap_or_else(|| json!({"calls": 0, "failed": 0}));
        let (n, failed) = (
            calls["calls"].as_u64().unwrap_or(0),
            calls["failed"].as_u64().unwrap_or(0),
        );
        // per project: what is asked for and how far the budget is used
        let app = self.scope_settings("app").await?;
        let mut pause_projects = Vec::new();
        let mut budgets = Vec::new();
        let mut backups = Vec::new();
        let projects = self
            .g_aql(
                "FOR p IN @@p RETURN p._key",
                json!({"@p": crate::schema::PROJECTS}),
            )
            .await?;
        for p in projects.iter().filter_map(Value::as_str) {
            let Ok(r) = self.resolve_settings(p, None).await else {
                continue;
            };
            let get = |k: &str| r.get(k).map(|v| v["value"].clone()).unwrap_or(Value::Null);
            // paused for this project when set below the installation (its own scope or
            // its owner's); the installation-wide pause is `asked.pause.app`
            let below_app = r
                .get("pause_all_work")
                .is_some_and(|v| v["source"] != "app" && v["source"] != "default");
            if get("pause_all_work") == true && below_app {
                pause_projects.push(p.to_string());
            }
            if let Some(budget) = get("budget_usd").as_f64() {
                let spent = self.project_spend(p).await?["cost_usd"]
                    .as_f64()
                    .unwrap_or(0.0);
                let caps_set_by_agent = self
                    .scope_settings_raw(&format!("project:{p}"), "agent_caps")
                    .await?
                    .is_some_and(|s| s["system"] == true);
                budgets.push(json!({
                    "project": p, "budget_usd": budget, "spent_usd": spent,
                    "fraction": if budget > 0.0 { spent / budget } else { 1.0 },
                    "caps_lowered": caps_set_by_agent,
                }));
            }
            let hours = get("db_backup_hours").as_f64().unwrap_or(24.0);
            if hours > 0.0 {
                let last = self
                    .g_aql(
                        "FOR w IN @@w FILTER w.project == @p AND w.agent_type == 'backup'
                           COLLECT AGGREGATE done = MAX(w.state == 'done' ? w.done_at : null),
                                             open = SUM(w.state IN ['queued', 'claimed'] ? 1 : 0),
                                             first = MIN(w.created_at)
                           RETURN {done, open, first}",
                        json!({"@w": WORK_ITEMS, "p": p}),
                    )
                    .await?
                    .into_iter()
                    .next()
                    .unwrap_or(Value::Null);
                let created = self
                    .g_get(crate::schema::PROJECTS, p)
                    .await?
                    .and_then(|d| d["created_at"].as_str().map(str::to_string));
                backups.push(json!({
                    "project": p, "every_hours": hours, "last_done_at": last["done"],
                    "open": last["open"].as_u64().unwrap_or(0), "project_created_at": created,
                }));
            }
        }
        let recent = self
            .g_aql(
                "FOR a IN @@a FILTER a.at >= @since SORT a.at DESC LIMIT 500
                   RETURN {at: a.at, action: a.action, params: a.params, ok: a.ok}",
                json!({"@a": OPS_ACTIONS, "since": iso(now - chrono::Duration::hours(24))}),
            )
            .await?;
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        let load1 = std::fs::read_to_string("/proc/loadavg").ok().and_then(|l| {
            l.split_whitespace()
                .next()
                .and_then(|x| x.parse::<f64>().ok())
        });
        Ok(json!({
            "at": iso(now),
            "containers": [],
            "resources": {"cpus": cpus, "load1": load1},
            "queue": {"by_state_and_type": queue, "queued": count("queued"),
                      "claimed": count("claimed"), "blocked": count("blocked")},
            "locks": locks,
            "leases": {"agent_sessions": sessions, "claims": claims},
            "errors": {"window_minutes": window, "calls": n, "failed": failed,
                       "rate": if n > 0 { failed as f64 / n as f64 } else { 0.0 }},
            "backups": backups,
            "budgets": budgets,
            "asked": {
                "pause": {"app": app.get("pause_all_work") == Some(&json!(true)),
                          "projects": pause_projects},
                "ephemeral_containers": app.get("ephemeral_containers").cloned()
                    .unwrap_or_else(|| json!({})),
                "agent_caps": app.get("agent_caps").cloned(),
                "agent_caps_hard_limit": app.get("agent_caps_hard_limit").cloned(),
            },
            "in_effect": self.ops_state().await?,
            "recent_actions": recent,
        }))
    }

    /// One stored setting row, with who set it.
    pub(crate) async fn scope_settings_raw(&self, scope: &str, key: &str) -> Result<Option<Value>> {
        Ok(self
            .g_aql(
                "FOR s IN @@s FILTER s.scope == @scope AND s.key == @key RETURN s",
                json!({"@s": crate::settings::SETTINGS, "scope": scope, "key": key}),
            )
            .await?
            .into_iter()
            .next())
    }

    /// Carry out one action of the orchestration agent and write it to the log. The
    /// `restart_container` action is carried out by the caller (it owns the cluster runtime)
    /// and logged with `log_ops_action`. An action outside the six is refused.
    pub async fn ops_act(&self, action: &str, params: &Value) -> Result<Value> {
        if !ACTIONS.contains(&action) {
            return Err(StoreError::Invalid(format!(
                "`{action}` is not an action of the orchestration agent (one of {})",
                ACTIONS.join(", ")
            )));
        }
        let done = match action {
            "scale_containers" => self.ops_scale(params).await,
            "adjust_caps" => self.ops_adjust_caps(params).await,
            "set_claiming" => self.ops_set_claiming(params).await,
            "trigger_backup" => self.ops_trigger_backup(params).await,
            "raise_alert" => self.ops_alert(params).await,
            _ => Err(StoreError::Invalid(
                "restart_container is carried out by the cluster runtime".into(),
            )),
        };
        match done {
            Ok(result) => self.log_ops_action(action, params, true, result).await,
            Err(e) => {
                self.log_ops_action(action, params, false, json!({"error": e.to_string()}))
                    .await?;
                Err(e)
            }
        }
    }

    /// Every action is logged (O-12), done or failed.
    pub async fn log_ops_action(
        &self,
        action: &str,
        params: &Value,
        ok: bool,
        result: Value,
    ) -> Result<Value> {
        let doc = json!({
            "_key": crate::new_key("op"), "at": now_iso(), "action": action, "params": params,
            "ok": ok, "result": result, "by": format!("internal/{ORCHESTRATION_AGENT}"),
        });
        self.g_insert(OPS_ACTIONS, &doc).await?;
        Ok(doc)
    }

    /// The log, newest first.
    pub async fn ops_actions(&self, limit: usize) -> Result<Vec<Value>> {
        self.g_aql(
            "FOR a IN @@a SORT a.at DESC LIMIT @l RETURN UNSET(a, '_rev', '_id')",
            json!({"@a": OPS_ACTIONS, "l": limit.clamp(1, 1000)}),
        )
        .await
    }

    async fn ops_scale(&self, p: &Value) -> Result<Value> {
        let kind = p["type"].as_str().unwrap_or("");
        if !CONTAINER_KINDS.contains(&kind) {
            return Err(StoreError::Invalid(format!(
                "scale_containers: `{kind}` is not a container type (build, test, agent)"
            )));
        }
        if !(p["limit"].is_null() || p["limit"].as_u64().is_some()) {
            return Err(StoreError::Invalid(
                "scale_containers: `limit` is a whole number, or null for no limit".into(),
            ));
        }
        let mut limits = self.ops_state().await?["container_limits"].clone();
        if !limits.is_object() {
            limits = json!({});
        }
        limits[kind] = p["limit"].clone();
        self.put_ops_state(json!({"container_limits": limits}))
            .await?;
        Ok(json!({"container_limits": limits}))
    }

    async fn ops_adjust_caps(&self, p: &Value) -> Result<Value> {
        let scope = p["scope"].as_str().unwrap_or("app");
        crate::settings::parse_scope(scope)?;
        // giving the caps back to what people set: only a row the agent wrote is removed
        if p["agent_caps"].is_null() {
            let row = self.scope_settings_raw(scope, "agent_caps").await?;
            if let Some(r) = row.filter(|r| r["system"] == true) {
                self.g_aql(
                    "REMOVE @k IN @@s",
                    json!({"@s": crate::settings::SETTINGS, "k": r["_key"]}),
                )
                .await?;
            }
            return Ok(json!({"scope": scope, "agent_caps": null}));
        }
        let Some(caps) = p["agent_caps"].as_object() else {
            return Err(StoreError::Invalid(
                "adjust_caps: `agent_caps` maps agent types to a number, or is null".into(),
            ));
        };
        // within the budget and the human limits: never above the hard limit a person set
        let hard = match scope.strip_prefix("project:") {
            Some(project) => self.setting(project, "agent_caps_hard_limit").await?,
            None => self
                .scope_settings("app")
                .await?
                .get("agent_caps_hard_limit")
                .cloned()
                .unwrap_or(Value::Null),
        };
        let mut out = serde_json::Map::new();
        for (k, v) in caps {
            let Some(n) = v.as_u64() else {
                return Err(StoreError::Invalid(format!(
                    "adjust_caps: the cap of `{k}` is a whole number"
                )));
            };
            out.insert(k.clone(), json!(hard.as_u64().map_or(n, |h| n.min(h))));
        }
        let caps = Value::Object(out);
        self.set_setting_system(
            scope,
            "agent_caps",
            caps.clone(),
            &format!("internal/{ORCHESTRATION_AGENT}"),
        )
        .await?;
        Ok(json!({"scope": scope, "agent_caps": caps}))
    }

    async fn ops_set_claiming(&self, p: &Value) -> Result<Value> {
        let scope = p["scope"].as_str().unwrap_or("app");
        crate::settings::parse_scope(scope)?;
        if !(scope == "app" || scope.starts_with("project:")) {
            return Err(StoreError::Invalid(
                "set_claiming: the scope is `app` or `project:<id>`".into(),
            ));
        }
        let mut paused: BTreeMap<String, Value> =
            serde_json::from_value(self.ops_state().await?["paused"].clone()).unwrap_or_default();
        match p["claiming"].as_str() {
            Some("paused") => {
                paused.entry(scope.to_string()).or_insert_with(
                    || json!({"since": now_iso(), "reason": p["reason"].as_str().unwrap_or("")}),
                );
            }
            Some("resumed") => {
                paused.remove(scope);
            }
            _ => {
                return Err(StoreError::Invalid(
                    "set_claiming: `claiming` is `paused` or `resumed`".into(),
                ))
            }
        }
        self.put_ops_state(json!({"paused": paused})).await?;
        Ok(json!({"paused": paused}))
    }

    async fn ops_trigger_backup(&self, p: &Value) -> Result<Value> {
        let project = p["project"].as_str().unwrap_or("");
        if !self.project_registered(project).await? {
            return Err(StoreError::Invalid(format!(
                "trigger_backup: `{project}` is not a project"
            )));
        }
        let open = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.agent_type == 'backup'
                   AND w.state IN ['queued', 'claimed'] LIMIT 1 RETURN w._key",
                json!({"@w": WORK_ITEMS, "p": project}),
            )
            .await?;
        if let Some(k) = open.first() {
            return Ok(json!({"work_item": k, "already_queued": true}));
        }
        let w = self
            .enqueue(&crate::queue::NewWorkItem {
                project: project.into(),
                agent_type: "backup".into(),
                kind: "backup".into(),
                target: Some(crate::c4::project_node_of(project)),
                priority: crate::queue::PRIORITY_LOW,
                requested_by: Some(format!("internal/{ORCHESTRATION_AGENT}")),
                ..Default::default()
            })
            .await?;
        Ok(json!({"work_item": w["_key"]}))
    }

    async fn ops_alert(&self, p: &Value) -> Result<Value> {
        let message = p["message"].as_str().unwrap_or("").trim();
        if message.is_empty() {
            return Err(StoreError::Invalid(
                "raise_alert: an alert says what is wrong (`message`)".into(),
            ));
        }
        // a notice for the people of the project it is about, or of the installation
        let project = p["project"].as_str().unwrap_or("");
        let n = self
            .notify(
                project,
                "ops_alert",
                message,
                json!({"about": p["about"], "severity": p["severity"].as_str().unwrap_or("warning"),
                       "by": format!("internal/{ORCHESTRATION_AGENT}")}),
            )
            .await?;
        Ok(json!({"notification": n["_key"]}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_the_six_actions_of_o12() {
        assert_eq!(
            ACTIONS,
            [
                "scale_containers",
                "adjust_caps",
                "restart_container",
                "set_claiming",
                "trigger_backup",
                "raise_alert"
            ]
        );
    }

    #[test]
    fn the_orchestration_agent_is_nobody_else() {
        let p = orchestration_principal();
        assert!(is_orchestration_agent(&p));
        assert!(!p.is_human() && !p.is_admin && !p.is_remote_agent());
        assert!(!crate::workers::is_core_worker(&p));
        assert!(!is_orchestration_agent(
            &crate::workers::core_worker_principal()
        ));
        // a token for an agent that happens to carry the name is not it
        let mut named = p.clone();
        named.token_id = Some("t".into());
        assert!(!is_orchestration_agent(&named));
    }

    #[test]
    fn what_the_installation_runs() {
        let all = HubRuns::everything();
        assert_eq!(HubRuns::from_value(&Value::Null), all);
        assert!(all.runs_agent("coding") && all.runs_agent("custom:policy"));
        let some = HubRuns::from_value(
            &json!({"testing": false, "build_release": true, "agent_roles": ["review", "planning"]}),
        );
        assert!(!some.testing && some.build_release);
        assert!(some.runs_agent("review") && some.runs_agent("planning"));
        assert!(some.runs_agent("import") && some.runs_agent("custom:policy"));
        assert!(!some.runs_agent("coding") && !some.runs_agent("documentation"));
        let none = HubRuns::from_value(&json!({"agent_roles": []}));
        assert!(!none.runs_agent("coding") && !none.runs_agent("import"));

        assert!(check_hub_runs(&json!({"testing": true, "agent_roles": ["coding"]})).is_ok());
        assert!(check_hub_runs(&json!({"agent_roles": null})).is_ok());
        assert!(check_hub_runs(&json!({"agent_roles": ["sysadmin"]})).is_err());
        assert!(check_hub_runs(&json!({"testing": "yes"})).is_err());
        assert!(check_hub_runs(&json!({"marketplace": true})).is_err());
        assert!(check_hub_runs(&json!("everything")).is_err());
    }

    #[test]
    fn container_limits() {
        assert!(check_container_limits(&json!({"build": 2, "test": null, "agent": 0})).is_ok());
        assert!(check_container_limits(&json!({"gpu": 1})).is_err());
        assert!(check_container_limits(&json!({"agent": -1})).is_err());
        assert!(check_container_limits(&json!(3)).is_err());
        let st = json!({"container_limits": {"build": 2, "test": 5, "agent": null}});
        assert_eq!(Store::container_limit(&st, "test"), Some(5));
        assert_eq!(Store::container_limit(&st, "build"), Some(2));
        assert_eq!(Store::container_limit(&st, "agent"), None);
        assert_eq!(container_kind_of("build"), Some("build"));
        assert_eq!(container_kind_of("test_run"), Some("test"));
        assert_eq!(container_kind_of("coding"), Some("agent"));
        assert_eq!(container_kind_of("custom:x"), Some("agent"));
        assert_eq!(container_kind_of("backup"), None);
    }
}
