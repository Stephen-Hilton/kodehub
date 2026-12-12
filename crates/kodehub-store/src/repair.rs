//! One-time repairs of a database earlier builds wrote (build spec N-2, N-3, N-8).
//!
//! The ontology refuses a new document that carries a null, an undescribed property or no
//! creation stamp, but the collection schemas run at level `moderate` (D-085), so documents
//! written before the ontology existed stayed as they were. The repairs here bring those
//! documents into line, once per database: each is recorded in `meta/repairs` when it has run
//! and is never run again, so start-up does not scan the collections every time.

use kodehub_core::model::now_iso;
use kodehub_core::ontology::ontology;
use reqwest::Method;
use serde_json::{json, Map, Value};

use crate::arango::Arango;
use crate::schema::META;
use crate::{Result, StoreError};

const MARKER: &str = "repairs";

/// Property names earlier builds stored, and what they are called now.
const RENAMES: &[(&str, &str)] = &[
    (concat!("project", "_version"), "release"),
    (concat!("project", "_version_name"), "release_label"),
    ("current_version", "default_release"),
];

async fn done(db: &Arango) -> Result<Map<String, Value>> {
    match db
        .db_raw(
            Method::GET,
            &format!("/_api/document/{META}/{MARKER}"),
            None,
        )
        .await
    {
        Ok(v) => Ok(v["done"].as_object().cloned().unwrap_or_default()),
        Err(StoreError::Arango { num: 1202, .. }) => Ok(Map::new()),
        Err(e) => Err(e),
    }
}

async fn mark(db: &Arango, name: &str, summary: Value) -> Result<()> {
    let mut d = done(db).await?;
    d.insert(
        name.to_string(),
        json!({"at": now_iso(), "summary": summary}),
    );
    db.db_raw(
        Method::POST,
        &format!("/_api/document/{META}?overwriteMode=replace"),
        Some(&json!({"_key": MARKER, "done": d})),
    )
    .await
    .map(|_| ())
}

/// Run every repair this database has not had yet. Returns what each one did (empty when
/// there was nothing left to run).
pub async fn run_once(db: &Arango) -> Result<Map<String, Value>> {
    let have = done(db).await?;
    let mut ran = Map::new();
    if have.is_empty() {
        // a database with no project yet was never written by an earlier build
        let projects = db
            .aql_raw("RETURN LENGTH(@@p)", json!({"@p": crate::schema::PROJECTS}))
            .await?;
        if projects.first().and_then(Value::as_u64) == Some(0) {
            for name in ["hub_membership", "ontology_documents"] {
                mark(db, name, json!("new database: nothing to repair")).await?;
            }
            return Ok(ran);
        }
    }
    if !have.contains_key("hub_membership") {
        let gone = crate::hubs::repair_membership(db).await?;
        let s = json!({"dangling_edges_removed": gone});
        mark(db, "hub_membership", s.clone()).await?;
        ran.insert("hub_membership".into(), s);
    }
    if !have.contains_key("ontology_documents") {
        let s = repair_documents(db).await?;
        mark(db, "ontology_documents", s.clone()).await?;
        ran.insert("ontology_documents".into(), s);
    }
    Ok(ran)
}

/// What only the operation that creates a node can fill in, done here for old documents.
fn fill_computed(coll: &str, doc: &mut Map<String, Value>) {
    if coll == crate::queue::WORK_ITEMS
        && doc
            .get("title")
            .and_then(Value::as_str)
            .is_none_or(|t| t.trim().is_empty())
    {
        let kind = match doc.get("kind").and_then(Value::as_str) {
            Some(k) if !k.is_empty() => k,
            _ => doc
                .get("agent_type")
                .and_then(Value::as_str)
                .unwrap_or("work"),
        };
        let title = match doc.get("target").and_then(Value::as_str) {
            Some(t) => format!("{kind} {t}"),
            None => kind.to_string(),
        };
        doc.insert("title".into(), json!(title));
    }
}

/// Bring every stored document of every validated collection into line with the ontology
/// (see `Ontology::repair_document`). Nodes first, so an edge without a creation time can take
/// the one of the node it points at. Returns, per collection, how many documents were
/// repaired and how many could not be (those are left untouched and listed by key, up to 20).
pub async fn repair_documents(db: &Arango) -> Result<Value> {
    let o = ontology();
    let now = now_iso();
    let mut colls: Vec<(String, bool)> = o
        .nodes
        .iter()
        .filter(|t| !t.shared_collection)
        .map(|t| (t.collection.clone(), false))
        .collect();
    colls.extend(o.edges.iter().map(|e| (e.name.clone(), true)));
    let mut summary = Map::new();
    for (coll, edge) in colls {
        let Some((known, needed)) = o.stored_names(&coll) else {
            continue;
        };
        let (mut repaired, mut failed) = (0u64, Vec::<String>::new());
        let mut skip: Vec<String> = Vec::new();
        loop {
            let rows = match db
                .aql_raw(
                    "FOR d IN @@c
                       FILTER d._key NOT IN @skip
                       LET attrs = ATTRIBUTES(d, true)
                       FILTER LENGTH(attrs[* FILTER d[CURRENT] == null OR CURRENT NOT IN @known]) > 0
                           OR LENGTH(@needed[* FILTER !HAS(d, CURRENT)]) > 0
                       LIMIT 1000
                       RETURN {d, at: @edge ? DOCUMENT(d._to).created_at : null}",
                    json!({"@c": coll, "known": known, "needed": needed, "edge": edge,
                           "skip": skip}),
                )
                .await
            {
                Ok(r) => r,
                // a collection this database never had
                Err(StoreError::Arango { num: 1203, .. }) => break,
                Err(e) => return Err(e),
            };
            if rows.is_empty() {
                break;
            }
            let mut fixed = Vec::new();
            for row in rows {
                let Some(mut doc) = row["d"].as_object().cloned() else {
                    continue;
                };
                let key = doc
                    .get("_key")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                doc.remove("_id");
                doc.remove("_rev");
                // nulls go first, so a null title is seen as a missing one
                doc.retain(|_, v| !v.is_null());
                fill_computed(&coll, &mut doc);
                let at = row["at"].as_str().unwrap_or(&now);
                match o.repair_document(&coll, &mut doc, RENAMES, at) {
                    Ok(_) => fixed.push(Value::Object(doc)),
                    Err(_) => failed.push(key.clone()),
                }
                // looked at once: a document that is still out of line is not read again
                skip.push(key);
            }
            if !fixed.is_empty() {
                repaired += fixed.len() as u64;
                db.aql_raw(
                    "FOR x IN @docs REPLACE x._key WITH x IN @@c",
                    json!({"docs": fixed, "@c": coll}),
                )
                .await?;
            }
            // repaired documents no longer match the filter; only failures need skipping
            skip.retain(|k| failed.contains(k));
        }
        if repaired > 0 || !failed.is_empty() {
            tracing::info!(collection = %coll, repaired, unrepairable = failed.len(),
                "brought stored documents into line with the ontology");
            failed.truncate(20);
            summary.insert(coll, json!({"repaired": repaired, "unrepairable": failed}));
        }
    }
    Ok(Value::Object(summary))
}
