//! Container jobs (spec §3.1, §5.3–5.4): build and test containers. The hub itself never
//! touches Git: the CLI runs the sync (build spec C-19), and a `repository` job, a container of
//! its own, reads a repository once for a new project (D-191).
//!
//! The orchestrator never runs that work in its own process: it writes the job input to the
//! storage service, starts `kodehub-worker <kind> --input <key> --output <key>` in a container,
//! waits, and reads the output back. Containers never write the graph.
//!
//! An `agent` job is different (build spec F-2): it is `hosted-agent --role <role> --task
//! <id>`, a client of the hub's API. It is given the hub's address and its task's token and
//! nothing else: no storage address, no storage token, and (as a local subprocess) none of
//! this process's environment beyond what a program needs to run.
//!
//! Runtimes:
//! - `kubernetes`: a `batch/v1` Job created through the Kubernetes API with the pod's service
//!   account (no kubectl in the image), image per job kind;
//! - `local`: the same entrypoint as a subprocess (laptop dev loop and `cargo test`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{Result, RunnerError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSpec {
    /// `build` | `test` | `agent` | `transcribe` | `deploy` | `repository`
    pub kind: String,
    /// Test container type (`rust`, `python`, `browser`) for test jobs. For an `agent` job:
    /// the role the agent runs as.
    #[serde(default)]
    pub container_type: Option<String>,
    /// Where the job reads its input in storage. For an `agent` job: the id of its task.
    pub input_key: String,
    /// Where the job writes its output in storage (unused by an `agent` job, which answers
    /// through the API).
    pub output_key: String,
    pub timeout: Duration,
    /// Extra environment for this job.
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Secret environment (a model credential): in Kubernetes a Secret that exists only
    /// while the job runs; never logged, never written to the graph (spec §12.1).
    #[serde(default, skip_serializing)]
    pub secret_env: Vec<(String, String)>,
    /// Name hint (work item key).
    pub name: String,
    /// The compute the job is given, as a Kubernetes `resources` document (requests and
    /// limits). `None` is the small default. For an `agent` job it is the compute level the
    /// customer chose for the role (build spec F-3).
    #[serde(default)]
    pub resources: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobOutcome {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub logs: String,
    pub duration_ms: u64,
    pub runtime: String,
    pub job: String,
}

#[derive(Debug, Clone)]
pub enum JobRuntime {
    Local {
        worker: PathBuf,
        /// Environment for the subprocess (storage location, Runner home overrides).
        env: Vec<(String, String)>,
    },
    Kubernetes(Kubernetes),
}

impl JobRuntime {
    /// `KODEHUB_RUNTIME=kubernetes` inside the cluster, else local.
    pub fn from_env() -> Self {
        if std::env::var("KODEHUB_RUNTIME").as_deref() == Ok("kubernetes") {
            // a wrong image setting stops the start: falling back to local jobs would hide it
            if let Err(e) = Images::from_env() {
                panic!("{e}");
            }
            if let Ok(k) = Kubernetes::in_cluster() {
                return JobRuntime::Kubernetes(k);
            }
            tracing::warn!("KODEHUB_RUNTIME=kubernetes but no in-cluster config; using local jobs");
        }
        JobRuntime::Local {
            worker: local_worker_bin(),
            env: vec![],
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            JobRuntime::Local { .. } => "local",
            JobRuntime::Kubernetes(_) => "kubernetes",
        }
    }

    pub async fn run(&self, spec: &JobSpec) -> Result<JobOutcome> {
        match self {
            JobRuntime::Local { worker, env } => run_local(worker, env, spec).await,
            JobRuntime::Kubernetes(k) => k.run(spec).await,
        }
    }
}

fn sibling_bin(name: &str, env: &str) -> PathBuf {
    if let Ok(p) = std::env::var(env) {
        return p.into();
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for _ in 0..2 {
            let c = dir.join(name);
            if c.exists() {
                return c;
            }
            dir = dir.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        }
    }
    name.into()
}

/// The `kodehub-worker` binary next to the current executable (or on PATH).
pub fn local_worker_bin() -> PathBuf {
    sibling_bin("kodehub-worker", "KODEHUB_WORKER_BIN")
}

/// The `hosted-agent` binary next to the current executable (or on PATH).
pub fn local_agent_bin() -> PathBuf {
    sibling_bin("hosted-agent", "KODEHUB_AGENT_BIN")
}

/// What a local agent process inherits from this one: what any program needs to run, and
/// what the `claude` CLI needs to find the developer's own login. Nothing of the hub's:
/// no database, storage or gateway variable reaches an agent (build spec F-2).
pub const AGENT_INHERITS: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "TERM",
    // the file the agent's own wrapper reads a developer token from, by name (D-021)
    "KODEHUB_ENV_FILE",
    "KODEHUB_CLAUDE_BIN",
    "KODEHUB_BIN",
    "RUST_LOG",
];

/// The command line of an agent job: the role and the task, the same in every runtime.
pub fn agent_command(spec: &JobSpec) -> Vec<String> {
    vec![
        "hosted-agent".into(),
        "--role".into(),
        spec.container_type.clone().unwrap_or_default(),
        "--task".into(),
        spec.input_key.clone(),
    ]
}

/// The environment of a local agent process, in full.
pub fn local_agent_env(spec: &JobSpec) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = AGENT_INHERITS
        .iter()
        .filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?)))
        .collect();
    env.extend(spec.env.iter().cloned());
    env.extend(spec.secret_env.iter().cloned());
    env
}

async fn run_local(
    worker: &std::path::Path,
    env: &[(String, String)],
    spec: &JobSpec,
) -> Result<JobOutcome> {
    let start = Instant::now();
    let agent = spec.kind == "agent";
    let program = if agent {
        local_agent_bin()
    } else {
        worker.to_path_buf()
    };
    let mut c = tokio::process::Command::new(&program);
    c.kill_on_drop(true);
    if agent {
        // a client of the API: its own short environment, never this process's
        c.args(&agent_command(spec)[1..]).env_clear();
        for (k, v) in local_agent_env(spec) {
            c.env(k, v);
        }
    } else {
        c.arg(&spec.kind)
            .arg("--input")
            .arg(&spec.input_key)
            .arg("--output")
            .arg(&spec.output_key);
        for (k, v) in env
            .iter()
            .chain(spec.env.iter())
            .chain(spec.secret_env.iter())
        {
            c.env(k, v);
        }
    }
    let out = tokio::time::timeout(spec.timeout, c.output())
        .await
        .map_err(|_| RunnerError::Build(format!("{} job timed out", spec.kind)))?
        .map_err(|e| RunnerError::Invalid(format!("cannot start {}: {e}", program.display())))?;
    let logs = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(JobOutcome {
        ok: out.status.success(),
        exit_code: out.status.code(),
        logs: tail(&logs, 200),
        duration_ms: start.elapsed().as_millis() as u64,
        runtime: "local".into(),
        job: format!("local-{}", spec.name),
    })
}

fn tail(s: &str, n: usize) -> String {
    let l: Vec<&str> = s.lines().collect();
    l[l.len().saturating_sub(n)..].join("\n")
}

/// Kubernetes API access with the pod's service account.
#[derive(Debug, Clone)]
pub struct Kubernetes {
    pub api: String,
    pub namespace: String,
    token: String,
    http: reqwest::Client,
    /// The images of the jobs, and when a node fetches them.
    pub images: Images,
}

/// Which image each kind of job runs and when a node fetches it (D-169). Three settings cover
/// every image: `KODEHUB_IMAGE_PREFIX` (everything before the image's own name: `kodehub/`, or
/// a registry and path such as `ghcr.io/example/kodehub/`), `KODEHUB_IMAGE_TAG` (`dev`) and
/// `KODEHUB_IMAGE_PULL_POLICY` (`Never`: the images are already on the node, as in Kind).
/// One image can still be named in full: `KODEHUB_BUILD_IMAGE`, `KODEHUB_AGENT_IMAGE`,
/// `KODEHUB_TRANSCRIBE_IMAGE`, and `KODEHUB_TEST_IMAGE_PREFIX` for the test images.
#[derive(Debug, Clone, PartialEq)]
pub struct Images {
    /// Image of the build role (the worker base plus the toolchains).
    pub build: String,
    /// Test image per container type (`<test_prefix><type>:<tag>`, each built on the worker
    /// base).
    pub test_prefix: String,
    /// The small base image of the agents Kodehub runs (spec §4.1, build spec A7).
    pub agent: String,
    pub transcribe: String,
    pub tag: String,
    /// `Never`, `IfNotPresent` or `Always`.
    pub pull_policy: String,
}

pub const DEFAULT_IMAGE_PREFIX: &str = "kodehub/";
pub const DEFAULT_IMAGE_TAG: &str = "dev";
pub const DEFAULT_IMAGE_PULL_POLICY: &str = "Never";

impl Images {
    pub fn from_env() -> Result<Self> {
        Self::from_settings(|k| std::env::var(k).ok())
    }

    /// The images from settings read with `get`. A setting that is empty counts as not set.
    pub fn from_settings(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let get = |k: &str| {
            get(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let prefix = get("KODEHUB_IMAGE_PREFIX").unwrap_or_else(|| DEFAULT_IMAGE_PREFIX.into());
        let tag = get("KODEHUB_IMAGE_TAG").unwrap_or_else(|| DEFAULT_IMAGE_TAG.into());
        let pull_policy =
            get("KODEHUB_IMAGE_PULL_POLICY").unwrap_or_else(|| DEFAULT_IMAGE_PULL_POLICY.into());
        if !["Never", "IfNotPresent", "Always"].contains(&pull_policy.as_str()) {
            return Err(RunnerError::Invalid(format!(
                "KODEHUB_IMAGE_PULL_POLICY is `{pull_policy}`; it is Never, IfNotPresent or Always"
            )));
        }
        let named = |setting: &str, name: &str| {
            get(setting).unwrap_or_else(|| format!("{prefix}{name}:{tag}"))
        };
        Ok(Images {
            build: named("KODEHUB_BUILD_IMAGE", "core-worker-build"),
            agent: named("KODEHUB_AGENT_IMAGE", "hosted-agent"),
            transcribe: named("KODEHUB_TRANSCRIBE_IMAGE", "core-worker-transcribe"),
            test_prefix: get("KODEHUB_TEST_IMAGE_PREFIX")
                .unwrap_or_else(|| format!("{prefix}core-worker-")),
            tag,
            pull_policy,
        })
    }
}

const SA: &str = "/var/run/secrets/kubernetes.io/serviceaccount";

impl Kubernetes {
    pub fn in_cluster() -> Result<Self> {
        let host = std::env::var("KUBERNETES_SERVICE_HOST")
            .map_err(|_| RunnerError::Invalid("not in a cluster".into()))?;
        let port = std::env::var("KUBERNETES_SERVICE_PORT").unwrap_or_else(|_| "443".into());
        let token = std::fs::read_to_string(format!("{SA}/token"))?;
        let ca = std::fs::read(format!("{SA}/ca.crt"))?;
        let namespace = std::env::var("KODEHUB_NAMESPACE")
            .or_else(|_| std::fs::read_to_string(format!("{SA}/namespace")))
            .unwrap_or_else(|_| "kodehub".into());
        let cert = reqwest::Certificate::from_pem(&ca)
            .map_err(|e| RunnerError::Invalid(format!("cluster CA: {e}")))?;
        let http = reqwest::Client::builder()
            .add_root_certificate(cert)
            .build()
            .map_err(|e| RunnerError::Invalid(e.to_string()))?;
        Ok(Kubernetes {
            api: format!("https://{host}:{port}"),
            namespace: namespace.trim().to_string(),
            token: token.trim().to_string(),
            http,
            images: Images::from_env()?,
        })
    }

    /// The layer a job belongs to and the prefix of its name (build spec P-1): Kodehub's own
    /// agents are `hosted-agent`, every other ephemeral container is a `core-worker` with a
    /// role.
    pub fn workload_of(kind: &str) -> (&'static str, &'static str) {
        match kind {
            "agent" => ("hosted", "hosted-agent"),
            _ => ("core", "core-worker"),
        }
    }

    /// The pods of the namespace that belong to Kodehub (they carry `kodehub/layer`), as the
    /// cluster reports them: for the orchestration agent's health check (build spec O-2).
    pub async fn list_pods(&self) -> Result<Vec<Value>> {
        let v = self
            .call(
                reqwest::Method::GET,
                &format!(
                    "/api/v1/namespaces/{}/pods?labelSelector=kodehub%2Flayer",
                    self.namespace
                ),
                None,
            )
            .await?;
        Ok(v["items"].as_array().cloned().unwrap_or_default())
    }

    /// Delete one pod; its Deployment or StatefulSet starts a fresh one (a restart).
    pub async fn delete_pod(&self, name: &str) -> Result<()> {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        {
            return Err(RunnerError::Invalid(format!("`{name}` is not a pod name")));
        }
        self.call(
            reqwest::Method::DELETE,
            &format!("/api/v1/namespaces/{}/pods/{name}", self.namespace),
            None,
        )
        .await?;
        Ok(())
    }

    /// The name of a job: `core-worker-<role>-<hint>-<id>` or `hosted-agent-<hint>-<id>`.
    pub fn job_name(spec: &JobSpec, id: &str) -> String {
        let hint: String = spec
            .name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let mut parts = vec![Self::workload_of(&spec.kind).1.to_string()];
        if spec.kind != "agent" {
            parts.push(spec.kind.clone());
        }
        parts.extend(
            hint[..hint.len().min(20)]
                .split('-')
                .filter(|p| !p.is_empty())
                .map(str::to_string),
        );
        parts.push(id.to_string());
        parts.join("-")
    }

    fn image_for(&self, spec: &JobSpec) -> String {
        match (spec.kind.as_str(), spec.container_type.as_deref()) {
            ("test", Some(t)) => format!("{}{t}:{}", self.images.test_prefix, self.images.tag),
            ("agent", _) => self.images.agent.clone(),
            ("transcribe", _) => self.images.transcribe.clone(),
            _ => self.images.build.clone(),
        }
    }

    /// The service account's bearer token (for a WebSocket to the API, such as a pod's exec).
    pub fn bearer(&self) -> &str {
        &self.token
    }

    /// A call to the Kubernetes API: JSON in and out.
    pub async fn call(
        &self,
        m: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value> {
        let mut r = self
            .http
            .request(m, format!("{}{path}", self.api))
            .bearer_auth(&self.token);
        if let Some(b) = body {
            r = r.json(b);
        }
        let resp = r
            .send()
            .await
            .map_err(|e| RunnerError::Invalid(format!("kubernetes API: {e}")))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(RunnerError::Invalid(format!(
                "kubernetes API {path}: {status} {text}"
            )));
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    pub fn job_manifest(&self, name: &str, spec: &JobSpec) -> Value {
        self.job_manifest_with_secret(name, spec, None)
    }

    fn job_manifest_with_secret(&self, name: &str, spec: &JobSpec, secret: Option<&str>) -> Value {
        // where the job reads its input and writes its output: the hub's storage service,
        // unless the job says otherwise (a worker's jobs use the worker's own scratch space
        // and are never given the hub's storage credential, build spec O-4)
        let given = |k: &str| {
            spec.env
                .iter()
                .chain(spec.secret_env.iter())
                .any(|(name, _)| name == k)
        };
        let agent = spec.kind == "agent";
        let mut env = Vec::new();
        // an agent is a client of the API: it is never given the hub's storage (F-2)
        if !agent && !given("KODEHUB_STORAGE_URL") {
            env.push(json!({"name": "KODEHUB_STORAGE_URL", "value": std::env::var("KODEHUB_STORAGE_URL").unwrap_or_else(|_| "http://core-storage:9000".into())}));
            if !given("KODEHUB_STORAGE_TOKEN") {
                env.push(json!({"name": "KODEHUB_STORAGE_TOKEN", "valueFrom": {"secretKeyRef": {"name": "kodehub-secrets", "key": "storage-token"}}}));
            }
        }
        env.extend([
            json!({"name": "KODEHUB_HOME", "value": "/work/kode"}),
            // the non-root job user needs a writable cargo registry cache
            json!({"name": "CARGO_HOME", "value": "/work/cargo-home"}),
        ]);
        for (k, v) in &spec.env {
            env.push(json!({"name": k, "value": v}));
        }
        if let Some(sec) = secret {
            for (k, _) in &spec.secret_env {
                env.push(
                    json!({"name": k, "valueFrom": {"secretKeyRef": {"name": sec, "key": k}}}),
                );
            }
        }
        let (layer, workload) = Self::workload_of(&spec.kind);
        let mut labels =
            json!({"app": workload, "kodehub/layer": layer, "kodehub/role": spec.kind});
        let command = if agent {
            // which of Kodehub's agents this one is (a label value has no colon)
            labels["agent-role"] = json!(spec
                .container_type
                .clone()
                .unwrap_or_default()
                .replace(':', "."));
            agent_command(spec)
        } else {
            vec![
                "kodehub-worker".to_string(),
                spec.kind.clone(),
                "--input".into(),
                spec.input_key.clone(),
                "--output".into(),
                spec.output_key.clone(),
            ]
        };
        json!({
            "apiVersion": "batch/v1", "kind": "Job",
            "metadata": {"name": name, "labels": labels},
            "spec": {
                "backoffLimit": 0,
                "ttlSecondsAfterFinished": 600,
                "activeDeadlineSeconds": spec.timeout.as_secs().max(60),
                "template": {
                    "metadata": {"labels": labels},
                    "spec": {
                        "restartPolicy": "Never",
                        "automountServiceAccountToken": false,
                        "containers": [{
                            "name": spec.kind,
                            "image": self.image_for(spec),
                            "imagePullPolicy": self.images.pull_policy,
                            "command": command,
                            "env": env,
                            "workingDir": "/work",
                            "volumeMounts": [{"name": "work", "mountPath": "/work"}],
                            "resources": spec.resources.clone().unwrap_or_else(
                                || json!({"requests": {"cpu": "100m", "memory": "128Mi"}})),
                        }],
                        "volumes": [{"name": "work", "emptyDir": {}}],
                    }
                }
            }
        })
    }

    pub async fn run(&self, spec: &JobSpec) -> Result<JobOutcome> {
        let start = Instant::now();
        let name = Self::job_name(spec, &uuid_hex()[..6]);
        let ns = &self.namespace;
        // credentials live in a Secret only while the job runs
        let secret = if spec.secret_env.is_empty() {
            None
        } else {
            let sname = format!("{name}-cred");
            let data: serde_json::Map<String, Value> = spec
                .secret_env
                .iter()
                .map(|(k, v)| (k.clone(), json!(v)))
                .collect();
            self.call(
                reqwest::Method::POST,
                &format!("/api/v1/namespaces/{ns}/secrets"),
                Some(
                    &json!({"apiVersion": "v1", "kind": "Secret", "metadata": {"name": sname},
                             "type": "Opaque", "stringData": data}),
                ),
            )
            .await?;
            Some(sname)
        };
        let created = self
            .call(
                reqwest::Method::POST,
                &format!("/apis/batch/v1/namespaces/{ns}/jobs"),
                Some(&self.job_manifest_with_secret(&name, spec, secret.as_deref())),
            )
            .await;
        if let Err(e) = created {
            if let Some(sn) = &secret {
                let _ = self
                    .call(
                        reqwest::Method::DELETE,
                        &format!("/api/v1/namespaces/{ns}/secrets/{sn}"),
                        None,
                    )
                    .await;
            }
            return Err(e);
        }
        let deadline = Instant::now() + spec.timeout + Duration::from_secs(60);
        let ok = loop {
            let j = self
                .call(
                    reqwest::Method::GET,
                    &format!("/apis/batch/v1/namespaces/{ns}/jobs/{name}"),
                    None,
                )
                .await?;
            if j["status"]["succeeded"].as_u64().unwrap_or(0) > 0 {
                break true;
            }
            if j["status"]["failed"].as_u64().unwrap_or(0) > 0 {
                break false;
            }
            if Instant::now() > deadline {
                break false;
            }
            tokio::time::sleep(Duration::from_millis(1000)).await;
        };
        let pods = self
            .call(
                reqwest::Method::GET,
                &format!("/api/v1/namespaces/{ns}/pods?labelSelector=job-name%3D{name}"),
                None,
            )
            .await?;
        let mut logs = String::new();
        if let Some(p) = pods["items"].as_array().and_then(|a| a.first()) {
            let pod = p["metadata"]["name"].as_str().unwrap_or_default();
            if let Ok(Value::String(l)) = self
                .call(
                    reqwest::Method::GET,
                    &format!("/api/v1/namespaces/{ns}/pods/{pod}/log"),
                    None,
                )
                .await
            {
                logs = l;
            }
        }
        let _ = self
            .call(
                reqwest::Method::DELETE,
                &format!("/apis/batch/v1/namespaces/{ns}/jobs/{name}?propagationPolicy=Background"),
                None,
            )
            .await;
        if let Some(sn) = &secret {
            let _ = self
                .call(
                    reqwest::Method::DELETE,
                    &format!("/api/v1/namespaces/{ns}/secrets/{sn}"),
                    None,
                )
                .await;
        }
        Ok(JobOutcome {
            ok,
            exit_code: if ok { Some(0) } else { None },
            logs: tail(&logs, 200),
            duration_ms: start.elapsed().as_millis() as u64,
            runtime: "kubernetes".into(),
            job: name,
        })
    }
}

fn uuid_hex() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    blake3::hash(format!("{t}{}", std::process::id()).as_bytes())
        .to_hex()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k8s() -> Kubernetes {
        Kubernetes {
            api: "https://example.invalid".into(),
            namespace: "kodehub".into(),
            token: String::new(),
            http: reqwest::Client::new(),
            images: Images::from_settings(|_| None).unwrap(),
        }
    }

    /// D-169: one prefix, one tag and one pull policy move every job image to a registry; a
    /// single image can still be named in full; a pull policy Kubernetes does not know is
    /// refused when the hub starts, not when the first job does.
    #[test]
    fn job_images_follow_the_prefix_tag_and_pull_policy_settings() {
        let set = |pairs: &'static [(&'static str, &'static str)]| {
            Images::from_settings(move |k| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            })
        };
        let image = |k: &Kubernetes, kind: &str, ty: Option<&str>| {
            let m = k.job_manifest("j", &spec(kind, ty, "x"));
            let c = &m["spec"]["template"]["spec"]["containers"][0];
            (
                c["image"].as_str().unwrap().to_string(),
                c["imagePullPolicy"].as_str().unwrap().to_string(),
            )
        };
        // nothing set: the images a Kind node was loaded with, never fetched
        let mut k = k8s();
        assert_eq!(
            image(&k, "test", Some("rust")),
            (
                "kodehub/core-worker-rust:dev".to_string(),
                "Never".to_string()
            )
        );
        // an empty setting is the default, not an empty image name
        assert_eq!(
            set(&[("KODEHUB_IMAGE_PREFIX", ""), ("KODEHUB_IMAGE_TAG", " ")]).unwrap(),
            k.images
        );

        k.images = set(&[
            (
                "KODEHUB_IMAGE_PREFIX",
                "registry.example:5000/team/kodehub/",
            ),
            ("KODEHUB_IMAGE_TAG", "1.4.0"),
            ("KODEHUB_IMAGE_PULL_POLICY", "IfNotPresent"),
            ("KODEHUB_AGENT_IMAGE", "elsewhere/agent:7"),
        ])
        .unwrap();
        for (kind, ty, want) in [
            (
                "build",
                None,
                "registry.example:5000/team/kodehub/core-worker-build:1.4.0",
            ),
            (
                "import",
                None,
                "registry.example:5000/team/kodehub/core-worker-build:1.4.0",
            ),
            (
                "test",
                Some("python"),
                "registry.example:5000/team/kodehub/core-worker-python:1.4.0",
            ),
            (
                "transcribe",
                None,
                "registry.example:5000/team/kodehub/core-worker-transcribe:1.4.0",
            ),
            ("agent", None, "elsewhere/agent:7"),
        ] {
            assert_eq!(
                image(&k, kind, ty),
                (want.to_string(), "IfNotPresent".to_string()),
                "{kind}"
            );
        }
        let err = set(&[("KODEHUB_IMAGE_PULL_POLICY", "always")]).unwrap_err();
        assert!(
            err.to_string().contains("Never, IfNotPresent or Always"),
            "{err}"
        );
    }

    fn spec(kind: &str, ty: Option<&str>, name: &str) -> JobSpec {
        JobSpec {
            kind: kind.into(),
            container_type: ty.map(str::to_string),
            input_key: "in".into(),
            output_key: "out".into(),
            timeout: Duration::from_secs(60),
            env: vec![],
            secret_env: vec![],
            name: name.into(),
            resources: None,
        }
    }

    /// Build spec F-3: an agent job runs with the compute level chosen for its role.
    #[test]
    fn an_agent_job_gets_the_compute_it_was_given() {
        let k = k8s();
        let mut s = spec("agent", Some("coding"), "c");
        let res = |m: &Value| m["spec"]["template"]["spec"]["containers"][0]["resources"].clone();
        assert_eq!(
            res(&k.job_manifest("hosted-agent-a", &s)),
            json!({"requests": {"cpu": "100m", "memory": "128Mi"}}),
            "the small default when nothing was chosen"
        );
        s.resources = Some(json!({"requests": {"cpu": "2", "memory": "4Gi"},
                                  "limits": {"cpu": "2", "memory": "4Gi"}}));
        assert_eq!(
            res(&k.job_manifest("hosted-agent-b", &s)),
            json!({"requests": {"cpu": "2", "memory": "4Gi"},
                   "limits": {"cpu": "2", "memory": "4Gi"}})
        );
    }

    /// Build spec P-1 and A7: every ephemeral workload is named `core-…` or `hosted-…`,
    /// carries the `kodehub/layer` label, and is the worker started with a role.
    #[test]
    fn jobs_are_named_and_labelled_by_layer_and_started_with_a_role() {
        let k = k8s();
        let cases = [
            (
                "build",
                None,
                "core",
                "core-worker-build-",
                "kodehub/core-worker-build:dev",
            ),
            (
                "test",
                Some("rust"),
                "core",
                "core-worker-test-",
                "kodehub/core-worker-rust:dev",
            ),
            (
                "test",
                Some("python"),
                "core",
                "core-worker-test-",
                "kodehub/core-worker-python:dev",
            ),
            (
                "transcribe",
                None,
                "core",
                "core-worker-transcribe-",
                "kodehub/core-worker-transcribe:dev",
            ),
            (
                "agent",
                None,
                "hosted",
                "hosted-agent-",
                "kodehub/hosted-agent:dev",
            ),
        ];
        for (kind, ty, layer, prefix, image) in cases {
            let s = spec(kind, ty, "Work_Item 42 / with a very long name indeed");
            let name = Kubernetes::job_name(&s, "abc123");
            assert!(name.starts_with(prefix), "{name}");
            assert!(name.len() <= 63, "{name}");
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                    && !name.contains("--")
                    && !name.ends_with('-'),
                "{name} is not a DNS label"
            );
            let m = k.job_manifest(&name, &s);
            for labels in [
                &m["metadata"]["labels"],
                &m["spec"]["template"]["metadata"]["labels"],
            ] {
                assert_eq!(labels["kodehub/layer"], layer, "{kind}");
                assert_eq!(labels["kodehub/role"], kind);
            }
            let c = &m["spec"]["template"]["spec"]["containers"][0];
            assert_eq!(c["image"], image, "{kind}");
            let image_name = image.rsplit('/').next().unwrap();
            assert!(image_name.starts_with("core-") || image_name.starts_with("hosted-"));
            // one entrypoint, the role is its argument
            if kind == "agent" {
                assert_eq!(
                    c["command"],
                    json!(["hosted-agent", "--role", "", "--task", "in"])
                );
            } else {
                assert_eq!(c["command"][0], "kodehub-worker");
                assert_eq!(c["command"][1], kind);
            }
        }
        // an empty name hint still gives a valid name
        let name = Kubernetes::job_name(&spec("build", None, ""), "abc123");
        assert_eq!(name, "core-worker-build-abc123");
    }

    /// Build spec O-4: a worker's jobs use the worker's own scratch space. They are never
    /// handed the hub's storage credential, and no job is handed a model credential.
    #[test]
    fn a_job_with_its_own_storage_is_not_given_the_hubs_storage_credential() {
        let k = k8s();
        let env_of = |m: &Value| -> Vec<Value> {
            m["spec"]["template"]["spec"]["containers"][0]["env"]
                .as_array()
                .cloned()
                .unwrap()
        };
        // the hub's own job: the hub's storage service and its token from the hub's Secret
        let own = env_of(&k.job_manifest("j", &spec("build", None, "x")));
        let token = own
            .iter()
            .find(|e| e["name"] == "KODEHUB_STORAGE_TOKEN")
            .unwrap();
        assert_eq!(
            token["valueFrom"]["secretKeyRef"]["name"],
            "kodehub-secrets"
        );
        // a worker's job: the scratch space, with the token in the job's own Secret
        let mut s = spec("test", Some("rust"), "x");
        s.env = vec![(
            "KODEHUB_STORAGE_URL".into(),
            "http://core-worker:9100".into(),
        )];
        s.secret_env = vec![("KODEHUB_STORAGE_TOKEN".into(), "scratch".into())];
        let m = k.job_manifest_with_secret("j", &s, Some("j-cred"));
        let env = env_of(&m);
        let urls: Vec<&Value> = env
            .iter()
            .filter(|e| e["name"] == "KODEHUB_STORAGE_URL")
            .collect();
        assert_eq!(urls.len(), 1);
        assert_eq!(urls[0]["value"], "http://core-worker:9100");
        let tokens: Vec<&Value> = env
            .iter()
            .filter(|e| e["name"] == "KODEHUB_STORAGE_TOKEN")
            .collect();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0]["valueFrom"]["secretKeyRef"]["name"], "j-cred");
        let text = m.to_string();
        assert!(!text.contains("kodehub-secrets"), "{text}");
        assert!(
            !text.contains("scratch\""),
            "the secret's value is not in the manifest"
        );
        for e in own.iter().chain(env.iter()) {
            let name = e["name"].as_str().unwrap();
            assert!(
                [
                    "KODEHUB_STORAGE_URL",
                    "KODEHUB_STORAGE_TOKEN",
                    "KODEHUB_HOME",
                    "CARGO_HOME"
                ]
                .contains(&name),
                "{name}: a build or test job gets its storage and nothing else, never a model credential"
            );
        }
    }

    /// Build spec F-2, F-3: Kodehub's own agent is the one image started with a role. It is
    /// given the hub's address, its task and its task's token; never the hub's storage, its
    /// database or anything else of the hub's.
    #[test]
    fn an_agent_job_is_given_a_role_and_no_private_access() {
        let k = k8s();
        let mut s = spec("agent", Some("review"), "review-at-1");
        s.input_key = "at-1".into();
        s.env = vec![("KODEHUB_HUB_URL".into(), "http://core-gateway:7878".into())];
        s.secret_env = vec![
            ("KODEHUB_AGENT_TOKEN".into(), "khi_secret-value".into()),
            (
                "CLAUDE_CODE_OAUTH_TOKEN".into(),
                "model-secret-value".into(),
            ),
        ];
        let m = k.job_manifest_with_secret("hosted-agent-x", &s, Some("hosted-agent-x-cred"));
        let c = &m["spec"]["template"]["spec"]["containers"][0];
        assert_eq!(c["image"], "kodehub/hosted-agent:dev");
        assert_eq!(
            c["command"],
            json!(["hosted-agent", "--role", "review", "--task", "at-1"])
        );
        assert_eq!(m["metadata"]["labels"]["kodehub/layer"], "hosted");
        assert_eq!(m["metadata"]["labels"]["agent-role"], "review");
        let names: Vec<&str> = c["env"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "KODEHUB_HOME",
                "CARGO_HOME",
                "KODEHUB_HUB_URL",
                "KODEHUB_AGENT_TOKEN",
                "CLAUDE_CODE_OAUTH_TOKEN"
            ]
        );
        let text = m.to_string();
        assert!(!text.contains("KODEHUB_STORAGE"), "{text}");
        assert!(!text.contains("ARANGO"), "{text}");
        assert!(
            !text.contains("kodehub-secrets"),
            "nothing from the hub's own Secret: {text}"
        );
        assert!(
            !text.contains("secret-value"),
            "credentials are by reference"
        );
        assert_eq!(
            m["spec"]["template"]["spec"]["automountServiceAccountToken"],
            false
        );
        // a custom type keeps its name in the command; the label has no colon
        let mut s = spec("agent", Some("custom:policy"), "p");
        s.input_key = "at-1".into();
        let m = k.job_manifest("hosted-agent-y", &s);
        assert_eq!(m["metadata"]["labels"]["agent-role"], "custom.policy");
        assert_eq!(
            m["spec"]["template"]["spec"]["containers"][0]["command"][2],
            "custom:policy"
        );

        // on a laptop the agent is a subprocess with its own short environment
        std::env::set_var("KODEHUB_ARANGO_PASSWORD", "not-for-agents");
        std::env::set_var("KODEHUB_STORAGE_TOKEN", "not-for-agents");
        let mut s = spec("agent", Some("coding"), "c");
        s.env = vec![("KODEHUB_HUB_URL".into(), "http://127.0.0.1:7878".into())];
        s.secret_env = vec![("KODEHUB_AGENT_TOKEN".into(), "khi_x".into())];
        let env = local_agent_env(&s);
        for (k, v) in &env {
            assert!(
                AGENT_INHERITS.contains(&k.as_str())
                    || k == "KODEHUB_HUB_URL"
                    || k == "KODEHUB_AGENT_TOKEN",
                "{k} must not reach an agent"
            );
            assert_ne!(v, "not-for-agents");
        }
        assert!(env.iter().any(|(k, _)| k == "KODEHUB_AGENT_TOKEN"));
        assert!(!AGENT_INHERITS.iter().any(|k| k.contains("ARANGO")
            || k.contains("STORAGE")
            || k.contains("SECRET")
            || k.contains("ANTHROPIC")));
    }
}
