//! The hub's side of the Git sync (build spec A4.2 to A4.4).
//!
//! The hub never runs Git and never reaches a repository (C-19). The Kodehub CLI does both, on
//! the customer's machine, and asks the hub four things through the API:
//!
//! - `sync_plan`: what is ready to sync at the project's granularity (C-9 to C-12);
//! - `sync_export`: the project as the fixed repository layout of A4.3, with the node every
//!   path stands for (C-14 to C-18);
//! - `record_sync`: "I pushed this commit" or "I have read the remote up to this commit";
//! - `sync_pull`: "this commit was made in Git against that release", which becomes a work
//!   item and changes no code (C-20, C-21).
//!
//! What the hub remembers about a project's repository is one document in the system
//! collection `git_sync`.

use std::collections::{BTreeMap, BTreeSet};

use kodehub_core::gitsync::{
    body_to_readme, generated_readme, path_segment, relative_link, release_in_granularity,
    release_tag, ChildLink, GENERATED_MARK, MANIFEST_PATH, TIMER_OVERLAP_SECS,
};
use kodehub_core::model::now_iso;
use kodehub_core::nodefile::file_hash;
use reqwest::Method;
use serde_json::{json, Value};

use crate::arango::local_key;
use crate::docs::doc_local_key;
use crate::queue::NewWorkItem;
use crate::releases::{compare_releases, label_of};
use crate::tree::TreeIndex;
use crate::{key_of, Result, Store, StoreError};

/// System collection: one document per project, keyed by the project id.
pub const GIT_SYNC: &str = "git_sync";
/// How many pushes the state document remembers.
const PUSH_HISTORY: usize = 500;
/// The agent type that decides what to do with a change made in Git.
pub const GIT_CHANGE_AGENT: &str = "architect";
pub const GIT_CHANGE_KIND: &str = "git_change";
/// The kind of the coding work item an applied or adapted change from Git becomes.
pub const GIT_APPLY_KIND: &str = "apply_git_change";

fn coll_of(id: &str) -> &str {
    id.split_once('/').map(|x| x.0).unwrap_or("")
}

fn parse_time(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&chrono::Utc))
}

fn iso(t: chrono::DateTime<chrono::Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

impl Store {
    // ------------------------------------------------------------------ settings and state

    /// The project's sync settings, resolved through the layers (C-9).
    pub async fn sync_settings(&self, project: &str) -> Result<Value> {
        Ok(json!({
            "granularity": self.setting(project, "git_sync_granularity").await?,
            "timer_minutes": self.setting(project, "git_sync_timer_minutes").await?,
            "remote": self.setting(project, "git_sync_remote").await?,
        }))
    }

    /// What the hub remembers of the project's repository.
    pub async fn sync_state(&self, project: &str) -> Result<Value> {
        Ok(self
            .g_get(GIT_SYNC, project)
            .await?
            .unwrap_or_else(|| json!({"project": project, "pushes": [], "pulled": []})))
    }

    async fn save_sync_state(&self, project: &str, mut state: Value) -> Result<Value> {
        if let Some(o) = state.as_object_mut() {
            o.remove("_rev");
            o.remove("_id");
        }
        state["_key"] = json!(project);
        state["project"] = json!(project);
        state["updated_at"] = json!(now_iso());
        self.db
            .db_raw(
                Method::POST,
                &format!("/_api/document/{GIT_SYNC}?overwriteMode=replace"),
                Some(&state),
            )
            .await?;
        Ok(state)
    }

    // ------------------------------------------------------------------ completeness

    /// Whether each context (or container) of a release passes all its tests and use cases
    /// (C-10). A unit's tests are the tests inside it and the tests attached to its code; its
    /// use cases are the live ones that exercise something inside it, and each needs at least
    /// one test.
    pub async fn sync_units(&self, release: &str, level: &str) -> Result<Vec<Value>> {
        let coll = match level {
            "context" => "contexts",
            "container" => "containers",
            _ => {
                return Err(StoreError::Invalid(format!(
                    "`{level}` is not a level the sync completes: context or container"
                )))
            }
        };
        let view = self.view(Some(release)).await?;
        let exercises = self
            .aql(
                "FOR e IN @@exercises LET u = DOCUMENT(e._from)
                   FILTER u != null AND u.state == 'live'
                   RETURN {uc: e._from, name: u.name, to: e._to}",
                json!({}),
            )
            .await?;
        let units: Vec<String> = view.tree.nodes_in(coll).cloned().collect();
        let titles = self.titles(&units).await?;
        let passed = |t: &str| view.states.get(t).is_some_and(|s| s.status == "pass");
        let mut out = Vec::new();
        for unit in units {
            let mut nodes: BTreeSet<String> = view.tree.descendants(&unit).into_iter().collect();
            nodes.insert(unit.clone());
            let mut tests: BTreeSet<String> = nodes
                .iter()
                .filter(|n| n.starts_with("tests/"))
                .map(|n| key_of(n).to_string())
                .collect();
            tests.extend(view.tested_with(&nodes));
            let failing: Vec<&String> = tests.iter().filter(|t| !passed(t)).collect();
            let mut ucs_failing: Vec<Value> = Vec::new();
            let mut seen: BTreeSet<&str> = BTreeSet::new();
            for e in &exercises {
                let (Some(uc), Some(to)) = (e["uc"].as_str(), e["to"].as_str()) else {
                    continue;
                };
                if !nodes.contains(to) || !seen.insert(uc) {
                    continue;
                }
                let ts: Vec<&str> = view
                    .verified_by
                    .get(uc)
                    .map(|v| v.iter().map(|t| key_of(t)).collect())
                    .unwrap_or_default();
                if ts.is_empty() || !ts.iter().all(|t| passed(t)) {
                    ucs_failing.push(json!({"id": uc, "name": e["name"]}));
                }
            }
            let complete = failing.is_empty() && ucs_failing.is_empty();
            let dirs = crate::workflow::layout_dirs(&view.tree, &unit);
            let mut dir = dirs.clone();
            dir.push(local_key(key_of(&unit)).to_string());
            let (title, _) = titles.get(&unit).cloned().unwrap_or_default();
            out.push(json!({
                "node": unit, "name": title, "level": level, "dir": dir.join("/"),
                "tests": tests.len(), "tests_not_passed": failing,
                "use_cases_not_passed": ucs_failing, "complete": complete,
            }));
        }
        out.sort_by(|a, b| a["node"].as_str().cmp(&b["node"].as_str()));
        Ok(out)
    }

    async fn titles(&self, ids: &[String]) -> Result<BTreeMap<String, (String, String)>> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let rows = self
            .aql(
                "FOR id IN @ids LET n = DOCUMENT(id) FILTER n != null
                   RETURN {id, title: n.title || n.name || n.display_name, description: n.description}",
                json!({"ids": ids}),
            )
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                Some((
                    r["id"].as_str()?.to_string(),
                    (
                        r["title"].as_str().unwrap_or("").to_string(),
                        r["description"].as_str().unwrap_or("").to_string(),
                    ),
                ))
            })
            .collect())
    }

    // ------------------------------------------------------------------ plan

    /// What the CLI should sync now (C-9 to C-12).
    ///
    /// - A release is ready when it is **frozen** (so it is whole and never changes again),
    ///   **complete** (built for its targets, every test and use case passing), inside the
    ///   granularity (`major_release`: X.0.0; `minor_release`: X.Y.0; finer levels: every
    ///   release), not pushed yet, and newer than the last release pushed.
    /// - At `context` and `container` the units of the current release that pass all their
    ///   tests and use cases are ready, and the others wait.
    /// - At `timer` a run is due when the interval has passed since the last one.
    pub async fn sync_plan(&self, project: &str) -> Result<Value> {
        let settings = self.sync_settings(project).await?;
        let granularity = settings["granularity"]
            .as_str()
            .unwrap_or(kodehub_core::gitsync::DEFAULT_GRANULARITY)
            .to_string();
        let state = self.sync_state(project).await?;
        let pushes = state["pushes"].as_array().cloned().unwrap_or_default();
        let pushed_labels: BTreeSet<String> = pushes
            .iter()
            .filter(|p| p["kind"] == "release")
            .filter_map(|p| p["label"].as_str().map(str::to_string))
            .collect();
        let mut releases = self.list_releases().await?;
        releases.sort_by(compare_releases);
        let last_pushed = releases
            .iter()
            .rfind(|r| {
                r["label"]
                    .as_str()
                    .is_some_and(|l| pushed_labels.contains(l))
            })
            .cloned();
        let mut push: Vec<Value> = Vec::new();
        let mut waiting: Vec<Value> = Vec::new();
        let mut rows: Vec<Value> = Vec::new();
        for r in &releases {
            let label = r["label"].as_str().unwrap_or_default().to_string();
            let key = r["_key"].as_str().unwrap_or_default().to_string();
            let frozen = r["state"] == "frozen";
            let inside = label_of(r).is_some_and(|l| release_in_granularity(&granularity, &l));
            let pushed = pushed_labels.contains(&label);
            let older = last_pushed
                .as_ref()
                .is_some_and(|lp| compare_releases(r, lp) != std::cmp::Ordering::Greater);
            let mut row = json!({"key": key, "label": label, "state": r["state"],
                                 "in_granularity": inside, "pushed": pushed});
            let reason = if pushed {
                Some("already synced".to_string())
            } else if !inside {
                Some(format!("not synced at granularity `{granularity}`"))
            } else if older {
                Some("older than the last release synced".to_string())
            } else if !frozen {
                Some("open: a release syncs once it is frozen and complete".to_string())
            } else {
                let st = self.release_status(&key).await?;
                row["complete"] = st["complete"].clone();
                if st["complete"] == true {
                    None
                } else if st["tests_passed"] != true {
                    Some(format!(
                        "{} test(s) have not passed",
                        st["tests_not_passed"].as_array().map_or(0, |a| a.len())
                    ))
                } else if st["use_cases_passed"] != true {
                    Some(format!(
                        "{} use case(s) have not passed",
                        st["use_cases_not_passed"].as_array().map_or(0, |a| a.len())
                    ))
                } else {
                    Some("a declared build target is not built and tested".to_string())
                }
            };
            row["ready"] = json!(reason.is_none());
            match reason {
                None => push.push(json!({"kind": "release", "release": key, "label": label,
                                         "tag": release_tag(&label),
                                         "root_hash": r["root_hash"]})),
                Some(why) => {
                    row["reason"] = json!(why);
                    if !pushed && inside && !older {
                        waiting.push(json!({"kind": "release", "label": label, "reason": why}));
                    }
                }
            }
            rows.push(row);
        }
        let current = self.current_release().await?;
        let cur = self.get_node(&current).await?;
        let cur_view = json!({"key": cur["_key"], "label": cur["label"], "state": cur["state"],
                              "root_hash": cur["root_hash"]});
        let now = chrono::Utc::now();
        let mut timer = Value::Null;
        match granularity.as_str() {
            "context" | "container" => {
                for u in self.sync_units(&current, &granularity).await? {
                    if u["complete"] == true {
                        push.push(json!({"kind": granularity, "node": u["node"],
                                         "name": u["name"], "dir": u["dir"],
                                         "release": cur["_key"], "label": cur["label"]}));
                    } else {
                        waiting.push(json!({"kind": granularity, "node": u["node"],
                            "name": u["name"],
                            "reason": format!("{} test(s) and {} use case(s) have not passed",
                                u["tests_not_passed"].as_array().map_or(0, |a| a.len()),
                                u["use_cases_not_passed"].as_array().map_or(0, |a| a.len()))}));
                    }
                }
            }
            "timer" => {
                let minutes = settings["timer_minutes"]
                    .as_i64()
                    .and_then(|m| kodehub_core::gitsync::validate_timer_minutes(m).ok())
                    .unwrap_or(kodehub_core::gitsync::TIMER_STEP_MINUTES)
                    as i64;
                let last = state["last_timer_at"].as_str().and_then(parse_time);
                let next_due = last.map(|l| l + chrono::Duration::minutes(minutes));
                let due = next_due.is_none_or(|n| n <= now);
                let since = last.map(|l| iso(l - chrono::Duration::seconds(TIMER_OVERLAP_SECS)));
                timer = json!({"minutes": minutes, "last_run": state["last_timer_at"],
                               "next_due": next_due.map(iso), "due": due, "since": since,
                               "overlap_secs": TIMER_OVERLAP_SECS});
                if due {
                    push.push(json!({"kind": "timer", "release": cur["_key"],
                                     "label": cur["label"], "since": since}));
                } else {
                    waiting.push(json!({"kind": "timer",
                        "reason": format!("next run is due at {}", next_due.map(iso).unwrap_or_default())}));
                }
            }
            _ => {}
        }
        Ok(json!({
            "project": project, "granularity": granularity,
            "timer_minutes": settings["timer_minutes"], "remote": settings["remote"],
            "current_release": cur_view, "releases": rows, "push": push, "waiting": waiting,
            "timer": timer, "now": iso(now),
            "state": {"remote": state["remote"], "branch": state["branch"],
                      "last_commit": state["last_commit"],
                      "last_timer_at": state["last_timer_at"],
                      "pushes": pushes, "pulled": state["pulled"]},
        }))
    }

    // ------------------------------------------------------------------ export

    /// The project at a release as the fixed repository layout (A4.3):
    ///
    /// ```text
    /// README.md                                  the project document
    /// docs/<label>.md                            one release document per release label
    /// src/<context>/README.md                    that context's document
    /// src/<context>/<container>/README.md
    /// src/<context>/<container>/<component>/README.md
    /// src/<context>/<container>/<component>/<code files>
    /// tests/<context>/<container>/<component>/<test files>
    /// ```
    ///
    /// Every node is written at one path (C-17): a second node that would land on a path
    /// already taken gets its key in its file name, and nothing is ever written twice. Each
    /// entry names its node, so the list is the manifest (C-18). A node that has no document
    /// gets a generated, read-only README.
    ///
    /// `have` maps paths to the hashes the caller already holds: the content of a file whose
    /// hash is the same is left out. With `since`, `changed_since` lists the paths whose node
    /// took a new version at or after that moment, and their content is always sent (the
    /// timer's window, C-11).
    pub async fn sync_export(
        &self,
        release: Option<&str>,
        have: &BTreeMap<String, String>,
        since: Option<&str>,
    ) -> Result<Value> {
        let as_of = now_iso();
        let rid = match release {
            Some(r) => self.resolve_release(r).await?,
            None => self.current_release().await?,
        };
        let rel = self.get_node(&rid).await?;
        let tree = self.tree(Some(&rid)).await?;
        let pins = self.release_pins(&rid).await?;
        let project = self.db.require_project()?;
        let project_node = self.project_node()?;

        // where every C4 node's folder is
        let mut c4: Vec<String> = Vec::new();
        for coll in ["contexts", "containers", "components"] {
            c4.extend(tree.nodes_in(coll).cloned());
        }
        let dir_of = |node: &str| -> String {
            let mut d = crate::workflow::layout_dirs(&tree, node);
            d.push(local_key(key_of(node)).to_string());
            d.join("/")
        };
        let readme_of = |node: &str| -> String {
            if node == project_node {
                "README.md".to_string()
            } else {
                format!("src/{}/README.md", dir_of(node))
            }
        };
        let unit_of = |node: &str| -> (Value, Value) {
            let up = tree.ancestors(node);
            let find = |c: &str| {
                up.iter()
                    .find(|n| coll_of(n) == c)
                    .map(|n| json!(n))
                    .unwrap_or(Value::Null)
            };
            (find("contexts"), find("containers"))
        };
        let titles = self.titles(&c4).await?;
        let title_of = |node: &str| -> String {
            titles
                .get(node)
                .map(|t| t.0.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| local_key(key_of(node)).to_string())
        };

        let mut files: Vec<Value> = Vec::new();
        let mut taken: BTreeSet<String> = BTreeSet::new();
        let mut dirs: BTreeMap<String, String> = BTreeMap::new();
        let mut changed_at: BTreeMap<String, String> = BTreeMap::new();

        // code and tests: one file per node
        let mut leaves: Vec<String> = tree.nodes_in("code").cloned().collect();
        leaves.extend(tree.nodes_in("tests").cloned());
        leaves.sort();
        let version_ids: Vec<String> = leaves
            .iter()
            .filter_map(|n| tree.version(n).map(str::to_string))
            .collect();
        let mut idents: BTreeMap<String, Value> = BTreeMap::new();
        let mut versions: BTreeMap<String, Value> = BTreeMap::new();
        for chunk in leaves.chunks(500) {
            for d in self
                .aql(
                    "FOR id IN @ids LET d = DOCUMENT(id) FILTER d != null RETURN d",
                    json!({"ids": chunk}),
                )
                .await?
            {
                idents.insert(d["_id"].as_str().unwrap_or_default().to_string(), d);
            }
        }
        for chunk in version_ids.chunks(500) {
            let mut docs = self
                .aql(
                    "FOR id IN @ids LET d = DOCUMENT(id) FILTER d != null RETURN d",
                    json!({"ids": chunk}),
                )
                .await?;
            self.hydrate_sources(&mut docs).await?;
            for d in docs {
                versions.insert(d["_id"].as_str().unwrap_or_default().to_string(), d);
            }
            for r in self
                .aql(
                    "FOR e IN @@has_version FILTER e._to IN @ids
                       RETURN {v: e._to, at: e.accepted_at}",
                    json!({"ids": chunk}),
                )
                .await?
            {
                if let (Some(v), Some(at)) = (r["v"].as_str(), r["at"].as_str()) {
                    changed_at.insert(v.to_string(), at.to_string());
                }
            }
        }
        for node in &leaves {
            let (Some(ident), Some(v)) = (
                idents.get(node),
                tree.version(node).and_then(|v| versions.get(v)),
            ) else {
                continue;
            };
            let Some(mut f) = crate::workflow::leaf_file(&tree, node, ident, v) else {
                continue;
            };
            let mut path = f["path"].as_str().unwrap_or_default().to_string();
            if !taken.insert(path.clone()) {
                // one path per node: the later node carries its key in its file name
                let (stem, ext) = path.rsplit_once('.').unwrap_or((&path, ""));
                path = format!("{stem}~{}.{ext}", local_key(key_of(node)));
                taken.insert(path.clone());
                f["path"] = json!(path);
            }
            let (ctx, cont) = unit_of(node);
            f["kind"] = json!(if coll_of(node) == "tests" {
                "test"
            } else {
                "code"
            });
            f["context"] = ctx;
            f["container"] = cont;
            let vid = f["version"].as_str().unwrap_or_default();
            let at = changed_at
                .get(vid)
                .map(String::as_str)
                .or(v["created_at"].as_str())
                .unwrap_or("")
                .max(v["created_at"].as_str().unwrap_or(""))
                .to_string();
            f["changed_at"] = json!(at);
            files.push(f);
        }

        // opaque imported modules (languages Kodehub does not decompose): the file as it was
        let opaque = self
            .aql(
                "FOR u IN @@import_staging FILTER u.state == 'opaque' AND u.component != null
                   SORT u.file RETURN {id: u._id, file: u.file, body: u.body, component: u.component}",
                json!({}),
            )
            .await?;
        for u in opaque {
            let comp = u["component"].as_str().unwrap_or_default();
            if tree.version(comp).is_none() {
                continue;
            }
            let name = path_segment(&u["file"].as_str().unwrap_or("module").replace('/', "__"));
            let mut path = format!("src/{}/{name}", dir_of(comp));
            if !taken.insert(path.clone()) {
                path = format!(
                    "{path}~{}",
                    local_key(key_of(u["id"].as_str().unwrap_or("")))
                );
                taken.insert(path.clone());
            }
            let content = u["body"].as_str().unwrap_or("").to_string();
            let (ctx, cont) = unit_of(comp);
            files.push(json!({
                "node": u["id"], "path": path, "hash": file_hash(&content), "content": content,
                "kind": "module", "context": if coll_of(comp) == "contexts" { json!(comp) } else { ctx },
                "container": if coll_of(comp) == "containers" { json!(comp) } else { cont },
            }));
        }

        // documents: a README per project, context, container and component
        let mut doc_nodes: Vec<String> = vec![project_node.clone()];
        doc_nodes.extend(c4.iter().cloned());
        let mut releases = self.list_releases().await?;
        releases.sort_by(compare_releases);
        let shown_releases: Vec<&Value> = releases
            .iter()
            .filter(|r| {
                r["_id"] == json!(rid)
                    || (r["state"] == "frozen"
                        && compare_releases(r, &rel) != std::cmp::Ordering::Greater)
            })
            .collect();
        // which revision of each document this release shows
        let mut wanted: BTreeMap<String, String> = BTreeMap::new(); // node → doc version id
        let live_keys: Vec<String> = doc_nodes
            .iter()
            .chain(
                shown_releases
                    .iter()
                    .filter_map(|r| r["_id"].as_str())
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
                    .iter(),
            )
            .map(|n| self.db.pkey(&doc_local_key(n)))
            .collect::<Result<_>>()?;
        let live = self
            .aql(
                "FOR d IN @@docs FILTER d._key IN @keys AND d.state != 'retired' AND d.current != null
                   RETURN {node: d.node, current: d.current, id: d._id}",
                json!({"keys": live_keys}),
            )
            .await?;
        let mut doc_id_of: BTreeMap<String, String> = BTreeMap::new();
        for d in &live {
            if let (Some(n), Some(c), Some(id)) =
                (d["node"].as_str(), d["current"].as_str(), d["id"].as_str())
            {
                wanted.insert(n.to_string(), c.to_string());
                doc_id_of.insert(n.to_string(), id.to_string());
            }
        }
        if let Some(pins) = &pins {
            // a frozen release shows the revisions it pinned, whatever was written later
            for n in &c4 {
                match pins.get(n) {
                    Some(v) => {
                        wanted.insert(n.clone(), v.clone());
                    }
                    None => {
                        wanted.remove(n);
                    }
                }
            }
            if let Some(v) = pins.get(&project_node) {
                wanted.insert(project_node.clone(), v.clone());
            }
        }
        let vids: Vec<String> = wanted.values().cloned().collect();
        let mut bodies: BTreeMap<String, Value> = BTreeMap::new();
        for chunk in vids.chunks(500) {
            for d in self
                .aql(
                    "FOR id IN @ids LET d = DOCUMENT(id) FILTER d != null
                       RETURN {id: d._id, body: d.body, at: d.created_at}",
                    json!({"ids": chunk}),
                )
                .await?
            {
                bodies.insert(d["id"].as_str().unwrap_or_default().to_string(), d);
            }
        }
        let code_links: BTreeMap<String, Vec<ChildLink>> = {
            let mut m: BTreeMap<String, Vec<ChildLink>> = BTreeMap::new();
            for f in &files {
                if f["kind"] != "code" && f["kind"] != "module" {
                    continue;
                }
                let node = f["node"].as_str().unwrap_or_default();
                let parent = if f["kind"] == "module" {
                    f["path"]
                        .as_str()
                        .and_then(|p| p.rsplit_once('/'))
                        .and_then(|(d, _)| {
                            c4.iter()
                                .find(|n| format!("src/{}", dir_of(n)) == d)
                                .cloned()
                        })
                } else {
                    tree.parent.get(node).cloned()
                };
                let Some(parent) = parent else { continue };
                let path = f["path"].as_str().unwrap_or_default();
                m.entry(parent).or_default().push(ChildLink {
                    node: node.to_string(),
                    title: path.rsplit('/').next().unwrap_or(path).to_string(),
                    link: path.to_string(),
                });
            }
            m
        };
        let children_of = |node: &str, from: &str| -> Vec<ChildLink> {
            let mut kids: Vec<ChildLink> = crate::docs::tree_children(&tree, node, &project_node)
                .into_iter()
                .filter(|c| matches!(coll_of(c), "contexts" | "containers" | "components"))
                .map(|c| ChildLink {
                    title: title_of(&c),
                    link: relative_link(from, &readme_of(&c)),
                    node: c,
                })
                .collect();
            kids.sort_by_key(|a| a.title.to_lowercase());
            // a component's children are its code files
            let mut code: Vec<ChildLink> = code_links
                .get(node)
                .map(|v| {
                    v.iter()
                        .map(|c| ChildLink {
                            node: c.node.clone(),
                            title: c.title.clone(),
                            link: relative_link(from, &c.link),
                        })
                        .collect()
                })
                .unwrap_or_default();
            code.sort_by(|a, b| a.title.cmp(&b.title));
            kids.extend(code);
            kids
        };
        let project_title = self.doc_title(&project_node).await?;
        for node in &doc_nodes {
            let path = readme_of(node);
            let kids = children_of(node, &path);
            let named = |id: &str| -> Option<ChildLink> {
                let id = self.db.qid(id).ok()?;
                tree.version(&id)?;
                Some(ChildLink {
                    title: title_of(&id),
                    link: relative_link(&path, &readme_of(&id)),
                    node: id,
                })
            };
            let is_project = node == &project_node;
            let (ctx, cont) = if is_project {
                (Value::Null, Value::Null)
            } else {
                let (a, b) = unit_of(node);
                (
                    if coll_of(node) == "contexts" {
                        json!(node)
                    } else {
                        a
                    },
                    if coll_of(node) == "containers" {
                        json!(node)
                    } else {
                        b
                    },
                )
            };
            if !is_project {
                dirs.insert(format!("src/{}", dir_of(node)), node.clone());
            }
            let body = wanted.get(node).and_then(|v| bodies.get(v));
            let entry = match body {
                Some(b) => {
                    let content =
                        body_to_readme(b["body"].as_str().unwrap_or(""), &kids, &named, is_project);
                    json!({"node": node, "path": path, "hash": file_hash(&content),
                           "content": content, "kind": "doc", "doc": doc_id_of.get(node),
                           "version": wanted.get(node), "changed_at": b["at"],
                           "context": ctx, "container": cont})
                }
                None => {
                    // no document: a generated, read-only README (C-17)
                    let content = if is_project {
                        format!(
                            "{GENERATED_MARK}\n{}",
                            body_to_readme(&format!("# {project_title}\n"), &kids, &named, true)
                        )
                    } else {
                        let d = titles.get(node).map(|t| t.1.clone()).unwrap_or_default();
                        generated_readme(&title_of(node), &d, &kids)
                    };
                    json!({"node": node, "path": path, "hash": file_hash(&content),
                           "content": content, "kind": "readme", "generated": true,
                           "context": ctx, "container": cont})
                }
            };
            taken.insert(path);
            files.push(entry);
        }
        // release documents: one file per release label
        for r in shown_releases {
            let id = r["_id"].as_str().unwrap_or_default();
            let Some(label) = r["label"].as_str() else {
                continue;
            };
            let Some(b) = wanted.get(id).and_then(|v| bodies.get(v)) else {
                continue;
            };
            let path = format!("docs/{label}.md");
            let rtree: std::sync::Arc<TreeIndex> = if id == rid {
                tree.clone()
            } else {
                self.tree(Some(id)).await?
            };
            // a release's children are its contexts; link the ones this export writes
            let mut kids: Vec<ChildLink> = crate::docs::tree_children(&rtree, id, &project_node)
                .into_iter()
                .filter(|c| coll_of(c) == "contexts" && tree.version(c).is_some())
                .map(|c| ChildLink {
                    title: title_of(&c),
                    link: relative_link(&path, &readme_of(&c)),
                    node: c,
                })
                .collect();
            kids.sort_by_key(|a| a.title.to_lowercase());
            let content = body_to_readme(b["body"].as_str().unwrap_or(""), &kids, &|_| None, false);
            files.push(
                json!({"node": id, "path": path, "hash": file_hash(&content),
                              "content": content, "kind": "release_doc",
                              "doc": doc_id_of.get(id), "version": wanted.get(id),
                              "changed_at": b["at"]}),
            );
        }

        files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        // what changed inside the window, and what the caller already holds
        let mut changed_since: Vec<String> = Vec::new();
        let mut sent = 0usize;
        for f in files.iter_mut() {
            let path = f["path"].as_str().unwrap_or_default().to_string();
            let in_window =
                since.is_some_and(|s| f["changed_at"].as_str().is_some_and(|at| at >= s));
            if in_window {
                changed_since.push(path.clone());
            }
            let same = have
                .get(&path)
                .is_some_and(|h| f["hash"].as_str() == Some(h.as_str()));
            if same && !in_window {
                if let Some(o) = f.as_object_mut() {
                    o.remove("content");
                }
            } else {
                sent += 1;
            }
        }
        Ok(json!({
            "project": project, "project_name": project_title, "as_of": as_of,
            "release": {"id": rid, "key": rel["_key"], "label": rel["label"],
                        "state": rel["state"], "root_hash": rel["root_hash"]},
            "manifest_path": MANIFEST_PATH,
            "files": files, "dirs": dirs, "since": since, "changed_since": changed_since,
            "sent": sent,
        }))
    }

    // ------------------------------------------------------------------ record

    /// The CLI reports what it did: a push (`kind` release, context, container or timer) or
    /// how far it has read the remote (`kind` pull). The hub only remembers it.
    pub async fn record_sync(&self, project: &str, by: &str, b: &Value) -> Result<Value> {
        let kind = b["kind"].as_str().unwrap_or("");
        if !matches!(kind, "release" | "context" | "container" | "timer" | "pull") {
            return Err(StoreError::Invalid(
                "kind must be release, context, container, timer or pull".into(),
            ));
        }
        let commit = b["commit"].as_str().unwrap_or("").trim().to_string();
        let sha_ok =
            |c: &str| (7..=64).contains(&c.len()) && c.bytes().all(|x| x.is_ascii_hexdigit());
        if !commit.is_empty() && !sha_ok(&commit) {
            return Err(StoreError::Invalid("commit must be a Git commit id".into()));
        }
        let mut state = self.sync_state(project).await?;
        let now = now_iso();
        if let Some(r) = b["remote"].as_str() {
            state["remote"] = json!(redact_url(r));
        }
        if let Some(br) = b["branch"].as_str() {
            state["branch"] = json!(br);
        }
        if kind == "timer" {
            // the moment the export was read, so the next window starts where this one ended
            let at = b["as_of"]
                .as_str()
                .filter(|s| parse_time(s).is_some())
                .unwrap_or(&now);
            state["last_timer_at"] = json!(at);
        }
        if kind == "pull" {
            if !commit.is_empty() {
                state["last_commit"] = json!(commit);
            }
            state["last_pull_at"] = json!(now);
            return self.save_sync_state(project, state).await;
        }
        let pushed = b["pushed"] != false && !commit.is_empty();
        if kind == "release" {
            let label = b["label"]
                .as_str()
                .ok_or_else(|| StoreError::Invalid("a release sync names its label".into()))?;
            let rid = self.resolve_release(label).await?;
            let rel = self.get_node(&rid).await?;
            if rel["state"] != "frozen" {
                return Err(StoreError::Conflict(format!(
                    "release {label} is open: only a frozen, complete release is synced"
                )));
            }
        }
        if pushed {
            let mut pushes = state["pushes"].as_array().cloned().unwrap_or_default();
            pushes.push(json!({
                "kind": kind, "commit": commit, "label": b["label"], "release": b["release"],
                "tag": b["tag"], "nodes": b["nodes"], "files": b["files"], "at": now, "by": by,
            }));
            if pushes.len() > PUSH_HISTORY {
                let cut = pushes.len() - PUSH_HISTORY;
                pushes.drain(..cut);
            }
            state["pushes"] = json!(pushes);
            state["last_commit"] = json!(commit);
            state["last_push_at"] = json!(now);
        }
        self.save_sync_state(project, state).await
    }

    // ------------------------------------------------------------------ pull

    /// The tests that exercise any of `nodes` (`tested_with`), plus the nodes that are tests
    /// themselves: what must pass before a change to those nodes is accepted.
    pub async fn tests_of(&self, nodes: &[String]) -> Result<Vec<String>> {
        let mut out: BTreeSet<String> = nodes
            .iter()
            .filter(|n| coll_of(n) == "tests")
            .cloned()
            .collect();
        let rows = self
            .aql(
                "FOR e IN @@tested_with FILTER e._from IN @nodes RETURN DISTINCT e._to",
                json!({"nodes": nodes}),
            )
            .await?;
        out.extend(rows.iter().filter_map(|v| v.as_str().map(str::to_string)));
        Ok(out.into_iter().collect())
    }

    /// The decision on a change found in Git (C-20): **apply** it as it came, **adapt** it to
    /// what the code looks like now, or **reject** it. Made by whoever holds the `git_change`
    /// work item: the hub's architect agent (its `git_decision` action), a CLI-wrapped agent
    /// or a person (`POST /api/sync/changes/{work_item}/decision`).
    ///
    /// Nothing is written into the tree here. Apply and adapt queue one ordinary coding work
    /// item (kind `apply_git_change`) that names the nodes, carries the files and names the
    /// tests that must pass; it goes through the usual gates (lock, review, formal tests) like
    /// any other change, and only its acceptance changes the code. For adapt, `files` gives
    /// the adapted content of the files that differ from what came from Git. Reject records
    /// why and queues nothing.
    pub async fn decide_git_change(
        &self,
        project: &str,
        work_item: &str,
        decision: &str,
        reason: &str,
        files: &[Value],
        by: &str,
    ) -> Result<Value> {
        let key = crate::key_of(work_item).to_string();
        let w = self.work_item(&key).await?;
        if w["project"] != json!(project) {
            return Err(StoreError::NotFound(format!("work item {key}")));
        }
        if w["kind"] != GIT_CHANGE_KIND {
            return Err(StoreError::Invalid(format!(
                "work item {key} is not a change from Git"
            )));
        }
        if !matches!(decision, "apply" | "adapt" | "reject") {
            return Err(StoreError::Invalid(
                "the decision on a change from Git is apply, adapt or reject".into(),
            ));
        }
        if w["git"]["decision"].is_object() {
            return Err(StoreError::Conflict(format!(
                "work item {key} was already decided: {}",
                w["git"]["decision"]["decision"].as_str().unwrap_or("?")
            )));
        }
        let reason = reason.trim();
        if decision != "apply" && reason.is_empty() {
            return Err(StoreError::Invalid(format!(
                "say why the change is {}",
                if decision == "adapt" {
                    "adapted"
                } else {
                    "rejected"
                }
            )));
        }
        let mut record = json!({"decision": decision, "reason": reason, "by": by, "at": now_iso()});
        let mut queued = Value::Null;
        if decision != "reject" {
            // the files as they came from Git, with the adapted content where one is given
            let mut carried: Vec<Value> = Vec::new();
            for f in w["task"]["files"].as_array().cloned().unwrap_or_default() {
                let path = f["path"].as_str().unwrap_or("");
                let adapted = files.iter().find(|a| a["path"].as_str() == Some(path));
                let mut entry = json!({"path": path, "action": f["action"], "node": f["node"],
                                       "component": f["component"], "content": f["content"]});
                if let Some(a) = adapted {
                    if decision != "adapt" {
                        return Err(StoreError::Invalid(format!(
                            "{path}: content is given only when the change is adapted"
                        )));
                    }
                    let Some(text) = a["content"].as_str() else {
                        return Err(StoreError::Invalid(format!(
                            "{path}: an adapted file gives its `content`"
                        )));
                    };
                    entry["content"] = json!(text);
                    entry["adapted"] = json!(true);
                }
                carried.push(entry);
            }
            if let Some(a) = files
                .iter()
                .find(|a| !carried.iter().any(|c| c["path"] == a["path"]))
            {
                return Err(StoreError::Invalid(format!(
                    "{} is not a file of this change",
                    a["path"].as_str().unwrap_or("?")
                )));
            }
            if decision == "adapt" && !carried.iter().any(|c| c["adapted"] == true) {
                return Err(StoreError::Invalid(
                    "an adapted change gives the adapted content of at least one file (`files`)"
                        .into(),
                ));
            }
            let nodes: Vec<String> = carried
                .iter()
                .filter_map(|c| c["node"].as_str().map(str::to_string))
                .collect();
            let acceptance = self.for_project(project).tests_of(&nodes).await?;
            let target = match nodes.as_slice() {
                [one] => one.clone(),
                _ => crate::c4::project_node_of(project),
            };
            let label = w["based_on_release"].as_str().unwrap_or("").to_string();
            let item = self
                .enqueue(&NewWorkItem {
                    project: project.into(),
                    agent_type: "coding".into(),
                    kind: GIT_APPLY_KIND.into(),
                    target: Some(target),
                    acceptance_tests: acceptance,
                    priority: w["priority"]
                        .as_i64()
                        .unwrap_or(crate::queue::PRIORITY_NORMAL),
                    title: Some(format!(
                        "{} Git change {} (made against release {label})",
                        if decision == "adapt" {
                            "Adapt"
                        } else {
                            "Apply"
                        },
                        &w["git"]["commit"].as_str().unwrap_or("")
                            [..w["git"]["commit"].as_str().unwrap_or("").len().min(8)],
                    )),
                    requested_by: Some(by.to_string()),
                    task: json!({
                        "source": "git", "git_change": key, "decision": decision,
                        "reason": reason, "based_on_release": label, "git": w["task"]["git"],
                        "files": carried,
                        "note": "Make each node named in `files` read as the content given \
                                 there (a `deleted` file retires its node, an `added` file is \
                                 a new node in its component). The content was decided when \
                                 the change from Git was compared with the current code; do \
                                 not redesign it. The acceptance tests must pass.",
                    }),
                    ..Default::default()
                })
                .await?;
            let ik = item["_key"].as_str().unwrap_or_default().to_string();
            self.patch_work_item(&ik, json!({"based_on_release": label, "git": w["git"]}))
                .await?;
            record["work_item"] = json!(ik);
            queued = json!(ik);
        }
        let mut git = w["git"].clone();
        git["decision"] = record.clone();
        self.patch_work_item(&key, json!({"git": git})).await?;
        Ok(
            json!({"work_item": key, "decision": decision, "reason": reason,
                  "queued": queued, "based_on_release": w["based_on_release"]}),
        )
    }

    /// A commit found in Git becomes a **work item**, labelled with the exact release it was
    /// made against (C-20). Nothing else is written: no version, no edge into the tree. The
    /// hub's code is what it was until the item goes through the usual gates.
    ///
    /// A file whose content is what the hub already holds for that path's node in that
    /// release is left out (C-21), and so is an edit to a generated file (C-17). When nothing
    /// is left there is no work item. Sending the same commit twice gives the first item back.
    pub async fn sync_pull(&self, project: &str, by: &str, b: &Value) -> Result<Value> {
        let commit = b["commit"].as_str().unwrap_or("").trim().to_string();
        if !(7..=64).contains(&commit.len()) || !commit.bytes().all(|x| x.is_ascii_hexdigit()) {
            return Err(StoreError::Invalid(
                "a pull names the Git commit it carries".into(),
            ));
        }
        let based = b["based_on_release"]
            .as_str()
            .or(b["based_on"]["label"].as_str())
            .or(b["based_on"]["key"].as_str())
            .ok_or_else(|| {
                StoreError::Invalid(
                    "a change from Git names the release it was based on (based_on_release)".into(),
                )
            })?;
        let rid = self.resolve_release(based).await?;
        let rel = self.get_node(&rid).await?;
        let label = rel["label"].as_str().unwrap_or(based).to_string();
        // the same commit again: the item it already made
        let earlier = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.kind == @k AND w.git.commit == @c
                   LIMIT 1 RETURN w",
                json!({"@w": crate::queue::WORK_ITEMS, "p": project, "k": GIT_CHANGE_KIND,
                       "c": commit}),
            )
            .await?;
        if let Some(w) = earlier.into_iter().next() {
            return Ok(json!({"work_item": w["_key"], "existing": true,
                             "based_on_release": w["based_on_release"],
                             "files": w["task"]["files"].as_array().map_or(0, |a| a.len()),
                             "skipped": [], "rejected": []}));
        }
        let tree = self.tree(Some(&rid)).await?;
        let mut kept: Vec<Value> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        let mut rejected: Vec<Value> = b["rejected"].as_array().cloned().unwrap_or_default();
        let mut nodes: BTreeSet<String> = BTreeSet::new();
        for f in b["files"].as_array().cloned().unwrap_or_default() {
            let path = f["path"].as_str().unwrap_or("").to_string();
            if path.is_empty()
                || path.starts_with('/')
                || path.split('/').any(|p| p == ".." || p.is_empty())
            {
                return Err(StoreError::Invalid(format!(
                    "`{path}` is not a repository path"
                )));
            }
            let action = f["action"].as_str().unwrap_or("modified");
            if !matches!(action, "modified" | "added" | "deleted" | "renamed") {
                return Err(StoreError::Invalid(format!(
                    "{path}: action must be modified, added, deleted or renamed"
                )));
            }
            let content = f["content"].as_str();
            // generated, read-only files take no edits (C-17)
            if path.starts_with(".kodehub/")
                || f["generated"] == true
                || content.is_some_and(kodehub_core::gitsync::is_generated)
            {
                rejected.push(json!({"path": path,
                    "reason": "generated by Kodehub and read-only: edits to it are not taken"}));
                continue;
            }
            let node = match f["node"].as_str() {
                Some(n) if !n.is_empty() => Some(self.db.qid(n)?),
                _ => None,
            };
            if let (Some(n), Some(text)) = (&node, content) {
                let hash = file_hash(text);
                // unchanged since the last sync: same path, same hash (C-21)
                let same_path = action != "renamed";
                let hub = if matches!(coll_of(n), "code" | "tests") {
                    self.node_file(&tree, n).await?
                } else {
                    None
                };
                let unchanged = match &hub {
                    Some(h) => h["hash"] == json!(hash) && h["path"] == json!(path),
                    None => f["base_hash"].as_str() == Some(hash.as_str()) && same_path,
                };
                if unchanged {
                    skipped.push(path);
                    continue;
                }
            }
            if let Some(n) = &node {
                nodes.insert(n.clone());
            }
            let mut entry = json!({"path": path, "action": action, "node": node,
                                   "from": f["from"], "base_hash": f["base_hash"],
                                   "component": f["component"]});
            if let Some(text) = content {
                entry["content"] = json!(text);
                entry["hash"] = json!(file_hash(text));
            }
            kept.push(entry);
        }
        rejected.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        if kept.is_empty() {
            return Ok(
                json!({"work_item": null, "existing": false, "based_on_release": label,
                             "files": 0, "skipped": skipped, "rejected": rejected}),
            );
        }
        let current = self.current_release().await?;
        let cur = self.get_node(&current).await?;
        let subject = b["message"]
            .as_str()
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let short = &commit[..commit.len().min(8)];
        let title = format!(
            "Git change {short} against release {label}{}",
            if subject.is_empty() {
                String::new()
            } else {
                format!(": {}", subject.chars().take(80).collect::<String>())
            }
        );
        let git = json!({"commit": commit, "parent": b["parent"], "author": b["author"],
                         "message": b["message"], "committed_at": b["committed_at"],
                         "remote": b["remote"].as_str().map(redact_url), "branch": b["branch"]});
        // what the item is about and what decides it is done (H-6): the one node the commit
        // touches (the project when it touches several), and the tests of every node touched
        let node_list: Vec<String> = nodes.iter().cloned().collect();
        let acceptance = self.tests_of(&node_list).await?;
        let target = match node_list.as_slice() {
            [one] => one.clone(),
            _ => crate::c4::project_node_of(project),
        };
        let w = self
            .enqueue(&NewWorkItem {
                project: project.into(),
                agent_type: GIT_CHANGE_AGENT.into(),
                kind: GIT_CHANGE_KIND.into(),
                target: Some(target),
                acceptance_tests: acceptance,
                priority: crate::queue::PRIORITY_NORMAL,
                title: Some(title),
                requested_by: Some(by.to_string()),
                task: json!({
                    "source": "git", "based_on_release": label,
                    "based_on": {"id": rid, "key": rel["_key"], "label": label,
                                 "root_hash": rel["root_hash"]},
                    "current_release": {"key": cur["_key"], "label": cur["label"]},
                    "git": git, "files": kept, "nodes": nodes, "rejected": rejected,
                    "note": "This change was made in the Git repository, against the release \
                             named in based_on_release. Kodehub's code was not changed. Compare \
                             each file with the node as it is in the current release, then \
                             apply the change, adapt it or reject it. Whatever is applied goes \
                             through the usual gates: its tests and use cases must pass.",
                }),
                ..Default::default()
            })
            .await?;
        let key = w["_key"].as_str().unwrap_or_default().to_string();
        self.patch_work_item(&key, json!({"based_on_release": label, "git": git}))
            .await?;
        let mut state = self.sync_state(project).await?;
        let mut pulled = state["pulled"].as_array().cloned().unwrap_or_default();
        pulled.push(
            json!({"commit": commit, "work_item": key, "based_on_release": label,
                           "files": kept.len(), "at": now_iso()}),
        );
        if pulled.len() > PUSH_HISTORY {
            let cut = pulled.len() - PUSH_HISTORY;
            pulled.drain(..cut);
        }
        state["pulled"] = json!(pulled);
        self.save_sync_state(project, state).await?;
        Ok(
            json!({"work_item": key, "existing": false, "based_on_release": label,
                  "files": kept.len(), "skipped": skipped, "rejected": rejected}),
        )
    }
}

/// A repository address without the user and password it may carry (never stored, never
/// logged). The rule is `kodehub_core::gitsync::redact_remote`, which the CLI applies too
/// before an address leaves the customer's machine.
pub fn redact_url(url: &str) -> String {
    kodehub_core::gitsync::redact_remote(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_address_is_stored_without_its_credential() {
        assert_eq!(
            redact_url("https://user:secret@example.com/a/b.git"),
            "https://example.com/a/b.git"
        );
        assert_eq!(
            redact_url("https://example.com/a/b.git"),
            "https://example.com/a/b.git"
        );
        assert_eq!(redact_url("file:///tmp/x@y/repo"), "file:///tmp/x@y/repo");
        assert_eq!(
            redact_url("git@github.com:you/repo.git"),
            "git@github.com:you/repo.git"
        );
        // a password may itself contain an `@`: no part of it survives
        for (given, want) in [
            (
                "https://someone:p@ss-SECRETTAIL@example.invalid/a.git",
                "https://example.invalid/a.git",
            ),
            (
                "https://a@b@c:d@e@example.invalid:8443/a.git",
                "https://example.invalid:8443/a.git",
            ),
            ("https://tok@en@example.invalid", "https://example.invalid"),
            (
                "https://u:p@ss@example.invalid?x=1",
                "https://example.invalid?x=1",
            ),
            (
                "https://u:p@ss@example.invalid#frag",
                "https://example.invalid#frag",
            ),
            (
                "ssh://git:p@ss@example.invalid/a/b.git",
                "ssh://example.invalid/a/b.git",
            ),
            // an `@` after the authority is part of the path, not a credential
            (
                "https://example.invalid/a@b/c.git",
                "https://example.invalid/a@b/c.git",
            ),
            (
                "https://u:p@ss@example.invalid/a@b/c.git",
                "https://example.invalid/a@b/c.git",
            ),
        ] {
            let got = redact_url(given);
            assert_eq!(got, want, "{given}");
            for part in ["SECRETTAIL", "p@ss", "ss@", "tok", "en@"] {
                assert!(!got.contains(part), "{given} left {part} in {got}");
            }
        }
    }
}
