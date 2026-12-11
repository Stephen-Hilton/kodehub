//! Metering and spend per project (spec §12.2), by module (build spec A6, F-5): the tokens of
//! the agents this installation runs, and the compute time of the work it runs itself.
//! Compute has no price yet (F-4 is undecided), so the budget counts tokens.

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::{Result, Store};

pub const USAGE: &str = "usage";

/// Estimated USD per million tokens (input, output) for a model family. Pilot estimates; the
/// recorded backend costs nothing.
pub fn price_per_mtok(model: &str) -> (f64, f64) {
    let m = model.to_ascii_lowercase();
    if m.contains("recorded") {
        (0.0, 0.0)
    } else if m.contains("haiku") {
        (1.0, 5.0)
    } else if m.contains("opus") {
        (5.0, 25.0)
    } else {
        (3.0, 15.0)
    }
}

/// The module (A6) a kind of queued work belongs to: `testing` (test containers),
/// `build_release` (compile and deploy), `core` (backups), or `agents` (every agent role).
pub fn module_of(agent_type: &str) -> &'static str {
    match agent_type {
        "test_run" => "testing",
        "build" | "deploy" => "build_release",
        "backup" => "core",
        _ => "agents",
    }
}

impl Store {
    /// Record the compute time of one piece of work this installation ran itself (claimed
    /// by its own dispatcher or worker): from the claim to now.
    pub(crate) async fn meter_compute(&self, w: &Value) -> Result<()> {
        if w["hub_run"] != true {
            return Ok(());
        }
        let Some(start) = w["claimed_at"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        else {
            return Ok(());
        };
        let secs = (chrono::Utc::now() - start.with_timezone(&chrono::Utc))
            .num_milliseconds()
            .max(0) as f64
            / 1000.0;
        let t = w["agent_type"].as_str().unwrap_or_default();
        self.g_insert(
            USAGE,
            &json!({"project": w["project"], "work_item": w["_key"], "agent_type": t,
                    "module": module_of(t), "kind": "compute", "compute_secs": secs,
                    "cost_usd": 0.0, "at": now_iso()}),
        )
        .await?;
        Ok(())
    }

    /// What a project used, by module and (for agents) by role, with its budget.
    pub async fn metering(&self, project: &str) -> Result<Value> {
        let rows = self
            .g_aql(
                "FOR u IN @@u FILTER u.project == @p
                   COLLECT module = (u.module || 'agents'),
                           role = ((u.module || 'agents') == 'agents' ? u.agent_type : null)
                   AGGREGATE calls = SUM(u.kind == 'compute' ? 0 : 1),
                             runs = SUM(u.kind == 'compute' ? 1 : 0),
                             input_tokens = SUM(u.input_tokens || 0),
                             output_tokens = SUM(u.output_tokens || 0),
                             compute_secs = SUM(u.compute_secs || 0),
                             cost_usd = SUM(u.cost_usd || 0)
                   SORT module, role
                   RETURN {module, role, calls, runs, input_tokens, output_tokens, compute_secs, cost_usd}",
                json!({"@u": USAGE, "p": project}),
            )
            .await?;
        let mut by_module = serde_json::Map::new();
        for r in &rows {
            let m = r["module"].as_str().unwrap_or("agents").to_string();
            let e = by_module.entry(m).or_insert_with(
                || json!({"calls": 0, "runs": 0, "input_tokens": 0, "output_tokens": 0, "compute_secs": 0.0, "cost_usd": 0.0}),
            );
            for k in ["calls", "runs", "input_tokens", "output_tokens"] {
                e[k] = json!(e[k].as_u64().unwrap_or(0) + r[k].as_u64().unwrap_or(0));
            }
            for k in ["compute_secs", "cost_usd"] {
                e[k] = json!(e[k].as_f64().unwrap_or(0.0) + r[k].as_f64().unwrap_or(0.0));
            }
        }
        let spent: f64 = rows.iter().filter_map(|r| r["cost_usd"].as_f64()).sum();
        let budget = self.setting(project, "budget_usd").await?;
        Ok(json!({
            "project": project, "by_module": by_module, "rows": rows,
            "cost_usd": spent, "budget_usd": budget,
            "at_budget": budget.as_f64().is_some_and(|b| spent >= b),
        }))
    }

    /// Record one agent call's usage.
    pub async fn record_usage(
        &self,
        project: &str,
        work_item: Option<&str>,
        agent_type: &str,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Result<Value> {
        let (pi, po) = price_per_mtok(model);
        let cost = (input_tokens as f64 * pi + output_tokens as f64 * po) / 1_000_000.0;
        self.g_insert(
            USAGE,
            &json!({"project": project, "work_item": work_item, "agent_type": agent_type,
                    "module": module_of(agent_type), "kind": "tokens",
                    "model": model, "input_tokens": input_tokens, "output_tokens": output_tokens,
                    "cost_usd": cost, "at": now_iso()}),
        )
        .await
    }

    /// Total tokens and estimated cost for a project.
    pub async fn project_spend(&self, project: &str) -> Result<Value> {
        Ok(self
            .g_aql(
                "LET rows = (FOR u IN @@u FILTER u.project == @p RETURN u)
                 RETURN {project: @p, calls: LENGTH(rows),
                         input_tokens: SUM(rows[*].input_tokens), output_tokens: SUM(rows[*].output_tokens),
                         cost_usd: SUM(rows[*].cost_usd)}",
                json!({"@u": USAGE, "p": project}),
            )
            .await?
            .into_iter()
            .next()
            .unwrap_or(json!({"project": project, "cost_usd": 0.0})))
    }
}
