//! Expiring and deleting Design graph nodes (UI review 18.3, D-182).
//!
//! **Expire** ends a node's life without losing its history: the node and everything beneath
//! it leave the open release, and earlier releases keep them. The node records when (and, for
//! what went with it, which node took it along). An expiry can be set for later: it takes effect
//! the first time the graph is read after that moment. Expiring is undone from a release in
//! which the node still lived: its subtree goes back into the open release as it was there.
//!
//! **Delete** is for a node created by mistake that has no value to the record: the node, its
//! versions and every edge touching them are removed for good. Only a node without children
//! (delete them first, one at a time) and found in no frozen release can be deleted; it is
//! taken out of every open release that holds it.

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::tree::{version_collection, TreeChanges, TreeIndex};
use crate::{key_of, Result, Store, StoreError};

/// The nodes that can be expired or deleted here (tests are retired: D-178).
pub const LIFECYCLE_COLLECTIONS: [&str; 4] = ["contexts", "containers", "components", "code"];
const C4: [&str; 3] = ["contexts", "containers", "components"];

/** The C4 parent a node belongs in (D-183): code in a component, a component in a container, a
 *  container in a context, a context in the project. */
pub fn natural_parent(coll: &str) -> Option<&'static str> {
    Some(match coll {
        "code" => "components",
        "components" => "containers",
        "containers" => "contexts",
        _ => return None,
    })
}

/// Nodes in a release that sit outside their C4 parent (directly under the project, below the
/// context level): they are shown as misplaced, left out of scheduled test runs, and block a
/// release from going out (D-183). Tests may hang at any level and are never misplaced.
pub fn misplaced(tree: &TreeIndex, project_node: &str) -> Vec<String> {
    let mut v: Vec<String> = tree
        .parent
        .iter()
        .filter(|(n, p)| *p == project_node && natural_parent(coll_of(n)).is_some())
        .map(|(n, _)| n.clone())
        .collect();
    v.sort();
    v
}

fn coll_of(id: &str) -> &str {
    id.split_once('/').map(|x| x.0).unwrap_or_default()
}

/// The name a person sees, which they type to confirm a delete.
pub fn display_name(doc: &Value) -> String {
    doc["display_name"]
        .as_str()
        .or(doc["title"].as_str())
        .or(doc["name"].as_str())
        .unwrap_or_else(|| doc["_key"].as_str().unwrap_or_default())
        .to_string()
}

impl Store {
    fn lifecycle_node(&self, id: &str) -> Result<String> {
        let id = self.db.qid(id)?;
        if !LIFECYCLE_COLLECTIONS.contains(&coll_of(&id)) {
            return Err(StoreError::Invalid(format!(
                "{id}: only contexts, containers, components and code are expired or deleted here"
            )));
        }
        Ok(id)
    }

    /// Expire a node now, or at `at` (an RFC 3339 time) when that is still ahead.
    pub async fn expire_node(&self, id: &str, at: Option<&str>, by: &str) -> Result<Value> {
        let id = self.lifecycle_node(id)?;
        let doc = self.get_node(&id).await?;
        self.refuse_linked(&id).await?;
        if doc["expired_at"].is_string() {
            return Err(StoreError::Invalid(format!(
                "{} is already expired",
                display_name(&doc)
            )));
        }
        if let Some(t) = at.filter(|t| !t.is_empty()) {
            let when = chrono::DateTime::parse_from_rfc3339(t)
                .map_err(|_| StoreError::Invalid(format!("`{t}` is not a time")))?
                .with_timezone(&chrono::Utc);
            if when > chrono::Utc::now() {
                let when = when.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                self.db
                    .patch(
                        coll_of(&id),
                        key_of(&id),
                        &json!({"expires_at": when, "expires_by": by }),
                        None,
                    )
                    .await?;
                return Ok(json!({"id": id, "expires_at": when}));
            }
        }
        self.expire_now(&id, by).await
    }

    async fn expire_now(&self, id: &str, by: &str) -> Result<Value> {
        let release = self.current_release().await?;
        let tree = self.tree(Some(&release)).await?;
        let under = tree.descendants(id);
        let now = now_iso();
        self.db
            .patch(
                coll_of(id),
                key_of(id),
                &json!({"expired_at": now, "expired_by": by, "expires_at": null,
                        "expired_release": release }),
                None,
            )
            .await?;
        if tree.version(id).is_some() {
            let mut ch = TreeChanges::default();
            if C4.contains(&coll_of(id)) {
                ch.removed.insert(id.to_string());
            } else {
                ch.leaves.insert(id.to_string(), None);
            }
            self.apply_tree_changes(Some(&release), &ch, by, None)
                .await?;
        }
        for d in under
            .iter()
            .filter(|d| LIFECYCLE_COLLECTIONS.contains(&coll_of(d)))
        {
            self.db
                .patch(coll_of(d), key_of(d), &json!({"expired_with": id }), None)
                .await?;
        }
        Ok(json!({"id": id, "expired_at": now, "with": under.len()}))
    }

    /// Expiries whose time has come take effect (read paths call this; it is cheap when none are due).
    pub async fn apply_due_expiries(&self) -> Result<usize> {
        let due = self
            .aql(
                "FOR n IN UNION(
                    (FOR x IN @@contexts FILTER x.expires_at != null AND x.expired_at == null RETURN x),
                    (FOR x IN @@containers FILTER x.expires_at != null AND x.expired_at == null RETURN x),
                    (FOR x IN @@components FILTER x.expires_at != null AND x.expired_at == null RETURN x),
                    (FOR x IN @@code FILTER x.expires_at != null AND x.expired_at == null RETURN x))
                   FILTER n.expires_at <= @now
                   RETURN {id: n._id, by: n.expires_by}",
                json!({"now": now_iso()}),
            )
            .await?;
        for d in &due {
            let id = d["id"].as_str().unwrap_or_default();
            self.expire_now(id, d["by"].as_str().unwrap_or("schedule"))
                .await?;
        }
        Ok(due.len())
    }

    /// Undo an expiry (or change one that is set for later). For an expired node, `from` names a
    /// release in which it lived: its subtree goes back into the open release as it was there.
    /// `until` sets a new expiry time (`None` leaves none).
    pub async fn unexpire_node(
        &self,
        id: &str,
        from: Option<&str>,
        until: Option<&str>,
        by: &str,
    ) -> Result<Value> {
        let id = self.lifecycle_node(id)?;
        let doc = self.get_node(&id).await?;
        let later = until.filter(|t| !t.is_empty());
        if !doc["expired_at"].is_string() && from.is_none() {
            // not expired yet: change or clear the time set for later
            if let Some(t) = later {
                return self.expire_node(&id, Some(t), by).await;
            }
            self.db
                .patch(
                    coll_of(&id),
                    key_of(&id),
                    &json!({"expires_at": null, "expires_by": null }),
                    None,
                )
                .await?;
            return Ok(json!({"id": id, "expires_at": null}));
        }
        let release = self.current_release().await?;
        let cur = self.tree(Some(&release)).await?;
        let mut restored = 0usize;
        if cur.version(&id).is_none() {
            let from = from.ok_or_else(|| {
                StoreError::Invalid(
                    "say which release it lived in: move back in time to it first".into(),
                )
            })?;
            let old = self.tree(Some(from)).await?;
            if old.version(&id).is_none() {
                return Err(StoreError::Invalid(format!(
                    "{} is not in release {from}",
                    display_name(&doc)
                )));
            }
            let project_node = self.project_node()?;
            let mut ch = TreeChanges::default();
            let mut nodes = vec![id.clone()];
            nodes.extend(old.descendants(&id));
            for n in &nodes {
                let mut parent = old.parent.get(n).cloned().unwrap_or(project_node.clone());
                // its old parent is gone from the open release: it comes back unplaced
                if *n == id && parent != project_node && cur.version(&parent).is_none() {
                    parent = project_node.clone();
                }
                ch.parents.insert(n.clone(), parent);
                let v = old.version(n).unwrap_or_default().to_string();
                if C4.contains(&coll_of(n)) {
                    let vcoll = version_collection(coll_of(n)).unwrap_or_default();
                    let vdoc = self.db.get(vcoll, key_of(&v), None).await?;
                    ch.defs.insert(n.clone(), vdoc["definition"].clone());
                } else {
                    ch.leaves.insert(n.clone(), Some(v));
                }
            }
            restored = nodes.len();
            self.apply_tree_changes(Some(&release), &ch, by, None)
                .await?;
        }
        self.db
            .patch(
                coll_of(&id),
                key_of(&id),
                &json!({"expired_at": null, "expired_by": null, "expired_release": null,
                        "expires_at": null }),
                None,
            )
            .await?;
        // what went with it comes back with it
        for c in LIFECYCLE_COLLECTIONS {
            self.aql(
                &format!(
                    "FOR x IN @@{c} FILTER x.expired_with == @id
                       UPDATE x WITH {{expired_with: null}} IN @@{c}"
                ),
                json!({"id": id}),
            )
            .await?;
        }
        if let Some(t) = later {
            self.expire_node(&id, Some(t), by).await?;
        }
        Ok(json!({"id": id, "restored": restored}))
    }

    /// A node that may be deleted: what may be expired, and tests (made by mistake, or copied
    /// from a template and not wanted).
    fn deletable_node(&self, id: &str) -> Result<String> {
        let q = self.db.qid(id)?;
        if coll_of(&q) == "tests" {
            return Ok(q);
        }
        self.lifecycle_node(id)
    }

    /// Why a node cannot be deleted, or `None` when it can.
    pub async fn delete_blocker(&self, id: &str) -> Result<Option<String>> {
        let id = self.deletable_node(id)?;
        let cur = self.tree(None).await?;
        let kids = cur.child_nodes(&id).len();
        let planned = self
            .aql(
                "FOR e IN @@contains FILTER e._from == @n
                   AND PARSE_IDENTIFIER(e._to).collection IN ['contexts', 'containers', 'components', 'code', 'tests']
                   RETURN DISTINCT e._to",
                json!({"n": id}),
            )
            .await?
            .len();
        let n = kids.max(planned);
        if n > 0 {
            return Ok(Some(format!(
                "it holds {n} node{}: delete those first, one at a time",
                if n == 1 { "" } else { "s" }
            )));
        }
        for r in self.list_releases().await? {
            if r["state"] == "open" {
                continue;
            }
            let rid = r["_id"].as_str().unwrap_or_default();
            if self.tree(Some(rid)).await?.version(&id).is_some() {
                return Ok(Some(format!(
                    "release {} holds it and is {}: expire it instead",
                    r["label"].as_str().or(r["name"].as_str()).unwrap_or(rid),
                    r["state"].as_str().unwrap_or("closed")
                )));
            }
        }
        Ok(None)
    }

    /// Delete a node for good (see the module docs). The caller checks who may.
    pub async fn delete_node(&self, id: &str, by: &str) -> Result<Value> {
        let id = self.deletable_node(id)?;
        let doc = self.get_node(&id).await?;
        self.refuse_linked(&id).await?;
        if let Some(why) = self.delete_blocker(&id).await? {
            return Err(StoreError::Invalid(format!(
                "{} cannot be deleted: {why}",
                display_name(&doc)
            )));
        }
        // out of every open release that holds it
        for r in self.list_releases().await? {
            if r["state"] != "open" {
                continue;
            }
            let rid = r["_id"].as_str().unwrap_or_default().to_string();
            if self.tree(Some(&rid)).await?.version(&id).is_some() {
                let mut ch = TreeChanges::default();
                if C4.contains(&coll_of(&id)) {
                    ch.removed.insert(id.clone());
                } else {
                    ch.leaves.insert(id.clone(), None);
                }
                self.apply_tree_changes(Some(&rid), &ch, by, None).await?;
            }
        }
        self.purge_node(&id).await
    }

    /// Remove a node that no release holds any more: its versions, every edge touching them,
    /// and the node.
    pub(crate) async fn purge_node(&self, id: &str) -> Result<Value> {
        let id = id.to_string();
        let versions: Vec<String> = self
            .aql(
                "FOR e IN @@has_version FILTER e._from == @n RETURN e._to",
                json!({"n": id}),
            )
            .await?
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let mut gone = vec![id.clone()];
        gone.extend(versions.iter().cloned());
        let o = kodehub_core::ontology::ontology();
        let mut edges = 0usize;
        for e in o
            .edges
            .iter()
            .filter(|e| e.scope == kodehub_core::ontology::Scope::Project)
        {
            let c = &e.name;
            edges += self
                .aql(
                    &format!(
                        "FOR e IN @@{c} FILTER e._from IN @ids OR e._to IN @ids
                           REMOVE e IN @@{c} RETURN 1"
                    ),
                    json!({"ids": gone}),
                )
                .await?
                .len();
        }
        for v in &versions {
            let _ = self.db.remove(coll_of(v), key_of(v), None).await;
        }
        self.db.remove(coll_of(&id), key_of(&id), None).await?;
        Ok(json!({"deleted": id, "versions": versions.len(), "edges": edges}))
    }

    /// Move a node to another parent (D-183): `None` takes it out of every box, to sit under the
    /// project (misplaced until placed). A new parent must be of its natural C4 level.
    pub async fn move_node(&self, id: &str, parent: Option<&str>, by: &str) -> Result<Value> {
        let id = self.lifecycle_node(id)?;
        let coll = coll_of(&id).to_string();
        let project_node = self.project_node()?;
        let target = match parent.filter(|p| !p.is_empty() && !p.starts_with("projects/")) {
            Some(p) => {
                let p = self.db.qid(p)?;
                if Some(coll_of(&p)) != natural_parent(&coll) {
                    return Err(StoreError::Invalid(format!(
                        "{} goes into a {}, not {p}",
                        coll.trim_end_matches('s'),
                        natural_parent(&coll)
                            .unwrap_or("project")
                            .trim_end_matches('s')
                    )));
                }
                self.get_node(&p).await?;
                p
            }
            None if coll == "contexts" => {
                return Err(StoreError::Invalid(
                    "a context always sits in the project".into(),
                ))
            }
            None => project_node.clone(),
        };
        let release = self.current_release().await?;
        let cur = self.tree(Some(&release)).await?;
        if target != project_node && cur.version(&target).is_none() {
            let t = self.get_node(&target).await?;
            if t["planned_parent"].is_null() {
                return Err(StoreError::Invalid(format!(
                    "{target} is not in the design"
                )));
            }
        }
        // under itself: never
        if target == id || cur.descendants(&id).contains(&target) {
            return Err(StoreError::Invalid("a node cannot go inside itself".into()));
        }
        if let Some(v) = cur.version(&id).map(str::to_string) {
            if cur.parent.get(&id) == Some(&target) {
                return Ok(json!({"id": id, "parent": target, "moved": false}));
            }
            let mut ch = TreeChanges::default();
            ch.parents.insert(id.clone(), target.clone());
            if C4.contains(&coll.as_str()) {
                let vcoll = version_collection(&coll).unwrap_or_default();
                let vdoc = self.db.get(vcoll, key_of(&v), None).await?;
                ch.defs.insert(id.clone(), vdoc["definition"].clone());
            } else {
                ch.leaves.insert(id.clone(), Some(v));
            }
            self.apply_tree_changes(Some(&release), &ch, by, None)
                .await?;
        } else if C4.contains(&coll.as_str()) {
            self.db
                .patch(&coll, key_of(&id), &json!({"planned_parent": target}), None)
                .await?;
        }
        // the identity edge follows, so later changes find it where it now is
        self.aql(
            "FOR e IN @@contains FILTER e._to == @n
               AND PARSE_IDENTIFIER(e._from).collection IN ['projects', 'contexts', 'containers', 'components']
               REMOVE e IN @@contains",
            json!({"n": id}),
        )
        .await?;
        self.insert_edge("contains", &target, &id, json!({}))
            .await?;
        // a link says where its template sits (D-185)
        self.link_moved(&id, &target).await?;
        Ok(json!({"id": id, "parent": target, "moved": true, "misplaced": target == project_node}))
    }
}
