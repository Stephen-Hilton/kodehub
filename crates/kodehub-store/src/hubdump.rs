//! Backup and restore of the whole hub (build spec A3.10, H-30).
//!
//! A backup is a dump of every collection of the database and every object of the object
//! store, written to a place the customer names: a local folder or an S3-compatible store
//! (`kodehub_storage::dump`). A restore loads a dump into an **empty** hub and refuses any
//! other. It is for disaster recovery: it is not a sync and not a way for several people to
//! work from one copy, and it is separate from the Git sync.
//!
//! The dump holds ciphertext of stored credentials, never the key that opens them
//! (`KODEHUB_SECRET_KEY` or `$KODEHUB_HOME/secret.key`): keep that key with the backup's
//! owner, or the restored credentials cannot be read and must be entered again.

use bytes::Bytes;
use kodehub_core::model::now_iso;
use kodehub_storage::dump::{
    collection_entry, hash_of, object_entry, DumpCollection, DumpManifest, DumpObject, DumpTarget,
    FORMAT,
};
use kodehub_storage::BUCKET;
use reqwest::Method;
use serde_json::{json, Value};

use crate::{Result, Store, StoreError};

/// Objects under this prefix are a restore's own staging area: never part of a dump.
pub const STAGING_PREFIX: &str = "_restore/";

fn bad(e: impl std::fmt::Display) -> StoreError {
    StoreError::Invalid(format!("backup: {e}"))
}

/// Check a `backup_destination` setting: `{kind: storage}`, `{kind: folder, path}` or
/// `{kind: s3, endpoint, bucket, …}`.
pub fn check_destination(v: &Value) -> Result<()> {
    let err = |m: &str| Err(StoreError::Invalid(format!("backup_destination: {m}")));
    match v["kind"].as_str() {
        Some("storage") => Ok(()),
        Some("folder") => match v["path"].as_str() {
            Some(p) if p.trim().starts_with('/') => Ok(()),
            _ => err("a folder destination names an absolute path on the hub"),
        },
        Some("s3") => {
            for k in ["endpoint", "bucket"] {
                if v[k].as_str().is_none_or(|s| s.trim().is_empty()) {
                    return err(&format!("an S3 destination names its {k}"));
                }
            }
            if !v["endpoint"]
                .as_str()
                .is_some_and(|e| e.starts_with("http://") || e.starts_with("https://"))
            {
                return err("the endpoint is an http(s) address");
            }
            let has = |k: &str| v[k].as_str().is_some_and(|s| !s.trim().is_empty());
            if !(has("token")
                || has("access_key") && (has("secret_key") || v["secret"].is_object()))
                && !v["secret"].is_object()
            {
                return err("an S3 destination needs an access key and a secret key");
            }
            Ok(())
        }
        _ => err("kind must be storage, folder or s3"),
    }
}

/// Replace the secret of a destination by its ciphertext, for storing.
pub fn seal_destination(mut v: Value) -> Result<Value> {
    for field in ["secret_key", "token"] {
        let plain = v[field].as_str().unwrap_or("").trim().to_string();
        if let Some(o) = v.as_object_mut() {
            o.remove(field);
        }
        if !plain.is_empty() {
            let (nonce, ciphertext) = crate::credentials::encrypt(&plain)?;
            v["secret"] = json!({"field": field, "nonce": nonce, "ciphertext": ciphertext});
        }
    }
    Ok(v)
}

/// A stored destination as the dump writer needs it (the secret decrypted; never returned by
/// the API, never logged).
pub fn open_destination(v: &Value) -> Result<Value> {
    let mut out = v.clone();
    if v["secret"].is_object() {
        let plain = crate::credentials::decrypt(
            v["secret"]["nonce"].as_str().unwrap_or(""),
            v["secret"]["ciphertext"].as_str().unwrap_or(""),
        )?;
        let field = v["secret"]["field"].as_str().unwrap_or("secret_key");
        out[field] = json!(plain);
    }
    if let Some(o) = out.as_object_mut() {
        o.remove("secret");
    }
    Ok(out)
}

/// A destination without anything secret, for showing.
pub fn public_destination(v: &Value) -> Value {
    let mut out = v.clone();
    if let Some(o) = out.as_object_mut() {
        let had = o.remove("secret").is_some();
        o.remove("secret_key");
        o.remove("token");
        if had {
            o.insert("has_secret".into(), json!(true));
        }
    }
    out
}

impl Store {
    /// Every collection of the database: `(name, is_edge)`, sorted, documents before edges.
    pub async fn dump_collections(&self) -> Result<Vec<(String, bool)>> {
        let v = self
            .db
            .db_raw(Method::GET, "/_api/collection?excludeSystem=true", None)
            .await?;
        let mut out: Vec<(String, bool)> = v["result"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|c| {
                let name = c["name"].as_str()?;
                (!name.starts_with('_')).then(|| (name.to_string(), c["type"] == 3))
            })
            .collect();
        out.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
        Ok(out)
    }

    /// Every document of one collection, in key order, as stored (without `_id` and `_rev`,
    /// which the database makes itself).
    pub async fn dump_collection(&self, name: &str) -> Result<Vec<Value>> {
        if !crate::arango::valid_collection(name) {
            return Err(bad(format!("`{name}` is not a collection")));
        }
        self.db
            .aql_raw(
                "FOR d IN @@c SORT d._key RETURN UNSET(d, '_id', '_rev')",
                json!({"@c": name}),
            )
            .await
    }

    /// The bytes of a collection's dump entry.
    pub async fn dump_collection_bytes(&self, name: &str) -> Result<(usize, Vec<u8>)> {
        let docs = self.dump_collection(name).await?;
        let bytes = serde_json::to_vec(&docs).map_err(bad)?;
        Ok((docs.len(), bytes))
    }

    /// The objects a dump holds: everything in the object store but a restore's staging.
    pub async fn dump_objects(&self) -> Result<Vec<kodehub_storage::ObjectInfo>> {
        let all = self.object_storage().list(BUCKET, "").await.map_err(bad)?;
        Ok(all
            .into_iter()
            .filter(|o| !o.key.starts_with(STAGING_PREFIX))
            .collect())
    }

    /// Dump the whole database and the object store to `target` (H-30). The manifest is
    /// written last, so a dump that was cut short is not mistaken for a backup.
    pub async fn dump_hub(&self, target: &DumpTarget) -> Result<DumpManifest> {
        target.prepare().await.map_err(bad)?;
        let mut collections = Vec::new();
        for (name, edge) in self.dump_collections().await? {
            let (count, bytes) = self.dump_collection_bytes(&name).await?;
            let hash = hash_of(&bytes);
            target
                .put(&collection_entry(&name), bytes.into())
                .await
                .map_err(bad)?;
            collections.push(DumpCollection {
                name,
                kind: if edge { "edge" } else { "document" }.into(),
                count,
                hash,
            });
        }
        let storage = self.object_storage();
        let mut objects = Vec::new();
        for o in self.dump_objects().await? {
            // an object deleted since the listing is simply not in the dump
            let Some(data) = storage.get(BUCKET, &o.key).await.map_err(bad)? else {
                continue;
            };
            objects.push(DumpObject {
                bucket: BUCKET.into(),
                key: o.key.clone(),
                size: data.len() as u64,
                hash: hash_of(&data),
            });
            target
                .put(&object_entry(BUCKET, &o.key), data)
                .await
                .map_err(bad)?;
        }
        let manifest = DumpManifest {
            format: FORMAT.into(),
            at: now_iso(),
            source: self.db.cfg.database.clone(),
            collections,
            objects,
        };
        target.write_manifest(&manifest).await.map_err(bad)?;
        Ok(manifest)
    }

    /// Why this hub is not empty, or `None` when it is. Empty means what a hub is right after
    /// it was installed: no design and no code in any project (a new hub makes its first,
    /// blank project by itself), no work, no test results, nothing in the object store, and no
    /// user other than `caller` (the person who signed up on the fresh hub to run the restore).
    pub async fn hub_not_empty(&self, caller: Option<&str>) -> Result<Option<String>> {
        const CONTENT: &[(&str, &str)] = &[
            ("contexts", "context(s)"),
            ("containers", "container(s)"),
            ("components", "component(s)"),
            ("code", "code node(s)"),
            ("tests", "test(s)"),
            ("requirements", "requirement(s)"),
            ("use_cases", "use case(s)"),
            ("work_items", "work item(s)"),
            ("test_logs", "test result(s)"),
            ("builds", "build(s)"),
            ("deployments", "deployment(s)"),
        ];
        let n = |v: &[Value]| v.first().and_then(Value::as_u64).unwrap_or(0);
        for (coll, what) in CONTENT {
            let count = n(&self
                .db
                .aql_raw("RETURN LENGTH(@@c)", json!({"@c": coll}))
                .await?);
            if count > 0 {
                return Ok(Some(format!("it holds {count} {what}")));
            }
        }
        let others = n(&self
            .db
            .aql_raw(
                "RETURN LENGTH(FOR u IN users FILTER u._key != @me RETURN 1)",
                json!({"me": caller.unwrap_or("")}),
            )
            .await?);
        if others > 0 {
            return Ok(Some(format!(
                "it holds {others} user account(s) besides yours"
            )));
        }
        let objects = self.dump_objects().await?.len();
        if objects > 0 {
            return Ok(Some(format!("its object store holds {objects} object(s)")));
        }
        Ok(None)
    }

    /// Replace one collection's content with `docs`, exactly as given.
    async fn restore_collection(&self, name: &str, edge: bool, docs: &[Value]) -> Result<()> {
        if !crate::arango::valid_collection(name) {
            return Err(bad(format!("`{name}` is not a collection name")));
        }
        match self
            .db
            .db_raw(
                Method::POST,
                "/_api/collection",
                Some(&json!({"name": name, "type": if edge { 3 } else { 2 }})),
            )
            .await
        {
            Ok(_) | Err(StoreError::Arango { num: 1207, .. }) => {}
            Err(e) => return Err(e),
        }
        self.db
            .db_raw(
                Method::PUT,
                &format!("/_api/collection/{name}/truncate"),
                None,
            )
            .await?;
        for chunk in docs.chunks(500) {
            let res = self
                .db
                .db_raw_unchecked(
                    Method::POST,
                    &format!("/_api/document/{name}?overwriteMode=replace"),
                    Some(&Value::Array(chunk.to_vec())),
                )
                .await?;
            if let Some(e) = res
                .as_array()
                .and_then(|a| a.iter().find(|r| r["error"] == true))
            {
                return Err(bad(format!(
                    "`{name}` refused a document: {}",
                    e["errorMessage"].as_str().unwrap_or("?")
                )));
            }
        }
        Ok(())
    }

    /// Load a dump into this hub (H-30). The hub must be empty (`hub_not_empty`); every entry
    /// is checked against the manifest before anything is replaced. Afterwards the database
    /// holds exactly the dump's documents and the object store its objects, so every session
    /// and token of the fresh hub, the caller's included, is gone: sign in with an account
    /// from the backup.
    pub async fn restore_hub(&self, target: &DumpTarget, caller: Option<&str>) -> Result<Value> {
        let manifest = target.read_manifest().await.map_err(bad)?;
        if let Some(why) = self.hub_not_empty(caller).await? {
            return Err(StoreError::Conflict(format!(
                "a backup is restored only into an empty hub, and this one is not: {why}"
            )));
        }
        // read and verify everything first: a damaged dump changes nothing
        let mut loaded: Vec<(&DumpCollection, Vec<Value>)> = Vec::new();
        for c in &manifest.collections {
            let b = target
                .need_verified(&collection_entry(&c.name), &c.hash)
                .await
                .map_err(bad)?;
            let docs: Vec<Value> = serde_json::from_slice(&b).map_err(bad)?;
            if docs.len() != c.count {
                return Err(bad(format!(
                    "`{}` holds {} documents, the manifest says {}",
                    c.name,
                    docs.len(),
                    c.count
                )));
            }
            loaded.push((c, docs));
        }
        let storage = self.object_storage();
        for o in &manifest.objects {
            let data: Bytes = target
                .need_verified(&object_entry(&o.bucket, &o.key), &o.hash)
                .await
                .map_err(bad)?;
            storage.put(&o.bucket, &o.key, data).await.map_err(bad)?;
        }
        // collections the fresh hub has and the dump does not are emptied too: the result is
        // the dump, nothing more
        let in_dump: std::collections::BTreeSet<&str> = manifest
            .collections
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        for (name, edge) in self.dump_collections().await? {
            if !in_dump.contains(name.as_str()) {
                self.restore_collection(&name, edge, &[]).await?;
            }
        }
        // documents, then edges
        loaded.sort_by_key(|(c, _)| c.kind == "edge");
        let mut documents = 0usize;
        for (c, docs) in &loaded {
            self.restore_collection(&c.name, c.kind == "edge", docs)
                .await?;
            documents += docs.len();
        }
        self.trees.lock().unwrap().clear();
        // the fresh hub's own first project is gone: work from one the backup holds
        // (chosen without writing: the database stays exactly the dump)
        let pick = self
            .db
            .aql_raw(
                "LET active = DOCUMENT('meta/active').project
                 FOR p IN projects SORT p._key == active DESC, p.last_opened_at DESC LIMIT 1
                   RETURN p._key",
                json!({}),
            )
            .await?;
        self.db
            .set_project(pick.first().and_then(Value::as_str).map(str::to_string));
        Ok(json!({
            "restored": true, "backup_at": manifest.at, "source": manifest.source,
            "collections": manifest.collections.len(), "documents": documents,
            "objects": manifest.objects.len(),
        }))
    }

    /// The `backup_destination` in force (an app-level setting), with its secret sealed.
    pub async fn backup_destination(&self) -> Result<Value> {
        Ok(self
            .scope_settings("app")
            .await?
            .remove("backup_destination")
            .unwrap_or_else(|| json!({"kind": "storage"})))
    }

    /// Run a scheduled or requested backup of the whole hub to the stored destination: each
    /// run gets its own folder (`hub-<time>`). `None` when the destination is `storage`
    /// (per-project graph dumps into the object store, the earlier behaviour).
    pub async fn backup_hub_to_destination(&self) -> Result<Option<Value>> {
        let dest = self.backup_destination().await?;
        if dest["kind"] == "storage" || dest["kind"].is_null() {
            return Ok(None);
        }
        let root = DumpTarget::from_value(&open_destination(&dest)?).map_err(bad)?;
        let name = format!("hub-{}", now_iso().replace([':', '.'], "-"));
        let target = root.child(&name);
        let m = self.dump_hub(&target).await?;
        let at = m.at.clone();
        // remembered so a second project's schedule firing a moment later does not dump again
        self.db
            .db_raw_unchecked(
                Method::POST,
                &format!(
                    "/_api/document/{}?overwriteMode=replace",
                    crate::schema::META
                ),
                Some(
                    &json!({"_key": "hub_backup", "at": at, "where": target.describe(),
                             "collections": m.collections.len(), "objects": m.objects.len()}),
                ),
            )
            .await?;
        Ok(Some(json!({
            "hub": true, "where": target.describe(), "at": at,
            "collections": m.collections.len(),
            "documents": m.collections.iter().map(|c| c.count).sum::<usize>(),
            "objects": m.objects.len(),
        })))
    }

    /// The scheduled form: skipped when a whole-hub backup was written less than `minutes`
    /// ago (every project's schedule fires, one backup serves them all).
    pub async fn backup_hub_if_due(&self, minutes: i64) -> Result<Option<Value>> {
        let recent = self
            .last_hub_backup()
            .await?
            .and_then(|b| b["at"].as_str().map(str::to_string))
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(&at).ok())
            .is_some_and(|at| {
                chrono::Utc::now().signed_duration_since(at) < chrono::Duration::minutes(minutes)
            });
        if recent {
            return Ok(None);
        }
        self.backup_hub_to_destination().await
    }

    /// The last whole-hub backup this hub wrote: `{at, where, …}`.
    pub async fn last_hub_backup(&self) -> Result<Option<Value>> {
        self.g_get(crate::schema::META, "hub_backup").await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_destination_is_checked_sealed_and_shown_without_its_secret() {
        let _home = crate::credentials::TEST_KEY_HOME
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        std::env::set_var(
            "KODEHUB_HOME",
            std::env::temp_dir().join(format!("kh-dump-{}", uuid::Uuid::new_v4().simple())),
        );
        assert!(check_destination(&json!({"kind": "storage"})).is_ok());
        assert!(
            check_destination(&json!({"kind": "folder", "path": "/var/backups/kodehub"})).is_ok()
        );
        assert!(check_destination(&json!({"kind": "folder", "path": "relative"})).is_err());
        assert!(check_destination(&json!({"kind": "tape"})).is_err());
        let s3 = json!({"kind": "s3", "endpoint": "https://s3.example.com", "bucket": "b",
                        "access_key": "AK", "secret_key": "very-secret"});
        assert!(check_destination(&s3).is_ok());
        assert!(
            check_destination(&json!({"kind": "s3", "endpoint": "https://s3", "bucket": "b"}))
                .is_err()
        );
        assert!(check_destination(
            &json!({"kind": "s3", "endpoint": "s3.example.com", "bucket": "b",
                                          "access_key": "a", "secret_key": "b"})
        )
        .is_err());
        let sealed = seal_destination(s3.clone()).unwrap();
        assert!(!sealed.to_string().contains("very-secret"), "{sealed}");
        assert!(
            check_destination(&sealed).is_ok(),
            "a sealed one is still valid"
        );
        assert_eq!(open_destination(&sealed).unwrap(), s3);
        let shown = public_destination(&sealed);
        assert_eq!(shown["has_secret"], true);
        assert!(shown.get("secret").is_none() && shown.get("secret_key").is_none());
    }
}
