//! `kodehub deploy-here` (D-190): run the deploy scripts of an environment on this machine, with
//! the logins of whoever runs it. The hub is told what each script printed and how it ended.

use anyhow::Context as _;
use serde_json::{json, Value};

use crate::Client;

/// The oldest deployment into `env` that waits for a machine.
async fn waiting(c: &Client, env: &str) -> anyhow::Result<Option<Value>> {
    let all = c
        .tool("list_deployments", &json!({"environment": env}))
        .await?;
    Ok(all
        .as_array()
        .into_iter()
        .flatten()
        .rfind(|d| d["state"] == "waiting_for_machine")
        .cloned())
}

pub async fn here(c: &Client, env: &str, watch: bool, show: bool) -> anyhow::Result<()> {
    let envs = c.tool("list_environments", &json!({})).await?;
    let known = envs
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| e["name"] == env)
        .with_context(|| format!("there is no environment `{env}`"))?;
    anyhow::ensure!(
        known["run_on"] == "own_machine",
        "the scripts of `{env}` do not run on your own machine"
    );
    if show {
        for (step, by) in known["scripts_in_force"].as_object().into_iter().flatten() {
            let text = envs
                .as_array()
                .into_iter()
                .flatten()
                .find(|e| e["name"] == *by)
                .and_then(|e| e["setup"]["scripts"][step].as_str())
                .unwrap_or_default();
            println!("# {step} (set on {})\n{text}\n", by.as_str().unwrap_or(""));
        }
        return Ok(());
    }
    let mut failed = false;
    loop {
        match waiting(c, env).await? {
            Some(d) => {
                let ok = one(c, &d).await?;
                failed |= !ok;
            }
            None if watch => tokio::time::sleep(std::time::Duration::from_secs(10)).await,
            None => {
                if failed {
                    anyhow::bail!("a deployment into {env} failed");
                }
                println!("nothing waits to be deployed into {env}");
                return Ok(());
            }
        }
    }
}

async fn one(c: &Client, d: &Value) -> anyhow::Result<bool> {
    let key = d["_key"].as_str().unwrap_or_default();
    let release = d["release_label"].as_str().unwrap_or_default();
    let env = d["environment"].as_str().unwrap_or_default();
    // the files first: a download that fails leaves the deployment waiting
    let archive = c
        .get_bytes(&format!("/api/releases/{release}/download"))
        .await?;
    let taken = c
        .call("POST", &format!("/api/deployments/{key}/take"), None)
        .await?;
    println!("deploying {release} into {env}");
    let steps = taken["steps"].as_array().cloned().unwrap_or_default();
    let ran = tokio::task::spawn_blocking(move || run_steps(&archive, &steps)).await?;
    let (ok, done) = match ran {
        Ok(v) => v,
        Err(e) => (false, vec![json!({"error": format!("{e:#}")})]),
    };
    c.call(
        "POST",
        &format!("/api/deployments/{key}/report"),
        Some(&json!({"ok": ok, "steps": done})),
    )
    .await?;
    println!(
        "{release} {} {env}",
        if ok { "runs in" } else { "failed in" }
    );
    Ok(ok)
}

fn run_steps(archive: &[u8], steps: &[Value]) -> anyhow::Result<(bool, Vec<Value>)> {
    let top = tempfile::tempdir()?;
    let dir = top.path().join("release");
    std::fs::create_dir(&dir)?;
    tar::Archive::new(archive).unpack(&dir)?;
    let mut done = Vec::new();
    for s in steps {
        let vars: Vec<(String, String)> = s["vars"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
            .collect();
        println!("-- {}", s["step"].as_str().unwrap_or_default());
        let r =
            kodehub_core::script::run(&dir, s["script"].as_str().unwrap_or_default(), &vars, true)?;
        let output = kodehub_core::script::kept(&r.output, None);
        done.push(json!({"step": s["step"], "exit_code": r.exit_code,
                         "reported": kodehub_core::script::reported(&output), "output": output}));
        if r.exit_code != Some(0) {
            return Ok((false, done));
        }
    }
    Ok((true, done))
}
