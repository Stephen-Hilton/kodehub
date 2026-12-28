//! The proposal workflow (doc 04), driven by the proposal's state so it can resume after a crash or
//! an error: draft → planned → approved → building → reviewing → testing → ready → merged, with
//! rework loops (max 3) and escalation.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kodehub_core::config::Config;
use kodehub_core::model::{now_iso, Kind, Language, ProposalState};
use kodehub_runner::{BuildTarget, Runner};
use kodehub_store::proposals::ProposeVersion;
use kodehub_store::{key_of, Store};
use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::context::*;
use crate::{
    prompts, schemas, AgentBackend, AgentError, AgentOutput, AgentTask, Emitter, RecordedBackend,
    Result, Role,
};

#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// Skip human approval of plans.
    pub auto_approve: bool,
    /// Merge as soon as a proposal is ready.
    pub auto_merge: bool,
    /// Maximum rework rounds before escalation.
    pub max_rounds: i64,
    /// Pre-build run-now harnesses after merge so "run now" is instant.
    pub warm_cache: bool,
}

impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions {
            auto_approve: false,
            auto_merge: true,
            max_rounds: 3,
            warm_cache: true,
        }
    }
}

pub struct Engine {
    pub store: Store,
    pub runner: Runner,
    pub config: Arc<RwLock<Config>>,
    pub server_url: String,
    pub emit: Emitter,
    pub opts: EngineOptions,
    backend_override: Option<Arc<dyn AgentBackend>>,
    /// Loaded recordings, one per (recording, project): a recording scripts one project's demo,
    /// so each project replays it from the start.
    recorded: Mutex<BTreeMap<(String, String), Arc<RecordedBackend>>>,
    status: Mutex<BTreeMap<Role, Value>>,
    running: Mutex<BTreeSet<String>>,
}

/// Default recording shipped with the repo (the doc 08 demo).
/// The demo recording: `KODEHUB_RECORDING`, else the source tree's copy (development), else
/// the image's `/app/recordings` (agent containers and the server use the same file).
pub fn default_recording() -> PathBuf {
    if let Ok(p) = std::env::var("KODEHUB_RECORDING") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("recordings/demo-locked-account.json");
    if src.exists() {
        return src;
    }
    PathBuf::from("/app/recordings/demo-locked-account.json")
}

impl Engine {
    pub fn new(
        store: Store,
        runner: Runner,
        config: Arc<RwLock<Config>>,
        server_url: String,
        emit: Emitter,
        opts: EngineOptions,
    ) -> Self {
        Engine {
            store,
            runner,
            config,
            server_url,
            emit,
            opts,
            backend_override: None,
            recorded: Mutex::new(BTreeMap::new()),
            status: Mutex::new(BTreeMap::new()),
            running: Mutex::new(BTreeSet::new()),
        }
    }

    /// Force a backend (tests).
    pub fn with_backend(mut self, b: Arc<dyn AgentBackend>) -> Self {
        self.backend_override = Some(b);
        self
    }

    /// What runs an agent task. The hub calls no model itself (build spec A2, O-3): a task
    /// is handed to a `hosted-agent` process, which takes it through the API, calls the model
    /// and hands the answer back. The one exception calls no model either: the `recorded`
    /// backend outside a cluster replays stored answers in this process (tests, the demo).
    pub async fn backend(&self) -> Result<Arc<dyn AgentBackend>> {
        self.backend_for(None).await
    }

    /// An agent type's own backend and login (UI review 4.3, 13.3, D-174): set on the type,
    /// else the agent default (the `agent_backend` setting and the default credential).
    async fn own_choice(&self, role: Option<&str>) -> (Option<String>, Option<String>) {
        let Some(r) = role else { return (None, None) };
        let Some(p) = kodehub_store::request_project() else {
            return (None, None);
        };
        // the type's own, else what the project's owner or this hub set for it (D-188)
        let scope = format!("project:{p}");
        let (Ok(t), Ok(layers)) = (
            self.store.agent(r).await,
            self.store.agent_layers(&scope).await,
        ) else {
            return (None, None);
        };
        let doc = layers.runs_on(&t);
        let text = |k: &str| {
            doc[k]["value"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        (text("backend"), text("credential"))
    }

    /// The backend and the credential name one task runs with: the type's own, else the
    /// project's choice, else the configuration.
    pub async fn choice_for(&self, role: Option<&str>) -> (String, Option<String>) {
        let cfg = self.config.read().await.clone();
        let (own, cred) = self.own_choice(role).await;
        let project = kodehub_store::request_project();
        let mut choice = cfg.agents.backend.clone();
        if let Some(p) = &project {
            if let Ok(r) = self.store.resolve_settings(p, None).await {
                if let Some(v) = r.get("agent_backend").filter(|v| v["source"] != "default") {
                    if let Some(b) = v["value"].as_str() {
                        choice = b.to_string();
                    }
                }
            }
        }
        (own.unwrap_or(choice), cred)
    }

    /// `backend` for one agent type.
    pub async fn backend_for(&self, role: Option<&str>) -> Result<Arc<dyn AgentBackend>> {
        if let Some(b) = &self.backend_override {
            return Ok(b.clone());
        }
        let (own, cred) = self.own_choice(role).await;
        let cfg = self.config.read().await.clone();
        // the project's `agent_backend` setting wins when someone set it (spec §12.1)
        let project = kodehub_store::request_project();
        let mut choice = cfg.agents.backend.clone();
        if let Some(p) = &project {
            if let Ok(r) = self.store.resolve_settings(p, None).await {
                if let Some(v) = r.get("agent_backend").filter(|v| v["source"] != "default") {
                    if let Some(b) = v["value"].as_str() {
                        choice = b.to_string();
                    }
                }
            }
        }
        if let Some(b) = own {
            choice = b;
        }
        // inside the cluster every agent task runs in its own container (spec §4.1)
        let in_cluster = std::env::var("KODEHUB_RUNTIME").as_deref() == Ok("kubernetes");
        let containers =
            in_cluster || std::env::var("KODEHUB_AGENT_CONTAINERS").as_deref() == Ok("always");
        if choice == "recorded" && !containers {
            return Ok(self.shared_recording(&cfg)?);
        }
        self.agent_process(
            &cfg,
            &choice,
            project.as_deref(),
            in_cluster,
            cred.as_deref(),
        )
        .await
    }

    /// Forget the loaded recordings (the next task reloads its project's from the start).
    pub fn reset_recording(&self) {
        self.recorded.lock().unwrap().clear();
    }

    pub fn agent_status(&self) -> Value {
        let st = self.status.lock().unwrap();
        let agents: Vec<Value> = Role::ALL
            .iter()
            .map(|r| {
                st.get(r)
                    .cloned()
                    .unwrap_or_else(|| json!({"role": r.as_str(), "state": "idle"}))
            })
            .collect();
        json!({"agents": agents})
    }

    fn set_status(&self, role: Role, state: &str, label: &str, cs: Option<&str>) {
        let v = json!({"role": role.as_str(), "state": state, "task": label, "work_item": cs, "since": now_iso()});
        self.status.lock().unwrap().insert(role, v.clone());
        (self.emit)("agent.activity", v);
    }

    async fn activity(&self, cs: &str, role: &str, message: &str) {
        let _ = self
            .store
            .log_activity(cs, json!({"role": role, "message": message}), None)
            .await;
        (self.emit)(
            "agent.activity",
            json!({"role": role, "work_item": cs, "message": message}),
        );
        (self.emit)("proposal.updated", json!({"key": cs}));
    }

    /// The start-up prompt of a role: its agent type's, with every layer's changes (D-188). A
    /// role that is no agent type of its own (the tester, the environment manager) has only
    /// the prompt Kodehub ships.
    async fn system_of(&self, role: Role) -> Result<String> {
        if kodehub_store::request_project().is_some() {
            let t = crate::agent_type_of(role.as_str(), role);
            let doc = crate::roles::agent_type(&self.store, &t).await?;
            if doc["prompt_file"] == role.as_str() {
                return Ok(crate::roles::system_for(&self.store, &doc).await?);
            }
        }
        Ok(prompts::system_prompt(role))
    }

    /// Run one agent task and keep its transcript on the proposal.
    async fn call(
        &self,
        role: Role,
        label: &str,
        input: String,
        schema: Value,
        cs: Option<&str>,
    ) -> Result<AgentOutput> {
        let model = self.config.read().await.model_for(role.as_str());
        let task = AgentTask {
            role,
            system: self.system_of(role).await?,
            input,
            schema,
            model,
            work_item: cs.map(String::from),
            label: label.into(),
            api_token: None,
            project: None,
        };
        let res = self.run_task(task.clone(), role.as_str()).await;
        if let Some(cs) = cs {
            let entry = match &res {
                Ok(o) => {
                    json!({"role": role.as_str(), "label": label, "input": task.input, "output": o.json,
                                "transcript": o.transcript, "backend": o.backend, "model": o.model, "duration_ms": o.duration_ms, "at": now_iso()})
                }
                Err(e) => {
                    json!({"role": role.as_str(), "label": label, "input": task.input, "error": e.to_string(), "at": now_iso()})
                }
            };
            // an agent that could not be started (no credential) did not fail at its task:
            // nothing was reviewed or written, and the record says so
            let outcome = match &res {
                Ok(_) => "done",
                Err(AgentError::Blocked(_)) => "not run (the agent could not be started)",
                Err(_) => "failed",
            };
            let _ = self
                .store
                .log_activity(
                    cs,
                    json!({"role": role.as_str(), "message": format!("{label}: {outcome}")}),
                    Some(entry),
                )
                .await;
            (self.emit)("proposal.updated", json!({"key": cs}));
        }
        res
    }

    // ------------------------------------------------------------------ planning

    /// A human edited a requirement: mark at risk (already done by the store), open (or reuse)
    /// a proposal on `work_item` and plan it. Returns the work item whose proposal addresses the
    /// edit (an open one that already does, else `work_item`).
    pub async fn on_requirement_edited(
        &self,
        req: &str,
        by: &str,
        work_item: &str,
    ) -> Result<String> {
        let req = &self.store.db.pkey(key_of(req))?;
        let r = self.store.db.get("requirements", req, None).await?;
        let open = self.store.list_proposals(true).await?;
        let existing = open.iter().find(|c| {
            matches!(c["state"].as_str(), Some("draft") | Some("planned"))
                && c["requirements"]
                    .as_array()
                    .map(|a| a.contains(&json!(req)))
                    .unwrap_or(false)
        });
        let key = match existing {
            Some(c) => c["_key"].as_str().unwrap_or_default().to_string(),
            None => {
                let cs = self
                    .store
                    .open_proposal(
                        work_item,
                        &format!("Address {} (rev {})", r["title"].as_str().unwrap_or(req), r["revision"]),
                        &format!("Requirement `{req}` was edited by {by}; bring code and tests in line with revision {}.", r["revision"]),
                        std::slice::from_ref(req),
                        "orchestrator",
                    )
                    .await?;
                cs["_key"].as_str().unwrap_or_default().to_string()
            }
        };
        self.store
            .patch_proposal(&key, json!({"origin": "requirement_edit"}))
            .await?;
        (self.emit)("proposal.updated", json!({"key": key, "state": "draft"}));
        self.activity(
            &key,
            "orchestrator",
            &format!("Opened for requirement edit ({req})"),
        )
        .await;
        self.plan(&key).await?;
        Ok(key)
    }

    pub async fn plan(&self, cs_key: &str) -> Result<Value> {
        let cs = self.store.get_proposal(cs_key).await?;
        let reqs: Vec<String> = str_list(&cs["requirements"]);
        let g = self.store.load_code_graph().await?;
        let relevant = relevant_symbols(&self.store, &g, &reqs).await?;
        let components = self
            .store
            .aql(
                "FOR c IN @@components RETURN CONCAT('`', c._key, '` — ', c.description)",
                json!({}),
            )
            .await?;
        let decisions = self.decisions_md(&relevant).await?;
        let input = format!(
            "## Mission\n{}\n\n## Proposal\n**{}** — {}\n\n## Requirements\n{}\n## Decisions\n{}\n## Components\n{}\n\n## Relevant code (current versions)\n{}\n## Task\nProduce the plan for this proposal as JSON: `summary`, `changes` (each with `symbol` = existing key or \"\" for new, `display_name`, `kind`, `language`, `action` add|modify, `component` key for new symbols or \"\", `description`), `tests` (test ideas derived from the requirement), `risks`.",
            mission(&self.store).await?,
            cs["title"].as_str().unwrap_or(""),
            cs["intent"].as_str().unwrap_or(""),
            requirements_md(&self.store, &reqs, true).await?,
            decisions,
            components.iter().filter_map(Value::as_str).map(|c| format!("- {c}")).collect::<Vec<_>>().join("\n"),
            code_md(&g, &relevant, true, true),
        );
        let out = self
            .call(
                Role::Orchestrator,
                "plan",
                input,
                schemas::plan(),
                Some(cs_key),
            )
            .await?;
        let mut plan = out.json.clone();
        // normalise: empty symbol → null, unknown symbol keys → add
        if let Some(changes) = plan["changes"].as_array_mut() {
            for c in changes.iter_mut() {
                let sym = c["symbol"].as_str().unwrap_or("").to_string();
                // agents may answer with local keys: qualify for the project (D-055)
                let key = if sym.is_empty() {
                    String::new()
                } else {
                    self.store.db.pkey(key_of(&sym))?
                };
                if sym.is_empty() || !g.symbols.contains_key(&key) {
                    c["symbol"] = Value::Null;
                    if c["action"] == "modify" && !sym.is_empty() {
                        c["action"] = json!("add");
                    }
                } else {
                    c["symbol"] = json!(key);
                }
            }
        }
        let v = self
            .store
            .set_plan(cs_key, plan.clone(), "orchestrator")
            .await?;
        self.activity(
            cs_key,
            "orchestrator",
            &format!("Plan ready: {}", plan["summary"].as_str().unwrap_or("")),
        )
        .await;
        // agents proceed on their own plans (spec §2: humans approve requirement changes, new
        // contexts and prod); a deployment may switch human plan approval on (config)
        let human_approves = self.config.read().await.agents.human_approves_plans;
        if self.opts.auto_approve || !human_approves {
            self.store
                .transition(
                    cs_key,
                    ProposalState::Approved,
                    "orchestrator",
                    "auto-approved",
                )
                .await?;
            Box::pin(self.execute(cs_key)).await?;
        }
        Ok(v)
    }

    /// Answers left in a project's recording (`None` before it used the recorded backend).
    pub fn recording_remaining(&self, project: &str) -> Option<usize> {
        self.recorded
            .lock()
            .unwrap()
            .iter()
            .find(|((_, p), _)| p == project)
            .map(|(_, b)| b.remaining())
    }

    /// The configured recording for the request's project, shared by every task of that
    /// project so its position carries across tasks (agent containers are fresh each time).
    /// An exhausted recording fails loudly instead of silently replaying (review M6 #15);
    /// re-selecting the recorded backend in settings resets it.
    fn shared_recording(&self, cfg: &Config) -> Result<Arc<RecordedBackend>> {
        let path = cfg
            .agents
            .recording
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(default_recording);
        let key = (
            path.to_string_lossy().to_string(),
            kodehub_store::request_project().unwrap_or_default(),
        );
        let mut g = self.recorded.lock().unwrap();
        if let Some(b) = g.get(&key) {
            return Ok(b.clone());
        }
        let b = Arc::new(RecordedBackend::from_file(&path)?);
        g.insert(key, b.clone());
        Ok(b)
    }

    /// The hand-off to one `hosted-agent` process per task (a Kubernetes Job in the cluster,
    /// a subprocess on a laptop). The model credential is resolved here by the credential
    /// rules and handed to that one process for that one task: an API key for the `api`
    /// backend, a subscription token for `claude_code`, never the other way round.
    async fn agent_process(
        &self,
        cfg: &Config,
        choice: &str,
        project: Option<&str>,
        in_cluster: bool,
        cred: Option<&str>,
    ) -> Result<Arc<dyn AgentBackend>> {
        let mut env: Vec<(String, String)> = Vec::new();
        let stored = |kind: &'static str| async move {
            match project {
                Some(p) => {
                    self.store
                        .resolve_model_credential_named(p, None, kind, cred)
                        .await
                }
                None => Ok(None),
            }
        };
        let credential = match choice {
            "api" => match stored("api").await? {
                Some(k) => Some(("KODEHUB_ANTHROPIC_API_KEY".to_string(), k.expose().to_string())),
                // a laptop may keep Kodehub's own key variable in the developer's environment
                None => match std::env::var("KODEHUB_ANTHROPIC_API_KEY") {
                    Ok(k) if !in_cluster && !k.is_empty() => {
                        Some(("KODEHUB_ANTHROPIC_API_KEY".to_string(), k))
                    }
                    _ => {
                        return Err(AgentError::Blocked(
                            "no Anthropic API key is configured for this project (set one in Configuration → Credentials)".into(),
                        ))
                    }
                },
            },
            "claude_code" => match stored("claude_code").await? {
                Some(t) => Some(("CLAUDE_CODE_OAUTH_TOKEN".to_string(), t.expose().to_string())),
                None if in_cluster => {
                    return Err(AgentError::Blocked(
                        "no Claude subscription token is configured for this project's owner, and a cluster has no CLI login (subscription tokens are personal; organizations use API keys: set one in Configuration → Credentials)".into(),
                    ))
                }
                // a laptop: the developer's own CLI login, or a token chosen by the NAME of
                // the variable that holds it (the agent's wrapper reads it, never the hub)
                None => {
                    if !cfg.agents.token_env.is_empty() {
                        env.push(("KODEHUB_CLAUDE_TOKEN_ENV".into(), cfg.agents.token_env.clone()));
                    }
                    None
                }
            },
            _ => None,
        };
        let recorded = if choice == "recorded" {
            Some(self.shared_recording(cfg)?)
        } else {
            None
        };
        env.push((
            "KODEHUB_AGENT_TIMEOUT_SECS".into(),
            cfg.agents.timeout_secs.to_string(),
        ));
        Ok(Arc::new(crate::backend::container::ContainerBackend {
            inner: choice.to_string(),
            jobs: kodehub_runner::jobs::JobRuntime::from_env(),
            store: self.store.clone(),
            credential,
            env,
            server_url: std::env::var("KODEHUB_INTERNAL_URL")
                .ok()
                .filter(|u| !u.is_empty())
                .unwrap_or_else(|| self.server_url.clone()),
            // the agent's own time limit, and room to start and report
            timeout: Duration::from_secs(cfg.agents.timeout_secs.max(120) + 60),
            recorded,
        }))
    }

    /// Run one agent task: a fresh session on the project's backend, with a short-lived,
    /// read-only Kodehub token for its graph tools, metered per project (spec §12.2).
    pub async fn run_task(&self, mut task: AgentTask, agent_type: &str) -> Result<AgentOutput> {
        let project = kodehub_store::request_project();
        let work_item = crate::current_work_item();
        if let Some(p) = &project {
            let bind = work_item
                .clone()
                .or_else(|| task.work_item.clone())
                .unwrap_or_else(|| "adhoc".into());
            task.api_token = Some(
                self.store
                    .issue_internal_token(
                        agent_type,
                        p,
                        &bind,
                        kodehub_store::Permission::Read,
                        1800,
                    )
                    .await?,
            );
            task.project = Some(p.clone());
        }
        // the role this task runs as (build spec A6): the name of the agent process, and the
        // row the customer chooses its model on (F-3)
        let role_name = crate::agent_type_of(agent_type, task.role);
        if let Some(p) = &project {
            if let Some(m) = self.model_chosen_for(p, &role_name).await {
                task.model = m;
            }
        }
        let cs = task.work_item.clone();
        self.set_status(task.role, "working", &task.label, cs.as_deref());
        let res = match self.backend_for(Some(&role_name)).await {
            Ok(b) => {
                crate::CURRENT_AGENT_TYPE
                    .scope(role_name.clone(), b.run(&task))
                    .await
            }
            Err(e) => Err(e),
        };
        self.set_status(task.role, "idle", &task.label, cs.as_deref());
        // a subscription reports its 5-hour and 7-day limits with each run (UI review 11.4)
        if let (Some(p), Ok(o)) = (&project, &res) {
            if o.usage["rate_limits"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
            {
                let (b, name) = self.choice_for(Some(&role_name)).await;
                if let Ok(Some(s)) = self
                    .store
                    .resolve_model_credential_named(p, None, &b, name.as_deref())
                    .await
                {
                    let _ = self
                        .store
                        .note_credential_limits(&s.id, &o.usage["rate_limits"])
                        .await;
                }
            }
        }
        if let (Some(p), Ok(o)) = (&project, &res) {
            let _ = self
                .store
                .record_usage(
                    p,
                    work_item.as_deref(),
                    agent_type,
                    &o.model,
                    o.usage["input_tokens"].as_u64().unwrap_or(0),
                    o.usage["output_tokens"].as_u64().unwrap_or(0),
                )
                .await;
        }
        res
    }

    /// The model the customer chose for a role (F-3), from the one resolver of the inherited
    /// `model` property (`Store::agent_model`, D-143): the model set on that agent type, else
    /// the model setting when someone set it, else a default on the hub chain or the cluster.
    /// `None` = nobody chose: the task keeps the model it was built with.
    async fn model_chosen_for(&self, project: &str, role: &str) -> Option<String> {
        // the documentation agent has its own, cheaper choice (`documentation_model`, DOC-7)
        if role == kodehub_store::docs::DOC_AGENT {
            return None;
        }
        let r = self
            .store
            .for_project(project)
            .agent_model(role)
            .await
            .ok()?;
        r["value"]
            .as_str()
            .filter(|m| !m.trim().is_empty())
            .map(str::to_string)
    }

    /// A non-coding role (planning, architect, test author, design, security, import, custom)
    /// for one work item: build its input from the graph, run it, return the change log and
    /// actions.
    pub async fn run_role(&self, agent_type: &str, w: &Value) -> Result<AgentOutput> {
        let doc = crate::roles::agent_type(&self.store, agent_type).await?;
        let target = w["target"].as_str().map(str::to_string).unwrap_or_else(|| {
            kodehub_store::c4::project_node_of(w["project"].as_str().unwrap_or_default())
        });
        let ctx = self
            .store
            .requirements_for(&target)
            .await
            .unwrap_or_else(|_| json!({"requirements": [], "chain": []}));
        let node = if target.contains('/') {
            self.store.get_node(&target).await.unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let children = self
            .store
            .aql(
                "FOR v IN 1..1 OUTBOUND @n @@contains RETURN {id: v._id, name: v.title || v.name || v.display_name, lifecycle: v.lifecycle}",
                json!({"n": target}),
            )
            .await
            .unwrap_or_default();
        let input = format!(
            "## Philosophy (tiebreaker)\n{}\n\n## Work item\n- type: {agent_type}\n- kind: {}\n- target: {target}\n- task: {}\n- failing tests: {}\n\n## History of earlier attempts\n{}\n\n## Target node\n{}\n\n## Its children\n{}\n\n## Merged requirements (own and inherited, nearest first)\n{}\n\n## Answer\nReturn JSON with `change_log` and `actions` only.",
            ctx["philosophy"].as_str().unwrap_or("(none)"),
            w["kind"].as_str().unwrap_or(""),
            w["task"],
            w["failing_tests"],
            serde_json::to_string_pretty(&w["history"]).unwrap_or_default(),
            serde_json::to_string_pretty(&node).unwrap_or_default(),
            serde_json::to_string_pretty(&children).unwrap_or_default(),
            serde_json::to_string_pretty(&ctx["requirements"]).unwrap_or_default(),
        );
        // a bug report needs the map to place its test on; a test review needs the tests
        let mut input = input;
        let kind = w["kind"].as_str().unwrap_or("");
        if kind == kodehub_store::bugs::BUG_KIND {
            let outline = self.store.c4_outline().await.unwrap_or_default();
            input.push_str(&format!(
                "\n\n## The C4 outline (where the test can go)\n{}",
                serde_json::to_string_pretty(&outline).unwrap_or_default()
            ));
        } else if kind == kodehub_store::bugs::TEST_REVIEW {
            let tests = self.store.tests_for_review(60).await.unwrap_or_default();
            input.push_str(&format!(
                "\n\n## Tests to review ({} shown, bug tests first)\n{}",
                tests.len(),
                serde_json::to_string_pretty(&tests).unwrap_or_default()
            ));
        }
        let model = doc["model"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| "claude-sonnet-5-5".to_string());
        let task = AgentTask {
            role: crate::roles::tool_role(&doc),
            system: crate::roles::system_for(&self.store, &doc).await?,
            input,
            schema: crate::roles::actions_schema(),
            model,
            work_item: None,
            label: format!("{agent_type}: {}", w["kind"].as_str().unwrap_or("")),
            api_token: None,
            project: None,
        };
        self.run_task(task, agent_type).await
    }

    /// The documentation agent for one node (DOC-5, DOC-6): build its input (the code beneath
    /// the node read cold, or its children's documents for a roll-up, plus the work item's
    /// change log as the reason), run it on its own cheap model, and write the node's
    /// document. A person's revision is never replaced: the agent's is kept as a proposal on
    /// top. Returns what was written, or why nothing was.
    pub async fn document_node(&self, w: &Value) -> Result<Value> {
        let project = w["project"].as_str().unwrap_or_default().to_string();
        let Some(node) = w["target"].as_str().map(str::to_string) else {
            return Ok(json!({"change_log": "no node to document", "skipped": true}));
        };
        if !self
            .may(
                kodehub_store::docs::DOC_AGENT,
                kodehub_store::docs::WRITE_DOCUMENTS,
            )
            .await
        {
            return Err(AgentError::Workflow(
                "the documentation agent may not write documents in this project".into(),
            ));
        }
        // only stale (or missing) documents are written
        let backlog = self.store.documentation_backlog().await?;
        if !backlog.iter().any(|b| b["node"] == json!(node)) {
            return Ok(json!({
                "change_log": format!("{node} needs no documentation now"), "skipped": true,
            }));
        }
        let input = self.store.documentation_input(&node).await?;
        let doc = crate::roles::agent_type(&self.store, kodehub_store::docs::DOC_AGENT).await?;
        let change_log = w["task"]["change_log"].as_str().unwrap_or("").trim();
        let mut text = format!(
            "## Node\n- id: {node}\n- level: {}\n- title: {}\n- mode: {}\n- description: {}\n\n\
             ## Why it changed (the change log of work item {})\n{}\n\n\
             ## Current document\n{}\n\n",
            input["level"].as_str().unwrap_or(""),
            input["title"].as_str().unwrap_or(""),
            input["mode"].as_str().unwrap_or(""),
            input["description"].as_str().unwrap_or("(none)"),
            w["task"]["source_work_item"].as_str().unwrap_or("(none)"),
            if change_log.is_empty() {
                "(no change log: this is the node's first document)"
            } else {
                change_log
            },
            match input["current_body"].as_str() {
                Some(b) if input["human_authored"] == true => format!(
                    "(written by a person: your text will be shown as a proposal, theirs is kept)\n{b}"
                ),
                Some(b) => b.to_string(),
                None => "(none)".to_string(),
            },
        );
        if input["mode"] == "rollup" {
            text.push_str("## Child documents (build this node's document from them)\n");
            let kids = input["children"].as_array().cloned().unwrap_or_default();
            if kids.is_empty() {
                text.push_str("(no child has a document yet)\n");
            }
            for c in kids {
                text.push_str(&format!(
                    "### {}\n{}\n\n",
                    c["title"].as_str().unwrap_or(""),
                    c["body"].as_str().unwrap_or("")
                ));
            }
        } else {
            text.push_str("## Code beneath this node (read it cold)\n");
            let code = input["code"].as_array().cloned().unwrap_or_default();
            if code.is_empty() {
                text.push_str("(no code yet)\n");
            }
            for c in code {
                text.push_str(&format!(
                    "### {} ({} · {})\nsignature: `{}`\n```\n{}\n```\n\n",
                    c["name"].as_str().unwrap_or(""),
                    c["kind"].as_str().unwrap_or(""),
                    c["language"].as_str().unwrap_or(""),
                    c["signature"].as_str().unwrap_or(""),
                    c["body"].as_str().unwrap_or("")
                ));
            }
        }
        text.push_str("## Answer\nReturn JSON with `body` only.");
        // its own cheap model, from the one resolver of the inherited `model` property: the
        // agent type's, else the `documentation_model` setting, else a hub or cluster default
        let model = self
            .store
            .for_project(&project)
            .agent_model(kodehub_store::docs::DOC_AGENT)
            .await?["value"]
            .as_str()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or("claude-haiku-5-5")
            .to_string();
        let task = AgentTask {
            role: Role::Documentation,
            system: crate::roles::system_for(&self.store, &doc).await?,
            input: text,
            schema: schemas::document(),
            model,
            work_item: None,
            label: format!("document {node}"),
            api_token: None,
            project: None,
        };
        let out = self.run_task(task, kodehub_store::docs::DOC_AGENT).await?;
        let body = out.json["body"]
            .as_str()
            .filter(|b| !b.trim().is_empty())
            .ok_or_else(|| AgentError::Output("the documentation agent returned no body".into()))?;
        let view = self
            .store
            .write_document(
                &node,
                &kodehub_store::docs::DocWrite {
                    body: body.to_string(),
                    by: doc["_id"].as_str().unwrap_or("agents/documentation").into(),
                    human: false,
                    // the version it read, even if the node moved on while it wrote
                    written_against: input["version"].as_str().map(str::to_string),
                    work_item: w["task"]["source_work_item"]
                        .as_str()
                        .or(w["_key"].as_str())
                        .map(str::to_string),
                    reason: (!change_log.is_empty()).then(|| change_log.to_string()),
                },
            )
            .await?;
        let proposed = view["proposals"].as_array().is_some_and(|p| !p.is_empty());
        (self.emit)("document.changed", json!({"node": node}));
        Ok(json!({
            "change_log": if proposed {
                format!("proposed a new document for {node} on top of a person's revision")
            } else {
                format!("documented {node}")
            },
            "document": view["id"], "version": view["version"], "proposed": proposed,
            "mode": input["mode"], "backend": out.backend, "model": out.model,
        }))
    }

    async fn decisions_md(&self, symbols: &BTreeSet<String>) -> Result<String> {
        // decisions are requirements of kind `decision` applying to the code (docs/ontology.md)
        let ids: Vec<String> = symbols
            .iter()
            .flat_map(|s| [format!("code/{s}"), format!("tests/{s}")])
            .collect();
        let rows = self
            .store
            .aql(
                "FOR e IN @@applies_to FILTER e._to IN @ids LET d = DOCUMENT(e._from)
                 FILTER d.kind == 'decision'
                 COLLECT k = d._key, t = d.title, c = d.statement, r = d.rationale
                 RETURN CONCAT('- **', t, '** — ', c, ' (', r, ')')",
                json!({"ids": ids}),
            )
            .await?;
        Ok(if rows.is_empty() {
            "(none)".into()
        } else {
            rows.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        })
    }

    // ------------------------------------------------------------------ execution

    /// Drive an approved proposal to merged / escalated. Safe to call again to resume.
    pub async fn execute(&self, cs_key: &str) -> Result<String> {
        {
            let mut r = self.running.lock().unwrap();
            if !r.insert(cs_key.to_string()) {
                return Ok("already running".into());
            }
        }
        let res = self.drive(cs_key).await;
        self.running.lock().unwrap().remove(cs_key);
        match res {
            Ok(s) => {
                let _ = self
                    .store
                    .patch_proposal(cs_key, json!({"error": null}))
                    .await;
                Ok(s)
            }
            Err(e) => {
                let _ = self
                    .store
                    .patch_proposal(cs_key, json!({"error": e.to_string()}))
                    .await;
                self.activity(cs_key, "orchestrator", &format!("Stopped: {e}"))
                    .await;
                Err(e)
            }
        }
    }

    pub fn is_running(&self, cs_key: &str) -> bool {
        self.running.lock().unwrap().contains(cs_key)
    }

    async fn state(&self, cs_key: &str) -> Result<(Value, ProposalState)> {
        let cs = self.store.get_proposal(cs_key).await?;
        let st: ProposalState = serde_json::from_value(cs["state"].clone())
            .map_err(|e| AgentError::Workflow(e.to_string()))?;
        Ok((cs, st))
    }

    async fn to(&self, cs: &str, s: ProposalState, by: &str, note: &str) -> Result<()> {
        self.store.transition(cs, s, by, note).await?;
        (self.emit)("proposal.updated", json!({"key": cs, "state": s.as_str()}));
        Ok(())
    }

    async fn drive(&self, cs_key: &str) -> Result<String> {
        for _ in 0..40 {
            let (cs, st) = self.state(cs_key).await?;
            let rounds = cs["rounds"].as_i64().unwrap_or(0);
            // what this installation runs for the project (A6): the roles and the test runs
            // it does not run are left to the project's own agents and worker (D-162)
            let project = cs["project"].as_str().unwrap_or_default().to_string();
            let runs = self.store.hub_runs(&project).await?;
            match st {
                ProposalState::Draft => {
                    self.plan(cs_key).await?;
                    return Ok("planned".into());
                }
                ProposalState::Planned => return Ok("awaiting approval".into()),
                ProposalState::Approved => {
                    self.to(
                        cs_key,
                        ProposalState::Building,
                        "orchestrator",
                        "build started",
                    )
                    .await?
                }
                ProposalState::Building => {
                    let has_code = cs["proposals"]
                        .as_object()
                        .map(|o| o.values().any(|p| p["kind"] != "test"))
                        .unwrap_or(false);
                    if cs["skip_to_review"] == json!(true) {
                        // re-approved after out-of-plan changes: proposals are unchanged
                        self.store
                            .patch_proposal(cs_key, json!({"skip_to_review": null}))
                            .await?;
                    } else if !has_code {
                        self.tester(cs_key).await?;
                        let out_of_plan = self.coder(cs_key, &[], "").await?;
                        if !out_of_plan.is_empty() {
                            return self.request_reapproval(cs_key, &out_of_plan).await;
                        }
                    } else if !runs.runs_agent("coding") {
                        // the change goes back to whoever codes for this project
                        let rework = cs["rework"].clone();
                        if self.store.return_for_rework(cs_key, &rework).await? {
                            (self.emit)("work.queued", json!({"key": cs_key, "rework": true}));
                        }
                        return Ok("awaiting rework by the project's own coding agent".into());
                    } else {
                        let rework = cs["rework"].clone();
                        let findings = rework["findings"].as_array().cloned().unwrap_or_default();
                        let failures = rework["failures"].as_str().unwrap_or("").to_string();
                        let out_of_plan = self.coder(cs_key, &findings, &failures).await?;
                        if !out_of_plan.is_empty() {
                            self.store
                                .patch_proposal(cs_key, json!({"rework": null}))
                                .await?;
                            return self.request_reapproval(cs_key, &out_of_plan).await;
                        }
                    }
                    self.store
                        .patch_proposal(cs_key, json!({"rework": null}))
                        .await?;
                    self.to(
                        cs_key,
                        ProposalState::Reviewing,
                        "coder",
                        "proposals ready for review",
                    )
                    .await?;
                }
                ProposalState::Reviewing => {
                    // spec §5.8: when review is off, the reviewing state is skipped
                    if !self.store.blind_review_on(&project).await? {
                        self.to(
                            cs_key,
                            ProposalState::Testing,
                            "orchestrator",
                            "blind review is off for this project",
                        )
                        .await?;
                        continue;
                    }
                    let open = if runs.runs_agent("review") {
                        self.reviewer(cs_key, rounds).await?
                    } else {
                        match self.store.project_review_verdict(cs_key).await? {
                            Some(open) => open,
                            None => {
                                let r = self.store.queue_project_review(cs_key).await?;
                                (self.emit)(
                                    "work.queued",
                                    json!({"key": r["_key"], "agent_type": "review", "review_of": cs_key}),
                                );
                                (self.emit)("proposal.updated", json!({"key": cs_key}));
                                return Ok("awaiting the project's own review agent".into());
                            }
                        }
                    };
                    if open.is_empty() {
                        self.to(cs_key, ProposalState::Testing, "reviewer", "review passed")
                            .await?;
                    } else if rounds >= self.opts.max_rounds {
                        return self
                            .escalate(
                                cs_key,
                                &format!(
                                    "{} review finding(s) still open after {} rounds",
                                    open.len(),
                                    rounds
                                ),
                            )
                            .await;
                    } else {
                        self.store
                            .patch_proposal(cs_key, json!({"rework": {"findings": open}}))
                            .await?;
                        self.to(
                            cs_key,
                            ProposalState::Building,
                            "reviewer",
                            "changes requested",
                        )
                        .await?;
                    }
                }
                ProposalState::Testing => {
                    let (passed, failures) = if runs.testing {
                        self.run_tests(cs_key).await?
                    } else {
                        match self.reported_tests(cs_key).await? {
                            Some(outcome) => outcome,
                            None => {
                                return Ok(
                                    "awaiting test results from the project's own worker".into()
                                )
                            }
                        }
                    };
                    if passed {
                        self.record_decisions(cs_key).await?;
                        self.to(
                            cs_key,
                            ProposalState::Ready,
                            "tester",
                            "all affected tests pass",
                        )
                        .await?;
                    } else if rounds >= self.opts.max_rounds {
                        return self
                            .escalate(
                                cs_key,
                                &format!("tests still failing after {rounds} rounds"),
                            )
                            .await;
                    } else {
                        self.store
                            .patch_proposal(cs_key, json!({"rework": {"failures": failures}}))
                            .await?;
                        self.to(cs_key, ProposalState::Building, "tester", "tests failing")
                            .await?;
                    }
                }
                ProposalState::Ready => {
                    if !self.opts.auto_merge {
                        return Ok("ready".into());
                    }
                    match self.merge(cs_key).await {
                        Ok(()) => return Ok("merged".into()),
                        // tests went stale (e.g. another merge changed a dependency): re-test
                        // instead of dead-ending in `ready` (review M6 #9)
                        Err(AgentError::Store(kodehub_store::StoreError::Conflict(m)))
                            if m.contains("tests_ok=false") =>
                        {
                            self.to(
                                cs_key,
                                ProposalState::Testing,
                                "orchestrator",
                                "tests stale at merge time — re-testing",
                            )
                            .await?;
                        }
                        Err(e) => return Err(e),
                    }
                }
                ProposalState::Accepted => return Ok("merged".into()),
                ProposalState::Rejected => return Ok("rejected".into()),
                ProposalState::Escalated => return Ok("escalated".into()),
            }
        }
        Err(AgentError::Workflow("workflow did not converge".into()))
    }

    /// The coder touched symbols the human did not approve: add them to the plan (flagged) and
    /// send the proposal back for re-approval (review M6 #13).
    async fn request_reapproval(&self, cs_key: &str, out_of_plan: &[String]) -> Result<String> {
        let cs = self.store.get_proposal(cs_key).await?;
        let mut plan = cs["plan"].clone();
        if let Some(ch) = plan["changes"].as_array_mut() {
            for k in out_of_plan {
                let p = &cs["proposals"][k];
                ch.push(json!({"symbol": if p["new"] == json!(true) { Value::Null } else { json!(k) },
                               "display_name": p["display_name"], "kind": p["kind"], "language": p["language"],
                               "action": if p["new"] == json!(true) { "add" } else { "modify" },
                               "component": p["component"], "description": "added by the coder outside the approved plan",
                               "out_of_plan": true}));
            }
        }
        self.store
            .patch_proposal(cs_key, json!({"plan": plan, "skip_to_review": true}))
            .await?;
        self.to(
            cs_key,
            ProposalState::Planned,
            "orchestrator",
            "coder changed symbols outside the approved plan — re-approval needed",
        )
        .await?;
        self.activity(
            cs_key,
            "orchestrator",
            &format!(
                "Out-of-plan changes need your approval: {}",
                out_of_plan.join(", ")
            ),
        )
        .await;
        Ok("awaiting re-approval".into())
    }

    async fn escalate(&self, cs_key: &str, why: &str) -> Result<String> {
        let cs = self.store.get_proposal(cs_key).await?;
        let d = self
            .store
            .create_decision(
                json!({"title": format!("Escalated: {}", cs["title"].as_str().unwrap_or(cs_key)),
                       "choice": "Escalate to the human — agents could not reach consensus.",
                       "rationale": why, "made_by": "orchestrator", "work_item": cs_key}),
                &[],
            )
            .await?;
        let mut decisions = cs["decisions"].as_array().cloned().unwrap_or_default();
        decisions.push(d["_id"].clone());
        self.store
            .patch_proposal(cs_key, json!({"decisions": decisions}))
            .await?;
        self.to(cs_key, ProposalState::Escalated, "orchestrator", why)
            .await?;
        self.activity(
            cs_key,
            "orchestrator",
            &format!("Escalated to human: {why}"),
        )
        .await;
        Ok("escalated".into())
    }

    /// May an agent type take an action in the active project (D-062)? Unknown types may not.
    async fn may(&self, agent_type: &str, permission: &str) -> bool {
        self.store
            .agent_may(agent_type, permission)
            .await
            .unwrap_or(false)
    }

    /// Tester: tests from requirements and signatures only (never function bodies).
    async fn tester(&self, cs_key: &str) -> Result<()> {
        if !self.may("test_author", "write_tests").await {
            self.activity(
                cs_key,
                "tester",
                "The test author may not write tests in this project; no tests proposed",
            )
            .await;
            return Ok(());
        }
        let cs = self.store.get_proposal(cs_key).await?;
        let reqs = str_list(&cs["requirements"]);
        let g = self.store.load_code_graph().await?;
        let relevant = relevant_symbols(&self.store, &g, &reqs).await?;
        let input = format!(
            "## Mission\n{}\n\n## Requirements\n{}\n## Approved plan\n{}\n\n## Public signatures and data shapes (function bodies deliberately hidden)\n{}\n## Task\nWrite the tests the requirements call for that do not exist yet (especially for anything that changed). Return JSON `tests` (each: display_name, language, body, verifies [requirement keys], tests_for [symbol keys], description) and `notes`.",
            mission(&self.store).await?,
            requirements_md(&self.store, &reqs, true).await?,
            serde_json::to_string_pretty(&cs["plan"]).unwrap_or_default(),
            code_md(&g, &relevant, false, true),
        );
        let out = self
            .call(
                Role::Tester,
                "write tests",
                input,
                schemas::tests(),
                Some(cs_key),
            )
            .await?;
        for t in out.json["tests"].as_array().cloned().unwrap_or_default() {
            let lang: Language =
                serde_json::from_value(t["language"].clone()).unwrap_or(Language::Rust);
            let tests_for: Vec<String> = str_list(&t["tests_for"])
                .into_iter()
                .filter_map(|k| self.store.db.pkey(key_of(&k)).ok())
                .filter(|k| g.symbols.contains_key(k))
                .collect();
            let component = self.component_of(tests_for.first()).await?;
            self.store
                .propose_version(
                    cs_key,
                    &ProposeVersion {
                        symbol: None,
                        display_name: Some(
                            t["display_name"]
                                .as_str()
                                .unwrap_or("test_unnamed")
                                .to_string(),
                        ),
                        kind: Some(Kind::Test),
                        language: Some(lang),
                        visibility: None,
                        signature: String::new(),
                        body: t["body"].as_str().unwrap_or("").to_string(),
                        attributes: None,
                        component,
                        member_of: None,
                        verifies: str_list(&t["verifies"])
                            .into_iter()
                            .map(|k| key_of(&k).to_string())
                            .collect(),
                        tests_for,
                        description: t["description"].as_str().map(String::from),
                        by: Some("tester".into()),
                    },
                )
                .await?;
        }
        self.activity(
            cs_key,
            "tester",
            &format!(
                "Proposed {} test(s) from the requirements",
                out.json["tests"].as_array().map(|a| a.len()).unwrap_or(0)
            ),
        )
        .await;
        Ok(())
    }

    async fn component_of(&self, sym: Option<&String>) -> Result<Option<String>> {
        let Some(s) = sym else { return Ok(None) };
        let rows = self
            .store
            .aql("FOR e IN @@contains FILTER e._to IN [CONCAT('code/', @s), CONCAT('tests/', @s)] AND STARTS_WITH(e._from, 'components/') RETURN PARSE_IDENTIFIER(e._from).key", json!({"s": s}))
            .await?;
        Ok(rows.first().and_then(Value::as_str).map(String::from))
    }

    /// Coder: initial implementation or rework for findings / failing tests.
    /// Returns symbols touched outside the approved plan (initial implementation only).
    async fn coder(&self, cs_key: &str, findings: &[Value], failures: &str) -> Result<Vec<String>> {
        let cs = self.store.get_proposal(cs_key).await?;
        let reqs = str_list(&cs["requirements"]);
        let g = self.store.load_code_graph().await?;
        let mut relevant = relevant_symbols(&self.store, &g, &reqs).await?;
        for c in cs["plan"]["changes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            if let Some(s) = c["symbol"].as_str() {
                relevant.insert(s.to_string());
            }
        }
        let proposals = cs["proposals"].clone();
        let current_props: String = proposals
            .as_object()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|(k, p)| {
                format!(
                    "#### `{}` (key `{k}`, {} {}, {})\nsignature: `{}`\n```{}\n{}\n```\n",
                    p["display_name"].as_str().unwrap_or(k),
                    p["language"].as_str().unwrap_or(""),
                    p["kind"].as_str().unwrap_or(""),
                    if p["new"] == json!(true) {
                        "new"
                    } else {
                        "modified"
                    },
                    p["signature"].as_str().unwrap_or(""),
                    p["language"].as_str().unwrap_or(""),
                    p["body"].as_str().unwrap_or("")
                )
            })
            .collect();
        let mut task = String::from("Implement the approved plan. Propose a complete new version for every symbol you add or change (not for tests).");
        if !findings.is_empty() {
            task = format!(
                "The blind reviewer raised these findings. Fix them in code (propose updated versions) or dispute them; respond to every finding id.\n{}",
                findings.iter().map(|f| format!("- `{}` [{}] {} — {}", f["id"].as_str().unwrap_or(""), f["severity"].as_str().unwrap_or(""), f["location"].as_str().unwrap_or(""), f["finding"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n")
            );
        }
        if !failures.is_empty() {
            task = format!("These tests fail against your proposals. Fix the code (tests come from the requirements; only dispute a test if it contradicts a requirement).\n```\n{failures}\n```");
        }
        let input = format!(
            "## Mission\n{}\n\n## Requirements\n{}\n## Decisions\n{}\n\n## Approved plan\n{}\n\n## Current code\n{}\n## Proposals in this proposal so far (tests included)\n{}\n## Task\n{}\n\nReturn JSON: `changes` (each: symbol = existing key or \"\" for new, display_name, kind, language, signature, body, attributes_json = JSON object as a string or \"\" to keep existing attributes, component, member_of, description), `responses` (finding_id, action fixed|disputed, explanation) and `notes`.",
            mission(&self.store).await?,
            requirements_md(&self.store, &reqs, true).await?,
            self.decisions_md(&relevant).await?,
            serde_json::to_string_pretty(&cs["plan"]).unwrap_or_default(),
            code_md(&g, &relevant, true, false),
            if current_props.is_empty() { "(none)".into() } else { current_props },
            task,
        );
        let label = if findings.is_empty() && failures.is_empty() {
            "implement plan".to_string()
        } else {
            format!("rework round {}", cs["rounds"])
        };
        let out = self
            .call(Role::Coder, &label, input, schemas::code(), Some(cs_key))
            .await?;
        let mut n = 0;
        let mut refused: Vec<String> = Vec::new();
        let mut out_of_plan: Vec<String> = Vec::new();
        let initial = findings.is_empty() && failures.is_empty();
        let plan_syms: BTreeSet<String> = cs["plan"]["changes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .flat_map(|c| {
                [
                    c["symbol"].as_str().map(String::from),
                    c["display_name"].as_str().map(String::from),
                ]
            })
            .flatten()
            .collect();
        for c in out.json["changes"].as_array().cloned().unwrap_or_default() {
            let sym = c["symbol"]
                .as_str()
                .map(key_of)
                .filter(|s| !s.is_empty())
                .and_then(|s| self.store.db.pkey(s).ok())
                .filter(|s| g.symbols.contains_key(s));
            // tests belong to the tester (written from requirements); the coder may not change
            // them (review M6 #5)
            // resolve by name too: `symbol: ""` + an existing display name is a modification
            let lang_hint: Option<Language> = serde_json::from_value(c["language"].clone()).ok();
            let by_name = c["display_name"].as_str().and_then(|n| {
                g.symbols.values().find(|s| {
                    s.display_name == n && lang_hint.map(|l| l == s.language).unwrap_or(true)
                })
            });
            let sym = sym.or_else(|| by_name.map(|s| s.id.clone()));
            let targets_test = c["kind"] == json!("test")
                || sym
                    .as_ref()
                    .and_then(|k| g.symbols.get(k))
                    .map(|s| s.kind == Kind::Test)
                    .unwrap_or(false);
            // what the coding agent type may do in this project (D-062): by default it never
            // touches tests, and new code needs `author_new_code`, changes `modify_code`
            let needed = if targets_test {
                if sym.is_some() {
                    "modify_tests"
                } else {
                    "write_tests"
                }
            } else if sym.is_some() {
                "modify_code"
            } else {
                "author_new_code"
            };
            if !self.may("coding", needed).await {
                refused.push(c["display_name"].as_str().unwrap_or("?").to_string());
                continue;
            }
            let name = c["display_name"].as_str().unwrap_or("").to_string();
            let in_plan = sym.as_ref().map(|k| plan_syms.contains(k)).unwrap_or(false)
                || plan_syms.contains(&name);
            let attrs_s = c["attributes_json"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string();
            let attributes = if attrs_s.is_empty() {
                // keep existing attributes (or the ones already proposed)
                sym.as_ref().and_then(|k| {
                    proposals
                        .get(k)
                        .map(|p| p["attributes"].clone())
                        .or_else(|| {
                            g.symbols
                                .get(k)
                                .and_then(|s| g.version(&s.version).ok())
                                .map(|v| v.attributes.clone())
                        })
                })
            } else {
                Some(serde_json::from_str::<Value>(&attrs_s).map_err(|e| {
                    AgentError::Output(format!("attributes_json for {}: {e}", c["display_name"]))
                })?)
            };
            let kind: Option<Kind> = serde_json::from_value(c["kind"].clone()).ok();
            let lang: Option<Language> = serde_json::from_value(c["language"].clone()).ok();
            let member_of = c["member_of"]
                .as_str()
                .map(key_of)
                .filter(|s| !s.is_empty())
                .map(String::from);
            self.store
                .propose_version(
                    cs_key,
                    &ProposeVersion {
                        symbol: sym.clone(),
                        display_name: c["display_name"].as_str().map(String::from),
                        kind,
                        language: lang,
                        visibility: None,
                        signature: c["signature"].as_str().unwrap_or("").to_string(),
                        body: c["body"].as_str().unwrap_or("").to_string(),
                        attributes,
                        component: c["component"]
                            .as_str()
                            .map(key_of)
                            .filter(|s| !s.is_empty())
                            .map(String::from),
                        member_of,
                        verifies: vec![],
                        tests_for: vec![],
                        description: c["description"].as_str().map(String::from),
                        by: Some("coder".into()),
                    },
                )
                .await?;
            n += 1;
            // round 0: anything outside the plan needs re-approval; later rounds: modifying an
            // existing symbol outside the plan does (new helpers are flagged, final review #11)
            let modifies_existing = sym
                .as_ref()
                .map(|k| g.symbols.contains_key(k))
                .unwrap_or(false);
            if !in_plan && (initial || modifies_existing) {
                let p = self.store.get_proposal(cs_key).await?;
                let key = p["proposals"]
                    .as_object()
                    .and_then(|o| {
                        o.iter()
                            .find(|(_, v)| v["display_name"] == json!(name))
                            .map(|(k, _)| k.clone())
                    })
                    .unwrap_or(name.clone());
                out_of_plan.push(key);
            }
        }
        if !refused.is_empty() {
            self.activity(
                cs_key,
                "orchestrator",
                &format!(
                    "Refused coder changes to tests (tests are the tester's): {}",
                    refused.join(", ")
                ),
            )
            .await;
        }
        // Coder responses are kept for the Decision log — never shown to the reviewer.
        let mut responses = cs["coder_responses"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for r in out.json["responses"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            if let Some(id) = r["finding_id"].as_str() {
                responses.insert(id.to_string(), r.clone());
            }
        }
        self.store
            .patch_proposal(cs_key, json!({"coder_responses": responses}))
            .await?;
        self.activity(
            cs_key,
            "coder",
            &format!("Proposed {n} version(s) ({label})"),
        )
        .await;
        Ok(out_of_plan)
    }

    /// Blind review. Input = mission + requirements + diff + tests + the reviewer's own previous
    /// findings. Returns the findings that still require rework.
    async fn reviewer(&self, cs_key: &str, round: i64) -> Result<Vec<Value>> {
        if !self.may("review", "review_code").await {
            return Err(AgentError::Workflow(
                "the review agent type may not review code in this project; with blind review on, nothing can be accepted".into(),
            ));
        }
        let cs = self.store.get_proposal(cs_key).await?;
        let reqs = str_list(&cs["requirements"]);
        let g = self.store.load_code_graph().await?;
        let verifying: BTreeSet<String> = self
            .store
            .aql(
                "FOR e IN @@verified_by FILTER e._from IN @r RETURN PARSE_IDENTIFIER(e._to).key",
                json!({"r": reqs.iter().map(|r| format!("requirements/{r}")).collect::<Vec<_>>()}),
            )
            .await?
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        let previous: Vec<Value> = cs["reviews"]
            .as_array()
            .and_then(|r| r.last())
            .and_then(|r| r["findings"].as_array().cloned())
            .unwrap_or_default();
        let prev_md = if previous.is_empty() {
            "(first review)".to_string()
        } else {
            previous
                .iter()
                .map(|f| {
                    format!(
                        "- id `{}` [{}] {} — {} (status was: {})",
                        f["id"].as_str().unwrap_or(""),
                        f["severity"].as_str().unwrap_or(""),
                        f["location"].as_str().unwrap_or(""),
                        f["finding"].as_str().unwrap_or(""),
                        f["status"].as_str().unwrap_or("")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let input = format!(
            "## Mission\n{}\n\n## Requirements\n{}\n## Diff (proposed versions)\n{}\n## Tests\n{}\n## Your findings from the previous round\n{}\n\n## Task\nReview round {}. Return JSON `verdict`, `summary`, `findings` (id = previous id or \"\" for new, severity, location, finding, status).",
            mission(&self.store).await?,
            requirements_md(&self.store, &reqs, false).await?,
            diff_md(&g, &cs["proposals"]),
            tests_md(&g, &cs["proposals"], &{
                // every test the change affects, not only those verifying its requirements
                let mut all = verifying.clone();
                if let Ok((og, touched)) = self.store.overlay_graph(cs_key).await {
                    if let Ok(a) = self.store.affected_tests(cs_key, &og, &touched).await {
                        all.extend(a.into_iter().filter(|t| g.symbols.contains_key(t)));
                    }
                }
                all
            }),
            prev_md,
            round + 1,
        );
        let out = self
            .call(
                Role::Reviewer,
                &format!("blind review round {}", round + 1),
                input,
                schemas::review(),
                Some(cs_key),
            )
            .await?;
        // merge: previous findings keep their ids; anything not mentioned stays as it was
        let mut merged: BTreeMap<String, Value> = BTreeMap::new();
        for f in &previous {
            if let Some(id) = f["id"].as_str() {
                merged.insert(id.to_string(), f.clone());
            }
        }
        let mut new_findings = Vec::new();
        for f in out.json["findings"].as_array().cloned().unwrap_or_default() {
            let id = f["id"].as_str().unwrap_or("").to_string();
            if !id.is_empty() && merged.contains_key(&id) {
                let e = merged.get_mut(&id).unwrap();
                e["status"] = f["status"].clone();
                if f["status"] == "resolved" {
                    e["resolution"] = json!(format!("resolved in review round {}", round + 1));
                }
            } else {
                let mut nf = f.clone();
                nf["id"] = json!("");
                nf["status"] = json!("open");
                new_findings.push(nf);
            }
        }
        let mut all: Vec<Value> = merged.into_values().collect();
        all.extend(new_findings);
        let review = self
            .store
            .submit_review(
                cs_key,
                &all,
                out.json["summary"].as_str().unwrap_or(""),
                "reviewer",
                "engine_reviewer",
            )
            .await?;
        let open: Vec<Value> = review["findings"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| {
                f["status"] == "open" && (f["severity"] == "blocking" || f["severity"] == "major")
            })
            .collect();
        self.activity(
            cs_key,
            "reviewer",
            &format!(
                "Blind review round {}: {} finding(s), {} need rework",
                round + 1,
                review["findings"].as_array().map(|a| a.len()).unwrap_or(0),
                open.len()
            ),
        )
        .await;
        Ok(open)
    }

    /// Run affected tests on the proposed closure. Returns (all passed, failure report).
    async fn run_tests(&self, cs_key: &str) -> Result<(bool, String)> {
        let (g, touched) = self.store.overlay_graph(cs_key).await?;
        let affected = self.store.affected_tests(cs_key, &g, &touched).await?;
        self.set_status(Role::Tester, "working", "run affected tests", Some(cs_key));
        let outcomes = self
            .runner
            .run_tests(&self.store, &g, &affected, false, Some(cs_key), None)
            .await;
        self.set_status(Role::Tester, "idle", "run affected tests", Some(cs_key));
        let outcomes = outcomes?;
        for o in &outcomes {
            (self.emit)(
                "test.result",
                json!({"test": o.test, "name": o.name, "status": o.status, "work_item": cs_key, "cached": o.cached}),
            );
        }
        self.store
            .patch_proposal(cs_key, json!({"test_results": outcomes}))
            .await?;
        let failed: Vec<_> = outcomes.iter().filter(|o| o.status != "pass").collect();
        let report = failed
            .iter()
            .map(|o| {
                format!(
                    "--- {} ({})\n{}",
                    o.name,
                    o.language.as_str(),
                    o.output.chars().take(3000).collect::<String>()
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        self.activity(
            cs_key,
            "tester",
            &format!(
                "{} of {} affected test(s) pass",
                outcomes.len() - failed.len(),
                outcomes.len()
            ),
        )
        .await;
        Ok((failed.is_empty() && !outcomes.is_empty(), report))
    }

    /// The affected tests of a project this installation does not test: their formal results
    /// are the ones the project's own worker reported for the proposed versions
    /// (`POST /api/test-results` with `work_item`). `None` while any is still to come;
    /// otherwise (all passed, failure report), as [`Engine::run_tests`] gives it.
    async fn reported_tests(&self, cs_key: &str) -> Result<Option<(bool, String)>> {
        let (checks, g, _) = self.store.accept_checks(cs_key).await?;
        let name = |t: &String| {
            g.symbols
                .get(t)
                .map(|s| s.display_name.clone())
                .unwrap_or_else(|| t.clone())
        };
        if !checks.failing_tests.is_empty() {
            let report = checks
                .failing_tests
                .iter()
                .map(|t| format!("--- {} failed (reported by the project's worker)", name(t)))
                .collect::<Vec<_>>()
                .join("\n");
            self.activity(
                cs_key,
                "tester",
                &format!(
                    "{} of {} affected test(s) failed in the results the project's worker reported",
                    checks.failing_tests.len(),
                    checks.affected_tests.len()
                ),
            )
            .await;
            self.store
                .patch_proposal(cs_key, json!({"waiting_for": null}))
                .await?;
            return Ok(Some((false, report)));
        }
        if checks.affected_tests.is_empty() {
            return Ok(Some((
                false,
                "no test reaches this change: a change needs a test that tests it".into(),
            )));
        }
        if !checks.missing_tests.is_empty() {
            let cs = self.store.get_proposal(cs_key).await?;
            let missing: Vec<String> = checks.missing_tests.iter().map(name).collect();
            if cs["waiting_for"] != "test_results" || cs["missing_tests"] != json!(missing) {
                self.store
                    .patch_proposal(
                        cs_key,
                        json!({"waiting_for": "test_results", "missing_tests": missing}),
                    )
                    .await?;
                self.activity(
                    cs_key,
                    "tester",
                    &format!(
                        "This installation does not run this project's tests: waiting for the \
                         project's own worker to report {} of {} affected test(s) for this \
                         change (POST /api/test-results with work_item)",
                        checks.missing_tests.len(),
                        checks.affected_tests.len()
                    ),
                )
                .await;
            }
            return Ok(None);
        }
        self.store
            .patch_proposal(cs_key, json!({"waiting_for": null, "missing_tests": null}))
            .await?;
        self.activity(
            cs_key,
            "tester",
            &format!(
                "{} of {} affected test(s) pass (formal results reported by the project's worker)",
                checks.affected_tests.len(),
                checks.affected_tests.len()
            ),
        )
        .await;
        Ok(Some((true, String::new())))
    }

    /// Record a Decision for every blocking/major finding that was resolved.
    async fn record_decisions(&self, cs_key: &str) -> Result<()> {
        let cs = self.store.get_proposal(cs_key).await?;
        let responses = cs["coder_responses"].clone();
        let mut seen: BTreeMap<String, Value> = BTreeMap::new();
        for r in cs["reviews"].as_array().cloned().unwrap_or_default() {
            for f in r["findings"].as_array().cloned().unwrap_or_default() {
                if let Some(id) = f["id"].as_str() {
                    seen.insert(id.to_string(), f.clone());
                }
            }
        }
        let touched: Vec<String> = cs["proposals"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter(|(_, p)| p["kind"] != "test" && p["new"] != json!(true))
                    .map(|(k, _)| format!("code/{k}"))
                    .collect()
            })
            .unwrap_or_default();
        let mut decisions = cs["decisions"].as_array().cloned().unwrap_or_default();
        for (id, f) in seen {
            let sev = f["severity"].as_str().unwrap_or("");
            if !(sev == "blocking" || sev == "major") || f["status"] != "resolved" {
                continue;
            }
            let resp = &responses[&id];
            let location = f["location"].as_str().unwrap_or("");
            let justifies: Vec<String> = touched
                .iter()
                .filter(|t| {
                    location.is_empty()
                        || location.contains(t.trim_start_matches("code/"))
                        || cs["proposals"][t.trim_start_matches("code/")]["display_name"]
                            .as_str()
                            .map(|n| location.contains(n))
                            .unwrap_or(false)
                })
                .cloned()
                .collect();
            let justifies = if justifies.is_empty() {
                touched.clone()
            } else {
                justifies
            };
            let d = self
                .store
                .create_decision(
                    json!({
                        "title": format!("Review: {}", truncate(f["finding"].as_str().unwrap_or(""), 90)),
                        "choice": resp["explanation"].as_str().unwrap_or("Fixed in code during rework."),
                        "rationale": format!("Blind reviewer ({sev}) at {location}: {}. Coder {}: {}. Reviewer confirmed it resolved.",
                            f["finding"].as_str().unwrap_or(""), resp["action"].as_str().unwrap_or("fixed"), resp["explanation"].as_str().unwrap_or("see the proposal")),
                        "alternatives": [f["finding"]],
                        "made_by": "agents:coder+reviewer",
                        "work_item": cs_key,
                        "finding": id,
                    }),
                    &justifies,
                )
                .await?;
            decisions.push(d["_id"].clone());
            self.activity(
                cs_key,
                "orchestrator",
                &format!("Decision recorded: {}", d["title"].as_str().unwrap_or("")),
            )
            .await;
        }
        self.store
            .patch_proposal(cs_key, json!({"decisions": decisions}))
            .await?;
        Ok(())
    }

    pub async fn merge(&self, cs_key: &str) -> Result<()> {
        self.store
            .accept_proposal(cs_key, "orchestrator", false)
            .await?;
        let cs = self.store.get_proposal(cs_key).await?;
        // the hub accepted this itself (no API call was made): say so in the audit trail
        if let Err(e) = self
            .store
            .audit_hub(
                "internal/orchestrator",
                cs["project"].as_str(),
                "proposal.accepted",
                json!({"work_item": cs_key, "release": cs["accepted_into"],
                       "versions": cs["accepted_versions"], "submitted_by": cs["submitted_by"]}),
            )
            .await
        {
            tracing::warn!("audit of the acceptance of {cs_key} failed: {e}");
        }
        (self.emit)(
            "proposal.updated",
            json!({"key": cs_key, "state": "merged"}),
        );
        (self.emit)(
            "node.changed",
            json!({"change": "merged", "work_item": cs_key}),
        );
        self.activity(
            cs_key,
            "orchestrator",
            "Promoted — every candidate became stable in one transaction",
        )
        .await;
        // (not for a project whose builds this installation does not run, A6)
        let builds = match cs["project"].as_str() {
            Some(p) => self
                .store
                .hub_runs(p)
                .await
                .map(|r| r.build_release)
                .unwrap_or(true),
            None => true,
        };
        if self.opts.warm_cache && builds {
            let touched: Vec<String> = cs["accepted_versions"]
                .as_object()
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default();
            self.warm(&touched).await;
        }
        Ok(())
    }

    /// Pre-build run-now harnesses for touched runnable functions and their dependents.
    pub async fn warm(&self, touched: &[String]) {
        let Ok(g) = self.store.load_code_graph().await else {
            return;
        };
        let mut targets: BTreeSet<String> = BTreeSet::new();
        for t in touched {
            targets.insert(t.clone());
            targets.extend(g.dependents(t));
        }
        for t in targets {
            if kodehub_render::runnable(&g, &t).is_ok() {
                let lang = g.symbols[&t].language;
                if let Ok(b) = self
                    .runner
                    .build(
                        &g,
                        &BuildTarget::Run {
                            language: lang,
                            symbol: t.clone(),
                        },
                    )
                    .await
                {
                    if !b.cache_hit {
                        let _ = self
                            .runner
                            .record_artifact(&self.store, &b, &g, std::slice::from_ref(&t))
                            .await;
                    }
                }
            }
        }
        (self.emit)(
            "agent.activity",
            json!({"role": "orchestrator", "message": "Build cache warmed"}),
        );
    }

    // ------------------------------------------------------------------ chat

    pub async fn chat(&self, message: &str, references: &[String]) -> Result<Value> {
        let reqs = self.store.coverage(None).await?;
        let req_list: String = reqs
            .requirements
            .iter()
            .map(|r| format!("- `{}` {} — {} [{}]", r.key, r.title, r.statement, r.status))
            .collect::<Vec<_>>()
            .join("\n");
        let mut refs = String::new();
        for r in references {
            if let Ok(n) = self.store.get_node(r).await {
                refs.push_str(&format!("- `{r}`: {}\n", truncate(&n.to_string(), 1500)));
            }
        }
        let chat_id = main_chat(&self.store).await?;
        let history = self
            .store
            .aql(
                "FOR e IN @@has_message FILTER e._from == @c LET m = DOCUMENT(e._to)
                   SORT m.created_at DESC LIMIT 8 RETURN MERGE(m, m.data)",
                json!({"c": chat_id}),
            )
            .await?;
        let hist: String = history
            .iter()
            .rev()
            .map(|m| {
                format!(
                    "{}: {}",
                    m["role"].as_str().unwrap_or(""),
                    m["text"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let input = format!(
            "## Mission\n{}\n\n## Requirements\n{}\n\n## Referenced nodes\n{}\n\n## Recent conversation\n{}\n\n## Human says\n{}\n\n## Task\nReply briefly. If the human asks for a behaviour change, choose an action: `add_edge_case` / `add_example` (set `requirement` key, `description`, `input_json`, `expected_json`), `create_requirement` (`title`, `statement`), or `open_proposal` (`title`, `description` as intent, `requirement` optional). Otherwise action `none`. Unused fields are \"\".",
            mission(&self.store).await?, req_list, if refs.is_empty() { "(none)".into() } else { refs }, hist, message
        );
        self.store
            .chat_message(
                &chat_id,
                "human",
                message,
                json!({"role": "human", "references": references}),
                references,
            )
            .await?;
        let out = self
            .call(Role::Orchestrator, "chat", input, schemas::chat(), None)
            .await?;
        let a = out.json.clone();
        // Requirement changes proposed in chat wait for a human click (review M6 #19): the
        // orchestrator never edits requirements on its own.
        let proposal = if a["action"].as_str().unwrap_or("none") != "none" {
            a.clone()
        } else {
            Value::Null
        };
        let reply = json!({"role": "orchestrator", "action": a["action"], "proposal": proposal,
                           "status": if proposal.is_null() { "none" } else { "pending" }});
        let saved = self
            .store
            .chat_message(
                &chat_id,
                "orchestrator",
                a["reply"].as_str().unwrap_or(""),
                reply,
                &[],
            )
            .await?;
        let saved = flatten_message(saved);
        (self.emit)(
            "agent.activity",
            json!({"role": "orchestrator", "message": "chat reply", "chat": true}),
        );
        Ok(saved)
    }

    /// Apply (or discard) an action the orchestrator proposed in chat. Only a human calls this.
    pub async fn apply_chat_action(&self, message_key: &str, apply: bool) -> Result<Value> {
        let msg = flatten_message(
            self.store
                .db
                .get("agent_chat_msgs", key_of(message_key), None)
                .await?,
        );
        if msg["status"] != json!("pending") {
            return Err(AgentError::Workflow(
                "this proposal was already handled".into(),
            ));
        }
        if !apply {
            return set_message_status(&self.store, &msg, json!({"status": "discarded"})).await;
        }
        let a = msg["proposal"].clone();
        let parse = |s: &str| -> Value {
            serde_json::from_str(s).unwrap_or_else(|_| {
                if s.is_empty() {
                    Value::Null
                } else {
                    json!(s)
                }
            })
        };
        let mut work_item: Option<String> = None;
        match a["action"].as_str().unwrap_or("none") {
            "add_edge_case" | "add_example" => {
                let req = key_of(a["requirement"].as_str().unwrap_or("")).to_string();
                let field = if a["action"] == "add_edge_case" {
                    "edge_cases"
                } else {
                    "examples"
                };
                let cur = self.store.db.get("requirements", &req, None).await?;
                let mut list = cur[field].as_array().cloned().unwrap_or_default();
                list.push(json!({"description": a["description"], "input": parse(a["input_json"].as_str().unwrap_or("")), "expected": parse(a["expected_json"].as_str().unwrap_or(""))}));
                let (_, changed) = self
                    .store
                    .update_requirement(
                        &req,
                        &json!({field: list}),
                        "human (proposed by orchestrator)",
                        true,
                    )
                    .await?;
                if changed {
                    let rid = self.store.db.pid("requirements", &req)?;
                    (self.emit)(
                        "node.changed",
                        json!({"id": rid, "change": "requirement_edited"}),
                    );
                    // the edit becomes work for a coding agent (like any requirement edit)
                    let w = self
                        .store
                        .enqueue(&kodehub_store::queue::NewWorkItem {
                            project: self.store.db.require_project()?,
                            agent_type: "coding".into(),
                            kind: "requirement_changed".into(),
                            target: Some(rid),
                            priority: kodehub_store::queue::PRIORITY_HIGH,
                            task: json!({"requirement": req, "edited_by": "human (proposed by orchestrator)"}),
                            requested_by: Some("human".into()),
                            ..Default::default()
                        })
                        .await?;
                    work_item = w["_key"].as_str().map(str::to_string);
                }
            }
            "create_requirement" => {
                let r = self
                    .store
                    .create_requirement(json!({"title": a["title"], "statement": a["statement"]}))
                    .await?;
                (self.emit)("node.changed", json!({"id": r["_id"], "change": "created"}));
            }
            "open_proposal" => {
                let req: Vec<String> = a["requirement"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| vec![key_of(s).to_string()])
                    .unwrap_or_default();
                // a change asked for in chat is a work item with a proposal, planned now
                let w = self
                    .store
                    .enqueue(&kodehub_store::queue::NewWorkItem {
                        project: self.store.db.require_project()?,
                        agent_type: "coding".into(),
                        kind: "chat_request".into(),
                        task: json!({"title": a["title"], "description": a["description"]}),
                        requested_by: Some("human".into()),
                        ..Default::default()
                    })
                    .await?;
                let k = w["_key"].as_str().unwrap_or_default().to_string();
                self.store
                    .open_proposal(
                        &k,
                        a["title"].as_str().unwrap_or("Change"),
                        a["description"].as_str().unwrap_or(""),
                        &req,
                        "orchestrator",
                    )
                    .await?;
                self.plan(&k).await?;
                work_item = Some(k);
            }
            _ => {}
        }
        set_message_status(
            &self.store,
            &msg,
            json!({"status": "applied", "work_item": work_item}),
        )
        .await
    }
}

/// The project's conversation between humans and the orchestrator (an `agent_chats` thread).
pub async fn main_chat(store: &Store) -> Result<String> {
    let key = store.db.pkey("main")?;
    let id = format!("agent_chats/{key}");
    if store.get_node(&id).await.is_err() {
        store
            .db
            .insert_ignore(
                "agent_chats",
                &json!({"_key": key, "kind": "conversation", "title": "Ask Kodehub",
                        "created_at": now_iso()}),
                None,
            )
            .await?;
        store.own(&id).await?;
    }
    Ok(id)
}

/// A chat message with its `data` (role, action, proposal, status) at the top level.
pub fn flatten_message(m: Value) -> Value {
    let mut out = m.clone();
    if let Some(d) = m["data"].as_object() {
        for (k, v) in d {
            out[k] = v.clone();
        }
    }
    out
}

/// Record what happened to a proposal made in chat (bookkeeping on the message; its text never
/// changes).
async fn set_message_status(store: &Store, msg: &Value, status: Value) -> Result<Value> {
    let mut data = msg["data"].clone();
    if let Some(o) = status.as_object() {
        for (k, v) in o {
            data[k] = v.clone();
        }
    }
    let key = msg["_key"].as_str().unwrap_or_default();
    let v = store
        .db
        .patch("agent_chat_msgs", key, &json!({"data": data}), None)
        .await?;
    Ok(flatten_message(v))
}

fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}
