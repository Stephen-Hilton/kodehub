//! The timeline (D-186): the project as it was at any point in time, and putting back what it held.
//!
//! Every version in a release's tree is immutable; the one thing a change overwrites is what
//! the open release's root points at. So each change saves that, in the same transaction, as a
//! **moment** (`moments`): the root's context versions, when, by whom and what changed. The
//! project at time T is the tree under the newest moment at or before T.
//!
//! This does not decide what belongs to a release: that stays the release's own tree (hard rule
//! 1). A moment is a record of where the root pointed.
//!
//! A project written before moments existed gets them once, worked out from when its context
//! versions were written (`approximate`), and one exact moment for the tree it has now.
//!
//! Design nodes that were only planned are in no tree: they are read from their own creation
//! and expiry times.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::queue::{NewWorkItem, PRIORITY_HIGH, WORK_ITEMS};
use crate::tree::{TreeChanges, TreeIndex, C4_LEVELS, LEAF_LEVELS};
use crate::{key_of, Result, Store, StoreError};

pub const MOMENTS: &str = "moments";

/// The most moments the timeline lists (the newest); every one stays reachable by its time.
pub const LISTED: usize = 3000;

/// Context versions written this close together came from one change (backfill only).
const SAME_CHANGE_MS: i64 = 1500;

/// The parts of a design node that its versions hold (`c4::c4_definition`).
const DEFINITION: [&str; 8] = [
    "title",
    "name",
    "description",
    "technology",
    "tags",
    "attributes",
    "interface",
    "container_spec",
];

/// The project at a point in time.
#[derive(Debug, Clone)]
pub struct Past {
    /// The time asked for, in the stored form (UTC, milliseconds).
    pub at: String,
    /// The change that led to it; none before the project's first.
    pub moment: Option<Value>,
    pub tree: Arc<TreeIndex>,
}

fn coll_of(id: &str) -> &str {
    id.split_once('/').map(|x| x.0).unwrap_or_default()
}

/// A time in the stored form, or `None` when the text is not a time (a release id, say).
pub fn as_time(at: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(at).ok().map(|t| {
        t.with_timezone(&chrono::Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    })
}

fn millis(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|t| t.timestamp_millis())
        .unwrap_or(0)
}

/// "a, b, c and 4 more".
fn listed(names: &[String], total: usize) -> String {
    let shown = names.join(", ");
    match total.saturating_sub(names.len()) {
        0 => shown,
        n => format!("{shown} and {n} more"),
    }
}

impl Store {
    pub(crate) fn moment_doc(
        &self,
        release: &str,
        rev: i64,
        roots: &[String],
        by: &str,
        hotfix: bool,
    ) -> Value {
        json!({
            "_key": format!("{}-{rev:08}", key_of(release)), "release": release, "rev": rev,
            "roots": roots, "at": now_iso(), "by": by, "hotfix": hotfix, "kind": "change",
        })
    }

    /// What a change did, in words, from the nodes it touched.
    pub(crate) async fn change_note(
        &self,
        before: &TreeIndex,
        ch: &TreeChanges,
        parent_of: &BTreeMap<String, Option<String>>,
        trx: &str,
    ) -> Result<String> {
        let mut groups: [(&str, Vec<String>); 4] = [
            ("Added", vec![]),
            ("Changed", vec![]),
            ("Moved", vec![]),
            ("Removed", vec![]),
        ];
        for n in &ch.removed {
            groups[3].1.push(n.clone());
        }
        let changed = ch
            .leaves
            .iter()
            .map(|(n, v)| (n, v.is_some()))
            .chain(ch.defs.keys().map(|n| (n, true)));
        for (n, stays) in changed {
            let g = if !stays {
                3
            } else if before.version(n).is_none() {
                0
            } else if parent_of
                .get(n)
                .is_some_and(|p| p.as_ref() != before.parent.get(n))
            {
                2
            } else {
                1
            };
            groups[g].1.push(n.clone());
        }
        let mut parts = Vec::new();
        for (verb, ids) in groups.iter().filter(|(_, ids)| !ids.is_empty()) {
            let names: Vec<String> = self
                .db
                .aql(
                    "FOR id IN @ids LET d = DOCUMENT(id)
                       RETURN d.display_name || d.title || d.name || PARSE_IDENTIFIER(id).key",
                    json!({"ids": ids.iter().take(3).collect::<Vec<_>>()}),
                    Some(trx),
                )
                .await?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            parts.push(format!("{verb} {}", listed(&names, ids.len())));
        }
        Ok(parts.join("; "))
    }

    /// Give a project written before moments existed its past, once. Nothing to do for any
    /// other: a project's first release writes its first moment.
    pub async fn ensure_moments(&self) -> Result<()> {
        let have = self
            .aql("FOR m IN @@moments LIMIT 1 RETURN 1", json!({}))
            .await?;
        if !have.is_empty() {
            return Ok(());
        }
        let mut releases = self
            .aql(
                "FOR r IN @@releases FILTER r.hotfix_of == null SORT r.created_at, r.number RETURN r",
                json!({}),
            )
            .await?;
        let Some(head) = releases.last().cloned() else {
            return Ok(());
        };
        // each version of a context, when it was written, and when a context was expired
        let mut steps: Vec<(String, String, Option<String>, String)> = Vec::new();
        for r in self
            .aql(
                "FOR v IN @@context_versions FILTER v.created_at != null
                   RETURN {at: v.created_at, node: v.node, version: v._id, by: v.created_by}",
                json!({}),
            )
            .await?
            .into_iter()
            .chain(
                self.aql(
                    "FOR c IN @@contexts FILTER c.expired_at != null
                       RETURN {at: c.expired_at, node: c._id, version: null, by: c.expired_by}",
                    json!({}),
                )
                .await?,
            )
        {
            let s = |k: &str| r[k].as_str().map(str::to_string);
            if let (Some(at), Some(node)) = (s("at"), s("node")) {
                let by = s("by").unwrap_or_else(|| "kodehub".into());
                steps.push((at, node, s("version"), by));
            }
        }
        steps.sort();
        let mut docs: Vec<Value> = Vec::new();
        let mut now: BTreeMap<String, String> = BTreeMap::new();
        for (i, (at, node, version, by)) in steps.iter().enumerate() {
            match version {
                Some(v) => now.insert(node.clone(), v.clone()),
                None => now.remove(node),
            };
            // the last of the steps that belong to one change carries the moment
            if steps
                .get(i + 1)
                .is_some_and(|n| millis(&n.0) - millis(at) < SAME_CHANGE_MS)
            {
                continue;
            }
            let release = releases
                .iter()
                .rev()
                .find(|r| r["created_at"].as_str().is_some_and(|c| c <= at.as_str()))
                .unwrap_or(&releases[0]);
            let id = release["_id"].as_str().unwrap_or_default();
            let mut m = self.moment_doc(id, 0, &[], by, false);
            m["_key"] = json!(format!("{}-past-{i:08}", key_of(id)));
            m["at"] = json!(at);
            m["roots"] = json!(now.values().collect::<Vec<_>>());
            m["approximate"] = json!(true);
            m["note"] = json!("A change to the design or code");
            docs.push(m);
        }
        // the tree as it stands, exactly: from here on every change is saved
        let id = head["_id"].as_str().unwrap_or_default().to_string();
        let roots: Vec<String> = self
            .aql(
                "FOR e IN @@contains FILTER e._from == @r RETURN e._to",
                json!({"r": id}),
            )
            .await?
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let mut m = self.moment_doc(&id, 0, &roots, "kodehub", false);
        m["_key"] = json!(format!("{}-start", key_of(&id)));
        m["kind"] = json!("start");
        m["note"] = json!("Exact history starts here");
        docs.push(m);
        releases.clear();
        self.db.insert_many_ignore(MOMENTS, &docs, None).await
    }

    /// The project as it was at `at` (RFC 3339). Before its first change it is empty.
    pub async fn tree_at(&self, at: &str) -> Result<Past> {
        let at = as_time(at).ok_or_else(|| StoreError::Invalid(format!("`{at}` is not a time")))?;
        self.ensure_moments().await?;
        let project_node = self.project_node()?;
        let moment = self
            .aql(
                "FOR m IN @@moments FILTER m.at <= @at AND m.hotfix != true
                   SORT m.at DESC, m._key DESC LIMIT 1 RETURN m",
                json!({"at": at}),
            )
            .await?
            .into_iter()
            .next();
        let tree = match &moment {
            None => TreeIndex::default(),
            Some(m) => {
                let id = m["_id"].as_str().unwrap_or_default().to_string();
                // what was deleted since is gone from the past too: its versions are not there
                let rows = self
                    .aql(
                        "FOR r IN @roots FILTER DOCUMENT(r) != null
                           FOR v, e IN 0..7 OUTBOUND r @@contains
                             FILTER v != null
                             RETURN {id: v._id, node: v.node, hash: v.content_hash,
                                     parent: e == null ? @m : e._from}",
                        json!({"roots": m["roots"], "m": id}),
                    )
                    .await?;
                TreeIndex::from_rows(&rows, &id, &project_node, 0, String::new())
            }
        };
        Ok(Past {
            at,
            moment,
            tree: Arc::new(tree),
        })
    }

    /// Design nodes that were planned, and in no release yet, at a time.
    pub async fn planned_at(&self, past: &Past) -> Result<BTreeSet<String>> {
        let mut out = BTreeSet::new();
        for c in C4_LEVELS {
            let rows = self
                .aql(
                    &format!(
                        "FOR n IN @@{c} FILTER n.created_at <= @at
                           FILTER n.expired_at == null OR n.expired_at > @at
                           LET first = MIN(FOR e IN @@has_version FILTER e._from == n._id
                                             RETURN e.created_at)
                           FILTER first == null OR first > @at
                           RETURN n._id"
                    ),
                    json!({"at": past.at}),
                )
                .await?;
            out.extend(
                rows.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .filter(|n| past.tree.version(n).is_none()),
            );
        }
        Ok(out)
    }

    /// The saved moments, oldest first, and what happened to nodes that were only planned.
    pub async fn list_moments(&self) -> Result<Vec<Value>> {
        self.ensure_moments().await?;
        let mut rows = self
            .aql(
                "FOR m IN @@moments FILTER m.hotfix != true
                   SORT m.at DESC, m._key DESC LIMIT @n
                   RETURN {id: m._id, at: m.at, by: m.by, release: m.release, note: m.note,
                           kind: m.kind, work_item: m.work_item, approximate: m.approximate == true}",
                json!({"n": LISTED}),
            )
            .await?;
        for c in C4_LEVELS {
            rows.extend(
                self.aql(
                    &format!(
                        "FOR n IN @@{c}
                           FILTER LENGTH(FOR e IN @@has_version FILTER e._from == n._id LIMIT 1 RETURN 1) == 0
                           LET name = n.display_name || n.title || n.name || n._key
                           FOR x IN [{{at: n.created_at, verb: 'Planned', by: n.created_by}},
                                     {{at: n.expired_at, verb: 'Expired', by: n.expired_by}}]
                             FILTER x.at != null
                             RETURN {{id: CONCAT(n._id, ':', x.verb), at: x.at, by: x.by, kind: 'design',
                                      note: CONCAT(x.verb, ' ', name), approximate: false}}"
                    ),
                    json!({}),
                )
                .await?,
            );
        }
        rows.sort_by(|a, b| {
            let k = |v: &Value| v["at"].as_str().unwrap_or_default().to_string();
            k(a).cmp(&k(b))
        });
        Ok(rows)
    }

    /// Put a node back as it was at `at`: see [`Store::restore_from`]. A design node that was
    /// only planned then comes back from its expiry.
    pub async fn restore_at(
        &self,
        id: &str,
        at: &str,
        until: Option<&str>,
        by: &str,
    ) -> Result<Value> {
        let id = self.db.qid(id)?;
        let past = self.tree_at(at).await?;
        if past.tree.version(&id).is_some() {
            return self
                .restore_from(&id, &past.tree, &past.at, until, by)
                .await;
        }
        let doc = self.get_node(&id).await?;
        if doc["expired_at"].is_string() && self.planned_at(&past).await?.contains(&id) {
            self.clear_expiry(&id, &[]).await?;
            if let Some(t) = until.filter(|t| !t.is_empty()) {
                self.expire_node(&id, Some(t), by).await?;
            }
            return Ok(json!({"id": id, "restored": 1, "retests": []}));
        }
        Err(StoreError::Invalid(format!(
            "{} was not there at {}",
            crate::lifecycle::display_name(&doc),
            past.at
        )))
    }

    /// Put a node, and everything it held in `old`, back into the open release as it was there:
    /// content, definition and place. This is a new change made now; history stays as it is.
    /// What was added to it since stays (nothing is lost by restoring), what was deleted for good
    /// stays gone, and code whose version changed is queued for a test run, as after a rollback.
    pub async fn restore_from(
        &self,
        id: &str,
        old: &TreeIndex,
        when: &str,
        until: Option<&str>,
        by: &str,
    ) -> Result<Value> {
        let id = self.db.qid(id)?;
        if !C4_LEVELS.contains(&coll_of(&id)) && !LEAF_LEVELS.contains(&coll_of(&id)) {
            return Err(StoreError::Invalid(format!("{id} cannot be restored")));
        }
        let doc = self.get_node(&id).await?;
        let name = crate::lifecycle::display_name(&doc);
        if old.version(&id).is_none() {
            return Err(StoreError::Invalid(format!("{name} is not in {when}")));
        }
        let release = self.current_release().await?;
        let cur = self.tree(Some(&release)).await?;
        let project_node = self.project_node()?;
        let mut wanted = vec![id.clone()];
        wanted.extend(old.descendants(&id));
        let docs: BTreeMap<String, Value> = self
            .aql(
                "FOR n IN @ids LET d = DOCUMENT(n) FILTER d != null RETURN d",
                json!({"ids": wanted}),
            )
            .await?
            .into_iter()
            .filter_map(|d| Some((d["_id"].as_str()?.to_string(), d)))
            .collect();
        let nodes: Vec<String> = wanted
            .into_iter()
            .filter(|n| docs.contains_key(n))
            .collect();
        let mut ch = TreeChanges {
            note: Some(format!("Restored {name}")),
            ..Default::default()
        };
        let mut placed: BTreeMap<String, String> = BTreeMap::new();
        let mut edges: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut replaced = serde_json::Map::new();
        let mut retest: BTreeSet<String> = BTreeSet::new();
        for n in &nodes {
            let was = old.version(n).unwrap_or_default().to_string();
            let mut parent = old.parent.get(n).cloned().unwrap_or(project_node.clone());
            let there = parent == project_node
                || cur.version(&parent).is_some()
                || (*n != id && docs.contains_key(&parent));
            if !there {
                // its old box is gone: it stays where it is now, or comes back unplaced
                parent = cur.parent.get(n).cloned().unwrap_or(project_node.clone());
            }
            let now = cur.version(n);
            let same_place = cur.parent.get(n) == Some(&parent);
            placed.insert(n.clone(), parent.clone());
            if C4_LEVELS.contains(&coll_of(n)) {
                // a definition is compared by its own content: its version also covers its children
                let same = now.is_some_and(|v| {
                    cur.content_hash.contains_key(v)
                        && cur.content_hash.get(v) == old.content_hash.get(&was)
                });
                if same && same_place {
                    continue;
                }
                let def = self.get_node(&was).await?["definition"].clone();
                ch.defs.insert(n.clone(), def);
            } else {
                if now == Some(was.as_str()) && same_place {
                    continue;
                }
                if let Some(v) = now.filter(|v| *v != was) {
                    retest.insert(n.clone());
                    // the calls belong to the version: these go with the one replaced, and the
                    // ones it had come back where they are known
                    let mine = self.calls_of(n).await?;
                    replaced.insert(
                        crate::arango::local_key(key_of(n)).to_string(),
                        json!({"version": v, "edges": mine}),
                    );
                    if let Some(e) = self.calls_of_version(n, &was).await? {
                        edges.insert(n.clone(), e);
                    }
                }
                ch.leaves.insert(n.clone(), Some(was));
            }
            ch.parents.insert(n.clone(), parent);
        }
        let restored = ch.leaves.len() + ch.defs.len();
        if restored > 0 {
            let t = self
                .apply_tree_changes(Some(&release), &ch, by, None)
                .await?;
            if !replaced.is_empty() {
                let key = format!("{}-{:08}", key_of(&release), t.rev);
                self.db
                    .patch(MOMENTS, &key, &json!({"replaced": replaced}), None)
                    .await?;
            }
        }
        // the identity nodes follow: their place, and what the design shows of them
        for n in &nodes {
            let parent = &placed[n];
            if self.identity_parent(n, None).await?.as_ref() != Some(parent) {
                self.aql(
                    "FOR e IN @@contains FILTER e._to == @n
                       AND PARSE_IDENTIFIER(e._from).collection IN ['projects', 'contexts', 'containers', 'components']
                       REMOVE e IN @@contains",
                    json!({"n": n}),
                )
                .await?;
                self.insert_edge("contains", parent, n, json!({})).await?;
                self.link_moved(n, parent).await?;
            }
            if let Some(def) = ch.defs.get(n) {
                let mut patch = serde_json::Map::new();
                for k in DEFINITION {
                    if docs[n][k] != def[k] {
                        patch.insert(k.into(), def[k].clone());
                    }
                }
                if !patch.is_empty() {
                    self.db
                        .patch(coll_of(n), key_of(n), &Value::Object(patch), None)
                        .await?;
                }
            }
        }
        for (n, list) in &edges {
            self.put_calls(n, list).await?;
        }
        self.clear_expiry(&id, &nodes).await?;
        if let Some(t) = until.filter(|t| !t.is_empty()) {
            self.expire_node(&id, Some(t), by).await?;
        }
        let retests = self.retest_restored(&retest, &name, by).await?;
        Ok(json!({"id": id, "restored": restored, "retests": retests}))
    }

    /// A node is live again: it, what went with it, and `nodes` are no longer expired.
    pub(crate) async fn clear_expiry(&self, id: &str, nodes: &[String]) -> Result<()> {
        for c in crate::lifecycle::LIFECYCLE_COLLECTIONS {
            self.aql(
                &format!(
                    "FOR x IN @@{c} FILTER x._id == @id OR x._id IN @nodes OR x.expired_with == @id
                       UPDATE x WITH {{expired_at: null, expired_by: null, expired_release: null,
                                       expired_with: null,
                                       expires_at: x._id == @id ? null : x.expires_at}}
                         IN @@{c} OPTIONS {{keepNull: false}}"
                ),
                json!({"id": id, "nodes": nodes}),
            )
            .await?;
        }
        // a test put back runs again (it left when a person retired it: D-178)
        self.aql(
            "FOR x IN @@tests FILTER x._id IN @nodes AND x.retired_at != null
               UPDATE x WITH {retired_at: null, lifecycle: null} IN @@tests OPTIONS {keepNull: false}",
            json!({"nodes": nodes}),
        )
        .await?;
        Ok(())
    }

    /// What a code or test node calls and depends on now.
    async fn calls_of(&self, node: &str) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        for coll in ["calls", "depends_on"] {
            out.extend(
                self.aql(
                    "FOR e IN @@c FILTER e._from == @n
                       RETURN {collection: @name, to: e._to, pinned_version: e.pinned_version}",
                    json!({"@c": coll, "n": node, "name": coll}),
                )
                .await?,
            );
        }
        Ok(out)
    }

    /// What a version of a node called, as saved when that version was replaced (by accepted
    /// work, or by an earlier restore). `None` when nobody saved it: the calls then stay.
    async fn calls_of_version(&self, node: &str, version: &str) -> Result<Option<Vec<Value>>> {
        let key = key_of(node);
        let mut found: Vec<Value> = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.proposal.state == 'accepted'
                   LET edges = w.proposal.prior_edges[@k]
                   FILTER edges != null AND w.proposal.proposals[@k].base_version == @v
                   SORT w.proposal.accepted_at DESC LIMIT 1
                   RETURN {at: w.proposal.accepted_at, edges: edges}",
                json!({"@w": WORK_ITEMS, "p": self.db.require_project()?, "k": key, "v": version}),
            )
            .await?;
        found.extend(
            self.aql(
                "FOR m IN @@moments FILTER m.replaced[@k].version == @v
                   SORT m.at DESC LIMIT 1 RETURN {at: m.at, edges: m.replaced[@k].edges}",
                json!({"k": crate::arango::local_key(key), "v": version}),
            )
            .await?,
        );
        found.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
        Ok(found
            .into_iter()
            .next()
            .and_then(|f| f["edges"].as_array().cloned()))
    }

    /// Replace what a node calls and depends on.
    async fn put_calls(&self, node: &str, edges: &[Value]) -> Result<()> {
        for coll in ["calls", "depends_on"] {
            self.aql(
                "FOR e IN @@c FILTER e._from == @n REMOVE e IN @@c",
                json!({"@c": coll, "n": node}),
            )
            .await?;
        }
        for e in edges {
            let (Some(coll), Some(to)) = (e["collection"].as_str(), e["to"].as_str()) else {
                continue;
            };
            if self.get_node(to).await.is_err() {
                continue;
            }
            let mut doc =
                json!({"_key": crate::edge_key(coll, node, to), "_from": node, "_to": to});
            if e["pinned_version"].is_string() {
                doc["pinned_version"] = e["pinned_version"].clone();
            }
            self.db.insert_ignore(coll, &doc, None).await?;
        }
        Ok(())
    }

    /// One test run for each component whose code went back to another version.
    async fn retest_restored(
        &self,
        nodes: &BTreeSet<String>,
        name: &str,
        by: &str,
    ) -> Result<Vec<Value>> {
        if nodes.is_empty() {
            return Ok(vec![]);
        }
        let tree = self.tree(None).await?;
        let mut homes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for n in nodes {
            if let Some(c) = tree
                .ancestors(n)
                .into_iter()
                .find(|a| a.starts_with("components/"))
            {
                homes.entry(c).or_default().push(n.clone());
            }
        }
        let mut out = Vec::new();
        for (component, nodes) in homes {
            let w = self
                .enqueue(&NewWorkItem {
                    project: self.db.require_project()?,
                    agent_type: "test_run".into(),
                    kind: "retest_after_restore".into(),
                    target: Some(component),
                    priority: PRIORITY_HIGH,
                    task: json!({"flagged": nodes, "reason": format!("{name} was restored from the timeline")}),
                    requested_by: Some(by.to_string()),
                    title: Some(format!("retest after restoring {name}")),
                    ..Default::default()
                })
                .await?;
            out.push(w["_key"].clone());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_told_from_release_ids_and_stored_alike() {
        assert_eq!(
            as_time("2026-12-26T17:09:56-08:00").as_deref(),
            Some("2026-12-27T01:09:56.000Z")
        );
        assert_eq!(as_time("releases/shop.r1"), None);
        assert_eq!(as_time("r3"), None);
    }

    #[test]
    fn a_long_list_is_cut() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(listed(&n(&["a", "b"]), 2), "a, b");
        assert_eq!(listed(&n(&["a", "b", "c"]), 7), "a, b, c and 4 more");
    }
}
