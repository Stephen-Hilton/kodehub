//! Container jobs (spec §3.1, §5.3–5.4): build, test, git-import and git-export containers.
//!
//! The orchestrator never runs that work in its own process: it writes the job input to the
//! storage service, starts `kodehub-worker <kind> --input <key> --output <key>` in a container,
//! waits, and reads the output back. Containers never write the graph.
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
    /// `build` | `test` | `git-import` | `git-export`
    pub kind: String,
    /// Test container type (`rust`, `python`, `browser`) for test jobs.
    #[serde(default)]
    pub container_type: Option<String>,
    pub input_key: String,
    pub output_key: String,
    pub timeout: Duration,
    /// Extra environment for this job.
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Secret environment (a model or Git credential): in Kubernetes a Secret that exists only
    /// while the job runs; never logged, never written to the graph (spec §12.1).
    #[serde(default, skip_serializing)]
    pub secret_env: Vec<(String, String)>,
    /// Name hint (work item key).
    pub name: String,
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

/// The `kodehub-worker` binary next to the current executable (or on PATH).
pub fn local_worker_bin() -> PathBuf {
    if let Ok(p) = std::env::var("KODEHUB_WORKER_BIN") {
        return p.into();
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for _ in 0..2 {
            let c = dir.join("kodehub-worker");
            if c.exists() {
                return c;
            }
            dir = dir.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        }
    }
    "kodehub-worker".into()
}

async fn run_local(
    worker: &PathBuf,
    env: &[(String, String)],
    spec: &JobSpec,
) -> Result<JobOutcome> {
    let start = Instant::now();
    let mut c = tokio::process::Command::new(worker);
    c.arg(&spec.kind)
        .arg("--input")
        .arg(&spec.input_key)
        .arg("--output")
        .arg(&spec.output_key)
        .kill_on_drop(true);
    for (k, v) in env
        .iter()
        .chain(spec.env.iter())
        .chain(spec.secret_env.iter())
    {
        c.env(k, v);
    }
    let out = tokio::time::timeout(spec.timeout, c.output())
        .await
        .map_err(|_| RunnerError::Build(format!("{} job timed out", spec.kind)))?
        .map_err(|e| RunnerError::Invalid(format!("cannot start {}: {e}", worker.display())))?;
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
    /// Image of the build and Git roles (the worker base plus the toolchains).
    pub build_image: String,
    /// Test image per container type (`<prefix><type>:dev`, each built on the worker base).
    pub test_image_prefix: String,
    /// The small base image of the agents Kodehub runs (spec §4.1, build spec A7).
    pub agent_image: String,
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
            build_image: std::env::var("KODEHUB_BUILD_IMAGE")
                .unwrap_or_else(|_| "kodehub/core-worker-build:dev".into()),
            test_image_prefix: std::env::var("KODEHUB_TEST_IMAGE_PREFIX")
                .unwrap_or_else(|_| "kodehub/core-worker-".into()),
            agent_image: std::env::var("KODEHUB_AGENT_IMAGE")
                .unwrap_or_else(|_| "kodehub/hosted-agent:dev".into()),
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
            ("test", Some(t)) => format!("{}{t}:dev", self.test_image_prefix),
            ("agent", _) => self.agent_image.clone(),
            ("transcribe", _) => std::env::var("KODEHUB_TRANSCRIBE_IMAGE")
                .unwrap_or_else(|_| "kodehub/core-worker-transcribe:dev".into()),
            _ => self.build_image.clone(),
        }
    }

    async fn call(&self, m: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value> {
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
        let mut env = Vec::new();
        if !given("KODEHUB_STORAGE_URL") {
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
        let labels = json!({"app": workload, "kodehub/layer": layer, "kodehub/role": spec.kind});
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
                            "imagePullPolicy": "Never",
                            "command": ["kodehub-worker", spec.kind, "--input", spec.input_key, "--output", spec.output_key],
                            "env": env,
                            "workingDir": "/work",
                            "volumeMounts": [{"name": "work", "mountPath": "/work"}],
                            "resources": {"requests": {"cpu": "100m", "memory": "128Mi"}},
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
            build_image: "kodehub/core-worker-build:dev".into(),
            test_image_prefix: "kodehub/core-worker-".into(),
            agent_image: "kodehub/hosted-agent:dev".into(),
        }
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
        }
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
                "git-import",
                None,
                "core",
                "core-worker-git-import-",
                "kodehub/core-worker-build:dev",
            ),
            (
                "git-export",
                None,
                "core",
                "core-worker-git-export-",
                "kodehub/core-worker-build:dev",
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
            assert_eq!(c["command"][0], "kodehub-worker");
            assert_eq!(c["command"][1], kind);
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
}
