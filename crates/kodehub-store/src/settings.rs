//! Layered settings (spec §11.2–11.3).
//!
//! One set of settings applies at several scopes; the lowest scope wins:
//!
//! - user-owned project: application default → app override → owner user → project
//! - org-owned project:  application default → app override → org → project
//!   (an org's undefined setting falls through to the app default, never to contributing users)
//!
//! Per-actor settings (credentials are handled the same way in `credentials.rs`) come from the
//! acting user. Who may change a scope is governed by roles: the system admin for `app`, the user
//! for `user:<u>`, org admins for `org:<o>`, project admins for `project:<p>`.

use std::collections::BTreeMap;

use kodehub_core::model::now_iso;
use reqwest::Method;
use serde_json::{json, Value};

use crate::identity::{Owner, Permission, Principal};
use crate::{Result, Store, StoreError};

pub const SETTINGS: &str = "settings";

/// A known setting: key, application default, per-actor flag, description.
pub struct SettingDef {
    pub key: &'static str,
    pub default: fn() -> Value,
    pub per_actor: bool,
    pub description: &'static str,
}

/// Every setting the system knows, with its deliberately conservative default.
pub fn registry() -> Vec<SettingDef> {
    vec![
        SettingDef {
            key: "retry_limit",
            default: || json!(3),
            per_actor: false,
            description: "Rework cycles before a work item escalates to an architect agent.",
        },
        SettingDef {
            key: "blind_review",
            default: || json!(true),
            per_actor: false,
            description: "Require a passing blind review before a proposal promotes.",
        },
        SettingDef {
            key: "test_cadence",
            default: || {
                json!({"code": "on_landing", "component_hours": 2, "container_hours": 4,
                       "context_hours": 12, "project_hours": 24})
            },
            per_actor: false,
            description:
                "How often each C4 level is retested, in hours. A level between code and the project can be \"off\" (no timer for it). The daily project run is always kept.",
        },
        SettingDef {
            key: "test_node_schedules",
            default: || json!({}),
            per_actor: false,
            description: "A test timer for one node, over its level's cadence: {node id: hours, or \"off\"}. The node ids are project, contexts/…, containers/…, components/…, code/…. The daily project run is always kept.",
        },
        SettingDef {
            key: "test_on_update",
            default: || json!({}),
            per_actor: false,
            description: "Test a node every time something in it is updated: {node id: true or false}. Code is tested when it lands unless set to false here.",
        },
        SettingDef {
            key: "test_parent_runs_count",
            default: || json!(true),
            per_actor: false,
            description: "A passing test run of a node also counts for every node inside it: their next scheduled run is counted from it, so a child is not tested again just after its parent.",
        },
        SettingDef {
            key: "test_budget_pct",
            default: || json!(30),
            per_actor: false,
            description:
                "Largest share of cluster capacity tests may use (the daily run is exempt).",
        },
        SettingDef {
            key: "test_levels_up",
            default: || json!(1),
            per_actor: false,
            description: "How many C4 levels above a changed node formal tests run.",
        },
        SettingDef {
            key: "agent_caps",
            default: || {
                json!({"coding": 3, "test_author": 2, "test_review": 1, "review": 2, "planning": 2,
                       "architect": 1, "import": 1, "design": 1, "security": 1,
                       "documentation": 1})
            },
            per_actor: false,
            description: "Concurrency cap per agent type (the orchestration agent lowers these when a budget is nearly spent).",
        },
        SettingDef {
            key: "embedding",
            default: || json!({"provider": "local"}),
            per_actor: false,
            description: "The embedding model used to find templates by idea (D-184): local (Kodehub's own nomic-embed-text v1.5, the default) or openai_compatible {base_url, model, dimensions}, whose API key is a credential of provider `embedding`.",
        },
        SettingDef {
            key: "agent_caps_hard_limit",
            default: || json!(null),
            per_actor: false,
            description: "Human hard limit on agents of any type (null = no limit).",
        },
        SettingDef {
            key: "overlap_absorb_threshold",
            default: || json!(0.6),
            per_actor: false,
            description:
                "Jaccard overlap of two intents above which one work item absorbs the other.",
        },
        SettingDef {
            key: "negotiation_rounds",
            default: || json!(2),
            per_actor: false,
            description: "Negotiation rounds before the default applies: the higher-priority work item goes first (1 or 2).",
        },
        SettingDef {
            key: "rollback_mode",
            default: || json!("flag"),
            per_actor: false,
            description: "What a rollback of an agent's work does with the changes that depend on it: flag (keep them, flag and retest) or revert (put them back too).",
        },
        SettingDef {
            key: "agent_rate_limit",
            default: || json!(600),
            per_actor: false,
            description: "Calls one agent may make per minute (0 = no limit).",
        },
        SettingDef {
            key: "agent_write_quota",
            default: || json!(2000),
            per_actor: false,
            description: "Writes one agent may make per hour (0 = no limit).",
        },
        SettingDef {
            key: "circuit_breaker_failures",
            default: || json!(3),
            per_actor: false,
            description: "Failed test rounds of an agent's changes, inside the window, at which the agent is suspended and its recent changes rolled back (0 = never).",
        },
        SettingDef {
            key: "circuit_breaker_window_minutes",
            default: || json!(60),
            per_actor: false,
            description: "The window, in minutes, in which the circuit breaker counts an agent's failed test rounds.",
        },
        SettingDef {
            key: "required_worker",
            default: || json!(""),
            per_actor: false,
            description: "A designated worker or CI identity (its name, or remote_agents/<key>): a release is promoted only when every test in it has a passing result from that worker (empty = any).",
        },
        SettingDef {
            key: "backup_destination",
            default: || json!({"kind": "storage"}),
            per_actor: false,
            description: "Where scheduled backups go (app scope only): {kind: storage} keeps each project's graph in the object store; {kind: folder, path} or {kind: s3, endpoint, bucket, prefix, region, access_key, secret_key} takes a dump of the whole hub.",
        },
        SettingDef {
            key: "parent_ready_requires_children",
            default: || json!(true),
            per_actor: false,
            description:
                "A parent node is not ready for test while a child is planned or in build.",
        },
        SettingDef {
            key: "budget_usd",
            default: || json!(null),
            per_actor: false,
            description: "Model spend budget per project (null = unlimited).",
        },
        SettingDef {
            key: "environments",
            default: || {
                json!([
                    {"name": "dev", "from": []},
                    {"name": "test", "from": [{"from": "dev", "checks": ["build"]}]},
                    {"name": "qa", "from": [{"from": "test", "checks": ["tests"]}]},
                    {"name": "preprod", "from": [{"from": "qa", "checks": ["smoke"]}]},
                    {"name": "prod", "requires_human_approval": true,
                     "from": [{"from": "preprod", "checks": ["smoke"]}]},
                ])
            },
            per_actor: false,
            description: "Environments, and groups of them (D-190): what each is promoted from and with which checks, a group's order and what must succeed in it, and the scripts that deploy. Any names.",
        },
        SettingDef {
            key: "lease_secs",
            default: || json!(900),
            per_actor: false,
            description: "Lease length for claimed work items and schedules.",
        },
        SettingDef {
            key: "agent_heartbeat_secs",
            default: || json!(30),
            per_actor: false,
            description: "How often the Kodehub CLI sends the heartbeat of an agent it wraps, in seconds. A claim or lock held by that agent ends after three missed heartbeats (90 seconds by default).",
        },
        SettingDef {
            key: "agent_backend",
            default: || json!("claude_code"),
            per_actor: false,
            description: "Agent runtime: `claude_code`, `api` or `recorded`.",
        },
        SettingDef {
            key: "session_ttl_hours",
            default: || json!(168),
            per_actor: true,
            description: "How long a sign-in session lasts.",
        },
        SettingDef {
            key: "token_max_lifetime_days",
            default: || json!(90),
            per_actor: true,
            description: "Longest lifetime of a personal access token.",
        },
        SettingDef {
            key: "kickoff",
            default: || json!(false),
            per_actor: false,
            description: "Creating a project starts the kickoff chain at once (architect → planning → tests → code). Off by default: you start the build yourself.",
        },
        SettingDef {
            key: "use_case_check",
            default: || json!(true),
            per_actor: false,
            description: "An architect agent checks a use case against the live ones before it goes live.",
        },
        SettingDef {
            key: "agent_model",
            default: || json!("claude-sonnet-5-5"),
            per_actor: false,
            description: "Model for agents (per-type overrides in agent types).",
        },
        SettingDef {
            key: "agent_prompts",
            default: || json!({}),
            per_actor: false,
            description: "What this layer changes in the start-up prompt of each built-in agent type: {type: {mode: \"wrap\", prefix, suffix} | {mode: \"adjust\", edits: [{find, replace}]} | {mode: \"replace\", text}}. The layers build on each other: Kodehub, hub, owner, project. The value resolved here is the most specific layer's alone; GET /api/scopes/{scope}/agent-types/{name} gives the whole prompt.",
        },
        SettingDef {
            key: "agent_defaults",
            default: || json!({}),
            per_actor: false,
            description: "The model, backend and login of each built-in agent type for every project of an owner or this hub: {type: {model, backend, credential}}. The most specific layer that sets one wins; a project sets its own on the agent type.",
        },
        SettingDef {
            key: "agent_compute",
            default: || json!({}),
            per_actor: false,
            description: "Compute for the agents this installation runs, per agent type: a level (`small`, `medium`, `large`, `xlarge`) or exact amounts (`{\"cpu\": \"2\", \"memory\": \"4Gi\"}`). The key `default` applies to every type with none of its own. Empty: the small default.",
        },
        SettingDef {
            key: "documentation_depth",
            default: || json!("components"),
            per_actor: false,
            description: "How deep documents go: `contexts`, `containers`, `components` (every context, container and component gets a document; code nodes do not) or `code`.",
        },
        SettingDef {
            key: "documentation_model",
            default: || json!("claude-haiku-5-5"),
            per_actor: false,
            description: "Model for the documentation agent: a lightweight, cheap one (it reads one node at a time).",
        },
        SettingDef {
            key: "pause_all_work",
            default: || json!(false),
            per_actor: false,
            description: "Pause all work: no new work is claimed, by any agent or worker, until this is cleared. Work already claimed finishes. The orchestration agent sees the change and acts on it.",
        },
        SettingDef {
            key: "ephemeral_containers",
            default: || json!({}),
            per_actor: false,
            description: "How many of the installation's own ephemeral containers may run at one time, by type: {build, test, agent} (a missing or null type has no limit). Set for the whole installation; the orchestration agent applies it.",
        },
        SettingDef {
            key: "hub_runs",
            default: || json!({"testing": true, "build_release": true, "agent_roles": null}),
            per_actor: false,
            description: "What this installation itself runs for a project: its own test runs (testing), its own compile and deploy (build_release), and which agent roles (agent_roles: a list, or null for all). Whatever it does not run is done by the project's own workers and agents through the API.",
        },
        SettingDef {
            key: "db_backup_hours",
            default: || json!(24),
            per_actor: false,
            description: "How often each project's graph is backed up into storage (0 = never).",
        },
        SettingDef {
            key: "source_inline_max_bytes",
            default: || json!(262144),
            per_actor: false,
            description: "A source body larger than this many bytes is kept in object storage, with only its hash and location in the graph (0 = always in the graph; at least 1024 otherwise).",
        },
        SettingDef {
            key: "git_sync_granularity",
            default: || json!(kodehub_core::gitsync::DEFAULT_GRANULARITY),
            per_actor: false,
            description: "How often the CLI syncs the project to Git, coarse to fine: `major_release`, `minor_release`, `release` (every release, patches included), `context`, `container` or `timer`. Nothing syncs before it is complete. Syncing on every change is not offered.",
        },
        SettingDef {
            key: "git_sync_timer_minutes",
            default: || json!(kodehub_core::gitsync::TIMER_STEP_MINUTES),
            per_actor: false,
            description: "The interval of the `timer` granularity, in 15-minute steps (15 is the minimum). Read only when the granularity is `timer`.",
        },
        SettingDef {
            key: "git_sync_remote",
            default: || json!(null),
            per_actor: false,
            description: "The Git repository the CLI syncs with: {repo_url, branch} (null = named on the CLI's command line). No credential: the CLI uses the Git credentials of the machine it runs on.",
        },
        SettingDef {
            key: "open_registration",
            default: || json!(true),
            per_actor: false,
            description: "Anyone may create an account (app scope only).",
        },
    ]
}

pub fn definition(key: &str) -> Option<SettingDef> {
    registry().into_iter().find(|d| d.key == key)
}

fn setting_key(scope: &str, key: &str) -> String {
    blake3::hash(format!("{scope}|{key}").as_bytes()).to_hex()[..32].to_string()
}

/// Parse and validate a scope string.
pub fn parse_scope(scope: &str) -> Result<(&str, &str)> {
    if scope == "app" {
        return Ok(("app", ""));
    }
    match scope.split_once(':') {
        Some((k @ ("user" | "org" | "project"), id)) if !id.is_empty() => Ok((k, id)),
        _ => Err(StoreError::Invalid(format!(
            "scope must be app, user:<id>, org:<id> or project:<id> (got `{scope}`)"
        ))),
    }
}

impl Store {
    async fn scope_values(&self, scope: &str) -> Result<BTreeMap<String, Value>> {
        let rows = self
            .g_aql(
                "FOR s IN @@s FILTER s.scope == @scope RETURN s",
                json!({"@s": SETTINGS, "scope": scope}),
            )
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| Some((r["key"].as_str()?.to_string(), r["value"].clone())))
            .collect())
    }

    /// The scope chain for a project, lowest last.
    pub async fn project_scope_chain(&self, project: &str) -> Result<Vec<String>> {
        let mut chain = vec!["app".to_string()];
        match self.project_owner(project).await? {
            Some(Owner::User(u)) => chain.push(format!("user:{u}")),
            Some(Owner::Org(o)) => chain.push(format!("org:{o}")),
            None => {}
        }
        chain.push(format!("project:{project}"));
        Ok(chain)
    }

    /// Resolve every setting for a chain of scopes: `{key: {value, source}}`.
    pub async fn resolve_chain(&self, chain: &[String]) -> Result<BTreeMap<String, Value>> {
        let mut out: BTreeMap<String, Value> = registry()
            .into_iter()
            .map(|d| {
                (
                    d.key.to_string(),
                    json!({"value": (d.default)(), "source": "default", "description": d.description}),
                )
            })
            .collect();
        for scope in chain {
            for (k, v) in self.scope_values(scope).await? {
                if let Some(slot) = out.get_mut(&k) {
                    slot["value"] = v;
                    slot["source"] = json!(scope);
                }
            }
        }
        Ok(out)
    }

    /// Resolved settings for a project, with per-actor settings taken from `actor`.
    pub async fn resolve_settings(
        &self,
        project: &str,
        actor: Option<&Principal>,
    ) -> Result<BTreeMap<String, Value>> {
        let mut out = self
            .resolve_chain(&self.project_scope_chain(project).await?)
            .await?;
        if let Some(a) = actor {
            let per_actor = self
                .resolve_chain(&["app".to_string(), format!("user:{}", human_of(a))])
                .await?;
            for d in registry().into_iter().filter(|d| d.per_actor) {
                if let Some(v) = per_actor.get(d.key) {
                    out.insert(d.key.to_string(), v.clone());
                }
            }
        }
        Ok(out)
    }

    /// One resolved setting value for a project.
    pub async fn setting(&self, project: &str, key: &str) -> Result<Value> {
        Ok(self
            .resolve_settings(project, None)
            .await?
            .get(key)
            .map(|v| v["value"].clone())
            .unwrap_or(Value::Null))
    }

    /// One setting resolved for a user (app → user), e.g. session lifetime.
    pub async fn setting_for_user(&self, user: &str, key: &str) -> Result<Value> {
        Ok(self
            .resolve_chain(&["app".to_string(), format!("user:{user}")])
            .await?
            .get(key)
            .map(|v| v["value"].clone())
            .unwrap_or(Value::Null))
    }

    /// May `by` change settings at `scope`?
    pub async fn can_manage_scope(&self, by: &Principal, scope: &str) -> Result<bool> {
        if !by.is_human() {
            return Ok(false);
        }
        Ok(match parse_scope(scope)? {
            ("app", _) => by.is_admin,
            ("user", u) => u == by.user,
            ("org", o) => self.org_role(o, &by.user).await? == Some("admin".into()),
            ("project", p) => self.project_permission(by, p).await? == Some(Permission::Admin),
            _ => false,
        })
    }

    /// May `by` read settings at `scope`?
    pub async fn can_view_scope(&self, by: &Principal, scope: &str) -> Result<bool> {
        Ok(match parse_scope(scope)? {
            ("app", _) => true,
            ("user", u) => u == by.user || u == human_of(by),
            ("org", o) => self.org_role(o, &human_of(by)).await?.is_some(),
            ("project", p) => self.project_permission(by, p).await?.is_some(),
            _ => false,
        })
    }

    /// Set (or clear, with `None`) a setting at a scope.
    pub async fn set_setting(
        &self,
        by: &Principal,
        scope: &str,
        key: &str,
        value: Option<Value>,
    ) -> Result<()> {
        parse_scope(scope)?;
        let def = definition(key)
            .ok_or_else(|| StoreError::Invalid(format!("unknown setting `{key}`")))?;
        if !self.can_manage_scope(by, scope).await? {
            return Err(StoreError::Invalid(format!(
                "you may not change settings at {scope}"
            )));
        }
        if key == "open_registration" && scope != "app" {
            return Err(StoreError::Invalid(
                "open_registration is an app-level setting".into(),
            ));
        }
        // a dump of the whole hub holds every project: only the system admin says where it goes
        if key == "backup_destination" && (scope != "app" || !by.is_admin) {
            return Err(StoreError::Invalid(
                "backup_destination is an app-level setting, changed by the system admin".into(),
            ));
        }
        if def.per_actor && (scope.starts_with("org:") || scope.starts_with("project:")) {
            return Err(StoreError::Invalid(format!(
                "`{key}` is a per-user setting (set it at app or user scope)"
            )));
        }
        let k = setting_key(scope, key);
        match value {
            Some(v) => {
                validate_value(key, &v)?;
                // a secret never rests in the graph in plain text
                let v = if key == "backup_destination" {
                    crate::hubdump::seal_destination(v)?
                } else {
                    v
                };
                self.db
                    .db_raw(
                        Method::POST,
                        &format!("/_api/document/{SETTINGS}?overwriteMode=replace"),
                        Some(&json!({"_key": k, "scope": scope, "key": key, "value": v,
                                     "set_by": by.id(), "set_at": now_iso()})),
                    )
                    .await?;
            }
            None => match self
                .db
                .db_raw(
                    Method::DELETE,
                    &format!("/_api/document/{SETTINGS}/{k}"),
                    None,
                )
                .await
            {
                Ok(_) | Err(StoreError::Arango { num: 1202, .. }) => {}
                Err(e) => return Err(e),
            },
        }
        Ok(())
    }

    /// A setting written by the system itself (the orchestration agent's caps), not by a person.
    /// Human hard limits (`agent_caps_hard_limit`) are never written this way.
    pub async fn set_setting_system(
        &self,
        scope: &str,
        key: &str,
        value: Value,
        by: &str,
    ) -> Result<()> {
        parse_scope(scope)?;
        if !matches!(key, "agent_caps") {
            return Err(StoreError::Invalid(format!(
                "`{key}` is not a system-managed setting"
            )));
        }
        validate_value(key, &value)?;
        self.db
            .db_raw(
                Method::POST,
                &format!("/_api/document/{SETTINGS}?overwriteMode=replace"),
                Some(&json!({"_key": setting_key(scope, key), "scope": scope, "key": key, "value": value,
                             "set_by": by, "set_at": now_iso(), "system": true})),
            )
            .await?;
        Ok(())
    }

    /// Raw values stored at one scope.
    pub async fn scope_settings(&self, scope: &str) -> Result<BTreeMap<String, Value>> {
        parse_scope(scope)?;
        self.scope_values(scope).await
    }
}

/// The human user behind a principal (itself for a human).
pub fn human_of(p: &Principal) -> String {
    match p.on_behalf_of().as_deref().and_then(Owner::from_id) {
        Some(Owner::User(u)) => u,
        _ => p.user.clone(),
    }
}

fn validate_value(key: &str, v: &Value) -> Result<()> {
    let bad = |m: &str| Err(StoreError::Invalid(format!("{key}: {m}")));
    match key {
        "negotiation_rounds" => match v.as_i64() {
            Some(1 | 2) => Ok(()),
            _ => bad("must be 1 or 2: negotiation is bounded to two rounds"),
        },
        "rollback_mode" => match v.as_str() {
            Some("flag" | "revert") => Ok(()),
            _ => bad("must be flag or revert"),
        },
        "circuit_breaker_window_minutes" => match v.as_i64() {
            Some(n) if (1..=10080).contains(&n) => Ok(()),
            _ => bad("must be a whole number of minutes from 1 to 10080"),
        },
        "required_worker" => match v.as_str() {
            Some(_) => Ok(()),
            None => bad("must be a worker's name or id (empty for none)"),
        },
        "backup_destination" => crate::hubdump::check_destination(v),
        "retry_limit"
        | "agent_rate_limit"
        | "agent_write_quota"
        | "circuit_breaker_failures"
        | "lease_secs"
        | "test_levels_up"
        | "session_ttl_hours"
        | "token_max_lifetime_days" => match v.as_i64() {
            Some(n) if n >= 0 => Ok(()),
            _ => bad("must be a non-negative integer"),
        },
        "agent_heartbeat_secs" => match v.as_i64() {
            Some(n) if (1..=3600).contains(&n) => Ok(()),
            _ => bad("must be a whole number of seconds from 1 to 3600"),
        },
        "blind_review"
        | "parent_ready_requires_children"
        | "open_registration"
        | "kickoff"
        | "use_case_check" => {
            if v.is_boolean() {
                Ok(())
            } else {
                bad("must be true or false")
            }
        }
        "source_inline_max_bytes" => match v.as_i64() {
            Some(0) => Ok(()),
            Some(n) if n >= crate::objects::MIN_OFFLOAD_BYTES as i64 => Ok(()),
            _ => bad("must be 0 (always in the graph) or at least 1024 bytes"),
        },
        "git_sync_granularity" => match v.as_str() {
            Some(g) if kodehub_core::gitsync::valid_granularity(g) => Ok(()),
            _ => bad("must be one of major_release, minor_release, release, context, container, timer (syncing on every change is not offered)"),
        },
        "git_sync_timer_minutes" => match v.as_i64() {
            Some(n) => kodehub_core::gitsync::validate_timer_minutes(n)
                .map(|_| ())
                .map_err(|e| StoreError::Invalid(format!("{key}: {e}"))),
            None => bad("must be a whole number of minutes: 15, 30, 45, …"),
        },
        "git_sync_remote" => {
            let url = v["repo_url"].as_str().unwrap_or("").trim();
            let branch_ok = v["branch"].is_null()
                || v["branch"].as_str().is_some_and(|b| {
                    !b.is_empty()
                        && !b.starts_with('-')
                        && b.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
                });
            if let Some(why) = kodehub_core::gitsync::remote_url_problem(url) {
                bad(&format!("must be {{repo_url, branch}}: {why}"))
            } else if !branch_ok {
                bad("branch must be a plain branch name")
            } else {
                Ok(())
            }
        }
        "hub_runs" => crate::ops::check_hub_runs(v)
            .map_err(|e| StoreError::Invalid(format!("{key}: {e}"))),
        "ephemeral_containers" => crate::ops::check_container_limits(v)
            .map_err(|e| StoreError::Invalid(format!("{key}: {e}"))),
        "pause_all_work" => {
            if v.is_boolean() {
                Ok(())
            } else {
                bad("must be true or false")
            }
        }
        "documentation_depth" => match v.as_str() {
            Some(d) if crate::docs::DOC_DEPTHS.contains(&d) => Ok(()),
            _ => bad("must be one of contexts, containers, components, code"),
        },
        "documentation_model" => match v.as_str() {
            Some(m) if !m.trim().is_empty() => Ok(()),
            _ => bad("must be a model name"),
        },
        "overlap_absorb_threshold" => match v.as_f64() {
            Some(x) if (0.0..=1.0).contains(&x) => Ok(()),
            _ => bad("must be between 0 and 1"),
        },
        "test_budget_pct" => match v.as_f64() {
            Some(x) if (0.0..=100.0).contains(&x) => Ok(()),
            _ => bad("must be a percentage"),
        },
        "agent_backend" => match v.as_str() {
            Some("claude_code" | "api" | "recorded") => Ok(()),
            _ => bad("must be claude_code, api or recorded"),
        },
        "agent_compute" => match v.as_object() {
            Some(m) => {
                for (role, level) in m {
                    if level == "auto" {
                        continue;
                    }
                    if let Err(e) = compute_resources(level) {
                        return bad(&format!("{role}: {e}"));
                    }
                }
                Ok(())
            }
            None => bad("must map agent types (or `default`) to a compute level"),
        },
        "test_node_schedules" => match v.as_object() {
            Some(m)
                if m.values().all(|x| {
                    x == "off" || x.as_f64().is_some_and(|h| h * 3600.0 >= 60.0)
                }) =>
            {
                Ok(())
            }
            _ => bad("must map node ids to hours (at least a minute) or \"off\""),
        },
        "test_on_update" => match v.as_object() {
            Some(m) if m.values().all(Value::is_boolean) => Ok(()),
            _ => bad("must map node ids to true or false"),
        },
        "embedding" => crate::embeddings::validate_setting(v).or_else(|e| bad(&e)),
        "agent_prompts" => crate::agent_layers::check_agent_prompts(v).or_else(|e| bad(&e)),
        "agent_defaults" => crate::agent_layers::check_agent_defaults(v).or_else(|e| bad(&e)),
        "agent_caps" => match v.as_object() {
            Some(m) if m.values().all(|x| x.as_u64().is_some()) => Ok(()),
            _ => bad("must map agent types to non-negative integers"),
        },
        "test_cadence" => {
            const LEVELS: &[&str] = &[
                "code",
                "component_hours",
                "container_hours",
                "context_hours",
                "project_hours",
            ];
            let Some(m) = v.as_object() else {
                return bad("must map levels to intervals in hours");
            };
            for (k, x) in m {
                if !LEVELS.contains(&k.as_str()) {
                    return bad(&format!("unknown level `{k}`"));
                }
                let ok = if k == "code" {
                    x == "on_landing" || x.as_f64().is_some_and(|h| h > 0.0)
                } else if k == "project_hours" {
                    // the daily full-project run is always kept (spec §11.3)
                    x.as_f64().is_some_and(|h| h > 0.0)
                } else {
                    // a level between code and the project may be off: no timer for it
                    x == "off" || x.as_f64().is_some_and(|h| h > 0.0)
                };
                if !ok {
                    return bad(&format!(
                        "`{k}` must be a positive number of hours{}",
                        if k.ends_with("_hours") && k != "project_hours" {
                            ", or \"off\""
                        } else {
                            ""
                        }
                    ));
                }
            }
            Ok(())
        }
        "environments" => crate::env_plan::EnvPlan::parse(v)
            .map(|_| ())
            .or_else(|e| bad(&e)),
        _ => Ok(()),
    }
}

/// The level `auto` stands for (UI review 13.1, D-174): an estimate from what the type does.
/// Agents that build and run code (coding, test author, import) get `medium`; agents that read
/// and write the graph get `small`. Sizing from the cluster's free capacity comes later.
pub fn auto_compute(agent_type: &str) -> &'static str {
    match agent_type {
        "coding" | "test_author" | "import" => "medium",
        _ => "small",
    }
}

/// Compute levels an agent type can be given (F-3): name, CPU, memory.
pub const COMPUTE_LEVELS: &[(&str, &str, &str)] = &[
    ("small", "500m", "512Mi"),
    ("medium", "1", "2Gi"),
    ("large", "2", "4Gi"),
    ("xlarge", "4", "8Gi"),
];

fn quantity(v: &Value, units: &[&str]) -> Option<String> {
    let text = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let digits = text
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .to_string();
    let unit = &text[digits.len()..];
    let number_ok = !digits.is_empty()
        && digits.parse::<f64>().is_ok_and(|n| n > 0.0)
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.');
    (number_ok && units.contains(&unit)).then_some(text)
}

/// A compute level as the Kubernetes `resources` of an agent's container: one of the named
/// levels, or exact amounts `{"cpu": "2", "memory": "4Gi"}` ("any compute level they want").
/// The request equals the limit, so the agent gets what was chosen and no more.
pub fn compute_resources(level: &Value) -> std::result::Result<Value, String> {
    let (cpu, memory) =
        match level {
            Value::String(name) => COMPUTE_LEVELS
                .iter()
                .find(|(n, _, _)| n == name)
                .map(|(_, c, m)| (c.to_string(), m.to_string()))
                .ok_or_else(|| {
                    format!(
                    "`{name}` is not a compute level ({}); or give {{\"cpu\": …, \"memory\": …}}",
                    COMPUTE_LEVELS.iter().map(|l| l.0).collect::<Vec<_>>().join(", ")
                )
                })?,
            Value::Object(o) => {
                if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "cpu" | "memory")) {
                    return Err(format!(
                        "`{k}` is not part of a compute level (cpu, memory)"
                    ));
                }
                let cpu = o
                    .get("cpu")
                    .and_then(|v| quantity(v, &["", "m"]))
                    .ok_or("cpu is a number of cores such as 2 or 500m")?;
                let memory = o
                    .get("memory")
                    .and_then(|v| quantity(v, &["Mi", "Gi", "M", "G"]))
                    .ok_or("memory is an amount such as 512Mi or 4Gi")?;
                (cpu, memory)
            }
            _ => return Err("a compute level is a name or {cpu, memory}".into()),
        };
    Ok(json!({"requests": {"cpu": cpu, "memory": memory},
              "limits": {"cpu": cpu, "memory": memory}}))
}

impl Store {
    /// The compute an agent type runs with in a project (F-3): its own level in the
    /// `agent_compute` setting, else the `default` level there, else `None` (the small
    /// default of every job).
    pub async fn agent_compute(&self, project: &str, agent_type: &str) -> Result<Option<Value>> {
        let all = self.setting(project, "agent_compute").await?;
        let level = match all.get(agent_type).or_else(|| all.get("default")) {
            Some(l) if !l.is_null() => l.clone(),
            // Automatic is the default (UI review 13.1)
            _ => json!("auto"),
        };
        let level = if level == "auto" {
            json!(auto_compute(agent_type))
        } else {
            level
        };
        compute_resources(&level)
            .map(Some)
            .map_err(StoreError::Invalid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes() {
        assert!(parse_scope("app").is_ok());
        assert!(parse_scope("project:auth").is_ok());
        assert!(parse_scope("team:x").is_err());
        assert!(parse_scope("user:").is_err());
    }

    #[test]
    fn values_validated() {
        assert!(validate_value("retry_limit", &json!(1)).is_ok());
        assert!(validate_value("retry_limit", &json!(-1)).is_err());
        assert!(validate_value("overlap_absorb_threshold", &json!(1.5)).is_err());
        assert!(validate_value("agent_backend", &json!("all")).is_err());
        assert!(definition("human_engagement").is_none());
        assert!(validate_value(
            "test_cadence",
            &json!({"code": "on_landing", "context_hours": 0.5})
        )
        .is_ok());
        assert!(validate_value("test_cadence", &json!({"context_hours": 0})).is_err());
        // a level between code and the project can be turned off; the project run cannot
        assert!(validate_value(
            "test_cadence",
            &json!({"component_hours": "off", "container_hours": "off", "context_hours": "off"})
        )
        .is_ok());
        assert!(validate_value("test_cadence", &json!({"project_hours": "off"})).is_err());
        assert!(validate_value("test_cadence", &json!({"code": "off"})).is_err());
        assert!(validate_value("test_cadence", &json!({"context_hours": "never"})).is_err());
        assert!(validate_value("test_cadence", &json!({"weekly": 1})).is_err());
        assert_eq!((definition("kickoff").unwrap().default)(), json!(false));
    }

    /// Build spec C1.5: every setting in the registry is either shown on the Configuration
    /// graph with a help text that states its default (`PROJECT_SETTINGS`), edited on another
    /// node of that graph (`SHOWN_ON_OTHER_NODES`), or listed with a reason in `NOT_SHOWN`.
    /// The three lists live in the UI's `app/src/lib/settingsMeta.ts`; this test reads that
    /// file, so adding a setting to the registry without explaining it fails here.
    #[test]
    fn every_registry_setting_is_explained_or_listed_as_not_shown() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../app/src/lib/settingsMeta.ts"
        );
        let src = std::fs::read_to_string(path).expect("app/src/lib/settingsMeta.ts");
        // the text of one exported constant, from its declaration to the closing line
        let block = |name: &str, close: &str| -> String {
            let start = src
                .find(&format!("export const {name}"))
                .unwrap_or_else(|| panic!("{name} is missing from settingsMeta.ts"));
            let rest = &src[start..];
            let end = rest
                .find(&format!("\n{close}\n"))
                .unwrap_or_else(|| panic!("{name} is not closed"));
            rest[..end].to_string()
        };
        // rows of the project node: `key: "x"` ... `help: [ "..." ]`
        let mut shown: BTreeMap<String, String> = BTreeMap::new();
        let rows = block("PROJECT_SETTINGS", "];");
        for entry in rows.split("\n  {\n").skip(1) {
            let key = entry
                .split("key: \"")
                .nth(1)
                .and_then(|r| r.split('"').next())
                .expect("a settings row has a key")
                .to_string();
            let help = entry
                .split("help: [")
                .nth(1)
                .and_then(|r| r.split("\n    ],").next())
                .unwrap_or_default()
                .to_string();
            shown.insert(key, help);
        }
        let listed = |name: &str| -> BTreeMap<String, String> {
            block(name, "};")
                .lines()
                .skip(1)
                .filter_map(|l| {
                    let (k, v) = l.trim().split_once(": \"")?;
                    Some((k.to_string(), v.trim_end_matches("\",").to_string()))
                })
                .collect()
        };
        let elsewhere = listed("SHOWN_ON_OTHER_NODES");
        let not_shown = listed("NOT_SHOWN");
        assert!(shown.len() >= 10, "parsed too few rows: {:?}", shown.keys());
        assert!(!elsewhere.is_empty() && !not_shown.is_empty());

        let known: Vec<&str> = registry().iter().map(|d| d.key).collect();
        for key in &known {
            let places = [
                shown.contains_key(*key),
                elsewhere.contains_key(*key),
                not_shown.contains_key(*key),
            ]
            .iter()
            .filter(|x| **x)
            .count();
            assert_eq!(
                places, 1,
                "setting `{key}` must be in exactly one of PROJECT_SETTINGS (a row with help), \
                 SHOWN_ON_OTHER_NODES or NOT_SHOWN in app/src/lib/settingsMeta.ts"
            );
        }
        for (key, help) in &shown {
            assert!(known.contains(&key.as_str()), "`{key}` is not a setting");
            assert!(
                help.contains("Default: "),
                "the help of `{key}` must state its default"
            );
            assert!(
                help.len() > 120,
                "the help of `{key}` is too short to explain it"
            );
        }
        for (key, why) in elsewhere.iter().chain(not_shown.iter()) {
            assert!(known.contains(&key.as_str()), "`{key}` is not a setting");
            assert!(why.len() > 15, "`{key}` needs a reason");
        }
        // the removed engagement selector is in none of them (C1.2)
        assert!(!src.contains("human_engagement"));
    }

    #[test]
    fn registry_has_spec_defaults() {
        let d = |k: &str| (definition(k).unwrap().default)();
        assert_eq!(d("retry_limit"), json!(3));
        assert_eq!(d("test_cadence")["component_hours"], json!(2));
        assert_eq!(d("test_cadence")["project_hours"], json!(24));
        assert_eq!(d("blind_review"), json!(true));
    }

    #[test]
    fn automatic_compute() {
        // UI review 13.1: automatic is accepted and sized from what the type does
        assert!(validate_value("agent_compute", &json!({"coding": "auto"})).is_ok());
        assert_eq!(auto_compute("coding"), "medium");
        assert_eq!(auto_compute("review"), "small");
        assert!(compute_resources(&json!(auto_compute("import"))).is_ok());
    }

    #[test]
    fn compute_levels() {
        assert_eq!(
            compute_resources(&json!("large")).unwrap(),
            json!({"requests": {"cpu": "2", "memory": "4Gi"}, "limits": {"cpu": "2", "memory": "4Gi"}})
        );
        assert_eq!(
            compute_resources(&json!({"cpu": "750m", "memory": "3Gi"})).unwrap()["limits"],
            json!({"cpu": "750m", "memory": "3Gi"})
        );
        assert_eq!(
            compute_resources(&json!({"cpu": 8, "memory": "32Gi"})).unwrap()["requests"]["cpu"],
            "8"
        );
        for bad in [
            json!("huge"),
            json!({"cpu": "2"}),
            json!({"cpu": "0", "memory": "1Gi"}),
            json!({"cpu": "2", "memory": "lots"}),
            json!({"cpu": "2", "memory": "1Gi", "gpu": 1}),
            json!(4),
        ] {
            assert!(compute_resources(&bad).is_err(), "{bad}");
        }
        assert!(validate_value(
            "agent_compute",
            &json!({"coding": "large", "default": "small"})
        )
        .is_ok());
        assert!(validate_value("agent_compute", &json!({"coding": "enormous"})).is_err());
        assert!(validate_value("agent_compute", &json!("large")).is_err());
        // the web application offers the same levels (app/src/lib/settingsMeta.ts)
        let ui = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../app/src/lib/settingsMeta.ts"),
        )
        .unwrap();
        for (name, cpu, memory) in COMPUTE_LEVELS {
            let row = ui
                .lines()
                .find(|l| l.contains(&format!("value: \"{name}\"")))
                .unwrap_or_else(|| panic!("the web application does not offer `{name}`"));
            assert!(
                row.contains(&format!("cpu: \"{cpu}\""))
                    && row.contains(&format!("memory: \"{memory}\"")),
                "{row}"
            );
        }
    }
}
