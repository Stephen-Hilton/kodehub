//! Agent types (spec §4.1, D-062): one base agent instantiated per work item with a role,
//! instructions, tools and context. The types live in each project's `agents` collection
//! (`kodehub_store::agents`): built-ins seeded from the defaults, each with a start-up prompt a
//! project can change and the permissions it holds; projects can add custom types
//! (`custom:<name>`, e.g. a policy agent). The prompt templates live here.
//!
//! Every non-coding role answers with the same structured shape — a change log and a list of
//! actions the orchestrator applies through the graph API (`actions.rs`), each checked against
//! the type's permissions. Coding work goes through the work item's proposal (plan → tests →
//! code → blind review → formal tests → acceptance).

use kodehub_store::Store;
use serde_json::{json, Value};

use crate::{Result, Role};

pub fn prompt_text(file: &str) -> &'static str {
    match file {
        "coder" => include_str!("../prompts/coder.md"),
        "reviewer" => include_str!("../prompts/reviewer.md"),
        "tester" => include_str!("../prompts/tester.md"),
        "test_author" => include_str!("../prompts/test_author.md"),
        "test_review" => include_str!("../prompts/test_review.md"),
        "planning" => include_str!("../prompts/planning.md"),
        "architect" => include_str!("../prompts/architect.md"),
        "import" => include_str!("../prompts/import.md"),
        "design" => include_str!("../prompts/design.md"),
        "security" => include_str!("../prompts/security.md"),
        "documentation" => include_str!("../prompts/documentation.md"),
        _ => include_str!("../prompts/custom.md"),
    }
}

/// Seed the built-in agent types into the project (idempotent).
pub async fn ensure_agent_types(store: &Store) -> Result<()> {
    Ok(store.ensure_agents().await?)
}

/// The agent type document (`custom:<name>` is stored as `custom-<name>`).
pub async fn agent_type(store: &Store, t: &str) -> Result<Value> {
    Ok(store.agent(t).await?)
}

/// The start-up prompt of a built-in agent type as Kodehub ships it, or of a custom type: its
/// role inside the template every custom type shares.
pub fn base_of(doc: &Value) -> String {
    let base = crate::prompts::base_prompt(doc["prompt_file"].as_str().unwrap_or("custom"));
    if doc["builtin"] == true {
        return base;
    }
    let role = doc["prompt"]
        .as_str()
        .filter(|p| !p.trim().is_empty())
        .or(doc["instructions"].as_str())
        .unwrap_or("");
    base.replace("{{ROLE}}", role)
}

/// System prompt of an agent type in the active project: what Kodehub ships, then what this
/// hub, the project's owner and the project change in it (D-188).
pub async fn system_for(store: &Store, doc: &Value) -> kodehub_store::Result<String> {
    let base = base_of(doc);
    let Some(p) = store.project_id() else {
        return Ok(base);
    };
    let layers = store
        .agent_layers(&format!("project:{p}"))
        .await?
        .prompt(doc);
    Ok(kodehub_store::agent_layers::compose_prompt(&base, &layers).0)
}

pub fn tool_role(doc: &Value) -> Role {
    serde_json::from_value(doc["tool_role"].clone()).unwrap_or(Role::Orchestrator)
}

/// The answer every non-coding role gives.
pub fn actions_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "change_log": {"type": "string", "description": "What you decided and why, for future agents and humans."},
            "actions": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "type": {"type": "string", "enum": [
                            "create_nodes", "enqueue", "git_decision", "propose_requirement_change", "set_philosophy",
                            "write_tests", "schedule", "external_blocker",
                            "use_case_verdict", "import_mapping", "test_verdict", "note"
                        ]}
                    },
                    "required": ["type"],
                    "additionalProperties": true
                }
            }
        },
        "required": ["change_log", "actions"],
        "additionalProperties": false
    })
}
