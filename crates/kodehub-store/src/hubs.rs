//! Hubs and inheritance (build spec A10.4, N-5, N-14 to N-22).
//!
//! A **hub** is a plural node (`users`) that groups many singular nodes (`user`) of one kind
//! and carries their shared defaults. The six top hubs hang from the cluster (`meta/cluster`)
//! by `has_hub`; a hub may have child hubs of the same kind. Every org, user, remote agent,
//! project, work item and audit entry belongs to exactly one hub of its kind through
//! `has_member` (the top hub when none is named): the edge's key is derived from the member, so
//! a second membership cannot be stored.
//!
//! `member_count` is a counter kept in the same query that writes or removes the edge; nothing
//! counts edges. Membership of the `work_queue` and `audit_logs` hubs is never walked: work
//! items and audit entries are read by indexed queries on their collections (N-19).
//!
//! An **inherited** (`inh`) property is stored only where someone set it. Reading it walks up
//! (N-5): the node, its `contains` parents, the project, the hub chain (nearest first), the
//! owning organization, the cluster. The first explicit value wins and nothing is copied.

use kodehub_core::model::now_iso;
use kodehub_core::ontology::{
    ontology, Rule, CLUSTER_COLLECTION, CLUSTER_ID, CLUSTER_KEY, HAS_HUB, HAS_MEMBER, HUBS,
};
use reqwest::Method;
use serde_json::{json, Value};

use crate::arango::{ontology_insert, request_actor, Arango};
use crate::{Result, Store, StoreError};

/// Hub kinds whose membership is too large to walk (N-19).
pub const UNWALKABLE_HUB_KINDS: &[&str] = &["work_queue", "audit_logs"];

/// The key of the `has_member` edge of a member: one per member, so one hub per member.
pub fn member_edge_key(member_id: &str) -> String {
    member_id.replacen('/', ".", 1)
}

fn is_conflict(e: &StoreError) -> bool {
    matches!(e, StoreError::Arango { num: 1200, .. })
}

/// Run a query that updates a hub's counter, again when another writer got there first.
async fn retry_conflicts(db: &Arango, query: &str, bind: Value) -> Result<Vec<Value>> {
    let mut wait = 2u64;
    for _ in 0..40 {
        match db.aql_raw(query, bind.clone()).await {
            Err(e) if is_conflict(&e) => {
                tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                wait = (wait * 2).min(50);
            }
            other => return other,
        }
    }
    db.aql_raw(query, bind).await
}

/// Create the cluster node and the six top hubs (idempotent). A database that had members
/// before hubs existed gets them joined to their top hub once, and the counters set.
pub async fn bootstrap_hubs(db: &Arango) -> Result<()> {
    let o = ontology();
    let now = now_iso();
    let cluster = json!({"_key": CLUSTER_KEY, "name": "Kodehub", "created_at": now, "created_by": crate::arango::SYSTEM_ACTOR});
    db.db_raw(
        Method::POST,
        &format!("/_api/document/{CLUSTER_COLLECTION}?overwriteMode=ignore"),
        Some(&cluster),
    )
    .await?;
    for kind in o.hub_kinds() {
        let hub = json!({"_key": kind.hub, "kind": kind.hub, "name": kind.hub, "member_count": 0,
                         "created_at": now, "created_by": crate::arango::SYSTEM_ACTOR});
        let created = match db
            .db_raw(
                Method::GET,
                &format!("/_api/document/{HUBS}/{}", kind.hub),
                None,
            )
            .await
        {
            Ok(_) => false,
            Err(StoreError::Arango { num: 1202, .. }) => true,
            Err(e) => return Err(e),
        };
        db.db_raw(
            Method::POST,
            &format!("/_api/document/{HUBS}?overwriteMode=ignore"),
            Some(&hub),
        )
        .await?;
        db.db_raw(
            Method::POST,
            &format!("/_api/document/{HAS_HUB}?overwriteMode=ignore"),
            Some(&json!({"_key": kind.hub, "_from": CLUSTER_ID, "_to": format!("{HUBS}/{}", kind.hub)})),
        )
        .await?;
        if created {
            // one-time backfill for members written before hubs existed
            let n = db
                .aql_raw(
                    "FOR d IN @@c
                       INSERT {_key: CONCAT(@c, '.', d._key), _from: @hub, _to: d._id,
                               created_at: @now, created_by: 'system'}
                         INTO @@hm OPTIONS {ignoreErrors: true}
                       COLLECT WITH COUNT INTO n RETURN n",
                    json!({"@c": kind.member_collection, "c": kind.member_collection,
                           "@hm": HAS_MEMBER, "hub": format!("{HUBS}/{}", kind.hub), "now": now}),
                )
                .await?
                .first()
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if n > 0 {
                db.aql_raw(
                    "UPDATE @k WITH {member_count: @n} IN @@hubs",
                    json!({"k": kind.hub, "n": n, "@hubs": HUBS}),
                )
                .await?;
            }
        }
    }
    Ok(())
}

/// Take the `has_member` edges of removed member nodes away and bring each hub's counter down
/// by the number of its edges that went (N-14, N-19). `keys` are the keys of the removed
/// documents of `coll`. Returns how many edges were removed.
pub async fn drop_member_edges(db: &Arango, coll: &str, keys: &[String]) -> Result<u64> {
    let mut removed = 0;
    for chunk in keys.chunks(1000) {
        let hubs = db
            .aql_raw(
                "FOR k IN @keys
                   LET e = DOCUMENT(@@hm, CONCAT(@c, '.', k))
                   FILTER e != null
                   REMOVE e IN @@hm
                   RETURN OLD._from",
                json!({"keys": chunk, "c": coll, "@hm": HAS_MEMBER}),
            )
            .await?;
        removed += hubs.len() as u64;
        let mut per_hub = std::collections::BTreeMap::<String, i64>::new();
        for h in hubs.iter().filter_map(Value::as_str) {
            *per_hub.entry(h.to_string()).or_default() += 1;
        }
        for (hub, n) in per_hub {
            retry_conflicts(
                db,
                "LET h = DOCUMENT(@hub)
                 FILTER h != null
                 UPDATE h WITH {member_count: h.member_count - @n} IN @@hubs
                 RETURN 1",
                json!({"hub": hub, "n": n, "@hubs": HUBS}),
            )
            .await?;
        }
    }
    Ok(removed)
}

/// Remove every document of `coll` the AQL condition `filter` (over `d`) selects. When `coll`
/// holds hub members, their `has_member` edges go too and the hubs' counters follow, so a
/// bulk removal never leaves a dangling membership or a wrong `member_count`.
pub async fn remove_where(db: &Arango, coll: &str, filter: &str, mut bind: Value) -> Result<u64> {
    bind["@c"] = json!(coll);
    let keys: Vec<String> = db
        .aql_raw(
            &format!("FOR d IN @@c FILTER {filter} REMOVE d IN @@c RETURN OLD._key"),
            bind,
        )
        .await?
        .iter()
        .filter_map(|k| k.as_str().map(str::to_string))
        .collect();
    if ontology().hub_kind_of(coll).is_some() {
        drop_member_edges(db, coll, &keys).await?;
    }
    Ok(keys.len() as u64)
}

/// One-time repair of a database written before bulk removals kept hub membership (G1):
/// `has_member` edges whose member no longer exists are removed, and every hub's counter is set
/// to the number of edges it really has. This is the only place that counts edges; it runs
/// once per database (see `repair`).
pub async fn repair_membership(db: &Arango) -> Result<u64> {
    let gone = db
        .aql_raw(
            "FOR e IN @@hm FILTER DOCUMENT(e._to) == null REMOVE e IN @@hm RETURN 1",
            json!({"@hm": HAS_MEMBER}),
        )
        .await?
        .len() as u64;
    let counts = db
        .aql_raw(
            "FOR h IN @@hubs
               LET n = LENGTH(FOR e IN @@hm FILTER e._from == h._id RETURN 1)
               FILTER h.member_count != n
               RETURN {key: h._key, n}",
            json!({"@hubs": HUBS, "@hm": HAS_MEMBER}),
        )
        .await?;
    for c in counts {
        // the number goes in as a bind value: a computed one is not stored as an integer
        db.aql_raw(
            "UPDATE @k WITH {member_count: @n} IN @@hubs",
            json!({"k": c["key"], "n": c["n"].as_i64().unwrap_or(0), "@hubs": HUBS}),
        )
        .await?;
    }
    Ok(gone)
}

tokio::task_local! {
    /// The hub named for the member node being created in this task: (member collection,
    /// hub key). Only an insert into that collection uses it (N-15).
    static NEW_MEMBER_HUB: (String, String);
}

/// Run `fut`, which creates one node of `coll` (a user, org, remote agent or project), with
/// `hub` as the hub the new node joins. `None` leaves the default: the top hub of its kind
/// (N-15: "the top hub if none is named when it is created"). The hub is checked first, so a
/// hub that does not exist or holds another kind refuses the creation before anything is
/// written.
pub async fn creating_in_hub<T, F>(
    store: &Store,
    coll: &str,
    hub: Option<&str>,
    fut: F,
) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    let Some(hub) = hub.map(str::trim).filter(|h| !h.is_empty()) else {
        return fut.await;
    };
    let kind = ontology()
        .hub_kind_of(coll)
        .ok_or_else(|| StoreError::Invalid(format!("`{coll}` nodes are not members of a hub")))?;
    let hd = store.get_hub(hub).await?;
    if hd["kind"] != kind.hub.as_str() {
        return Err(StoreError::Invalid(format!(
            "hub `{hub}` holds {}, not `{}` nodes",
            hd["kind"].as_str().unwrap_or("?"),
            kind.member_type
        )));
    }
    NEW_MEMBER_HUB
        .scope((coll.to_string(), hub.to_string()), fut)
        .await
}

impl Store {
    // ------------------------------------------------------------------ membership

    /// Insert a new member node (an org, user, remote agent, project, work item or audit
    /// entry) together with its `has_member` edge and the hub's counter, in one query. `hub`
    /// names a hub of the member's kind; `None` is the top hub (N-15).
    pub async fn insert_member(&self, coll: &str, doc: &Value, hub: Option<&str>) -> Result<Value> {
        let kind = ontology().hub_kind_of(coll).ok_or_else(|| {
            StoreError::Invalid(format!("`{coll}` nodes are not members of a hub"))
        })?;
        // a hub named for the node being created by this task (N-15)
        let named = NEW_MEMBER_HUB
            .try_with(|(c, h)| (c == coll).then(|| h.clone()))
            .ok()
            .flatten();
        let hub = hub.or(named.as_deref());
        let hub_key = match hub {
            Some(h) => {
                let hd = self.get_hub(h).await?;
                if hd["kind"] != kind.hub.as_str() {
                    return Err(StoreError::Invalid(format!(
                        "hub `{h}` holds {}, not `{}` nodes",
                        hd["kind"].as_str().unwrap_or("?"),
                        kind.member_type
                    )));
                }
                h.to_string()
            }
            None => kind.hub.clone(),
        };
        let mut doc = doc.clone();
        if doc.get("_key").is_none() {
            doc["_key"] = json!(uuid::Uuid::new_v4().simple().to_string());
        }
        ontology_insert(coll, &mut doc)?;
        let rows = retry_conflicts(
            &self.db,
            "LET h = DOCUMENT(@@hubs, @hub)
             FILTER h != null
             INSERT @doc INTO @@c
             LET created = NEW
             INSERT {_key: CONCAT(@c, '.', created._key), _from: h._id, _to: created._id,
                     created_at: @now, created_by: @by} INTO @@hm
             UPDATE h WITH {member_count: h.member_count + 1} IN @@hubs
             RETURN created",
            json!({"@hubs": HUBS, "hub": hub_key, "doc": doc, "@c": coll, "c": coll,
                   "@hm": HAS_MEMBER, "now": now_iso(), "by": request_actor()}),
        )
        .await?;
        rows.into_iter()
            .next()
            .ok_or_else(|| StoreError::NotFound(format!("hub {hub_key}")))
    }

    /// Put an existing node into a hub of its kind (the top hub when `hub` is `None`). A node
    /// that already belongs to a hub is refused: a singular node has exactly one hub (N-15).
    pub async fn join_hub(&self, member_id: &str, hub: Option<&str>) -> Result<()> {
        let (coll, _) = member_id
            .split_once('/')
            .ok_or_else(|| StoreError::Invalid(format!("`{member_id}` is not a node id")))?;
        let kind = ontology().hub_kind_of(coll).ok_or_else(|| {
            StoreError::Invalid(format!("`{coll}` nodes are not members of a hub"))
        })?;
        let hub_key = hub.map(str::to_string).unwrap_or_else(|| kind.hub.clone());
        let hd = self.get_hub(&hub_key).await?;
        if hd["kind"] != kind.hub.as_str() {
            return Err(StoreError::Invalid(format!(
                "hub `{hub_key}` holds {}, not `{}` nodes",
                hd["kind"].as_str().unwrap_or("?"),
                kind.member_type
            )));
        }
        let res = retry_conflicts(
            &self.db,
            "LET h = DOCUMENT(@@hubs, @hub)
             LET m = DOCUMENT(@member)
             FILTER h != null AND m != null
             INSERT {_key: @ek, _from: h._id, _to: m._id, created_at: @now, created_by: @by}
               INTO @@hm
             UPDATE h WITH {member_count: h.member_count + 1} IN @@hubs
             RETURN 1",
            json!({"@hubs": HUBS, "hub": hub_key, "member": member_id,
                   "ek": member_edge_key(member_id), "@hm": HAS_MEMBER,
                   "now": now_iso(), "by": request_actor()}),
        )
        .await;
        match res {
            Err(e) if e.is_unique_violation() => Err(StoreError::Conflict(format!(
                "`{member_id}` already belongs to a hub: a node has exactly one hub of its kind"
            ))),
            Err(e) => Err(e),
            Ok(rows) if rows.is_empty() => Err(StoreError::NotFound(member_id.to_string())),
            Ok(_) => Ok(()),
        }
    }

    /// Take a node out of its hub (when the node itself is being deleted).
    pub async fn leave_hub(&self, member_id: &str) -> Result<()> {
        retry_conflicts(
            &self.db,
            "LET e = DOCUMENT(@@hm, @ek)
             FILTER e != null
             LET h = DOCUMENT(e._from)
             REMOVE e IN @@hm
             UPDATE h WITH {member_count: h.member_count - 1} IN @@hubs
             RETURN 1",
            json!({"@hm": HAS_MEMBER, "@hubs": HUBS, "ek": member_edge_key(member_id)}),
        )
        .await
        .map(|_| ())
    }

    /// Move a node to another hub of its kind.
    pub async fn move_member(&self, member_id: &str, hub: &str) -> Result<()> {
        let (coll, _) = member_id
            .split_once('/')
            .ok_or_else(|| StoreError::Invalid(format!("`{member_id}` is not a node id")))?;
        let kind = ontology().hub_kind_of(coll).ok_or_else(|| {
            StoreError::Invalid(format!("`{coll}` nodes are not members of a hub"))
        })?;
        let hd = self.get_hub(hub).await?;
        if hd["kind"] != kind.hub.as_str() {
            return Err(StoreError::Invalid(format!(
                "hub `{hub}` holds {}, not `{}` nodes",
                hd["kind"].as_str().unwrap_or("?"),
                kind.member_type
            )));
        }
        if self
            .g_get(coll, member_id.split_once('/').map(|x| x.1).unwrap_or(""))
            .await?
            .is_none()
        {
            return Err(StoreError::NotFound(member_id.to_string()));
        }
        self.leave_hub(member_id).await?;
        self.join_hub(member_id, Some(hub)).await
    }

    /// The hub a node belongs to (one edge lookup by key).
    pub async fn hub_of(&self, member_id: &str) -> Result<Option<Value>> {
        let Some(e) = self.g_get(HAS_MEMBER, &member_edge_key(member_id)).await? else {
            return Ok(None);
        };
        let hub = e["_from"]
            .as_str()
            .and_then(|id| id.split_once('/'))
            .map(|x| x.1.to_string())
            .unwrap_or_default();
        self.g_get(HUBS, &hub).await
    }

    // ------------------------------------------------------------------ hubs

    pub async fn get_hub(&self, key: &str) -> Result<Value> {
        self.g_get(HUBS, key)
            .await?
            .ok_or_else(|| StoreError::NotFound(format!("hub {key}")))
    }

    /// The parent of a hub: another hub, or `None` for a top hub (which hangs from the cluster).
    pub async fn hub_parent(&self, key: &str) -> Result<Option<String>> {
        let rows = self
            .g_aql(
                "FOR e IN @@hh FILTER e._to == @id AND STARTS_WITH(e._from, 'hubs/')
                   LIMIT 1 RETURN PARSE_IDENTIFIER(e._from).key",
                json!({"@hh": HAS_HUB, "id": format!("{HUBS}/{key}")}),
            )
            .await?;
        Ok(rows.first().and_then(Value::as_str).map(str::to_string))
    }

    /// A hub and its parent hubs, nearest first, ending at the top hub of the kind.
    pub async fn hub_chain(&self, key: &str) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let mut cur = Some(key.to_string());
        while let Some(k) = cur {
            if out.len() > 32 {
                break;
            }
            let Some(h) = self.g_get(HUBS, &k).await? else {
                break;
            };
            out.push(h);
            cur = self.hub_parent(&k).await?;
        }
        Ok(out)
    }

    /// Every hub, top hubs first, each with its `parent` (`null` for a top hub).
    pub async fn list_hubs(&self, kind: Option<&str>) -> Result<Vec<Value>> {
        self.g_aql(
            "FOR h IN @@hubs FILTER @kind == null OR h.kind == @kind
               LET parent = FIRST(FOR e IN @@hh FILTER e._to == h._id RETURN e._from)
               SORT h._key == h.kind DESC, h.kind, h.name
               RETURN MERGE(UNSET(h, '_rev'), {type: 'hub', top: parent == @cluster,
                 parent: parent == @cluster ? null : parent})",
            json!({"@hubs": HUBS, "@hh": HAS_HUB, "kind": kind, "cluster": CLUSTER_ID}),
        )
        .await
    }

    /// Create a child hub under `parent`. It is of the parent's kind: a hub of another kind is
    /// refused (N-16). `defaults` are checked against the member kind (N-18).
    pub async fn create_hub(
        &self,
        parent: &str,
        kind: Option<&str>,
        name: &str,
        description: Option<&str>,
        defaults: Option<&Value>,
    ) -> Result<Value> {
        let p = self.get_hub(parent).await?;
        let pkind = p["kind"].as_str().unwrap_or_default().to_string();
        if let Some(k) = kind {
            if k != pkind {
                return Err(StoreError::Invalid(format!(
                    "a child hub has its parent's kind: `{parent}` holds {pkind}, not {k}"
                )));
            }
        }
        let name = name.trim();
        let slug = crate::slug(name);
        if slug.is_empty() {
            return Err(StoreError::Invalid("a hub needs a name".into()));
        }
        if let Some(d) = defaults {
            ontology()
                .check_hub_defaults(&pkind, d)
                .map_err(StoreError::Invalid)?;
        }
        let key = format!("{pkind}.{slug}");
        let mut doc = json!({"_key": key, "kind": pkind, "name": name, "member_count": 0});
        if let Some(d) = description.filter(|d| !d.trim().is_empty()) {
            doc["description"] = json!(d.trim());
        }
        if let Some(d) = defaults.filter(|d| d.as_object().is_some_and(|m| !m.is_empty())) {
            doc["defaults"] = d.clone();
        }
        let created = match self.g_insert(HUBS, &doc).await {
            Err(e) if e.is_unique_violation() => {
                return Err(StoreError::Conflict(format!(
                    "a {pkind} hub named `{name}` exists"
                )))
            }
            r => r?,
        };
        self.g_insert(
            HAS_HUB,
            &json!({"_key": key, "_from": format!("{HUBS}/{parent}"), "_to": format!("{HUBS}/{key}")}),
        )
        .await?;
        Ok(created)
    }

    /// Change a hub's name, description or defaults. `kind` and `member_count` are not
    /// writable; defaults are checked against the member kind (N-18).
    pub async fn update_hub(&self, key: &str, patch: &Value) -> Result<Value> {
        let h = self.get_hub(key).await?;
        let Some(obj) = patch.as_object() else {
            return Err(StoreError::Invalid("a hub patch is a document".into()));
        };
        // unknown properties, wrong types and `sys` properties (member_count) are refused
        ontology()
            .check_client(HUBS, obj)
            .map_err(StoreError::Invalid)?;
        let mut out = serde_json::Map::new();
        for (k, v) in obj {
            match k.as_str() {
                "name" | "description" => {
                    out.insert(k.clone(), v.clone());
                }
                "defaults" => {
                    if !v.is_null() {
                        ontology()
                            .check_hub_defaults(h["kind"].as_str().unwrap_or_default(), v)
                            .map_err(StoreError::Invalid)?;
                    }
                    let empty = v.as_object().is_some_and(|m| m.is_empty());
                    out.insert(k.clone(), if empty { Value::Null } else { v.clone() });
                }
                "kind" => {
                    return Err(StoreError::Invalid(
                        "a hub's kind is fixed at creation".into(),
                    ))
                }
                other => {
                    return Err(StoreError::Invalid(format!(
                        "`{other}` of a hub cannot be changed"
                    )));
                }
            }
        }
        // `defaults` is replaced as a whole, so a key left out is a default removed
        self.db
            .db_raw(
                Method::PATCH,
                &format!("/_api/document/{HUBS}/{key}?returnNew=true&mergeObjects=false"),
                Some(&Value::Object(out)),
            )
            .await
            .map(|v| v["new"].clone())
    }

    /// The members of a hub, by one indexed lookup on the edge collection. The `work_queue`
    /// and `audit_logs` hubs refuse: their members are read by queries on their own
    /// collections, never by walking membership (N-19).
    pub async fn hub_members(&self, key: &str, limit: usize) -> Result<Vec<Value>> {
        let h = self.get_hub(key).await?;
        refuse_unwalkable(&h)?;
        self.g_aql(
            "FOR e IN @@hm FILTER e._from == @hub LIMIT @limit RETURN e._to",
            json!({"@hm": HAS_MEMBER, "hub": format!("{HUBS}/{key}"), "limit": limit.clamp(1, 2000)}),
        )
        .await
    }

    // ------------------------------------------------------------------ the cluster

    pub async fn cluster(&self) -> Result<Value> {
        self.g_get(CLUSTER_COLLECTION, CLUSTER_KEY)
            .await?
            .ok_or_else(|| StoreError::NotFound(CLUSTER_ID.into()))
    }

    /// Set the installation-wide defaults for inherited properties (the end of every chain).
    pub async fn set_cluster_defaults(&self, defaults: &Value) -> Result<Value> {
        ontology()
            .check_cluster_defaults(defaults)
            .map_err(StoreError::Invalid)?;
        self.db
            .db_raw(
                Method::PATCH,
                &format!(
                    "/_api/document/{CLUSTER_COLLECTION}/{CLUSTER_KEY}?returnNew=true&mergeObjects=false"
                ),
                Some(&json!({"defaults": defaults})),
            )
            .await
            .map(|v| v["new"].clone())
    }

    // ------------------------------------------------------------------ inheritance (N-5)

    /// The places an inherited property of `id` is looked up, in order, each as
    /// `(via, document)`: `self`, `contains` parents (nearest first), `project`, `hub`s
    /// (nearest first), `org` (or `owner`), `cluster`. One query.
    async fn inheritance_chain(&self, id: &str) -> Result<Vec<(&'static str, Value)>> {
        let (coll, key) = id
            .split_once('/')
            .ok_or_else(|| StoreError::Invalid(format!("`{id}` is not a node id")))?;
        if !crate::arango::valid_collection(coll) || !crate::arango::valid_key(key) {
            return Err(StoreError::Invalid(format!("`{id}` is not a node id")));
        }
        let project_scoped = crate::arango::is_project_collection(coll);
        if project_scoped
            && crate::arango::key_project(key) != Some(self.db.require_project()?.as_str())
        {
            return Err(StoreError::NotFound(id.to_string()));
        }
        let rows = self
            .g_aql(
                "LET n = DOCUMENT(@id)
                 LET parents = @scoped ? (
                     FOR v IN 1..6 INBOUND @id contains OPTIONS {order: 'bfs'}
                       FILTER !IS_SAME_COLLECTION('projects', v) RETURN v) : []
                 LET p = @scoped ? DOCUMENT('projects', n.project)
                       : (IS_SAME_COLLECTION('projects', n) ? n : null)
                 LET member = p != null ? p._id : n._id
                 LET edge = DOCUMENT(@@hm, SUBSTITUTE(member, '/', '.', 1))
                 LET hubs = edge == null ? [] : (
                     FOR h IN 0..16 INBOUND edge._from @@hh OPTIONS {order: 'bfs'}
                       FILTER IS_SAME_COLLECTION('hubs', h) RETURN h)
                 LET owner = p != null AND p.owner != null ? DOCUMENT(p.owner) : null
                 RETURN {n, parents, p, hubs, owner, cluster: DOCUMENT(@cluster)}",
                json!({"id": id, "scoped": project_scoped, "@hm": HAS_MEMBER, "@hh": HAS_HUB,
                       "cluster": CLUSTER_ID}),
            )
            .await?;
        let r = rows.into_iter().next().unwrap_or(Value::Null);
        if r["n"].is_null() {
            return Err(StoreError::NotFound(id.to_string()));
        }
        let mut chain: Vec<(&'static str, Value)> = vec![("self", r["n"].clone())];
        for p in r["parents"].as_array().into_iter().flatten() {
            chain.push(("contains", p.clone()));
        }
        if project_scoped && !r["p"].is_null() {
            chain.push(("project", r["p"].clone()));
        }
        for h in r["hubs"].as_array().into_iter().flatten() {
            chain.push(("hub", h.clone()));
        }
        if let Some(oid) = r["owner"]["_id"].as_str() {
            let via = if oid.starts_with("orgs/") {
                "org"
            } else {
                "owner"
            };
            chain.push((via, r["owner"].clone()));
        }
        if !r["cluster"].is_null() {
            chain.push(("cluster", r["cluster"].clone()));
        }
        Ok(chain)
    }

    fn pick(chain: &[(&'static str, Value)], prop: &str) -> Value {
        for (via, doc) in chain {
            let v = match *via {
                // hubs and the cluster hold defaults for others; they are not the thing itself
                "hub" | "cluster" => &doc["defaults"][prop],
                _ => &doc[prop],
            };
            if !v.is_null() {
                return json!({
                    "property": prop, "value": v, "inherited": *via != "self",
                    "source": doc["_id"], "via": via,
                });
            }
        }
        json!({"property": prop, "value": null, "inherited": false, "source": null, "via": null})
    }

    fn inh_prop_check(id: &str, prop: &str) -> Result<()> {
        let coll = id.split_once('/').map(|x| x.0).unwrap_or(id);
        match ontology().node(coll).and_then(|t| t.prop(prop)) {
            Some(p) if p.rule == Rule::Inh => Ok(()),
            Some(p) => Err(StoreError::Invalid(format!(
                "`{prop}` is `{}`, not an inherited property",
                p.rule.as_str()
            ))),
            None => Err(StoreError::Invalid(format!(
                "`{prop}` is not a property of `{coll}`"
            ))),
        }
    }

    /// The value of one inherited property of a node and where it comes from (N-5):
    /// `{property, value, inherited, source, via}`. `via` is `self`, `contains`, `project`,
    /// `hub`, `org`, `owner` or `cluster`; `source` is the id of the node that holds the value.
    pub async fn resolve_inherited(&self, id: &str, prop: &str) -> Result<Value> {
        let id = self.db.qid(id)?;
        Self::inh_prop_check(&id, prop)?;
        let chain = self.inheritance_chain(&id).await?;
        if id.starts_with("agents/") && prop == "model" {
            return self.pick_agent_model(&chain).await;
        }
        Ok(Self::pick(&chain, prop))
    }

    /// The model an agent type runs on and where the value comes from (N-5, A10.2
    /// `agents.model`, D-143). One resolver, used by the inherited-property API and by the
    /// engine that starts the agent, so what is reported is what runs:
    /// 1. the agent type's own `model`;
    /// 2. the model setting when someone set it on the project, its organization or its
    ///    owner (`agent_model`; `documentation_model` for the documentation agent);
    /// 3. a default on the hub chain or the cluster;
    /// 4. for the documentation agent, the setting's built-in default.
    ///
    /// Otherwise the value is null: nobody chose, and the role runs on the model it is built
    /// with (`via: "role"`).
    pub async fn agent_model(&self, role: &str) -> Result<Value> {
        let doc = self.agent(role).await?;
        let id = doc["_id"].as_str().unwrap_or_default().to_string();
        let chain = self.inheritance_chain(&id).await?;
        self.pick_agent_model(&chain).await
    }

    async fn pick_agent_model(&self, chain: &[(&'static str, Value)]) -> Result<Value> {
        let text = |v: &Value| v.as_str().is_some_and(|m| !m.trim().is_empty());
        let own = Self::pick(&chain[..chain.len().min(1)], "model");
        if text(&own["value"]) {
            return Ok(own);
        }
        let agent = &chain[0].1;
        // then the model an owner or this hub set for this very type (D-188)
        let project = self.db.require_project()?;
        let typed = self
            .agent_layers(&format!("project:{project}"))
            .await?
            .runs_on(agent);
        if text(&typed["model"]["value"]) {
            return Ok(
                json!({"property": "model", "value": typed["model"]["value"], "inherited": true,
                             "source": "settings/agent_defaults", "via": "setting",
                             "layer": typed["model"]["source"]}),
            );
        }
        let is_doc = agent["name"] == crate::docs::DOC_AGENT;
        let key = if is_doc {
            "documentation_model"
        } else {
            "agent_model"
        };
        let setting = self
            .resolve_settings(&project, None)
            .await?
            .get(key)
            .cloned()
            .unwrap_or(Value::Null);
        let from_setting = |layer: &Value| {
            json!({"property": "model", "value": setting["value"], "inherited": true,
                   "source": format!("settings/{key}"), "via": "setting", "layer": layer})
        };
        if text(&setting["value"]) && setting["source"] != "default" {
            return Ok(from_setting(&setting["source"]));
        }
        let rest = Self::pick(&chain[chain.len().min(1)..], "model");
        if text(&rest["value"]) {
            return Ok(rest);
        }
        if is_doc && text(&setting["value"]) {
            return Ok(from_setting(&json!("default")));
        }
        Ok(
            json!({"property": "model", "value": null, "inherited": false, "source": null,
                  "via": "role"}),
        )
    }

    /// Every inherited property of a node: `{id, type, properties: {<name>: {...}}}`.
    pub async fn inherited(&self, id: &str) -> Result<Value> {
        let id = self.db.qid(id)?;
        let coll = id.split_once('/').map(|x| x.0).unwrap_or_default();
        let o = ontology();
        if o.node(coll).is_none() {
            return Err(StoreError::Invalid(format!(
                "ontology: `{coll}` is not a node type"
            )));
        }
        let chain = self.inheritance_chain(&id).await?;
        let mut props = serde_json::Map::new();
        for p in o.inherited_props(coll) {
            let v = if coll == "agents" && p.name == "model" {
                self.pick_agent_model(&chain).await?
            } else {
                Self::pick(&chain, &p.name)
            };
            props.insert(p.name.clone(), v);
        }
        Ok(json!({"id": id, "type": o.label_of(coll), "properties": props}))
    }

    /// Set an inherited property on a node explicitly, or clear it with `None` (which restores
    /// inheritance). Only the node itself is written (N-5).
    pub async fn set_inherited(
        &self,
        id: &str,
        prop: &str,
        value: Option<&Value>,
    ) -> Result<Value> {
        let id = self.db.qid(id)?;
        Self::inh_prop_check(&id, prop)?;
        let (coll, key) = id.split_once('/').unwrap_or_default();
        let patch = json!({prop: value.cloned().unwrap_or(Value::Null)});
        if crate::arango::is_project_collection(coll) {
            self.db.patch(coll, key, &patch, None).await?;
        } else {
            if self.g_get(coll, key).await?.is_none() {
                return Err(StoreError::NotFound(id.clone()));
            }
            self.g_patch(coll, key, &patch).await?;
        }
        self.resolve_inherited(&id, prop).await
    }
}

/// Refuse to list the members of a hub that is too large to walk (N-19).
pub fn refuse_unwalkable(hub: &Value) -> Result<()> {
    let kind = hub["kind"].as_str().unwrap_or_default();
    if UNWALKABLE_HUB_KINDS.contains(&kind) {
        return Err(StoreError::Invalid(format!(
            "the members of a `{kind}` hub are not walked: read work items and audit entries \
             through their own queries (N-19)"
        )));
    }
    Ok(())
}
