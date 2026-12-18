//! `hosted-agent`: the one base image of the agents Kodehub runs (build spec A6, A7, F-2, F-3).
//!
//! It is started with a role and the id of one task. It is a client of the hub like any
//! other: it reaches the hub only through the gateway, with a short-lived token that reads
//! one project and no more than a customer's agent may (F-2). It asks the hub for its task,
//! calls the model the customer chose for that role (F-3) with the credential it was handed
//! for this one run, and gives the answer back through the same API. It holds no database
//! or object-store address or credential, and refuses to start when it finds one.
//!
//! This is the only crate in the workspace that calls a generative model. No hub crate may
//! depend on it (`scripts/check-no-llm.sh`; build spec A2, O-3).

pub mod api;
pub mod claude_code;
pub mod model_proxy;

use std::time::Duration;

use anyhow::{bail, Context, Result};
use kodehub_agents::{AgentBackend, AgentOutput, AgentTask, RecordedBackend};
use serde_json::{json, Value};

pub use api::ApiBackend;
pub use claude_code::ClaudeCodeBackend;

/// The roles the one image runs as (build spec A6: the Agents module), plus the `import`
/// agent and a project's own `custom:<name>` types.
pub const ROLES: &[&str] = &[
    "planning",
    "architect",
    "coding",
    "test_author",
    "test_review",
    "design",
    "documentation",
    "review",
    "security",
    "import",
];

pub fn known_role(role: &str) -> bool {
    ROLES.contains(&role) || role.starts_with("custom:")
}

/// Variables that would give a process the hub's own data or secrets. An agent is a client
/// of the API and is never given them (F-2).
pub const PRIVATE_ENV: &[&str] = &[
    "KODEHUB_ARANGO_URL",
    "KODEHUB_ARANGO_PASSWORD",
    "KODEHUB_ARANGO_USER",
    "KODEHUB_DB",
    "KODEHUB_STORAGE_URL",
    "KODEHUB_STORAGE_TOKEN",
    "KODEHUB_SECRET_KEY",
    "KODEHUB_GATEWAY_SECRET",
    "KODEHUB_WORKER_TOKEN",
    "KODEHUB_ORCHESTRATION_TOKEN",
    "KODEHUB_MODEL_PROXY_SECRET",
];

/// The private variables found in `names`.
pub fn private_access<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    names
        .filter(|n| PRIVATE_ENV.contains(n))
        .map(str::to_string)
        .collect()
}

/// The hub as an agent sees it: the gateway's address and the task's own token.
pub struct Hub {
    pub url: String,
    token: String,
    http: reqwest::Client,
}

impl Hub {
    pub fn new(url: &str, token: &str) -> Self {
        Hub {
            url: url.trim_end_matches('/').to_string(),
            token: token.to_string(),
            http: reqwest::Client::new(),
        }
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value> {
        let mut r = self
            .http
            .request(method.clone(), format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .timeout(Duration::from_secs(60));
        if let Some(b) = body {
            r = r.json(b);
        }
        let resp = r
            .send()
            .await
            .with_context(|| format!("the hub at {} is not reachable", self.url))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("{method} {path}: {status} {text}");
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// The task this agent was started for.
    pub async fn task(&self, id: &str) -> Result<Value> {
        self.call(
            reqwest::Method::GET,
            &format!("/api/agent-tasks/{id}"),
            None,
        )
        .await
    }

    /// Hand the answer (or the failure) back.
    pub async fn report(&self, id: &str, result: &Value) -> Result<Value> {
        self.call(
            reqwest::Method::POST,
            &format!("/api/agent-tasks/{id}/result"),
            Some(result),
        )
        .await
    }
}

/// Where the agent keeps its scratch files (the `claude` wrapper, its working directory).
fn home() -> std::path::PathBuf {
    std::env::var_os("KODEHUB_AGENT_HOME")
        .or_else(|| std::env::var_os("KODEHUB_HOME"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("kodehub-agent"))
}

/// Run one task on the backend the hub named for it. `given` is what the hub handed out:
/// `{task, backend, recorded_output?, recording?}`.
pub async fn run(hub: &Hub, given: &Value) -> Result<AgentOutput> {
    let mut task: AgentTask =
        serde_json::from_value(given["task"].clone()).context("the task is not readable")?;
    // the graph tools authenticate with the same token this agent was started with
    task.api_token = Some(hub.token.clone());
    let out = match given["backend"].as_str().unwrap_or("claude_code") {
        // no model at all: the hub keeps the recording's position and hands this task its
        // answer (tests, the demo)
        "recorded" => {
            if given["recorded_output"].is_null() {
                bail!("a recorded task carries its answer; this one has none");
            }
            RecordedBackend::single(
                &task,
                given["recording"].as_str().unwrap_or("recorded"),
                given["recorded_output"].clone(),
            )
            .run(&task)
            .await?
        }
        // only an API key ever reaches the Messages API (never a subscription token)
        "api" => ApiBackend::from_env(&hub.url)?.run(&task).await?,
        "claude_code" => {
            let home = home();
            let wrapper = claude_code::install_wrapper(&home)?;
            ClaudeCodeBackend {
                wrapper,
                // the NAME of a variable holding a token, never its value (D-021)
                token_env: std::env::var("KODEHUB_CLAUDE_TOKEN_ENV").unwrap_or_default(),
                kodehub_bin: std::env::var_os("KODEHUB_BIN")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(sibling_kodehub),
                server_url: hub.url.clone(),
                workdir: home.join("agent"),
                timeout: Duration::from_secs(
                    std::env::var("KODEHUB_AGENT_TIMEOUT_SECS")
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1800),
                ),
                oauth_token: std::env::var("CLAUDE_CODE_OAUTH_TOKEN").ok(),
            }
            .run(&task)
            .await?
        }
        other => bail!("unknown agent backend `{other}`"),
    };
    Ok(out)
}

/// The `kodehub` CLI next to this program (the agent's MCP server), else the one on PATH.
fn sibling_kodehub() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("kodehub")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| "kodehub".into())
}

/// The whole life of one agent container: take the task, do it, report, exit.
pub async fn work(hub: &Hub, role: &str, task_id: &str) -> Result<bool> {
    let given = hub.task(task_id).await?;
    let wanted = given["role"].as_str().unwrap_or("");
    if wanted != role {
        let msg = format!("this agent was started as `{role}`, the task is for `{wanted}`");
        hub.report(task_id, &json!({"ok": false, "error": msg}))
            .await?;
        bail!("{msg}");
    }
    let result = match run(hub, &given).await {
        Ok(output) => json!({"ok": true, "output": output}),
        Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
    };
    hub.report(task_id, &result).await?;
    Ok(result["ok"] == true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_roles_are_the_agents_module_roles() {
        for r in [
            "planning",
            "architect",
            "coding",
            "test_author",
            "design",
            "documentation",
            "review",
            "security",
        ] {
            assert!(known_role(r), "{r}");
        }
        assert!(known_role("custom:policy"));
        assert!(!known_role("sysadmin"), "cluster care is rules in the core");
        assert!(!known_role("root"));
    }

    #[test]
    fn database_and_storage_variables_are_private() {
        let env = [
            "PATH",
            "KODEHUB_HUB_URL",
            "KODEHUB_ARANGO_PASSWORD",
            "KODEHUB_STORAGE_TOKEN",
        ];
        assert_eq!(
            private_access(env.into_iter()),
            vec!["KODEHUB_ARANGO_PASSWORD", "KODEHUB_STORAGE_TOKEN"]
        );
        assert!(private_access(["KODEHUB_HUB_URL", "KODEHUB_AGENT_TOKEN"].into_iter()).is_empty());
    }
}
