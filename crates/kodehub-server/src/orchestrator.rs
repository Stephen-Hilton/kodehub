//! The orchestrator's container work (spec §3.1, §5.3–5.6): claim `test_run` work items, make
//! sure a test bundle exists for each language (one build container per bundle key, ever), run
//! the bundle in a test container, record **formal** test runs, and turn new failures into
//! high-priority rework items. Stateless: every step reads and writes ArangoDB and storage, so
//! any number of orchestrator replicas can run.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use kodehub_core::model::{now_iso, Kind, Language};
use kodehub_core::CodeGraph;
use kodehub_runner::jobs::{JobRuntime, JobSpec};
use kodehub_runner::Runner;
use kodehub_storage::{artifact_key, StorageClient, BUCKET};
use kodehub_store::queue::{NewWorkItem, PRIORITY_HIGH};
use kodehub_store::Store;
use serde_json::{json, Value};

use crate::Events;

#[derive(Clone)]
pub struct Orchestrator {
    pub store: Store,
    pub runner: Runner,
    pub storage: StorageClient,
    pub jobs: JobRuntime,
    pub owner: String,
    pub events: Events,
}

/// One planned test: what the hub will record a result against.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PlannedTest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub closure_hash: String,
}

/// The tests of one language, built once into one artifact keyed by their closure hash.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BundlePlan {
    pub language: Language,
    /// The bundle key: the closure hash of everything the tests reach.
    pub bundle: String,
    pub artifact_key: String,
    /// The artifact is already in the object store (built once, tested many times).
    pub exists: bool,
    pub tests: Vec<PlannedTest>,
}

/// What a test run of one target needs.
#[derive(Debug, Clone)]
pub struct TestPlan {
    pub target: String,
    pub tests: usize,
    pub bundles: Vec<BundlePlan>,
    pub graph: CodeGraph,
}

/// What came back for one bundle.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct BundleReport {
    /// The build's manifest, when this run built the artifact.
    #[serde(default)]
    pub built: Option<Value>,
    /// The build's log, when it failed (every test of the bundle then fails).
    #[serde(default)]
    pub build_log: Option<String>,
    /// `[{id, status, output, duration_ms}]`.
    #[serde(default)]
    pub results: Vec<Value>,
    /// The operating system the bundle was built and tested on.
    #[serde(default)]
    pub platform: String,
}

/// Who ran the tests: recorded on every result and build (build spec O-8).
#[derive(Debug, Clone)]
pub struct Reporter {
    /// The authenticated identity (`remote_agents/<key>`, `users/<key>`, `internal/…`).
    pub id: String,
    pub name: String,
    pub run_by: String,
    /// Reported from outside a test run the hub handed out (a customer's CI, a Mac).
    pub external: bool,
}

#[derive(Debug, Clone, Default)]
pub struct BundleTally {
    pub passed: usize,
    pub failed: usize,
    pub regressions: Vec<Value>,
}

impl BundleTally {
    pub fn add(&mut self, o: BundleTally) {
        self.passed += o.passed;
        self.failed += o.failed;
        self.regressions.extend(o.regressions);
    }
}

/// Container work types this loop runs.
pub const CONTAINER_WORK: &[&str] = &["test_run", "git_import", "git_export", "backup"];

/// The container work this process runs itself. With `KODEHUB_BUILDS=worker` build and test
/// work is left to workers, which take it through the API (build spec O-4): the orchestrator
/// then never runs a build or a test.
pub fn container_work() -> Vec<String> {
    let to_workers = std::env::var("KODEHUB_BUILDS").as_deref() == Ok("worker");
    CONTAINER_WORK
        .iter()
        .filter(|t| !(to_workers && **t == "test_run"))
        .map(|s| s.to_string())
        .collect()
}

/// The operating system the hub's own build and test jobs run on: Linux for Kubernetes Jobs
/// (Kind is Linux only), this machine for local jobs.
pub fn hub_platform() -> String {
    if std::env::var("KODEHUB_RUNTIME").as_deref() == Ok("kubernetes") {
        "linux".into()
    } else {
        kodehub_store::releases::host_platform().into()
    }
}

/// Where the artifact of a test bundle is kept: by closure hash, per language, and per
/// platform when it is not the hub's own.
pub fn bundle_artifact_key(
    project: &str,
    bundle: &str,
    language: Language,
    platform: &str,
) -> String {
    let target = if platform == hub_platform() {
        format!("{}-test", language.as_str())
    } else {
        format!("{}-test-{platform}", language.as_str())
    };
    artifact_key(project, bundle, &target)
}

impl Orchestrator {
    /// The orchestrator's planning and recording, for the API routes a worker calls. It
    /// never starts a job from there.
    pub fn for_api(s: &crate::AppState) -> Orchestrator {
        Orchestrator {
            store: s.store.clone(),
            runner: s.runner.clone(),
            storage: kodehub_storage::StorageClient::from_env_or_local(&s.runner.home),
            jobs: JobRuntime::Local {
                worker: "kodehub-worker".into(),
                env: vec![],
            },
            owner: "api".into(),
            events: s.events.clone(),
        }
    }

    /// Claim and run one container work item. `Ok(false)` when there was nothing to do.
    pub async fn tick(&self) -> anyhow::Result<bool> {
        let types = container_work();
        let Some(w) = self.store.claim_next(&self.owner, &types, 1800).await? else {
            return Ok(false);
        };
        let key = w["_key"].as_str().unwrap_or_default().to_string();
        let project = w["project"].as_str().unwrap_or_default().to_string();
        let target = w["target"].as_str().unwrap_or("project").to_string();
        let kind = w["agent_type"].as_str().unwrap_or("test_run").to_string();
        let res = kodehub_store::with_project(project.clone(), async {
            match kind.as_str() {
                "git_import" => self.git_import(&project, &w).await,
                "git_export" => self.git_export(&project, &w).await,
                "backup" => self.backup(&project).await,
                _ => self.test_target(&project, &target, Some(&key)).await,
            }
        })
        .await;
        match res {
            Ok(summary) => {
                self.store
                    .complete_work_item(
                        &key,
                        &self.owner,
                        json!({"tested": target}),
                        summary.clone(),
                    )
                    .await?;
                kodehub_store::with_project(project, async {
                    self.events
                        .emit("test.result", json!({"work_item": key, "summary": summary}));
                })
                .await;
            }
            Err(e) => {
                tracing::warn!("test run {key} failed: {e:#}");
                // infrastructure failure: give the item back for another try after a pause
                self.store
                    .fail_work_item(&key, &self.owner, &format!("{e:#}"), json!({}))
                    .await?;
            }
        }
        Ok(true)
    }

    /// A Git credential for the project (layered: acting user, project, owner), passed to the
    /// container only as a secret environment variable.
    async fn git_secret(&self, project: &str) -> anyhow::Result<Vec<(String, String)>> {
        Ok(self
            .store
            .resolve_git_credential(project, None)
            .await?
            .map(|s| vec![("GIT_TOKEN".to_string(), s.expose().to_string())])
            .unwrap_or_default())
    }

    async fn job_with(
        &self,
        kind: &str,
        name: &str,
        input: &Value,
        secret_env: Vec<(String, String)>,
    ) -> anyhow::Result<Value> {
        let id = format!(
            "{}-{}",
            name,
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let project = kodehub_store::request_project().unwrap_or_else(|| "_".into());
        let in_key = format!("projects/{project}/jobs/{id}/input.json");
        let out_key = format!("projects/{project}/jobs/{id}/output.json");
        self.storage
            .put(BUCKET, &in_key, serde_json::to_vec(input)?)
            .await?;
        let outcome = self
            .jobs
            .run(&JobSpec {
                kind: kind.into(),
                container_type: None,
                input_key: in_key,
                output_key: out_key.clone(),
                timeout: Duration::from_secs(1800),
                env: vec![],
                secret_env,
                name: name.into(),
            })
            .await?;
        match self.storage.get(BUCKET, &out_key).await? {
            Some(b) => Ok(serde_json::from_slice(&b)?),
            None => Ok(
                json!({"ok": false, "error": format!("{kind} job wrote no output: {}", outcome.logs)}),
            ),
        }
    }

    /// Git import (spec §13.1): the deterministic container clones and parses; the units are
    /// staged and an import agent is asked for the C4 mapping.
    async fn git_import(&self, project: &str, w: &Value) -> anyhow::Result<Value> {
        let key = w["_key"].as_str().unwrap_or_default();
        let out = self
            .job_with(
                "git-import",
                key,
                &w["task"],
                self.git_secret(project).await?,
            )
            .await?;
        if out["ok"] != true {
            anyhow::bail!(
                "git import failed: {}",
                out["error"].as_str().unwrap_or("?")
            );
        }
        let units = out["units"].as_array().cloned().unwrap_or_default();
        let n = self.store.stage_import(key, &out, &units).await?;
        let brief: Vec<Value> = units
            .iter()
            .map(|u| json!({"id": u["id"], "kind": u["kind"], "language": u["language"], "file": u["file"],
                            "package": u["package"], "module": u["module"], "decomposed": u["decomposed"]}))
            .collect();
        let agent = self
            .store
            .enqueue(&NewWorkItem {
                project: project.into(),
                agent_type: "import".into(),
                kind: "map_import".into(),
                target: Some(kodehub_store::c4::project_node_of(project)),
                priority: kodehub_store::queue::PRIORITY_NORMAL,
                task: json!({"import": key, "repo_url": out["repo_url"], "commit": out["commit"],
                             "summary": out["summary"], "units": brief,
                             "note": "answer with one import_mapping action naming this import"}),
                requested_by: w["requested_by"].as_str().map(str::to_string),
                ..Default::default()
            })
            .await?;
        Ok(
            json!({"staged": n, "commit": out["commit"], "summary": out["summary"], "import_agent": agent["_key"]}),
        )
    }

    /// Git export (spec §13.2): render the live versions as ordinary files and push them.
    async fn git_export(&self, project: &str, w: &Value) -> anyhow::Result<Value> {
        let files = self.export_files(project).await?;
        let mut input = w["task"].clone();
        input["files"] = json!(files);
        let out = self
            .job_with(
                "git-export",
                w["_key"].as_str().unwrap_or("export"),
                &input,
                self.git_secret(project).await?,
            )
            .await?;
        if out["ok"] != true {
            anyhow::bail!(
                "git export failed: {}",
                out["error"].as_str().unwrap_or("?")
            );
        }
        Ok(out)
    }

    /// Back up the project's graph into storage (hybrid storage ships it off-site).
    pub async fn backup(&self, project: &str) -> anyhow::Result<Value> {
        let dump = self.store.export_project(project).await?;
        let key = format!(
            "projects/{project}/backups/db-{}.json",
            now_iso().replace([':', '.'], "-")
        );
        let bytes = serde_json::to_vec(&dump)?;
        self.storage.put(BUCKET, &key, bytes.clone()).await?;
        let mut out = json!({"key": key, "bytes": bytes.len()});
        // the `backup` schedule also drives the backup of the whole hub (database and object
        // store) when a destination is set for it (H-30). Every project has its own schedule;
        // one whole-hub backup per half hour is enough for all of them.
        match self.store.backup_hub_if_due(30).await {
            Ok(Some(hub)) => out["hub"] = hub,
            Ok(None) => {}
            Err(e) => {
                tracing::warn!("whole-hub backup failed: {e}");
                out["hub_error"] = json!(e.to_string());
            }
        }
        Ok(out)
    }

    /// The project as files: one rendered crate / package per language (tests included) and a
    /// `KODEHUB.md` describing the C4 graph. Kodehub stays the source of truth.
    pub async fn export_files(&self, project: &str) -> anyhow::Result<BTreeMap<String, String>> {
        let g = self.store.load_code_graph().await?;
        let mut files = BTreeMap::new();
        for lang in [Language::Rust, Language::Python] {
            let roots: Vec<String> = g
                .symbols
                .values()
                .filter(|s| s.language == lang)
                .map(|s| s.id.clone())
                .collect();
            if roots.is_empty() {
                continue;
            }
            let r = kodehub_render::render(&kodehub_render::RenderRequest {
                graph: &g,
                roots,
                language: lang,
                include_tests: true,
                namespaces: vec![],
                harness: None,
            })?;
            for (p, c) in r.files {
                files.insert(format!("{}/{p}", lang.as_str()), c);
            }
        }
        let tree = self
            .store
            .aql(
                "FOR v, e, p IN 1..6 OUTBOUND @root @@contains
                   RETURN {depth: LENGTH(p.edges), id: v._id, name: v.title || v.name || v.display_name}",
                json!({"root": self.store.project_node()?}),
            )
            .await?;
        let mut md = format!(
            "# {project}\n\nExported by Kodehub — this repository is a mirror. Kodehub is the source of truth;\nchanges made here are not merged back.\n\n## Philosophy\n\n{}\n\n## Architecture\n\n",
            self.store
                .get_philosophy()
                .await?
                .and_then(|p| p["text"].as_str().map(str::to_string))
                .unwrap_or_default()
        );
        for n in tree {
            let d = n["depth"].as_u64().unwrap_or(1) as usize;
            md.push_str(&format!(
                "{}- {} (`{}`)\n",
                "  ".repeat(d.saturating_sub(1)),
                n["name"].as_str().unwrap_or(""),
                n["id"].as_str().unwrap_or("")
            ));
        }
        files.insert("KODEHUB.md".into(), md);
        Ok(files)
    }

    /// Tests that cover `target`: `project` = every test; a C4 node = tests reaching anything
    /// beneath it; a symbol = tests reaching it (or itself, for a test).
    pub async fn tests_for_target(
        &self,
        g: &CodeGraph,
        target: &str,
    ) -> anyhow::Result<Vec<String>> {
        if target == "project"
            || target.starts_with("projects/")
            || target.starts_with("philosophy/")
        {
            return Ok(g
                .symbols
                .values()
                .filter(|s| s.kind == Kind::Test)
                .map(|s| s.id.clone())
                .collect());
        }
        let mut syms: BTreeSet<String> = BTreeSet::new();
        if let Some(k) = target
            .strip_prefix("code/")
            .or_else(|| target.strip_prefix("tests/"))
        {
            syms.insert(k.to_string());
        } else {
            let rows = self
                .store
                .aql(
                    "FOR v IN 1..10 OUTBOUND @n @@contains
                       FILTER PARSE_IDENTIFIER(v._id).collection IN ['code', 'tests'] RETURN v._key",
                    json!({"n": target}),
                )
                .await?;
            syms.extend(rows.iter().filter_map(|v| v.as_str().map(str::to_string)));
        }
        let mut tests = BTreeSet::new();
        for s in &syms {
            if g.symbols.get(s).is_some_and(|x| x.kind == Kind::Test) {
                tests.insert(s.clone());
            } else if g.symbols.contains_key(s) {
                tests.extend(g.tests_reaching(s));
            }
        }
        Ok(tests.into_iter().collect())
    }

    async fn job(
        &self,
        kind: &str,
        ctype: Option<&str>,
        name: &str,
        input: &Value,
    ) -> anyhow::Result<Value> {
        let id = format!(
            "{}-{}",
            name,
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let project = kodehub_store::request_project().unwrap_or_else(|| "_".into());
        let in_key = format!("projects/{project}/jobs/{id}/input.json");
        let out_key = format!("projects/{project}/jobs/{id}/output.json");
        self.storage
            .put(BUCKET, &in_key, serde_json::to_vec(input)?)
            .await?;
        let outcome = self
            .jobs
            .run(&JobSpec {
                kind: kind.into(),
                container_type: ctype.map(str::to_string),
                input_key: in_key,
                output_key: out_key.clone(),
                timeout: Duration::from_secs(if kind == "build" { 1800 } else { 900 }),
                env: vec![],
                secret_env: vec![],
                name: name.into(),
            })
            .await?;
        let out = match self.storage.get(BUCKET, &out_key).await? {
            Some(b) => serde_json::from_slice(&b)?,
            None => {
                json!({"ok": false, "error": format!("{kind} job wrote no output: {}", outcome.logs)})
            }
        };
        let mut out = out;
        out["job"] = json!({"runtime": outcome.runtime, "name": outcome.job, "ok": outcome.ok,
                            "duration_ms": outcome.duration_ms});
        Ok(out)
    }

    /// What a test run of `target` needs: per language one bundle of tests, keyed by the
    /// closure hash of everything the tests reach. The plan is the hub's own statement of
    /// what is to be tested: results are later recorded against the versions and closure
    /// hashes named here, never against what a worker says it ran (build spec O-8).
    ///
    /// `platform`: the operating system the bundles are built and run on. An artifact built
    /// on one platform is not the artifact of another, so only the hub's own platform uses
    /// the plain artifact key.
    pub async fn plan_test_run(
        &self,
        project: &str,
        target: &str,
        platform: &str,
    ) -> anyhow::Result<TestPlan> {
        let g = self.store.load_code_graph().await?;
        let tests = self.tests_for_target(&g, target).await?;
        let mut by_lang: BTreeMap<Language, Vec<String>> = BTreeMap::new();
        for t in &tests {
            if let Some(s) = g.symbols.get(t) {
                by_lang.entry(s.language).or_default().push(t.clone());
            }
        }
        let mut bundles = Vec::new();
        for (language, ids) in by_lang {
            let bundle = self.runner.bundle_key(&g, language, &ids)?;
            let artifact = bundle_artifact_key(project, &bundle, language, platform);
            let tests = ids
                .iter()
                .map(|t| {
                    let s = &g.symbols[t];
                    PlannedTest {
                        id: t.clone(),
                        name: s.display_name.clone(),
                        version: s.version.clone(),
                        closure_hash: g.closure_hash(t).unwrap_or_default(),
                    }
                })
                .collect();
            bundles.push(BundlePlan {
                language,
                exists: self.storage.exists(BUCKET, &artifact).await?,
                bundle,
                artifact_key: artifact,
                tests,
            });
        }
        Ok(TestPlan {
            target: target.to_string(),
            tests: tests.len(),
            bundles,
            graph: g,
        })
    }

    /// Record what happened to one bundle of a test run: the build (when one was made) and
    /// one formal `test_logs` entry per planned test, each with the platform it ran on, the
    /// closure hash it ran at and the authenticated identity that ran it (O-7, O-8).
    pub async fn record_bundle(
        &self,
        target: &str,
        work_item: Option<&str>,
        g: &CodeGraph,
        b: &BundlePlan,
        report: &BundleReport,
        by: &Reporter,
    ) -> anyhow::Result<BundleTally> {
        let lang = b.language;
        let ids: Vec<String> = b.tests.iter().map(|t| t.id.clone()).collect();
        let platform = kodehub_store::releases::platform_name(&report.platform)?;
        if let Some(manifest) = &report.built {
            // where the build ran travels with its manifest
            let mut manifest = manifest.clone();
            manifest["ran_on"] = json!(platform);
            self.record_artifact(&b.bundle, lang, &b.artifact_key, &manifest, g, &ids, by)
                .await?;
        }
        let mut tally = BundleTally::default();
        let reported: BTreeMap<&str, &Value> = report
            .results
            .iter()
            .filter_map(|r| Some((r["id"].as_str()?, r)))
            .collect();
        for t in &b.tests {
            // a failed build fails every test of the bundle; a test the worker did not
            // report on has not passed
            let (status, output, duration) = match (&report.build_log, reported.get(t.id.as_str()))
            {
                (Some(log), _) => ("fail", format!("build failed:\n{log}"), json!(0)),
                (None, Some(r)) => (
                    if r["status"] == "pass" || r["status"] == "passed" {
                        "pass"
                    } else {
                        "fail"
                    },
                    r["output"].as_str().unwrap_or("").to_string(),
                    r["duration_ms"].clone(),
                ),
                (None, None) => (
                    "fail",
                    "the worker reported no result for this test".into(),
                    json!(0),
                ),
            };
            if status == "pass" {
                tally.passed += 1;
            } else {
                tally.failed += 1;
                if self.is_new_failure(&t.id).await? {
                    tally.regressions.push(json!(t.id));
                }
            }
            // the bundle's build: recorded with or without a platform
            let targeted = self
                .store
                .platform_if_targeted(std::slice::from_ref(&t.version), &platform)
                .await?;
            let target_name = format!("{}-test", lang.as_str());
            let mut build = None;
            for p in [targeted.as_deref(), None] {
                let k = kodehub_store::deploy::build_local_key(&b.bundle, &target_name, p);
                let id = format!("builds/{}", self.store.db.pkey(&k)?);
                if self.store.get_node(&id).await.is_ok() {
                    build = Some(id);
                    break;
                }
            }
            let doc = json!({
                "test": t.id, "test_name": t.name, "test_version": t.version,
                "closure_hash": t.closure_hash, "status": status,
                "output": output, "duration_ms": duration, "ran_at": now_iso(),
                "formal": true, "run_by": by.run_by, "work_item": work_item,
                "bundle": b.bundle, "scope": target,
                "platform": platform, "worker": by.id, "worker_name": by.name,
                "external": by.external,
            });
            self.store.record_test_log(doc, build.as_deref()).await?;
        }
        Ok(tally)
    }

    /// Close a test run: new failures become high-priority rework (spec §5.6, §5.7), and a
    /// new failure of code an agent handed in counts against that agent (H-23).
    pub async fn finish_test_run(
        &self,
        project: &str,
        plan: &TestPlan,
        tally: &BundleTally,
        built: usize,
        reused: usize,
        runtime: &str,
    ) -> anyhow::Result<Value> {
        let mut rework = Vec::new();
        for t in &tally.regressions {
            let test = t.as_str().unwrap_or_default();
            if let Some(k) = self.queue_rework(project, &plan.graph, test).await? {
                rework.push(k);
            }
            if let Err(e) = self.blame_regression(project, &plan.graph, test).await {
                tracing::warn!("regression of {test}: not counted against an agent: {e:#}");
            }
        }
        let bundles: Vec<Value> = plan
            .bundles
            .iter()
            .map(|b| json!({"language": b.language, "bundle": b.bundle, "artifact": b.artifact_key, "tests": b.tests.len()}))
            .collect();
        Ok(
            json!({"target": plan.target, "tests": plan.tests, "passed": tally.passed, "failed": tally.failed,
                  "bundles_built": built, "bundles_reused": reused, "bundles": bundles,
                  "regressions": tally.regressions, "rework": rework, "runtime": runtime}),
        )
    }

    /// A formal test newly fails: when the code it exercises was last changed by work an
    /// agent handed in through the CLI, that is a failed round of that agent's change.
    async fn blame_regression(
        &self,
        project: &str,
        g: &CodeGraph,
        test: &str,
    ) -> anyhow::Result<()> {
        let closure: Vec<String> = g
            .closure(&[test.to_string()], false)
            .map(|m| m.into_keys().collect())
            .unwrap_or_default();
        let rows = self
            .store
            .aql(
                "FOR w IN work_items FILTER w.project == @p AND w.proposal.state == 'accepted'
                     AND w.rolled_back == null AND w.submitted_by != null
                     AND LENGTH(INTERSECTION(ATTRIBUTES(w.proposal.accepted_versions || {}), @closure)) > 0
                   SORT w.proposal.accepted_at DESC LIMIT 1 RETURN w",
                json!({"p": project, "closure": closure}),
            )
            .await?;
        let Some(w) = rows.first() else {
            return Ok(());
        };
        if let Some(agent) = self.store.submitting_agent(w).await? {
            self.store
                .record_agent_failure(
                    project,
                    &agent,
                    w["_key"].as_str(),
                    &format!("the formal test {test} newly fails on code it changed"),
                )
                .await?;
        }
        Ok(())
    }

    /// Run the formal tests for a target in containers and record them.
    pub async fn test_target(
        &self,
        project: &str,
        target: &str,
        work_item: Option<&str>,
    ) -> anyhow::Result<Value> {
        let plan = self.plan_test_run(project, target, &hub_platform()).await?;
        let g = &plan.graph;
        let (mut built, mut reused) = (0usize, 0usize);
        let mut tally = BundleTally::default();
        // where a job ran: a Kubernetes Job is a Linux container, a local job is this machine
        let job_platform = |out: &Value| -> &'static str {
            if out["job"]["runtime"] == "local" {
                kodehub_store::releases::host_platform()
            } else {
                "linux"
            }
        };
        let by = Reporter {
            id: format!("internal/{}", self.owner),
            name: "the hub's own worker".into(),
            run_by: "test-container".into(),
            external: false,
        };
        for b in &plan.bundles {
            let lang = b.language;
            let ids: Vec<String> = b.tests.iter().map(|t| t.id.clone()).collect();
            let mut report = BundleReport {
                platform: kodehub_store::releases::host_platform().into(),
                ..Default::default()
            };
            if b.exists {
                reused += 1;
            } else {
                let out = self
                    .job(
                        "build",
                        None,
                        &format!("{}-{}", work_item.unwrap_or("adhoc"), lang.as_str()),
                        &json!({"project": project, "language": lang, "tests": ids, "graph": g, "artifact_key": b.artifact_key}),
                    )
                    .await?;
                report.platform = job_platform(&out).into();
                if out["ok"] == true {
                    built += 1;
                    report.built = Some(out["manifest"].clone());
                } else {
                    report.build_log = Some(
                        out["log"]
                            .as_str()
                            .or(out["error"].as_str())
                            .unwrap_or("build failed")
                            .to_string(),
                    );
                }
            }
            if report.build_log.is_none() {
                let out = self
                    .job(
                        "test",
                        Some(lang.as_str()),
                        &format!("{}-{}", work_item.unwrap_or("adhoc"), lang.as_str()),
                        &json!({"artifact_key": b.artifact_key, "tests": ids}),
                    )
                    .await?;
                if out["ok"] != true {
                    anyhow::bail!("test job failed: {}", out["error"]);
                }
                report.platform = job_platform(&out).into();
                report.results = out["results"].as_array().cloned().unwrap_or_default();
            }
            tally.add(
                self.record_bundle(target, work_item, g, b, &report, &by)
                    .await?,
            );
        }
        self.finish_test_run(project, &plan, &tally, built, reused, self.jobs.name())
            .await
    }

    /// A failure is new when the test's previous formal result (at any closure) was a pass,
    /// or it never ran formally before.
    async fn is_new_failure(&self, test: &str) -> anyhow::Result<bool> {
        let prev = self
            .store
            .aql(
                "FOR t IN @@test_logs FILTER t.test == @s AND t.formal != false AND t.kind != 'run'
                   SORT t.ran_at DESC LIMIT 1 RETURN t.status",
                json!({"s": test}),
            )
            .await?;
        Ok(prev.first().and_then(Value::as_str) != Some("fail"))
    }

    async fn queue_rework(
        &self,
        project: &str,
        g: &CodeGraph,
        test: &str,
    ) -> anyhow::Result<Option<Value>> {
        // one open rework item per failing test
        let open = self
            .store
            .list_work_items(Some(project), None, 500)
            .await?
            .into_iter()
            .any(|w| {
                matches!(w["state"].as_str(), Some("queued" | "claimed"))
                    && w["failing_tests"]
                        .as_array()
                        .is_some_and(|f| f.iter().any(|x| x == test))
            });
        if open {
            return Ok(None);
        }
        // the code the test exercises (its closure), nearest first
        let target = g
            .edges
            .iter()
            .find(|e| e.from == test && e.kind.is_build_dependency())
            .map(|e| kodehub_store::queries::node_id(g, &e.to))
            .or_else(|| {
                g.edges
                    .iter()
                    .find(|e| {
                        e.to == test && e.kind == kodehub_core::model::CodeEdgeKind::TestedWith
                    })
                    .map(|e| kodehub_store::queries::node_id(g, &e.from))
            })
            .unwrap_or_else(|| format!("tests/{test}"));
        let w = self
            .store
            .enqueue(&NewWorkItem {
                project: project.into(),
                agent_type: "coding".into(),
                kind: "fix_failure".into(),
                target: Some(target),
                priority: PRIORITY_HIGH,
                task: json!({"failing_test": test, "note": "a formal test run found a new failure; fix the code or the test"}),
                failing_tests: vec![test.to_string()],
                requested_by: Some("orchestrator".into()),
                ..Default::default()
            })
            .await?;
        Ok(Some(w["_key"].clone()))
    }

    /// A build (docs/ontology.md `builds`) of a test bundle, linked to the versions it was
    /// built from (spec §5.2): the tests and everything in their closures.
    #[allow(clippy::too_many_arguments)]
    async fn record_artifact(
        &self,
        bkey: &str,
        lang: Language,
        akey: &str,
        manifest: &Value,
        g: &CodeGraph,
        ids: &[String],
        by: &Reporter,
    ) -> anyhow::Result<()> {
        let target = format!("{}-test", lang.as_str());
        let members: Vec<String> = g
            .closure(ids, false)
            .map(|m| m.into_values().collect())
            .unwrap_or_default();
        // a build of a component with declared build targets says which platform it is (H-28)
        let ran_on = manifest["ran_on"]
            .as_str()
            .unwrap_or_else(|| kodehub_store::releases::host_platform());
        let platform = self.store.platform_if_targeted(&members, ran_on).await?;
        self.store
            .record_build(
                bkey,
                &target,
                json!({"status": "ok", "storage_key": akey, "tests": manifest["tests"].as_array().map(|a| a.len()),
                       "toolchain": manifest["toolchain"], "path": akey, "platform": platform,
                       "worker": by.id, "worker_name": by.name}),
                &members,
                None,
            )
            .await?;
        Ok(())
    }

    /// Spec §11.4: the sysadmin (cluster manager) agent wakes on an interval, checks health and
    /// utilization, and goes back to sleep when all is well. The check is deterministic; only when
    /// agent work is held back by caps, or the machine is overloaded, is a sysadmin agent queued
    /// with the metrics to form and apply a hypothesis (`set_caps`). Humans' hard limits stay.
    pub async fn sysadmin_check(&self) -> anyhow::Result<Option<Value>> {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2) as f64;
        let load1 = std::fs::read_to_string("/proc/loadavg").ok().and_then(|l| {
            l.split_whitespace()
                .next()
                .and_then(|x| x.parse::<f64>().ok())
        });
        let claims = self.store.active_claims().await?;
        let queued = self
            .store
            .db
            .aql_raw(
                "FOR w IN work_items FILTER w.state == 'queued' AND w.agent_type IN @types
                   COLLECT p = w.project, t = w.agent_type WITH COUNT INTO n RETURN {p, t, n}",
                json!({"types": kodehub_store::queue::AGENT_TYPES}),
            )
            .await?;
        let overloaded = load1.is_some_and(|l| l > cpus * 1.5);
        let waiting: u64 = queued.iter().filter_map(|r| r["n"].as_u64()).sum();
        let running: u64 = claims.values().sum();
        if waiting == 0 && !overloaded {
            return Ok(None); // all is well: back to sleep
        }
        // the project with the most waiting agent work hosts the sysadmin item
        let Some(project) = queued
            .iter()
            .max_by_key(|r| r["n"].as_u64().unwrap_or(0))
            .and_then(|r| r["p"].as_str())
            .map(str::to_string)
        else {
            return Ok(None);
        };
        let open = self
            .store
            .list_work_items(Some(&project), None, 200)
            .await?
            .into_iter()
            .any(|w| {
                w["agent_type"] == "sysadmin"
                    && matches!(w["state"].as_str(), Some("queued" | "claimed"))
            });
        if open {
            return Ok(None);
        }
        let caps = self.store.resolve_chain(&["app".into()]).await?;
        let w = self
            .store
            .enqueue(&NewWorkItem {
                target: Some(kodehub_store::c4::project_node_of(&project)),
                project,
                agent_type: "sysadmin".into(),
                kind: "tune_caps".into(),
                priority: kodehub_store::queue::PRIORITY_LOW,
                task: json!({
                    "cpus": cpus, "load1": load1, "overloaded": overloaded,
                    "running_agents": running, "waiting_agent_items": waiting,
                    "queued_by_type": queued,
                    "current_caps": caps.get("agent_caps").map(|c| c["value"].clone()),
                    "hard_limit": caps.get("agent_caps_hard_limit").map(|c| c["value"].clone()),
                    "note": "if the cluster has spare capacity raise caps for the waiting types; if overloaded scale back; never exceed the hard limit",
                }),
                requested_by: Some("sysadmin-timer".into()),
                ..Default::default()
            })
            .await?;
        Ok(Some(w))
    }

    /// Run forever: claim container work, sleep when idle.
    pub fn spawn(self) {
        let sys = self.clone();
        tokio::spawn(async move {
            let every = std::env::var("KODEHUB_SYSADMIN_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(600);
            loop {
                tokio::time::sleep(Duration::from_secs(every)).await;
                if let Err(e) = sys.sysadmin_check().await {
                    tracing::warn!("sysadmin check: {e:#}");
                }
            }
        });
        tokio::spawn(async move {
            loop {
                match self.tick().await {
                    Ok(true) => continue,
                    Ok(false) => tokio::time::sleep(Duration::from_secs(2)).await,
                    Err(e) => {
                        tracing::warn!("orchestrator tick: {e:#}");
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                }
            }
        });
    }
}

/// The agent side of the orchestrator (spec §4): claim agent work items (caps enforced by the
/// claim), register the intent, run one ephemeral agent task per step, apply its results, and
/// close, retry, escalate or block the item. Coding work goes through the proposal engine.
#[derive(Clone)]
pub struct AgentDispatcher {
    pub store: Store,
    pub engine: std::sync::Arc<kodehub_agents::Engine>,
    pub owner: String,
    pub events: Events,
}

impl AgentDispatcher {
    pub async fn tick(&self) -> anyhow::Result<bool> {
        let types: Vec<String> = kodehub_store::queue::AGENT_TYPES
            .iter()
            .map(|s| s.to_string())
            .collect();
        let Some(w) = self.store.claim_next(&self.owner, &types, 1800).await? else {
            return Ok(false);
        };
        let key = w["_key"].as_str().unwrap_or_default().to_string();
        let project = w["project"].as_str().unwrap_or_default().to_string();
        let this = self.clone();
        let wk = key.clone();
        kodehub_store::with_project(
            project.clone(),
            kodehub_agents::CURRENT_WORK_ITEM.scope(wk, async move { this.handle(&w).await }),
        )
        .await?;
        Ok(true)
    }

    async fn handle(&self, w: &Value) -> anyhow::Result<()> {
        let key = w["_key"].as_str().unwrap_or_default().to_string();
        let project = w["project"].as_str().unwrap_or_default().to_string();
        let agent_type = w["agent_type"].as_str().unwrap_or("coding").to_string();
        let kind = w["kind"].as_str().unwrap_or("").to_string();
        let target = w["target"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| kodehub_store::c4::project_node_of(&project));
        self.events.emit(
            "agent.activity",
            json!({"role": agent_type, "work_item": key, "message": format!("claimed {kind} on {target}")}),
        );
        // the documentation agent changes no code: it declares no intent and negotiates with
        // nobody; one node, one document, then it moves on (DOC-5)
        if agent_type == kodehub_store::docs::DOC_AGENT {
            match self.engine.document_node(w).await {
                Ok(result) => {
                    let log = result.get("change_log").cloned().unwrap_or(Value::Null);
                    self.store
                        .complete_work_item(&key, &self.owner, log, result)
                        .await?;
                    self.events
                        .emit("document.changed", json!({"node": target}));
                }
                Err(kodehub_agents::AgentError::Blocked(msg)) => {
                    self.store
                        .notify(
                            &project,
                            "external_blocker",
                            &msg,
                            json!({"work_item": key, "agent_type": agent_type}),
                        )
                        .await?;
                    self.store.block_work_item(&key, &self.owner, &msg).await?;
                }
                Err(e) => {
                    self.store
                        .fail_work_item(&key, &self.owner, &e.to_string(), json!({}))
                        .await?;
                }
            }
            self.events.emit("work.updated", json!({"work_item": key}));
            return Ok(());
        }
        // declared intent (spec §10.1): the node it will change
        let d = self
            .store
            .register_intent(&key, std::slice::from_ref(&target), &kind, false)
            .await?;
        match d["decision"].as_str() {
            Some("absorbed") | Some("sequenced") => {
                self.events.emit(
                    "agent.activity",
                    json!({"role": agent_type, "work_item": key, "decision": d}),
                );
                return Ok(());
            }
            _ => {}
        }
        let outcome = if agent_type == "coding" {
            self.coding(w, &kind, &target).await
        } else if agent_type == "review" {
            // reviews run inside a work item's proposal; a standalone review item is informational
            Ok(Outcome::Done(
                json!({"note": "reviews run inside work item proposals"}),
            ))
        } else {
            self.role(w, &agent_type).await
        };
        match outcome {
            Ok(Outcome::Done(result)) => {
                let log = result.get("change_log").cloned().unwrap_or(Value::Null);
                self.store
                    .complete_work_item(&key, &self.owner, log, result)
                    .await?;
            }
            Ok(Outcome::Waiting) => {
                self.store.park_work_item(&key, &self.owner).await?;
            }
            Ok(Outcome::Failed(reason, log)) => {
                self.store
                    .fail_work_item(&key, &self.owner, &reason, log)
                    .await?;
            }
            Err(kodehub_agents::AgentError::Blocked(msg)) => {
                self.store
                    .notify(
                        &project,
                        "external_blocker",
                        &msg,
                        json!({"work_item": key, "agent_type": agent_type}),
                    )
                    .await?;
                self.store.block_work_item(&key, &self.owner, &msg).await?;
            }
            Err(e) => {
                self.store
                    .fail_work_item(&key, &self.owner, &e.to_string(), json!({}))
                    .await?;
            }
        }
        self.events.emit("work.updated", json!({"work_item": key}));
        Ok(())
    }

    /// Coding work: the work item's proposal driven through plan → tests → code → blind review
    /// → formal tests → acceptance. Requirement edits reuse the engine's requirement path.
    async fn coding(&self, w: &Value, kind: &str, target: &str) -> kodehub_agents::Result<Outcome> {
        let key = w["_key"].as_str().unwrap_or_default().to_string();
        let cs_key = if kind == "requirement_changed" {
            let req = kodehub_store::key_of(target).to_string();
            let by = w["requested_by"].as_str().unwrap_or("human").to_string();
            let k = self.engine.on_requirement_edited(&req, &by, &key).await?;
            if k != key {
                // another open proposal already addresses this edit: this item folds into it
                return Ok(Outcome::Done(
                    json!({"addressed_by": k, "change_log": format!("requirement {req} is addressed by work item {k}")}),
                ));
            }
            k
        } else if w["proposal"].is_object() {
            // the item already carries its proposal (opened by hand or in chat): resume it
            self.engine.execute(&key).await?;
            key.clone()
        } else {
            let reqs: Vec<String> = self
                .store
                .requirements_for(target)
                .await
                .ok()
                .and_then(|c| c["requirements"].as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter(|r| r["inherited"] == false || r["distance"].as_u64().unwrap_or(9) <= 1)
                .filter_map(|r| r["key"].as_str().map(str::to_string))
                .collect();
            let failing = w["failing_tests"].clone();
            self.store
                .open_proposal(
                    &key,
                    &format!("{} {}", kind.replace('_', " "), target),
                    &format!(
                        "Work item {key}: {kind} on {target}. Task: {}. Failing tests: {failing}. Earlier attempts: {}",
                        w["task"],
                        w["history"]
                    ),
                    &reqs,
                    "orchestrator",
                )
                .await?;
            self.store
                .patch_proposal(&key, json!({"origin": kind}))
                .await?;
            self.engine.plan(&key).await?;
            key.clone()
        };
        let cs = self.store.get_proposal(&cs_key).await?;
        Ok(match cs["state"].as_str() {
            Some("accepted") => Outcome::Done(json!({"work_item": cs_key, "accepted": true,
                                                     "change_log": cs["activity"]})),
            Some("planned") => Outcome::Waiting,
            Some(other) => Outcome::Failed(
                format!(
                    "the proposal of {cs_key} ended {other}: {}",
                    cs["error"].as_str().unwrap_or("")
                ),
                json!({"work_item": cs_key, "state": other}),
            ),
            None => Outcome::Failed("the proposal vanished".into(), json!({})),
        })
    }

    /// Any other role: one agent call, then its actions applied through the store.
    async fn role(&self, w: &Value, agent_type: &str) -> kodehub_agents::Result<Outcome> {
        let out = self.engine.run_role(agent_type, w).await?;
        let actions = out.json["actions"].as_array().cloned().unwrap_or_default();
        let project = w["project"].as_str().unwrap_or_default().to_string();
        let ctx = kodehub_agents::actions::ApplyCtx {
            store: &self.store,
            project: &project,
            work_item: w,
            agent_type,
        };
        let report = kodehub_agents::actions::apply(&ctx, &actions).await?;
        if let Some(msg) = report["blocked"].as_str() {
            return Err(kodehub_agents::AgentError::Blocked(msg.to_string()));
        }
        Ok(Outcome::Done(
            json!({"change_log": out.json["change_log"], "report": report,
                                 "backend": out.backend, "model": out.model}),
        ))
    }

    pub fn spawn(self) {
        tokio::spawn(async move {
            loop {
                match self.tick().await {
                    Ok(true) => continue,
                    Ok(false) => tokio::time::sleep(Duration::from_millis(500)).await,
                    Err(e) => {
                        tracing::warn!("agent dispatcher: {e:#}");
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                }
            }
        });
    }
}

enum Outcome {
    Done(Value),
    /// Waiting for a human (a plan, where `agents.human_approves_plans` is on).
    Waiting,
    Failed(String, Value),
}

/// The kickoff chain for a new project (spec §14.2): the architect cleans up the philosophy
/// (when it came from a transcript) and evaluates the requirements; then one planning agent per
/// context. Later levels are enqueued by the planning agents themselves.
pub async fn enqueue_kickoff(
    store: &Store,
    project: &str,
    contexts: &[String],
    raw_transcript: bool,
    by: &str,
) -> anyhow::Result<Vec<Value>> {
    let mut out = Vec::new();
    let mut prev: Vec<String> = Vec::new();
    let mk = |agent: &str, kind: &str, target: &str, deps: Vec<String>| NewWorkItem {
        project: project.into(),
        agent_type: agent.into(),
        kind: kind.into(),
        target: Some(target.into()),
        priority: kodehub_store::queue::PRIORITY_NORMAL,
        task: json!({"kickoff": true}),
        depends_on: deps,
        requested_by: Some(by.into()),
        ..Default::default()
    };
    if raw_transcript {
        let w = store
            .enqueue(&mk(
                "architect",
                "cleanup_philosophy",
                &kodehub_store::c4::project_node_of(project),
                vec![],
            ))
            .await?;
        prev = vec![w["_key"].as_str().unwrap_or_default().to_string()];
        out.push(w);
    }
    let ev = store
        .enqueue(&mk(
            "architect",
            "evaluate_requirements",
            &kodehub_store::c4::project_node_of(project),
            prev,
        ))
        .await?;
    let ev_key = ev["_key"].as_str().unwrap_or_default().to_string();
    out.push(ev);
    for c in contexts {
        out.push(
            store
                .enqueue(&mk("planning", "plan_context", c, vec![ev_key.clone()]))
                .await?,
        );
    }
    Ok(out)
}
