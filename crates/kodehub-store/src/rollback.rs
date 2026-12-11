//! Rollback, flag and retest (build spec A3.7: H-19, H-20; H-4).
//!
//! To undo a bad agent's work the hub walks the graph downstream from the nodes that agent
//! changed and collects everything that may depend on them. The default (`rollback_mode` =
//! `flag`) keeps those dependent changes, flags them and queues retests; `revert` puts them
//! back as well. Nothing is deleted from history: versions are immutable, a rollback moves the
//! open release's tree back to versions that already exist, and the rollback itself is a
//! record (`rollbacks`), an audit entry and a stop on the timeline.
//!
//! No LLM is involved (O-3): what to put back is read from the accepted proposals.

use std::collections::{BTreeMap, BTreeSet};

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::queue::{NewWorkItem, PRIORITY_HIGH, WORK_ITEMS};
use crate::tree::TreeChanges;
use crate::{key_of, Result, Store, StoreError};

pub const ROLLBACKS: &str = "rollbacks";

/// What to roll back: an agent's accepted work (optionally only since a time), or named work
/// items.
#[derive(Debug, Clone, Default)]
pub struct Rollback {
    pub project: String,
    /// The agent whose work goes (`remote_agents/<key>`, `users/<key>`, or an internal name).
    pub agent: Option<String>,
    /// Work item keys to roll back, whoever did them.
    pub work_items: Vec<String>,
    /// Only work accepted at or after this time (ISO 8601).
    pub since: Option<String>,
    /// `flag` or `revert`; default: the project's `rollback_mode` setting.
    pub mode: Option<String>,
    /// Who asked: a person's id, or `circuit-breaker`.
    pub by: String,
    pub reason: String,
}

fn coll_of(id: &str) -> &str {
    id.split_once('/').map(|x| x.0).unwrap_or("")
}

/// The version id a proposal entry was accepted as.
fn accepted_version(w: &Value, pkey: &str, node: &str) -> Option<String> {
    let v = w["proposal"]["accepted_versions"][pkey].as_str()?;
    let coll = if coll_of(node) == "tests" {
        "test_versions"
    } else {
        "code_versions"
    };
    Some(format!("{coll}/{}", key_of(v)))
}

/// `(node id, pkey, base version, is new)` of every node a work item's proposal changed.
fn changed_nodes(w: &Value) -> Vec<(String, String, Option<String>, bool)> {
    w["proposal"]["proposals"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, _)| w["proposal"]["accepted_versions"][k.as_str()].is_string())
                .map(|(k, x)| {
                    let node = x["node"].as_str().map(str::to_string).unwrap_or_else(|| {
                        let coll = if x["kind"] == "test" { "tests" } else { "code" };
                        format!("{coll}/{k}")
                    });
                    (
                        node,
                        k.clone(),
                        x["base_version"].as_str().map(str::to_string),
                        x["new"] == true,
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Store {
    /// Roll back accepted work in the project's open release (H-19, H-20). Returns the
    /// rollback record: what was put back, what was flagged and what was queued for retest.
    pub async fn rollback_work(&self, r: &Rollback) -> Result<Value> {
        if r.agent.is_none() && r.work_items.is_empty() {
            return Err(StoreError::Invalid(
                "a rollback names an agent or work items".into(),
            ));
        }
        let mode = match r.mode.as_deref() {
            Some(m) => m.to_string(),
            None => self
                .setting(&r.project, "rollback_mode")
                .await?
                .as_str()
                .unwrap_or("flag")
                .to_string(),
        };
        if !matches!(mode.as_str(), "flag" | "revert") {
            return Err(StoreError::Invalid(
                "rollback mode is flag or revert".into(),
            ));
        }
        let revert = mode == "revert";
        let ps = self.for_project(&r.project);
        // one rollback or acceptance at a time in this process
        let _write = self.write_lock.lock().await;
        let release = ps.current_release().await?;
        let keys: Vec<String> = r.work_items.iter().map(|k| key_of(k).to_string()).collect();
        // accepted, not yet rolled back, in the open release, oldest first
        let accepted = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.proposal.state == 'accepted'
                     AND w.rolled_back == null AND w.proposal.accepted_into == @rel
                   LET session = w.submitted_by != null ? DOCUMENT(w.submitted_by) : null
                   SORT w.proposal.accepted_at
                   RETURN MERGE(w, {agent: session.agent})",
                json!({"@w": WORK_ITEMS, "p": r.project, "rel": release}),
            )
            .await?;
        let is_target = |w: &Value| -> bool {
            if keys.iter().any(|k| w["_key"] == json!(k)) {
                return true;
            }
            match &r.agent {
                Some(a) => {
                    (w["agent"] == json!(a) || w["proposal"]["created_by"] == json!(a))
                        && r.since.as_deref().is_none_or(|s| {
                            w["proposal"]["accepted_at"].as_str().unwrap_or("") >= s
                        })
                }
                None => false,
            }
        };
        let targets: Vec<&Value> = accepted.iter().filter(|w| is_target(w)).collect();
        if targets.is_empty() {
            // named items that are not there to roll back are an error; an agent with no
            // accepted work is simply nothing to do
            if !keys.is_empty() {
                return Err(StoreError::NotFound(format!(
                    "no accepted work to roll back among {keys:?} in the open release (work \
                     already rolled back, not accepted, or in a frozen release cannot be)"
                )));
            }
            return Ok(json!({"rolled_back": false, "mode": mode, "work_items": [],
                             "reverted": [], "removed": [], "flagged": [], "retests": [],
                             "note": "the agent has no accepted work in the open release"}));
        }
        let t0 = targets[0]["proposal"]["accepted_at"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let target_keys: BTreeSet<String> = targets
            .iter()
            .filter_map(|w| w["_key"].as_str().map(str::to_string))
            .collect();
        let tree = ps.tree(Some(&release)).await?;

        // per node the targets changed: the version before the first of them (None = the
        // node was new), the version the last of them left, and the edges before the first
        let mut first_base: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut last_version: BTreeMap<String, String> = BTreeMap::new();
        let mut prior_edges: BTreeMap<String, Option<Vec<Value>>> = BTreeMap::new();
        for w in &targets {
            for (node, pkey, base, is_new) in changed_nodes(w) {
                first_base
                    .entry(node.clone())
                    .or_insert(if is_new { None } else { base });
                prior_edges
                    .entry(node.clone())
                    .or_insert_with(|| w["proposal"]["prior_edges"][&pkey].as_array().cloned());
                if let Some(v) = accepted_version(w, &pkey, &node) {
                    last_version.insert(node, v);
                }
            }
        }
        // work accepted after the first target that is not itself a target: the changes that
        // may depend on the bad work
        let later: Vec<&Value> = accepted
            .iter()
            .filter(|w| {
                !target_keys.contains(w["_key"].as_str().unwrap_or(""))
                    && w["proposal"]["accepted_at"].as_str().unwrap_or("") >= t0.as_str()
            })
            .collect();

        let mut changes = TreeChanges::default();
        let mut reverted: Vec<Value> = Vec::new();
        let mut removed: Vec<String> = Vec::new();
        let mut flagged: BTreeSet<String> = BTreeSet::new();
        let mut also_reverted: Vec<Value> = Vec::new();
        let mut dependent_items: BTreeSet<String> = BTreeSet::new();
        let mut restore_edges: Vec<(String, Vec<Value>)> = Vec::new();
        let put_back = |node: &str,
                        to: &Option<String>,
                        from: Option<&str>,
                        changes: &mut TreeChanges,
                        removed: &mut Vec<String>|
         -> Value {
            changes.leaves.insert(node.to_string(), to.clone());
            if to.is_none() {
                removed.push(node.to_string());
            }
            json!({"node": node, "from": from, "to": to})
        };
        for (node, base) in &first_base {
            let current = tree.version(node);
            if current.is_none() && base.is_none() {
                continue; // a new node that is already gone
            }
            if current == last_version.get(node).map(String::as_str) {
                // still as the bad work left it: back to what it was
                reverted.push(put_back(node, base, current, &mut changes, &mut removed));
                if let Some(Some(edges)) = prior_edges.get(node) {
                    restore_edges.push((node.clone(), edges.clone()));
                }
            } else {
                // someone changed it again on top of the bad work: a dependent change
                let on_top: Vec<String> = later
                    .iter()
                    .filter(|w| changed_nodes(w).iter().any(|(n, ..)| n == node))
                    .filter_map(|w| w["_key"].as_str().map(str::to_string))
                    .collect();
                if revert {
                    also_reverted.push(json!({
                        "node": node, "from": current, "to": base, "work_items": on_top,
                    }));
                    put_back(node, base, current, &mut changes, &mut removed);
                    dependent_items.extend(on_top);
                    if let Some(Some(edges)) = prior_edges.get(node) {
                        restore_edges.push((node.clone(), edges.clone()));
                    }
                } else {
                    flagged.insert(node.clone());
                }
            }
        }

        // downstream: everything that may depend on the affected nodes (H-19)
        let g = ps.code_graph_of(&tree, None).await?;
        let start: BTreeSet<String> = first_base.keys().map(|n| key_of(n).to_string()).collect();
        let mut up: BTreeSet<String> = BTreeSet::new();
        let mut todo: Vec<String> = start.iter().cloned().collect();
        while let Some(k) = todo.pop() {
            if !up.insert(k.clone()) {
                continue;
            }
            for e in g.in_edges(&k) {
                if e.kind.is_build_dependency()
                    || e.kind == kodehub_core::model::CodeEdgeKind::TestedWith
                {
                    todo.push(e.from.clone());
                }
            }
            // the tests of a node depend on it too
            for e in g
                .edges
                .iter()
                .filter(|e| e.from == k && e.kind == kodehub_core::model::CodeEdgeKind::TestedWith)
            {
                todo.push(e.to.clone());
            }
        }
        let dependants: BTreeSet<String> = up
            .iter()
            .filter(|k| !start.contains(*k))
            .map(|k| crate::queries::node_id(&g, k))
            .collect();
        for d in &dependants {
            // a dependant changed after the bad work is a dependent change
            let touching: Vec<&&Value> = later
                .iter()
                .filter(|w| changed_nodes(w).iter().any(|(n, ..)| n == d))
                .collect();
            if revert && !touching.is_empty() {
                let (_, _, base, is_new) = changed_nodes(touching[0])
                    .into_iter()
                    .find(|(n, ..)| n == d)
                    .expect("the item touches the node");
                let to = if is_new { None } else { base };
                let current = tree.version(d);
                let items: Vec<String> = touching
                    .iter()
                    .filter_map(|w| w["_key"].as_str().map(str::to_string))
                    .collect();
                also_reverted
                    .push(json!({"node": d, "from": current, "to": to, "work_items": items}));
                put_back(d, &to, current, &mut changes, &mut removed);
                dependent_items.extend(items);
            } else {
                flagged.insert(d.clone());
            }
        }

        // the tree moves back in one transaction (versions are not touched: they are immutable)
        ps.apply_tree_changes(Some(&release), &changes, &r.by, None)
            .await?;
        // edges follow the versions: a node that is gone takes its edges and its identity
        // with it (so the same name can be created again); a node put back gets the calls it
        // had before, where the accepting change recorded them
        for node in &removed {
            for coll in [
                "calls",
                "depends_on",
                "tested_with",
                "verified_by",
                "contains",
            ] {
                ps.aql(
                    "FOR e IN @@c FILTER e._from == @n OR e._to == @n REMOVE e IN @@c",
                    json!({"@c": coll, "n": node}),
                )
                .await?;
            }
            ps.aql(
                "FOR e IN @@has_version FILTER e._from == @n REMOVE e IN @@has_version",
                json!({"n": node}),
            )
            .await?;
            let _ = ps.db.remove(coll_of(node), key_of(node), None).await;
        }
        for (node, edges) in &restore_edges {
            if removed.contains(node) {
                continue;
            }
            for coll in ["calls", "depends_on"] {
                ps.aql(
                    "FOR e IN @@c FILTER e._from == @n REMOVE e IN @@c",
                    json!({"@c": coll, "n": node}),
                )
                .await?;
            }
            for e in edges {
                let (Some(coll), Some(to)) = (e["collection"].as_str(), e["to"].as_str()) else {
                    continue;
                };
                if removed.iter().any(|x| x == to) || ps.get_node(to).await.is_err() {
                    continue;
                }
                let mut doc =
                    json!({"_key": crate::edge_key(coll, node, to), "_from": node, "_to": to});
                if e["pinned_version"].is_string() {
                    doc["pinned_version"] = e["pinned_version"].clone();
                }
                ps.db.insert_ignore(coll, &doc, None).await?;
            }
        }
        self.trees.lock().unwrap().remove(&release);
        let flagged: Vec<String> = flagged
            .into_iter()
            .filter(|n| !removed.contains(n))
            .collect();

        // the record, then the retests: one per component that holds something affected
        let key = crate::new_key("rb");
        let after = ps.tree(Some(&release)).await?;
        let mut by_component: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let touched_now: Vec<String> = reverted
            .iter()
            .chain(also_reverted.iter())
            .filter_map(|x| x["node"].as_str().map(str::to_string))
            .chain(flagged.iter().cloned())
            .collect();
        for n in &touched_now {
            let home = after
                .ancestors(n)
                .into_iter()
                .chain(tree.ancestors(n))
                .find(|a| a.starts_with("components/"));
            if let Some(c) = home {
                by_component.entry(c).or_default().insert(n.clone());
            }
        }
        let mut retests: Vec<Value> = Vec::new();
        for (component, nodes) in &by_component {
            let w = self
                .enqueue(&NewWorkItem {
                    project: r.project.clone(),
                    agent_type: "test_run".into(),
                    kind: "retest_after_rollback".into(),
                    target: Some(component.clone()),
                    priority: PRIORITY_HIGH,
                    task: json!({"rollback": key, "flagged": nodes, "reason": r.reason}),
                    requested_by: Some(r.by.clone()),
                    title: Some(format!("retest {component} after a rollback")),
                    ..Default::default()
                })
                .await?;
            retests.push(w["_key"].clone());
        }
        let now = now_iso();
        let record = json!({
            "_key": key, "project": r.project, "agent": r.agent, "by": r.by, "at": now,
            "reason": r.reason, "mode": mode, "release": release,
            "work_items": target_keys, "reverted": reverted, "removed": removed,
            "flagged": flagged, "also_reverted": also_reverted,
            "dependent_work_items": dependent_items, "retests": retests,
        });
        self.g_insert(ROLLBACKS, &record).await?;
        let mark = |partial: bool| {
            json!({"rolled_back": {"at": now, "by": r.by, "rollback": key, "reason": r.reason,
                                   "dependent": partial}})
        };
        for k in &target_keys {
            self.g_patch(WORK_ITEMS, k, &mark(false)).await?;
        }
        for k in &dependent_items {
            self.g_patch(WORK_ITEMS, k, &mark(true)).await?;
        }
        self.audit(
            None,
            Some(&r.project),
            "rollback",
            200,
            json!({"rollback": key, "by": r.by, "agent": r.agent, "mode": mode,
                   "work_items": target_keys, "reverted": reverted.len(),
                   "also_reverted": also_reverted.len(), "flagged": flagged.len(),
                   "retests": retests.len(), "reason": r.reason}),
        )
        .await?;
        if let Err(e) = ps.refresh_release_document(&release).await {
            tracing::warn!("rollback {key}: release document not updated: {e}");
        }
        let mut out = record;
        out["rolled_back"] = json!(true);
        Ok(out)
    }

    /// Rollbacks of a project, newest first.
    pub async fn list_rollbacks(&self, project: &str) -> Result<Vec<Value>> {
        self.g_aql(
            "FOR r IN @@r FILTER r.project == @p SORT r.at DESC LIMIT 200
               RETURN UNSET(r, '_rev', '_id')",
            json!({"@r": ROLLBACKS, "p": project}),
        )
        .await
    }
}
