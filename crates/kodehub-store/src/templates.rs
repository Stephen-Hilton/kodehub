//! Templates (UI review 18.5, D-184): a C4 subtree saved for reuse, found by words or by idea,
//! and brought into other projects by link or by copy (clone).
//!
//! **Where a template lives.** Each template has its own project, marked `template` and never
//! listed among projects. Saving copies the subtree (its nodes, their current versions and the
//! lines between them) into that project and freezes a release there: the template's versions
//! are its project's frozen releases, so a link can follow the newest one or stay on one.
//! The catalog entry (collection `templates`) holds what search needs: title, description,
//! owner (a user, or an org whose members all see it), what may be done with it, the items it
//! holds, a search text (names, descriptions, signatures, code) behind an ArangoSearch view, and
//! one vector per embedding model.
//!
//! **Clone** copies a version of the subtree into the importing project: the copies are the
//! project's own (they record `from_template`). A code name already taken there gets a suffix
//! (display names are unique per language in a project).
//!
//! **Link** draws a `linked_with` edge from the project (or a box of it) to the template's root
//! in the template's project: the one edge that crosses projects. The linking project sees the
//! subtree (the newest version, or the one pinned) and cannot change it; it can turn the link into
//! a clone at any time. Brought in, a template's root sits in the project itself (misplaced, D-183)
//! unless it is a context, until a person gives it a parent.

use std::collections::{BTreeMap, BTreeSet};

use kodehub_core::model::now_iso;
use reqwest::Method;
use serde_json::{json, Value};

use crate::embeddings::{EmbedConfig, Purpose};
use crate::tree::{version_collection, TreeChanges};
use crate::{key_of, slug, Principal, Result, Store, StoreError};

pub const TEMPLATES: &str = "templates";
pub const LINKED_WITH: &str = "linked_with";
pub const VIEW: &str = "templates_view";
/// How much text goes into a template's embedding (the local model reads about 2,000 tokens).
const EMBED_CHARS: usize = 6000;
/// How much text is kept for word search.
const SEARCH_CHARS: usize = 200_000;

const C4: [&str; 3] = ["contexts", "containers", "components"];
const COPIED: [&str; 5] = ["contexts", "containers", "components", "code", "tests"];
/// Identity fields that belong to where a node is, not to what it is: not copied.
const NOT_COPIED: &[&str] = &[
    "_id",
    "_rev",
    "_key",
    "project",
    "created_at",
    "created_by",
    "updated_at",
    "lifecycle",
    "expired_at",
    "expired_by",
    "expired_release",
    "expired_with",
    "expires_at",
    "expires_by",
    "planned_by",
    "planned_parent",
    "approval",
    "approval_rationale",
    "requested_by",
    "decided_at",
    "decided_by",
    "note",
    "work_item",
    "candidates",
    "validity",
    "retired_at",
    "from_template",
];

fn coll_of(id: &str) -> &str {
    id.split_once('/').map(|x| x.0).unwrap_or_default()
}

fn level_of(coll: &str) -> &'static str {
    match coll {
        "contexts" => "context",
        "containers" => "container",
        "components" => "component",
        "tests" => "test",
        _ => "code",
    }
}

fn label_of(doc: &Value) -> String {
    doc["display_name"]
        .as_str()
        .or(doc["title"].as_str())
        .or(doc["name"].as_str())
        .unwrap_or_else(|| doc["_key"].as_str().unwrap_or_default())
        .to_string()
}

/// How a copy names its nodes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CopyMode {
    /// Into a template's own project: the same keys, so saving again updates it.
    Sync,
    /// Into a project that uses it: new keys where the old ones are taken.
    Fresh,
}

/// What a copy did.
#[derive(Default, Debug)]
pub struct Copied {
    /// Source node id → copy's node id.
    pub map: BTreeMap<String, String>,
    pub root: String,
    /// Code renamed because the name was taken: (old, new).
    pub renamed: Vec<(String, String)>,
}

/// Create the ArangoSearch view over the catalog (idempotent).
pub async fn bootstrap_templates(db: &crate::arango::Arango) -> Result<()> {
    let body = json!({
        "name": VIEW, "type": "arangosearch",
        "links": {TEMPLATES: {"includeAllFields": false, "fields": {
            "title": {"analyzers": ["text_en", "identity"]},
            "description": {"analyzers": ["text_en"]},
            "search_text": {"analyzers": ["text_en"]},
            "level": {"analyzers": ["identity"]},
        }}},
    });
    match db.db_raw(Method::POST, "/_api/view", Some(&body)).await {
        Ok(_) => Ok(()),
        Err(StoreError::Arango { num: 1207, .. }) => Ok(()),
        Err(e) => Err(e),
    }
}

impl Store {
    // ------------------------------------------------------------------ copying a subtree

    /// Copy `root` and everything beneath it, as release `from_release` of this store's project
    /// has them, into `dst`'s open release, under `parent` (the project when `None`).
    #[allow(clippy::too_many_arguments)]
    pub async fn copy_subtree(
        &self,
        from_release: &str,
        root: &str,
        dst: &Store,
        parent: Option<&str>,
        mode: CopyMode,
        origin: Option<(&str, &str)>,
        by: &str,
    ) -> Result<Copied> {
        let tree = self.tree(Some(from_release)).await?;
        let root = self.db.qid(root)?;
        if tree.version(&root).is_none() {
            return Err(StoreError::Invalid(format!(
                "{root} is not in that release"
            )));
        }
        // parents before children
        let mut order = vec![root.clone()];
        let mut i = 0;
        while i < order.len() {
            let mut kids = tree.child_nodes(&order[i]);
            kids.sort();
            order.extend(kids);
            i += 1;
        }
        order.retain(|n| COPIED.contains(&coll_of(n)));
        let dst_project = dst.db.require_project()?;
        let dst_project_node = dst.project_node()?;
        let parent = match parent {
            Some(p) => dst.db.qid(p)?,
            None => dst_project_node.clone(),
        };
        let mut out = Copied::default();
        let mut taken_names: BTreeSet<(String, String)> = BTreeSet::new();
        if mode == CopyMode::Fresh {
            for r in dst
                .aql(
                    "FOR s IN UNION((FOR x IN @@code RETURN x), (FOR x IN @@tests RETURN x))
                       RETURN [s.language, s.display_name]",
                    json!({}),
                )
                .await?
            {
                if let (Some(l), Some(n)) = (r[0].as_str(), r[1].as_str()) {
                    taken_names.insert((l.to_string(), n.to_string()));
                }
            }
        }
        let mut ch = TreeChanges::default();
        for n in &order {
            let coll = coll_of(n);
            let local = crate::arango::local_key(key_of(n)).to_string();
            let mut doc = self.get_node(n).await?;
            // where the copy goes, and under which name
            let mut new_local = local.clone();
            if mode == CopyMode::Fresh {
                let mut k = 2;
                loop {
                    let id = dst.db.pid(coll, &new_local)?;
                    let clash_key = dst.get_node(&id).await.is_ok();
                    let clash_name = matches!(coll, "code" | "tests")
                        && taken_names.contains(&(
                            doc["language"].as_str().unwrap_or_default().to_string(),
                            doc["display_name"].as_str().unwrap_or_default().to_string(),
                        ));
                    if !clash_key && !clash_name {
                        break;
                    }
                    new_local = format!("{local}-{k}");
                    if clash_name {
                        let old = doc["display_name"].as_str().unwrap_or_default().to_string();
                        let base = old
                            .trim_end_matches(char::is_numeric)
                            .trim_end_matches('_')
                            .to_string();
                        let renamed = format!("{base}_{k}");
                        doc["display_name"] = json!(renamed);
                        out.renamed.retain(|(o, _)| *o != old);
                        out.renamed.push((old, renamed));
                    }
                    k += 1;
                }
                if matches!(coll, "code" | "tests") {
                    taken_names.insert((
                        doc["language"].as_str().unwrap_or_default().to_string(),
                        doc["display_name"].as_str().unwrap_or_default().to_string(),
                    ));
                }
            }
            let new_id = format!("{coll}/{}", dst.db.pkey(&new_local)?);
            if let Some(m) = doc.as_object_mut() {
                for f in NOT_COPIED {
                    m.remove(*f);
                }
                m.retain(|_, v| !v.is_null());
                m.insert("_key".into(), json!(key_of(&new_id)));
                m.insert("project".into(), json!(dst_project));
                m.insert("created_at".into(), json!(now_iso()));
                m.insert("created_by".into(), json!(by));
                if let Some((t, version)) = origin {
                    m.insert(
                        "from_template".into(),
                        json!({"template": format!("{TEMPLATES}/{t}"), "version": version, "node": n}),
                    );
                }
            }
            dst.db.upsert(coll, &doc, None).await?;
            out.map.insert(n.clone(), new_id.clone());
            let new_parent = if *n == root {
                parent.clone()
            } else {
                let p = tree.parent.get(n).cloned().unwrap_or_default();
                out.map.get(&p).cloned().unwrap_or(parent.clone())
            };
            ch.parents.insert(new_id.clone(), new_parent.clone());
            // the identity edge, so later changes find it where it is
            dst.db
                .insert_ignore(
                    "contains",
                    &json!({"_key": crate::edge_key("contains", &new_parent, &new_id),
                            "_from": new_parent, "_to": new_id}),
                    None,
                )
                .await?;
            let v = tree.version(n).unwrap_or_default().to_string();
            if C4.contains(&coll) {
                let vcoll = version_collection(coll).unwrap_or_default();
                let mut def = self.db.get(vcoll, key_of(&v), None).await?["definition"].clone();
                if def.is_null() {
                    def = crate::c4::c4_definition(coll, &doc);
                }
                ch.defs.insert(new_id.clone(), def);
            } else {
                let vdoc = self.get_node(&v).await?;
                let content = crate::store::version_content_from_doc(&vdoc)?;
                let (vid, _) = dst
                    .put_leaf_version(&new_id, &content, by, None, None)
                    .await?;
                ch.leaves.insert(new_id.clone(), Some(vid));
            }
        }
        // saving a template again: what left the subtree leaves the copy too
        if mode == CopyMode::Sync {
            let cur = dst.tree(None).await?;
            let new_root = out.map.get(&root).cloned().unwrap_or_default();
            let kept: BTreeSet<&String> = out.map.values().collect();
            for old in cur.descendants(&new_root) {
                if kept.contains(&old) {
                    continue;
                }
                if C4.contains(&coll_of(&old)) {
                    ch.removed.insert(old);
                } else {
                    ch.leaves.insert(old, None);
                }
            }
        }
        dst.apply_tree_changes(None, &ch, by, None).await?;
        // the lines between copied nodes (calls, uses, tests, interfaces…)
        let ids: Vec<&String> = out.map.keys().collect();
        let o = kodehub_core::ontology::ontology();
        for e in o.edges.iter().filter(|e| {
            e.scope == kodehub_core::ontology::Scope::Project
                && !matches!(e.name.as_str(), "contains" | "has_version")
        }) {
            let c = &e.name;
            let rows = self
                .aql(
                    &format!("FOR e IN @@{c} FILTER e._from IN @ids AND e._to IN @ids RETURN e"),
                    json!({"ids": ids}),
                )
                .await?;
            for mut r in rows {
                let (Some(f), Some(t)) = (
                    out.map
                        .get(r["_from"].as_str().unwrap_or_default())
                        .cloned(),
                    out.map.get(r["_to"].as_str().unwrap_or_default()).cloned(),
                ) else {
                    continue;
                };
                if let Some(m) = r.as_object_mut() {
                    for k in ["_id", "_rev", "_key", "project"] {
                        m.remove(k);
                    }
                    m.retain(|_, v| !v.is_null());
                    m.insert("_from".into(), json!(f));
                    m.insert("_to".into(), json!(t));
                    m.insert("_key".into(), json!(crate::edge_key(c, &f, &t)));
                }
                dst.db.insert_ignore(c, &r, None).await?;
            }
        }
        out.root = out.map.get(&root).cloned().unwrap_or_default();
        Ok(out)
    }

    // ------------------------------------------------------------------ who may see and use one

    /// Whether `by` may save a template for `owner` (`users/<me>` or an org they belong to).
    async fn may_own(&self, by: &Principal, owner: &str) -> Result<bool> {
        Ok(match owner.split_once('/') {
            Some(("users", u)) => u == by.user,
            Some(("orgs", o)) => self.org_role(o, &by.user).await?.is_some(),
            _ => false,
        })
    }

    /// The owners whose templates `by` sees: themself and their orgs.
    async fn template_owners(&self, by: &Principal) -> Result<Vec<String>> {
        let mut v = vec![format!("users/{}", by.user)];
        for o in self.orgs_of(&by.user).await? {
            if let Some(k) = o["_key"].as_str().or(o["id"].as_str()) {
                v.push(if k.starts_with("orgs/") {
                    k.to_string()
                } else {
                    format!("orgs/{k}")
                });
            }
        }
        Ok(v)
    }

    /// One template, if `by` may see it.
    pub async fn template_for(&self, by: &Principal, key: &str) -> Result<Value> {
        let t = self
            .g_get(TEMPLATES, key)
            .await?
            .ok_or_else(|| StoreError::NotFound(format!("template {key}")))?;
        if !self
            .may_own(by, t["owner"].as_str().unwrap_or_default())
            .await?
        {
            return Err(StoreError::NotFound(format!("template {key}")));
        }
        Ok(t)
    }

    // ------------------------------------------------------------------ saving

    /// Save `node` of `source_project` as a template, or as a new version of the template saved
    /// from it before for the same owner.
    #[allow(clippy::too_many_arguments)]
    pub async fn save_template(
        &self,
        by: &Principal,
        source_project: &str,
        node: &str,
        title: &str,
        description: &str,
        owner: &str,
        allow_link: bool,
        allow_clone: bool,
    ) -> Result<Value> {
        if !allow_link && !allow_clone {
            return Err(StoreError::Invalid(
                "a template allows linking, cloning or both".into(),
            ));
        }
        if !self.may_own(by, owner).await? {
            return Err(StoreError::Invalid(format!(
                "you cannot save templates for {owner}"
            )));
        }
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 120 {
            return Err(StoreError::Invalid(
                "a template needs a title (up to 120 characters)".into(),
            ));
        }
        let src = self.for_project(source_project);
        let node = src.db.qid(node)?;
        let coll = coll_of(&node).to_string();
        if !["contexts", "containers", "components", "code"].contains(&coll.as_str()) {
            return Err(StoreError::Invalid(
                "contexts, containers, components and code are saved as templates".into(),
            ));
        }
        let src_release = src.current_release().await?;
        if src.tree(Some(&src_release)).await?.version(&node).is_none() {
            return Err(StoreError::Invalid(format!(
                "{node} is not in the design yet"
            )));
        }
        let existing = self
            .g_aql(
                "FOR t IN @@t FILTER t.source_project == @p AND t.source_node == @n AND t.owner == @o RETURN t",
                json!({"@t": TEMPLATES, "p": source_project, "n": node, "o": owner}),
            )
            .await?
            .into_iter()
            .next();
        let (key, project) = match &existing {
            Some(t) => (
                t["_key"].as_str().unwrap_or_default().to_string(),
                t["project"].as_str().unwrap_or_default().to_string(),
            ),
            None => {
                let key = format!(
                    "{}-{}",
                    slug(title).chars().take(40).collect::<String>(),
                    &uuid::Uuid::new_v4().simple().to_string()[..6]
                );
                let p = self
                    .create_project(&format!("Template: {title}"), description)
                    .await?;
                let id = p["id"].as_str().unwrap_or_default().to_string();
                let owner_v = match owner.split_once('/') {
                    Some(("orgs", o)) => crate::Owner::Org(o.to_string()),
                    _ => crate::Owner::User(by.user.clone()),
                };
                self.set_project_owner(&id, &owner_v).await?;
                self.db
                    .db_raw(
                        Method::PATCH,
                        &format!("/_api/document/{}/{id}", crate::schema::PROJECTS),
                        Some(&json!({"template": format!("{TEMPLATES}/{key}")})),
                    )
                    .await?;
                (key, id)
            }
        };
        let dst = self.for_project(&project);
        let copied = src
            .copy_subtree(
                &src_release,
                &node,
                &dst,
                None,
                CopyMode::Sync,
                None,
                &by.id(),
            )
            .await?;
        // the version: a frozen release of the template's project
        let open = dst.current_release().await?;
        dst.freeze_release(&open, &by.id(), "template saved")
            .await?;
        let versions: Vec<Value> = dst
            .list_releases()
            .await?
            .into_iter()
            .filter(|r| r["state"] == "frozen")
            .map(|r| json!({"label": r["label"], "release": r["_id"], "at": r["frozen_at"]}))
            .collect();
        let (items, edges, text) = dst.template_contents(&open, &copied.root).await?;
        let mut doc = json!({
            "_key": key, "title": title, "description": description.trim(), "owner": owner,
            "level": level_of(&coll), "project": project, "root": copied.root,
            "allow_link": allow_link, "allow_clone": allow_clone,
            "source_project": source_project, "source_node": node,
            "items": items, "edges": edges,
            "search_text": text.chars().take(SEARCH_CHARS).collect::<String>(),
            "versions": versions,
            "uses": existing.as_ref().map(|t| t["uses"].clone()).filter(|u| !u.is_null()).unwrap_or(json!({"links": 0, "clones": 0})),
            "updated_at": now_iso(),
            "created_at": existing.as_ref().map(|t| t["created_at"].clone()).unwrap_or(json!(now_iso())),
            "created_by": existing.as_ref().map(|t| t["created_by"].clone()).unwrap_or(json!(by.id())),
        });
        // a vector for the local model, and for the saving project's own model when it has one
        let embed_text = format!("{title}\n{}\n{text}", description.trim())
            .chars()
            .take(EMBED_CHARS)
            .collect::<String>();
        let mut vectors = serde_json::Map::new();
        let mut configs = vec![EmbedConfig::local()];
        if let Ok(c) = self.embedding_config(source_project).await {
            if c.id() != configs[0].id() {
                configs.push(c);
            }
        }
        for c in configs {
            match self
                .embed(&c, std::slice::from_ref(&embed_text), Purpose::Document)
                .await
            {
                Ok(v) => {
                    vectors.insert(c.id(), json!(v[0]));
                }
                Err(e) => tracing::warn!("template {key}: no {} embedding: {e}", c.id()),
            }
        }
        doc["embeddings"] = Value::Object(vectors);
        self.db
            .db_raw(
                Method::POST,
                &format!("/_api/document/{TEMPLATES}?overwriteMode=replace"),
                Some(&doc),
            )
            .await?;
        Ok(public(&doc))
    }

    /// What a template holds, as release `release` of this (the template's) project has it:
    /// its items and lines for the preview, and the text word search reads.
    async fn template_contents(
        &self,
        release: &str,
        root: &str,
    ) -> Result<(Vec<Value>, Vec<Value>, String)> {
        let tree = self.tree(Some(release)).await?;
        let mut ids = vec![root.to_string()];
        ids.extend(tree.descendants(root));
        let mut items = Vec::new();
        let mut text = String::new();
        for n in &ids {
            let doc = self.get_node(n).await?;
            let coll = coll_of(n);
            let label = label_of(&doc);
            let v = tree.version(n).unwrap_or_default().to_string();
            let mut hash = tree.content_hash.get(&v).cloned().unwrap_or_default();
            text.push_str(&label);
            text.push('\n');
            if let Some(d) = doc["description"].as_str() {
                text.push_str(d);
                text.push('\n');
            }
            if matches!(coll, "code" | "tests") {
                if let Ok(vd) = self.get_node(&v).await {
                    for f in ["signature", "body"] {
                        if let Some(s) = vd[f].as_str() {
                            text.push_str(s);
                            text.push('\n');
                        }
                    }
                    if hash.is_empty() {
                        hash = vd["content_hash"].as_str().unwrap_or_default().to_string();
                    }
                }
            }
            let parent = if n == root {
                Value::Null
            } else {
                json!(tree.parent.get(n))
            };
            items.push(
                json!({"id": n, "level": level_of(coll), "label": label, "kind": doc["kind"],
                              "language": doc["language"], "parent": parent, "hash": hash}),
            );
        }
        let o = kodehub_core::ontology::ontology();
        let mut edges = Vec::new();
        for e in o.edges.iter().filter(|e| {
            e.scope == kodehub_core::ontology::Scope::Project
                && !matches!(e.name.as_str(), "contains" | "has_version")
        }) {
            let c = &e.name;
            for r in self
                .aql(
                    &format!("FOR e IN @@{c} FILTER e._from IN @ids AND e._to IN @ids RETURN {{source: e._from, target: e._to}}"),
                    json!({"ids": ids}),
                )
                .await?
            {
                edges.push(json!({"source": r["source"], "target": r["target"], "kind": c}));
            }
        }
        Ok((items, edges, text))
    }

    // ------------------------------------------------------------------ finding

    /// Templates `by` may use, found by words, by idea, or both (`mode`: words, ideas, both),
    /// optionally of one level. Without a query: the most used first. Ideas are compared with
    /// `project`'s embedding model; a template not yet embedded with it is embedded on the way.
    pub async fn search_templates(
        &self,
        by: &Principal,
        project: &str,
        q: &str,
        level: Option<&str>,
        mode: &str,
        limit: usize,
    ) -> Result<Vec<Value>> {
        let owners = self.template_owners(by).await?;
        let limit = limit.clamp(1, 100);
        let q = q.trim();
        let level = level.filter(|l| !l.is_empty() && *l != "all");
        let mut scores: BTreeMap<String, (f64, f64)> = BTreeMap::new();
        if q.is_empty() {
            let rows = self
                .g_aql(
                    "FOR t IN @@t FILTER t.owner IN @o AND (@l == null OR t.level == @l)
                       SORT (t.uses.links + t.uses.clones) DESC, t.updated_at DESC LIMIT @n RETURN t._key",
                    json!({"@t": TEMPLATES, "o": owners, "l": level, "n": limit}),
                )
                .await?;
            for (i, k) in rows.iter().enumerate() {
                scores.insert(
                    k.as_str().unwrap_or_default().to_string(),
                    (1.0 - i as f64 * 0.001, 0.0),
                );
            }
        } else {
            if mode != "ideas" {
                let rows = self
                    .g_aql(
                        &format!(
                            "FOR t IN {VIEW} SEARCH ANALYZER(t.title IN TOKENS(@q, 'text_en') OR t.description IN TOKENS(@q, 'text_en')
                                 OR t.search_text IN TOKENS(@q, 'text_en'), 'text_en')
                                 OR STARTS_WITH(t.title, @q)
                               FILTER t.owner IN @o AND (@l == null OR t.level == @l)
                               LET s = BM25(t) SORT s DESC LIMIT @n RETURN [t._key, s]"
                        ),
                        json!({"q": q, "o": owners, "l": level, "n": limit}),
                    )
                    .await?;
                let top = rows
                    .first()
                    .and_then(|r| r[1].as_f64())
                    .unwrap_or(1.0)
                    .max(1e-9);
                for r in rows {
                    let k = r[0].as_str().unwrap_or_default().to_string();
                    scores.entry(k).or_default().0 = r[1].as_f64().unwrap_or(0.0) / top;
                }
            }
            if mode != "words" {
                match self.idea_scores(project, q, &owners, level, limit).await {
                    Ok(rows) => {
                        for (k, s) in rows {
                            scores.entry(k).or_default().1 = s;
                        }
                    }
                    Err(e) => tracing::warn!("template search by idea: {e}"),
                }
            }
        }
        let mut ranked: Vec<(String, f64, f64)> = scores
            .into_iter()
            .map(|(k, (w, i))| (k, w, i))
            // a weak idea match alone is noise
            .filter(|(_, w, i)| q.is_empty() || *w > 0.0 || *i >= 0.45)
            .collect();
        ranked.sort_by(|a, b| {
            (b.1 * 0.5 + b.2)
                .partial_cmp(&(a.1 * 0.5 + a.2))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        ranked.truncate(limit);
        let mut out = Vec::new();
        for (k, w, i) in ranked {
            if let Some(t) = self.g_get(TEMPLATES, &k).await? {
                let mut p = public(&t);
                p["score"] = json!({"words": w, "idea": i});
                out.push(p);
            }
        }
        Ok(out)
    }

    async fn idea_scores(
        &self,
        project: &str,
        q: &str,
        owners: &[String],
        level: Option<&str>,
        limit: usize,
    ) -> Result<Vec<(String, f64)>> {
        let cfg = self.embedding_config(project).await?;
        let m = cfg.id();
        // templates not yet embedded with this model are, now (a few at a time)
        let missing = self
            .g_aql(
                "FOR t IN @@t FILTER t.owner IN @o AND t.embeddings[@m] == null LIMIT 32
                   RETURN {k: t._key, text: CONCAT_SEPARATOR('\n', t.title, t.description, SUBSTRING(t.search_text, 0, @c))}",
                json!({"@t": TEMPLATES, "o": owners, "m": m, "c": EMBED_CHARS}),
            )
            .await?;
        if !missing.is_empty() {
            let texts: Vec<String> = missing
                .iter()
                .map(|r| r["text"].as_str().unwrap_or_default().to_string())
                .collect();
            let vs = self.embed(&cfg, &texts, Purpose::Document).await?;
            for (r, v) in missing.iter().zip(vs) {
                let k = r["k"].as_str().unwrap_or_default();
                self.g_patch(TEMPLATES, k, &json!({"embeddings": {m.clone(): v}}))
                    .await?;
            }
        }
        let qv = self
            .embed(&cfg, &[q.to_string()], Purpose::Query)
            .await?
            .remove(0);
        let rows = self
            .g_aql(
                "FOR t IN @@t FILTER t.owner IN @o AND (@l == null OR t.level == @l) AND t.embeddings[@m] != null
                   LET s = COSINE_SIMILARITY(t.embeddings[@m], @v) SORT s DESC LIMIT @n RETURN [t._key, s]",
                json!({"@t": TEMPLATES, "o": owners, "l": level, "m": m, "v": qv, "n": limit}),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    r[0].as_str().unwrap_or_default().to_string(),
                    r[1].as_f64().unwrap_or(0.0),
                )
            })
            .collect())
    }

    // ------------------------------------------------------------------ bringing one in

    /// The release of a template's project a pin means (`current`: its newest version).
    async fn template_release(&self, t: &Value, pin: &str) -> Result<String> {
        if pin.is_empty() || pin == "current" {
            return t["versions"][0]["release"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| StoreError::Invalid("the template has no version yet".into()));
        }
        let ok = t["versions"]
            .as_array()
            .is_some_and(|v| v.iter().any(|x| x["release"] == pin));
        if !ok {
            return Err(StoreError::Invalid(format!(
                "{pin} is not a version of this template"
            )));
        }
        Ok(pin.to_string())
    }

    /// Bring templates into `project`: each pick is {template, mode: link|clone, pin}. All are
    /// checked before any is brought in.
    pub async fn import_templates(
        &self,
        by: &Principal,
        project: &str,
        picks: &[Value],
    ) -> Result<Vec<Value>> {
        let mut checked = Vec::new();
        for p in picks {
            let key = p["template"].as_str().unwrap_or_default();
            let t = self.template_for(by, key).await?;
            let mode = p["mode"].as_str().unwrap_or("clone");
            match mode {
                "link" if t["allow_link"] == true => {}
                "clone" if t["allow_clone"] == true => {}
                "link" | "clone" => {
                    return Err(StoreError::Invalid(format!(
                        "{} does not allow a {mode}",
                        t["title"].as_str().unwrap_or(key)
                    )))
                }
                _ => return Err(StoreError::Invalid("mode is link or clone".into())),
            }
            let pin = p["pin"].as_str().unwrap_or("current").to_string();
            let release = self.template_release(&t, &pin).await?;
            checked.push((t, mode.to_string(), pin, release));
        }
        let here = self.for_project(project);
        let project_node = here.project_node()?;
        let mut out = Vec::new();
        for (t, mode, pin, release) in checked {
            let key = t["_key"].as_str().unwrap_or_default().to_string();
            let src = self.for_project(t["project"].as_str().unwrap_or_default());
            if mode == "clone" {
                let c = src
                    .copy_subtree(
                        &release,
                        t["root"].as_str().unwrap_or_default(),
                        &here,
                        None,
                        CopyMode::Fresh,
                        Some((&key, &release)),
                        &by.id(),
                    )
                    .await?;
                out.push(json!({"template": key, "mode": "clone", "root": c.root, "nodes": c.map.len(),
                                "renamed": c.renamed.iter().map(|(a, b)| json!({"from": a, "to": b})).collect::<Vec<_>>()}));
                self.count_use(&key, "clones").await?;
            } else {
                let to = t["root"].as_str().unwrap_or_default();
                let ek = crate::edge_key(LINKED_WITH, &project_node, &format!("{to}|{pin}"));
                self.db
                    .db_raw(
                        Method::POST,
                        &format!("/_api/document/{LINKED_WITH}?overwriteMode=replace"),
                        Some(&json!({"_key": ek, "_from": project_node, "_to": to, "consumer": project,
                                     "template": format!("{TEMPLATES}/{key}"), "pin": pin,
                                     "created_at": now_iso(), "created_by": by.id()})),
                    )
                    .await?;
                out.push(
                    json!({"template": key, "mode": "link", "link": ek, "root": to, "pin": pin}),
                );
                self.count_use(&key, "links").await?;
            }
        }
        Ok(out)
    }

    async fn count_use(&self, key: &str, what: &str) -> Result<()> {
        self.g_aql(
            "FOR t IN @@t FILTER t._key == @k
               UPDATE t WITH {uses: MERGE({links: 0, clones: 0}, t.uses, {[@w]: (t.uses[@w] || 0) + 1})} IN @@t",
            json!({"@t": TEMPLATES, "k": key, "w": what}),
        )
        .await?;
        Ok(())
    }

    /// The links of `project`, each with the template it reaches.
    pub async fn project_links(&self, project: &str) -> Result<Vec<Value>> {
        self.g_aql(
            "FOR e IN @@l FILTER e.consumer == @p
               LET t = DOCUMENT(e.template)
               RETURN MERGE(e, {title: t.title, level: t.level, template_project: t.project, versions: t.versions})",
            json!({"@l": LINKED_WITH, "p": project}),
        )
        .await
    }

    async fn link_of(&self, project: &str, key: &str) -> Result<Value> {
        let e = self
            .g_get(LINKED_WITH, key)
            .await?
            .filter(|e| e["consumer"] == project)
            .ok_or_else(|| StoreError::NotFound(format!("link {key}")))?;
        Ok(e)
    }

    /// Give a linked subtree another parent in the linking project (`None`: the project).
    pub async fn move_link(&self, project: &str, key: &str, parent: Option<&str>) -> Result<Value> {
        let e = self.link_of(project, key).await?;
        let here = self.for_project(project);
        let from = match parent.filter(|p| !p.is_empty() && !p.starts_with("projects/")) {
            Some(p) => {
                let p = here.db.qid(p)?;
                let want = crate::lifecycle::natural_parent(coll_of(
                    e["_to"].as_str().unwrap_or_default(),
                ));
                if Some(coll_of(&p)) != want {
                    return Err(StoreError::Invalid(format!(
                        "that goes into a {}",
                        want.unwrap_or("project").trim_end_matches('s')
                    )));
                }
                here.get_node(&p).await?;
                p
            }
            None => here.project_node()?,
        };
        self.db
            .db_raw(
                Method::PATCH,
                &format!("/_api/document/{LINKED_WITH}/{key}"),
                Some(&json!({"_from": from})),
            )
            .await?;
        Ok(json!({"link": key, "parent": from}))
    }

    /// Turn a link into a copy (breaking the link): the version it showed becomes the project's own.
    pub async fn link_to_clone(&self, by: &Principal, project: &str, key: &str) -> Result<Value> {
        let e = self.link_of(project, key).await?;
        let t = self
            .g_get(
                TEMPLATES,
                key_of(e["template"].as_str().unwrap_or_default()),
            )
            .await?
            .ok_or_else(|| StoreError::NotFound("its template".into()))?;
        let release = self
            .template_release(&t, e["pin"].as_str().unwrap_or("current"))
            .await?;
        let src = self.for_project(t["project"].as_str().unwrap_or_default());
        let here = self.for_project(project);
        let parent = e["_from"].as_str().filter(|f| !f.starts_with("projects/"));
        let tkey = t["_key"].as_str().unwrap_or_default();
        let c = src
            .copy_subtree(
                &release,
                e["_to"].as_str().unwrap_or_default(),
                &here,
                parent,
                CopyMode::Fresh,
                Some((tkey, &release)),
                &by.id(),
            )
            .await?;
        self.db
            .db_raw(
                Method::DELETE,
                &format!("/_api/document/{LINKED_WITH}/{key}"),
                None,
            )
            .await?;
        self.count_use(tkey, "clones").await?;
        Ok(json!({"root": c.root, "nodes": c.map.len(),
                  "renamed": c.renamed.iter().map(|(a, b)| json!({"from": a, "to": b})).collect::<Vec<_>>()}))
    }

    /// Remove a link (the linking project stops seeing it; nothing else changes).
    pub async fn unlink(&self, project: &str, key: &str) -> Result<()> {
        self.link_of(project, key).await?;
        self.db
            .db_raw(
                Method::DELETE,
                &format!("/_api/document/{LINKED_WITH}/{key}"),
                None,
            )
            .await?;
        Ok(())
    }

    /// What `project` sees of its links, for the Design graph: each linked subtree as its
    /// version has it (map nodes, read-only, marked `linked`), and the lines between them.
    pub async fn linked_view(&self, project: &str) -> Result<(Vec<Value>, Vec<Value>)> {
        let pn = self.for_project(project).project_node()?;
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for e in self.project_links(project).await? {
            let Some(tp) = e["template_project"].as_str() else {
                continue;
            };
            let t = json!({"versions": e["versions"]});
            let pin = e["pin"].as_str().unwrap_or("current");
            let Ok(release) = self.template_release(&t, pin).await else {
                continue;
            };
            let src = self.for_project(tp);
            let tree = src.tree(Some(&release)).await?;
            let root = e["_to"].as_str().unwrap_or_default().to_string();
            if tree.version(&root).is_none() {
                continue;
            }
            let label_v = e["versions"]
                .as_array()
                .and_then(|vs| vs.iter().find(|v| v["release"] == release.as_str()))
                .map(|v| v["label"].clone())
                .unwrap_or(Value::Null);
            let from = e["_from"].as_str().unwrap_or_default().to_string();
            let root_misplaced = from == pn && e["level"] != "context";
            let mut ids = vec![root.clone()];
            ids.extend(tree.descendants(&root));
            for n in &ids {
                let Ok(doc) = src.get_node(n).await else {
                    continue;
                };
                let coll = coll_of(n);
                let level = match coll {
                    "contexts" => "context",
                    "containers" => "container",
                    "components" => "component",
                    _ => "symbol",
                };
                let parent = if *n == root {
                    if from == pn {
                        Value::Null
                    } else {
                        json!(from)
                    }
                } else {
                    json!(tree.parent.get(n))
                };
                let mut m = json!({
                    "id": n, "key": doc["_key"], "level": level, "label": label_of(&doc), "parent": parent,
                    "kind": if coll == "tests" { json!("test") } else { doc["kind"].clone() },
                    "language": doc["language"], "description": doc["description"],
                    "health": if *n == root && root_misplaced { "misplaced" } else { "linked" },
                    "tests": 0,
                    "linked": {"link": e["_key"], "template": e["template"], "title": e["title"], "pin": pin,
                               "version": label_v, "root": *n == root},
                });
                if *n == root && root_misplaced {
                    m["misplaced"] = json!(true);
                }
                nodes.push(m);
            }
            let set: BTreeSet<&String> = ids.iter().collect();
            for c in [
                "calls",
                "depends_on",
                "tested_with",
                "binds_to",
                "interacts_with",
            ] {
                for r in src
                    .aql(
                        &format!("FOR e IN @@{c} FILTER e._from IN @ids AND e._to IN @ids RETURN {{id: e._id, source: e._from, target: e._to, label: e.label}}"),
                        json!({"ids": ids}),
                    )
                    .await?
                {
                    if set.contains(&r["source"].as_str().unwrap_or_default().to_string()) {
                        let mut r = r;
                        r["kind"] = json!(c);
                        edges.push(r);
                    }
                }
            }
        }
        Ok((nodes, edges))
    }

    /// Links whose template's root sits in the project itself below the context level: like
    /// misplaced nodes, they keep a release from going out (D-183).
    pub async fn misplaced_links(&self, project: &str) -> Result<Vec<String>> {
        let pn = self.for_project(project).project_node()?;
        Ok(self
            .project_links(project)
            .await?
            .into_iter()
            .filter(|e| e["_from"] == pn && e["level"] != "context")
            .filter_map(|e| e["title"].as_str().map(str::to_string))
            .collect())
    }
}

/// A catalog entry as callers see it: without its vectors and its search text.
pub fn public(t: &Value) -> Value {
    let mut v = t.clone();
    if let Some(m) = v.as_object_mut() {
        m.remove("embeddings");
        m.remove("search_text");
        m.remove("_rev");
        m.remove("_id");
    }
    v
}
