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
//! (display names are unique per language in a project), in the copied code that uses it too.
//!
//! **Link** (D-185) uses one exact version as it is. That version's nodes stand in the linking
//! project, read-only (`from_template.linked`), and a `linked_with` edge, the one edge that
//! crosses projects, says which template and version they are. Being nodes of the project's tree
//! they are part of its releases, builds, deployments and Git sync like any other code. Moving
//! to another version is a change the project makes (`relink`); a link becomes a copy by
//! unlocking its nodes, so code that already uses them keeps working.
//!
//! **Test results** come along: a test that reaches nothing outside the template takes over its
//! latest result, with the time it ran, so it is not run again only because it was brought in.
//! Brought in, a template's root sits in the project itself (misplaced, D-183) unless it is a
//! context, until a person gives it a parent.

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
    /// Linked: read-only nodes. The ones this link brought before keep their identity.
    Link,
}

/// Where copied nodes come from: the template, its version, and the link when they are linked.
#[derive(Clone, Copy)]
pub struct Origin<'a> {
    pub template: &'a str,
    pub release: &'a str,
    pub link: Option<&'a str>,
}

/// The part of a display name before its first `::` or `.`: a method's class, else the name.
fn top_name(name: &str) -> &str {
    let end = name
        .find("::")
        .or_else(|| name.find('.'))
        .unwrap_or(name.len());
    &name[..end]
}

/// New names for code whose names are taken: `names` are (language, display name) of what comes
/// in, `taken` what the project has. A class and its methods are renamed together.
/// Returns (language, old top name) → new top name.
fn plan_renames(
    names: &[(String, String)],
    taken: &BTreeSet<(String, String)>,
) -> BTreeMap<(String, String), String> {
    let mut groups: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (l, n) in names {
        let top = top_name(n).to_string();
        let rest = n[top.len()..].to_string();
        groups.entry((l.clone(), top)).or_default().push(rest);
    }
    let coming: BTreeSet<&(String, String)> = groups.keys().collect();
    let mut out: BTreeMap<(String, String), String> = BTreeMap::new();
    for ((l, top), rests) in &groups {
        let clash = |t: &str| {
            rests
                .iter()
                .any(|r| taken.contains(&(l.clone(), format!("{t}{r}"))))
        };
        if !clash(top) {
            continue;
        }
        let base = top
            .trim_end_matches(char::is_numeric)
            .strip_suffix('_')
            .filter(|b| !b.is_empty())
            .unwrap_or(top);
        let new = (2..)
            .map(|k| format!("{base}_{k}"))
            .find(|t| {
                !clash(t)
                    && !coming.contains(&(l.clone(), t.clone()))
                    && !out.iter().any(|((ol, _), n)| ol == l && n == t)
            })
            .unwrap_or_default();
        out.insert((l.clone(), top.clone()), new);
    }
    out
}

/// Code with whole-word uses of renamed names changed. A word after a single `.` is a member
/// of something else and stays.
fn rename_words(text: &str, renames: &BTreeMap<&str, &str>) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let len = if word(c) {
            rest.find(|x| !word(x)).unwrap_or(rest.len())
        } else {
            c.len_utf8()
        };
        let (w, tail) = rest.split_at(len);
        let member = out.ends_with('.') && !out.ends_with("..");
        match renames.get(w) {
            Some(new) if !member => out.push_str(new),
            _ => out.push_str(w),
        }
        rest = tail;
    }
    out
}

/// What a copy did.
#[derive(Default, Debug)]
pub struct Copied {
    /// Source node id → copy's node id.
    pub map: BTreeMap<String, String>,
    pub root: String,
    /// Code renamed because the name was taken: (old, new).
    pub renamed: Vec<(String, String)>,
    /// Code outside the subtree that something in it uses.
    pub outside: Vec<String>,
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
        origin: Option<Origin<'_>>,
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
        // nodes an earlier version of this link brought: source node → node here
        let mut before: BTreeMap<String, String> = BTreeMap::new();
        if let (CopyMode::Link, Some(o)) = (mode, origin) {
            for r in dst.linked_nodes(o.template).await? {
                if let (Some(n), Some(id)) = (r["node"].as_str(), r["id"].as_str()) {
                    before.insert(n.to_string(), id.to_string());
                }
            }
        }
        let mut renames: BTreeMap<(String, String), String> = BTreeMap::new();
        if mode != CopyMode::Sync {
            let mine: BTreeSet<&String> = before.values().collect();
            let taken = dst.code_names(&mine).await?;
            let mut names = Vec::new();
            for n in order
                .iter()
                .filter(|n| matches!(coll_of(n), "code" | "tests"))
            {
                let d = self.get_node(n).await?;
                names.push((
                    d["language"].as_str().unwrap_or_default().to_string(),
                    d["display_name"].as_str().unwrap_or_default().to_string(),
                ));
            }
            if mode == CopyMode::Link {
                let clash: Vec<&str> = names
                    .iter()
                    .filter(|n| taken.contains(*n))
                    .map(|n| n.1.as_str())
                    .collect();
                if !clash.is_empty() {
                    return Err(StoreError::Invalid(format!(
                        "it cannot be linked: this project already has {}, and linked code keeps its names. Rename yours, or clone the template",
                        clash.join(", ")
                    )));
                }
            } else {
                renames = plan_renames(&names, &taken);
            }
        }
        let mut ch = TreeChanges {
            linked: mode == CopyMode::Link,
            ..Default::default()
        };
        for n in &order {
            let coll = coll_of(n);
            let local = crate::arango::local_key(key_of(n)).to_string();
            let mut doc = self.get_node(n).await?;
            // where the copy goes, and under which name
            let mut new_local = local.clone();
            let known = before.get(n).cloned();
            if mode != CopyMode::Sync && known.is_none() {
                let mut k = 2;
                while dst
                    .get_node(&format!("{coll}/{}", dst.db.pkey(&new_local)?))
                    .await
                    .is_ok()
                {
                    new_local = format!("{local}-{k}");
                    k += 1;
                }
            }
            if matches!(coll, "code" | "tests") {
                let old = doc["display_name"].as_str().unwrap_or_default().to_string();
                let lang = doc["language"].as_str().unwrap_or_default().to_string();
                let top = top_name(&old).to_string();
                if let Some(new) = renames.get(&(lang, top.clone())) {
                    let renamed = format!("{new}{}", &old[top.len()..]);
                    doc["display_name"] = json!(renamed);
                    out.renamed.push((old, renamed));
                }
            }
            let new_id = match known {
                Some(id) => id,
                None => format!("{coll}/{}", dst.db.pkey(&new_local)?),
            };
            if let Some(m) = doc.as_object_mut() {
                for f in NOT_COPIED {
                    m.remove(*f);
                }
                m.retain(|_, v| !v.is_null());
                m.insert("_key".into(), json!(key_of(&new_id)));
                m.insert("project".into(), json!(dst_project));
                m.insert("created_at".into(), json!(now_iso()));
                m.insert("created_by".into(), json!(by));
                if let Some(o) = origin {
                    let mut from = json!({"template": format!("{TEMPLATES}/{}", o.template),
                                          "version": o.release, "node": n});
                    if let Some(l) = o.link {
                        from["linked"] = json!(true);
                        from["link"] = json!(l);
                        from["root"] = json!(*n == root);
                    }
                    m.insert("from_template".into(), from);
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
            if before.contains_key(n) {
                dst.aql(
                    "FOR e IN @@contains FILTER e._to == @n AND e._from != @p
                       AND PARSE_IDENTIFIER(e._from).collection IN ['projects', 'contexts', 'containers', 'components']
                       REMOVE e IN @@contains",
                    json!({"n": new_id, "p": new_parent}),
                )
                .await?;
            }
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
                let mut vdoc = vdoc;
                self.hydrate_source(&mut vdoc).await?;
                let mut content = crate::store::version_content_from_doc(&vdoc)?;
                // copied code uses the new names of what was renamed with it
                let words: BTreeMap<&str, &str> = renames
                    .iter()
                    .filter(|((l, _), _)| l == content.language.as_str())
                    .map(|((_, old), new)| (old.as_str(), new.as_str()))
                    .collect();
                if !words.is_empty() {
                    content.signature = rename_words(&content.signature, &words);
                    content.body = rename_words(&content.body, &words);
                }
                let (vid, _) = dst
                    .put_leaf_version(&new_id, &content, by, None, None)
                    .await?;
                ch.leaves.insert(new_id.clone(), Some(vid));
            }
        }
        // saving a template again, or moving a link to another version: what left the subtree
        // leaves here too
        let mut left: Vec<String> = Vec::new();
        if mode != CopyMode::Fresh {
            let cur = dst.tree(None).await?;
            let new_root = out.map.get(&root).cloned().unwrap_or_default();
            let kept: BTreeSet<&String> = out.map.values().collect();
            for old in cur.descendants(&new_root) {
                if kept.contains(&old) {
                    continue;
                }
                left.push(old.clone());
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
                    // a pin names a version of the other project; here it is the one copied
                    m.remove("pinned_version");
                    m.insert("_from".into(), json!(f));
                    m.insert("_to".into(), json!(t));
                    m.insert("_key".into(), json!(crate::edge_key(c, &f, &t)));
                }
                dst.db.insert_ignore(c, &r, None).await?;
            }
        }
        out.root = out.map.get(&root).cloned().unwrap_or_default();
        if mode == CopyMode::Link {
            dst.drop_nodes(&left, by).await?;
        }
        // the copy is made; without its results the tests simply run again
        out.outside = match self.carry_results(from_release, dst, &out).await {
            Ok(o) => o,
            Err(e) => {
                tracing::warn!("test results of {root} did not come along: {e}");
                Vec::new()
            }
        };
        Ok(out)
    }

    /// Take over the latest result of every copied test whose code came along whole and
    /// unchanged (D-185). Returns the names of code outside the copy that something in it uses.
    async fn carry_results(&self, release: &str, dst: &Store, c: &Copied) -> Result<Vec<String>> {
        let g = self.load_code_graph_at(Some(release)).await?;
        let here = dst.load_code_graph().await?;
        let keys: BTreeMap<&str, &str> = c
            .map
            .iter()
            .filter(|(n, _)| matches!(coll_of(n), "code" | "tests"))
            .map(|(a, b)| (key_of(a), key_of(b)))
            .collect();
        let outside: BTreeSet<String> = g
            .edges
            .iter()
            .filter(|e| {
                e.kind.is_build_dependency()
                    && keys.contains_key(e.from.as_str())
                    && !keys.contains_key(e.to.as_str())
            })
            .filter_map(|e| g.symbols.get(&e.to).map(|s| s.display_name.clone()))
            .collect();
        for (from, to) in &keys {
            let (Some(a), Some(b)) = (g.symbols.get(*from), here.symbols.get(*to)) else {
                continue;
            };
            if a.kind != kodehub_core::model::Kind::Test {
                continue;
            }
            let (Ok(ca), Ok(cb)) = (
                g.closure(&[from.to_string()], false),
                here.closure(&[to.to_string()], false),
            ) else {
                continue;
            };
            // the same code under the same names, all of it
            let same = ca.len() == cb.len()
                && ca.iter().all(|(id, v)| {
                    keys.get(id.as_str()).is_some_and(|to| {
                        cb.get(*to).is_some_and(|w| {
                            g.symbols[id].display_name == here.symbols[*to].display_name
                                && g.versions.get(v).map(|x| x.hash())
                                    == here.versions.get(w).map(|x| x.hash())
                        })
                    })
                });
            if !same {
                continue;
            }
            let last = self
                .aql(
                    "FOR r IN @@test_logs FILTER r.test_version == @v AND r.closure_hash == @c
                       AND r.formal != false AND r.kind != 'run'
                       SORT r.ran_at DESC LIMIT 1 RETURN r",
                    json!({"v": a.version, "c": g.closure_hash(from).ok()}),
                )
                .await?;
            let Some(r) = last.first() else { continue };
            let closure = here.closure_hash(to).ok();
            let have = dst
                .aql(
                    "FOR r IN @@test_logs FILTER r.test_version == @v AND r.closure_hash == @c
                       AND r.formal != false AND r.kind != 'run' AND r.ran_at >= @at LIMIT 1 RETURN 1",
                    json!({"v": b.version, "c": closure, "at": r["ran_at"]}),
                )
                .await?;
            if !have.is_empty() {
                continue;
            }
            let mut log = json!({
                "test": to, "test_name": b.display_name, "test_version": b.version,
                "closure_hash": closure, "carried_from": r["_id"],
            });
            for f in [
                "status",
                "output",
                "duration_ms",
                "ran_at",
                "platform",
                "formal",
                "run_by",
                "worker",
                "worker_name",
            ] {
                if !r[f].is_null() {
                    log[f] = r[f].clone();
                }
            }
            dst.record_test_log(log, None).await?;
        }
        Ok(outside.into_iter().collect())
    }

    // ------------------------------------------------------------------ linked nodes

    /// Refuse a change to a node linked from a template: it is used as it is (D-185).
    pub async fn refuse_linked(&self, id: &str) -> Result<()> {
        let id = self.db.qid(id)?;
        if !COPIED.contains(&coll_of(&id)) {
            return Ok(());
        }
        let d = match self.get_node(&id).await {
            Ok(d) => d,
            Err(StoreError::NotFound(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        if d["from_template"]["linked"] == true {
            return Err(StoreError::Invalid(format!(
                "{} is linked from a template and cannot be changed here: turn the link into a copy first",
                label_of(&d)
            )));
        }
        Ok(())
    }

    /// The nodes linked here from `template` (its key): {id, node, link, root}.
    async fn linked_nodes(&self, template: &str) -> Result<Vec<Value>> {
        self.aql(
            "FOR n IN UNION(
                (FOR x IN @@contexts RETURN x), (FOR x IN @@containers RETURN x),
                (FOR x IN @@components RETURN x), (FOR x IN @@code RETURN x),
                (FOR x IN @@tests RETURN x))
               FILTER n.from_template.linked == true AND n.from_template.template == @t
               RETURN {id: n._id, node: n.from_template.node, link: n.from_template.link,
                       root: n.from_template.root == true}",
            json!({"t": format!("{TEMPLATES}/{template}")}),
        )
        .await
    }

    /// (language, display name) of the code and tests here, `except` some nodes.
    async fn code_names(&self, except: &BTreeSet<&String>) -> Result<BTreeSet<(String, String)>> {
        Ok(self
            .aql(
                "FOR s IN UNION((FOR x IN @@code RETURN x), (FOR x IN @@tests RETURN x))
                   FILTER s._id NOT IN @except RETURN [s.language, s.display_name]",
                json!({"except": except}),
            )
            .await?
            .iter()
            .filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_str()?.to_string())))
            .collect())
    }

    /// Nodes that left the open release: gone for good, or expired when another release holds
    /// them.
    async fn drop_nodes(&self, ids: &[String], by: &str) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut held: BTreeSet<String> = BTreeSet::new();
        for r in self.list_releases().await? {
            let t = self.tree(r["_id"].as_str()).await?;
            held.extend(ids.iter().filter(|i| t.version(i).is_some()).cloned());
        }
        for id in ids {
            if held.contains(id) {
                self.db
                    .patch(
                        coll_of(id),
                        key_of(id),
                        &json!({"expired_at": now_iso(), "expired_by": by}),
                        None,
                    )
                    .await?;
            } else {
                self.purge_node(id).await?;
            }
        }
        Ok(())
    }

    /// A node got another parent: when it is a link's root, the link's edge starts there now.
    pub(crate) async fn link_moved(&self, id: &str, parent: &str) -> Result<()> {
        let d = self.get_node(id).await?;
        let f = &d["from_template"];
        if f["linked"] == true && f["root"] == true {
            if let Some(l) = f["link"].as_str() {
                self.g_patch(LINKED_WITH, l, &json!({"_from": parent}))
                    .await?;
            }
        }
        Ok(())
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
        let made = async {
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
            Ok::<_, StoreError>((copied, open))
        }
        .await;
        let (copied, open) = match made {
            Ok(x) => x,
            Err(e) => {
                // a first save that failed leaves no project nobody can see
                if existing.is_none() {
                    if let Err(x) = self.delete_project(&project).await {
                        tracing::warn!("template project {project} of a failed save: {x}");
                    }
                }
                return Err(e);
            }
        };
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
        let mut out = public(&doc);
        out["uses_outside"] = json!(copied.outside);
        Ok(out)
    }

    /// Delete a template with its versions. Refused while a project links to it; clones and the
    /// releases that already hold it are not affected (D-185). Its owner may, or for an
    /// organization's template the person who saved it or an admin of the organization.
    pub async fn delete_template(&self, by: &Principal, key: &str) -> Result<Value> {
        let t = self.template_for(by, key).await?;
        let may = match t["owner"].as_str().and_then(|o| o.split_once('/')) {
            Some(("users", _)) => true, // only its owner sees it
            Some(("orgs", o)) => {
                t["created_by"] == json!(by.id())
                    || self.org_role(o, &by.user).await?.as_deref() == Some("admin")
            }
            _ => false,
        };
        if !may {
            return Err(StoreError::Invalid(
                "an organization's template is deleted by who saved it or an admin of the organization".into(),
            ));
        }
        let users = self
            .g_aql(
                "FOR e IN @@l FILTER e.template == @t RETURN DISTINCT e.consumer",
                json!({"@l": LINKED_WITH, "t": format!("{TEMPLATES}/{key}")}),
            )
            .await?;
        if !users.is_empty() {
            let mut names = Vec::new();
            let mut hidden = 0;
            for u in users.iter().filter_map(Value::as_str) {
                match self.project_permission(by, u).await? {
                    Some(_) => names.push(
                        self.g_get(crate::schema::PROJECTS, u)
                            .await?
                            .and_then(|p| p["name"].as_str().map(str::to_string))
                            .unwrap_or_else(|| u.to_string()),
                    ),
                    None => hidden += 1,
                }
            }
            if hidden > 0 {
                names.push(format!("{hidden} you cannot see"));
            }
            return Err(StoreError::Conflict(format!(
                "\"{}\" is linked by {} project{} ({}): remove those links, or turn them into copies, first",
                t["title"].as_str().unwrap_or(key),
                users.len(),
                if users.len() == 1 { "" } else { "s" },
                names.join(", ")
            )));
        }
        // the entry first: nobody finds a template whose project is half gone
        self.db
            .db_raw(
                Method::DELETE,
                &format!("/_api/document/{TEMPLATES}/{key}"),
                None,
            )
            .await?;
        if let Some(p) = t["project"].as_str() {
            self.delete_project(p).await?;
        }
        Ok(json!({"deleted": key, "title": t["title"]}))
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

    /// The exact version a pin means: a release of the template's project, or for `current` its
    /// newest one now.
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
            checked.push((t, mode.to_string(), release));
        }
        let here = self.for_project(project);
        let project_node = here.project_node()?;
        // links first: linked code keeps its names, a clone can take another
        checked.sort_by_key(|c| c.1 != "link");
        self.check_links(&here, &checked).await?;
        let mut out = Vec::new();
        for (t, mode, release) in checked {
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
                        Some(Origin {
                            template: &key,
                            release: &release,
                            link: None,
                        }),
                        &by.id(),
                    )
                    .await?;
                out.push(json!({"template": key, "mode": "clone", "root": c.root, "nodes": c.map.len(),
                                "renamed": c.renamed.iter().map(|(a, b)| json!({"from": a, "to": b})).collect::<Vec<_>>()}));
                self.count_use(&key, "clones").await?;
            } else {
                let to = t["root"].as_str().unwrap_or_default();
                let ek = crate::edge_key(LINKED_WITH, &project_node, to);
                let c = src
                    .copy_subtree(
                        &release,
                        to,
                        &here,
                        None,
                        CopyMode::Link,
                        Some(Origin {
                            template: &key,
                            release: &release,
                            link: Some(&ek),
                        }),
                        &by.id(),
                    )
                    .await?;
                self.db
                    .db_raw(
                        Method::POST,
                        &format!("/_api/document/{LINKED_WITH}?overwriteMode=replace"),
                        Some(&json!({"_key": ek, "_from": project_node, "_to": to, "consumer": project,
                                     "template": format!("{TEMPLATES}/{key}"), "pin": release,
                                     "created_at": now_iso(), "created_by": by.id()})),
                    )
                    .await?;
                out.push(
                    json!({"template": key, "mode": "link", "link": ek, "root": c.root,
                                "nodes": c.map.len(), "pin": release}),
                );
                self.count_use(&key, "links").await?;
            }
        }
        Ok(out)
    }

    /// Whether every link can be made, before the first one is: no template linked twice, and
    /// no name taken here or by another link.
    async fn check_links(&self, here: &Store, picks: &[(Value, String, String)]) -> Result<()> {
        let project = here.db.require_project()?;
        let have = self.project_links(&project).await?;
        let mut taken = here.code_names(&BTreeSet::new()).await?;
        for (t, _, release) in picks.iter().filter(|p| p.1 == "link") {
            let title = t["title"].as_str().unwrap_or_default();
            let id = format!("{TEMPLATES}/{}", t["_key"].as_str().unwrap_or_default());
            if have.iter().any(|l| l["template"] == id.as_str()) {
                return Err(StoreError::Invalid(format!(
                    "\"{title}\" is already linked here: change its version from its lightbox"
                )));
            }
            // nodes kept from an earlier link of the same template are taken up again
            for r in here
                .linked_nodes(t["_key"].as_str().unwrap_or_default())
                .await?
            {
                if let Ok(d) = here.get_node(r["id"].as_str().unwrap_or_default()).await {
                    taken.remove(&(
                        d["language"].as_str().unwrap_or_default().to_string(),
                        d["display_name"].as_str().unwrap_or_default().to_string(),
                    ));
                }
            }
            let src = self.for_project(t["project"].as_str().unwrap_or_default());
            let tree = src.tree(Some(release)).await?;
            let mut clash = Vec::new();
            for c in ["code", "tests"] {
                for n in tree.nodes_in(c) {
                    let d = src.get_node(n).await?;
                    let name = (
                        d["language"].as_str().unwrap_or_default().to_string(),
                        d["display_name"].as_str().unwrap_or_default().to_string(),
                    );
                    if !taken.insert(name.clone()) {
                        clash.push(name.1);
                    }
                }
            }
            if !clash.is_empty() {
                return Err(StoreError::Invalid(format!(
                    "\"{title}\" cannot be linked: {} {} already in use here, and linked code keeps its names. Clone it instead, or rename yours",
                    clash.join(", "),
                    if clash.len() == 1 { "is" } else { "are" }
                )));
            }
        }
        Ok(())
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
               RETURN MERGE(e, {title: t.title, level: t.level, template_project: t.project,
                                versions: t.versions,
                                version: FIRST(FOR v IN t.versions || [] FILTER v.release == e.pin RETURN v.label)})",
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

    /// Move a link to another version of its template (`release`): a change of the open release
    /// like any other. Its nodes keep their identity, so code that uses them stays connected.
    pub async fn relink(
        &self,
        by: &Principal,
        project: &str,
        key: &str,
        release: &str,
    ) -> Result<Value> {
        let e = self.link_of(project, key).await?;
        let tkey = key_of(e["template"].as_str().unwrap_or_default()).to_string();
        let t = self
            .g_get(TEMPLATES, &tkey)
            .await?
            .ok_or_else(|| StoreError::NotFound("its template".into()))?;
        let release = self.template_release(&t, release).await?;
        if e["pin"] == release.as_str() {
            return Ok(json!({"link": key, "pin": release, "changed": false}));
        }
        let here = self.for_project(project);
        let src = self.for_project(t["project"].as_str().unwrap_or_default());
        let parent = e["_from"].as_str().filter(|f| !f.starts_with("projects/"));
        let c = src
            .copy_subtree(
                &release,
                e["_to"].as_str().unwrap_or_default(),
                &here,
                parent,
                CopyMode::Link,
                Some(Origin {
                    template: &tkey,
                    release: &release,
                    link: Some(key),
                }),
                &by.id(),
            )
            .await?;
        self.g_patch(LINKED_WITH, key, &json!({"pin": release}))
            .await?;
        Ok(
            json!({"link": key, "pin": release, "root": c.root, "nodes": c.map.len(), "changed": true}),
        )
    }

    /// Turn a link into a copy: its nodes become the project's own, where they are and with
    /// everything already connected to them.
    pub async fn link_to_clone(&self, project: &str, key: &str) -> Result<Value> {
        let e = self.link_of(project, key).await?;
        let tkey = key_of(e["template"].as_str().unwrap_or_default());
        let here = self.for_project(project);
        let nodes = here.linked_nodes(tkey).await?;
        for n in &nodes {
            let id = n["id"].as_str().unwrap_or_default();
            here.db
                .patch(
                    coll_of(id),
                    key_of(id),
                    &json!({"from_template": {"linked": false}}),
                    None,
                )
                .await?;
        }
        self.db
            .db_raw(
                Method::DELETE,
                &format!("/_api/document/{LINKED_WITH}/{key}"),
                None,
            )
            .await?;
        self.count_use(tkey, "clones").await?;
        let root = nodes
            .iter()
            .find(|n| n["root"] == true)
            .map(|n| n["id"].clone());
        Ok(json!({"root": root, "nodes": nodes.len()}))
    }

    /// Remove a link: its nodes leave the open release; earlier releases keep them.
    pub async fn unlink(&self, by: &Principal, project: &str, key: &str) -> Result<()> {
        let e = self.link_of(project, key).await?;
        let here = self.for_project(project);
        let tree = here.tree(None).await?;
        let mut ch = TreeChanges {
            linked: true,
            ..Default::default()
        };
        let mut ids: Vec<String> = Vec::new();
        for n in here
            .linked_nodes(key_of(e["template"].as_str().unwrap_or_default()))
            .await?
        {
            let id = n["id"].as_str().unwrap_or_default().to_string();
            if tree.version(&id).is_none() {
                continue;
            }
            if C4.contains(&coll_of(&id)) {
                ch.removed.insert(id.clone());
            } else {
                ch.leaves.insert(id.clone(), None);
            }
            ids.push(id);
        }
        here.apply_tree_changes(None, &ch, &by.id(), None).await?;
        here.drop_nodes(&ids, &by.id()).await?;
        self.db
            .db_raw(
                Method::DELETE,
                &format!("/_api/document/{LINKED_WITH}/{key}"),
                None,
            )
            .await?;
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn n(v: &[&str]) -> Vec<(String, String)> {
        v.iter()
            .map(|x| ("rust".to_string(), x.to_string()))
            .collect()
    }

    #[test]
    fn a_class_and_its_methods_are_renamed_together() {
        let taken: BTreeSet<_> = n(&["User::new", "hash", "hash_2"]).into_iter().collect();
        let r = plan_renames(&n(&["User", "User::new", "hash", "check"]), &taken);
        let get = |k: &str| {
            r.get(&("rust".to_string(), k.to_string()))
                .map(String::as_str)
        };
        assert_eq!(get("User"), Some("User_2"));
        assert_eq!(get("hash"), Some("hash_3"));
        assert_eq!(get("check"), None);
    }

    #[test]
    fn renamed_code_is_used_under_its_new_name() {
        let r = BTreeMap::from([("hash", "hash_2"), ("User", "User_2")]);
        assert_eq!(
            rename_words(
                "let u = User::new(hash(p), rehash, x.hash, User { hash_x: 1 });",
                &r
            ),
            "let u = User_2::new(hash_2(p), rehash, x.hash, User_2 { hash_x: 1 });"
        );
        assert_eq!(rename_words("0..hash", &r), "0..hash_2");
    }
}
