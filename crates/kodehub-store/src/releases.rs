//! Releases (build spec Part B, A3.6; D-076 to D-080).
//!
//! A **release** is the project-level snapshot: the root of a tree of exact node versions
//! (`tree.rs`). This module holds what the build spec adds to it:
//!
//! - the **label**: `major`, `minor`, `patch`, optional `prerelease` and `build_metadata`, and
//!   the computed `label`; numbers left out are filled from the previous release and saved;
//! - the **root hash**: a Merkle-style hash over everything in the release, kept as its own
//!   field and recomputable from the tree ([`Store::verify_release`]);
//! - **candidate / complete**: an open release whose tests have not all passed is the candidate
//!   release; a release is complete when its tests and use cases pass and every declared build
//!   target has a build and passing tests;
//! - **build targets**: `build_targets` on a container or component (identity nodes),
//!   inherited from the container at read time.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use kodehub_core::model::now_iso;
use kodehub_core::semver::{validate_suffix, ReleaseLabel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::store::key_of;
use crate::{Result, Store, StoreError};

/// Languages whose components run on an interpreter or VM and so need no build target (H-28).
pub const INTERPRETED_LANGUAGES: &[&str] = &["python"];

/// The platform name of the machine this process runs on, as used in `build_targets`
/// (`linux`, `macos`, `windows`).
pub fn host_platform() -> &'static str {
    std::env::consts::OS
}

/// A platform name as it is stored on results and builds: lower case, short, one word
/// (`linux`, `macos`, `windows`, …). An empty name is this machine's.
pub fn platform_name(raw: &str) -> Result<String> {
    if raw.trim().is_empty() {
        return Ok(host_platform().to_string());
    }
    normalize_build_targets(&json!([raw]))?
        .into_iter()
        .next()
        .ok_or_else(|| {
            StoreError::Invalid("platform is a name such as linux, macos, windows".into())
        })
}

/// Label of a project's first release when no numbers are given.
pub const FIRST_LABEL: (u64, u64, u64) = (0, 1, 0);

/// Properties of a release that Kodehub sets and a client can never write (`sys`, N-3).
pub const RELEASE_SYS_FIELDS: &[&str] = &[
    "label",
    "root_hash",
    "frozen_at",
    "state",
    "number",
    "tree_rev",
];

/// What a caller may give when opening a release. Everything is optional.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewRelease {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub major: Option<u64>,
    #[serde(default)]
    pub minor: Option<u64>,
    #[serde(default)]
    pub patch: Option<u64>,
    #[serde(default)]
    pub prerelease: Option<String>,
    #[serde(default)]
    pub build_metadata: Option<String>,
    /// The release whose tree it starts from.
    #[serde(default)]
    pub based_on: Option<String>,
}

/// The label fields of a stored release document.
pub fn label_of(doc: &Value) -> Option<ReleaseLabel> {
    Some(ReleaseLabel {
        major: doc["major"].as_u64()?,
        minor: doc["minor"].as_u64()?,
        patch: doc["patch"].as_u64()?,
        prerelease: doc["prerelease"].as_str().map(str::to_string),
        build_metadata: doc["build_metadata"].as_str().map(str::to_string),
    })
}

/// Order two release documents: semantic-versioning precedence, then creation order.
pub fn compare_releases(a: &Value, b: &Value) -> Ordering {
    let by_label = match (label_of(a), label_of(b)) {
        (Some(x), Some(y)) => x.precedence(&y),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => Ordering::Equal,
    };
    by_label.then_with(|| a["number"].as_i64().cmp(&b["number"].as_i64()))
}

/// Sort release documents newest first.
pub fn sort_newest_first(v: &mut [Value]) {
    v.sort_by(|a, b| compare_releases(b, a));
}

/// Fill the label of a new release (pure; `existing` are the project's other releases).
///
/// - `major`: given, else the previous (highest) release's, else 0.
/// - `minor`: given; else 0 when a major other than the previous one was given; else the
///   previous release's; else 1 (a project starts at 0.1.0).
/// - `patch`: given; else one more than the highest patch already used with that major and
///   minor; else 0.
pub fn fill_label(new: &NewRelease, existing: &[ReleaseLabel]) -> Result<ReleaseLabel> {
    let prev = existing.iter().max_by(|a, b| a.precedence(b));
    let major = new.major.or(prev.map(|p| p.major)).unwrap_or(FIRST_LABEL.0);
    let minor = match (new.minor, prev) {
        (Some(m), _) => m,
        (None, Some(p)) if p.major == major => p.minor,
        (None, Some(_)) => 0,
        (None, None) if new.major.is_some() => 0,
        (None, None) => FIRST_LABEL.1,
    };
    let patch = new.patch.unwrap_or_else(|| {
        existing
            .iter()
            .filter(|l| l.major == major && l.minor == minor)
            .map(|l| l.patch + 1)
            .max()
            .unwrap_or(FIRST_LABEL.2)
    });
    let clean = |what: &str, v: &Option<String>| -> Result<Option<String>> {
        match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => {
                validate_suffix(what, s).map_err(StoreError::Invalid)?;
                Ok(Some(s.to_string()))
            }
            None => Ok(None),
        }
    };
    let label = ReleaseLabel {
        major,
        minor,
        patch,
        prerelease: clean("prerelease", &new.prerelease)?,
        build_metadata: clean("build_metadata", &new.build_metadata)?,
    };
    if let Some(dup) = existing
        .iter()
        .find(|l| l.precedence(&label) == Ordering::Equal)
    {
        return Err(StoreError::Conflict(format!(
            "release {} already exists; a release label is used once (build metadata does not make a new release)",
            dup.core()
        )));
    }
    Ok(label)
}

/// The Merkle root of a release: its root context versions as (node id, tree hash), sorted.
/// Each `tree_hash` covers the version's definition and the ids of its child versions, and a
/// version id is derived from its node and its own hash, so the root covers the whole tree.
pub fn root_hash(roots: &[(String, String)]) -> String {
    let mut sorted: Vec<&(String, String)> = roots.iter().collect();
    sorted.sort();
    sorted.dedup();
    let mut h = blake3::Hasher::new();
    h.update(b"kodehub-release-v1\n");
    for (node, tree_hash) in sorted {
        h.update(node.as_bytes());
        h.update(b"\t");
        h.update(tree_hash.as_bytes());
        h.update(b"\n");
    }
    h.finalize().to_hex().to_string()
}

fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| {
        a.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    })
}

/// Check and normalise a `build_targets` value: a list of short platform names.
pub fn normalize_build_targets(v: &Value) -> Result<Vec<String>> {
    let bad = || {
        StoreError::Invalid(
            "build_targets is a list of platform names such as macos, linux, windows".into(),
        )
    };
    let arr = v.as_array().ok_or_else(bad)?;
    let mut out = BTreeSet::new();
    for x in arr {
        let s = x.as_str().ok_or_else(bad)?.trim().to_ascii_lowercase();
        if s.is_empty()
            || s.len() > 40
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(bad());
        }
        out.insert(s);
    }
    Ok(out.into_iter().collect())
}

impl Store {
    // ------------------------------------------------------------------ labels

    /// The label a new (or relabelled) release gets. `except`: the release being relabelled.
    pub(crate) async fn fill_release_label(
        &self,
        new: &NewRelease,
        except: Option<&str>,
    ) -> Result<ReleaseLabel> {
        let existing: Vec<ReleaseLabel> = self
            .aql("FOR v IN @@releases RETURN v", json!({}))
            .await?
            .iter()
            .filter(|d| except.is_none_or(|e| d["_id"] != e))
            .filter_map(label_of)
            .collect();
        fill_label(new, &existing)
    }

    /// `releases/<key>` for a key, an id, or a label (`1.2.0`).
    pub async fn resolve_release(&self, r: &str) -> Result<String> {
        if let Ok(id) = self.release_id(r) {
            if self.get_node(&id).await.is_ok() {
                return Ok(id);
            }
        }
        if let Ok(want) = ReleaseLabel::parse(r) {
            for d in self.aql("FOR v IN @@releases RETURN v", json!({})).await? {
                if label_of(&d).is_some_and(|l| l.precedence(&want) == Ordering::Equal) {
                    return Ok(d["_id"].as_str().unwrap_or_default().to_string());
                }
            }
        }
        Err(StoreError::NotFound(format!("release {r}")))
    }

    /// Change the human name or the label numbers of an **open** release. The label and the
    /// root hash are computed; a frozen release refuses. Other releases keep their saved
    /// numbers whatever this one becomes (N-4).
    pub async fn update_release(&self, release: &str, patch: &Value, by: &str) -> Result<Value> {
        let id = self.release_id(release)?;
        let doc = self.get_node(&id).await?;
        let obj = patch
            .as_object()
            .ok_or_else(|| StoreError::Invalid("a release patch is an object".into()))?;
        const EDITABLE: &[&str] = &[
            "addresses",
            "promotion",
            "name",
            "major",
            "minor",
            "patch",
            "prerelease",
            "build_metadata",
        ];
        for k in obj.keys() {
            if RELEASE_SYS_FIELDS.contains(&k.as_str()) {
                return Err(StoreError::Invalid(format!(
                    "`{k}` of a release is set by Kodehub and cannot be written"
                )));
            }
            if !EDITABLE.contains(&k.as_str()) {
                return Err(StoreError::Invalid(format!(
                    "`{k}` is not an editable property of a release"
                )));
            }
        }
        if doc["state"] != "open" {
            return Err(StoreError::Immutable(format!(
                "release {} is frozen and cannot be edited",
                doc["label"].as_str().unwrap_or(&id)
            )));
        }
        let cur = label_of(&doc)
            .ok_or_else(|| StoreError::Invariant(format!("{id} has no label numbers")))?;
        let num = |k: &str, cur: u64| -> Result<Option<u64>> {
            match obj.get(k) {
                None => Ok(Some(cur)),
                Some(v) => v.as_u64().map(Some).ok_or_else(|| {
                    StoreError::Invalid(format!("`{k}` of a release is a whole number"))
                }),
            }
        };
        let text = |k: &str, cur: &Option<String>| -> Result<Option<String>> {
            match obj.get(k) {
                None => Ok(cur.clone()),
                Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(StoreError::Invalid(format!("`{k}` of a release is text"))),
            }
        };
        let wanted = NewRelease {
            name: None,
            major: num("major", cur.major)?,
            minor: num("minor", cur.minor)?,
            patch: num("patch", cur.patch)?,
            prerelease: text("prerelease", &cur.prerelease)?,
            build_metadata: text("build_metadata", &cur.build_metadata)?,
            based_on: None,
        };
        // what it is to address, and its promotion rule (15.2)
        if let Some(a) = obj.get("addresses") {
            if !(a.is_null() || a.as_array().is_some_and(|l| l.iter().all(Value::is_string))) {
                return Err(StoreError::Invalid(
                    "`addresses` of a release is a list of requirement or bug ids".into(),
                ));
            }
        }
        if let Some(p) = obj.get("promotion") {
            let ok = p.is_null()
                || (p.is_object()
                    && p["passing_runs"]
                        .as_u64()
                        .is_some_and(|n| (1..=50).contains(&n))
                    && (p["approver"].is_null() || p["approver"].is_string()));
            if !ok {
                return Err(StoreError::Invalid(
                    "`promotion` is {passing_runs: 1 to 50, approver: a user or empty}".into(),
                ));
            }
        }
        let label = self.fill_release_label(&wanted, Some(&id)).await?;
        // optional properties are removed, not stored as null (N-3)
        let mut next = doc.clone();
        let o = next.as_object_mut().expect("a document");
        for k in ["_id", "_rev"] {
            o.remove(k);
        }
        o.insert("major".into(), json!(label.major));
        o.insert("minor".into(), json!(label.minor));
        o.insert("patch".into(), json!(label.patch));
        o.insert("label".into(), json!(label.label()));
        for (k, v) in [
            ("prerelease", &label.prerelease),
            ("build_metadata", &label.build_metadata),
        ] {
            match v {
                Some(x) => o.insert(k.into(), json!(x)),
                None => o.remove(k),
            };
        }
        for k in ["addresses", "promotion"] {
            match obj.get(k) {
                Some(Value::Null) => {
                    o.remove(k);
                }
                Some(v) => {
                    o.insert(k.into(), v.clone());
                }
                None => {}
            }
        }
        match obj.get("name") {
            Some(Value::String(s)) if !s.trim().is_empty() => {
                o.insert("name".into(), json!(s.trim()));
            }
            Some(Value::Null) | Some(Value::String(_)) => {
                o.remove("name");
            }
            Some(_) => return Err(StoreError::Invalid("`name` of a release is text".into())),
            None => {}
        }
        o.insert("updated_at".into(), json!(now_iso()));
        o.insert("updated_by".into(), json!(by));
        // compare-and-set on the state: a release frozen meanwhile is not edited
        let done = self
            .aql(
                "FOR d IN @@releases FILTER d._key == @k AND d.state == 'open'
                   REPLACE d WITH MERGE(@doc, {tree_rev: d.tree_rev, root_hash: d.root_hash})
                   IN @@releases RETURN NEW",
                json!({"k": key_of(&id), "doc": next}),
            )
            .await?;
        done.into_iter().next().ok_or_else(|| {
            StoreError::Conflict(format!("{id} changed while it was being relabelled; retry"))
        })
    }

    // ------------------------------------------------------------------ root hash

    /// The root hash of a release as its root edges stand (inside `trx` when given). A leaf hung
    /// straight from the release (misplaced code, D-183) counts with its content hash, as
    /// `verify_release` computes it.
    pub(crate) async fn compute_root_hash(
        &self,
        release_id: &str,
        trx: Option<&str>,
    ) -> Result<String> {
        let rows = self
            .db
            .aql(
                "FOR e IN @@contains FILTER e._from == @r LET v = DOCUMENT(e._to)
                   RETURN [v.node, NOT_NULL(v.tree_hash, v.content_hash)]",
                json!({"r": release_id}),
                trx,
            )
            .await?;
        let roots: Vec<(String, String)> = rows
            .iter()
            .filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_str()?.to_string())))
            .collect();
        if roots.len() != rows.len() {
            return Err(StoreError::Invariant(format!(
                "{release_id} has a root version without a tree hash"
            )));
        }
        Ok(root_hash(&roots))
    }

    /// Recompute a release's root hash from the content of every version in its tree and
    /// compare it with the stored one (supply-chain check, H-29). Every hash is derived again
    /// from what it covers: leaf content, C4 definitions, child lists and version keys.
    pub async fn verify_release(&self, release: &str) -> Result<Value> {
        let id = self.release_id(release)?;
        let doc = self.get_node(&id).await?;
        let project = self.db.require_project()?;
        let rows = self
            .aql(
                "FOR v, e IN 1..8 OUTBOUND @r @@contains RETURN {v, parent: e._from}",
                json!({"r": id}),
            )
            .await?;
        let mut docs: BTreeMap<String, Value> = BTreeMap::new();
        let mut children: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for r in &rows {
            let (Some(vid), Some(parent)) = (r["v"]["_id"].as_str(), r["parent"].as_str()) else {
                continue;
            };
            let mut v = r["v"].clone();
            // the hash of a leaf covers its body, wherever the body is kept (H-3)
            self.hydrate_source(&mut v).await?;
            docs.insert(vid.to_string(), v);
            children
                .entry(parent.to_string())
                .or_default()
                .insert(vid.to_string());
        }
        let mut mismatches: Vec<Value> = Vec::new();
        let mut roots: Vec<(String, String)> = Vec::new();
        for (vid, v) in &docs {
            let coll = vid.split_once('/').map(|x| x.0).unwrap_or_default();
            let node = v["node"].as_str().unwrap_or_default();
            let leaf = coll == "code_versions" || coll == "test_versions";
            let content_hash = if leaf {
                crate::store::version_content_from_doc(v)?
                    .normalized()
                    .hash()
            } else {
                crate::c4::c4_hash(&v["definition"])
            };
            if v["content_hash"] != json!(content_hash) {
                mismatches.push(json!({"version": vid, "field": "content_hash",
                                       "stored": v["content_hash"], "computed": content_hash}));
            }
            let own_hash = if leaf {
                content_hash
            } else {
                let kids: Vec<String> = children
                    .get(vid)
                    .map(|k| k.iter().cloned().collect())
                    .unwrap_or_default();
                let th = crate::tree::tree_hash(&content_hash, &kids);
                if v["tree_hash"] != json!(th) {
                    mismatches.push(json!({"version": vid, "field": "tree_hash",
                                           "stored": v["tree_hash"], "computed": th}));
                }
                th
            };
            let key = crate::tree::version_key(&project, node, &own_hash);
            if key_of(vid) != key {
                mismatches.push(json!({"version": vid, "field": "_key", "computed": key}));
            }
            if children.get(&id).is_some_and(|c| c.contains(vid)) {
                roots.push((node.to_string(), own_hash));
            }
        }
        let computed = root_hash(&roots);
        Ok(json!({
            "release": id, "label": doc["label"], "root_hash": doc["root_hash"],
            "computed": computed, "versions": docs.len(), "mismatches": mismatches,
            "ok": mismatches.is_empty() && doc["root_hash"] == json!(computed),
        }))
    }

    /// What reading a release costs: the rows the one walk returns (each is one version
    /// document reached over one `contains` edge) and ArangoDB's own scan counters for it.
    pub async fn tree_read_cost(&self, release: &str) -> Result<Value> {
        let id = self.release_id(release)?;
        let (rows, stats) = self
            .db
            .aql_with_stats(crate::tree::TREE_WALK, json!({"pv": id}))
            .await?;
        Ok(json!({
            "release": id, "documents": rows.len(), "edges": rows.len(),
            "scanned_index": stats["scannedIndex"], "scanned_full": stats["scannedFull"],
            "cursors_created": stats["cursorsCreated"],
        }))
    }

    // ------------------------------------------------------------------ build targets

    /// Set (or, with `None`, clear) the explicit `build_targets` of a container or component.
    /// Clearing restores inheritance; nothing is written to children (N-5).
    pub async fn set_build_targets(&self, node: &str, targets: Option<&Value>) -> Result<Value> {
        let node = self.db.qid(node)?;
        let (coll, key) = node
            .split_once('/')
            .ok_or_else(|| StoreError::Invalid(format!("bad node id {node}")))?;
        if !matches!(coll, "containers" | "components") {
            return Err(StoreError::Invalid(
                "build_targets belong to a container or a component".into(),
            ));
        }
        match targets {
            Some(t) => {
                let list = normalize_build_targets(t)?;
                self.db
                    .patch(coll, key, &json!({"build_targets": list}), None)
                    .await?;
            }
            None => {
                self.aql(
                    "FOR d IN @@c FILTER d._key == @k
                       REPLACE d WITH UNSET(d, 'build_targets') IN @@c",
                    json!({"@c": coll, "k": key}),
                )
                .await?;
            }
        }
        self.effective_build_targets(&node).await
    }

    /// The build targets of a container or component with where the value comes from:
    /// `{build_targets, source, inherited}`. A component uses its own value when set, else its
    /// container's; an interpreted component has none (H-28).
    pub async fn effective_build_targets(&self, node: &str) -> Result<Value> {
        let node = self.db.qid(node)?;
        let none = json!({"build_targets": [], "source": Value::Null, "inherited": false});
        if !node.starts_with("components/") && !node.starts_with("containers/") {
            self.get_node(&node).await?;
            return Ok(none);
        }
        // the one inheritance resolver (N-5): the node, its container, …, the cluster
        let inh = self.inherited(&node).await?;
        let lang = inh["properties"]["language"]["value"].as_str();
        if node.starts_with("components/") && self.component_is_interpreted(&node, lang).await? {
            return Ok(json!({"build_targets": [], "source": "interpreted", "inherited": false}));
        }
        let r = &inh["properties"]["build_targets"];
        Ok(match strings(&r["value"]) {
            Some(t) => json!({"build_targets": t, "source": r["source"],
                              "inherited": r["inherited"], "via": r["via"]}),
            None => none,
        })
    }

    /// A component is interpreted when its `language` (its own, else inherited from its
    /// container and so on up: N-5) says so or, with none anywhere, when it holds code and
    /// all of it is in interpreted languages.
    async fn component_is_interpreted(
        &self,
        component: &str,
        language: Option<&str>,
    ) -> Result<bool> {
        if let Some(l) = language {
            return Ok(INTERPRETED_LANGUAGES.contains(&l));
        }
        let langs = self
            .aql(
                "FOR e IN @@contains FILTER e._from == @n
                   AND PARSE_IDENTIFIER(e._to).collection == 'code'
                   RETURN DISTINCT DOCUMENT(e._to).language",
                json!({"n": component}),
            )
            .await?;
        Ok(!langs.is_empty()
            && langs.iter().all(|l| {
                l.as_str()
                    .is_some_and(|l| INTERPRETED_LANGUAGES.contains(&l))
            }))
    }

    /// The platform to record on a build or a test run of these leaf versions (keys or ids):
    /// `Some(platform)` when a component holding one of them declares build targets, else
    /// `None` (`platform` is optional and stored only then; A10.2 `builds`, `test_logs`).
    pub async fn platform_if_targeted(
        &self,
        versions: &[String],
        platform: &str,
    ) -> Result<Option<String>> {
        let mut ids: Vec<String> = Vec::new();
        for v in versions {
            if v.contains('/') {
                ids.push(self.db.qid(v)?);
            } else {
                let k = self.db.pkey(v)?;
                ids.push(format!("code_versions/{k}"));
                ids.push(format!("test_versions/{k}"));
            }
        }
        let components = self
            .aql(
                "FOR id IN @ids LET d = DOCUMENT(id) FILTER d != null
                   FOR e IN @@contains FILTER e._to == d.node
                     AND PARSE_IDENTIFIER(e._from).collection == 'components'
                   RETURN DISTINCT e._from",
                json!({"ids": ids}),
            )
            .await?;
        for c in components.iter().filter_map(Value::as_str) {
            let eff = self.effective_build_targets(c).await?;
            if eff["build_targets"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
            {
                let p = normalize_build_targets(&json!([platform]))?;
                return Ok(p.into_iter().next());
            }
        }
        Ok(None)
    }

    // ------------------------------------------------------------------ candidate, complete

    /// Approve a release candidate (15.2, D-176): its rule is met and the approver (when the
    /// release names one) is the person; the release is recorded as approved and frozen.
    pub async fn approve_release(&self, release: &str, by: &str) -> Result<Value> {
        let id = self.release_id(release)?;
        let st = self.release_status(&id).await?;
        if st["stage"] != "candidate" {
            return Err(StoreError::Invalid(format!(
                "this release is not a release candidate yet: {} of {} passing runs in a row",
                st["passing_runs"], st["passing_runs_needed"]
            )));
        }
        let doc = self.get_node(&id).await?;
        if let Some(a) = doc["promotion"]["approver"]
            .as_str()
            .filter(|a| !a.trim().is_empty())
        {
            let who = by.trim_start_matches("users/");
            if a.trim_start_matches("users/") != who {
                return Err(StoreError::Invalid(format!(
                    "{a} approves this release, not {who}"
                )));
            }
        }
        let key = id.split_once('/').map(|x| x.1).unwrap_or(&id).to_string();
        self.db
            .patch(
                "releases",
                &key,
                &json!({"approved_by": by, "approved_at": now_iso()}),
                None,
            )
            .await?;
        self.freeze_release(&id, by, "approved as released").await
    }

    /// What a release exposes for people and for the later Git sync (B4.9, B4.10, B4.12):
    /// `tests_passed`, `use_cases_passed`, `candidate`, `complete` and the state of every
    /// declared build target.
    ///
    /// - `tests_passed`: every test in the release has passed at its closure hash there.
    /// - `use_cases_passed`: every live use case has a test and all of its tests passed.
    /// - `candidate`: the release is open and its tests have not all passed.
    /// - `complete`: tests and use cases passed, and every declared build target of every
    ///   component has a build for that platform and its tests passing on it.
    /// - `stage` (D-176): open, candidate (its promotion rule is met), released or frozen.
    pub async fn release_status(&self, release: &str) -> Result<Value> {
        let id = self.release_id(release)?;
        let doc = self.get_node(&id).await?;
        let view = self.view(Some(&id)).await?;
        let tests: Vec<&String> = view
            .g
            .symbols
            .values()
            .filter(|s| s.kind == kodehub_core::model::Kind::Test)
            .map(|s| &s.id)
            .collect();
        let passed = |t: &str| view.states.get(t).is_some_and(|s| s.status == "pass");
        let failing: Vec<&String> = tests.iter().copied().filter(|t| !passed(t)).collect();
        let tests_passed = failing.is_empty();

        let use_cases = self
            .aql(
                "FOR u IN @@use_cases FILTER u.state == 'live' RETURN {id: u._id, name: u.name}",
                json!({}),
            )
            .await?;
        let mut use_cases_failing: Vec<Value> = Vec::new();
        for u in &use_cases {
            let uid = u["id"].as_str().unwrap_or_default();
            let ts: Vec<&str> = view
                .verified_by
                .get(uid)
                .map(|v| v.iter().map(|t| key_of(t)).collect())
                .unwrap_or_default();
            if ts.is_empty() || !ts.iter().all(|t| passed(t)) {
                use_cases_failing.push(u.clone());
            }
        }
        let use_cases_passed = use_cases_failing.is_empty();

        // declared build targets, component by component
        let mut targets: Vec<Value> = Vec::new();
        for comp in view.tree.nodes_in("components") {
            let eff = self.effective_build_targets(comp).await?;
            let declared = strings(&eff["build_targets"]).unwrap_or_default();
            if declared.is_empty() {
                continue;
            }
            let leaves: Vec<String> = view.tree.child_nodes(comp);
            let mut versions: Vec<String> = leaves
                .iter()
                .filter_map(|n| view.tree.version(n).map(str::to_string))
                .collect();
            versions.extend(view.tree.version(comp).map(str::to_string));
            let code: BTreeSet<String> = leaves.iter().cloned().collect();
            let mut comp_tests: BTreeSet<String> = leaves
                .iter()
                .filter(|n| n.starts_with("tests/"))
                .map(|n| key_of(n).to_string())
                .collect();
            comp_tests.extend(view.tested_with(&code));
            let pairs: Vec<Value> = comp_tests
                .iter()
                .filter_map(|t| {
                    let s = view.states.get(t)?;
                    Some(json!({"t": t, "v": s.version, "c": s.closure_hash}))
                })
                .collect();
            for platform in &declared {
                let built = !self
                    .aql(
                        "FOR e IN @@build_of FILTER e._to IN @versions
                           LET b = DOCUMENT(e._from)
                           FILTER b.platform == @p AND b.status != 'failed' LIMIT 1 RETURN 1",
                        json!({"versions": versions, "p": platform}),
                    )
                    .await?
                    .is_empty();
                let not_passed = self
                    .aql(
                        "FOR p IN @pairs
                           LET run = FIRST(FOR r IN @@test_logs FILTER r.test_version == p.v
                               AND r.closure_hash == p.c AND r.platform == @p
                               AND r.formal != false AND r.kind != 'run'
                               SORT r.ran_at DESC LIMIT 1 RETURN r.status)
                           FILTER run != 'pass' RETURN p.t",
                        json!({"pairs": pairs, "p": platform}),
                    )
                    .await?;
                let tests_ok = not_passed.is_empty() && pairs.len() == comp_tests.len();
                targets.push(json!({
                    "component": comp, "platform": platform, "source": eff["source"],
                    "inherited": eff["inherited"], "built": built, "tests_passed": tests_ok,
                    "tests_not_passed": not_passed, "ok": built && tests_ok,
                }));
            }
        }
        let targets_ok = targets.iter().all(|t| t["ok"] == true);
        let open = doc["state"] == "open";
        // the promotion rule (15.2): this many passing runs of the whole project in a row,
        // since the release was opened, make it a release candidate; an approval releases it
        let need = doc["promotion"]["passing_runs"].as_u64().unwrap_or(3);
        let runs = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.agent_type == 'test_run'
                   AND w.state IN ['done', 'failed'] AND w.done_at >= @since
                   AND (w.task.scope == 'project' OR w.target == 'project' OR w.target == null)
                   SORT w.done_at DESC LIMIT 60
                   RETURN w.state == 'done' AND w.result.failed == 0 AND w.result.passed > 0",
                json!({"@w": crate::queue::WORK_ITEMS, "p": self.db.require_project()?,
                       "since": doc["created_at"].as_str().unwrap_or("")}),
            )
            .await
            .unwrap_or_default();
        let passing_runs = runs.iter().take_while(|r| **r == json!(true)).count() as u64;
        let stage = if doc["approved_by"].is_string() {
            "released"
        } else if !open {
            "frozen"
        } else if passing_runs >= need {
            "candidate"
        } else {
            "open"
        };
        Ok(json!({
            "tests": tests.len(),
            "tests_passed": tests_passed,
            "tests_not_passed": failing,
            "use_cases_passed": use_cases_passed,
            "use_cases_not_passed": use_cases_failing,
            "candidate": open && !tests_passed,
            "build_targets": targets,
            "complete": tests_passed && use_cases_passed && targets_ok,
            "passing_runs": passing_runs, "passing_runs_needed": need, "stage": stage,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(s: &str) -> ReleaseLabel {
        ReleaseLabel::parse(s).unwrap()
    }

    fn new(major: Option<u64>, minor: Option<u64>, patch: Option<u64>) -> NewRelease {
        NewRelease {
            major,
            minor,
            patch,
            ..Default::default()
        }
    }

    #[test]
    fn first_release_and_patch_plus_one() {
        assert_eq!(
            fill_label(&new(None, None, None), &[]).unwrap().label(),
            "0.1.0"
        );
        assert_eq!(
            fill_label(&new(None, None, None), &[l("1.4.7")])
                .unwrap()
                .label(),
            "1.4.8"
        );
        // "previous" is the highest release, not the last one created
        assert_eq!(
            fill_label(
                &new(None, None, None),
                &[l("1.4.7"), l("1.2.9"), l("0.9.0")]
            )
            .unwrap()
            .label(),
            "1.4.8"
        );
    }

    #[test]
    fn a_new_minor_or_major_starts_at_zero() {
        let have = [l("1.4.7")];
        assert_eq!(
            fill_label(&new(None, Some(5), None), &have)
                .unwrap()
                .label(),
            "1.5.0"
        );
        assert_eq!(
            fill_label(&new(Some(2), None, None), &have)
                .unwrap()
                .label(),
            "2.0.0"
        );
        assert_eq!(
            fill_label(&new(Some(3), None, None), &[]).unwrap().label(),
            "3.0.0"
        );
        // the same minor as before: the next free patch
        assert_eq!(
            fill_label(&new(None, Some(4), None), &have)
                .unwrap()
                .label(),
            "1.4.8"
        );
        // an older line: one after the highest patch used on that line
        let have = [l("1.4.7"), l("1.2.3")];
        assert_eq!(
            fill_label(&new(None, Some(2), None), &have)
                .unwrap()
                .label(),
            "1.2.4"
        );
        assert_eq!(
            fill_label(&new(None, None, Some(30)), &have)
                .unwrap()
                .label(),
            "1.4.30"
        );
    }

    #[test]
    fn a_label_is_used_once_and_suffixes_are_checked() {
        let have = [l("1.4.7")];
        assert!(matches!(
            fill_label(&new(Some(1), Some(4), Some(7)), &have),
            Err(StoreError::Conflict(_))
        ));
        // build metadata does not make a different release
        let mut n = new(Some(1), Some(4), Some(7));
        n.build_metadata = Some("win".into());
        assert!(matches!(
            fill_label(&n, &have),
            Err(StoreError::Conflict(_))
        ));
        // a pre-release of the same number is a different release
        let mut n = new(Some(1), Some(4), Some(7));
        n.prerelease = Some("beta.1".into());
        assert_eq!(fill_label(&n, &have).unwrap().label(), "1.4.7-beta.1");
        n.prerelease = Some("not ok".into());
        assert!(matches!(fill_label(&n, &have), Err(StoreError::Invalid(_))));
        // blank suffixes are left out, not stored
        let mut n = new(None, None, None);
        n.prerelease = Some("  ".into());
        assert_eq!(fill_label(&n, &have).unwrap().prerelease, None);
    }

    #[test]
    fn releases_sort_by_label_then_creation() {
        let d = |label: &str, number: i64| {
            let x = l(label);
            json!({"major": x.major, "minor": x.minor, "patch": x.patch,
                   "prerelease": x.prerelease, "build_metadata": x.build_metadata,
                   "label": x.label(), "number": number})
        };
        let mut v = vec![
            d("1.2.9", 1),
            d("1.2.10", 2),
            d("1.2.3-beta.1", 5),
            d("1.2.3", 3),
            d("0.9.0", 4),
        ];
        sort_newest_first(&mut v);
        let labels: Vec<&str> = v.iter().filter_map(|x| x["label"].as_str()).collect();
        assert_eq!(
            labels,
            vec!["1.2.10", "1.2.9", "1.2.3", "1.2.3-beta.1", "0.9.0"]
        );
    }

    #[test]
    fn root_hash_is_order_free_and_content_bound() {
        let a = ("contexts/p.a".to_string(), "h1".to_string());
        let b = ("contexts/p.b".to_string(), "h2".to_string());
        assert_eq!(
            root_hash(&[a.clone(), b.clone()]),
            root_hash(&[b.clone(), a.clone()])
        );
        assert_ne!(
            root_hash(std::slice::from_ref(&a)),
            root_hash(&[a.clone(), b.clone()])
        );
        assert_ne!(
            root_hash(std::slice::from_ref(&a)),
            root_hash(&[("contexts/p.a".to_string(), "h9".to_string())])
        );
        assert_ne!(root_hash(&[]), root_hash(&[a]));
        assert_eq!(root_hash(&[]).len(), 64);
    }

    #[test]
    fn build_targets_are_normalised() {
        assert_eq!(
            normalize_build_targets(&json!(["Windows", "linux", "linux", " macos "])).unwrap(),
            vec!["linux", "macos", "windows"]
        );
        assert!(normalize_build_targets(&json!([])).unwrap().is_empty());
        assert!(normalize_build_targets(&json!("linux")).is_err());
        assert!(normalize_build_targets(&json!(["a b"])).is_err());
        assert!(normalize_build_targets(&json!([1])).is_err());
    }
}
