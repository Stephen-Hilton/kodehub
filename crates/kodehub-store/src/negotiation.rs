//! Early negotiation over a locked node (build spec A3.4: H-11, H-12, H-13).
//!
//! When agent B needs a node agent A has locked, B sees who A is (the lock says so) and opens
//! a **negotiation record** about the node. The record is an `agent_chats` thread of kind
//! `negotiation` between the two sides: A is the holder, B the agent that asked.
//!
//! There are five outcomes (H-12): A absorbs B's changes, B absorbs A's, both change
//! independently and merge afterwards, A goes first then B, or B goes first then A. The
//! decision model picks one in real time from the facts of the case (`recommended`); each
//! side either accepts it or names another. They settle when both name the same outcome.
//! Negotiation is bounded to two rounds: after that the default applies, sequence by queue
//! priority, so the higher-priority work item goes first and the other makes its change on
//! top of the finished work (H-13). No generative LLM is involved at any point.

use std::collections::BTreeSet;

use kodehub_core::decision::{outcome_text, Question, NEGOTIATION_OUTCOMES};
use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::identity::Principal;
use crate::queue::{NewWorkItem, WORK_ITEMS};
use crate::workflow::LOCKS;
use crate::{key_of, Result, Store, StoreError};

/// The most rounds a negotiation may take, whatever the setting says (H-13).
pub const MAX_ROUNDS: u64 = 2;

fn options() -> Vec<String> {
    NEGOTIATION_OUTCOMES.iter().map(|s| s.to_string()).collect()
}

/// The default when a negotiation does not settle: the higher-priority side goes first; the
/// holder on a tie.
pub fn default_outcome(priority_a: i64, priority_b: i64) -> &'static str {
    if priority_b > priority_a {
        "b_then_a"
    } else {
        "a_then_b"
    }
}

fn nodes_of(w: &Value) -> BTreeSet<String> {
    w["intent"]["nodes"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

impl Store {
    async fn item_or_null(&self, key: Option<&str>) -> Value {
        match key {
            Some(k) => self.work_item(key_of(k)).await.unwrap_or(Value::Null),
            None => Value::Null,
        }
    }

    /// The decision model's pick for a negotiation, from both sides' work and wishes.
    fn pick_outcome(&self, wa: &Value, wb: &Value, wanted: &Value) -> String {
        let (na, nb) = (nodes_of(wa), nodes_of(wb));
        self.decisions.choice(&Question::NegotiationOutcome {
            options: options(),
            priority_a: wa["priority"].as_i64().unwrap_or(0),
            priority_b: wb["priority"].as_i64().unwrap_or(0),
            shared_nodes: na.intersection(&nb).count(),
            nodes_a: na.len(),
            nodes_b: nb.len(),
            wanted_a: wanted["a"].as_str().map(str::to_string),
            wanted_b: wanted["b"].as_str().map(str::to_string),
        })
    }

    /// Open a negotiation about a node another session has locked (H-11). `session` is the
    /// agent that is blocked (B). Returns the record: who holds the node and for what, the
    /// outcome the decision model recommends, and the five outcomes to choose from.
    #[allow(clippy::too_many_arguments)]
    pub async fn open_lock_negotiation(
        &self,
        project: &str,
        session: &str,
        by: &Principal,
        node: &str,
        work_item: Option<&str>,
        wanted: Option<&str>,
        message: &str,
    ) -> Result<Value> {
        let ps = self.for_project(project);
        let node = ps.db.qid(node.trim())?;
        if let Some(o) = wanted {
            check_outcome(o)?;
        }
        let tree = ps.tree(None).await?;
        let span = Self::lock_span(&tree, &node);
        let live = self.list_locks(project).await?;
        let Some(lock) = live.iter().find(|l| {
            l["holder"] != json!(session) && span.contains(l["node"].as_str().unwrap_or(""))
        }) else {
            return Err(StoreError::Invalid(format!(
                "nobody else holds {node}: lock it instead of negotiating"
            )));
        };
        let holder = lock["holder"].as_str().unwrap_or_default().to_string();
        // B's work item: the one named, or the one this session has claimed
        let mine = match work_item {
            Some(k) => Some(key_of(k).to_string()),
            None => self
                .g_aql(
                    "FOR w IN @@w FILTER w.project == @p AND w.owner == @s AND w.state == 'claimed'
                       SORT w.claimed_at DESC LIMIT 1 RETURN w._key",
                    json!({"@w": WORK_ITEMS, "p": project, "s": session}),
                )
                .await?
                .first()
                .and_then(Value::as_str)
                .map(str::to_string),
        };
        let wa = self.item_or_null(lock["work_item"].as_str()).await;
        let wb = self.item_or_null(mine.as_deref()).await;
        if !wb.is_null() && wb["project"] != json!(project) {
            return Err(StoreError::NotFound(format!(
                "work item {}",
                mine.unwrap_or_default()
            )));
        }
        // one open negotiation per pair and node
        let open = ps
            .aql(
                "FOR c IN @@agent_chats FILTER c.kind == 'negotiation' AND c.state == 'open'
                   AND c.node == @n AND c.parties.a.session == @a AND c.parties.b.session == @b
                   LIMIT 1 RETURN c._key",
                json!({"n": lock["node"], "a": holder, "b": session}),
            )
            .await?;
        if let Some(k) = open.first().and_then(Value::as_str) {
            return self.negotiation(project, k).await;
        }
        let parties = json!({
            "a": {"session": holder, "agent": lock["agent"], "name": lock["agent_name"],
                  "work_item": wa["_key"], "priority": wa["priority"].as_i64().unwrap_or(0)},
            "b": {"session": session, "agent": by.id(), "name": by.display_name,
                  "work_item": wb["_key"], "priority": wb["priority"].as_i64().unwrap_or(0)},
        });
        let wanted = json!({"a": null, "b": wanted});
        let recommended = self.pick_outcome(&wa, &wb, &wanted);
        let items: Vec<&Value> = [&wa["_key"], &wb["_key"]]
            .into_iter()
            .filter(|k| k.is_string())
            .collect();
        let chat = ps
            .db
            .insert(
                "agent_chats",
                &json!({
                    "kind": "negotiation", "state": "open", "items": items,
                    "node": lock["node"], "shared_nodes": [lock["node"]],
                    "parties": parties, "wanted": wanted, "recommended": recommended,
                    "rounds": 0,
                    "title": format!("{} needs {}, which {} holds",
                        by.display_name, lock["node"].as_str().unwrap_or(""),
                        lock["agent_name"].as_str().filter(|n| !n.is_empty())
                            .or(lock["agent"].as_str()).unwrap_or("another agent")),
                    "created_at": now_iso(),
                }),
                None,
            )
            .await?;
        let id = chat["_id"].as_str().unwrap_or_default().to_string();
        ps.own(&id).await?;
        let mut refs = vec![lock["node"].as_str().unwrap_or_default().to_string()];
        refs.extend(
            items
                .iter()
                .filter_map(|k| k.as_str())
                .map(|k| format!("{WORK_ITEMS}/{k}")),
        );
        ps.chat_message(
            &id,
            &by.id(),
            if message.trim().is_empty() {
                "asks what the holder is doing with this node"
            } else {
                message.trim()
            },
            json!({"negotiation": "opened", "wanted": wanted["b"], "recommended": recommended}),
            &refs,
        )
        .await?;
        self.negotiation(project, key_of(&id)).await
    }

    /// A negotiation record with its messages, the outcomes on offer and what each means.
    pub async fn negotiation(&self, project: &str, key: &str) -> Result<Value> {
        let mut n = self.for_project(project).get_chat(key).await?;
        if n["kind"] != "negotiation" {
            return Err(StoreError::NotFound(format!("negotiation {key}")));
        }
        n["outcomes"] = json!(NEGOTIATION_OUTCOMES
            .iter()
            .map(|o| json!({"outcome": o, "means": outcome_text(o)}))
            .collect::<Vec<_>>());
        n["max_rounds"] = json!(MAX_ROUNDS);
        Ok(n)
    }

    /// One side answers (H-12, H-13): it accepts the recommended outcome (`accept`) or names
    /// one of the five. When both sides name the same outcome it applies. When a round ends
    /// without agreement the decision model picks again; after the last round the default
    /// applies: the higher-priority work item goes first.
    pub async fn negotiation_respond(
        &self,
        project: &str,
        key: &str,
        session: &str,
        outcome: Option<&str>,
        accept: bool,
    ) -> Result<Value> {
        let ps = self.for_project(project);
        let n = ps.get_chat(key).await?;
        if n["kind"] != "negotiation" || !n["parties"].is_object() {
            return Err(StoreError::NotFound(format!("negotiation {key}")));
        }
        if n["state"] != "open" {
            return self.negotiation(project, key).await;
        }
        let side = if n["parties"]["a"]["session"] == json!(session) {
            "a"
        } else if n["parties"]["b"]["session"] == json!(session) {
            "b"
        } else {
            return Err(StoreError::Invalid(format!(
                "this session is not a side of negotiation {key}"
            )));
        };
        let choice = match (outcome, accept) {
            (Some(o), _) => {
                check_outcome(o)?;
                o.to_string()
            }
            (None, true) => n["recommended"].as_str().unwrap_or("a_then_b").to_string(),
            (None, false) => {
                return Err(StoreError::Invalid(
                    "answer with accept=true, or name an outcome".into(),
                ))
            }
        };
        let id = n["_id"].as_str().unwrap_or_default().to_string();
        let mut wanted = n["wanted"].clone();
        wanted[side] = json!(choice);
        let who = n["parties"][side]["agent"]
            .as_str()
            .unwrap_or(session)
            .to_string();
        ps.chat_message(
            &id,
            if who.contains('/') { &who } else { "orchestrator" },
            &format!("side {side} wants: {}", outcome_text(&choice)),
            json!({"round": n["rounds"].as_u64().unwrap_or(0) + 1, "side": side, "outcome": choice}),
            &[],
        )
        .await?;
        let (a, b) = (wanted["a"].as_str(), wanted["b"].as_str());
        let limit = self
            .setting(project, "negotiation_rounds")
            .await?
            .as_u64()
            .unwrap_or(MAX_ROUNDS)
            .clamp(1, MAX_ROUNDS);
        let mut patch = json!({"wanted": wanted});
        let mut settled: Option<(String, &str)> = None;
        match (a, b) {
            (Some(a), Some(b)) if a == b => settled = Some((a.to_string(), "agreement")),
            (Some(_), Some(_)) => {
                // the round ended without agreement
                let rounds = n["rounds"].as_u64().unwrap_or(0) + 1;
                patch["rounds"] = json!(rounds);
                if rounds >= limit {
                    let d = default_outcome(
                        n["parties"]["a"]["priority"].as_i64().unwrap_or(0),
                        n["parties"]["b"]["priority"].as_i64().unwrap_or(0),
                    );
                    settled = Some((d.to_string(), "default"));
                } else {
                    // the decision model picks again, knowing what each side asked for
                    let wa = self
                        .item_or_null(n["parties"]["a"]["work_item"].as_str())
                        .await;
                    let wb = self
                        .item_or_null(n["parties"]["b"]["work_item"].as_str())
                        .await;
                    patch["recommended"] = json!(self.pick_outcome(&wa, &wb, &wanted));
                    patch["wanted"] = json!({"a": null, "b": null});
                }
            }
            _ => {}
        }
        if let Some((outcome, by)) = settled {
            let effects = self.apply_outcome(project, &n, &outcome).await?;
            patch["state"] = json!(if by == "agreement" {
                "agreed"
            } else {
                "decided"
            });
            patch["outcome"] = json!(outcome);
            patch["decision"] = json!(outcome);
            patch["decided_by"] = json!(by);
            patch["effects"] = effects;
            ps.chat_message(
                &id,
                "orchestrator",
                &format!(
                    "{}: {}",
                    if by == "agreement" {
                        "both sides agree"
                    } else {
                        "no agreement after the last round; the higher priority goes first"
                    },
                    outcome_text(&outcome)
                ),
                json!({"outcome": outcome, "decided_by": by}),
                &[],
            )
            .await?;
        }
        ps.db
            .patch("agent_chats", key_of(key), &patch, None)
            .await?;
        self.negotiation(project, key).await
    }

    /// Hand every live lock one session holds inside the negotiated span to another.
    async fn hand_over_locks(
        &self,
        project: &str,
        n: &Value,
        from: &str,
        to: &str,
    ) -> Result<Vec<Value>> {
        let ps = self.for_project(project);
        let tree = ps.tree(None).await?;
        let span: Vec<String> = Self::lock_span(&tree, n["node"].as_str().unwrap_or(""))
            .into_iter()
            .collect();
        let to_session = self.agent_session(key_of(to)).await?;
        let side = if n["parties"]["a"]["session"] == json!(to) {
            "a"
        } else {
            "b"
        };
        self.g_aql(
            "FOR l IN @@l FILTER l.project == @p AND l.holder == @from AND l.node IN @span
                 AND l.lease_expires > @now
               UPDATE l WITH {holder: @to, agent: @agent, agent_name: @name, work_item: @wi,
                              lease_expires: @lease, locked_at: @now, shared_with: null}
                 IN @@l OPTIONS {keepNull: false}
               RETURN NEW.node",
            json!({"@l": LOCKS, "p": project, "from": from, "to": to, "span": span,
                   "now": now_iso(), "agent": n["parties"][side]["agent"],
                   "name": n["parties"][side]["name"], "wi": n["parties"][side]["work_item"],
                   "lease": to_session["lease_expires"]}),
        )
        .await
    }

    /// Fold one work item into another: completed together, counted once.
    async fn absorb_item(&self, survivor: &str, absorbed: &str, negotiation: &str) -> Result<()> {
        let (s, a) = (
            self.work_item(survivor).await?,
            self.work_item(absorbed).await?,
        );
        let mut combined = s["combined_with"].as_array().cloned().unwrap_or_default();
        combined.push(json!(absorbed));
        let mut task = s["task"].clone();
        if !task.is_object() {
            task = json!({"original": task});
        }
        let mut list = task["absorbed"].as_array().cloned().unwrap_or_default();
        list.push(json!({"work_item": absorbed, "task": a["task"], "target": a["target"]}));
        task["absorbed"] = json!(list);
        let priority = s["priority"]
            .as_i64()
            .unwrap_or(0)
            .max(a["priority"].as_i64().unwrap_or(0));
        self.g_patch(
            WORK_ITEMS,
            survivor,
            &json!({"combined_with": combined, "task": task, "priority": priority,
                    "negotiation": negotiation}),
        )
        .await?;
        self.g_patch(
            WORK_ITEMS,
            absorbed,
            &json!({"state": "absorbed", "absorbed_into": survivor, "owner": null,
                    "lease_expires": null, "negotiation": negotiation, "updated_at": now_iso()}),
        )
        .await?;
        Ok(())
    }

    /// Put one work item behind another: back in the queue, claimable when the first is done.
    pub(crate) async fn sequence_item(
        &self,
        first: &str,
        then: &str,
        negotiation: &str,
    ) -> Result<()> {
        let w = self.work_item(then).await?;
        let mut deps = w["depends_on"].as_array().cloned().unwrap_or_default();
        if !deps.contains(&json!(first)) {
            deps.push(json!(first));
        }
        let mut patch = json!({"depends_on": deps, "negotiation": negotiation,
                               "updated_at": now_iso()});
        if w["state"] == "claimed" {
            patch["state"] = json!("queued");
            patch["owner"] = Value::Null;
            patch["lease_expires"] = Value::Null;
        }
        self.g_patch(WORK_ITEMS, then, &patch).await?;
        Ok(())
    }

    /// Make an outcome real: locks, the queue, and (for independent work) the merge item.
    async fn apply_outcome(&self, project: &str, n: &Value, outcome: &str) -> Result<Value> {
        let key = n["_key"].as_str().unwrap_or_default().to_string();
        let (sa, sb) = (
            n["parties"]["a"]["session"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            n["parties"]["b"]["session"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        );
        let wa = n["parties"]["a"]["work_item"].as_str().map(str::to_string);
        let wb = n["parties"]["b"]["work_item"].as_str().map(str::to_string);
        let mut effects = json!({"outcome": outcome});
        match outcome {
            "a_then_b" => {
                if let (Some(a), Some(b)) = (&wa, &wb) {
                    self.sequence_item(a, b, &key).await?;
                    effects["sequenced"] = json!({"first": a, "then": b});
                }
            }
            "b_then_a" => {
                effects["locks_handed_over"] =
                    json!(self.hand_over_locks(project, n, &sa, &sb).await?);
                if let (Some(a), Some(b)) = (&wa, &wb) {
                    self.sequence_item(b, a, &key).await?;
                    effects["sequenced"] = json!({"first": b, "then": a});
                }
            }
            "a_absorbs_b" => {
                if let (Some(a), Some(b)) = (&wa, &wb) {
                    self.absorb_item(a, b, &key).await?;
                    effects["absorbed"] = json!({"into": a, "item": b});
                }
            }
            "b_absorbs_a" => {
                effects["locks_handed_over"] =
                    json!(self.hand_over_locks(project, n, &sa, &sb).await?);
                if let (Some(a), Some(b)) = (&wa, &wb) {
                    self.absorb_item(b, a, &key).await?;
                    effects["absorbed"] = json!({"into": b, "item": a});
                }
            }
            "independent_then_merge" => {
                // B may work under A's lock; a merge item waits for both
                let ps = self.for_project(project);
                let tree = ps.tree(None).await?;
                let span: Vec<String> = Self::lock_span(&tree, n["node"].as_str().unwrap_or(""))
                    .into_iter()
                    .collect();
                let shared = self
                    .g_aql(
                        "FOR l IN @@l FILTER l.project == @p AND l.holder == @a AND l.node IN @span
                           UPDATE l WITH {shared_with: UNION_DISTINCT(l.shared_with || [], [@b])} IN @@l
                           RETURN NEW.node",
                        json!({"@l": LOCKS, "p": project, "a": sa, "b": sb, "span": span}),
                    )
                    .await?;
                effects["locks_shared"] = json!(shared);
                let deps: Vec<String> = [&wa, &wb].into_iter().flatten().cloned().collect();
                let merge = self
                    .enqueue(&NewWorkItem {
                        project: project.to_string(),
                        agent_type: "coding".into(),
                        kind: "merge_after_negotiation".into(),
                        target: n["node"].as_str().map(str::to_string),
                        priority: n["parties"]["a"]["priority"]
                            .as_i64()
                            .unwrap_or(0)
                            .max(n["parties"]["b"]["priority"].as_i64().unwrap_or(0)),
                        task: json!({"negotiation": key, "merge": deps,
                                     "note": "both sides changed this node independently; merge their changes and make the tests of both pass"}),
                        depends_on: deps.clone(),
                        requested_by: Some("negotiation".into()),
                        title: Some(format!("merge the changes to {}", n["node"].as_str().unwrap_or(""))),
                        ..Default::default()
                    })
                    .await?;
                effects["merge_item"] = merge["_key"].clone();
            }
            other => {
                return Err(StoreError::Invalid(format!("unknown outcome `{other}`")));
            }
        }
        Ok(effects)
    }

    /// Which of the nodes an agent declared it should lock (H-25): the decision model says
    /// yes or no for each.
    pub async fn recommend_locks(
        &self,
        project: &str,
        session: Option<&str>,
        nodes: &[String],
    ) -> Result<Vec<String>> {
        let ps = self.for_project(project);
        let tree = ps.tree(None).await?;
        let live = self.list_locks(project).await?;
        let mut out = Vec::new();
        for n in nodes {
            let span = Self::lock_span(&tree, n);
            let held_by_other = live.iter().any(|l| {
                session.is_none_or(|s| l["holder"] != json!(s))
                    && span.contains(l["node"].as_str().unwrap_or(""))
            });
            let q = Question::LockRecommendation {
                collection: n.split('/').next().unwrap_or("").to_string(),
                declared: true,
                held_by_other,
            };
            if self.decisions.yes(&q) {
                out.push(n.clone());
            }
        }
        Ok(out)
    }
}

fn check_outcome(o: &str) -> Result<()> {
    if NEGOTIATION_OUTCOMES.contains(&o) {
        Ok(())
    } else {
        Err(StoreError::Invalid(format!(
            "`{o}` is not an outcome: choose one of {}",
            NEGOTIATION_OUTCOMES.join(", ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_the_higher_priority_first_and_the_holder_on_a_tie() {
        assert_eq!(default_outcome(50, 100), "b_then_a");
        assert_eq!(default_outcome(100, 50), "a_then_b");
        assert_eq!(default_outcome(50, 50), "a_then_b");
        assert!(check_outcome("independent_then_merge").is_ok());
        assert!(check_outcome("coin_toss").is_err());
    }
}
