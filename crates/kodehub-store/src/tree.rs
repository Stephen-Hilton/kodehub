//! The version tree (D-057, docs/ontology.md "The version tree").
//!
//! Unversioned nodes (`contexts`, `containers`, `components`, `code`, `tests`) are stable
//! anchors. Their content lives in immutable version nodes, and every C4 version lists **all**
//! of its child versions through `contains` edges written once with it. A **release**
//! is the root: while open its `contains` edges move as work is accepted (with a
//! compare-and-set on its `tree_rev`); once frozen it never changes.
//!
//! "The version of node N" always means "in release P": the version of N reachable
//! from P. [`TreeIndex`] answers that for a whole release in one walk.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kodehub_core::model::now_iso;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::arango::qualify;
use crate::store::edge_key;
use crate::{Result, Store, StoreError};

/// Unversioned node collections in the C4 hierarchy, top first.
pub const C4_LEVELS: &[&str] = &["contexts", "containers", "components"];
/// Leaf node collections (their versions hold content, not children).
pub const LEAF_LEVELS: &[&str] = &["code", "tests"];
/// Every collection holding versions in the tree.
pub const VERSION_COLLECTIONS: &[&str] = &[
    "releases",
    "context_versions",
    "container_versions",
    "component_versions",
    "code_versions",
    "test_versions",
];

/// The version collection of a node collection (`code` → `code_versions`).
pub fn version_collection(node_coll: &str) -> Option<&'static str> {
    Some(match node_coll {
        "projects" => "releases",
        "contexts" => "context_versions",
        "containers" => "container_versions",
        "components" => "component_versions",
        "code" => "code_versions",
        "tests" => "test_versions",
        "requirements" => "requirement_versions",
        _ => return None,
    })
}

/// Rank of a node collection in the hierarchy (lower = higher up).
pub fn level_rank(node_coll: &str) -> usize {
    match node_coll {
        "projects" => 0,
        "contexts" => 1,
        "containers" => 2,
        "components" => 3,
        _ => 4,
    }
}

fn coll_of(id: &str) -> &str {
    id.split_once('/').map(|x| x.0).unwrap_or("")
}

/// Collections a tree change writes.
pub const TREE_WRITE: &[&str] = &[
    "releases",
    "context_versions",
    "container_versions",
    "component_versions",
    "code_versions",
    "test_versions",
    "has_version",
    "has_release",
    "contains",
    "based_on",
    crate::moments::MOMENTS,
];

/// The one walk that reads a release: down `contains` from its root. Nothing in it depends on
/// how many releases exist (build spec B2, B5).
pub const TREE_WALK: &str = "FOR v, e IN 1..8 OUTBOUND @pv @@contains
                   RETURN {id: v._id, node: v.node, parent: e._from, hash: v.content_hash}";

/// One release's tree, resolved.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TreeIndex {
    /// `releases/<key>`.
    pub root: String,
    pub rev: i64,
    /// Node id → version id, for every node in the tree.
    pub version_of: BTreeMap<String, String>,
    /// Version id → node id.
    pub node_of: BTreeMap<String, String>,
    /// Version id → child version ids (sorted).
    pub children: BTreeMap<String, Vec<String>>,
    /// Node id → parent node id within this tree (contexts have the project node).
    pub parent: BTreeMap<String, String>,
    /// Version id → content hash.
    pub content_hash: BTreeMap<String, String>,
    /// When the release this tree was read from was created. A project deleted and made
    /// again under the same id has a release with the same id and, soon, the same
    /// revision; this tells its tree from the one cached before (D-167).
    #[serde(default)]
    pub born: String,
}

impl TreeIndex {
    /// The tree read from the rows of a walk down from `root` (a release, or a saved moment).
    pub(crate) fn from_rows(
        rows: &[Value],
        root: &str,
        project_node: &str,
        rev: i64,
        born: String,
    ) -> TreeIndex {
        let mut t = TreeIndex {
            root: root.to_string(),
            rev,
            born,
            ..Default::default()
        };
        for r in rows {
            let (Some(id), Some(node)) = (r["id"].as_str(), r["node"].as_str()) else {
                continue;
            };
            t.version_of.insert(node.to_string(), id.to_string());
            t.node_of.insert(id.to_string(), node.to_string());
            if let Some(h) = r["hash"].as_str() {
                t.content_hash.insert(id.to_string(), h.to_string());
            }
            if let Some(parent) = r["parent"].as_str() {
                t.children
                    .entry(parent.to_string())
                    .or_default()
                    .push(id.to_string());
            }
        }
        for cs in t.children.values_mut() {
            cs.sort();
            cs.dedup();
        }
        for r in rows {
            let (Some(node), Some(parent)) = (r["node"].as_str(), r["parent"].as_str()) else {
                continue;
            };
            let pnode = if parent == root {
                project_node.to_string()
            } else {
                t.node_of.get(parent).cloned().unwrap_or_default()
            };
            t.parent.insert(node.to_string(), pnode);
        }
        t
    }

    /// The version of `node` in this tree.
    pub fn version(&self, node: &str) -> Option<&str> {
        self.version_of.get(node).map(String::as_str)
    }
    /// Nodes of one collection present in this tree.
    pub fn nodes_in<'a>(&'a self, coll: &'a str) -> impl Iterator<Item = &'a String> + 'a {
        self.version_of.keys().filter(move |n| coll_of(n) == coll)
    }
    /// Child nodes of a node in this tree.
    pub fn child_nodes(&self, node: &str) -> Vec<String> {
        self.version(node)
            .and_then(|v| self.children.get(v))
            .map(|cs| {
                cs.iter()
                    .filter_map(|c| self.node_of.get(c).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }
    /// Every node beneath `node` (not including it).
    pub fn descendants(&self, node: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut todo = self.child_nodes(node);
        while let Some(n) = todo.pop() {
            todo.extend(self.child_nodes(&n));
            out.push(n);
        }
        out
    }
    /// The node and its ancestors in this tree, nearest first (ends at the project node).
    pub fn ancestors(&self, node: &str) -> Vec<String> {
        let mut out = vec![node.to_string()];
        let mut cur = node.to_string();
        while let Some(p) = self.parent.get(&cur) {
            if out.contains(p) {
                break;
            }
            out.push(p.clone());
            cur = p.clone();
        }
        out
    }
}

/// Changes to apply to an open release's tree.
#[derive(Debug, Clone, Default)]
pub struct TreeChanges {
    /// Leaf node (`code/…`, `tests/…`) → its new version id, or `None` to remove it.
    pub leaves: BTreeMap<String, Option<String>>,
    /// C4 node → its new definition (creates a new version even with unchanged children).
    pub defs: BTreeMap<String, Value>,
    /// C4 nodes to remove (with everything beneath them).
    pub removed: BTreeSet<String>,
    /// Work item the change belongs to (recorded on new `has_version` edges).
    pub work_item: Option<String>,
    /// Where a changed node sits, when the caller has just placed it and knows (a new
    /// node and the component it was put into): saves one lookup per node.
    pub parents: BTreeMap<String, String>,
    /// The change is a template link being made, moved to another version or removed: the one
    /// way what is linked from a template changes (D-185).
    pub linked: bool,
    /// What the change was, for the timeline ("Expired login"). Worked out from the nodes when
    /// left out.
    pub note: Option<String>,
}

impl TreeChanges {
    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty() && self.defs.is_empty() && self.removed.is_empty()
    }
}

/// Key of a version of `node` with the given hash (`tree_hash` for C4 levels, `content_hash`
/// for leaves): unchanged content under the same node always gets the same key, so identical
/// subtrees are shared between releases.
pub fn version_key(project: &str, node: &str, hash: &str) -> String {
    qualify(
        project,
        &blake3::hash(format!("{node}|{hash}").as_bytes()).to_hex()[..32],
    )
}

/// Tree hash of a C4 version: its definition's content hash and its sorted children.
pub fn tree_hash(content_hash: &str, children: &[String]) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"kodehub-tree-v1\n");
    h.update(content_hash.as_bytes());
    for c in children {
        h.update(b"\n");
        h.update(c.as_bytes());
    }
    h.finalize().to_hex().to_string()
}

impl Store {
    // ------------------------------------------------------------------ releases

    /// The project's registry document.
    async fn project_registry(&self, project: &str) -> Result<Value> {
        self.g_get(crate::schema::PROJECTS, project)
            .await?
            .ok_or_else(|| StoreError::NotFound(format!("project {project}")))
    }

    /// Id of the active project's current (default) open release, creating `r1` when
    /// the project has none yet.
    pub async fn current_release(&self) -> Result<String> {
        let p = self.db.require_project()?;
        if let Some(cv) = self.project_registry(&p).await?["default_release"].as_str() {
            return Ok(cv.to_string());
        }
        // the hub opens a project's first release itself
        let first = crate::releases::NewRelease::default();
        let pv = Box::pin(self.insert_release(&first, crate::arango::SYSTEM_ACTOR, None)).await?;
        let id = pv["_id"].as_str().unwrap_or_default().to_string();
        self.set_current_release(&id).await?;
        Ok(id)
    }

    /// Make an open release the project's default.
    pub async fn set_current_release(&self, pv: &str) -> Result<()> {
        let pv = self.release_id(pv)?;
        let doc = self.get_node(&pv).await?;
        if doc["state"] != "open" {
            return Err(StoreError::Invalid(format!(
                "{pv} is frozen; only an open release can be current"
            )));
        }
        let p = self.db.require_project()?;
        self.g_patch(crate::schema::PROJECTS, &p, &json!({"default_release": pv}))
            .await?;
        Ok(())
    }

    /// `releases/<key>` for a key, id or name (`r3`).
    pub fn release_id(&self, pv: &str) -> Result<String> {
        if pv.starts_with("releases/") {
            return self.db.qid(pv);
        }
        Ok(format!("releases/{}", self.db.pkey(pv)?))
    }

    async fn next_release_number(&self) -> Result<i64> {
        Ok(self
            .aql(
                "RETURN MAX(FOR v IN @@releases RETURN v.number) || 0",
                json!({}),
            )
            .await?
            .first()
            .and_then(Value::as_i64)
            .unwrap_or(0)
            + 1)
    }

    /// Create an open release with filled label defaults. With `based_on`, it starts with that
    /// release's tree (the next release, or a hotfix of a frozen one).
    pub async fn create_release(
        &self,
        name: Option<&str>,
        based_on: Option<&str>,
        by: &str,
    ) -> Result<Value> {
        self.create_release_with(
            &crate::releases::NewRelease {
                name: name.map(str::to_string),
                based_on: based_on.map(str::to_string),
                ..Default::default()
            },
            by,
        )
        .await
    }

    /// Create an open release. Label numbers left out are filled from the previous release and
    /// saved (`fill` defaults, build spec B4.7); `label` and `root_hash` are computed here and
    /// never taken from the caller.
    ///
    /// One stream (B3, H-18, D-142): a project has one open release on its stream, the head.
    /// Opening the next release freezes the head (it becomes a fixed mark), makes the new
    /// release the current one and moves the head's unfinished work into it. A release based
    /// on a frozen one is a hotfix (B2): it is open beside the head and never continued by
    /// another release.
    pub async fn create_release_with(
        &self,
        new: &crate::releases::NewRelease,
        by: &str,
    ) -> Result<Value> {
        let base = match new.based_on.as_deref() {
            Some(b) => Some(self.get_node(&self.release_id(b)?).await?),
            None => None,
        };
        if let Some(b) = &base {
            let bid = b["_id"].as_str().unwrap_or_default().to_string();
            if b["state"] == "frozen" {
                return self.insert_release(new, by, Some(&bid)).await;
            }
            if b["hotfix_of"].is_string() {
                return Err(StoreError::Invalid(format!(
                    "{} is a hotfix: no release continues it (there is one stream, B3); \
                     freeze it, then hotfix it if it needs another fix",
                    b["label"].as_str().unwrap_or(&bid)
                )));
            }
        }
        // a label that cannot be used is refused before the head is frozen
        self.fill_release_label(new, None).await?;
        let heads = self.open_stream_releases().await?;
        // the next release starts from the head's tree unless the caller named its base
        let mut new = new.clone();
        if new.based_on.is_none() {
            new.based_on = heads.last().cloned();
        }
        let new = &new;
        for h in &heads {
            self.freeze_only(h, by, "the next release was opened")
                .await?;
        }
        let made = match self.insert_release(new, by, None).await {
            Ok(v) => v,
            Err(e) => {
                // never leave the stream without an open head
                if let Some(h) = heads.first() {
                    let next = crate::releases::NewRelease {
                        based_on: Some(h.clone()),
                        ..Default::default()
                    };
                    if let Ok(v) = self.insert_release(&next, by, None).await {
                        let id = v["_id"].as_str().unwrap_or_default().to_string();
                        let _ = self.set_current_release(&id).await;
                        let _ = self.move_open_work(h, &id).await;
                    }
                }
                return Err(e);
            }
        };
        let id = made["_id"].as_str().unwrap_or_default().to_string();
        self.set_current_release(&id).await?;
        for h in &heads {
            self.move_open_work(h, &id).await?;
        }
        Ok(made)
    }

    /// The open releases on the stream (not hotfixes), oldest first. There is one, the head;
    /// a database written before D-142 may hold more, and the next release freezes them all.
    pub async fn open_stream_releases(&self) -> Result<Vec<String>> {
        Ok(self
            .aql(
                "FOR v IN @@releases FILTER v.state == 'open' AND v.hotfix_of == null
                   SORT v.number RETURN v._id",
                json!({}),
            )
            .await?
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect())
    }

    /// The head of the stream: the one open release that is not a hotfix.
    pub async fn stream_head(&self) -> Result<Option<String>> {
        Ok(self.open_stream_releases().await?.pop())
    }

    /// Work in flight follows the stream (B4.9, D-142): the unfinished work items of a release
    /// that froze go into `to`, with their `has_work_item` edges. Finished work stays with the
    /// release it was accepted into. Returns the keys moved.
    pub async fn move_open_work(&self, from: &str, to: &str) -> Result<Vec<String>> {
        let project = self.db.require_project()?;
        let moved = self
            .g_aql(
                "FOR w IN @@w
                   FILTER w.project == @p AND w.release == @from
                   FILTER w.state NOT IN ['done', 'cancelled', 'absorbed', 'failed']
                   FILTER w.proposal == null OR w.proposal.state NOT IN ['accepted', 'rejected']
                   UPDATE w WITH {release: @to, updated_at: @now} IN @@w
                   RETURN NEW._key",
                json!({"@w": crate::queue::WORK_ITEMS, "p": project, "from": from, "to": to,
                       "now": now_iso()}),
            )
            .await?;
        let keys: Vec<String> = moved
            .iter()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect();
        for k in &keys {
            let wid = format!("{}/{k}", crate::queue::WORK_ITEMS);
            self.aql(
                "FOR e IN @@has_work_item FILTER e._to == @w REMOVE e IN @@has_work_item",
                json!({"w": wid}),
            )
            .await?;
            self.db
                .insert_ignore(
                    "has_work_item",
                    &json!({"_key": edge_key("has_work_item", to, &wid), "_from": to, "_to": wid}),
                    None,
                )
                .await?;
        }
        Ok(keys)
    }

    /// Insert one open release document with its edges and its tree. `hotfix_of` marks a
    /// hotfix of that frozen release, which starts with its tree.
    async fn insert_release(
        &self,
        new: &crate::releases::NewRelease,
        by: &str,
        hotfix_of: Option<&str>,
    ) -> Result<Value> {
        let p = self.db.require_project()?;
        let n = self.next_release_number().await?;
        let key = qualify(&p, &format!("r{n}"));
        let id = format!("releases/{key}");
        let base = match new.based_on.as_deref() {
            Some(b) => Some(self.release_id(b)?),
            None => None,
        };
        let label = self.fill_release_label(new, None).await?;
        self.ensure_moments().await?;
        let trx = self.db.begin(TREE_WRITE, &[]).await?;
        let res: Result<Value> = async {
            let mut first_roots: Vec<String> = Vec::new();
            let mut doc = json!({
                "_key": key, "number": n, "state": "open", "based_on": base, "tree_rev": 0,
                "major": label.major, "minor": label.minor, "patch": label.patch,
                "label": label.label(), "root_hash": crate::releases::root_hash(&[]),
                "created_at": now_iso(), "created_by": by,
            });
            if let Some(h) = hotfix_of {
                doc["hotfix_of"] = json!(h);
            }
            // optional properties are stored only when given (N-3)
            if let Some(name) = new.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                doc["name"] = json!(name);
            }
            if let Some(x) = &label.prerelease {
                doc["prerelease"] = json!(x);
            }
            if let Some(x) = &label.build_metadata {
                doc["build_metadata"] = json!(x);
            }
            self.db.insert("releases", &doc, Some(&trx)).await?;
            let pid = format!("{}/{p}", crate::schema::PROJECTS);
            self.db
                .insert(
                    "has_release",
                    &json!({"_key": edge_key("has_release", &pid, &id), "_from": pid, "_to": id,
                            "created_at": now_iso(), "created_by": by}),
                    Some(&trx),
                )
                .await?;
            if let Some(b) = &base {
                self.db
                    .insert(
                        "based_on",
                        &json!({"_key": edge_key("based_on", &id, b), "_from": id, "_to": b,
                                "created_at": now_iso()}),
                        Some(&trx),
                    )
                    .await?;
                let roots = self
                    .db
                    .aql(
                        "FOR e IN @@contains FILTER e._from == @b RETURN e._to",
                        json!({"b": b}),
                        Some(&trx),
                    )
                    .await?;
                for r in roots.iter().filter_map(Value::as_str) {
                    first_roots.push(r.to_string());
                    self.db
                        .insert(
                            "contains",
                            &json!({"_key": edge_key("contains", &id, r), "_from": id, "_to": r}),
                            Some(&trx),
                        )
                        .await?;
                }
            }
            let root_hash = self.compute_root_hash(&id, Some(&trx)).await?;
            // the timeline starts a release where its tree starts (D-186)
            let mut m = self.moment_doc(&id, 0, &first_roots, by, hotfix_of.is_some());
            m["note"] = json!(format!("Release {} opened", label.label()));
            m["kind"] = json!("release");
            m["at"] = doc["created_at"].clone();
            self.db
                .insert(crate::moments::MOMENTS, &m, Some(&trx))
                .await?;
            self.db
                .patch(
                    "releases",
                    &key,
                    &json!({"root_hash": root_hash}),
                    Some(&trx),
                )
                .await
        }
        .await;
        match res {
            Ok(d) => {
                self.db.commit(&trx).await?;
                // a release gets its document when it is created (DOC-3)
                Box::pin(self.refresh_release_document(&id)).await?;
                Ok(d)
            }
            Err(e) => {
                let _ = self.db.abort(&trx).await;
                Err(e)
            }
        }
    }

    /// Freeze an open release: it never changes again (it may still be deployed).
    /// When it was the head of the stream, the next release opens (`based_on` it, with the
    /// same tree) and takes its unfinished work, so work carries on; it becomes current when
    /// the frozen one was. When it was a hotfix, its unfinished work goes to the head.
    pub async fn freeze_release(&self, pv: &str, by: &str, reason: &str) -> Result<Value> {
        let pv = self.release_id(pv)?;
        let doc = self.get_node(&pv).await?;
        if doc["state"] == "frozen" {
            return Ok(doc);
        }
        // nothing goes out while part of it sits outside its C4 parent (D-183); a template's own
        // project holds its subtree at the top, which is where it belongs there
        let project = self.db.require_project()?;
        let is_template = self
            .g_get(crate::schema::PROJECTS, &project)
            .await?
            .is_some_and(|p| p["template"].is_string());
        let tree = self.tree(Some(&pv)).await?;
        let stray = if is_template {
            vec![]
        } else {
            crate::lifecycle::misplaced(&tree, &self.project_node()?)
        };
        if !stray.is_empty() {
            return Err(StoreError::Invalid(format!(
                "{} sit outside their C4 parent: place them before this release goes out ({})",
                stray.len(),
                stray
                    .iter()
                    .take(5)
                    .map(|s| crate::key_of(s))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        // which version of each linked template went out in it (D-185)
        let templates: Vec<Value> = self
            .project_links(&project)
            .await?
            .into_iter()
            .map(|l| {
                json!({"template": l["template"], "title": l["title"],
                            "version": l["version"], "release": l["pin"]})
            })
            .collect();
        if !templates.is_empty() {
            self.db
                .patch(
                    "releases",
                    crate::key_of(&pv),
                    &json!({"templates": templates}),
                    None,
                )
                .await?;
        }
        let was_current = self.current_release().await? == pv;
        let frozen = self.freeze_only(&pv, by, reason).await?;
        let successor = if doc["hotfix_of"].is_string() {
            self.stream_head().await?
        } else {
            let next = crate::releases::NewRelease {
                based_on: Some(pv.clone()),
                ..Default::default()
            };
            let next = self.insert_release(&next, by, None).await?;
            next["_id"].as_str().map(str::to_string)
        };
        if let Some(next) = successor {
            if was_current {
                self.set_current_release(&next).await?;
            }
            self.move_open_work(&pv, &next).await?;
        }
        Ok(frozen)
    }

    /// Mark a release frozen, with its release document, and nothing else.
    async fn freeze_only(&self, pv: &str, by: &str, reason: &str) -> Result<Value> {
        // the release document is frozen with its release, pinning every child revision (DOC-15)
        self.freeze_release_document(pv, by).await?;
        self.db
            .patch(
                "releases",
                crate::key_of(pv),
                &json!({"state": "frozen", "frozen_at": now_iso(), "frozen_by": by,
                        "frozen_reason": reason}),
                None,
            )
            .await
    }

    /// Every release, newest first by semantic-versioning order (creation order breaks ties).
    pub async fn list_releases(&self) -> Result<Vec<Value>> {
        let mut v = self.aql("FOR v IN @@releases RETURN v", json!({})).await?;
        crate::releases::sort_newest_first(&mut v);
        Ok(v)
    }

    // ------------------------------------------------------------------ resolving a tree

    /// The tree of a release (`None` = the current one), cached per revision.
    pub async fn tree(&self, pv: Option<&str>) -> Result<Arc<TreeIndex>> {
        let id = match pv {
            Some(v) => self.release_id(v)?,
            None => self.current_release().await?,
        };
        let doc = self.get_node(&id).await?;
        let rev = doc["tree_rev"].as_i64().unwrap_or(0);
        if let Some((r, t)) = self.trees.lock().unwrap().get(&id) {
            // the same revision of the same release, not of an earlier one of that id
            if *r == rev && t.born == doc["created_at"].as_str().unwrap_or("") {
                return Ok(t.clone());
            }
        }
        let t = Arc::new(self.load_tree(&id, rev, None).await?);
        self.trees.lock().unwrap().insert(id, (rev, t.clone()));
        Ok(t)
    }

    /// Walk a release's tree (inside `trx` when given).
    pub async fn load_tree(
        &self,
        release_id: &str,
        rev: i64,
        trx: Option<&str>,
    ) -> Result<TreeIndex> {
        let rows = self
            .db
            .aql(TREE_WALK, json!({"pv": release_id}), trx)
            .await?;
        let project = self.db.require_project()?;
        let project_node = format!("{}/{project}", crate::schema::PROJECTS);
        let born = self
            .db
            .aql(
                "RETURN DOCUMENT(@pv).created_at",
                json!({"pv": release_id}),
                trx,
            )
            .await?
            .first()
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok(TreeIndex::from_rows(
            &rows,
            release_id,
            &project_node,
            rev,
            born,
        ))
    }

    /// The version of `node` in release `pv` (`None` = current).
    pub async fn version_in(&self, node: &str, pv: Option<&str>) -> Result<Option<String>> {
        let node = self.db.qid(node)?;
        Ok(self.tree(pv).await?.version(&node).map(str::to_string))
    }

    // ------------------------------------------------------------------ changing a tree

    /// The identity parent of a node (`contains` between unversioned nodes).
    pub(crate) async fn identity_parent(
        &self,
        node: &str,
        trx: Option<&str>,
    ) -> Result<Option<String>> {
        Ok(self
            .db
            .aql(
                "FOR e IN @@contains FILTER e._to == @n
                   AND PARSE_IDENTIFIER(e._from).collection IN ['projects', 'contexts', 'containers', 'components']
                   RETURN e._from",
                json!({"n": node}),
                trx,
            )
            .await?
            .into_iter()
            .find_map(|v| v.as_str().map(str::to_string)))
    }

    /// Apply changes to an open release's tree in one transaction: new versions for
    /// every affected ancestor (each listing all its children), then the root moves. Fails with
    /// `Conflict` when the release changed since `expect_rev` (when given).
    pub async fn apply_tree_changes(
        &self,
        pv: Option<&str>,
        changes: &TreeChanges,
        by: &str,
        expect_rev: Option<i64>,
    ) -> Result<Arc<TreeIndex>> {
        let release_id = match pv {
            Some(v) => self.release_id(v)?,
            None => self.current_release().await?,
        };
        if changes.is_empty() {
            return self.tree(Some(&release_id)).await;
        }
        self.ensure_moments().await?;
        let trx = self.db.begin(TREE_WRITE, &[]).await?;
        let res = self
            .apply_tree_changes_in(&release_id, changes, by, expect_rev, &trx)
            .await;
        match res {
            Ok(rev) => {
                self.db.commit(&trx).await?;
                let t = Arc::new(self.load_tree(&release_id, rev, None).await?);
                self.trees
                    .lock()
                    .unwrap()
                    .insert(release_id.clone(), (rev, t.clone()));
                Ok(t)
            }
            Err(e) => {
                let _ = self.db.abort(&trx).await;
                Err(e)
            }
        }
    }

    /// What is linked from a template is used as it is (D-185): its content, what it holds and
    /// what is inside it stay as the linked version has them. Its root may move to another box.
    async fn refuse_linked_changes(
        &self,
        tree: &TreeIndex,
        changes: &TreeChanges,
        parent_of: &BTreeMap<String, Option<String>>,
        trx: &str,
    ) -> Result<()> {
        let mut ids: BTreeSet<String> = parent_of.keys().cloned().collect();
        ids.extend(parent_of.values().flatten().cloned());
        let mut removed: BTreeSet<String> = changes.removed.clone();
        for r in &changes.removed {
            removed.extend(tree.descendants(r));
        }
        ids.extend(removed.iter().cloned());
        ids.retain(|i| C4_LEVELS.contains(&coll_of(i)) || LEAF_LEVELS.contains(&coll_of(i)));
        let linked: BTreeMap<String, bool> = self
            .db
            .aql(
                "FOR n IN @ids LET d = DOCUMENT(n) FILTER d.from_template.linked == true
                   RETURN {id: n, root: d.from_template.root == true}",
                json!({"ids": ids.into_iter().collect::<Vec<_>>()}),
                Some(trx),
            )
            .await?
            .into_iter()
            .filter_map(|r| Some((r["id"].as_str()?.to_string(), r["root"] == true)))
            .collect();
        if linked.is_empty() {
            return Ok(());
        }
        let refuse = |n: &str, what: &str| {
            Err(StoreError::Invalid(format!(
                "{} is linked from a template and used as it is: {what}. Change the link's version, turn it into a copy, or remove the link",
                crate::arango::local_key(crate::key_of(n))
            )))
        };
        for n in &removed {
            if linked.contains_key(n) {
                return refuse(n, "it cannot be taken out on its own");
            }
        }
        for (n, p) in parent_of {
            let was = tree.parent.get(n);
            if let Some(p) = p {
                if linked.contains_key(p) && was != Some(p) {
                    return refuse(p, "nothing can be added to it");
                }
            }
            let Some(root) = linked.get(n) else { continue };
            if !root && was != p.as_ref() {
                return refuse(n, "it cannot be moved out of its box");
            }
            let same = match (changes.leaves.get(n), changes.defs.get(n)) {
                (Some(v), _) => v.as_deref() == tree.version(n),
                (None, Some(d)) => tree
                    .version(n)
                    .and_then(|v| tree.content_hash.get(v))
                    .is_some_and(|h| *h == crate::c4::c4_hash(d)),
                (None, None) => true,
            };
            if !same {
                return refuse(n, "it cannot be changed here");
            }
        }
        Ok(())
    }

    /// `apply_tree_changes` inside a caller's transaction (which must include `TREE_WRITE`).
    /// Returns the new tree revision.
    pub async fn apply_tree_changes_in(
        &self,
        release_id: &str,
        changes: &TreeChanges,
        by: &str,
        expect_rev: Option<i64>,
        trx: &str,
    ) -> Result<i64> {
        let project = self.db.require_project()?;
        let project_node = format!("{}/{project}", crate::schema::PROJECTS);
        let pv_key = crate::key_of(release_id).to_string();
        let pv_doc = self.db.get("releases", &pv_key, Some(trx)).await?;
        if pv_doc["state"] != "open" {
            return Err(StoreError::Immutable(format!(
                "{release_id} is frozen; changes go into an open release"
            )));
        }
        let rev = pv_doc["tree_rev"].as_i64().unwrap_or(0);
        if expect_rev.is_some_and(|r| r != rev) {
            return Err(StoreError::Conflict(format!(
                "{release_id} moved (revision {rev}); rebuild the change on the current tree"
            )));
        }
        let tree = self.load_tree(release_id, rev, Some(trx)).await?;

        // where each changed node lives now (identity hierarchy)
        let mut parent_of: BTreeMap<String, Option<String>> = BTreeMap::new();
        let changed: BTreeSet<String> = changes
            .leaves
            .keys()
            .chain(changes.defs.keys())
            .chain(changes.removed.iter())
            .cloned()
            .collect();
        for n in &changed {
            let p = match changes.parents.get(n) {
                Some(p) => Some(p.clone()),
                None => self.identity_parent(n, Some(trx)).await?,
            };
            parent_of.insert(n.clone(), p);
        }
        if !changes.linked {
            self.refuse_linked_changes(&tree, changes, &parent_of, trx)
                .await?;
        }
        // affected C4 ancestors: walk up the identity hierarchy from every changed node, and
        // from the old parent of nodes that moved or were removed
        let mut affected: BTreeSet<String> = BTreeSet::new();
        let mut frontier: Vec<String> = Vec::new();
        for n in &changed {
            if let Some(Some(p)) = parent_of.get(n) {
                frontier.push(p.clone());
            }
            if let Some(old) = tree.parent.get(n) {
                frontier.push(old.clone());
            }
            if C4_LEVELS.contains(&coll_of(n)) && !changes.removed.contains(n) {
                affected.insert(n.clone());
            }
        }
        while let Some(n) = frontier.pop() {
            if n == project_node || n == release_id || !C4_LEVELS.contains(&coll_of(&n)) {
                continue;
            }
            if affected.insert(n.clone()) {
                let p = match parent_of.get(&n) {
                    Some(p) => p.clone(),
                    None => {
                        let p = self.identity_parent(&n, Some(trx)).await?;
                        parent_of.insert(n.clone(), p.clone());
                        p
                    }
                };
                if let Some(p) = p {
                    frontier.push(p);
                }
                if let Some(old) = tree.parent.get(&n) {
                    frontier.push(old.clone());
                }
            }
        }
        // nodes removed, including everything beneath a removed C4 node
        let mut gone: BTreeSet<String> = changes
            .leaves
            .iter()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.clone())
            .collect();
        for r in &changes.removed {
            gone.insert(r.clone());
            gone.extend(tree.descendants(r));
            affected.remove(r);
        }
        // the new version of every node, starting from the current tree
        let mut new_version: BTreeMap<String, String> = tree.version_of.clone();
        for (n, v) in &changes.leaves {
            match v {
                Some(v) => {
                    new_version.insert(n.clone(), v.clone());
                }
                None => {
                    new_version.remove(n);
                }
            }
        }
        for g in &gone {
            new_version.remove(g);
        }
        // the effective parent of every node after the change
        let mut eff_parent: BTreeMap<String, String> = tree.parent.clone();
        for (n, p) in &parent_of {
            match p {
                Some(p) => {
                    eff_parent.insert(n.clone(), p.clone());
                }
                None => {
                    eff_parent.remove(n);
                }
            }
        }
        // rebuild affected C4 versions bottom-up: components, containers, contexts
        let mut ordered: Vec<String> = affected.into_iter().collect();
        ordered.sort_by_key(|n| std::cmp::Reverse(level_rank(coll_of(n))));
        for n in &ordered {
            let coll = coll_of(n).to_string();
            let vcoll = version_collection(&coll).expect("C4 level");
            let def = match changes.defs.get(n) {
                Some(d) => d.clone(),
                None => match tree.version(n) {
                    Some(v) => {
                        self.db.get(vcoll, crate::key_of(v), Some(trx)).await?["definition"].clone()
                    }
                    None => {
                        let doc = self.db.get(&coll, crate::key_of(n), Some(trx)).await?;
                        crate::c4::c4_definition(&coll, &doc)
                    }
                },
            };
            let mut kids: Vec<String> = eff_parent
                .iter()
                .filter(|(c, p)| *p == n && !gone.contains(*c))
                .filter_map(|(c, _)| new_version.get(c).cloned())
                .collect();
            kids.sort();
            kids.dedup();
            let chash = crate::c4::c4_hash(&def);
            let th = tree_hash(&chash, &kids);
            let vkey = version_key(&project, n, &th);
            let vid = format!("{vcoll}/{vkey}");
            if tree.version(n) == Some(vid.as_str()) {
                continue;
            }
            self.db
                .insert_ignore(
                    vcoll,
                    &json!({"_key": vkey, "node": n, "definition": def, "content_hash": chash,
                            "tree_hash": th, "children": kids, "created_at": now_iso(),
                            "created_by": by}),
                    Some(trx),
                )
                .await?;
            let seq = self.next_seq(n, Some(trx)).await?;
            self.db
                .insert_ignore(
                    "has_version",
                    &json!({"_key": edge_key("has_version", n, &vid), "_from": n, "_to": vid,
                            "seq": seq, "state": "accepted", "work_item": changes.work_item,
                            "created_at": now_iso(), "created_by": by}),
                    Some(trx),
                )
                .await?;
            let edges: Vec<Value> = kids
                .iter()
                .map(|k| json!({"_key": edge_key("contains", &vid, k), "_from": vid, "_to": k}))
                .collect();
            self.db
                .insert_many_ignore("contains", &edges, Some(trx))
                .await?;
            new_version.insert(n.clone(), vid);
        }
        // leaves accepted into the tree: their has_version edges become accepted
        let landed: Vec<Value> = changes
            .leaves
            .iter()
            .filter_map(|(n, v)| v.as_ref().map(|v| json!({"n": n, "v": v})))
            .collect();
        for chunk in landed.chunks(500) {
            self.db
                .aql(
                    "FOR x IN @pairs FOR e IN @@has_version FILTER e._from == x.n AND e._to == x.v
                       UPDATE e WITH {state: 'accepted', accepted_at: @now, accepted_into: @pv} IN @@has_version",
                    json!({"pairs": chunk, "now": now_iso(), "pv": release_id}),
                    Some(trx),
                )
                .await?;
        }
        // the root: one edge per context, pointing at its new version
        let roots: BTreeSet<String> = eff_parent
            .iter()
            .filter(|(c, p)| **p == project_node && !gone.contains(*c))
            .filter_map(|(c, _)| new_version.get(c).cloned())
            .collect();
        let current: BTreeSet<String> = tree
            .children
            .get(release_id)
            .map(|v| v.iter().cloned().collect())
            .unwrap_or_default();
        for old in current.difference(&roots) {
            self.db
                .aql(
                    "FOR e IN @@contains FILTER e._from == @pv AND e._to == @v REMOVE e IN @@contains",
                    json!({"pv": release_id, "v": old}),
                    Some(trx),
                )
                .await?;
        }
        for new in roots.difference(&current) {
            self.db
                .insert(
                    "contains",
                    &json!({"_key": edge_key("contains", release_id, new), "_from": release_id, "_to": new}),
                    Some(trx),
                )
                .await?;
        }
        // the release's Merkle root follows its root edges (H-29), in the same transaction
        let root_hash = self.compute_root_hash(release_id, Some(trx)).await?;
        // compare-and-set: only one writer moves a root at a time
        let updated = self
            .db
            .aql(
                "FOR d IN @@releases FILTER d._key == @k AND d.tree_rev == @rev
                   UPDATE d WITH {tree_rev: @rev + 1, root_hash: @root_hash, updated_at: @now,
                                  updated_by: @by} IN @@releases
                   RETURN NEW.tree_rev",
                json!({"k": pv_key, "rev": rev, "now": now_iso(), "by": by,
                       "root_hash": root_hash}),
                Some(trx),
            )
            .await?;
        if updated.is_empty() {
            return Err(StoreError::Conflict(format!(
                "{release_id} moved during the change; retry"
            )));
        }
        // the moment is saved with the change: nothing changes that the timeline cannot show
        if roots != current {
            let list: Vec<String> = roots.iter().cloned().collect();
            let mut m = self.moment_doc(
                release_id,
                rev + 1,
                &list,
                by,
                pv_doc["hotfix_of"].is_string(),
            );
            if let Some(w) = &changes.work_item {
                m["work_item"] = json!(w);
            }
            m["note"] = json!(match &changes.note {
                Some(n) => n.clone(),
                None => self.change_note(&tree, changes, &parent_of, trx).await?,
            });
            self.db
                .insert(crate::moments::MOMENTS, &m, Some(trx))
                .await?;
        }
        Ok(rev + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_keys_are_content_addressed() {
        let a = version_key("p", "code/p.x", "h1");
        assert_eq!(a, version_key("p", "code/p.x", "h1"));
        assert_ne!(a, version_key("p", "code/p.y", "h1"));
        assert_ne!(a, version_key("p", "code/p.x", "h2"));
        assert!(a.starts_with("p."));
    }

    #[test]
    fn tree_hash_depends_on_children() {
        let a = tree_hash("c", &["x".into(), "y".into()]);
        assert_eq!(a, tree_hash("c", &["x".into(), "y".into()]));
        assert_ne!(a, tree_hash("c", &["x".into()]));
        assert_ne!(a, tree_hash("d", &["x".into(), "y".into()]));
    }

    #[test]
    fn index_walks() {
        let mut t = TreeIndex::default();
        for (n, v) in [
            ("contexts/p.a", "context_versions/p.1"),
            ("components/p.b", "component_versions/p.2"),
            ("code/p.c", "code_versions/p.3"),
        ] {
            t.version_of.insert(n.into(), v.into());
            t.node_of.insert(v.into(), n.into());
        }
        t.children.insert(
            "context_versions/p.1".into(),
            vec!["component_versions/p.2".into()],
        );
        t.children.insert(
            "component_versions/p.2".into(),
            vec!["code_versions/p.3".into()],
        );
        t.parent.insert("code/p.c".into(), "components/p.b".into());
        t.parent
            .insert("components/p.b".into(), "contexts/p.a".into());
        t.parent.insert("contexts/p.a".into(), "projects/p".into());
        assert_eq!(
            t.descendants("contexts/p.a"),
            vec!["components/p.b".to_string(), "code/p.c".to_string()]
        );
        assert_eq!(
            t.ancestors("code/p.c"),
            vec!["code/p.c", "components/p.b", "contexts/p.a", "projects/p"]
        );
    }
}
