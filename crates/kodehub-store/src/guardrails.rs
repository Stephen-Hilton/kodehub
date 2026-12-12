//! Deterministic guardrails for agents (build spec A3.8: H-22, H-23). None needs an LLM.
//!
//! - **Rate limit**: calls one agent may make per minute (`agent_rate_limit`).
//! - **Write quota**: writes one agent may make per hour (`agent_write_quota`).
//! - **Circuit breaker**: an agent whose changes fail tests `circuit_breaker_failures` times
//!   inside `circuit_breaker_window_minutes` is suspended, and its recent changes are rolled
//!   back (`rollback.rs`: flag and retest by default, H-19, H-20). A person lifts the
//!   suspension.
//!
//! Agents are untrusted code on machines Kodehub does not control (H-22), so the counters live
//! in the database (`agent_guard`), not in the agent or in one hub process: every replica and
//! the gateway see the same numbers. "An agent" is the identity behind the call
//! (`Principal::id`), whatever session it opened; people signed in to the web application are
//! not agents and are not counted.

use kodehub_core::decision::Question;
use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::identity::Principal;
use crate::rollback::Rollback;
use crate::{Result, Store};

pub const AGENT_GUARD: &str = "agent_guard";

/// Why a call was refused.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    /// `rate_limited`, `quota_exceeded` or `agent_suspended`.
    pub kind: &'static str,
    pub message: String,
    /// Seconds after which the same call may pass (0 = not by waiting).
    pub retry_after: u64,
}

fn guard_key(parts: &[&str]) -> String {
    blake3::hash(parts.join("|").as_bytes()).to_hex()[..32].to_string()
}

fn minute_of(t: chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M").to_string()
}

impl Store {
    /// A guardrail setting for a project, or the installation's value when the call is not
    /// about one project.
    async fn guard_setting(&self, project: Option<&str>, key: &str) -> u64 {
        let v = match project {
            Some(p) => self.setting(p, key).await.ok(),
            None => self
                .resolve_chain(&["app".to_string()])
                .await
                .ok()
                .and_then(|m| m.get(key).cloned()),
        };
        v.and_then(|v| v.as_u64()).unwrap_or_else(|| {
            crate::settings::definition(key)
                .map(|d| (d.default)())
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
        })
    }

    /// The identity the guardrails count for a caller, or `None` for one they do not apply
    /// to (a person in the web application, the hub's own processes).
    pub fn guarded_agent(p: &Principal) -> Option<String> {
        (p.is_remote_agent() || p.session.is_some()).then(|| p.id())
    }

    /// Count one call of an agent and say whether it may go ahead (H-23). A refused write is
    /// not counted against the quota; every call counts against the rate.
    pub async fn guard_call(
        &self,
        project: Option<&str>,
        agent: &str,
        write: bool,
    ) -> Result<Option<Refusal>> {
        let now = chrono::Utc::now();
        if write {
            if let Some(s) = self.agent_suspension(agent).await? {
                return Ok(Some(Refusal {
                    kind: "agent_suspended",
                    message: format!(
                        "{agent} is suspended since {}: {}. Its recent changes were rolled back; \
                         a person lifts the suspension in the web application",
                        s["at"].as_str().unwrap_or("?"),
                        s["reason"]
                            .as_str()
                            .unwrap_or("its changes kept failing tests")
                    ),
                    retry_after: 0,
                }));
            }
        }
        // a remote agent's own limit, found by walking up (the agent, its hub chain, the
        // cluster: N-5, N-17), wins over the project's `agent_rate_limit` setting
        let own_rate = if agent.starts_with("remote_agents/") {
            self.resolve_inherited(agent, "rate_limit")
                .await
                .ok()
                .and_then(|r| r["value"].as_u64())
        } else {
            None
        };
        let rate = match own_rate {
            Some(r) => r,
            None => self.guard_setting(project, "agent_rate_limit").await,
        };
        let quota = self.guard_setting(project, "agent_write_quota").await;
        if write && quota > 0 {
            let since = minute_of(now - chrono::Duration::minutes(59));
            let used = self
                .g_aql(
                    "RETURN SUM(FOR d IN @@g FILTER d.agent == @a AND d.kind == 'usage'
                                  AND d.minute >= @since RETURN d.writes)",
                    json!({"@g": AGENT_GUARD, "a": agent, "since": since}),
                )
                .await?
                .first()
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if used >= quota {
                return Ok(Some(Refusal {
                    kind: "quota_exceeded",
                    message: format!(
                        "{agent} has made {used} writes in the last hour; the quota is {quota} \
                         (setting agent_write_quota)"
                    ),
                    retry_after: 60,
                }));
            }
        }
        let minute = minute_of(now);
        let row = self
            .g_aql(
                "UPSERT {_key: @k}
                   INSERT {_key: @k, kind: 'usage', agent: @a, minute: @m, calls: 1, writes: @w}
                   UPDATE {calls: OLD.calls + 1, writes: OLD.writes + @w} IN @@g
                 RETURN NEW",
                json!({"@g": AGENT_GUARD, "k": guard_key(&["usage", agent, &minute]),
                       "a": agent, "m": minute, "w": 0}),
            )
            .await?
            .into_iter()
            .next()
            .unwrap_or(Value::Null);
        let calls = row["calls"].as_u64().unwrap_or(1);
        if rate > 0 && calls > rate {
            use chrono::Timelike;
            return Ok(Some(Refusal {
                kind: "rate_limited",
                message: format!(
                    "{agent} made {calls} calls this minute; the limit is {rate} a minute \
                     (setting agent_rate_limit)"
                ),
                retry_after: 60 - u64::from(now.second()).min(59),
            }));
        }
        if write {
            self.g_aql(
                "UPDATE @k WITH {writes: DOCUMENT(@@g, @k).writes + 1} IN @@g",
                json!({"@g": AGENT_GUARD, "k": row["_key"]}),
            )
            .await?;
            // counters older than the quota window are of no use to anyone
            if calls == 1 {
                self.g_aql(
                    "FOR d IN @@g FILTER d.agent == @a AND d.kind == 'usage' AND d.minute < @old
                       REMOVE d IN @@g",
                    json!({"@g": AGENT_GUARD, "a": agent,
                           "old": minute_of(now - chrono::Duration::minutes(120))}),
                )
                .await?;
            }
        }
        Ok(None)
    }

    /// What an agent used in the last hour, and whether it is suspended.
    pub async fn agent_usage(&self, agent: &str) -> Result<Value> {
        let now = chrono::Utc::now();
        let rows = self
            .g_aql(
                "LET u = (FOR d IN @@g FILTER d.agent == @a AND d.kind == 'usage' AND d.minute >= @since RETURN d)
                 RETURN {calls_last_hour: SUM(u[*].calls), writes_last_hour: SUM(u[*].writes),
                         calls_this_minute: SUM(u[* FILTER CURRENT.minute == @m].calls)}",
                json!({"@g": AGENT_GUARD, "a": agent, "m": minute_of(now),
                       "since": minute_of(now - chrono::Duration::minutes(59))}),
            )
            .await?;
        let mut out = rows.into_iter().next().unwrap_or_else(|| json!({}));
        out["agent"] = json!(agent);
        out["suspension"] = json!(self.agent_suspension(agent).await?);
        Ok(out)
    }

    /// The live suspension of an agent, if it has one.
    pub async fn agent_suspension(&self, agent: &str) -> Result<Option<Value>> {
        Ok(self
            .g_get(AGENT_GUARD, &guard_key(&["suspension", agent]))
            .await?
            .filter(|s| s["lifted_at"].is_null()))
    }

    /// Suspended agents (of a project, or all).
    pub async fn list_suspensions(&self, project: Option<&str>) -> Result<Vec<Value>> {
        self.g_aql(
            "FOR d IN @@g FILTER d.kind == 'suspension' AND d.lifted_at == null
                 AND (@p == null OR d.project == @p)
               SORT d.at DESC RETURN UNSET(d, '_rev', '_id')",
            json!({"@g": AGENT_GUARD, "p": project}),
        )
        .await
    }

    /// Suspend an agent: every write it makes is refused until a person lifts it.
    pub async fn suspend_agent(
        &self,
        project: &str,
        agent: &str,
        reason: &str,
        by: &str,
    ) -> Result<Value> {
        let doc = json!({
            "_key": guard_key(&["suspension", agent]), "kind": "suspension", "agent": agent,
            "project": project, "at": now_iso(), "reason": reason, "by": by, "lifted_at": null,
            "lifted_by": null,
        });
        self.g_aql(
            "INSERT @d INTO @@g OPTIONS {overwriteMode: 'replace'}",
            json!({"@g": AGENT_GUARD, "d": doc}),
        )
        .await?;
        self.audit(
            None,
            Some(project),
            "agent.suspended",
            200,
            json!({"agent": agent, "reason": reason, "by": by}),
        )
        .await?;
        Ok(doc)
    }

    /// Lift an agent's suspension (a person's decision). Its failure count starts again.
    pub async fn lift_suspension(&self, agent: &str, by: &Principal) -> Result<bool> {
        let Some(s) = self.agent_suspension(agent).await? else {
            return Ok(false);
        };
        let now = now_iso();
        self.g_aql(
            "UPDATE @k WITH {lifted_at: @now, lifted_by: @by} IN @@g",
            json!({"@g": AGENT_GUARD, "k": s["_key"], "now": now, "by": by.id()}),
        )
        .await?;
        self.g_aql(
            "FOR d IN @@g FILTER d.agent == @a AND d.kind == 'failure' REMOVE d IN @@g",
            json!({"@g": AGENT_GUARD, "a": agent}),
        )
        .await?;
        self.audit(
            Some(by),
            s["project"].as_str(),
            "agent.resumed",
            200,
            json!({"agent": agent}),
        )
        .await?;
        Ok(true)
    }

    /// One failed test round of an agent's change (H-23). When the failures inside the
    /// window reach the project's threshold, the decision model's anomaly score reaches 1:
    /// the agent is suspended and the work it had accepted inside the window is rolled back
    /// (flag and retest by default). Returns what happened.
    pub async fn record_agent_failure(
        &self,
        project: &str,
        agent: &str,
        work_item: Option<&str>,
        reason: &str,
    ) -> Result<Value> {
        let now = chrono::Utc::now();
        let threshold = self
            .guard_setting(Some(project), "circuit_breaker_failures")
            .await;
        let window = self
            .guard_setting(Some(project), "circuit_breaker_window_minutes")
            .await
            .max(1);
        self.g_insert(
            AGENT_GUARD,
            &json!({"kind": "failure", "agent": agent, "project": project, "at": now_iso(),
                    "minute": minute_of(now), "work_item": work_item, "reason": reason}),
        )
        .await?;
        let since = (now - chrono::Duration::minutes(window as i64))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let failures = self
            .g_aql(
                "RETURN LENGTH(FOR d IN @@g FILTER d.agent == @a AND d.kind == 'failure'
                                 AND d.project == @p AND d.at >= @since RETURN 1)",
                json!({"@g": AGENT_GUARD, "a": agent, "p": project, "since": since}),
            )
            .await?
            .first()
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let submissions = self
            .g_aql(
                "RETURN LENGTH(FOR w IN work_items FILTER w.project == @p AND w.submitted_by != null
                                 AND DOCUMENT(w.submitted_by).agent == @a AND w.updated_at >= @since RETURN 1)",
                json!({"a": agent, "p": project, "since": since}),
            )
            .await?
            .first()
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let score = self.decisions.score(&Question::AnomalyScore {
            failures,
            threshold,
            submissions,
        });
        let mut out = json!({"agent": agent, "failures": failures, "threshold": threshold,
                             "window_minutes": window, "score": score, "suspended": false});
        if score < 1.0 || self.agent_suspension(agent).await?.is_some() {
            return Ok(out);
        }
        let why = format!(
            "its changes failed tests {failures} times in {window} minutes (the limit is {threshold})"
        );
        self.suspend_agent(project, agent, &why, "circuit-breaker")
            .await?;
        out["suspended"] = json!(true);
        // its recent changes go back, by the project's rollback mode
        let rollback = self
            .rollback_work(&Rollback {
                project: project.to_string(),
                agent: Some(agent.to_string()),
                since: Some(since),
                by: "circuit-breaker".into(),
                reason: format!("{agent} was suspended: {why}"),
                ..Default::default()
            })
            .await;
        match rollback {
            Ok(r) => out["rollback"] = r,
            Err(e) => {
                tracing::warn!("circuit breaker: rollback of {agent} failed: {e}");
                out["rollback_error"] = json!(e.to_string());
            }
        }
        let _ = self
            .notify(
                project,
                "agent_suspended",
                &format!("{agent} was suspended: {why}. Its recent changes were rolled back."),
                json!({"agent": agent, "rollback": out["rollback"]["_key"]}),
            )
            .await;
        Ok(out)
    }

    /// The agent behind a work item handed in through the CLI (`submitted_by` is its session).
    pub async fn submitting_agent(&self, work_item: &Value) -> Result<Option<String>> {
        let Some(session) = work_item["submitted_by"].as_str() else {
            return Ok(None);
        };
        Ok(self
            .g_get(crate::workflow::AGENT_SESSIONS, crate::key_of(session))
            .await?
            .and_then(|s| s["agent"].as_str().map(str::to_string)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_keyed_by_agent_and_minute() {
        let t = chrono::DateTime::parse_from_rfc3339("2026-12-11T10:15:42Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(minute_of(t), "2026-12-11T10:15");
        let a = guard_key(&["usage", "remote_agents/a", "2026-12-11T10:15"]);
        let b = guard_key(&["usage", "remote_agents/b", "2026-12-11T10:15"]);
        let c = guard_key(&["usage", "remote_agents/a", "2026-12-11T10:16"]);
        assert!(a != b && a != c && a.len() == 32);
        assert_eq!(
            a,
            guard_key(&["usage", "remote_agents/a", "2026-12-11T10:15"])
        );
    }
}
