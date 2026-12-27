//! Generic graph access, code symbols, map, timeline and traceability queries.

use kodehub_store::moments;
use std::collections::{BTreeMap, BTreeSet};

use axum::extract::{Path, Query, State};
use axum::Extension;
use axum::Json;
use kodehub_core::sig::parse_signature;
use kodehub_store::identity::Principal;
use kodehub_store::key_of;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::error::{ApiError, ApiResult};
use crate::AppState;

pub async fn health(State(s): State<AppState>) -> Json<Value> {
    let mut v = s.store.health().await;
    v["service"] = json!("kodehub-server");
    v["version"] = json!(env!("CARGO_PKG_VERSION"));
    Json(v)
}

#[derive(Deserialize)]
pub struct IdQuery {
    pub id: String,
}

/// What the generic graph API may read: the node and edge types of the request's project, the
/// project node itself and the project's own work items. Anything the ontology does not
/// describe is refused as unknown (N-2); cluster-wide and system collections (users, secrets,
/// tokens, sessions, …) are never read through here.
fn readable(collection: &str) -> Result<(), ApiError> {
    use kodehub_core::ontology::{ontology, Scope};
    let o = ontology();
    let scope = o
        .node(collection)
        .map(|t| t.scope)
        .or_else(|| o.edge(collection).map(|e| e.scope));
    match scope {
        None => Err(ApiError::bad_request(format!(
            "ontology: `{collection}` is not a node or edge type"
        ))),
        Some(Scope::Project) => Ok(()),
        Some(_) if kodehub_store::arango::is_project_collection(collection) => Ok(()),
        Some(_) if matches!(collection, "projects" | "work_items") => Ok(()),
        Some(_) => Err(ApiError::forbidden(format!(
            "`{collection}` is not read through the generic graph API"
        ))),
    }
}

/// A node read through the generic API, checked against the request's project and labelled
/// with its singular type (N-22).
async fn read_node(s: &AppState, id: &str) -> ApiResult<Value> {
    let coll = key_of_coll(id);
    if coll.is_empty() {
        return Err(ApiError::bad_request(format!(
            "node id must be collection/key: {id}"
        )));
    }
    readable(coll)?;
    let project = kodehub_store::request_project().unwrap_or_default();
    let mut v = s.store.get_node(id).await?;
    let own = match coll {
        "projects" => v["_key"] == project.as_str(),
        "work_items" => v["project"] == project.as_str(),
        _ => true,
    };
    if !own {
        return Err(ApiError::not_found(id.to_string()));
    }
    let o = kodehub_core::ontology::ontology();
    if let Some(l) = o.label_of(coll) {
        v["type"] = json!(l);
    }
    // inherited properties as they resolve for this node, each with where the value comes
    // from (N-5, N-11): a reader does not have to walk up itself
    if kodehub_store::arango::is_project_collection(coll) && !o.inherited_props(coll).is_empty() {
        if let Ok(inh) = s.store.inherited(id).await {
            let set: Map<String, Value> = inh["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, r)| !r["value"].is_null())
                .map(|(k, r)| (k.clone(), r.clone()))
                .collect();
            if !set.is_empty() {
                v["inherited"] = Value::Object(set);
            }
        }
    }
    Ok(Json(v))
}

pub async fn get_node(State(s): State<AppState>, Query(q): Query<IdQuery>) -> ApiResult<Value> {
    read_node(&s, &q.id).await
}

pub async fn get_node_path(
    State(s): State<AppState>,
    Path((c, k)): Path<(String, String)>,
) -> ApiResult<Value> {
    read_node(&s, &format!("{c}/{k}")).await
}

/// The filter a generic listing of a cluster-wide collection is held to: its own project.
fn scoped_filter(collection: &str, mut filter: Map<String, Value>) -> Map<String, Value> {
    let project = kodehub_store::request_project().unwrap_or_default();
    match collection {
        "projects" => {
            filter.insert("_key".into(), json!(project));
        }
        "work_items" => {
            filter.insert("project".into(), json!(project));
        }
        _ => {}
    }
    filter
}

pub async fn list_nodes(
    State(s): State<AppState>,
    Path(c): Path<String>,
    Query(q): Query<BTreeMap<String, String>>,
) -> ApiResult<Vec<Value>> {
    let limit = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(500);
    let filter: Map<String, Value> = q
        .into_iter()
        .filter(|(k, _)| !matches!(k.as_str(), "limit" | "project" | "token"))
        .map(|(k, v)| (k, json!(v)))
        .collect();
    readable(&c)?;
    let filter = scoped_filter(&c, filter);
    Ok(Json(s.store.query_nodes(&c, &filter, limit).await?))
}

#[derive(Deserialize)]
pub struct QueryBody {
    pub collection: String,
    #[serde(default)]
    pub filter: Map<String, Value>,
    #[serde(default)]
    pub limit: Option<usize>,
}

pub async fn query_nodes(
    State(s): State<AppState>,
    Json(b): Json<QueryBody>,
) -> ApiResult<Vec<Value>> {
    readable(&b.collection)?;
    let filter = scoped_filter(&b.collection, b.filter);
    Ok(Json(
        s.store
            .query_nodes(&b.collection, &filter, b.limit.unwrap_or(500))
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct TraverseBody {
    pub start: String,
    #[serde(default = "default_dir")]
    pub direction: String,
    #[serde(default)]
    pub edges: Vec<String>,
    #[serde(default)]
    pub depth: Option<u32>,
}
fn default_dir() -> String {
    "outbound".into()
}

pub async fn traverse(State(s): State<AppState>, Json(b): Json<TraverseBody>) -> ApiResult<Value> {
    // a walk starts inside the project and follows project edges only: it can never reach a
    // hub and expand its members (N-19)
    let start = key_of_coll(&b.start);
    readable(start)?;
    if !kodehub_store::arango::is_project_collection(start) {
        let project = kodehub_store::request_project().unwrap_or_default();
        if b.start != format!("projects/{project}") {
            return Err(ApiError::forbidden(format!(
                "a traversal starts at a node of the project, not at `{}`",
                b.start
            )));
        }
    }
    for e in &b.edges {
        readable(e)?;
        if !kodehub_store::arango::is_project_collection(e) {
            return Err(ApiError::forbidden(format!(
                "`{e}` is not walked through the graph API"
            )));
        }
    }
    Ok(Json(
        s.store
            .traverse(&b.start, &b.direction, &b.edges, b.depth.unwrap_or(3))
            .await?,
    ))
}

pub async fn create_node(
    State(s): State<AppState>,
    Path(c): Path<String>,
    Json(doc): Json<Value>,
) -> ApiResult<Value> {
    client_write(&c, &doc)?;
    let v = s.store.insert_node(&c, doc).await?;
    // a context hangs from the project node (N-20): it is placed as it is made, so it has a
    // version and is in the open release like one added on the Design graph. A container or
    // a component is placed by the `contains` edge from its parent, which the caller adds;
    // until then the invariant check reports it.
    if c == "contexts" {
        if let Some(id) = v["_id"].as_str() {
            let project = s.store.project_node()?;
            s.store
                .insert_edge("contains", &project, id, json!({}))
                .await?;
        }
    }
    s.events
        .emit("node.changed", json!({"id": v["_id"], "change": "created"}));
    Ok(Json(v))
}

pub async fn patch_node(
    State(s): State<AppState>,
    Path((c, k)): Path<(String, String)>,
    Json(p): Json<Value>,
) -> ApiResult<Value> {
    client_write(&c, &p)?;
    let v = s.store.update_node(&c, &k, &p).await?;
    s.events.emit(
        "node.changed",
        json!({"id": format!("{c}/{k}"), "change": "updated"}),
    );
    Ok(Json(v))
}

/// The ontology's check of what a client sent for a node or edge (N-2, N-3): an unknown type,
/// an unknown property, a value of the wrong type and a `sys` property are refused here, with
/// a message that names the property.
fn client_write(collection: &str, body: &Value) -> Result<(), ApiError> {
    let o = kodehub_core::ontology::ontology();
    if !o.knows(collection) {
        return Err(ApiError::bad_request(format!(
            "ontology: `{collection}` is not a node or edge type"
        )));
    }
    let Some(obj) = body.as_object() else {
        return Err(ApiError::bad_request("the body must be a JSON object"));
    };
    o.check_client(collection, obj)
        .map_err(ApiError::bad_request)
}

#[derive(Deserialize)]
pub struct DesignNode {
    /// context, container or component
    pub level: String,
    pub name: String,
    /// The parent node id; a context's parent is the project.
    pub parent: Option<String>,
    #[serde(default)]
    pub description: String,
}

/// A person adds a node to the Design graph (UI review 3.1): planned, placed at once (a human
/// defined it, so no approval). Code is never created here; agents write it.
pub async fn create_design_node(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Json(b): Json<DesignNode>,
) -> ApiResult<Value> {
    if !who.is_human() {
        return Err(ApiError::bad_request(
            "only a person adds Design graph nodes",
        ));
    }
    let expected_parent = match b.level.as_str() {
        "context" => None,
        "container" => Some("contexts/"),
        "component" => Some("containers/"),
        other => {
            return Err(ApiError::bad_request(format!(
                "cannot add a `{other}` node here (code is written by agents)"
            )))
        }
    };
    let parent = b.parent.as_deref().filter(|p| !p.starts_with("projects/"));
    if let Some(prefix) = expected_parent {
        let ok = parent
            .map(|p| key_of_coll(p) == prefix.trim_end_matches('/'))
            .unwrap_or(false);
        if !ok {
            return Err(ApiError::bad_request(format!(
                "a {} goes inside a {}",
                b.level,
                prefix.trim_end_matches("s/")
            )));
        }
    }
    let id = s
        .store
        .create_planned_node(&json!({
            "level": b.level, "name": b.name.trim(), "parent": parent,
            "description": b.description, "planned_by": who.id(),
        }))
        .await?;
    s.events
        .emit("node.changed", json!({"id": id, "change": "created"}));
    Ok(Json(json!({"id": id})))
}

fn key_of_coll(id: &str) -> &str {
    id.split_once('/').map(|x| x.0).unwrap_or("")
}

#[derive(Deserialize)]
pub struct EdgeBody {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub data: Value,
}

pub async fn create_edge(
    State(s): State<AppState>,
    Path(c): Path<String>,
    Json(b): Json<EdgeBody>,
) -> ApiResult<Value> {
    if b.data.is_object() {
        client_write(&c, &b.data)?;
    } else {
        client_write(&c, &json!({}))?;
    }
    guard_api_edge(&c)?;
    let v = s.store.insert_edge(&c, &b.from, &b.to, b.data).await?;
    s.events.emit(
        "node.changed",
        json!({"id": b.from, "change": "edge", "edge": c}),
    );
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct EdgeQuery {
    pub from: String,
    pub to: String,
}

pub async fn delete_edge(
    State(s): State<AppState>,
    Path(c): Path<String>,
    Query(q): Query<EdgeQuery>,
) -> ApiResult<Value> {
    guard_api_edge(&c)?;
    s.store.remove_edge(&c, &q.from, &q.to).await?;
    s.events.emit(
        "node.changed",
        json!({"id": q.from, "change": "edge_removed", "edge": c}),
    );
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct SeedBody {
    pub path: String,
}

/// Where a seed directory is. A relative path (the web application asks for
/// `examples/auth-poc`) is looked for under the working directory, then under the
/// installation's own directory: `KODEHUB_APP_DIR`, the folders above the program, and `/app`
/// (where the cluster image keeps the examples).
pub fn seed_dir(path: &str) -> std::path::PathBuf {
    let given = std::path::PathBuf::from(path);
    if given.is_absolute() || given.is_dir() {
        return given;
    }
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("KODEHUB_APP_DIR") {
        roots.push(d.into());
    }
    if let Ok(exe) = std::env::current_exe() {
        roots.extend(exe.ancestors().skip(1).take(4).map(|a| a.to_path_buf()));
    }
    roots.push("/app".into());
    roots
        .into_iter()
        .map(|r| r.join(&given))
        .find(|c| c.is_dir())
        .unwrap_or(given)
}

pub async fn seed(State(s): State<AppState>, Json(b): Json<SeedBody>) -> ApiResult<Value> {
    let r = kodehub_store::seed::import_dir(&s.store, &seed_dir(&b.path)).await?;
    s.events.emit("node.changed", json!({"change": "seeded"}));
    Ok(Json(serde_json::to_value(r).unwrap()))
}

pub async fn invariants(State(s): State<AppState>) -> ApiResult<Value> {
    let p = s.store.check_invariants().await?;
    Ok(Json(json!({"ok": p.is_empty(), "problems": p})))
}

/// Code and test nodes of the current release, with their version there.
pub async fn list_symbols(State(s): State<AppState>) -> ApiResult<Vec<Value>> {
    let tree = s.store.tree(None).await?;
    let mut pairs = Vec::new();
    for coll in ["code", "tests"] {
        for n in tree.nodes_in(coll) {
            pairs.push(json!({"n": n, "v": tree.version(n)}));
        }
    }
    Ok(Json(
        s.store
            .aql(
                "FOR p IN @pairs LET s = DOCUMENT(p.n) LET v = DOCUMENT(p.v)
                 SORT s.language, s.display_name
                 RETURN MERGE(s, {version: v._key, signature: v.signature,
                                  lifecycle: s.lifecycle || 'live'})",
                json!({"pairs": pairs}),
            )
            .await?,
    ))
}

/// A code or test version by key.
pub async fn get_version(State(s): State<AppState>, Path(h): Path<String>) -> ApiResult<Value> {
    let k = s.store.db.pkey(key_of(&h))?;
    for c in ["code_versions", "test_versions"] {
        match s.store.get_node(&format!("{c}/{k}")).await {
            Ok(v) => return Ok(Json(v)),
            Err(e) if e.is_not_found() => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(ApiError::not_found(format!("version {h}")))
}

/// Everything the node panel needs for one code or test node.
pub async fn symbol_detail(State(s): State<AppState>, Path(key): Path<String>) -> ApiResult<Value> {
    let id = s.store.symbol_id(&key).await?;
    let key = key_of(&id).to_string();
    let (coll, _) = id.split_once('/').unwrap_or_default();
    let sym = s.store.db.get(coll, &key, None).await?;
    let g = s.store.load_code_graph().await?;
    let cs = g.symbol(&key)?.clone();
    let vcoll = if coll == "tests" {
        "test_versions"
    } else {
        "code_versions"
    };
    let version = s.store.get_node(&format!("{vcoll}/{}", cs.version)).await?;
    let history = s.store.version_history(&key).await?;
    let parsed = parse_signature(cs.language, version["signature"].as_str().unwrap_or(""));
    let (runnable, reason) = match kodehub_render::runnable(&g, &key) {
        Ok(_) => (true, None),
        Err(e) => (false, Some(e.to_string())),
    };
    let params: Vec<Value> = parsed
        .params
        .iter()
        .map(|p| {
            json!({"name": p.name, "raw": p.raw, "default": p.default,
                        "spec": kodehub_render::form_spec(&g, cs.language, &p.ty, 0)})
        })
        .collect();
    let impact = s.store.impact(&key).await?;
    let node_ref = |k: &str| kodehub_store::queries::node_id(&g, k);
    let deps: Vec<Value> = g
        .out_edges(&key)
        .filter(|e| e.kind != kodehub_core::model::CodeEdgeKind::TestedWith)
        .filter_map(|e| g.symbols.get(&e.to).map(|t| json!({"id": node_ref(&t.id), "key": t.id, "display_name": t.display_name, "kind": t.kind, "edge": e.kind.collection()})))
        .collect();
    let dependents: Vec<Value> = g
        .in_edges(&key)
        .filter(|e| e.kind != kodehub_core::model::CodeEdgeKind::TestedWith)
        .filter_map(|e| g.symbols.get(&e.from).map(|t| json!({"id": node_ref(&t.id), "key": t.id, "display_name": t.display_name, "kind": t.kind, "edge": e.kind.collection()})))
        .collect();
    let tests: std::collections::BTreeSet<String> = g.tests_reaching(&key).into_iter().collect();
    let states = s.store.test_states(&g).await?;
    let mut test_rows: Vec<Value> = tests
        .iter()
        .filter_map(|t| {
            let ts = g.symbols.get(t)?;
            let st = states.get(t);
            Some(
                json!({"id": t, "node": format!("tests/{t}"), "name": ts.display_name,
                        "language": ts.language,
                        "status": st.map(|x| x.status.clone()).unwrap_or_else(|| "not_run".into()),
                        "ran_at": st.and_then(|x| x.ran_at.clone())}),
            )
        })
        .collect();
    test_rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    // decisions: requirements of kind decision applying to this node or what contains it
    let tree = s.store.tree(None).await?;
    let anc = tree.ancestors(&id);
    let decisions = s
        .store
        .aql(
            "FOR e IN @@applies_to FILTER e._to IN @anc LET d = DOCUMENT(e._from)
               FILTER d.kind == 'decision' RETURN DISTINCT d",
            json!({"anc": anc}),
        )
        .await?;
    let runs = s
        .store
        .aql(
            "FOR r IN @@test_logs FILTER r.kind == 'run' AND (r.symbol == @k OR r.node == @id)
               SORT r.ran_at DESC LIMIT 8 RETURN r",
            json!({"k": key, "id": id}),
        )
        .await?;
    let component = match tree.parent.get(&id) {
        Some(p) => Some(s.store.get_node(p).await?),
        None => None,
    };
    let health = s.store.node_health().await?;
    Ok(Json(json!({
        "symbol": sym,
        "node": id,
        "version": version,
        "closure_hash": g.closure_hash(&key)?,
        "history": history,
        "signature": parsed,
        "form": {"runnable": runnable, "reason": reason, "params": params, "returns": parsed.returns},
        "requirements": impact["requirements"],
        "tags": impact["tags"],
        "dependencies": deps,
        "dependents": dependents,
        "tests": test_rows,
        "decisions": decisions,
        "runs": runs,
        "component": component,
        "health": health.get(&id).map(|h| h["health"].clone()).unwrap_or(json!("uncovered")),
    })))
}

#[derive(Deserialize)]
pub struct MapQuery {
    /// A release (key or id), or a point in time (RFC 3339, D-186): show the system as it is
    /// there, or was then. Default: the current release, now.
    pub at: Option<String>,
}

/// Map level of a node collection (code and tests draw as `symbol`).
fn map_level(coll: &str) -> &'static str {
    match coll {
        "contexts" => "context",
        "containers" => "container",
        "components" => "component",
        _ => "symbol",
    }
}

/// The system map of a release: C4 nodes + code and tests with health, structural and
/// code edges, and (live view) ghost nodes from open proposals and C4 nodes awaiting placement.
pub async fn map(State(s): State<AppState>, Query(q): Query<MapQuery>) -> ApiResult<Value> {
    let store = &s.store;
    // expiries set for a time now past take effect before anything is shown (D-182)
    if q.at.is_none() {
        if let Err(e) = store.apply_due_expiries().await {
            tracing::warn!("due expiries: {e}");
        }
    }
    let current = store.current_release().await?;
    let past = match q.at.as_deref().filter(|a| moments::as_time(a).is_some()) {
        Some(t) => Some(store.tree_at(t).await?),
        None => None,
    };
    let pv = match (&past, &q.at) {
        (Some(p), _) => p
            .moment
            .as_ref()
            .and_then(|m| m["release"].as_str())
            .unwrap_or(&current)
            .to_string(),
        (None, Some(a)) => store.release_id(a)?,
        (None, None) => current.clone(),
    };
    let live = past.is_none() && pv == current;
    let tree = match &past {
        Some(p) => p.tree.clone(),
        None => store.tree(Some(&pv)).await?,
    };
    let planned_then = match &past {
        Some(p) => store.planned_at(p).await?,
        None => Default::default(),
    };
    // what each design node was called then: its version's definition, not today's
    let then: BTreeMap<String, Value> = if live {
        Default::default()
    } else {
        let ids: Vec<&String> = tree
            .version_of
            .iter()
            .filter(|(n, _)| {
                map_level(n.split_once('/').map(|x| x.0).unwrap_or_default()) != "symbol"
            })
            .map(|(_, v)| v)
            .collect();
        store
            .aql(
                "FOR id IN @ids LET d = DOCUMENT(id) FILTER d != null
                   RETURN {node: d.node, def: d.definition}",
                json!({ "ids": ids }),
            )
            .await?
            .into_iter()
            .filter_map(|d| Some((d["node"].as_str()?.to_string(), d["def"].clone())))
            .collect()
    };
    let cur_tree = if live {
        tree.clone()
    } else {
        store.tree(None).await?
    };
    // the current release, loaded once for health, lifecycle and test counts
    let view = store.view(None).await?;
    let now_health = kodehub_store::queries::health_of(&view);
    let no_health = Default::default();
    let health = if live { &now_health } else { &no_health };
    let project_node = store.project_node()?;
    // outside their C4 parent (D-183): orange, status "misplaced"
    let stray: BTreeSet<String> = kodehub_store::lifecycle::misplaced(&tree, &project_node)
        .into_iter()
        .collect();
    let docs = store
        .aql(
            "FOR n IN UNION(
                (FOR x IN @@contexts RETURN x), (FOR x IN @@containers RETURN x),
                (FOR x IN @@components RETURN x), (FOR x IN @@code RETURN x),
                (FOR x IN @@tests RETURN x))
               LET cand = LENGTH(FOR e IN @@has_version FILTER e._from == n._id AND e.state == 'candidate' RETURN 1)
               RETURN MERGE(n, {candidates: cand})",
            json!({}),
        )
        .await?;
    // colours (N-5, N-11): what each node says itself, and what the project resolves to
    // (its hub chain, its owner, the cluster) for a node with no colour on its way up
    let own_color: BTreeMap<String, String> = docs
        .iter()
        .filter_map(|n| {
            Some((
                n["_id"].as_str()?.to_string(),
                n["color"].as_str()?.to_string(),
            ))
        })
        .collect();
    let project_color = store
        .resolve_inherited(&project_node, "color")
        .await
        .unwrap_or(Value::Null);
    // what is linked from templates, and at which version (D-185)
    let links: BTreeMap<String, Value> = match store.project_id() {
        Some(p) => store
            .project_links(&p)
            .await?
            .into_iter()
            .filter_map(|l| Some((l["_key"].as_str()?.to_string(), l)))
            .collect(),
        None => Default::default(),
    };
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut nodes: Vec<Value> = Vec::new();
    for n in docs {
        let id = n["_id"].as_str().unwrap_or_default().to_string();
        let coll = id.split_once('/').map(|x| x.0).unwrap_or_default();
        let level = map_level(coll);
        let in_tree = tree.version(&id).is_some();
        // C4 nodes awaiting a human (planned, unplaced) show in the live view only
        let planned = !in_tree
            && ((level != "symbol"
                && live
                && n["expired_at"].is_null()
                // what was inside an expired box went with it
                && n["expired_with"].is_null())
                || planned_then.contains(&id));
        if !in_tree && !planned {
            continue;
        }
        let parent = tree
            .parent
            .get(&id)
            .filter(|p| **p != project_node)
            .cloned()
            .or_else(|| {
                n["planned_parent"]
                    .as_str()
                    .filter(|p| !p.starts_with("projects/"))
                    .map(str::to_string)
            });
        let version = (level == "symbol")
            .then(|| tree.version(&id).map(|v| key_of(v).to_string()))
            .flatten();
        let mut r = json!({
            "id": id, "key": n["_key"], "level": level,
            "label": n["display_name"].as_str().or(n["title"].as_str()).or(n["name"].as_str()).unwrap_or(key_of(&id)),
            "parent": parent, "kind": n["kind"], "language": n["language"], "tags": n["tags"],
            "description": n["description"], "version": version,
            "candidates": n["candidates"], "lifecycle_raw": n["lifecycle"],
            "expires_at": n["expires_at"], "expired_at": n["expired_at"],
            "from_template": n["from_template"]["template"],
        });
        if planned {
            r["planned"] = json!(true);
        }
        if let Some(d) = then.get(&id) {
            if let Some(name) = d["title"].as_str().or(d["name"].as_str()) {
                r["label"] = json!(name);
            }
            r["description"] = d["description"].clone();
        }
        let from = &n["from_template"];
        if from["linked"] == true {
            if let Some(l) = from["link"].as_str().and_then(|k| links.get(k)) {
                let newest = &l["versions"][0];
                r["linked"] = json!({
                    "link": l["_key"], "template": l["template"], "title": l["title"],
                    // an older release may hold another version than the link has now
                    "version": if live { l["version"].clone() } else { Value::Null },
                    "pin": l["pin"], "root": from["root"] == true,
                    "newer": if newest["release"] != l["pin"] { newest["label"].clone() } else { Value::Null },
                    "versions": if from["root"] == true { l["versions"].clone() } else { Value::Null },
                });
            }
        }
        let misplaced = stray.contains(&id)
            || (planned
                && level != "context"
                && n["planned_parent"]
                    .as_str()
                    .is_none_or(|p| p.starts_with("projects/")));
        if misplaced {
            r["misplaced"] = json!(true);
        }
        if level != "symbol" {
            // the node's own colour, else the nearest one above it, else the project's
            let mut at = Some(id.clone());
            let mut hops = 0;
            let mut found: Option<(String, String)> = None;
            while let Some(cur) = at {
                if let Some(c) = own_color.get(&cur) {
                    found = Some((c.clone(), cur));
                    break;
                }
                hops += 1;
                if hops > 8 {
                    break;
                }
                at = tree
                    .parent
                    .get(&cur)
                    .filter(|p| **p != project_node)
                    .cloned();
            }
            match found {
                Some((c, source)) => {
                    r["color_inherited"] = json!(source != id);
                    r["color"] = json!(c);
                    r["color_source"] = json!(source);
                }
                None if !project_color["value"].is_null() => {
                    r["color"] = project_color["value"].clone();
                    r["color_source"] = project_color["source"].clone();
                    r["color_inherited"] = json!(true);
                }
                None => {}
            }
        }
        let h = health.get(&id);
        // history mode shows structure and what changed, not today's health (review M6 #21)
        r["health"] = if !live {
            json!("history")
        } else if misplaced {
            json!("misplaced")
        } else {
            h.map(|h| h["health"].clone()).unwrap_or(json!("uncovered"))
        };
        r["tests"] = h.map(|h| h["tests"].clone()).unwrap_or(json!(0));
        if !live {
            // not in the design now, or not as it was then (D-186)
            r["gone"] =
                json!(cur_tree.version(&id).is_none() && (in_tree || !n["expired_at"].is_null()));
            r["differs"] = json!(
                tree.version(&id) != cur_tree.version(&id)
                    || tree.parent.get(&id) != cur_tree.parent.get(&id)
            );
            if level == "symbol" {
                r["version_at"] = r["version"].clone();
                r["changed_since"] = json!(tree.version(&id) != cur_tree.version(&id));
            }
        }
        ids.insert(id);
        nodes.push(r);
    }
    // use cases sit beside the first node they exercise (UI review 2.4)
    if live {
        let ucs = store
            .aql(
                "FOR u IN @@use_cases SORT u.created_at
                   LET on = (FOR e IN @@exercises FILTER e._from == u._id RETURN e._to)
                   RETURN {id: u._id, key: u._key, name: u.name, description: u.description,
                           state: u.state, on: on}",
                json!({}),
            )
            .await?;
        for u in ucs {
            let id = u["id"].as_str().unwrap_or_default().to_string();
            let parent = u["on"]
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .find(|p| ids.contains(*p))
                })
                .map(str::to_string);
            nodes.push(json!({
                "id": id, "key": u["key"], "level": "use_case", "label": u["name"],
                "parent": parent, "kind": "use_case", "description": u["description"],
                "use_case_state": u["state"], "health": "uncovered", "tests": 0,
            }));
            ids.insert(id);
        }
    }
    let mut out_edges = Vec::new();
    for coll in [
        "calls",
        "depends_on",
        "member_of",
        "tested_with",
        "binds_to",
        "interacts_with",
        "exercises",
    ] {
        let es = store
            .aql(
                "FOR e IN @@c RETURN {id: e._id, source: e._from, target: e._to, kind: @c2, label: e.label}",
                json!({"@c": coll, "c2": coll}),
            )
            .await?;
        out_edges.extend(es.into_iter().filter(|e| {
            ids.contains(e["source"].as_str().unwrap_or(""))
                && ids.contains(e["target"].as_str().unwrap_or(""))
        }));
    }
    // ghost nodes from open proposals (live view only)
    let open = if live {
        store.list_proposals(true).await?
    } else {
        vec![]
    };
    let mut ghosts = Vec::new();
    let mut proposed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for wp in &open {
        let wi = wp["work_item"].as_str().unwrap_or_default().to_string();
        if wp["state"] == "escalated" {
            continue;
        }
        let comp_id = |c: &Value| {
            c.as_str()
                .and_then(|c| store.db.pid("components", key_of(c)).ok())
        };
        let mut seen_new: BTreeSet<String> = BTreeSet::new();
        for (pk, p) in wp["proposals"].as_object().cloned().unwrap_or_default() {
            if p["new"] == json!(true) {
                seen_new.insert(p["display_name"].as_str().unwrap_or("").to_string());
                ghosts.push(json!({
                    "id": format!("ghost:{wi}:{pk}"), "key": pk, "level": "symbol", "ghost": true,
                    "label": p["display_name"], "kind": p["kind"], "language": p["language"],
                    "parent": comp_id(&p["component"]),
                    "work_item": wi, "health": "ghost", "action": "add",
                }));
            } else if let Some(n) = p["node"].as_str() {
                proposed.entry(n.to_string()).or_default().push(wi.clone());
            }
        }
        for ch in wp["plan"]["changes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            let name = ch["display_name"].as_str().unwrap_or("").to_string();
            let action = ch["action"].as_str().unwrap_or("modify");
            if action == "add" && !seen_new.contains(&name) {
                ghosts.push(json!({
                    "id": format!("ghost:{wi}:plan:{name}"), "key": name, "level": "symbol", "ghost": true,
                    "label": name, "kind": ch["kind"], "language": ch["language"],
                    "parent": comp_id(&ch["component"]),
                    "work_item": wi, "health": "ghost", "action": "add", "description": ch["description"],
                }));
            } else if let Some(sym) = ch["symbol"].as_str() {
                if let Ok(n) = store.symbol_id(sym).await {
                    proposed.entry(n).or_default().push(wi.clone());
                }
            }
        }
    }
    for n in nodes.iter_mut() {
        if let Some(ws) = n["id"].as_str().and_then(|id| proposed.get(id)) {
            let mut v = ws.clone();
            v.sort();
            v.dedup();
            n["proposed_in"] = json!(v);
        }
    }
    nodes.extend(ghosts);
    let mission = store.get_philosophy().await?.map(|p| {
        json!({"_key": "philosophy", "title": p["title"], "statement": p["text"],
               "revision": p["revision"], "kind": "philosophy"})
    });
    // in-node badges (spec §8.3): lifecycle and requirement counts
    let lifecycle = store.node_lifecycle_of(&view, &now_health).await?;
    let req_counts = store.requirement_counts().await?;
    let test_counts = kodehub_store::Store::test_counts_of(&view);
    let busy = match store.project_id() {
        Some(p) => store.in_progress_by_node(&p).await?,
        None => Default::default(),
    };
    for n in nodes.iter_mut() {
        if let Some(id) = n["id"].as_str().map(str::to_string) {
            if let Some(l) = lifecycle.get(&id) {
                n["lifecycle"] = l["state"].clone();
            }
            if let Some(c) = req_counts.get(&id) {
                n["requirements"] = c.clone();
            }
            if let Some(c) = test_counts.get(&id) {
                n["test_counts"] = c.clone();
            }
            n["in_progress"] = json!(busy.get(&id).copied().unwrap_or(0));
        }
    }
    let pv_doc = store.get_node(&pv).await?;
    Ok(Json(json!({
        "mission": mission, "nodes": nodes, "edges": out_edges,
        "at": q.at,
        "moment": past.as_ref().map(|p| json!({"at": p.at, "changed_at": p.moment.as_ref().map(|m| m["at"].clone()),
            "by": p.moment.as_ref().map(|m| m["by"].clone()), "note": p.moment.as_ref().map(|m| m["note"].clone()),
            "approximate": p.moment.as_ref().is_some_and(|m| m["approximate"] == true)})),
        "release": {"id": pv, "label": pv_doc["label"], "name": pv_doc["name"], "state": pv_doc["state"],
                                         "current": live},
    })))
}

/// Releases (opened, frozen) and accepted proposals, oldest first — the time slider's
/// stops. Each stop names the release to show.
/// The project's timeline (D-186): `events` are the releases, accepted work and rollbacks;
/// `moments` every other change; any time from `start` on can be shown (`/api/map?at=<time>`).
pub async fn timeline(State(s): State<AppState>) -> ApiResult<Value> {
    let moments: Vec<Value> = s
        .store
        .list_moments()
        .await?
        .into_iter()
        .filter(|m| m["kind"] != "release")
        .collect();
    let rows = s
        .store
        .aql(
            "LET pvs = (FOR v IN @@releases
                          RETURN {kind: v.state == 'frozen' ? 'frozen' : 'release', id: v._id, key: v._key,
                                  label: v.label, at: v.frozen_at || v.created_at, release: v._id,
                                  symbols: []})
             // the moment the change landed, so going to it shows the change
             LET landed = MERGE(FOR m IN @@moments FILTER m.work_item != null AND m.hotfix != true
                                  SORT m.at RETURN {[m.work_item]: m.at})
             LET accepts = (FOR w IN @@w FILTER w.project == @p AND w.proposal.state == 'accepted'
                              RETURN {kind: 'accept', id: w._id, key: w._key,
                                      label: w.proposal.title || w.title || w.kind,
                                      at: landed[w._key] || w.proposal.accepted_at,
                                      release: w.proposal.accepted_into,
                                      rolled_back: w.rolled_back != null,
                                      symbols: ATTRIBUTES(w.proposal.accepted_versions || {})})
             // a rollback is a stop on the timeline too (H-20)
             LET rollbacks = (FOR r IN @@r FILTER r.project == @p
                              RETURN {kind: 'rollback', id: r._id, key: r._key,
                                      label: CONCAT('Rollback', r.agent != null ? CONCAT(' of ', r.agent) : ''),
                                      at: r.at, release: r.release, mode: r.mode, by: r.by,
                                      reason: r.reason, work_items: r.work_items,
                                      flagged: r.flagged,
                                      symbols: (FOR x IN APPEND(r.reverted, r.also_reverted)
                                                  RETURN PARSE_IDENTIFIER(x.node).key)})
             FOR e IN UNION(pvs, accepts, rollbacks) SORT e.at RETURN e",
            json!({"@w": "work_items", "@r": "rollbacks", "p": s.store.db.require_project()?}),
        )
        .await?;
    let project = s.store.project_doc(&s.store.db.require_project()?).await?;
    let first = |v: &[Value]| {
        v.iter()
            .filter_map(|m| m["at"].as_str())
            .min()
            .map(str::to_string)
    };
    let start = [
        project["created_at"].as_str().map(str::to_string),
        first(&moments),
        first(&rows),
    ]
    .into_iter()
    .flatten()
    .min();
    Ok(Json(json!({
        "events": rows, "start": start, "now": kodehub_core::model::now_iso(), "moments": moments,
    })))
}

#[derive(Deserialize)]
pub struct CoverageQuery {
    pub requirement: Option<String>,
}

pub async fn coverage(
    State(s): State<AppState>,
    Query(q): Query<CoverageQuery>,
) -> ApiResult<Value> {
    let c = s
        .store
        .coverage(q.requirement.as_deref().map(key_of))
        .await?;
    Ok(Json(serde_json::to_value(c).unwrap()))
}

pub async fn orphans(State(s): State<AppState>) -> ApiResult<Vec<Value>> {
    Ok(Json(s.store.orphans().await?))
}

pub async fn impact(State(s): State<AppState>, Path(sym): Path<String>) -> ApiResult<Value> {
    let key = resolve_symbol(&s, &sym).await?;
    Ok(Json(s.store.impact(&key).await?))
}

#[derive(Deserialize)]
pub struct DupQuery {
    /// Also return near duplicates with at least this similarity (0–1).
    pub near: Option<f64>,
}

pub async fn duplicates(State(s): State<AppState>, Query(q): Query<DupQuery>) -> ApiResult<Value> {
    let exact = s.store.duplicates().await?;
    match q.near {
        None => Ok(Json(json!(exact))),
        Some(t) => Ok(Json(
            json!({"exact": exact, "near": s.store.near_duplicates(t.clamp(0.1, 1.0)).await?}),
        )),
    }
}

pub async fn node_health(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(
        serde_json::to_value(s.store.node_health().await?).unwrap(),
    ))
}

/// Accept a code/test key, id or a display name; returns the (qualified) key.
pub async fn resolve_symbol(s: &AppState, name: &str) -> Result<String, ApiError> {
    if let Ok(id) = s.store.symbol_id(name).await {
        return Ok(key_of(&id).to_string());
    }
    let k = key_of(name);
    let doc = s.store.symbol_by_name(None, k).await?;
    Ok(doc["_key"].as_str().unwrap_or_default().to_string())
}

/// Code and trace edges change what is built and what counts as tested, so through the API they
/// only change in a work item's proposal (`propose_edge`), never directly (final review #9).
/// Structure and versions belong to the version tree and are never written as raw edges.
fn guard_api_edge(collection: &str) -> Result<(), ApiError> {
    const PROPOSAL_ONLY: &[&str] = &[
        "calls",
        "depends_on",
        "member_of",
        "tested_with",
        "binds_to",
        "verified_by",
    ];
    if PROPOSAL_ONLY.contains(&collection) {
        return Err(ApiError::bad_request(format!(
            "`{collection}` edges change code or coverage — propose them in a work item's proposal (propose_edge)"
        )));
    }
    if matches!(collection, "has_version" | "has_release" | "based_on") {
        return Err(ApiError::bad_request(format!(
            "`{collection}` edges belong to the version tree and are written by the orchestrator"
        )));
    }
    Ok(())
}

/// Common contexts offered when creating a project.
pub async fn common_contexts() -> ApiResult<Value> {
    Ok(Json(json!(crate::routes::project_init::COMMON_CONTEXTS
        .iter()
        .map(|(n, d)| json!({"name": n, "description": d}))
        .collect::<Vec<_>>())))
}

// ---------------------------------------------------------------- expire and delete (D-182)

#[derive(Deserialize)]
pub struct ExpireBody {
    pub id: String,
    /// When to expire it (RFC 3339); now when missing or already past.
    pub at: Option<String>,
}

fn may_edit_design(who: &Principal, p: &crate::auth::ProjectCtx) -> Result<(), ApiError> {
    if !who.is_human() || p.permission < kodehub_store::Permission::Write {
        return Err(ApiError::forbidden(
            "only a person who can edit the design expires a node",
        ));
    }
    Ok(())
}

pub async fn expire_design_node(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<crate::auth::ProjectCtx>,
    Json(b): Json<ExpireBody>,
) -> ApiResult<Value> {
    may_edit_design(&who, &p)?;
    let out = s
        .store
        .expire_node(&b.id, b.at.as_deref(), &who.id())
        .await?;
    s.events.emit(
        "node.changed",
        json!({"id": out["id"], "change": "expired"}),
    );
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct RestoreBody {
    pub id: String,
    /// A release in which it lived (the one the person went back to).
    pub release: Option<String>,
    /// Or a point in time at which it was there (RFC 3339, D-186).
    pub at: Option<String>,
    /// A new expiry time, if any.
    pub until: Option<String>,
}

pub async fn restore_design_node(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<crate::auth::ProjectCtx>,
    Json(b): Json<RestoreBody>,
) -> ApiResult<Value> {
    may_edit_design(&who, &p)?;
    let out = match b.at.as_deref() {
        Some(at) => {
            s.store
                .restore_at(&b.id, at, b.until.as_deref(), &who.id())
                .await?
        }
        None => {
            s.store
                .unexpire_node(&b.id, b.release.as_deref(), b.until.as_deref(), &who.id())
                .await?
        }
    };
    s.events.emit(
        "node.changed",
        json!({"id": out["id"], "change": "restored"}),
    );
    Ok(Json(out))
}

/// Whether the caller may delete the node, and if not why.
pub async fn delete_check(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<crate::auth::ProjectCtx>,
    Query(q): Query<IdQuery>,
) -> ApiResult<Value> {
    let doc = s.store.get_node(&q.id).await?;
    let blocker = if !who.is_human() || p.permission < kodehub_store::Permission::Admin {
        Some("only the project's owners and admins delete nodes".to_string())
    } else {
        s.store.delete_blocker(&q.id).await?
    };
    Ok(Json(
        json!({"name": kodehub_store::lifecycle::display_name(&doc), "blocker": blocker}),
    ))
}

#[derive(Deserialize)]
pub struct DeleteBody {
    pub id: String,
    /// The node's name, typed by the person to confirm.
    pub confirm: String,
}

pub async fn delete_design_node(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<crate::auth::ProjectCtx>,
    Json(b): Json<DeleteBody>,
) -> ApiResult<Value> {
    if !who.is_human() || p.permission < kodehub_store::Permission::Admin {
        return Err(ApiError::forbidden(
            "only the project's owners and admins delete nodes",
        ));
    }
    let doc = s.store.get_node(&b.id).await?;
    let name = kodehub_store::lifecycle::display_name(&doc);
    if b.confirm.trim() != name {
        return Err(ApiError::bad_request(format!(
            "type `{name}` to confirm the delete"
        )));
    }
    let out = s.store.delete_node(&b.id, &who.id()).await?;
    s.events.emit(
        "node.changed",
        json!({"id": out["deleted"], "change": "deleted"}),
    );
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct MoveBody {
    pub id: String,
    /// The new parent; none (or the project) takes it out of every box.
    pub parent: Option<String>,
}

/// Move a node to another parent, or out of every box (D-183).
pub async fn move_design_node(
    State(s): State<AppState>,
    Extension(who): Extension<Principal>,
    Extension(p): Extension<crate::auth::ProjectCtx>,
    Json(b): Json<MoveBody>,
) -> ApiResult<Value> {
    may_edit_design(&who, &p)?;
    let out = s
        .store
        .move_node(&b.id, b.parent.as_deref(), &who.id())
        .await?;
    s.events
        .emit("node.changed", json!({"id": out["id"], "change": "moved"}));
    Ok(Json(out))
}
