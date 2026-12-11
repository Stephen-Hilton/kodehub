//! The backends the hub itself links: a hand-off to an agent process (`container`) and the
//! replay of recorded answers (`recorded`). Neither calls a model. The backends that do
//! (`claude_code`, `api`) live in the `kodehub-hosted-agent` crate, outside the hub (build
//! spec A2, O-3; `scripts/check-no-llm.sh`).
pub mod container;
pub mod recorded;
