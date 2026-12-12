//! Agent processes (spec §4.1–4.2, build spec F-2): every agent task runs in a fresh
//! `hosted-agent` (a Kubernetes Job from the one small agent image in the cluster, a
//! subprocess on a laptop), started with a role and torn down afterwards.
//!
//! The agent is a client of the hub, not a part of it. The hub writes the task down
//! (`agent_tasks`), starts the agent with the hub's address, the task's id and the task's own
//! short-lived token, and waits. The agent takes the task and hands its answer back through
//! the API, with that token: it is given no database or object-store address or credential.
//! The model credential is passed to that one process for the duration of the task (in the
//! cluster a Secret deleted with the job). The hub itself calls no model.

use std::time::Duration;

use kodehub_runner::jobs::{JobRuntime, JobSpec};
use kodehub_store::Store;
use serde_json::json;

use crate::{AgentBackend, AgentError, AgentOutput, AgentTask, RecordedBackend, Result};

pub struct ContainerBackend {
    /// What the agent runs on: `claude_code`, `api` or `recorded`.
    pub inner: String,
    pub jobs: JobRuntime,
    pub store: Store,
    /// `(env name, value)`: CLAUDE_CODE_OAUTH_TOKEN for claude_code, KODEHUB_ANTHROPIC_API_KEY for
    /// api. Never ANTHROPIC_API_KEY.
    pub credential: Option<(String, String)>,
    /// Plain settings for the agent process (a time limit, the name of a token variable).
    pub env: Vec<(String, String)>,
    /// The hub as the agent reaches it: its gateway.
    pub server_url: String,
    pub timeout: Duration,
    /// For `recorded`: the server's recording, which keeps the position across tasks (each
    /// agent is fresh, so it replays the answer it is handed).
    pub recorded: Option<std::sync::Arc<RecordedBackend>>,
}

/// The role an agent process is started with: the agent type of the task.
pub fn process_role(task: &AgentTask, agent_type: Option<&str>) -> String {
    crate::agent_type_of(agent_type.unwrap_or(""), task.role)
}

#[async_trait::async_trait]
impl AgentBackend for ContainerBackend {
    fn name(&self) -> &str {
        "container"
    }

    async fn run(&self, task: &AgentTask) -> Result<AgentOutput> {
        let project = task.project.clone().unwrap_or_else(|| "_".into());
        let Some(token) = task.api_token.clone() else {
            return Err(AgentError::Backend(
                "an agent task outside a project has no token to take it with".into(),
            ));
        };
        let role = process_role(task, crate::current_agent_type().as_deref());
        // the token travels in the agent's environment only, never in the stored task
        let mut plain = task.clone();
        plain.api_token = None;
        let mut handed = json!({"task": plain, "backend": self.inner});
        if let Some(r) = &self.recorded {
            handed["recorded_output"] = r.next_output(task)?;
            handed["recording"] = json!(r.scenario);
        }
        let id = self
            .store
            .put_agent_task(&project, &role, &token, handed)
            .await?;
        let mut env = self.env.clone();
        env.push(("KODEHUB_HUB_URL".into(), self.server_url.clone()));
        if let Some(p) = &task.project {
            env.push(("KODEHUB_PROJECT".into(), p.clone()));
        }
        let mut secret_env = vec![("KODEHUB_AGENT_TOKEN".to_string(), token)];
        secret_env.extend(self.credential.iter().cloned());
        let outcome = self
            .jobs
            .run(&JobSpec {
                kind: "agent".into(),
                // an agent job: the role it runs as, and the task it takes
                container_type: Some(role.clone()),
                input_key: id.clone(),
                output_key: String::new(),
                timeout: self.timeout,
                env,
                secret_env,
                name: format!("{}-{}", role.replace([':', '_'], "-"), id),
                // the compute level the customer chose for this role (F-3)
                resources: match &task.project {
                    Some(p) => self.store.agent_compute(p, &role).await.unwrap_or(None),
                    None => None,
                },
            })
            .await;
        let answer = self.store.agent_task_result(&id).await;
        // nothing of the task stays behind
        let _ = self.store.remove_agent_task(&id).await;
        let outcome = outcome.map_err(|e| AgentError::Backend(format!("agent process: {e}")))?;
        let Some(v) = answer? else {
            return Err(AgentError::Backend(format!(
                "the agent handed back no answer: {}",
                outcome.logs
            )));
        };
        if v["ok"] != true {
            return Err(AgentError::Backend(format!(
                "agent failed: {}",
                v["error"].as_str().unwrap_or("unknown error")
            )));
        }
        let mut o: AgentOutput = serde_json::from_value(v["output"].clone())
            .map_err(|e| AgentError::Output(e.to_string()))?;
        o.backend = format!("{}-in-container", o.backend);
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Role;

    #[test]
    fn an_agent_process_is_started_with_the_agent_type_as_its_role() {
        let t = |role| AgentTask {
            role,
            system: String::new(),
            input: String::new(),
            schema: json!({}),
            model: "m".into(),
            work_item: None,
            label: "x".into(),
            api_token: None,
            project: None,
        };
        assert_eq!(
            process_role(&t(Role::Orchestrator), Some("architect")),
            "architect"
        );
        assert_eq!(
            process_role(&t(Role::Orchestrator), Some("custom:policy")),
            "custom:policy"
        );
        assert_eq!(process_role(&t(Role::Coder), None), "coding");
        assert_eq!(process_role(&t(Role::Coder), Some("coder")), "coding");
        assert_eq!(
            process_role(&t(Role::Orchestrator), Some("orchestrator")),
            "planning"
        );
        assert_eq!(process_role(&t(Role::Reviewer), Some("")), "review");
        assert_eq!(process_role(&t(Role::Documentation), None), "documentation");
    }
}
