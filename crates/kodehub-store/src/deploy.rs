//! Environments, deploy targets, deployers, deployments (D-059, D-060; docs/ontology.md
//! "Deploying").
//!
//! - A **release** is the release (`tree.rs`): open while work is accepted into it,
//!   frozen on its first deployment beyond the environments releases start in (or when someone freezes it).
//! - **Environments** and groups of them come from the project's `environments` setting
//!   (`env_plan.rs`, D-190). A group's deployment has a part per member it goes to.
//! - A **deploy target** is a logical place code runs (`default`, `aws`); cloud-specific
//!   versions say `deployed_to` it, everything else uses `default`.
//! - A **deployer** is exactly one (environment, deploy target) pair: the real setup (kind
//!   `k8s_namespace` today: the environment's namespace in this cluster), with `runs` to the
//!   image that performs the deploy.
//! - A **deployment** is one release going into one environment. It `uses` the
//!   environment's deployers for the targets the version needs, is retryable (pending →
//!   awaiting_approval → running → succeeded | failed), and `logs_to` immutable deploy logs.
//!   A succeeded deployment supersedes earlier ones in the same environment that served the
//!   same targets, so an environment can hold several releases at once (one per
//!   cloud, or a hotfix next to the next release).

use std::collections::{BTreeMap, BTreeSet};

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::store::{edge_key, key_of};
use crate::{Result, Store, StoreError};

/// The deploy target every project has; versions without `deployed_to` use it.
pub const DEFAULT_TARGET: &str = "default";
/// The image that performs `k8s_namespace` deployments.
pub const DEPLOY_IMAGE: &str = "deploy_k8s";

pub use crate::env_plan::EnvDef;
use crate::env_plan::{env_key, EnvPlan, Part};

const DEPLOY_WRITE: &[&str] = &[
    "deployments",
    "deploy_logs",
    "has_deployment",
    "uses",
    "logs_to",
    "releases",
];

/// The project-local key of a build: its closure, its target and, when it was made for a
/// declared build target, its platform.
pub fn build_local_key(closure_hash: &str, target: &str, platform: Option<&str>) -> String {
    let identity = match platform {
        Some(p) => format!("{closure_hash}|{target}|{p}"),
        None => format!("{closure_hash}|{target}"),
    };
    blake3::hash(identity.as_bytes()).to_hex()[..24].to_string()
}

impl Store {
    // ------------------------------------------------------------------ setup

    /// The project's environments and groups (D-190), with their nodes in the graph kept in
    /// step with the `environments` setting, and a deployer for every deploy target in each
    /// environment.
    pub async fn env_plan(&self) -> Result<EnvPlan> {
        let setting = match self.project_id() {
            Some(p) => self.setting(&p, "environments").await?,
            None => Value::Null,
        };
        let value = if setting.is_array() {
            setting
        } else {
            crate::settings::definition("environments")
                .map(|d| (d.default)())
                .unwrap_or_default()
        };
        let plan = EnvPlan::parse(&value).map_err(StoreError::Invalid)?;
        for (d, setup) in plan
            .all
            .iter()
            .zip(plan.to_setting().as_array().into_iter().flatten())
        {
            let key = self.db.pkey(&env_key(&d.name))?;
            let existing = self.db.get("environments", &key, None).await.ok();
            let mut doc = json!({"_key": key, "name": d.name, "order": d.order, "group": d.group,
                             "requires_human_approval": plan.needs_approval(&d.name, false),
                             "setup": setup,
                             "config": {"stubs_allowed": plan.is_entry(&d.name)}});
            if let Some(m) = d.max_releases {
                doc["max_releases"] = json!(m);
            }
            let same = existing.as_ref().is_some_and(|e| {
                [
                    "name",
                    "order",
                    "group",
                    "requires_human_approval",
                    "setup",
                    "config",
                    "max_releases",
                ]
                .iter()
                .all(|k| e[*k] == doc[*k])
            });
            if !same {
                if let Some(p) = existing.map(|mut e| e["proposed_scripts"].take()) {
                    if !p.is_null() {
                        doc["proposed_scripts"] = p;
                    }
                }
                self.db.upsert("environments", &doc, None).await?;
            }
        }
        self.ensure_deploy_setup(&plan.all).await?;
        Ok(plan)
    }

    /// The project's environments and groups, groups before what is in them.
    pub async fn env_defs(&self) -> Result<Vec<EnvDef>> {
        Ok(self.env_plan().await?.all)
    }

    /// Keep a script an agent wrote for an environment or group until a person decides (D-190);
    /// `None` takes it away.
    pub async fn propose_script(
        &self,
        env: &str,
        step: &str,
        script: Option<&str>,
        by: &str,
    ) -> Result<()> {
        if !crate::env_plan::STEPS.contains(&step) {
            return Err(StoreError::Invalid(format!(
                "`{step}` is not a script; the scripts are {}",
                crate::env_plan::STEPS.join(", ")
            )));
        }
        if script.is_some_and(|s| s.trim().is_empty() || s.len() > 64 * 1024) {
            return Err(StoreError::Invalid(
                "a script has some text, at most 64 KB".into(),
            ));
        }
        self.env_def(env).await?;
        let value = script.map(|s| json!({"text": s, "by": by, "at": now_iso()}));
        self.db
            .aql_raw(
                "UPDATE @k WITH {proposed_scripts: {[@step]: @v}} IN environments OPTIONS {keepNull: false}",
                json!({"k": self.db.pkey(&env_key(env))?, "step": step, "v": value}),
            )
            .await?;
        Ok(())
    }

    async fn env_def(&self, name: &str) -> Result<EnvDef> {
        self.env_defs()
            .await?
            .into_iter()
            .find(|d| d.name == name)
            .ok_or_else(|| StoreError::NotFound(format!("environment {name}")))
    }

    /// The default deploy target, the deploy image, and one deployer per (environment, target).
    pub async fn ensure_deploy_setup(&self, defs: &[EnvDef]) -> Result<()> {
        let project = self.db.require_project()?;
        let image_key = self.db.pkey(DEPLOY_IMAGE)?;
        if self
            .db
            .get("container_images", &image_key, None)
            .await
            .is_err()
        {
            self.db
                .insert_ignore(
                    "container_images",
                    &json!({"_key": image_key, "name": DEPLOY_IMAGE, "purpose": "deploy",
                            "image": "kodehub/core-worker:dev", "layers": ["core"],
                            "description": "Deploys a release's containers into a Kubernetes namespace",
                            "source": "default", "created_at": now_iso()}),
                    None,
                )
                .await?;
            self.own(&format!("container_images/{image_key}")).await?;
        }
        let tkey = self.db.pkey(DEFAULT_TARGET)?;
        if self.db.get("deploy_targets", &tkey, None).await.is_err() {
            self.db
                .insert_ignore(
                    "deploy_targets",
                    &json!({"_key": tkey, "name": DEFAULT_TARGET,
                            "description": "Where code runs unless a version names another target",
                            "created_at": now_iso()}),
                    None,
                )
                .await?;
            self.own(&format!("deploy_targets/{tkey}")).await?;
        }
        let targets = self
            .aql("FOR t IN @@deploy_targets RETURN t", json!({}))
            .await?;
        for d in defs {
            let ekey = env_key(&d.name);
            let env_id = self.db.pid("environments", &ekey)?;
            self.own(&env_id).await?;
            if d.group {
                continue; // a release is deployed to what is in it
            }
            for t in &targets {
                let tname = t["name"].as_str().unwrap_or(DEFAULT_TARGET);
                let dkey = self.db.pkey(&format!("{ekey}-{tname}"))?;
                if self.db.get("deployers", &dkey, None).await.is_ok() {
                    continue;
                }
                let did = format!("deployers/{dkey}");
                let tid = t["_id"].as_str().unwrap_or_default().to_string();
                self.db
                    .insert_ignore(
                        "deployers",
                        &json!({"_key": dkey, "name": format!("{tname} in {}", d.name),
                                "environment": d.name, "target": tname, "kind": "k8s_namespace",
                                "namespace": format!("kodehub-{project}-{ekey}").replace('_', "-"),
                                "created_at": now_iso()}),
                        None,
                    )
                    .await?;
                for (from, coll) in [(&env_id, "has_deployer"), (&tid, "has_deployer")] {
                    self.db
                        .insert_ignore(
                            coll,
                            &json!({"_key": edge_key(coll, from, &did), "_from": from, "_to": did}),
                            None,
                        )
                        .await?;
                }
                let img = format!("container_images/{image_key}");
                self.db
                    .insert_ignore(
                        "runs",
                        &json!({"_key": edge_key("runs", &did, &img), "_from": did, "_to": img}),
                        None,
                    )
                    .await?;
            }
        }
        Ok(())
    }

    /// Environments with what runs in each now.
    pub async fn environments(&self) -> Result<Vec<Value>> {
        let plan = self.env_plan().await?;
        let mut out = Vec::new();
        for d in &plan.all {
            let env = self
                .db
                .get("environments", &self.db.pkey(&env_key(&d.name))?, None)
                .await?;
            let current = self.current_deployments(&d.name).await?;
            let deployers = self
                .aql(
                    "FOR e IN @@has_deployer FILTER e._from == @env RETURN DOCUMENT(e._to)",
                    json!({"env": env["_id"]}),
                )
                .await?;
            let mut v = env.clone();
            v["running"] = json!(current);
            v["deployers"] = json!(deployers);
            v["entry"] = json!(plan.is_entry(&d.name));
            v["from"] = json!(d.from);
            v["in"] = json!(d.parent);
            // what is in force here, and which entry sets it
            v["scripts_in_force"] = crate::env_plan::STEPS
                .iter()
                .filter_map(|st| {
                    let (_, by) = plan.script(&d.name, st)?;
                    Some((st.to_string(), json!(by)))
                })
                .collect::<serde_json::Map<_, _>>()
                .into();
            v["run_on"] = json!(plan.run_on(&d.name));
            out.push(v);
        }
        Ok(out)
    }

    /// Point a deployer at the cluster's own namespace (`k8s_namespace`, the default) or at
    /// a target the customer names (`customer_target`, build spec F-7: an address the
    /// release is delivered to). The credential for that target is stored apart, encrypted.
    pub async fn set_deployer(
        &self,
        key: &str,
        kind: &str,
        address: Option<&str>,
    ) -> Result<Value> {
        let k = if key.contains('.') {
            key.to_string()
        } else {
            self.db.pkey(key)?
        };
        let d = self.db.get("deployers", &k, None).await?;
        let patch = match kind {
            "k8s_namespace" => json!({"kind": kind, "address": null}),
            "customer_target" => {
                let a = address.unwrap_or("").trim();
                let ok = a
                    .strip_prefix("https://")
                    .or_else(|| a.strip_prefix("http://"))
                    .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
                    && !a.contains(char::is_whitespace)
                    && !a.contains('@');
                if !ok {
                    return Err(StoreError::Invalid(
                        "a customer target has an address: an http(s) URL the release is delivered to, with no credential in it".into(),
                    ));
                }
                json!({"kind": kind, "address": a})
            }
            other => {
                return Err(StoreError::Invalid(format!(
                    "deployer kind `{other}` is not one of k8s_namespace, customer_target"
                )))
            }
        };
        self.db
            .aql_raw(
                "UPDATE @k WITH @p IN deployers OPTIONS {keepNull: false}",
                json!({"k": d["_key"], "p": patch}),
            )
            .await?;
        self.db.get("deployers", &k, None).await
    }

    /// The builds made from the versions of a release: its artifacts.
    pub async fn release_builds(&self, release: &str) -> Result<Vec<Value>> {
        let tree = self.tree(Some(release)).await?;
        let versions: Vec<&String> = tree.version_of.values().collect();
        self.aql(
            "FOR e IN @@build_of FILTER e._to IN @versions
               COLLECT b = e._from
               LET d = DOCUMENT(b) FILTER d != null
               SORT d.target, d.closure_hash RETURN d",
            json!({"versions": versions}),
        )
        .await
    }

    // ------------------------------------------------------------------ deployments

    /// Deploy targets a release needs: `default`, plus every target one of its
    /// versions names with `deployed_to`.
    pub async fn targets_of(&self, pv: &str) -> Result<Vec<String>> {
        let tree = self.tree(Some(pv)).await?;
        let versions: Vec<&String> = tree.version_of.values().collect();
        let rows = self
            .aql(
                "FOR e IN @@deployed_to FILTER e._from IN @v RETURN DISTINCT DOCUMENT(e._to).name",
                json!({"v": versions}),
            )
            .await?;
        let mut out: BTreeSet<String> = rows
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        out.insert(DEFAULT_TARGET.to_string());
        Ok(out.into_iter().collect())
    }

    /// Create a deployment of a release into an environment. `ordered`: the project
    /// version must currently run in the environment just below (normal promotion; hotfixes
    /// and rollbacks are not ordered).
    pub async fn create_deployment(
        &self,
        pv: &str,
        env: &str,
        by: &str,
        reason: &str,
        ordered: bool,
    ) -> Result<Value> {
        self.create_deployment_in(pv, env, by, reason, ordered, None)
            .await
    }

    /// As `create_deployment`; `part_of`: the group's deployment this one is a part of. The
    /// group's own gate and order were settled for it, so only edges inside the group count.
    pub async fn create_deployment_in(
        &self,
        pv: &str,
        env: &str,
        by: &str,
        reason: &str,
        ordered: bool,
        part_of: Option<&str>,
    ) -> Result<Value> {
        let pv = self.release_id(pv)?;
        let pv_doc = self.get_node(&pv).await?;
        let plan = self.env_plan().await?;
        let def = plan
            .get(env)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(format!("environment {env}")))?;
        let entry = plan.is_entry(env);
        if ordered && part_of.is_none() && def.from.is_empty() && !entry {
            return Err(StoreError::Invalid(format!(
                "{env} is reached through {}; deploy the release to that",
                def.parent.as_deref().unwrap_or("its group")
            )));
        }
        for below in def
            .from
            .iter()
            .map(|e| &e.from)
            .filter(|_| ordered && part_of.is_none())
        {
            let running_below = self
                .current_deployments(below)
                .await?
                .iter()
                .any(|d| d["release"] == json!(pv));
            if !running_below {
                return Err(StoreError::Invalid(format!(
                    "{} reaches {env} from {below}; deploy it to {below} first",
                    pv_doc["label"].as_str().unwrap_or(&pv)
                )));
            }
        }
        // promotion (anywhere but where releases start) waits for the results of the
        // project's required worker, when it names one (build spec O-8)
        if !entry {
            self.check_required_worker(&pv).await?;
        }
        let env_id = self.db.pid("environments", &env_key(env))?;
        let targets = self.targets_of(&pv).await?;
        let mut deployers = Vec::new();
        for t in targets.iter().filter(|_| !def.group) {
            let dkey = self.db.pkey(&format!("{}-{t}", env_key(env)))?;
            match self.db.get("deployers", &dkey, None).await {
                Ok(d) => deployers.push(d["_id"].as_str().unwrap_or_default().to_string()),
                Err(_) => {
                    return Err(StoreError::Invalid(format!(
                        "{env} has no deployer for target `{t}`"
                    )))
                }
            }
        }
        let state = if plan.needs_approval(env, part_of.is_some()) {
            "awaiting_approval"
        } else {
            "pending"
        };
        let n = self
            .aql("RETURN COUNT(FOR d IN @@deployments RETURN 1)", json!({}))
            .await?
            .first()
            .and_then(Value::as_u64)
            .unwrap_or(0)
            + 1;
        let key = self.db.pkey(&format!("d{n}"))?;
        let id = format!("deployments/{key}");
        let trx = self.db.begin(DEPLOY_WRITE, &[]).await?;
        let res: Result<Value> = async {
            let mut doc = json!({"_key": key, "name": format!("d{n}"), "release": pv,
                            "release_label": pv_doc["label"], "environment": env,
                            "targets": targets, "state": state, "reason": reason,
                            "ordered": ordered, "attempts": 0, "requested_by": by,
                            "created_at": now_iso(), "updated_at": now_iso()});
            if def.group {
                doc["group"] = json!(true);
            }
            if let Some(p) = part_of {
                doc["part_of"] = json!(p);
            }
            let d = self.db.insert("deployments", &doc, Some(&trx)).await?;
            for from in [&pv, &env_id] {
                self.db
                    .insert(
                        "has_deployment",
                        &json!({"_key": edge_key("has_deployment", from, &id), "_from": from, "_to": id}),
                        Some(&trx),
                    )
                    .await?;
            }
            for dep in &deployers {
                // a deployment only uses deployers of its own environment (D-060)
                let dd = self.db.get("deployers", key_of(dep), Some(&trx)).await?;
                if dd["environment"] != json!(env) {
                    return Err(StoreError::Invariant(format!(
                        "{dep} belongs to {}, not {env}",
                        dd["environment"]
                    )));
                }
                self.db
                    .insert(
                        "uses",
                        &json!({"_key": edge_key("uses", &id, dep), "_from": id, "_to": dep}),
                        Some(&trx),
                    )
                    .await?;
            }
            Ok(d)
        }
        .await;
        match res {
            Ok(d) => {
                self.db.commit(&trx).await?;
                self.deploy_log(&id, "requested", "ok", json!({"by": by, "reason": reason}))
                    .await?;
                Ok(d)
            }
            Err(e) => {
                let _ = self.db.abort(&trx).await;
                Err(e)
            }
        }
    }

    pub async fn get_deployment(&self, key: &str) -> Result<Value> {
        let key = key_of(key);
        let d = self.db.get("deployments", key, None).await?;
        let logs = self
            .aql(
                "FOR e IN @@logs_to FILTER e._from == @d LET l = DOCUMENT(e._to)
                   SORT l.at RETURN UNSET(l, '_rev')",
                json!({"d": d["_id"]}),
            )
            .await?;
        let uses = self
            .aql(
                "FOR e IN @@uses FILTER e._from == @d RETURN DOCUMENT(e._to)",
                json!({"d": d["_id"]}),
            )
            .await?;
        let mut v = d;
        v["logs"] = json!(logs);
        v["deployers"] = json!(uses);
        if v["group"] == true {
            v["parts"] = json!(self.parts_of(v["_id"].as_str().unwrap_or_default()).await?);
        }
        Ok(v)
    }

    /// The deployments of a group's members that belong to one deployment of the group.
    pub async fn parts_of(&self, deployment: &str) -> Result<Vec<Value>> {
        self.aql(
            "FOR d IN @@deployments FILTER d.part_of == @d SORT d.created_at, LENGTH(d._key), d._key RETURN d",
            json!({"d": deployment}),
        )
        .await
    }

    /// The state of everything a group's deployment has reached, at any depth, by name.
    pub async fn part_states(&self, deployment: &str) -> Result<BTreeMap<String, Part>> {
        let mut out = BTreeMap::new();
        let mut open = vec![deployment.to_string()];
        while let Some(id) = open.pop() {
            for d in self.parts_of(&id).await? {
                let part = match d["state"].as_str() {
                    Some("succeeded") => Part::Succeeded,
                    Some("failed") => Part::Failed,
                    _ => Part::Open,
                };
                out.insert(d["environment"].as_str().unwrap_or_default().into(), part);
                open.push(d["_id"].as_str().unwrap_or_default().into());
            }
        }
        Ok(out)
    }

    /// The members a group's deployment goes to, in order: settled once, when it first runs,
    /// so a retry goes to the same ones.
    pub async fn plan_deployment(&self, key: &str) -> Result<Vec<String>> {
        let key = key_of(key);
        let d = self.db.get("deployments", key, None).await?;
        if let Some(l) = d["plan"].as_array() {
            return Ok(l
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect());
        }
        let last: BTreeMap<String, String> = self
            .aql(
                "FOR d IN @@deployments FILTER d.state == 'succeeded'
                   COLLECT e = d.environment AGGREGATE at = MAX(d.finished_at) RETURN {e, at}",
                json!({}),
            )
            .await?
            .iter()
            .filter_map(|r| Some((r["e"].as_str()?.into(), r["at"].as_str()?.into())))
            .collect();
        let plan = self
            .env_plan()
            .await?
            .sequence_of(d["environment"].as_str().unwrap_or_default(), &last);
        self.db
            .patch(
                "deployments",
                key,
                &json!({"plan": plan, "updated_at": now_iso()}),
                None,
            )
            .await?;
        self.deploy_log(key, "plan", "ok", json!({"goes_to": plan}))
            .await?;
        Ok(plan)
    }

    /// Move a deployment between `running` and `waiting_for_machine`: its gate passed, and the
    /// scripts run on a machine of the customer's, which takes it and reports back. One
    /// machine gets it: the change is made only from the state named.
    pub async fn hand_over_deployment(&self, key: &str, from: &str, to: &str) -> Result<Value> {
        let key = key_of(key);
        let rows = self
            .aql(
                "FOR d IN @@deployments FILTER d._key == @k AND d.state == @from
                   UPDATE d WITH {state: @to, updated_at: @now} IN @@deployments RETURN NEW",
                json!({"k": key, "from": from, "to": to, "now": now_iso()}),
            )
            .await?;
        match rows.into_iter().next() {
            Some(d) => Ok(d),
            None => {
                let d = self.db.get("deployments", key, None).await?;
                Err(StoreError::Conflict(format!(
                    "deployment {key} is {}, not {from}",
                    d["state"].as_str().unwrap_or("?")
                )))
            }
        }
    }

    /// Give up on a deployment that has not ended (a script that hangs, a machine that never
    /// answers): it has failed, and can be retried.
    pub async fn cancel_deployment(&self, key: &str, by: &str) -> Result<Value> {
        let key = key_of(key);
        let d = self.db.get("deployments", key, None).await?;
        if matches!(d["state"].as_str(), Some("succeeded") | Some("failed")) {
            return Err(StoreError::Conflict(format!(
                "deployment {key} has already {}",
                d["state"].as_str().unwrap_or("ended")
            )));
        }
        for p in self.parts_of(d["_id"].as_str().unwrap_or_default()).await? {
            if !matches!(p["state"].as_str(), Some("succeeded") | Some("failed")) {
                Box::pin(self.cancel_deployment(p["_key"].as_str().unwrap_or_default(), by))
                    .await?;
            }
        }
        let now = now_iso();
        self.db
            .patch(
                "deployments",
                key,
                &json!({"state": "failed", "finished_at": now, "updated_at": now}),
                None,
            )
            .await?;
        self.deploy_log(key, "stopped", "failed", json!({"by": by}))
            .await?;
        self.get_deployment(key).await
    }

    pub async fn list_deployments(&self, env: Option<&str>) -> Result<Vec<Value>> {
        self.aql(
            "FOR d IN @@deployments FILTER @e == null OR d.environment == @e
               SORT d.created_at DESC LIMIT 200 RETURN d",
            json!({"e": env}),
        )
        .await
    }

    /// Append an immutable deploy log entry to a deployment.
    pub async fn deploy_log(
        &self,
        deployment: &str,
        step: &str,
        status: &str,
        detail: Value,
    ) -> Result<Value> {
        let did = self.db.qid(&if deployment.contains('/') {
            deployment.to_string()
        } else {
            format!("deployments/{deployment}")
        })?;
        let d = self.get_node(&did).await?;
        let l = self
            .db
            .insert(
                "deploy_logs",
                &json!({"deployment": did, "attempt": d["attempts"], "step": step,
                        "status": status, "detail": detail, "at": now_iso()}),
                None,
            )
            .await?;
        let lid = l["_id"].as_str().unwrap_or_default().to_string();
        self.db
            .insert(
                "logs_to",
                &json!({"_key": edge_key("logs_to", &did, &lid), "_from": did, "_to": lid}),
                None,
            )
            .await?;
        Ok(l)
    }

    /// A human approves a deployment waiting for approval (production).
    pub async fn approve_deployment(&self, key: &str, by: &str) -> Result<Value> {
        let key = key_of(key);
        let d = self.db.get("deployments", key, None).await?;
        if d["state"] != "awaiting_approval" {
            return Err(StoreError::Conflict(format!(
                "deployment {key} is {}, not awaiting approval",
                d["state"]
            )));
        }
        self.db
            .patch(
                "deployments",
                key,
                &json!({"state": "pending", "approved_by": by, "approved_at": now_iso(),
                        "updated_at": now_iso()}),
                None,
            )
            .await?;
        self.deploy_log(key, "approved", "ok", json!({"by": by}))
            .await?;
        self.get_deployment(key).await
    }

    /// Start an attempt: pending | failed → running.
    pub async fn start_deployment(&self, key: &str) -> Result<Value> {
        let key = key_of(key);
        let d = self.db.get("deployments", key, None).await?;
        if !matches!(d["state"].as_str(), Some("pending") | Some("failed")) {
            return Err(StoreError::Conflict(format!(
                "deployment {key} is {}",
                d["state"]
            )));
        }
        if d["state"] == "failed" && d["approved_by"].is_null() {
            let env = d["environment"].as_str().unwrap_or("");
            if self
                .env_plan()
                .await?
                .needs_approval(env, !d["part_of"].is_null())
            {
                return Err(StoreError::Conflict(format!(
                    "deployment {key} needs a human approval"
                )));
            }
        }
        let attempts = d["attempts"].as_i64().unwrap_or(0) + 1;
        let v = self
            .db
            .patch(
                "deployments",
                key,
                &json!({"state": "running", "attempts": attempts, "started_at": now_iso(),
                        "updated_at": now_iso()}),
                None,
            )
            .await?;
        self.deploy_log(key, "attempt", "running", json!({"attempt": attempts}))
            .await?;
        Ok(v)
    }

    /// Finish an attempt. On success the deployment supersedes earlier ones in its environment
    /// that served the same targets, the environment's `max_releases` limit is applied, and the
    /// release is frozen when the environment is above the lowest.
    pub async fn finish_deployment(
        &self,
        key: &str,
        ok: bool,
        gate: Value,
        by: &str,
    ) -> Result<Value> {
        let _write = self.write_lock.lock().await;
        let key = key_of(key).to_string();
        let d = self.db.get("deployments", &key, None).await?;
        if d["state"] != "running" {
            return Err(StoreError::Conflict(format!(
                "deployment {key} is {}, not running",
                d["state"]
            )));
        }
        let now = now_iso();
        if !ok {
            self.db
                .patch(
                    "deployments",
                    &key,
                    &json!({"state": "failed", "gate": gate, "finished_at": now, "updated_at": now}),
                    None,
                )
                .await?;
            self.deploy_log(&key, "finished", "failed", gate).await?;
            return self.get_deployment(&key).await;
        }
        let env = d["environment"].as_str().unwrap_or_default().to_string();
        let plan = self.env_plan().await?;
        let def = plan
            .get(&env)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(format!("environment {env}")))?;
        let targets: BTreeSet<String> = d["targets"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let mut superseded = Vec::new();
        let current = self.current_deployments(&env).await?;
        for c in &current {
            let ct: BTreeSet<String> = c["targets"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            if !ct.is_disjoint(&targets) {
                superseded.push(c.clone());
            }
        }
        let mut remaining: Vec<Value> = current
            .iter()
            .filter(|c| !superseded.iter().any(|s| s["_key"] == c["_key"]))
            .cloned()
            .collect();
        if let Some(max) = def.max_releases {
            remaining.sort_by(|a, b| a["finished_at"].as_str().cmp(&b["finished_at"].as_str()));
            while remaining.len() as u64 + 1 > max && !remaining.is_empty() {
                superseded.push(remaining.remove(0));
            }
        }
        for s in &superseded {
            self.db
                .patch(
                    "deployments",
                    s["_key"].as_str().unwrap_or_default(),
                    &json!({"superseded_by": d["_id"], "superseded_at": now, "updated_at": now}),
                    None,
                )
                .await?;
        }
        self.db
            .patch(
                "deployments",
                &key,
                &json!({"state": "succeeded", "gate": gate, "finished_at": now, "updated_at": now,
                        "finished_by": by}),
                None,
            )
            .await?;
        if !plan.is_entry(&env) {
            // a release is cut — immutable — on its first deployment beyond the lowest
            // environment (hard rule 4)
            self.freeze_release(
                d["release"].as_str().unwrap_or_default(),
                by,
                &format!("deployed to {env}"),
            )
            .await?;
        }
        self.deploy_log(
            &key,
            "finished",
            "succeeded",
            json!({"superseded": superseded.iter().map(|s| s["_id"].clone()).collect::<Vec<_>>()}),
        )
        .await?;
        self.get_deployment(&key).await
    }

    /// Succeeded deployments in an environment that nothing has superseded (what runs there).
    pub async fn current_deployments(&self, env: &str) -> Result<Vec<Value>> {
        self.aql(
            "FOR d IN @@deployments FILTER d.environment == @e AND d.state == 'succeeded'
               AND d.superseded_by == null
               SORT d.finished_at DESC RETURN d",
            json!({"e": env}),
        )
        .await
    }

    /// The release to roll back to in `env`: the latest superseded succeeded
    /// deployment there that has not been rolled away from.
    pub async fn rollback_target(&self, env: &str) -> Result<Option<String>> {
        let current: Vec<Value> = self
            .current_deployments(env)
            .await?
            .iter()
            .map(|d| d["release"].clone())
            .collect();
        Ok(self
            .aql(
                "FOR d IN @@deployments FILTER d.environment == @e AND d.state == 'succeeded'
                   AND d.superseded_by != null AND d.rolled_back != true AND d.release NOT IN @cur
                   SORT d.superseded_at DESC LIMIT 1 RETURN d.release",
                json!({"e": env, "cur": current}),
            )
            .await?
            .first()
            .and_then(Value::as_str)
            .map(str::to_string))
    }

    /// Mark the deployments of a release in an environment as rolled away from, so a
    /// second rollback does not pick it again.
    pub async fn mark_rolled_back_from(&self, env: &str, pv: &str) -> Result<()> {
        let pv = self.release_id(pv)?;
        self.aql(
            "FOR d IN @@deployments FILTER d.environment == @e AND d.release == @pv
               AND d.superseded_by != null
               UPDATE d WITH {rolled_back: true} IN @@deployments",
            json!({"e": env, "pv": pv}),
        )
        .await
        .map(|_| ())
    }

    /// Where a release runs now.
    pub async fn running_in(&self, pv: &str) -> Result<Vec<String>> {
        let pv = self.release_id(pv)?;
        Ok(self
            .aql(
                "FOR d IN @@deployments FILTER d.release == @pv AND d.state == 'succeeded'
                   AND d.superseded_by == null RETURN DISTINCT d.environment",
                json!({"pv": pv}),
            )
            .await?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect())
    }

    // ------------------------------------------------------------------ builds

    /// Record a build (an artifact keyed by `closure_hash` and target), with `build_of` edges to
    /// the versions it was made from and `built_for` the deploy target (default `default`).
    /// Idempotent: the same closure and target is the same build. A `platform` in `doc`
    /// (`linux`, `macos`, `windows`: the build target it was made for, H-28) is part of the
    /// build's identity: one release has one build per platform.
    pub async fn record_build(
        &self,
        closure_hash: &str,
        target: &str,
        doc: Value,
        versions: &[String],
        deploy_target: Option<&str>,
    ) -> Result<Value> {
        let mut d = doc;
        let platform = match d.get("platform") {
            None | Some(Value::Null) => None,
            Some(p) => {
                let list = crate::releases::normalize_build_targets(&json!([p]))?;
                list.into_iter().next()
            }
        };
        // optional properties are not stored as null (N-3)
        if let Some(o) = d.as_object_mut() {
            o.remove("platform");
            if o.get("size_bytes").is_some_and(Value::is_null) {
                o.remove("size_bytes");
            }
        }
        if let Some(p) = &platform {
            d["platform"] = json!(p);
        }
        let key = self
            .db
            .pkey(&build_local_key(closure_hash, target, platform.as_deref()))?;
        d["_key"] = json!(key);
        d["closure_hash"] = json!(closure_hash);
        d["target"] = json!(target);
        if d.get("built_at").is_none() {
            d["built_at"] = json!(now_iso());
        }
        // builds are immutable: an existing build of the same closure is the same artifact
        let id = format!("builds/{key}");
        if self.get_node(&id).await.is_err() {
            self.db.insert_ignore("builds", &d, None).await?;
        }
        for v in versions {
            let vid = if v.contains('/') {
                self.db.qid(v)?
            } else {
                // a bare version key: code or test version
                let k = self.db.pkey(v)?;
                if self.db.get("test_versions", &k, None).await.is_ok() {
                    format!("test_versions/{k}")
                } else {
                    format!("code_versions/{k}")
                }
            };
            if self.get_node(&vid).await.is_err() {
                continue;
            }
            self.db
                .insert_ignore(
                    "build_of",
                    &json!({"_key": edge_key("build_of", &id, &vid), "_from": id, "_to": vid}),
                    None,
                )
                .await?;
        }
        let tid = self
            .db
            .pid("deploy_targets", deploy_target.unwrap_or(DEFAULT_TARGET))?;
        if self.get_node(&tid).await.is_ok() {
            self.db
                .insert_ignore(
                    "built_for",
                    &json!({"_key": edge_key("built_for", &id, &tid), "_from": id, "_to": tid}),
                    None,
                )
                .await?;
        }
        self.get_node(&id).await
    }

    // ------------------------------------------------------------------ releases

    /// A release with what it holds and where it runs.
    pub async fn get_release(&self, pv: &str) -> Result<Value> {
        let id = self.release_id(pv)?;
        let mut d = self.get_node(&id).await?;
        let tree = self.tree(Some(&id)).await?;
        d["nodes"] = json!(tree.version_of.len());
        d["code"] = json!(tree.nodes_in("code").count());
        d["tests"] = json!(tree.nodes_in("tests").count());
        d["running_in"] = json!(self.running_in(&id).await?);
        d["current"] = json!(self.current_release().await? == id);
        // label, state and whether everything passed: what people and the Git sync need (B4.12)
        if let (Some(o), Some(st)) = (
            d.as_object_mut(),
            self.release_status(&id).await?.as_object().cloned(),
        ) {
            o.extend(st);
        }
        d["deployments"] = json!(
            self.aql(
                "FOR e IN @@has_deployment FILTER e._from == @pv LET x = DOCUMENT(e._to)
                   SORT x.created_at RETURN {key: x._key, environment: x.environment, state: x.state,
                                             superseded: x.superseded_by != null, at: x.finished_at || x.created_at}",
                json!({"pv": id}),
            )
            .await?
        );
        Ok(d)
    }

    /// Every release with where it runs, newest first.
    pub async fn releases_overview(&self) -> Result<Vec<Value>> {
        let cur = self.current_release().await?;
        let mut out = Vec::new();
        for v in self.list_releases().await? {
            let id = v["_id"].as_str().unwrap_or_default().to_string();
            let mut x = v.clone();
            x["running_in"] = json!(self.running_in(&id).await?);
            x["current"] = json!(id == cur);
            out.push(x);
        }
        Ok(out)
    }

    /// A hotfix: a new open release based on a frozen one, starting with its tree.
    pub async fn create_hotfix(&self, frozen: &str, name: Option<&str>, by: &str) -> Result<Value> {
        let id = self.release_id(frozen)?;
        let d = self.get_node(&id).await?;
        if d["state"] != "frozen" {
            return Err(StoreError::Invalid(format!(
                "{} is open; change it directly instead of hotfixing it",
                d["label"].as_str().unwrap_or(&id)
            )));
        }
        // a hotfix is the next free patch on the frozen release's own line (D-077)
        let mut v = self
            .create_release_with(
                &crate::releases::NewRelease {
                    name: name.map(str::to_string),
                    major: d["major"].as_u64(),
                    minor: d["minor"].as_u64(),
                    based_on: Some(id.clone()),
                    ..Default::default()
                },
                by,
            )
            .await?;
        self.db
            .patch(
                "releases",
                v["_key"].as_str().unwrap_or_default(),
                &json!({"hotfix_of": id}),
                None,
            )
            .await?;
        v["hotfix_of"] = json!(id);
        Ok(v)
    }

    /// What changed between two releases, node by node.
    pub async fn diff_releases(&self, a: &str, b: &str) -> Result<Value> {
        let (ta, tb) = (self.tree(Some(a)).await?, self.tree(Some(b)).await?);
        let all: BTreeSet<String> = ta
            .version_of
            .keys()
            .chain(tb.version_of.keys())
            .cloned()
            .collect();
        let ids: Vec<&String> = all.iter().collect();
        let info: BTreeMap<String, Value> = self
            .aql(
                "FOR id IN @ids LET d = DOCUMENT(id)
                   RETURN {id, name: d.display_name || d.title || d.name, kind: d.kind}",
                json!({"ids": ids}),
            )
            .await?
            .into_iter()
            .filter_map(|r| Some((r["id"].as_str()?.to_string(), r)))
            .collect();
        let (mut added, mut removed, mut changed) = (Vec::new(), Vec::new(), Vec::new());
        for n in &all {
            let row = |v: Option<&str>| {
                let mut r = info.get(n).cloned().unwrap_or(json!({"id": n}));
                r["version"] = json!(v);
                r["level"] = json!(crate::c4::level_of(n));
                r
            };
            match (ta.version(n), tb.version(n)) {
                (None, Some(v)) => added.push(row(Some(v))),
                (Some(v), None) => removed.push(row(Some(v))),
                (Some(x), Some(y)) if x != y => {
                    let mut r = row(Some(y));
                    r["from"] = json!(x);
                    r["to"] = json!(y);
                    r["symbol"] = json!(key_of(n));
                    changed.push(r);
                }
                _ => {}
            }
        }
        Ok(
            json!({"from": ta.root, "to": tb.root, "added": added, "removed": removed,
                  "changed": changed}),
        )
    }

    /// Traceability of one release (gates): requirements and their status, failing
    /// and unverified requirements, orphans.
    pub async fn release_trace(&self, pv: &str) -> Result<Value> {
        let v = self.view(Some(pv)).await?;
        let mut reqs = Vec::new();
        let (mut failing, mut unverified, mut at_risk) = (Vec::new(), Vec::new(), Vec::new());
        for (id, r) in &v.requirements {
            if r["kind"] == "decision" {
                continue;
            }
            let tests = v.test_rows(&v.requirement_tests(id));
            let status = if tests.is_empty() {
                "uncovered"
            } else if tests.iter().any(|t| t.status == "fail") {
                "fail"
            } else if tests.iter().any(|t| t.status != "pass") {
                "at_risk"
            } else {
                "pass"
            };
            match status {
                "fail" => failing.push(r["_key"].clone()),
                "uncovered" => unverified.push(r["_key"].clone()),
                _ => {}
            }
            if r["at_risk"] == true || status == "at_risk" {
                at_risk.push(r["_key"].clone());
            }
            reqs.push(
                json!({"id": id, "key": r["_key"], "title": r["title"], "status": status,
                             "tests": tests}),
            );
        }
        let orphans: Vec<Value> = crate::queries::orphans_of(&v)
            .into_iter()
            .map(|o| o["id"].clone())
            .collect();
        Ok(json!({"release": v.pv, "requirements": reqs,
                  "failing_requirements": failing, "unverified_requirements": unverified,
                  "at_risk_requirements": at_risk, "orphans": orphans}))
    }
}
