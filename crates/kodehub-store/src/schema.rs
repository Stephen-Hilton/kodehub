//! Schema bootstrap. `bootstrap_registry` creates the database, the global collections and
//! every project-scoped collection with its indexes and the one named graph (D-055);
//! `bootstrap` creates a project's starting data. All idempotent.

use kodehub_core::model::{DOCUMENT_COLLECTIONS, EDGE_COLLECTIONS};
use kodehub_core::ontology::Scope;
use reqwest::Method;
use serde_json::json;

use crate::{Arango, Result, StoreError};

pub use crate::arango::GRAPH_NAME;

/// Global (not project-scoped) collections: the project registry and server metadata.
pub const PROJECTS: &str = "projects";
pub const META: &str = "meta";

/// (collection, fields, unique, sparse). Every project collection also gets `[project]`.
const INDEXES: &[(&str, &[&str], bool, bool)] = &[
    ("has_version", &["_from", "seq"], false, false),
    (
        "has_version",
        &["project", "work_item", "state"],
        false,
        true,
    ),
    // display names are unique per language within a project, per collection (code and tests
    // share one namespace, checked on create — pilot simplification)
    (
        "code",
        &["project", "language", "display_name"],
        true,
        false,
    ),
    (
        "tests",
        &["project", "language", "display_name"],
        true,
        false,
    ),
    (
        "test_logs",
        &["project", "test_version", "closure_hash"],
        false,
        false,
    ),
    ("test_logs", &["project", "test", "ran_at"], false, false),
    (
        "builds",
        &["project", "closure_hash", "target", "platform"],
        true,
        false,
    ),
    (
        "requirement_versions",
        &["project", "requirement", "revision"],
        false,
        false,
    ),
    (
        "deployments",
        &["project", "environment", "state"],
        false,
        false,
    ),
    (
        "agent_chat_msgs",
        &["project", "chat", "created_at"],
        false,
        false,
    ),
    ("schedules", &["enabled", "next_due"], false, false),
    ("import_staging", &["project", "import"], false, false),
    ("moments", &["project", "at"], false, false),
];

async fn create_collection(db: &Arango, name: &str, edge: bool) -> Result<()> {
    let body = json!({"name": name, "type": if edge { 3 } else { 2 }});
    match db
        .db_raw(Method::POST, "/_api/collection", Some(&body))
        .await
    {
        Ok(_) | Err(StoreError::Arango { num: 1207, .. }) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Global (cross-project) document collections beyond the registry.
pub fn global_document_collections() -> Vec<&'static str> {
    let mut v = vec![
        PROJECTS,
        META,
        crate::settings::SETTINGS,
        crate::credentials::CREDENTIALS,
        crate::audit::AUDIT,
        crate::queue::WORK_ITEMS,
        crate::schedules::TRIGGERS,
        crate::metering::USAGE,
        crate::governance::NOTIFICATIONS,
        crate::oauth::CLIENTS,
        crate::oauth::CODES,
        // lease records of agents the CLI wraps (build spec H-8, H-10)
        crate::workflow::AGENT_SESSIONS,
        crate::workflow::LOCKS,
        // tasks in transit to Kodehub's own agents (build spec F-2)
        crate::agent_tasks::AGENT_TASKS,
        crate::ops::OPS_ACTIONS,
    ];
    v.extend(crate::identity::IDENTITY_DOCS);
    v
}

/// (collection, fields, unique, sparse) for global collections.
const GLOBAL_INDEXES: &[(&str, &[&str], bool, bool)] = &[
    ("settings", &["scope", "key"], true, false),
    ("audit_log", &["project", "at"], false, false),
    ("audit_log", &["actor", "at"], false, false),
    ("works_with", &["_from", "_to"], true, false),
    // a remote agent may act for several users and a user may have many agents (D-061)
    ("acts_for", &["_from", "_to"], true, false),
    ("tokens", &["user"], false, false),
    ("work_items", &["state", "priority"], false, false),
    ("work_items", &["project", "state"], false, false),
    ("schedule_triggers", &["state"], false, false),
    ("usage", &["project"], false, false),
    ("agent_sessions", &["project", "started_at"], false, false),
    ("locks", &["project", "lease_expires"], false, false),
    ("locks", &["holder"], false, false),
    ("work_items", &["owner"], false, true),
    ("agent_guard", &["agent", "kind", "minute"], false, false),
    ("rollbacks", &["project", "at"], false, false),
];

/// Create the database and the global collections (registry, identity, settings, audit).
pub async fn bootstrap_registry(db: &Arango) -> Result<()> {
    db.ensure_database().await?;
    for c in global_document_collections() {
        create_collection(db, c, false).await?;
    }
    for c in crate::identity::IDENTITY_EDGES {
        create_collection(db, c, true).await?;
    }
    create_collection(db, crate::credentials::SECURES, true).await?;
    // everything else the ontology names (hubs and their edges, the stored ontology itself)
    let o = kodehub_core::ontology::ontology();
    for t in o.nodes.iter().filter(|t| t.scope != Scope::Project) {
        create_collection(db, &t.collection, false).await?;
    }
    for e in o.edges.iter().filter(|e| e.scope == Scope::Global) {
        create_collection(db, &e.name, true).await?;
    }
    for (coll, fields, unique, sparse) in GLOBAL_INDEXES {
        let body =
            json!({"type": "persistent", "fields": fields, "unique": unique, "sparse": sparse});
        db.db_raw(
            Method::POST,
            &format!("/_api/index?collection={coll}"),
            Some(&body),
        )
        .await?;
    }
    // a database written before the releases rename is moved over first (D-076)
    if let Some(done) = crate::migrate::migrate_releases(db).await? {
        tracing::info!(%done, "migrated releases");
    }
    bootstrap_project_collections(db).await?;
    sync_ontology(db).await?;
    crate::hubs::bootstrap_hubs(db).await?;
    crate::templates::bootstrap_templates(db).await?;
    // what deleted projects left in the shared collections before D-115
    let orphans = crate::migrate::remove_orphaned_project_rows(db).await?;
    if orphans > 0 {
        tracing::info!(
            orphans,
            "removed rows of deleted projects from the shared collections"
        );
    }
    // documents and hub memberships earlier builds left out of line with the ontology: each
    // repair runs once per database (G1, G8)
    let repairs = crate::repair::run_once(db).await?;
    if !repairs.is_empty() {
        tracing::info!(repairs = %serde_json::Value::Object(repairs), "repaired the database");
    }
    Ok(())
}

/// A hash of everything the database takes from the ontology: the stored documents and the
/// collection schemas. While it is unchanged, `sync_ontology` has nothing to do.
fn ontology_hash() -> String {
    let o = kodehub_core::ontology::ontology();
    let mut h = blake3::Hasher::new();
    h.update(o.to_json().to_string().as_bytes());
    for t in &o.nodes {
        if let Some(s) = o.collection_schema(&t.collection) {
            h.update(s.to_string().as_bytes());
        }
    }
    for e in &o.edges {
        if let Some(s) = o.collection_schema(&e.name) {
            h.update(s.to_string().as_bytes());
        }
    }
    h.finalize().to_hex()[..32].to_string()
}

/// Make the database enforce and hold the ontology (N-1, N-2): every graph collection gets its
/// schema, the cluster-wide edges get their named graph, and the ontology itself is written to
/// `ontology_node_types` / `ontology_edge_types`. Idempotent, and a no-op when nothing changed.
pub async fn sync_ontology(db: &Arango) -> Result<()> {
    let o = kodehub_core::ontology::ontology();
    let hash = ontology_hash();
    let have = match db
        .db_raw(
            Method::GET,
            &format!("/_api/document/{META}/ontology"),
            None,
        )
        .await
    {
        Ok(v) => v["hash"].as_str().map(str::to_string),
        Err(StoreError::Arango { num: 1202, .. }) => None,
        Err(e) => return Err(e),
    };
    if have.as_deref() == Some(hash.as_str()) {
        return Ok(());
    }
    let names = o
        .nodes
        .iter()
        .map(|t| t.collection.as_str())
        .chain(o.edges.iter().map(|e| e.name.as_str()));
    for name in names {
        let schema = o.collection_schema(name).unwrap_or(serde_json::Value::Null);
        db.db_raw(
            Method::PUT,
            &format!("/_api/collection/{name}/properties"),
            Some(&json!({"schema": schema})),
        )
        .await?;
    }
    let defs: Vec<_> = o
        .edge_definitions(Scope::Global)
        .into_iter()
        .map(|(e, from, to)| json!({"collection": e, "from": from, "to": to}))
        .collect();
    ensure_graph(db, kodehub_core::ontology::GLOBAL_GRAPH, &defs).await?;
    for (coll, docs) in [
        (
            kodehub_core::ontology::NODE_TYPES_COLLECTION,
            o.node_type_documents(),
        ),
        (
            kodehub_core::ontology::EDGE_TYPES_COLLECTION,
            o.edge_type_documents(),
        ),
    ] {
        let keys: Vec<&str> = docs.iter().filter_map(|d| d["_key"].as_str()).collect();
        db.aql_raw(
            "FOR d IN @@c FILTER d._key NOT IN @keys REMOVE d IN @@c",
            json!({"@c": coll, "keys": keys}),
        )
        .await?;
        db.db_raw(
            Method::POST,
            &format!("/_api/document/{coll}?overwriteMode=replace"),
            Some(&serde_json::Value::Array(docs)),
        )
        .await?;
    }
    db.db_raw(
        Method::POST,
        &format!("/_api/document/{META}?overwriteMode=replace"),
        Some(&json!({"_key": "ontology", "hash": hash})),
    )
    .await?;
    Ok(())
}

/// Create a named graph, or bring an existing one's edge definitions up to date.
async fn ensure_graph(db: &Arango, name: &str, defs: &[serde_json::Value]) -> Result<()> {
    match db
        .db_raw(
            Method::POST,
            "/_api/gharial",
            Some(&json!({"name": name, "edgeDefinitions": defs})),
        )
        .await
    {
        Ok(_) => {}
        // the graph exists: add edge definitions introduced since it was created
        Err(StoreError::Arango { num: 1925, .. }) => {
            let g = db
                .db_raw(Method::GET, &format!("/_api/gharial/{name}"), None)
                .await?;
            let have = g["graph"]["edgeDefinitions"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let sorted = |v: &serde_json::Value| -> Vec<String> {
                let mut s: Vec<String> = v
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                s.sort();
                s
            };
            for d in defs {
                match have.iter().find(|h| h["collection"] == d["collection"]) {
                    None => {
                        db.db_raw(Method::POST, &format!("/_api/gharial/{name}/edge"), Some(d))
                            .await?;
                    }
                    // … and replace those whose endpoints changed
                    Some(h)
                        if sorted(&h["from"]) != sorted(&d["from"])
                            || sorted(&h["to"]) != sorted(&d["to"]) =>
                    {
                        db.db_raw(
                            Method::PUT,
                            &format!(
                                "/_api/gharial/{name}/edge/{}",
                                d["collection"].as_str().unwrap_or_default()
                            ),
                            Some(d),
                        )
                        .await?;
                    }
                    Some(_) => {}
                }
            }
        }
        Err(e) => return Err(e),
    }
    Ok(())
}

/// Create every project-scoped collection, its indexes and the named graph (once per
/// database; idempotent).
pub async fn bootstrap_project_collections(db: &Arango) -> Result<()> {
    for c in DOCUMENT_COLLECTIONS {
        create_collection(db, c, false).await?;
    }
    for c in EDGE_COLLECTIONS {
        create_collection(db, c, true).await?;
    }
    for c in DOCUMENT_COLLECTIONS.iter().chain(EDGE_COLLECTIONS) {
        let body =
            json!({"type": "persistent", "fields": ["project"], "unique": false, "sparse": false});
        db.db_raw(
            Method::POST,
            &format!("/_api/index?collection={c}"),
            Some(&body),
        )
        .await?;
    }
    // one release has one build per platform (H-28): the index that made closure + target
    // unique without the platform goes
    let old_builds_index = json!(["project", "closure_hash", "target"]);
    let existing = db
        .db_raw(Method::GET, "/_api/index?collection=builds", None)
        .await?;
    for i in existing["indexes"].as_array().into_iter().flatten() {
        if i["fields"] == old_builds_index {
            if let Some(id) = i["id"].as_str() {
                db.db_raw(Method::DELETE, &format!("/_api/index/{id}"), None)
                    .await?;
            }
        }
    }
    for (coll, fields, unique, sparse) in INDEXES {
        let body =
            json!({"type": "persistent", "fields": fields, "unique": unique, "sparse": sparse});
        db.db_raw(
            Method::POST,
            &format!("/_api/index?collection={coll}"),
            Some(&body),
        )
        .await?;
    }
    // the ontology's exact edge definitions: the database refuses an edge between the wrong
    // kinds of node (D-055)
    let defs: Vec<_> = kodehub_core::model::edge_definitions()
        .into_iter()
        .map(|(e, from, to)| json!({"collection": e, "from": from, "to": to}))
        .collect();
    ensure_graph(db, GRAPH_NAME, &defs).await
}

/// Remove every document of a project from the project-scoped collections.
pub async fn drop_project_data(db: &Arango, project: &str) -> Result<()> {
    for c in EDGE_COLLECTIONS.iter().chain(DOCUMENT_COLLECTIONS) {
        db.aql_raw(
            "FOR d IN @@c FILTER d.project == @p REMOVE d IN @@c",
            json!({"@c": c, "p": project}),
        )
        .await?;
    }
    Ok(())
}
