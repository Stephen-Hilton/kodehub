//! The environment agent (doc 06, D-059, D-060, D-190): deploys releases through gates.
//!
//! A gate is the checks on the promotion edges into an environment or group (decisions.md
//! D-027: deterministic, recorded on the deployment and in its deploy logs):
//!
//! - `build`: the release builds for every target (Rust lib + Python package).
//! - `tests`: every test passes; no requirement fails or is unverified; no orphans; the tests
//!   of live use cases are in the release.
//! - `smoke`: every test is executed again.
//! - and, where the edge or the environment asks for it, a person's sign-off.
//!
//! Hotfixes and rollbacks deploy straight into the environment they fix and pass its gate.
//! Deploying into one environment is its scripts (`before`, `deploy`, `after`) in a throwaway
//! container or on a machine of the customer's; without a `deploy` script, its deployers. A
//! group's deployment is one part per member it goes to, in the group's order; it succeeds
//! when what the group requires has. Kodehub runs the scripts and keeps their record; what
//! they do to live traffic is theirs.

use std::collections::{BTreeMap, BTreeSet};

use futures::future::BoxFuture;

use kodehub_core::model::{now_iso, Kind, Language};
use kodehub_core::CodeGraph;
use kodehub_runner::{BuildTarget, Runner};
use kodehub_store::env_plan::{env_key, Part};
use kodehub_store::Store;
use serde_json::{json, Value};

use crate::{AgentError, Result};

pub struct EnvironmentAgent<'a> {
    pub store: &'a Store,
    pub runner: &'a Runner,
}

fn ended(d: &Value) -> bool {
    matches!(d["state"].as_str(), Some("succeeded") | Some("failed"))
}

fn roots(g: &CodeGraph, lang: Language) -> Vec<String> {
    g.symbols
        .values()
        .filter(|s| s.language == lang && s.kind != Kind::Test)
        .map(|s| s.id.clone())
        .collect()
}

impl EnvironmentAgent<'_> {
    async fn build_gate(&self, g: &CodeGraph) -> Result<Value> {
        let mut checks = Vec::new();
        let mut ok = true;
        for lang in [Language::Rust, Language::Python] {
            let r = roots(g, lang);
            if r.is_empty() {
                continue;
            }
            // namespaces (projection layer) map to pub mod / sub-module re-exports
            let namespaces: Vec<kodehub_render::NamespaceSpec> = self
                .store
                .namespaces()
                .await?
                .into_iter()
                .map(|(name, exposes)| kodehub_render::NamespaceSpec { name, exposes })
                .collect();
            let b = self
                .runner
                .build(
                    g,
                    &BuildTarget::Lib {
                        language: lang,
                        roots: r.clone(),
                        namespaces,
                    },
                )
                .await?;
            self.runner.record_artifact(self.store, &b, g, &r).await?;
            ok &= b.ok;
            checks.push(json!({"check": format!("build {}", b.target), "ok": b.ok, "cache_hit": b.cache_hit,
                               "detail": if b.ok { String::new() } else { b.log.chars().take(2000).collect() }}));
        }
        Ok(json!({"ok": ok, "checks": checks}))
    }

    /// `force` re-executes every test (the smoke run) instead of trusting cached passes.
    async fn tests_gate(&self, g: &CodeGraph, label: &str, force: bool) -> Result<(bool, Value)> {
        let tests: Vec<String> = g
            .symbols
            .values()
            .filter(|s| s.kind == Kind::Test)
            .map(|s| s.id.clone())
            .collect();
        let out = self
            .runner
            .run_tests(self.store, g, &tests, force, None, None)
            .await?;
        let failed: Vec<String> = out
            .iter()
            .filter(|o| o.status != "pass")
            .map(|o| o.name.clone())
            .collect();
        Ok((
            failed.is_empty(),
            json!({"check": label, "ok": failed.is_empty(), "total": out.len(), "failed": failed}),
        ))
    }

    /// The checks for release `pv` entering `env` (spec §16.3). `approved`: a person signed
    /// this deployment off. `part`: it is a part of its group's deployment, whose own gate has
    /// passed.
    pub async fn gate_checks(
        &self,
        pv: &str,
        env: &str,
        approved: bool,
        part: bool,
    ) -> Result<Value> {
        let plan = self.store.env_plan().await?;
        if plan.get(env).is_none() {
            return Err(AgentError::Workflow(format!("unknown environment {env}")));
        }
        let wanted: BTreeSet<&str> = plan
            .gates(env, part)
            .iter()
            .flat_map(|e| e.checks.iter().map(String::as_str))
            .collect();
        let mut checks = Vec::new();
        if !wanted.is_empty() {
            let g = self.store.load_code_graph_at(Some(pv)).await?;
            if wanted.contains("build") {
                let b = self.build_gate(&g).await?;
                checks.extend(b["checks"].as_array().cloned().unwrap_or_default());
            }
            if wanted.contains("smoke") {
                let (_, t) = self.tests_gate(&g, "smoke run (re-executed)", true).await?;
                checks.push(t);
            }
            if wanted.contains("tests") {
                checks.extend(self.all_tests_checks(&g, pv).await?);
            }
        }
        if plan.needs_approval(env, part) {
            checks.push(json!({"check": "human approval", "ok": approved}));
        }
        let ok = checks.iter().all(|c| c["ok"] == json!(true));
        Ok(
            json!({"ok": ok, "environment": env, "release": pv, "checks": checks, "checked_at": now_iso()}),
        )
    }

    async fn all_tests_checks(&self, g: &CodeGraph, pv: &str) -> Result<Vec<Value>> {
        let mut checks = Vec::new();
        let (_, t) = self.tests_gate(g, "all tests pass", false).await?;
        checks.push(t);
        // evaluated on the release itself, not the working tree
        let rep = self.store.release_trace(pv).await?;
        let list = |k: &str| rep[k].as_array().cloned().unwrap_or_default();
        let mut risky = list("unverified_requirements");
        risky.extend(list("at_risk_requirements"));
        checks.push(json!({"check": "no requirement at risk or unverified", "ok": risky.is_empty(), "requirements": risky}));
        let failing = list("failing_requirements");
        checks.push(json!({"check": "no failing requirements", "ok": failing.is_empty(), "failing": failing}));
        let orphans = list("orphans");
        checks.push(json!({"check": "no orphans", "ok": orphans.is_empty(), "orphans": orphans}));
        // live use cases' tests must be in the release (spec §16.3)
        let missing = self.live_use_case_tests_missing(g).await?;
        checks.push(json!({"check": "live use cases are covered", "ok": missing.is_empty(), "missing": missing}));
        Ok(checks)
    }

    async fn live_use_case_tests_missing(&self, g: &CodeGraph) -> Result<Vec<String>> {
        let rows = self
            .store
            .aql(
                "FOR u IN @@use_cases FILTER u.state == 'live'
                   FOR e IN @@verified_by FILTER e._from == u._id RETURN PARSE_IDENTIFIER(e._to).key",
                json!({}),
            )
            .await?;
        Ok(rows
            .iter()
            .filter_map(Value::as_str)
            .filter(|k| !g.symbols.contains_key(*k))
            .map(str::to_string)
            .collect())
    }

    /// Create a deployment and run it unless it waits for a human (production).
    pub async fn deploy(
        &self,
        pv: &str,
        env: &str,
        by: &str,
        reason: &str,
        ordered: bool,
    ) -> Result<Value> {
        let d = self
            .store
            .create_deployment(pv, env, by, reason, ordered)
            .await?;
        let key = d["_key"].as_str().unwrap_or_default().to_string();
        if d["state"] == "awaiting_approval" {
            return Ok(
                json!({"deployed": false, "awaiting_approval": true, "deployment": self.store.get_deployment(&key).await?}),
            );
        }
        self.run(&key, by).await
    }

    /// A human approves a deployment waiting for approval; it then runs.
    pub async fn approve_and_run(&self, key: &str, by: &str) -> Result<Value> {
        self.store.approve_deployment(key, by).await?;
        self.run(key, by).await
    }

    /// One attempt of a deployment, and then of the group's deployment it is a part of, which
    /// goes on from here.
    pub async fn run(&self, key: &str, by: &str) -> Result<Value> {
        let out = self.attempt(key, by).await?;
        self.go_on(&out["deployment"], by).await?;
        Ok(out)
    }

    /// A part ended (or was handed to a machine): its group's deployment continues.
    pub async fn go_on(&self, part: &Value, by: &str) -> Result<()> {
        let mut part = part.clone();
        while let Some(group) = part["part_of"].as_str().map(str::to_string) {
            let g = self.store.get_deployment(&group).await?;
            let key = g["_key"].as_str().unwrap_or_default();
            match g["state"].as_str() {
                Some("running") => {}
                // a retried part may be what the group was missing
                Some("failed") if part["state"] == "succeeded" => {
                    self.store.start_deployment(key).await?;
                }
                _ => return Ok(()),
            }
            part = self.run_parts(&g, false, by).await?["deployment"].clone();
        }
        Ok(())
    }

    /// One attempt: the gate, then the environment's scripts or deployers, or a group's parts.
    fn attempt<'b>(&'b self, key: &'b str, by: &'b str) -> BoxFuture<'b, Result<Value>> {
        Box::pin(async move {
            self.store.start_deployment(key).await?;
            let d = self.store.get_deployment(key).await?;
            let pv = d["release"].as_str().unwrap_or_default().to_string();
            let env = d["environment"].as_str().unwrap_or_default().to_string();
            let approved = !d["approved_by"].is_null();
            let part = !d["part_of"].is_null();
            let gate = match self.gate_checks(&pv, &env, approved, part).await {
                Ok(g) => g,
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            };
            let ok = gate["ok"] == true;
            self.store
                .deploy_log(key, "gate", if ok { "ok" } else { "failed" }, gate.clone())
                .await?;
            if !ok {
                let out = self
                    .store
                    .finish_deployment(key, false, gate.clone(), by)
                    .await?;
                return Ok(json!({"deployed": false, "gate": gate, "deployment": out}));
            }
            let mut out = if d["group"] == true {
                self.run_parts(&d, true, by).await?
            } else {
                self.run_environment(&d, &env, &pv, &gate, by).await?
            };
            out["gate"] = gate;
            Ok(out)
        })
    }

    /// A group's parts, in its order. `again`: this is a new attempt, so parts that failed are
    /// tried again. It stops at a part that waits for someone, and goes on from there later.
    fn run_parts<'b>(
        &'b self,
        d: &'b Value,
        again: bool,
        by: &'b str,
    ) -> BoxFuture<'b, Result<Value>> {
        Box::pin(async move {
            let key = d["_key"].as_str().unwrap_or_default();
            let id = d["_id"].as_str().unwrap_or_default();
            let group = d["environment"].as_str().unwrap_or_default();
            let pv = d["release"].as_str().unwrap_or_default();
            let reason = d["reason"].as_str().unwrap_or("promote");
            let plan = self.store.env_plan().await?;
            let goes_to = self.store.plan_deployment(key).await?;
            let together = plan
                .get(group)
                .is_some_and(|g| g.sequence.as_deref() == Some("together"));
            let mut parts: BTreeMap<String, Value> = self
                .store
                .parts_of(id)
                .await?
                .into_iter()
                .map(|p| (p["environment"].as_str().unwrap_or_default().to_string(), p))
                .collect();
            let mut now = Vec::new();
            let mut waiting = false;
            // parts of an earlier attempt that this one tries again have not failed yet
            let mut redo: BTreeSet<&String> = goes_to
                .iter()
                .filter(|m| again && parts.get(*m).is_some_and(|p| p["state"] == "failed"))
                .collect();
            for m in &goes_to {
                let mut state = self.store.part_states(id).await?;
                for r in &redo {
                    state.remove(*r);
                    for l in plan.leaves(r) {
                        if state.get(&l.name) == Some(&Part::Failed) {
                            state.remove(&l.name);
                        }
                    }
                }
                if !together && plan.verdict(group, &goes_to, &state) == Part::Failed {
                    break; // what is required can no longer be had: the rest is spared
                }
                redo.remove(m);
                let p = match parts.remove(m) {
                    Some(p) => p,
                    None => {
                        self.store
                            .create_deployment_in(pv, m, by, reason, false, Some(id))
                            .await?
                    }
                };
                let k = p["_key"].as_str().unwrap_or_default().to_string();
                match p["state"].as_str() {
                    Some("succeeded") => continue,
                    Some("failed") if !again => continue,
                    Some("pending") | Some("failed") => {}
                    // a sign-off, a machine, or a part that is running already
                    _ => {
                        waiting = true;
                        if together {
                            continue;
                        }
                        break;
                    }
                }
                if together {
                    now.push(k);
                    continue;
                }
                let out = self.attempt(&k, by).await?;
                if !ended(&out["deployment"]) {
                    waiting = true;
                    break;
                }
            }
            for out in futures::future::join_all(now.iter().map(|k| self.attempt(k, by))).await {
                waiting |= !ended(&out?["deployment"]);
            }
            if waiting {
                return Ok(json!({"deployed": false, "waiting": true,
                                 "deployment": self.store.get_deployment(key).await?}));
            }
            let state = self.store.part_states(id).await?;
            let ok = plan.verdict(group, &goes_to, &state) == Part::Succeeded;
            let without: Vec<&String> = goes_to
                .iter()
                .filter(|m| state.get(*m) != Some(&Part::Succeeded))
                .collect();
            let result = json!({"ok": ok, "environment": group, "release": pv, "goes_to": goes_to,
                                "without": without, "checked_at": now_iso()});
            let out = self.store.finish_deployment(key, ok, result, by).await?;
            Ok(json!({"deployed": ok, "without": without, "deployment": out}))
        })
    }

    /// Deploy into one environment: its scripts, or its deployers when it has no script.
    async fn run_environment(
        &self,
        d: &Value,
        env: &str,
        pv: &str,
        gate: &Value,
        by: &str,
    ) -> Result<Value> {
        let key = d["_key"].as_str().unwrap_or_default();
        let plan = self.store.env_plan().await?;
        let scripted = plan.script(env, "deploy").is_some();
        if plan.run_on(env) == "own_machine" {
            if !scripted {
                return self
                    .failed(
                        key,
                        "scripts",
                        "scripts run on your own machine here, and there is no deploy script",
                        gate,
                        by,
                    )
                    .await;
            }
            let v = self
                .store
                .hand_over_deployment(key, "running", "waiting_for_machine")
                .await?;
            self.store
                .deploy_log(
                    key,
                    "waiting",
                    "ok",
                    json!({"for": "a machine of yours: kodehub deployments run"}),
                )
                .await?;
            return Ok(json!({"deployed": false, "waiting_for_machine": true, "deployment": v}));
        }
        for step in kodehub_store::env_plan::STEPS {
            if let Some((script, set_on)) = plan.script(env, step) {
                let ran = self.run_script(d, step, script, set_on).await;
                let (ok, detail) = match ran {
                    Ok(v) => (v["ok"] == true, v),
                    Err(e) => (false, json!({"error": e.to_string()})),
                };
                let name = format!("script {step}");
                let status = if ok { "ok" } else { "failed" };
                self.store.deploy_log(key, &name, status, detail).await?;
                if !ok {
                    let out = self
                        .store
                        .finish_deployment(key, false, gate.clone(), by)
                        .await?;
                    return Ok(json!({"deployed": false, "script": step, "deployment": out}));
                }
            } else if *step == "deploy" {
                for dep in d["deployers"].as_array().cloned().unwrap_or_default() {
                    let name = format!("deployer {}", dep["name"].as_str().unwrap_or(""));
                    // a deployer that cannot do its part fails the deployment; it says why
                    match self.run_deployer(&dep, env, pv).await {
                        Ok(v) => self.store.deploy_log(key, &name, "ok", v).await?,
                        Err(e) => {
                            return self.failed(key, &name, &e.to_string(), gate, by).await;
                        }
                    };
                }
            }
        }
        let out = self
            .store
            .finish_deployment(key, true, gate.clone(), by)
            .await?;
        Ok(json!({"deployed": true, "deployment": out}))
    }

    async fn failed(
        &self,
        key: &str,
        step: &str,
        why: &str,
        gate: &Value,
        by: &str,
    ) -> Result<Value> {
        let why = json!({"error": why});
        self.store
            .deploy_log(key, step, "failed", why.clone())
            .await?;
        let out = self
            .store
            .finish_deployment(key, false, gate.clone(), by)
            .await?;
        Ok(json!({"deployed": false, "deployer": why, "deployment": out}))
    }

    /// What a script is told, as `KODEHUB_…` variables.
    pub async fn script_env(&self, d: &Value, step: &str) -> Result<Vec<(String, String)>> {
        let env = d["environment"].as_str().unwrap_or_default();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let previous = self
            .store
            .current_deployments(env)
            .await?
            .first()
            .map(|c| text(&c["release_label"]))
            .unwrap_or_default();
        let mut out = vec![
            ("KODEHUB_STEP", step.to_string()),
            ("KODEHUB_ENVIRONMENT", env.to_string()),
            ("KODEHUB_RELEASE", text(&d["release_label"])),
            ("KODEHUB_PREVIOUS_RELEASE", previous),
            ("KODEHUB_REASON", text(&d["reason"])),
            ("KODEHUB_DEPLOYMENT", text(&d["_key"])),
        ];
        if let Some(group) = d["part_of"].as_str() {
            let g = self.store.get_node(group).await?;
            let goes_to = g["plan"].as_array().cloned().unwrap_or_default();
            let at = goes_to.iter().position(|m| m == env).map_or(0, |i| i + 1);
            out.push(("KODEHUB_GROUP", text(&g["environment"])));
            // so a shared script can act before the first and after the last
            out.push(("KODEHUB_PART", at.to_string()));
            out.push(("KODEHUB_PARTS", goes_to.len().to_string()));
        }
        Ok(out.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    /// Run one script in a throwaway container, beside the release's files. It gets the deploy
    /// key stored for the environment, or for the nearest group it is in, when there is one.
    async fn run_script(&self, d: &Value, step: &str, script: &str, set_on: &str) -> Result<Value> {
        let project = kodehub_store::request_project()
            .or_else(|| self.store.project_id())
            .ok_or_else(|| AgentError::Workflow("no project selected".into()))?;
        let env = d["environment"].as_str().unwrap_or_default();
        let plan = self.store.env_plan().await?;
        let mut holders = vec![env.to_string()];
        holders.extend(plan.ancestors(env).unwrap_or_default());
        let mut credential = None;
        for h in holders {
            credential = self
                .store
                .resolve_deploy_credential(&project, &env_key(&h), "default")
                .await?;
            if credential.is_some() {
                break;
            }
        }
        let vars: serde_json::Map<String, Value> = self
            .script_env(d, step)
            .await?
            .into_iter()
            .map(|(k, v)| (k, json!(v)))
            .collect();
        let archive = self
            .store
            .release_archive(d["release"].as_str().unwrap_or_default())
            .await?;
        let r = self
            .deploy_job(
                &project,
                &env_key(env),
                archive,
                json!({"script": script, "vars": vars}),
                credential.as_ref().map(|c| c.expose().to_string()),
            )
            .await?;
        Ok(json!({
            "ok": r["ok"] == true, "set_on": set_on, "ran_in": "container",
            "script_hash": blake3::hash(script.as_bytes()).to_hex().to_string(), "script": script,
            "exit_code": r["exit_code"], "output": r["output"], "reported": r["reported"],
            "error": r["error"], "credential": credential.map(|c| c.source),
        }))
    }

    /// Hand a release to one deploy container and take back its result. The credential is in
    /// the container's environment for the length of its run, and in no input, log or document.
    async fn deploy_job(
        &self,
        project: &str,
        env: &str,
        archive: kodehub_store::delivery::ReleaseArchive,
        mut input: Value,
        credential: Option<String>,
    ) -> Result<Value> {
        let storage = self.store.object_storage();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let base = format!("projects/{project}/jobs/deploy-{}", &id[..12]);
        let (archive_key, input_key, output_key) = (
            format!("{base}/{}", archive.file_name),
            format!("{base}/input.json"),
            format!("{base}/output.json"),
        );
        fn io<E: std::fmt::Display>(e: E) -> AgentError {
            AgentError::Workflow(format!("deploy: {e}"))
        }
        input["archive_key"] = json!(archive_key);
        input["file_name"] = json!(archive.file_name);
        input["release"] = archive.manifest["release"].clone();
        storage
            .put(kodehub_storage::BUCKET, &archive_key, archive.bytes)
            .await
            .map_err(io)?;
        storage
            .put(
                kodehub_storage::BUCKET,
                &input_key,
                serde_json::to_vec(&input).unwrap_or_default(),
            )
            .await
            .map_err(io)?;
        let jobs = kodehub_runner::jobs::JobRuntime::from_env();
        let mut job_env = Vec::new();
        if jobs.name() == "local" {
            // a job on this machine shares the hub's local object store
            job_env.push((
                "KODEHUB_HOME".to_string(),
                self.runner.home.to_string_lossy().to_string(),
            ));
        }
        let outcome = jobs
            .run(&kodehub_runner::jobs::JobSpec {
                kind: "deploy".into(),
                container_type: None,
                input_key: input_key.clone(),
                output_key: output_key.clone(),
                timeout: std::time::Duration::from_secs(1800),
                env: job_env,
                secret_env: credential
                    .map(|c| ("KODEHUB_DEPLOY_CREDENTIAL".to_string(), c))
                    .into_iter()
                    .collect(),
                name: format!(
                    "deploy-{}-{}",
                    env.to_lowercase().replace('_', "-"),
                    &id[..8]
                ),
                resources: None,
            })
            .await;
        let result: Option<Value> = match storage.get(kodehub_storage::BUCKET, &output_key).await {
            Ok(Some(b)) => serde_json::from_slice(&b).ok(),
            _ => None,
        };
        // nothing of the job stays behind
        for k in [&archive_key, &input_key, &output_key] {
            let _ = storage.delete(kodehub_storage::BUCKET, k).await;
        }
        match (outcome, result) {
            (_, Some(r)) => Ok(r),
            (Err(e), None) => Err(AgentError::Workflow(format!("deploy container: {e}"))),
            (Ok(_), None) => Err(AgentError::Workflow(
                "the deploy container handed back no result".into(),
            )),
        }
    }

    /// A machine of the customer's takes a deployment that waits for one: what to run, and
    /// with which variables. It gets no credential: that machine has its own.
    pub async fn take(&self, key: &str, by: &str) -> Result<Value> {
        let d = self
            .store
            .hand_over_deployment(key, "waiting_for_machine", "running")
            .await?;
        let plan = self.store.env_plan().await?;
        let env = d["environment"].as_str().unwrap_or_default();
        let mut steps = Vec::new();
        for step in kodehub_store::env_plan::STEPS {
            if let Some((script, set_on)) = plan.script(env, step) {
                let vars: serde_json::Map<String, Value> = self
                    .script_env(&d, step)
                    .await?
                    .into_iter()
                    .map(|(k, v)| (k, json!(v)))
                    .collect();
                steps.push(
                    json!({"step": step, "script": script, "set_on": set_on, "vars": vars,
                                  "script_hash": blake3::hash(script.as_bytes()).to_hex().to_string()}),
                );
            }
        }
        self.store
            .deploy_log(key, "taken", "ok", json!({"by": by, "steps": steps}))
            .await?;
        Ok(json!({"deployment": d, "steps": steps}))
    }

    /// What the scripts on the customer's machine did. The deployment ends, and its group's
    /// goes on.
    pub async fn report(&self, key: &str, ok: bool, detail: Value, by: &str) -> Result<Value> {
        let d = self.store.get_deployment(key).await?;
        // only one that a machine took is reported; the hub ends the ones it runs itself
        let taken = d["logs"]
            .as_array()
            .and_then(|l| {
                l.iter()
                    .filter(|x| x["attempt"] == d["attempts"])
                    .find(|x| x["step"] == "taken")
            })
            .cloned();
        if taken.is_none_or(|t| t["detail"]["by"] != json!(by)) {
            return Err(AgentError::Workflow(
                "only who took this deployment reports how it ended".into(),
            ));
        }
        self.store
            .deploy_log(
                key,
                "scripts on your machine",
                if ok { "ok" } else { "failed" },
                detail,
            )
            .await?;
        let gate = d["logs"]
            .as_array()
            .and_then(|l| l.iter().rev().find(|x| x["step"] == "gate"))
            .map(|x| x["detail"].clone())
            .unwrap_or_default();
        let out = self.store.finish_deployment(key, ok, gate, by).await?;
        self.go_on(&out, by).await?;
        Ok(json!({"deployed": ok, "deployment": out}))
    }

    /// Give up on a deployment that has not ended; its group's goes on without it.
    pub async fn cancel(&self, key: &str, by: &str) -> Result<Value> {
        let out = self.store.cancel_deployment(key, by).await?;
        self.go_on(&out, by).await?;
        Ok(out)
    }

    /// Perform one deployer's part. `k8s_namespace` (v0.1): the environment's simulated
    /// namespace — a directory and config file per environment and target on this machine.
    async fn run_deployer(&self, dep: &Value, env: &str, pv: &str) -> Result<Value> {
        let kind = dep["kind"].as_str().unwrap_or("k8s_namespace");
        if kind == "customer_target" {
            return self.deliver_to_customer_target(dep, env, pv).await;
        }
        if kind != "k8s_namespace" {
            return Err(AgentError::Workflow(format!(
                "deployer kind `{kind}` is not available in this build"
            )));
        }
        let target = dep["target"].as_str().unwrap_or("default");
        let dir = self
            .runner
            .home
            .join("envs")
            .join(env_key(env))
            .join(target);
        std::fs::create_dir_all(&dir).map_err(|e| AgentError::Workflow(e.to_string()))?;
        let cfg = format!(
            "# simulated {env} environment, target {target}\nenvironment = \"{env}\"\nnamespace = \"{}\"\nrelease = \"{pv}\"\ndeployed_at = \"{}\"\nstubs_allowed = {}\n",
            dep["namespace"].as_str().unwrap_or(""),
            now_iso(),
            self.store.env_plan().await?.is_entry(env)
        );
        std::fs::write(dir.join("config.toml"), cfg)
            .map_err(|e| AgentError::Workflow(e.to_string()))?;
        Ok(
            json!({"kind": kind, "namespace": dep["namespace"], "target": target,
                  "config": dir.join("config.toml").to_string_lossy()}),
        )
    }

    /// Deploy to a target the customer names (build spec F-7). It happens only with a
    /// credential the customer stored for that target. The credential is decrypted here,
    /// handed to one deploy container in its environment for the length of its run, and
    /// appears in no job input, log, deploy log or graph document.
    async fn deliver_to_customer_target(&self, dep: &Value, env: &str, pv: &str) -> Result<Value> {
        let project = kodehub_store::request_project()
            .or_else(|| self.store.project_id())
            .ok_or_else(|| AgentError::Workflow("no project selected".into()))?;
        let target = dep["target"].as_str().unwrap_or("default");
        let address = dep["address"].as_str().unwrap_or("").to_string();
        if address.is_empty() {
            return Err(AgentError::Workflow(format!(
                "the deployer for `{target}` in {env} has no address"
            )));
        }
        let Some(credential) = self
            .store
            .resolve_deploy_credential(&project, &env_key(env), target)
            .await?
        else {
            return Err(AgentError::Workflow(format!(
                "deploying to your own target happens only with a credential for it: store a deploy key for `{}` on the project (settings, credentials)",
                kodehub_store::credentials::deploy_provider(&env_key(env), target)
            )));
        };
        let archive = self.store.release_archive(pv).await?;
        let (file, bytes) = (archive.file_name.clone(), archive.bytes.len());
        // the job's input names the archive and the address. Never the credential.
        let r = self
            .deploy_job(
                &project,
                &env_key(env),
                archive,
                json!({"address": address}),
                Some(credential.expose().to_string()),
            )
            .await?;
        if r["ok"] == true {
            return Ok(json!({
                "kind": "customer_target", "target": target, "address": address,
                "delivered": file, "bytes": bytes,
                "status": r["status"], "credential": credential.source,
            }));
        }
        Err(AgentError::Workflow(format!(
            "the target did not accept the release: {}",
            r["error"].as_str().unwrap_or("no reason given")
        )))
    }

    /// Promote a release one environment up (gated).
    pub async fn promote(&self, pv: &str, env: &str, by: &str) -> Result<Value> {
        self.deploy(pv, env, by, "promote", true).await
    }

    /// Roll an environment back to the release it ran before (gated).
    pub async fn rollback(&self, env: &str, by: &str) -> Result<Value> {
        let Some(target) = self.store.rollback_target(env).await? else {
            return Err(AgentError::Workflow(format!(
                "{env} has no earlier release to roll back to"
            )));
        };
        let current: Vec<String> = self
            .store
            .current_deployments(env)
            .await?
            .iter()
            .filter_map(|d| d["release"].as_str().map(str::to_string))
            .collect();
        let out = self.deploy(&target, env, by, "rollback", false).await?;
        if out["deployed"] == true {
            self.store.mark_rolled_back_from(env, &target).await?;
            for c in current {
                self.store.mark_rolled_back_from(env, &c).await?;
            }
        }
        let mut out = out;
        out["rolled_back_to"] = json!(target);
        Ok(out)
    }

    /// Bisect: the first release whose tests fail, along the line of versions from
    /// `good` to `bad` (each `based_on` the one before; hotfix branches elsewhere are ignored).
    pub async fn bisect(&self, good: &str, bad: &str, test: Option<&str>) -> Result<Value> {
        let good = self.store.release_id(good)?;
        let bad = self.store.release_id(bad)?;
        // walk back from bad to good
        let mut ordered: Vec<Value> = Vec::new();
        let mut cur = Some(bad.clone());
        while let Some(id) = cur {
            let d = self.store.get_node(&id).await?;
            ordered.push(d.clone());
            if id == good {
                break;
            }
            cur = d["based_on"].as_str().map(str::to_string);
            if ordered.len() > 10_000 {
                break;
            }
        }
        if ordered
            .last()
            .map(|d| d["_id"] != json!(good))
            .unwrap_or(true)
        {
            return Err(AgentError::Workflow(
                "good is not an earlier release on the line of bad (based_on)".into(),
            ));
        }
        if ordered.len() < 2 {
            return Err(AgentError::Workflow("good must be older than bad".into()));
        }
        ordered.reverse();
        let mut cache: BTreeMap<usize, bool> = BTreeMap::new();
        let (mut lo, mut hi) = (0usize, ordered.len() - 1);
        let mut steps = Vec::new();
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            let id = ordered[mid]["_id"].as_str().unwrap_or_default().to_string();
            let g = self.store.load_code_graph_at(Some(&id)).await?;
            let tests: Vec<String> = g
                .symbols
                .values()
                .filter(|s| {
                    s.kind == Kind::Test
                        && test
                            .map(|t| s.id == t || s.display_name == t)
                            .unwrap_or(true)
                })
                .map(|s| s.id.clone())
                .collect();
            let out = self
                .runner
                .run_tests(self.store, &g, &tests, false, None, None)
                .await?;
            let pass = out.iter().all(|o| o.status == "pass");
            cache.insert(mid, pass);
            steps.push(json!({"release": id, "pass": pass}));
            if pass {
                lo = mid
            } else {
                hi = mid
            }
        }
        let first_bad = ordered[hi]["_id"].clone();
        let diff = self
            .store
            .diff_releases(
                ordered[lo]["_id"].as_str().unwrap_or_default(),
                first_bad.as_str().unwrap_or_default(),
            )
            .await?;
        Ok(
            json!({"first_bad": first_bad, "last_good": ordered[lo]["_id"], "steps": steps, "diff": diff}),
        )
    }
}
