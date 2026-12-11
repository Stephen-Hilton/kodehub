//! Recorded backend: replays stored responses (deterministic tests and CI) and records every
//! task it receives so tests can assert on prompts (e.g. blind review isolation).
//!
//! Recording file: `{"scenario": "...", "responses": [{"role": "coder", "label": "...", "output": {...}}]}`.
//! Responses are consumed in order per role.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::{AgentBackend, AgentError, AgentOutput, AgentTask, Result, Role};

pub struct RecordedBackend {
    queues: Mutex<BTreeMap<Role, VecDeque<Value>>>,
    calls: Mutex<Vec<AgentTask>>,
    pub scenario: String,
    /// The recording has documentation answers of its own: when they run out it fails
    /// loudly, like every other role.
    scripted_documentation: bool,
}

/// The built-in recorded answer of the documentation agent: one sentence naming the node the
/// task is about (read from the `- title:` and `- level:` lines of the task input).
pub fn recorded_document(task: &AgentTask) -> Value {
    let field = |name: &str| {
        task.input
            .lines()
            .find_map(|l| l.strip_prefix(&format!("- {name}: ")))
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let (title, level, mode) = (field("title"), field("level"), field("mode"));
    let mut body = format!(
        "**{title}** is a {level} of this project. This text is the recorded answer of the \
         documentation agent: no model was called."
    );
    if mode == "rollup" {
        body.push_str("\n\n::children");
    }
    json!({ "body": body })
}

impl RecordedBackend {
    pub fn from_value(v: &Value) -> Result<Self> {
        let mut queues: BTreeMap<Role, VecDeque<Value>> = BTreeMap::new();
        for r in v["responses"].as_array().cloned().unwrap_or_default() {
            let role: Role = serde_json::from_value(r["role"].clone())
                .map_err(|e| AgentError::Backend(format!("recording role: {e}")))?;
            queues
                .entry(role)
                .or_default()
                .push_back(r["output"].clone());
        }
        let scripted_documentation = queues.contains_key(&Role::Documentation);
        Ok(RecordedBackend {
            queues: Mutex::new(queues),
            calls: Mutex::new(Vec::new()),
            scenario: v["scenario"].as_str().unwrap_or("recorded").into(),
            scripted_documentation,
        })
    }

    pub fn from_file(p: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(p)
            .map_err(|e| AgentError::Backend(format!("{}: {e}", p.display())))?;
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| AgentError::Backend(format!("{}: {e}", p.display())))?;
        Self::from_value(&v)
    }

    /// Every task received so far.
    pub fn calls(&self) -> Vec<AgentTask> {
        self.calls.lock().unwrap().clone()
    }

    pub fn remaining(&self) -> usize {
        self.queues.lock().unwrap().values().map(|q| q.len()).sum()
    }

    /// Take the next recorded answer for this task's role (in recording order). Agent
    /// containers are fresh for every task, so the server keeps the recording's position and
    /// hands each container its answer.
    pub fn next_output(&self, task: &AgentTask) -> Result<Value> {
        self.calls.lock().unwrap().push(task.clone());
        let next = self
            .queues
            .lock()
            .unwrap()
            .get_mut(&task.role)
            .and_then(|q| q.pop_front());
        // A recording that scripts no documentation answers (the doc 08 demo, most tests)
        // still documents: the recorded backend answers with a fixed sentence about the node
        // named in the task. No model is called either way (D-089).
        if next.is_none() && task.role == Role::Documentation && !self.scripted_documentation {
            return Ok(recorded_document(task));
        }
        next.ok_or_else(|| {
            AgentError::Backend(format!(
                "recording '{}' has no more {} responses (task: {})",
                self.scenario,
                task.role.as_str(),
                task.label
            ))
        })
    }

    /// A one-answer recording (what an agent container replays).
    pub fn single(task: &AgentTask, scenario: &str, output: Value) -> Self {
        let mut queues = BTreeMap::new();
        queues.insert(task.role, VecDeque::from([output]));
        RecordedBackend {
            queues: Mutex::new(queues),
            calls: Mutex::new(Vec::new()),
            scenario: scenario.into(),
            scripted_documentation: true,
        }
    }
}

#[async_trait::async_trait]
impl AgentBackend for RecordedBackend {
    fn name(&self) -> &str {
        "recorded"
    }

    async fn run(&self, task: &AgentTask) -> Result<AgentOutput> {
        let out = self.next_output(task)?;
        Ok(AgentOutput {
            text: out.to_string(),
            json: out,
            transcript: vec![
                json!({"kind": "text", "role": "assistant", "text": "(recorded response)"}),
            ],
            backend: "recorded".into(),
            model: format!("recorded:{}", self.scenario),
            duration_ms: 0,
            usage: json!({"input_tokens": 0, "output_tokens": 0}),
        })
    }
}
