//! `kodehub-worker serve`: the long-running worker (build spec A1/A2: O-4, O-6, C-23).
//!
//! It takes build and test work from the hub **through the API only**, runs each step in an
//! ephemeral container (a Kubernetes Job, or the same entrypoint as a subprocess on a
//! laptop), and hands artifacts (by closure hash) and results back through the API. It holds
//! no database credential and no object-store credential: all it is given is the hub's
//! address and its own worker token.
//!
//! The containers it starts read their input from, and write their output to, the worker's
//! own **scratch space**: a directory on the worker, served to the containers of a cluster
//! over HTTP behind a token made for this process. Nothing in the scratch space outlives the
//! work item. No container is given a model credential, and no LLM is called (O-3, rule 7).

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use kodehub_runner::jobs::{JobRuntime, JobSpec};
use kodehub_storage::{LocalBackend, Mode, Storage, StorageClient, BUCKET};
use serde_json::{json, Value};

/// Environment the worker refuses to start with: it must hold no database or object-store
/// credential (O-4). The check is on names, never on values.
pub const FORBIDDEN_ENV: &[&str] = &[
    "KODEHUB_ARANGO_URL",
    "KODEHUB_ARANGO_PASSWORD",
    "KODEHUB_ARANGO_USER",
    "KODEHUB_STORAGE_TOKEN",
    "KODEHUB_STORAGE_UPSTREAM_SECRET_KEY",
    "KODEHUB_STORAGE_UPSTREAM_TOKEN",
];

#[derive(Clone)]
pub struct Service {
    /// The hub's address (its gateway).
    pub hub: String,
    token: String,
    /// The operating system this worker builds and tests on.
    pub platform: String,
    pub jobs: JobRuntime,
    /// The scratch space, as this process reaches it.
    pub scratch: StorageClient,
    /// Per-job environment that tells a container where the scratch space is.
    job_env: Vec<(String, String)>,
    job_secret_env: Vec<(String, String)>,
    http: reqwest::Client,
}

fn var(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

fn random_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

impl Service {
    /// Build the worker from its environment:
    /// `KODEHUB_HUB_URL` (the gateway), `KODEHUB_WORKER_TOKEN` (its credential),
    /// `KODEHUB_WORKER_PLATFORM` (default: this machine's), `KODEHUB_WORKER_SCRATCH` (a
    /// directory), and in a cluster `KODEHUB_WORKER_SCRATCH_BIND` / `_URL` (where its
    /// containers reach the scratch space).
    pub async fn from_env() -> Result<Service> {
        for k in FORBIDDEN_ENV {
            if var(k).is_some() {
                bail!(
                    "{k} is set: a worker holds no database or object-store credential; it \
                     talks to the hub through the API only"
                );
            }
        }
        let hub = var("KODEHUB_HUB_URL")
            .context("KODEHUB_HUB_URL is required: the hub's address (its gateway)")?;
        let token = var("KODEHUB_WORKER_TOKEN")
            .context("KODEHUB_WORKER_TOKEN is required: this worker's credential")?;
        let dir: PathBuf = var("KODEHUB_WORKER_SCRATCH")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!("kodehub-worker-{}", std::process::id()))
            });
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("cannot create the scratch directory {}", dir.display()))?;
        let scratch = StorageClient::new(&format!("file://{}", dir.display()), None);
        let mut jobs = JobRuntime::from_env();
        let (mut job_env, mut job_secret_env) = (Vec::new(), Vec::new());
        match &mut jobs {
            JobRuntime::Local { env, .. } => {
                // a subprocess reaches the scratch directory directly
                env.push((
                    "KODEHUB_STORAGE_URL".into(),
                    format!("file://{}", dir.display()),
                ));
            }
            JobRuntime::Kubernetes(_) => {
                // Jobs reach it over HTTP, behind a token that exists only in this process
                // and in each Job's own short-lived Secret
                let bind =
                    var("KODEHUB_WORKER_SCRATCH_BIND").unwrap_or_else(|| "0.0.0.0:9100".into());
                let url = var("KODEHUB_WORKER_SCRATCH_URL")
                    .unwrap_or_else(|| "http://core-worker:9100".into());
                let secret = random_token();
                let storage = Storage::new(
                    Mode::Local,
                    Some(LocalBackend { root: dir.clone() }),
                    None,
                    Some(secret.clone()),
                )?;
                let listener = tokio::net::TcpListener::bind(&bind)
                    .await
                    .with_context(|| format!("cannot listen on {bind}"))?;
                tokio::spawn(async move {
                    if let Err(e) =
                        axum::serve(listener, kodehub_storage::server::router(storage)).await
                    {
                        tracing::error!("scratch space: {e}");
                    }
                });
                job_env.push(("KODEHUB_STORAGE_URL".into(), url));
                job_secret_env.push(("KODEHUB_STORAGE_TOKEN".into(), secret));
            }
        }
        Ok(Service {
            hub: hub.trim_end_matches('/').to_string(),
            token,
            platform: var("KODEHUB_WORKER_PLATFORM")
                .unwrap_or_else(|| std::env::consts::OS.to_string()),
            jobs,
            scratch,
            job_env,
            job_secret_env,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(600))
                .build()?,
        })
    }

    async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let resp = self
            .http
            .post(format!("{}{path}", self.hub))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .with_context(|| format!("cannot reach the hub at {}", self.hub))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("{path}: {status} {text}");
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    fn artifact_url(&self, bundle: &str, work_item: &str, language: &str) -> String {
        format!(
            "{}/api/worker/artifacts/{bundle}?work_item={work_item}&language={language}",
            self.hub
        )
    }

    /// Run one container job against the scratch space and read what it wrote.
    async fn job(
        &self,
        kind: &str,
        ctype: Option<&str>,
        name: &str,
        prefix: &str,
        input: &Value,
    ) -> Result<Value> {
        let id = &uuid::Uuid::new_v4().simple().to_string()[..8];
        let in_key = format!("{prefix}/jobs/{kind}-{id}/input.json");
        let out_key = format!("{prefix}/jobs/{kind}-{id}/output.json");
        self.scratch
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
                // the scratch space and nothing else: no model credential ever (rule 7)
                env: self.job_env.clone(),
                secret_env: self.job_secret_env.clone(),
                name: name.into(),
                resources: None,
            })
            .await?;
        Ok(match self.scratch.get(BUCKET, &out_key).await? {
            Some(b) => serde_json::from_slice(&b)?,
            None => json!({"ok": false,
                           "error": format!("{kind} job wrote no output: {}", outcome.logs)}),
        })
    }

    /// Build (or fetch) and test every bundle of one claimed test run.
    async fn work(&self, w: &Value) -> Result<Value> {
        let item = w["work_item"].as_str().context("work_item")?;
        let project = w["project"].as_str().unwrap_or_default();
        let prefix = format!("work/{item}");
        let mut done = Vec::new();
        for b in w["bundles"].as_array().cloned().unwrap_or_default() {
            let bundle = b["bundle"].as_str().context("bundle")?;
            let lang = b["language"].as_str().context("language")?;
            let ids: Vec<Value> = b["tests"]
                .as_array()
                .map(|a| a.iter().map(|t| t["id"].clone()).collect())
                .unwrap_or_default();
            let tar_key = format!("{prefix}/{bundle}-{lang}.tar");
            let name = format!("{item}-{lang}");
            let mut report = json!({"bundle": bundle, "language": lang});
            if b["exists"] == true {
                // built once, tested many times: fetch the artifact by its closure hash
                let resp = self
                    .http
                    .get(self.artifact_url(bundle, item, lang))
                    .bearer_auth(&self.token)
                    .send()
                    .await?;
                if !resp.status().is_success() {
                    bail!("artifact {bundle}: {}", resp.status());
                }
                self.scratch
                    .put(BUCKET, &tar_key, resp.bytes().await?)
                    .await?;
            } else {
                let out = self
                    .job(
                        "build",
                        None,
                        &name,
                        &prefix,
                        &json!({"project": project, "language": lang, "tests": ids,
                                "graph": w["graph"], "artifact_key": tar_key}),
                    )
                    .await?;
                if out["ok"] == true {
                    let tar = self
                        .scratch
                        .get(BUCKET, &tar_key)
                        .await?
                        .context("the build wrote no artifact")?;
                    let resp = self
                        .http
                        .put(self.artifact_url(bundle, item, lang))
                        .bearer_auth(&self.token)
                        .body(tar)
                        .send()
                        .await?;
                    if !resp.status().is_success() {
                        bail!(
                            "artifact {bundle} was not accepted: {} {}",
                            resp.status(),
                            resp.text().await.unwrap_or_default()
                        );
                    }
                    report["built"] = out["manifest"].clone();
                } else {
                    report["build_log"] = json!(out["log"]
                        .as_str()
                        .or(out["error"].as_str())
                        .unwrap_or("build failed"));
                    done.push(report);
                    continue;
                }
            }
            let out = self
                .job(
                    "test",
                    Some(lang),
                    &name,
                    &prefix,
                    &json!({"artifact_key": tar_key, "tests": ids}),
                )
                .await?;
            if out["ok"] != true {
                bail!("test job failed: {}", out["error"]);
            }
            report["results"] = out["results"].clone();
            done.push(report);
        }
        Ok(json!({"work_item": item, "runtime": self.jobs.name(), "bundles": done}))
    }

    /// Remove what one work item left in the scratch space.
    async fn clean(&self, item: &str) {
        if let Ok(list) = self.scratch.list(BUCKET, &format!("work/{item}/")).await {
            for o in list {
                let _ = self.scratch.delete(BUCKET, &o.key).await;
            }
        }
    }

    /// Take one test run and see it through. `Ok(false)` when there was nothing to do.
    pub async fn tick(&self) -> Result<bool> {
        let claimed = self
            .post("/api/worker/claim", &json!({"platform": self.platform}))
            .await?;
        let w = &claimed["work"];
        let Some(item) = w["work_item"].as_str() else {
            return Ok(false);
        };
        tracing::info!("worker: test run {item} of {}", w["project"]);
        // keep the claim while the containers run
        let beat = {
            let (me, item) = (self.clone(), item.to_string());
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(120)).await;
                    let _ = me
                        .post("/api/worker/heartbeat", &json!({"work_item": item}))
                        .await;
                }
            })
        };
        let res = self.work(w).await;
        beat.abort();
        self.clean(item).await;
        match res {
            Ok(report) => {
                let summary = self.post("/api/worker/complete", &report).await?;
                tracing::info!(
                    "worker: {item} done: {} passed, {} failed",
                    summary["passed"],
                    summary["failed"]
                );
            }
            Err(e) => {
                tracing::warn!("worker: {item} failed: {e:#}");
                self.post(
                    "/api/worker/fail",
                    &json!({"work_item": item, "error": format!("{e:#}")}),
                )
                .await?;
            }
        }
        Ok(true)
    }

    /// Serve until the process is stopped. `once`: stop when the queue is empty.
    pub async fn run(&self, once: bool) -> Result<()> {
        tracing::info!(
            "kodehub-worker serving {} as a {} worker ({} jobs)",
            self.hub,
            self.platform,
            self.jobs.name()
        );
        loop {
            match self.tick().await {
                Ok(true) => continue,
                Ok(false) if once => return Ok(()),
                Ok(false) => tokio::time::sleep(Duration::from_secs(2)).await,
                Err(e) => {
                    if once {
                        return Err(e);
                    }
                    tracing::warn!("worker: {e:#}");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_names_every_database_and_storage_credential_as_forbidden() {
        for k in [
            "KODEHUB_ARANGO_PASSWORD",
            "KODEHUB_ARANGO_URL",
            "KODEHUB_STORAGE_TOKEN",
        ] {
            assert!(FORBIDDEN_ENV.contains(&k), "{k}");
        }
        // its own credential and the hub's address are what it is given
        assert!(!FORBIDDEN_ENV.contains(&"KODEHUB_WORKER_TOKEN"));
        assert!(!FORBIDDEN_ENV.contains(&"KODEHUB_HUB_URL"));
    }
}
