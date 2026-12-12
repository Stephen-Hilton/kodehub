//! Documentation in the graph (build spec A11, DOC-1 to DOC-16; docs/ontology.md `docs`).
//!
//! A **document** (`docs`) describes one thing: the project (its README and front page), a
//! release, or a context, container, component or code node. Its content lives in immutable
//! revisions (`doc_versions`, reached over `has_version`); the `documents` edge points at what
//! it describes and `summarizes` edges point from a parent document to its children's.
//!
//! - The key of a document is derived from the node it documents, so a node has at most one
//!   document and a read needs no walk (DOC-9).
//! - A node document records the node version it was written from (`written_against`).
//!   **Staleness is computed**, never stored: the document is stale when the node's version in
//!   the current release is another one (DOC-4).
//! - A parent's body never copies its children. Its children are listed from the release tree
//!   (`contains`) when they are asked for (DOC-13, DOC-14).
//! - A release document is created with its release and frozen with it. The revision written
//!   at the freeze pins the exact revision of every document in the release (DOC-15).
//! - A person's revision is never replaced by an agent: a revision that is not written by a
//!   person, over a person's, is kept as a proposal (`has_version.state = candidate`) until a
//!   person accepts or discards it (C6.5).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};

use kodehub_core::markdown;
use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::arango::local_key;
use crate::queue::{NewWorkItem, PRIORITY_LOW, WORK_ITEMS};
use crate::store::edge_key;
use crate::tree::{version_key, TreeIndex};
use crate::{Result, Store, StoreError};

/// Values of the `documentation_depth` setting, shallowest first (DOC-7).
pub const DOC_DEPTHS: &[&str] = &["contexts", "containers", "components", "code"];

/// Collections whose nodes can have a document (the `documents` edge's targets).
pub const DOCUMENTABLE: &[&str] = &[
    "projects",
    "releases",
    "contexts",
    "containers",
    "components",
    "code",
];

/// The agent type that writes node documents.
pub const DOC_AGENT: &str = "documentation";
/// The permission an internal agent needs to write a document.
pub const WRITE_DOCUMENTS: &str = "write_documents";
/// Who wrote a document the system generated (project and release documents).
pub const SYSTEM_AUTHOR: &str = "system";

fn coll_of(id: &str) -> &str {
    id.split_once('/').map(|x| x.0).unwrap_or("")
}

/// The local key of the document of a node: `readme` for the project, `rel-<release>` for a
/// release, a hash of the node id otherwise.
pub fn doc_local_key(node_id: &str) -> String {
    let (coll, key) = node_id.split_once('/').unwrap_or(("", node_id));
    match coll {
        "projects" => "readme".to_string(),
        "releases" => format!("rel-{}", local_key(key)),
        _ => format!("d-{}", &blake3::hash(node_id.as_bytes()).to_hex()[..24]),
    }
}

/// The document kind for a documented collection.
pub fn doc_kind(node_id: &str) -> &'static str {
    match coll_of(node_id) {
        "projects" => "readme",
        "releases" => "release_doc",
        _ => "node_doc",
    }
}

/// The node collections that get documents at a depth (DOC-7): `components` means contexts,
/// containers and components.
pub fn levels_for(depth: &str) -> &'static [&'static str] {
    let n = DOC_DEPTHS.iter().position(|d| *d == depth).unwrap_or(2);
    &DOC_DEPTHS[..=n]
}

/// Sanitised HTML of a revision. Revisions are immutable, so an entry never goes out of date;
/// the cache is only bounded.
fn render_cached(version_id: &str, body: &str) -> String {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(h) = cache.lock().unwrap().get(version_id) {
        return h.clone();
    }
    let html = markdown::render(body);
    let mut g = cache.lock().unwrap();
    if g.len() > 4000 {
        g.clear();
    }
    g.insert(version_id.to_string(), html.clone());
    html
}

/// How a revision is written when the document's current revision is a person's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverHuman {
    /// Keep it as a proposal on top (agents).
    Propose,
    /// Write nothing (the system's own regenerated project and release documents).
    Skip,
    /// Make it current anyway (the freeze of a release document).
    Replace,
}

/// A revision to write.
#[derive(Debug, Clone, Default)]
pub struct DocWrite {
    pub body: String,
    /// Who writes it: `users/<key>`, `agents/<key>`, `remote_agents/<key>`, `system`.
    pub by: String,
    /// A person wrote it (their revision is never replaced by an agent's).
    pub human: bool,
    /// The node version it was written from. Left out, the node's version in the current
    /// release is recorded.
    pub written_against: Option<String>,
    pub work_item: Option<String>,
    /// Why: the work item's change log.
    pub reason: Option<String>,
}

impl Store {
    /// The id of the document of a node (whether or not it exists).
    pub fn doc_id_for(&self, node: &str) -> Result<String> {
        let node = self.doc_node(node)?;
        self.db.pid("docs", &doc_local_key(&node))
    }

    /// Qualify and check a documented node id.
    fn doc_node(&self, node: &str) -> Result<String> {
        let node = if node.starts_with("projects/") || node == "project" {
            self.project_node()?
        } else {
            self.db.qid(node)?
        };
        if !DOCUMENTABLE.contains(&coll_of(&node)) {
            return Err(StoreError::Invalid(format!(
                "`{}` nodes do not have documents (a project, a release, a context, a container, a component or a code node does)",
                coll_of(&node)
            )));
        }
        Ok(node)
    }

    /// DOC-5 and DOC-8 for an agent outside the hub (a customer's remote agent, a CLI-wrapped
    /// agent): may it write the document of `node`? The agent that wrote the code never
    /// documents it. Returns:
    /// - `Ok(Ok(Some(item)))`: yes, and its session holds the claimed documentation work item
    ///   `item` for this node, which the write completes;
    /// - `Ok(Ok(None))`: yes (an agent doing documentation with no work item for the node);
    /// - `Ok(Err(why))`: no. It holds a claimed work item that is not documentation work (it
    ///   is the coding agent right now), or it wrote the node's current version.
    pub async fn remote_document_author(
        &self,
        who: &crate::Principal,
        node: &str,
    ) -> Result<std::result::Result<Option<String>, String>> {
        let node = self.doc_node(node)?;
        let project = self.db.require_project()?;
        if let Some(session) = who.session.as_ref() {
            let session = format!("{}/{session}", crate::workflow::AGENT_SESSIONS);
            let held = self
                .g_aql(
                    "FOR w IN @@w FILTER w.project == @p AND w.owner == @s AND w.state == 'claimed'
                       RETURN {key: w._key, agent_type: w.agent_type, kind: w.kind, target: w.target}",
                    json!({"@w": WORK_ITEMS, "p": project, "s": session}),
                )
                .await?;
            let is_doc = |w: &Value| w["agent_type"] == DOC_AGENT;
            if let Some(w) = held.iter().find(|w| {
                is_doc(w)
                    && w["target"]
                        .as_str()
                        .and_then(|t| self.doc_node(t).ok())
                        .is_some_and(|t| t == node)
            }) {
                return Ok(Ok(w["key"].as_str().map(str::to_string)));
            }
            if let Some(w) = held.iter().find(|w| !is_doc(w)) {
                return Ok(Err(format!(
                    "this agent session holds the {} work item {}: node documents are written \
                     by a documentation agent, never by the agent that changes the code \
                     (DOC-5). Hand the work in; a separate agent started with the \
                     documentation profile takes the `document_node` item that follows",
                    w["agent_type"].as_str().unwrap_or("coding"),
                    w["key"].as_str().unwrap_or("?"),
                )));
            }
        }
        if matches!(coll_of(&node), "code") {
            if let Some(v) = self.tree(None).await?.version(&node) {
                let vdoc = self.get_node(v).await?;
                if vdoc["created_by"] == json!(who.id()) {
                    return Ok(Err(format!(
                        "{} wrote the current version of {node}: node documents are never \
                         written by the agent that wrote the code (DOC-5). A separate agent \
                         with the documentation profile writes it",
                        who.id()
                    )));
                }
            }
        }
        Ok(Ok(None))
    }

    pub(crate) async fn doc_by_id(&self, doc_id: &str) -> Result<Option<Value>> {
        match self.db.get("docs", crate::key_of(doc_id), None).await {
            Ok(d) => Ok(Some(d)),
            Err(e) if e.is_not_found() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The title of the thing a document describes.
    pub(crate) async fn doc_title(&self, node: &str) -> Result<String> {
        if coll_of(node) == "projects" {
            let p = self.db.require_project()?;
            let reg = self.g_get(crate::schema::PROJECTS, &p).await?;
            return Ok(reg
                .and_then(|r| r["name"].as_str().map(str::to_string))
                .unwrap_or(p));
        }
        let n = self.get_node(node).await?;
        if coll_of(node) == "releases" {
            return Ok(format!(
                "Release {}",
                n["label"]
                    .as_str()
                    .unwrap_or(local_key(crate::key_of(node)))
            ));
        }
        Ok(n["title"]
            .as_str()
            .or(n["name"].as_str())
            .or(n["display_name"].as_str())
            .unwrap_or(local_key(crate::key_of(node)))
            .to_string())
    }

    /// The version a document of `node` is written against now: the node's version in the
    /// current release; a release documents itself; the project has no version.
    async fn node_version_now(&self, node: &str) -> Result<Option<String>> {
        Ok(match coll_of(node) {
            "projects" => None,
            "releases" => Some(node.to_string()),
            _ => self.version_in(node, None).await?,
        })
    }

    /// Refuse a `written_against` that is not a version of `node` (DOC-4).
    async fn check_written_against(&self, node: &str, version: &str) -> Result<()> {
        let ok = match coll_of(node) {
            // the project has no versions; a release is its own version
            "projects" => false,
            "releases" => version == node,
            _ => !self
                .aql(
                    "FOR e IN @@has_version FILTER e._from == @n AND e._to == @v LIMIT 1 RETURN 1",
                    json!({"n": node, "v": version}),
                )
                .await?
                .is_empty(),
        };
        if ok {
            Ok(())
        } else {
            Err(StoreError::Invalid(format!(
                "written_against: {version} is not a version of {node}"
            )))
        }
    }

    // ------------------------------------------------------------------ writing

    /// Create the document of a node with its first revision. A node has at most one active
    /// document: a second is refused (DOC-1).
    pub async fn create_document(&self, node: &str, w: &DocWrite) -> Result<Value> {
        let node = self.doc_node(node)?;
        let doc_id = self.db.pid("docs", &doc_local_key(&node))?;
        if let Some(d) = self.doc_by_id(&doc_id).await? {
            if d["state"] != "retired" {
                return Err(StoreError::Conflict(format!(
                    "{node} already has a document ({doc_id}); write a new revision of it instead"
                )));
            }
        }
        self.write_document(&node, w).await
    }

    /// Write a revision of the document of a node, creating the document when the node has
    /// none. A person's revision becomes current. Any other author's revision becomes current
    /// too, unless the current one is a person's: then it is kept as a proposal on top.
    /// Returns the document as [`Store::document_of`] shows it.
    pub async fn write_document(&self, node: &str, w: &DocWrite) -> Result<Value> {
        let node = self.doc_node(node)?;
        self.put_revision(&node, w, None, OverHuman::Propose)
            .await?;
        self.document_of(&node, None).await
    }

    /// The one writer. Returns the revision id, or `None` when nothing was written.
    async fn put_revision(
        &self,
        node: &str,
        w: &DocWrite,
        pins: Option<&BTreeMap<String, String>>,
        over_human: OverHuman,
    ) -> Result<Option<String>> {
        let project = self.db.require_project()?;
        let body = markdown::sanitize_source(&w.body);
        if body.trim().is_empty() {
            return Err(StoreError::Invalid(
                "a document needs a body (after raw HTML is removed, nothing was left)".into(),
            ));
        }
        if w.by.trim().is_empty() {
            return Err(StoreError::Invalid("a revision needs an author".into()));
        }
        // the documented thing must exist
        let title = self.doc_title(node).await?;
        let doc_id = self.db.pid("docs", &doc_local_key(node))?;
        let doc_key = crate::key_of(&doc_id).to_string();
        let existing = self.doc_by_id(&doc_id).await?;
        if existing.as_ref().is_some_and(|d| d["frozen"] == true) {
            return Err(StoreError::Immutable(format!(
                "{doc_id} documents a frozen release: it takes no more revisions"
            )));
        }
        // `written_against` is the exact version of the documented node (DOC-4): a caller may
        // name an earlier version of this node (the one the text was written from), never a
        // version that does not exist or that belongs to another node
        let written_against = match &w.written_against {
            Some(v) => {
                let v = self.db.qid(v)?;
                self.check_written_against(node, &v).await?;
                Some(v)
            }
            None => self.node_version_now(node).await?,
        };
        let pins_json = pins.map(|p| serde_json::to_string(p).unwrap_or_default());
        let hash = markdown::revision_hash(&body, written_against.as_deref(), pins_json.as_deref());
        let vid = format!("doc_versions/{}", version_key(&project, &doc_id, &hash));
        let active = existing.as_ref().is_some_and(|d| d["state"] != "retired");
        let current_is_human = active
            && existing
                .as_ref()
                .is_some_and(|d| d["rendered"]["human"] == true);
        let proposed = !w.human && current_is_human && over_human == OverHuman::Propose;
        if !w.human && current_is_human && over_human == OverHuman::Skip {
            return Ok(None);
        }
        if active
            && !proposed
            && existing
                .as_ref()
                .is_some_and(|d| d["current"] == json!(vid))
        {
            // the same content is already current
            return Ok(Some(vid));
        }
        self.db
            .insert_ignore(
                "doc_versions",
                &json!({"_key": crate::key_of(&vid), "doc": doc_id, "body": body,
                        "written_against": written_against, "written_by": w.by,
                        "content_hash": hash, "human": w.human, "work_item": w.work_item,
                        "reason": w.reason, "pins": pins}),
                None,
            )
            .await?;
        if existing.is_none() {
            self.db
                .insert_ignore(
                    "docs",
                    &json!({"_key": doc_key, "kind": doc_kind(node), "title": title,
                            "state": "active", "node": node, "updated_at": now_iso()}),
                    None,
                )
                .await?;
            self.db
                .insert_ignore(
                    "documents",
                    &json!({"_key": edge_key("documents", &doc_id, node), "_from": doc_id,
                            "_to": node}),
                    None,
                )
                .await?;
            self.own(&doc_id).await?;
        }
        let state = if proposed { "candidate" } else { "accepted" };
        let ekey = edge_key("has_version", &doc_id, &vid);
        let had = self
            .aql(
                "FOR e IN @@has_version FILTER e._key == @k RETURN e.state",
                json!({"k": ekey}),
            )
            .await?;
        if had.is_empty() {
            let seq = self
                .aql(
                    "RETURN MAX(FOR e IN @@has_version FILTER e._from == @d RETURN e.seq) || 0",
                    json!({"d": doc_id}),
                )
                .await?
                .first()
                .and_then(Value::as_i64)
                .unwrap_or(0)
                + 1;
            self.db
                .insert(
                    "has_version",
                    &json!({"_key": ekey, "_from": doc_id, "_to": vid, "seq": seq,
                            "state": state, "work_item": w.work_item}),
                    None,
                )
                .await?;
        } else if had[0] != json!(state) && !(proposed && had[0] == "accepted") {
            self.db
                .patch("has_version", &ekey, &json!({"state": state}), None)
                .await?;
        }
        if !proposed {
            self.make_current(&doc_key, &vid, &title).await?;
        }
        self.link_summaries(node, &doc_id).await?;
        Ok(Some(vid))
    }

    /// Point a document at a revision and replace its rendered cache (C6.4: the cache entry
    /// changes exactly when a revision becomes current).
    async fn make_current(&self, doc_key: &str, vid: &str, title: &str) -> Result<Value> {
        let v = self
            .db
            .get("doc_versions", crate::key_of(vid), None)
            .await?;
        let html = render_cached(vid, v["body"].as_str().unwrap_or_default());
        let mut rendered = json!({
            "version": vid, "html": html, "written_by": v["written_by"],
            "written_at": v["created_at"], "human": v["human"] == true,
        });
        if let Some(wa) = v["written_against"].as_str() {
            rendered["written_against"] = json!(wa);
        }
        self.db
            .patch(
                "docs",
                doc_key,
                &json!({"current": vid, "rendered": rendered, "state": "active",
                        "title": title, "updated_at": now_iso()}),
                None,
            )
            .await
    }

    /// `summarizes` edges of a document: from its parent's document (and, for a context, from
    /// the project and current release documents) and to its children's (DOC-6).
    async fn link_summaries(&self, node: &str, doc_id: &str) -> Result<()> {
        let t = match coll_of(node) {
            "releases" => self.tree(Some(node)).await?,
            _ => self.tree(None).await?,
        };
        let project_node = self.project_node()?;
        let mut parents: Vec<String> = Vec::new();
        match coll_of(node) {
            "projects" | "releases" => {}
            _ => {
                if let Some(p) = t.parent.get(node) {
                    parents.push(p.clone());
                    if *p == project_node {
                        // every open release that holds the context summarizes it, not only
                        // the current one (DOC-6); a frozen release's document never changes
                        for r in self.list_releases().await? {
                            let Some(rid) = r["_id"].as_str() else {
                                continue;
                            };
                            if r["state"] == "frozen" {
                                continue;
                            }
                            if rid == t.root
                                || self.tree(Some(rid)).await?.parent.get(node) == Some(p)
                            {
                                parents.push(rid.to_string());
                            }
                        }
                    }
                }
            }
        }
        let children = tree_children(&t, node, &project_node);
        let mut ids: Vec<(String, bool)> = Vec::new();
        for p in parents {
            ids.push((self.db.pid("docs", &doc_local_key(&p))?, true));
        }
        for c in children
            .iter()
            .filter(|c| DOCUMENTABLE.contains(&coll_of(c)))
        {
            ids.push((self.db.pid("docs", &doc_local_key(c))?, false));
        }
        if ids.is_empty() {
            return Ok(());
        }
        let keys: Vec<&str> = ids.iter().map(|(i, _)| crate::key_of(i)).collect();
        let have: Vec<String> = self
            .aql(
                "FOR d IN @@docs FILTER d._key IN @keys AND d.state == 'active' RETURN d._id",
                json!({"keys": keys}),
            )
            .await?
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        for (other, is_parent) in ids.iter().filter(|(i, _)| have.contains(i)) {
            let (from, to) = if *is_parent {
                (other.as_str(), doc_id)
            } else {
                (doc_id, other.as_str())
            };
            self.db
                .insert_ignore(
                    "summarizes",
                    &json!({"_key": edge_key("summarizes", from, to), "_from": from, "_to": to}),
                    None,
                )
                .await?;
        }
        Ok(())
    }

    /// Retire the document of a node (it stops showing; its revisions are kept). Writing the
    /// node's document again makes it active again.
    pub async fn retire_document(&self, node: &str) -> Result<Value> {
        let node = self.doc_node(node)?;
        let doc_id = self.db.pid("docs", &doc_local_key(&node))?;
        let d = self
            .doc_by_id(&doc_id)
            .await?
            .ok_or_else(|| StoreError::NotFound(format!("{node} has no document")))?;
        if d["frozen"] == true {
            return Err(StoreError::Immutable(format!(
                "{doc_id} documents a frozen release"
            )));
        }
        self.db
            .patch(
                "docs",
                crate::key_of(&doc_id),
                &json!({"state": "retired", "updated_at": now_iso()}),
                None,
            )
            .await
    }

    /// Accept or discard a proposed revision (only a person decides; the API checks that).
    pub async fn decide_document_proposal(
        &self,
        version: &str,
        accept: bool,
        by: &str,
    ) -> Result<Value> {
        let vid = if version.contains('/') {
            self.db.qid(version)?
        } else {
            self.db.pid("doc_versions", version)?
        };
        let v = self
            .db
            .get("doc_versions", crate::key_of(&vid), None)
            .await?;
        let doc_id = v["doc"].as_str().unwrap_or_default().to_string();
        let d = self
            .doc_by_id(&doc_id)
            .await?
            .ok_or_else(|| StoreError::NotFound(doc_id.clone()))?;
        if d["frozen"] == true {
            return Err(StoreError::Immutable(format!(
                "{doc_id} documents a frozen release"
            )));
        }
        let ekey = edge_key("has_version", &doc_id, &vid);
        let state = self
            .aql(
                "FOR e IN @@has_version FILTER e._key == @k RETURN e.state",
                json!({"k": ekey}),
            )
            .await?;
        if state.first() != Some(&json!("candidate")) {
            return Err(StoreError::Invalid(format!(
                "{vid} is not a proposed revision"
            )));
        }
        let patch = if accept {
            json!({"state": "accepted", "accepted_at": now_iso()})
        } else {
            json!({"state": "discarded", "discarded_at": now_iso()})
        };
        self.db.patch("has_version", &ekey, &patch, None).await?;
        if accept {
            let title = d["title"].as_str().unwrap_or_default().to_string();
            self.make_current(crate::key_of(&doc_id), &vid, &title)
                .await?;
        }
        tracing::debug!(
            "{by} {} {vid}",
            if accept { "accepted" } else { "discarded" }
        );
        let node = d["node"].as_str().unwrap_or_default().to_string();
        self.document_of(&node, None).await
    }

    // ------------------------------------------------------------------ reading

    /// The project document, read by its key: one indexed read of one document, no walk
    /// (DOC-9, C6.4). Returns the view and what the read cost (ArangoDB's own counters).
    pub async fn project_document(&self) -> Result<(Value, Value)> {
        let node = self.project_node()?;
        let key = self.db.pkey(&doc_local_key(&node))?;
        let (rows, stats) = self
            .db
            .aql_with_stats(
                "FOR d IN @@docs FILTER d._key == @k RETURN d",
                json!({"k": key}),
            )
            .await?;
        let cost = json!({
            "documents": rows.len(), "scanned_index": stats["scannedIndex"],
            "scanned_full": stats["scannedFull"],
        });
        let view = match rows.first() {
            Some(d) if d["state"] != "retired" => doc_view(d, &node, None),
            _ => json!({"exists": false, "node": node, "kind": "readme"}),
        };
        Ok((view, cost))
    }

    /// The document of a node as the UI shows it: its sanitised HTML, who wrote it, whether it
    /// is stale (with the version it was written against and the current one), proposals
    /// waiting on top, and its children (titles only; each child is read when it is opened).
    ///
    /// With a **frozen** `release`, a node's document is the revision that release pinned, and
    /// the children are the release's.
    pub async fn document_of(&self, node: &str, release: Option<&str>) -> Result<Value> {
        let node = self.doc_node(node)?;
        let release = match release {
            Some(r) => Some(self.release_id(r)?),
            None if coll_of(&node) == "releases" => Some(node.clone()),
            None => None,
        };
        let frozen_pins = match &release {
            Some(r) => self.release_pins(r).await?,
            None => None,
        };
        let mut view = match (&frozen_pins, coll_of(&node)) {
            (Some(pins), c) if c != "releases" => self.pinned_view(&node, pins).await?,
            _ => self.live_view(&node).await?,
        };
        if let Some(r) = &release {
            let rel = self.get_node(r).await?;
            view["release"] = json!({"id": r, "label": rel["label"], "state": rel["state"]});
            // an open release shows its documents as they stand (C6.2)
            view["final"] = json!(rel["state"] == "frozen");
        }
        view["children"] = json!(
            self.document_children_with(&node, release.as_deref(), frozen_pins.as_ref())
                .await?
        );
        Ok(view)
    }

    async fn live_view(&self, node: &str) -> Result<Value> {
        let doc_id = self.db.pid("docs", &doc_local_key(node))?;
        let Some(d) = self
            .doc_by_id(&doc_id)
            .await?
            .filter(|d| d["state"] != "retired")
        else {
            return Ok(json!({
                "exists": false, "node": node, "kind": doc_kind(node),
                "title": self.doc_title(node).await?, "stale": false,
                "current_version": self.node_version_now(node).await?,
            }));
        };
        let now = self.node_version_now(node).await?;
        let mut view = doc_view(&d, node, now.as_deref());
        let proposals = self
            .aql(
                "FOR e IN @@has_version FILTER e._from == @d AND e.state == 'candidate'
                   LET v = DOCUMENT(e._to) SORT e.seq DESC
                   RETURN {version: v._id, written_by: v.written_by, written_at: v.created_at,
                           written_against: v.written_against, reason: v.reason, body: v.body}",
                json!({"d": doc_id}),
            )
            .await?;
        view["proposals"] = json!(proposals
            .into_iter()
            .map(|mut p| {
                let id = p["version"].as_str().unwrap_or_default().to_string();
                p["html"] = json!(render_cached(&id, p["body"].as_str().unwrap_or_default()));
                p
            })
            .collect::<Vec<_>>());
        Ok(view)
    }

    async fn pinned_view(&self, node: &str, pins: &BTreeMap<String, String>) -> Result<Value> {
        let Some(vid) = pins.get(node) else {
            return Ok(json!({
                "exists": false, "node": node, "kind": doc_kind(node),
                "title": self.doc_title(node).await.unwrap_or_default(), "stale": false,
                "pinned": true,
            }));
        };
        let v = self
            .db
            .get("doc_versions", crate::key_of(vid), None)
            .await?;
        let d = self
            .doc_by_id(v["doc"].as_str().unwrap_or_default())
            .await?
            .unwrap_or(Value::Null);
        Ok(json!({
            "exists": true, "id": v["doc"], "node": node, "kind": doc_kind(node),
            "title": d["title"], "state": d["state"], "version": vid,
            "html": render_cached(vid, v["body"].as_str().unwrap_or_default()),
            "written_by": v["written_by"], "written_at": v["created_at"],
            "written_against": v["written_against"], "human": v["human"] == true,
            "stale": false, "pinned": true, "proposals": [],
        }))
    }

    /// The revisions a frozen release pinned (`None` for an open release).
    pub(crate) async fn release_pins(
        &self,
        release: &str,
    ) -> Result<Option<BTreeMap<String, String>>> {
        let doc_id = self.db.pid("docs", &doc_local_key(release))?;
        let Some(d) = self.doc_by_id(&doc_id).await? else {
            return Ok(None);
        };
        if d["frozen"] != true {
            return Ok(None);
        }
        let Some(cur) = d["current"].as_str() else {
            return Ok(Some(BTreeMap::new()));
        };
        let v = self
            .db
            .get("doc_versions", crate::key_of(cur), None)
            .await?;
        Ok(Some(
            serde_json::from_value(v["pins"].clone()).unwrap_or_default(),
        ))
    }

    /// The children of a documented node, from the release tree (`contains`), never from the
    /// parent's text (DOC-14): for the project and a release its contexts, then containers,
    /// then components, down to the configured depth (DOC-16). One level only.
    pub async fn document_children(&self, node: &str, release: Option<&str>) -> Result<Vec<Value>> {
        let node = self.doc_node(node)?;
        let release = match release {
            Some(r) => Some(self.release_id(r)?),
            None if coll_of(&node) == "releases" => Some(node.clone()),
            None => None,
        };
        let pins = match &release {
            Some(r) => self.release_pins(r).await?,
            None => None,
        };
        self.document_children_with(&node, release.as_deref(), pins.as_ref())
            .await
    }

    async fn document_children_with(
        &self,
        node: &str,
        release: Option<&str>,
        pins: Option<&BTreeMap<String, String>>,
    ) -> Result<Vec<Value>> {
        let t = self.tree(release).await?;
        let project = self.db.require_project()?;
        let depth = self.documentation_depth(&project).await?;
        let levels = levels_for(&depth);
        let project_node = self.project_node()?;
        let ids: Vec<String> = tree_children(&t, node, &project_node)
            .into_iter()
            .filter(|c| levels.contains(&coll_of(c)))
            .collect();
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let titles = self
            .aql(
                "FOR id IN @ids LET n = DOCUMENT(id) FILTER n != null
                   RETURN {id, title: n.title || n.name || n.display_name}",
                json!({"ids": ids}),
            )
            .await?;
        let keys: Vec<String> = ids
            .iter()
            .map(|i| self.db.pkey(&doc_local_key(i)))
            .collect::<Result<_>>()?;
        let docs = self
            .aql(
                "FOR d IN @@docs FILTER d._key IN @keys AND d.state == 'active' AND d.current != null
                   RETURN {node: d.node, wa: d.rendered.written_against}",
                json!({"keys": keys}),
            )
            .await?;
        let mut out: Vec<Value> = titles
            .iter()
            .map(|r| {
                let id = r["id"].as_str().unwrap_or_default();
                let live = docs.iter().find(|d| d["node"] == json!(id));
                let (has_doc, stale) = match pins {
                    Some(p) => (p.contains_key(id), false),
                    None => (
                        live.is_some(),
                        live.is_some_and(|d| {
                            d["wa"].as_str().is_some() && d["wa"].as_str() != t.version(id)
                        }),
                    ),
                };
                json!({"node": id, "title": r["title"], "level": level_name(id),
                       "has_doc": has_doc, "stale": stale})
            })
            .collect();
        out.sort_by(|a, b| {
            a["title"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b["title"].as_str().unwrap_or("").to_lowercase())
        });
        Ok(out)
    }

    /// Every revision of a node's document, newest first, with its state (`accepted`, or
    /// `proposed` for a revision waiting on top of a person's, or `discarded`).
    pub async fn document_revisions(&self, node: &str) -> Result<Vec<Value>> {
        let node = self.doc_node(node)?;
        let doc_id = self.db.pid("docs", &doc_local_key(&node))?;
        let cur = self
            .doc_by_id(&doc_id)
            .await?
            .map(|d| d["current"].clone())
            .unwrap_or(Value::Null);
        let rows = self
            .aql(
                "FOR e IN @@has_version FILTER e._from == @d LET v = DOCUMENT(e._to) SORT e.seq DESC
                   RETURN {version: v._id, seq: e.seq,
                           state: e.state == 'candidate' ? 'proposed' : e.state,
                           body: v.body, written_by: v.written_by, written_at: v.created_at,
                           written_against: v.written_against, human: v.human == true,
                           content_hash: v.content_hash, work_item: v.work_item,
                           reason: v.reason, pins: v.pins}",
                json!({"d": doc_id}),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|mut r| {
                r["current"] = json!(r["version"] == cur);
                r
            })
            .collect())
    }

    /// The documentation state of every documentable node of the current release, for the
    /// buttons on the graph (C6.8): `current`, `stale` or `none`, with the versions.
    pub async fn document_status(&self) -> Result<Value> {
        let project = self.db.require_project()?;
        let t = self.tree(None).await?;
        let levels = levels_for(&self.documentation_depth(&project).await?);
        let docs = self
            .aql(
                "FOR d IN @@docs FILTER d.state == 'active' AND d.current != null
                   LET proposed = LENGTH(FOR e IN @@has_version FILTER e._from == d._id
                                           AND e.state == 'candidate' RETURN 1)
                   RETURN {node: d.node, wa: d.rendered.written_against, proposed}",
                json!({}),
            )
            .await?;
        let by_node: BTreeMap<&str, &Value> = docs
            .iter()
            .filter_map(|d| Some((d["node"].as_str()?, d)))
            .collect();
        let mut out = serde_json::Map::new();
        for (node, version) in &t.version_of {
            if !DOCUMENTABLE.contains(&coll_of(node)) {
                continue;
            }
            let entry = match by_node.get(node.as_str()) {
                Some(d) => {
                    let stale = d["wa"].as_str().is_some_and(|w| w != version);
                    json!({"state": if stale { "stale" } else { "current" },
                           "written_against": d["wa"], "current_version": version,
                           "proposed": d["proposed"]})
                }
                // below the configured depth a node is simply not documented
                None if !levels.contains(&coll_of(node)) => continue,
                None => json!({"state": "none", "current_version": version}),
            };
            out.insert(node.clone(), entry);
        }
        // the project and the releases: their documents never go stale
        for d in docs.iter().filter(|d| {
            matches!(
                coll_of(d["node"].as_str().unwrap_or("")),
                "projects" | "releases"
            )
        }) {
            out.insert(
                d["node"].as_str().unwrap_or_default().to_string(),
                json!({"state": "current"}),
            );
        }
        Ok(Value::Object(out))
    }

    /// The `documentation_depth` of a project (DOC-7; default `components`).
    pub async fn documentation_depth(&self, project: &str) -> Result<String> {
        let v = self.setting(project, "documentation_depth").await?;
        Ok(v.as_str()
            .filter(|d| DOC_DEPTHS.contains(d))
            .unwrap_or("components")
            .to_string())
    }

    // ------------------------------------------------------------------ project document

    /// The project document's body, drawn from the philosophy (DOC-2): the project's name and
    /// description, the philosophy text, and the place where its contexts appear.
    async fn project_body(&self) -> Result<String> {
        let p = self.db.require_project()?;
        let reg = self
            .g_get(crate::schema::PROJECTS, &p)
            .await?
            .unwrap_or(Value::Null);
        let name = reg["name"].as_str().unwrap_or(&p);
        let description = reg["description"].as_str().unwrap_or("").trim();
        let philosophy = self
            .get_philosophy()
            .await?
            .and_then(|d| d["text"].as_str().map(str::to_string))
            .unwrap_or_default();
        let mut body = format!("# {name}\n\n");
        if !description.is_empty() {
            body.push_str(description);
            body.push_str("\n\n");
        }
        body.push_str("## Philosophy\n\n");
        if philosophy.trim().is_empty() {
            body.push_str("No philosophy has been written yet.\n\n");
        } else {
            body.push_str(philosophy.trim());
            body.push_str("\n\n");
        }
        body.push_str(markdown::CHILDREN_DIRECTIVE);
        body.push('\n');
        Ok(body)
    }

    /// Make sure the project has its document (it exists from project creation, DOC-2).
    pub async fn ensure_project_document(&self) -> Result<()> {
        let node = self.project_node()?;
        let doc_id = self.db.pid("docs", &doc_local_key(&node))?;
        if self.doc_by_id(&doc_id).await?.is_some() {
            return Ok(());
        }
        self.refresh_project_document().await
    }

    /// Rewrite the project document from the philosophy. A person's edit of the document is
    /// kept: nothing is written over it.
    pub async fn refresh_project_document(&self) -> Result<()> {
        let node = self.project_node()?;
        let w = DocWrite {
            body: self.project_body().await?,
            by: SYSTEM_AUTHOR.into(),
            ..Default::default()
        };
        self.put_revision(&node, &w, None, OverHuman::Skip).await?;
        Ok(())
    }

    // ------------------------------------------------------------------ release documents

    /// A release document's body (DOC-3): what was done (the work accepted into the release,
    /// from the work items' own records) and the place where its contents appear. The hub
    /// writes it; no model is involved.
    async fn release_body(&self, release: &str) -> Result<String> {
        let rel = self.get_node(release).await?;
        let project = self.db.require_project()?;
        let label = rel["label"].as_str().unwrap_or("");
        let mut body = format!("# Release {label}");
        if let Some(n) = rel["name"].as_str().filter(|n| !n.is_empty()) {
            body.push_str(&format!(": {n}"));
        }
        body.push_str("\n\n");
        if let Some(b) = rel["based_on"].as_str() {
            if let Ok(base) = self.get_node(b).await {
                body.push_str(&format!(
                    "Based on release {}.\n\n",
                    base["label"].as_str().unwrap_or(b)
                ));
            }
        }
        let work = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.proposal.state == 'accepted'
                   AND w.proposal.accepted_into == @r
                   SORT w.proposal.accepted_at
                   RETURN {title: w.proposal.title || w.title, key: w._key}",
                json!({"@w": WORK_ITEMS, "p": project, "r": release}),
            )
            .await?;
        body.push_str("## What was done\n\n");
        if work.is_empty() {
            body.push_str("Nothing has been accepted into this release yet.\n\n");
        } else {
            for w in &work {
                let title = w["title"]
                    .as_str()
                    .unwrap_or("work item")
                    .replace('\n', " ");
                body.push_str(&format!(
                    "- {} (`{}`)\n",
                    title.trim(),
                    w["key"].as_str().unwrap_or("")
                ));
            }
            body.push('\n');
        }
        body.push_str("## What it contains\n\n");
        body.push_str(markdown::CHILDREN_DIRECTIVE);
        body.push('\n');
        Ok(body)
    }

    /// Create or bring up to date the document of an open release (created with the release,
    /// DOC-3). Nothing happens to a frozen one.
    pub async fn refresh_release_document(&self, release: &str) -> Result<()> {
        let release = self.release_id(release)?;
        let doc_id = self.db.pid("docs", &doc_local_key(&release))?;
        if self
            .doc_by_id(&doc_id)
            .await?
            .is_some_and(|d| d["frozen"] == true)
        {
            return Ok(());
        }
        let w = DocWrite {
            body: self.release_body(&release).await?,
            by: SYSTEM_AUTHOR.into(),
            ..Default::default()
        };
        self.put_revision(&release, &w, None, OverHuman::Skip)
            .await?;
        Ok(())
    }

    /// Freeze a release's document with the release (DOC-3, DOC-15): one last revision that
    /// pins the current revision of every document in the release's tree, then the document
    /// takes no more revisions. Reading a child through the frozen release shows the pinned
    /// revision, whatever is written later.
    pub async fn freeze_release_document(&self, release: &str, by: &str) -> Result<Value> {
        let release = self.release_id(release)?;
        let doc_id = self.db.pid("docs", &doc_local_key(&release))?;
        if let Some(d) = self.doc_by_id(&doc_id).await? {
            if d["frozen"] == true {
                return Ok(d);
            }
        }
        let t = self.tree(Some(&release)).await?;
        let nodes: Vec<&String> = t
            .version_of
            .keys()
            .filter(|n| DOCUMENTABLE.contains(&coll_of(n)))
            .collect();
        let keys: Vec<String> = nodes
            .iter()
            .map(|n| self.db.pkey(&doc_local_key(n)))
            .collect::<Result<_>>()?;
        let pins: BTreeMap<String, String> = self
            .aql(
                "FOR d IN @@docs FILTER d._key IN @keys AND d.state == 'active' AND d.current != null
                   RETURN [d.node, d.current]",
                json!({"keys": keys}),
            )
            .await?
            .into_iter()
            .filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_str()?.to_string())))
            .collect();
        // a person's text is kept; otherwise the summary is brought up to date first
        let existing = self.doc_by_id(&doc_id).await?;
        let human = existing
            .as_ref()
            .is_some_and(|d| d["rendered"]["human"] == true);
        let body = match (&existing, human) {
            (Some(d), true) => {
                let cur = d["current"].as_str().unwrap_or_default();
                self.db
                    .get("doc_versions", crate::key_of(cur), None)
                    .await?["body"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            }
            _ => self.release_body(&release).await?,
        };
        let w = DocWrite {
            body,
            by: by.to_string(),
            human,
            ..Default::default()
        };
        self.put_revision(&release, &w, Some(&pins), OverHuman::Replace)
            .await?;
        self.db
            .patch(
                "docs",
                crate::key_of(&doc_id),
                &json!({"frozen": true, "updated_at": now_iso()}),
                None,
            )
            .await
    }

    // ------------------------------------------------------------------ the documentation agent

    /// Nodes of the current release whose document is missing or stale, down to the
    /// configured depth, deepest level first (so a parent is rolled up after its children).
    /// A stale document that already has a proposal written against the node's current
    /// version is not listed again.
    pub async fn documentation_backlog(&self) -> Result<Vec<Value>> {
        let project = self.db.require_project()?;
        let levels = levels_for(&self.documentation_depth(&project).await?);
        let t = self.tree(None).await?;
        let docs = self
            .aql(
                "FOR d IN @@docs FILTER d.kind == 'node_doc' AND d.state == 'active' AND d.current != null
                   LET proposed = (FOR e IN @@has_version FILTER e._from == d._id AND e.state == 'candidate'
                                     RETURN DOCUMENT(e._to).written_against)
                   RETURN {node: d.node, wa: d.rendered.written_against, proposed}",
                json!({}),
            )
            .await?;
        let by_node: BTreeMap<&str, &Value> = docs
            .iter()
            .filter_map(|d| Some((d["node"].as_str()?, d)))
            .collect();
        let mut out = Vec::new();
        for (node, version) in &t.version_of {
            let Some(rank) = levels.iter().position(|l| *l == coll_of(node)) else {
                continue;
            };
            let reason = match by_node.get(node.as_str()) {
                None => "missing",
                Some(d) if d["wa"].as_str() == Some(version.as_str()) => continue,
                Some(d)
                    if d["proposed"].as_array().is_some_and(|a| {
                        a.iter().any(|p| p.as_str() == Some(version.as_str()))
                    }) =>
                {
                    continue
                }
                Some(_) => "stale",
            };
            out.push((
                rank,
                json!({"node": node, "level": level_name(node), "reason": reason,
                                   "current_version": version}),
            ));
        }
        out.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1["node"].as_str().cmp(&b.1["node"].as_str()))
        });
        Ok(out.into_iter().map(|x| x.1).collect())
    }

    /// Queue the documentation agent for every node in the backlog: one work item per node
    /// (DOC-5: it reads one node at a time), deepest level first. Called after a work item's
    /// tests passed and its proposal was accepted; `source` is that work item, whose change
    /// log becomes the reason. A node that already has an open documentation item is skipped.
    pub async fn queue_documentation(&self, source: Option<&str>) -> Result<Vec<Value>> {
        let project = self.db.require_project()?;
        let backlog = self.documentation_backlog().await?;
        if backlog.is_empty() {
            return Ok(vec![]);
        }
        let open: Vec<String> = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.agent_type == @t
                   AND w.state IN ['queued', 'claimed', 'waiting', 'blocked']
                   RETURN w.target",
                json!({"@w": WORK_ITEMS, "p": project, "t": DOC_AGENT}),
            )
            .await?
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let change_log = match source {
            Some(s) => self.work_item_change_log(s).await.unwrap_or_default(),
            None => String::new(),
        };
        let mut out = Vec::new();
        for b in backlog {
            let node = b["node"].as_str().unwrap_or_default();
            if open.iter().any(|t| t == node) {
                continue;
            }
            // deeper levels first: a parent's roll-up reads its children's fresh documents
            let rank = DOC_DEPTHS
                .iter()
                .position(|l| *l == coll_of(node))
                .unwrap_or(0) as i64;
            out.push(
                self.enqueue(&NewWorkItem {
                    project: project.clone(),
                    agent_type: DOC_AGENT.into(),
                    kind: "document_node".into(),
                    target: Some(node.to_string()),
                    priority: PRIORITY_LOW + rank,
                    task: json!({"source_work_item": source, "change_log": change_log,
                                 "reason": b["reason"]}),
                    requested_by: Some("after-acceptance".into()),
                    ..Default::default()
                })
                .await?,
            );
        }
        Ok(out)
    }

    /// The change log a coding agent left on its work item: the proposal's title, description
    /// and activity notes, as text.
    pub async fn work_item_change_log(&self, work_item: &str) -> Result<String> {
        let w = self.work_item(crate::key_of(work_item)).await?;
        let p = &w["proposal"];
        let mut out = String::new();
        if let Some(t) = p["title"].as_str().or(w["title"].as_str()) {
            out.push_str(t.trim());
            out.push('\n');
        }
        if let Some(d) = p["description"].as_str().filter(|d| !d.trim().is_empty()) {
            out.push_str(d.trim());
            out.push('\n');
        }
        for a in p["activity"].as_array().cloned().unwrap_or_default() {
            if let Some(m) = a["message"].as_str() {
                out.push_str(&format!(
                    "- {}: {}\n",
                    a["role"].as_str().unwrap_or("agent"),
                    m.trim()
                ));
            }
        }
        for h in w["history"].as_array().cloned().unwrap_or_default() {
            if let Some(m) = h["change_log"].as_str() {
                out.push_str(&format!("- {}\n", m.trim()));
            }
        }
        Ok(out.trim().to_string())
    }

    /// What the documentation agent is given for one node (DOC-5, DOC-6). At the deepest
    /// documented level it is the code beneath the node, read cold. Above that it is the
    /// children's documents and **no code**: a container is built from its components'
    /// documents through `summarizes`.
    pub async fn documentation_input(&self, node: &str) -> Result<Value> {
        let node = self.doc_node(node)?;
        let project = self.db.require_project()?;
        let depth = self.documentation_depth(&project).await?;
        let levels = levels_for(&depth);
        let t = self.tree(None).await?;
        let version = t.version(&node).map(str::to_string);
        let n = self.get_node(&node).await?;
        let deepest = levels.last().copied().unwrap_or("components");
        let read_code = coll_of(&node) == "code" || coll_of(&node) == deepest;
        let mut code = Vec::new();
        let mut children = Vec::new();
        if read_code {
            let mut code_nodes: Vec<String> = if coll_of(&node) == "code" {
                vec![node.clone()]
            } else {
                t.descendants(&node)
                    .into_iter()
                    .filter(|d| coll_of(d) == "code")
                    .collect()
            };
            code_nodes.sort();
            let vids: Vec<&str> = code_nodes.iter().filter_map(|c| t.version(c)).collect();
            code = self
                .aql(
                    "FOR id IN @vids LET v = DOCUMENT(id) FILTER v != null LET n = DOCUMENT(v.node)
                       SORT n.display_name
                       RETURN {name: n.display_name, kind: v.kind, language: v.language,
                               signature: v.signature, body: v.body, body_ref: v.body_ref}",
                    json!({"vids": vids}),
                )
                .await?;
            // a large body lives in the object store (H-3): the agent reads the source, never
            // an empty body; a body that cannot be fetched fails the read
            for c in code.iter_mut() {
                self.hydrate_source(c).await?;
                if let Some(o) = c.as_object_mut() {
                    o.remove("body_ref");
                }
            }
        } else {
            let project_node = self.project_node()?;
            let kids: Vec<String> = tree_children(&t, &node, &project_node)
                .into_iter()
                .filter(|c| levels.contains(&coll_of(c)))
                .collect();
            let keys: Vec<String> = kids
                .iter()
                .map(|i| self.db.pkey(&doc_local_key(i)))
                .collect::<Result<_>>()?;
            children = self
                .aql(
                    "FOR d IN @@docs FILTER d._key IN @keys AND d.state == 'active' AND d.current != null
                       LET v = DOCUMENT(d.current) SORT d.title
                       RETURN {node: d.node, title: d.title, body: v.body}",
                    json!({"keys": keys}),
                )
                .await?;
        }
        let doc_id = self.db.pid("docs", &doc_local_key(&node))?;
        let existing = self
            .doc_by_id(&doc_id)
            .await?
            .filter(|d| d["state"] != "retired");
        let current_body = match existing.as_ref().and_then(|d| d["current"].as_str()) {
            Some(cur) => self
                .db
                .get("doc_versions", crate::key_of(cur), None)
                .await?["body"]
                .as_str()
                .map(str::to_string),
            None => None,
        };
        Ok(json!({
            "node": node, "level": level_name(&node),
            "title": n["title"].as_str().or(n["name"].as_str()).or(n["display_name"].as_str()),
            "description": n["description"], "version": version,
            "mode": if read_code { "code" } else { "rollup" },
            "code": code, "children": children, "current_body": current_body,
            "human_authored": existing.as_ref().is_some_and(|d| d["rendered"]["human"] == true),
        }))
    }
}

/// The singular level of a node id (`components/x` → `component`).
fn level_name(id: &str) -> &'static str {
    match coll_of(id) {
        "projects" => "project",
        "releases" => "release",
        "contexts" => "context",
        "containers" => "container",
        "components" => "component",
        "code" => "code",
        _ => "node",
    }
}

/// The child nodes of a documented node in a release tree: for the project and a release, the
/// nodes directly beneath the root.
pub(crate) fn tree_children(t: &TreeIndex, node: &str, project_node: &str) -> Vec<String> {
    match coll_of(node) {
        "projects" | "releases" => t
            .parent
            .iter()
            .filter(|(_, p)| p.as_str() == project_node)
            .map(|(n, _)| n.clone())
            .collect(),
        _ => t.child_nodes(node),
    }
}

/// A document as the API returns it, from its `docs` node alone (the rendered cache carries
/// everything the page shows). `node_version` is the documented node's version now; the
/// document is stale when it was written against another one.
fn doc_view(d: &Value, node: &str, node_version: Option<&str>) -> Value {
    let r = &d["rendered"];
    let wa = r["written_against"].as_str();
    let stale = match (wa, node_version) {
        (Some(w), Some(now)) => w != now,
        _ => false,
    };
    json!({
        "exists": d["current"].is_string(), "id": d["_id"], "node": node, "kind": d["kind"],
        "title": d["title"], "state": d["state"], "version": d["current"],
        "html": r["html"], "written_by": r["written_by"], "written_at": r["written_at"],
        "written_against": wa, "human": r["human"] == true, "frozen": d["frozen"] == true,
        "stale": stale, "current_version": node_version, "proposals": [],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_levels() {
        assert_eq!(doc_local_key("projects/shop"), "readme");
        assert_eq!(doc_local_key("releases/shop.r3"), "rel-r3");
        let k = doc_local_key("contexts/shop.billing");
        assert!(k.starts_with("d-") && k.len() == 26, "{k}");
        assert_eq!(k, doc_local_key("contexts/shop.billing"));
        assert_ne!(k, doc_local_key("containers/shop.billing"));
        assert_eq!(doc_kind("projects/shop"), "readme");
        assert_eq!(doc_kind("releases/shop.r1"), "release_doc");
        assert_eq!(doc_kind("code/shop.x"), "node_doc");
        assert_eq!(levels_for("contexts"), &["contexts"]);
        assert_eq!(
            levels_for("components"),
            &["contexts", "containers", "components"]
        );
        assert_eq!(levels_for("code").len(), 4);
        // an unknown value falls back to the default
        assert_eq!(levels_for("nonsense").len(), 3);
    }

    #[test]
    fn staleness_is_computed_from_the_versions() {
        let d = json!({"_id": "docs/p.d-1", "kind": "node_doc", "title": "T", "state": "active",
                       "current": "doc_versions/p.v1",
                       "rendered": {"html": "<p>x</p>", "written_against": "component_versions/p.a"}});
        let fresh = doc_view(&d, "components/p.c", Some("component_versions/p.a"));
        assert_eq!(fresh["stale"], false);
        let stale = doc_view(&d, "components/p.c", Some("component_versions/p.b"));
        assert_eq!(stale["stale"], true);
        assert_eq!(stale["written_against"], "component_versions/p.a");
        assert_eq!(stale["current_version"], "component_versions/p.b");
        // nothing about staleness is in the stored document
        assert!(d.get("stale").is_none());
    }
}
