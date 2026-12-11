//! Tasks handed to Kodehub's own agents (build spec F-2).
//!
//! The hub never calls a model. When the engine needs one agent step done, it writes the task
//! here and starts a `hosted-agent` for it. That agent is a client of the hub like any other:
//! it asks for its task through the API with the task's own short-lived token, calls the
//! model, and hands the answer back through the API. The record is removed when the step is
//! over; the transcript is kept on the work item's proposal, as before.
//!
//! `agent_tasks` is a system collection (prompts in transit, not graph data).

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::identity::token_key;
use crate::{Result, Store, StoreError};

pub const AGENT_TASKS: &str = "agent_tasks";

/// A task that nobody finished is removed after this long.
const STALE_HOURS: i64 = 24;

impl Store {
    /// Write a task for one agent run. `token` is the short-lived token the agent is started
    /// with; only its hash is kept, and only that token can take the task or answer it.
    /// `handed` is what the agent gets: `{task, backend, recorded_output?, recording?}`.
    pub async fn put_agent_task(
        &self,
        project: &str,
        role: &str,
        token: &str,
        handed: Value,
    ) -> Result<String> {
        let stale = (chrono::Utc::now() - chrono::Duration::hours(STALE_HOURS))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        self.g_aql(
            "FOR t IN @@t FILTER t.created_at < @stale REMOVE t IN @@t",
            json!({"@t": AGENT_TASKS, "stale": stale}),
        )
        .await?;
        let key = crate::new_key("at");
        self.g_insert(
            AGENT_TASKS,
            &json!({"_key": key, "project": project, "role": role, "token_id": token_key(token),
                    "handed": handed, "state": "waiting", "created_at": now_iso()}),
        )
        .await?;
        Ok(key)
    }

    async fn own_agent_task(&self, id: &str, token_id: Option<&str>) -> Result<Value> {
        let missing = || StoreError::NotFound(format!("agent task {id}"));
        let t = self.g_get(AGENT_TASKS, id).await?.ok_or_else(missing)?;
        // another caller learns nothing, not even that the task exists
        if token_id.is_none() || t["token_id"].as_str() != token_id {
            return Err(missing());
        }
        Ok(t)
    }

    /// The agent takes its task: `{role, task, backend, …}`. Only the task's own token may.
    pub async fn take_agent_task(&self, id: &str, token_id: Option<&str>) -> Result<Value> {
        let t = self.own_agent_task(id, token_id).await?;
        if t["state"] != "waiting" && t["state"] != "taken" {
            return Err(StoreError::Conflict(format!(
                "agent task {id} is already answered"
            )));
        }
        self.g_patch(
            AGENT_TASKS,
            id,
            &json!({"state": "taken", "taken_at": now_iso()}),
        )
        .await?;
        let mut out = t["handed"].clone();
        out["role"] = t["role"].clone();
        out["id"] = json!(id);
        Ok(out)
    }

    /// The agent hands its answer back: `{ok, output}` or `{ok: false, error}`. Once.
    pub async fn answer_agent_task(
        &self,
        id: &str,
        token_id: Option<&str>,
        result: Value,
    ) -> Result<()> {
        let t = self.own_agent_task(id, token_id).await?;
        if t["state"] == "answered" {
            return Err(StoreError::Conflict(format!(
                "agent task {id} is already answered"
            )));
        }
        if !result["ok"].is_boolean() {
            return Err(StoreError::Invalid(
                "an agent's answer is {ok: true, output} or {ok: false, error}".into(),
            ));
        }
        self.g_patch(
            AGENT_TASKS,
            id,
            &json!({"state": "answered", "result": result, "answered_at": now_iso()}),
        )
        .await?;
        Ok(())
    }

    /// The answer, when there is one (read by the engine that wrote the task).
    pub async fn agent_task_result(&self, id: &str) -> Result<Option<Value>> {
        Ok(self
            .g_get(AGENT_TASKS, id)
            .await?
            .filter(|t| t["state"] == "answered")
            .map(|t| t["result"].clone()))
    }

    /// The step is over: nothing of the task stays behind.
    pub async fn remove_agent_task(&self, id: &str) -> Result<()> {
        self.g_aql(
            "FOR t IN @@t FILTER t._key == @k REMOVE t IN @@t",
            json!({"@t": AGENT_TASKS, "k": id}),
        )
        .await?;
        Ok(())
    }
}
