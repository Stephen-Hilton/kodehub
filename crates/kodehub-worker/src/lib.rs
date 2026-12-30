//! The deterministic container jobs (spec §5.3–5.4, §13). Each job reads its input from the
//! storage service, does one thing, writes its output back, and exits. No job calls an LLM or
//! writes the graph; the orchestrator records results.

pub mod serve;

use anyhow::{Context, Result};
use kodehub_core::model::Language;
use kodehub_core::CodeGraph;
use kodehub_runner::Runner;
use kodehub_storage::{StorageClient, BUCKET};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Serialize, Deserialize)]
pub struct BuildInput {
    pub project: String,
    pub language: Language,
    pub tests: Vec<String>,
    pub graph: CodeGraph,
    pub artifact_key: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TestInput {
    pub artifact_key: String,
    #[serde(default)]
    pub tests: Option<Vec<String>>,
}

pub async fn read_json<T: serde::de::DeserializeOwned>(s: &StorageClient, key: &str) -> Result<T> {
    let b = s
        .get(BUCKET, key)
        .await?
        .with_context(|| format!("job input {key} not found"))?;
    Ok(serde_json::from_slice(&b)?)
}

pub async fn write_json(s: &StorageClient, key: &str, v: &Value) -> Result<()> {
    s.put(BUCKET, key, serde_json::to_vec(v)?).await?;
    Ok(())
}

/// Build container: render + compile a test bundle once and publish it by its key.
pub async fn build(s: &StorageClient, runner: &Runner, input: &BuildInput) -> Result<Value> {
    if s.exists(BUCKET, &input.artifact_key).await? {
        return Ok(json!({"ok": true, "cached": true, "artifact_key": input.artifact_key}));
    }
    match runner
        .build_test_bundle(&input.graph, input.language, &input.tests)
        .await?
    {
        Ok((tar, manifest)) => {
            let size = tar.len();
            let etag = s.put(BUCKET, &input.artifact_key, tar).await?;
            Ok(
                json!({"ok": true, "cached": false, "artifact_key": input.artifact_key,
                      "manifest": manifest, "bytes": size, "etag": etag}),
            )
        }
        Err(log) => Ok(json!({"ok": false, "log": log})),
    }
}

/// Test container: fetch the bundle by key and run its shell scripts.
pub async fn test(s: &StorageClient, runner: &Runner, input: &TestInput) -> Result<Value> {
    let tar = s
        .get(BUCKET, &input.artifact_key)
        .await?
        .with_context(|| format!("artifact {} not found", input.artifact_key))?;
    let results = runner.run_test_bundle(&tar, input.tests.as_deref()).await?;
    Ok(json!({"ok": true, "results": results}))
}

/// Clone and read the repository a person wants to make a project of (D-191). Input: `{url,
/// ref}`, and an access token in the environment for a private one. Nothing of it is run.
pub async fn repository(input: Value) -> anyhow::Result<Value> {
    let token = std::env::var("KODEHUB_GIT_TOKEN").ok();
    let mut out = tokio::task::spawn_blocking(move || {
        kodehub_cli::import::read_remote(
            input["url"].as_str().unwrap_or_default(),
            input["ref"].as_str(),
            token.as_deref(),
        )
    })
    .await??;
    out["ok"] = json!(true);
    Ok(out)
}

/// Transcription container: run the local Whisper model over one audio file (spec §14.1).
/// `KODEHUB_TRANSCRIBE_CMD` is the command (the image sets `python3 /app/transcribe.py`); it gets
/// the audio file path as its last argument and prints the text.
pub async fn transcribe(s: &StorageClient, input: &Value) -> Result<Value> {
    let key = input["audio_key"]
        .as_str()
        .context("audio_key is required")?;
    let audio = s
        .get(BUCKET, key)
        .await?
        .with_context(|| format!("audio {key} not found"))?;
    let dir = tempfile::tempdir()?;
    let ext = input["ext"].as_str().unwrap_or("webm");
    let path = dir.path().join(format!("audio.{ext}"));
    std::fs::write(&path, &audio)?;
    let cmd = std::env::var("KODEHUB_TRANSCRIBE_CMD")
        .unwrap_or_else(|_| "python3 /app/transcribe.py".into());
    let mut parts = cmd.split_whitespace();
    let prog = parts.next().context("empty KODEHUB_TRANSCRIBE_CMD")?;
    let out = tokio::process::Command::new(prog)
        .args(parts)
        .arg(&path)
        .output()
        .await
        .with_context(|| format!("cannot run {prog}"))?;
    if !out.status.success() {
        anyhow::bail!(
            "transcription failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // the audio is not kept once transcribed
    let _ = s.delete(BUCKET, key).await;
    Ok(json!({"ok": true, "text": String::from_utf8_lossy(&out.stdout).trim()}))
}

/// Deploy container (build spec F-7): deliver a release archive to the address the customer
/// named, with the credential the customer stored for it. The credential arrives in this
/// container's environment for this one run; it is sent to the target and nowhere else:
/// not to storage, not to the output, not to the log.
pub async fn deploy(s: &StorageClient, input: &Value) -> Result<Value> {
    if input["script"].is_string() {
        return deploy_script(s, input).await;
    }
    let address = input["address"].as_str().context("address is required")?;
    let key = input["archive_key"]
        .as_str()
        .context("archive_key is required")?;
    let credential = std::env::var("KODEHUB_DEPLOY_CREDENTIAL")
        .ok()
        .filter(|c| !c.is_empty())
        .context("no credential for the target was handed to this container")?;
    let archive = s
        .get(BUCKET, key)
        .await?
        .with_context(|| format!("release archive {key} not found"))?;
    let bytes = archive.len();
    let resp = reqwest::Client::new()
        .put(address)
        .bearer_auth(&credential)
        .header("content-type", "application/x-tar")
        .header(
            "x-kodehub-release",
            input["release"]["label"].as_str().unwrap_or(""),
        )
        .header(
            "x-kodehub-file-name",
            input["file_name"].as_str().unwrap_or("release.tar"),
        )
        .timeout(std::time::Duration::from_secs(300))
        .body(archive)
        .send()
        .await
        // the error names the address, never the credential
        .map_err(|e| {
            anyhow::anyhow!("the target {address} is not reachable: {}", e.without_url())
        })?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("the target {address} answered {status}");
    }
    Ok(json!({"ok": true, "status": status.as_u16(), "bytes": bytes}))
}

/// Deploy container, with a script (D-190): the release's files are unpacked in an empty
/// folder and the customer's script runs there. It sees its own variables and the deploy key,
/// and nothing of this container's environment (which can read the object store).
async fn deploy_script(s: &StorageClient, input: &Value) -> Result<Value> {
    let key = input["archive_key"]
        .as_str()
        .context("archive_key is required")?;
    let archive = s
        .get(BUCKET, key)
        .await?
        .with_context(|| format!("release archive {key} not found"))?;
    let script = input["script"].as_str().unwrap_or_default().to_string();
    let mut vars: Vec<(String, String)> = input["vars"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
        .collect();
    let secret = std::env::var("KODEHUB_DEPLOY_CREDENTIAL")
        .ok()
        .filter(|c| !c.is_empty());
    if let Some(c) = &secret {
        vars.push(("KODEHUB_DEPLOY_CREDENTIAL".into(), c.clone()));
    }
    let ran = tokio::task::spawn_blocking(move || -> Result<_> {
        let top = tempfile::tempdir()?;
        let dir = top.path().join("release");
        std::fs::create_dir(&dir)?;
        tar::Archive::new(&archive[..]).unpack(&dir)?;
        Ok(kodehub_core::script::run(&dir, &script, &vars, false)?)
    })
    .await??;
    let output = kodehub_core::script::kept(&ran.output, secret.as_deref());
    Ok(
        json!({"ok": ran.exit_code == Some(0), "exit_code": ran.exit_code,
              "reported": kodehub_core::script::reported(&output), "output": output}),
    )
}
