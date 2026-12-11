//! Start-up data migrations. Each is idempotent and safe to run again after a crash.
//!
//! **Releases rename (build spec B4.5, N-9; D-076).** A database written by the build before
//! Part B keeps a project's snapshots in a collection named after the old term (spelled out
//! only in [`OLD_RELEASES`]) and links a project to them with `has_version`. This migration
//! moves them to `releases` / `has_release`, rewrites every edge endpoint and stored reference,
//! gives each release its label numbers and root hash, and drops the old collection. The named
//! graph is dropped (collections kept) so that bootstrap recreates it with the new edge
//! definitions.

use std::collections::BTreeMap;

use reqwest::Method;
use serde_json::{json, Value};

use crate::arango::GRAPH_NAME;
use crate::releases::{root_hash, FIRST_LABEL};
use crate::store::edge_key;
use crate::{Arango, Result, StoreError};

/// The collection that held releases before the rename.
pub const OLD_RELEASES: &str = concat!("project", "_versions");
const OLD_PREFIX: &str = concat!("project", "_versions/");
/// Old field names → new ones, wherever they appear in a migrated document.
const FIELD_RENAMES: &[(&str, &str)] = &[
    (concat!("project", "_version"), "release"),
    (concat!("project", "_version_name"), "release_label"),
    ("current_version", "default_release"),
];
/// Collections whose documents may hold a reference to a release in a field.
const REFERENCING: &[&str] = &["projects", "work_items", "deployments", "has_version"];

async fn collection_exists(db: &Arango, name: &str) -> Result<bool> {
    match db
        .db_raw(Method::GET, &format!("/_api/collection/{name}"), None)
        .await
    {
        Ok(_) => Ok(true),
        Err(StoreError::Arango { num: 1203, .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

async fn ensure_collection(db: &Arango, name: &str, edge: bool) -> Result<()> {
    let body = json!({"name": name, "type": if edge { 3 } else { 2 }});
    match db
        .db_raw(Method::POST, "/_api/collection", Some(&body))
        .await
    {
        Ok(_) | Err(StoreError::Arango { num: 1207, .. }) => Ok(()),
        Err(e) => Err(e),
    }
}

fn new_ref(s: &str) -> Option<String> {
    s.strip_prefix(OLD_PREFIX).map(|k| format!("releases/{k}"))
}

/// Rewrite old field names and old release ids anywhere inside a document. Returns whether
/// anything changed. `_key`, `_id`, `_rev`, `_from` and `_to` are handled by the caller.
pub fn rewrite_references(v: &mut Value) -> bool {
    match v {
        Value::String(s) => match new_ref(s) {
            Some(n) => {
                *s = n;
                true
            }
            None => false,
        },
        Value::Array(a) => a.iter_mut().fold(false, |c, x| rewrite_references(x) | c),
        Value::Object(o) => {
            let mut changed = false;
            for (old, new) in FIELD_RENAMES {
                if let Some(x) = o.remove(*old) {
                    o.insert((*new).to_string(), x);
                    changed = true;
                }
            }
            for (k, x) in o.iter_mut() {
                if !k.starts_with('_') {
                    changed |= rewrite_references(x);
                }
            }
            changed
        }
        _ => false,
    }
}

/// Run the releases rename when the old collection is present. Returns a summary
/// (`None` when there was nothing to migrate).
pub async fn migrate_releases(db: &Arango) -> Result<Option<Value>> {
    if !collection_exists(db, OLD_RELEASES).await? {
        return Ok(None);
    }
    // the old graph names the old collection in its edge definitions: drop the graph (not
    // the data); bootstrap recreates it from the ontology
    match db
        .db_raw(
            Method::DELETE,
            &format!("/_api/gharial/{GRAPH_NAME}?dropCollections=false"),
            None,
        )
        .await
    {
        Ok(_) | Err(StoreError::Arango { num: 1924, .. }) => {}
        Err(e) => return Err(e),
    }
    ensure_collection(db, "releases", false).await?;
    ensure_collection(db, "has_release", true).await?;

    // 1. the release documents, with label numbers: in creation order within each project
    //    the first is 0.1.0 and each later one is the next patch (the same rule as new
    //    releases with no numbers given)
    let old = db
        .aql_raw(
            "FOR d IN @@c SORT d.project, d.number, d._key RETURN d",
            json!({"@c": OLD_RELEASES}),
        )
        .await?;
    let mut next_patch: BTreeMap<String, u64> = BTreeMap::new();
    let mut moved = 0usize;
    for d in &old {
        let mut doc = d.clone();
        let o = doc.as_object_mut().expect("a document");
        o.remove("_id");
        o.remove("_rev");
        let project = o
            .get("project")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let patch = next_patch.entry(project).or_insert(FIRST_LABEL.2);
        if o.get("major").and_then(Value::as_u64).is_none() {
            o.insert("major".into(), json!(FIRST_LABEL.0));
            o.insert("minor".into(), json!(FIRST_LABEL.1));
            o.insert("patch".into(), json!(*patch));
            o.insert(
                "label".into(),
                json!(format!("{}.{}.{}", FIRST_LABEL.0, FIRST_LABEL.1, *patch)),
            );
        }
        *patch += 1;
        if o.get("name").is_some_and(Value::is_null) {
            o.remove("name");
        }
        rewrite_references(&mut doc);
        db.db_raw(
            Method::POST,
            "/_api/document/releases?overwriteMode=ignore",
            Some(&doc),
        )
        .await?;
        moved += 1;
    }

    // 2. every edge that touches an old release id; a project's `has_version` edge to a
    //    release becomes `has_release`. Edge keys are derived from the endpoints, so they
    //    are computed again.
    let collections = db.db_raw(Method::GET, "/_api/collection", None).await?;
    let edge_collections: Vec<String> = collections["result"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|c| c["type"] == 3 && c["isSystem"] != true)
                .filter_map(|c| c["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut edges = 0usize;
    for coll in &edge_collections {
        let rows = db
            .aql_raw(
                "FOR e IN @@c FILTER STARTS_WITH(e._from, @p) OR STARTS_WITH(e._to, @p) RETURN e",
                json!({"@c": coll, "p": OLD_PREFIX}),
            )
            .await?;
        for e in rows {
            let old_key = e["_key"].as_str().unwrap_or_default().to_string();
            let from = e["_from"].as_str().unwrap_or_default();
            let to = e["_to"].as_str().unwrap_or_default();
            let (from, to) = (
                new_ref(from).unwrap_or_else(|| from.to_string()),
                new_ref(to).unwrap_or_else(|| to.to_string()),
            );
            let target = if coll == "has_version" && from.starts_with("projects/") {
                "has_release"
            } else {
                coll.as_str()
            };
            let mut doc = e.clone();
            rewrite_references(&mut doc);
            let o = doc.as_object_mut().expect("a document");
            o.remove("_id");
            o.remove("_rev");
            if target == "has_release" {
                // `state` and `seq` describe node versions, not releases
                o.remove("state");
                o.remove("seq");
            }
            o.insert("_key".into(), json!(edge_key(target, &from, &to)));
            o.insert("_from".into(), json!(from));
            o.insert("_to".into(), json!(to));
            db.db_raw(
                Method::POST,
                &format!("/_api/document/{target}?overwriteMode=ignore"),
                Some(&doc),
            )
            .await?;
            db.aql_raw(
                "REMOVE @k IN @@c OPTIONS {ignoreErrors: true}",
                json!({"@c": coll, "k": old_key}),
            )
            .await?;
            edges += 1;
        }
    }

    // 3. references stored in fields
    let mut refs = 0usize;
    for coll in REFERENCING {
        if !collection_exists(db, coll).await? {
            continue;
        }
        for d in db
            .aql_raw("FOR d IN @@c RETURN d", json!({"@c": coll}))
            .await?
        {
            let mut doc = d.clone();
            if !rewrite_references(&mut doc) {
                continue;
            }
            let o = doc.as_object_mut().expect("a document");
            o.remove("_id");
            o.remove("_rev");
            db.aql_raw("REPLACE @doc IN @@c", json!({"@c": coll, "doc": doc}))
                .await?;
            refs += 1;
        }
    }

    // deployments show the label of the release they carry
    if collection_exists(db, "deployments").await? {
        db.aql_raw(
            "FOR d IN deployments LET r = DOCUMENT(d.release) FILTER r != null
               UPDATE d WITH {release_label: r.label} IN deployments",
            json!({}),
        )
        .await?;
    }

    // 4. the root hash of every migrated release, from its root versions
    for d in db
        .aql_raw(
            "FOR r IN releases FILTER r.root_hash == null RETURN r._id",
            json!({}),
        )
        .await?
    {
        let id = d.as_str().unwrap_or_default();
        let roots: Vec<(String, String)> = db
            .aql_raw(
                "FOR e IN contains FILTER e._from == @r LET v = DOCUMENT(e._to)
                   RETURN [v.node, v.tree_hash]",
                json!({"r": id}),
            )
            .await?
            .iter()
            .filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_str()?.to_string())))
            .collect();
        db.aql_raw(
            "UPDATE PARSE_IDENTIFIER(@r).key WITH {root_hash: @h} IN releases",
            json!({"r": id, "h": root_hash(&roots)}),
        )
        .await?;
    }

    // 5. the old collection goes
    db.db_raw(
        Method::DELETE,
        &format!("/_api/collection/{OLD_RELEASES}"),
        None,
    )
    .await?;
    Ok(Some(
        json!({"releases": moved, "edges": edges, "references": refs}),
    ))
}

/// Rows that deleted projects left in the collections all projects share (the queue, the
/// triggers, the notifications, the locks). Until D-115 deleting a project did not remove them,
/// so a project made later with the same id inherited the old one's work. Removes the rows
/// whose project no longer exists and returns how many went.
pub async fn remove_orphaned_project_rows(db: &Arango) -> Result<u64> {
    let mut removed = 0;
    for c in [
        crate::queue::WORK_ITEMS,
        crate::schedules::TRIGGERS,
        crate::governance::NOTIFICATIONS,
        crate::workflow::LOCKS,
    ] {
        let n = db
            .aql_raw(
                "LET known = (FOR p IN @@projects RETURN p._key)
                 LET gone = (FOR d IN @@c
                               FILTER IS_STRING(d.project) AND d.project != '' AND d.project NOT IN known
                               REMOVE d IN @@c RETURN 1)
                 RETURN LENGTH(gone)",
                json!({"@c": c, "@projects": crate::schema::PROJECTS}),
            )
            .await?;
        removed += n.first().and_then(Value::as_u64).unwrap_or(0);
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_and_field_names_are_rewritten() {
        let old_id = format!("{OLD_PREFIX}p.r1");
        let mut d = json!({
            "_key": "p.d1", "_from": old_id, "environment": "dev",
            FIELD_RENAMES[0].0: old_id, FIELD_RENAMES[1].0: "r1",
            "proposal": {"accepted_into": old_id, "list": [old_id, "code/p.x"]},
        });
        assert!(rewrite_references(&mut d));
        assert_eq!(d["release"], "releases/p.r1");
        assert_eq!(d["release_label"], "r1");
        assert_eq!(d["proposal"]["accepted_into"], "releases/p.r1");
        assert_eq!(d["proposal"]["list"], json!(["releases/p.r1", "code/p.x"]));
        assert!(d.get(FIELD_RENAMES[0].0).is_none());
        // system attributes are the caller's business
        assert_eq!(d["_from"], json!(old_id));
        // nothing to do the second time
        assert!(!rewrite_references(&mut d));
    }
}
