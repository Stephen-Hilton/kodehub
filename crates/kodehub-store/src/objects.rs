//! The object store (build spec A7) and large source bodies (H-3).
//!
//! **Which object store.** The installation keeps objects in one place, chosen in the web
//! application's settings: the storage service's own disk (`local`), the object store deployed
//! in the cluster (`seaweedfs`), or the customer's own S3 bucket (`s3`). The choice is one
//! document in `settings` (scope `system`, key `object_store`); the secret key of an S3 bucket
//! is stored encrypted, like a credential, and never returned. The hub hands the choice to the
//! storage service, which switches while it runs (`kodehub_storage::StoreChoice`).
//!
//! **Large source bodies.** A code or test version whose body is larger than the project's
//! `source_inline_max_bytes` is written with an empty `body` and a `body_ref`
//! (`{hash, location, size}`); the bytes go to the object store under
//! `projects/<project>/sources/<hash>`. Readers get the body back unchanged
//! (`hydrate_source`). The version's `content_hash` covers the body either way, so where the
//! body lives changes no hash, no key and no release.

use kodehub_core::model::now_iso;
use kodehub_storage::{StorageClient, StoreChoice, BUCKET};
use reqwest::Method;
use serde_json::{json, Value};

use crate::identity::Principal;
use crate::settings::SETTINGS;
use crate::{Result, Store, StoreError};

/// Bodies smaller than this always stay in the graph (and the setting cannot go below it).
pub const MIN_OFFLOAD_BYTES: usize = 1024;

const STORES: &[&str] = &["local", "seaweedfs", "s3"];

fn setting_key() -> String {
    blake3::hash(b"system|object_store").to_hex()[..32].to_string()
}

fn storage_err(e: impl std::fmt::Display) -> StoreError {
    StoreError::Invalid(format!("object storage: {e}"))
}

/// The object key of a source body.
pub fn source_key(project: &str, hash: &str) -> String {
    format!("projects/{project}/sources/{hash}")
}

/// The largest image a document may hold.
pub const MAX_IMAGE_BYTES: usize = 1024 * 1024;

/// The object key of a document image.
pub fn image_key(project: &str, name: &str) -> String {
    format!("projects/{project}/doc-images/{name}")
}

/// A stored choice without its secret, for the API and the web application.
pub fn public_choice(v: &Value) -> Value {
    json!({
        "store": v["store"].as_str().unwrap_or("local"),
        "url": v["url"].as_str().unwrap_or(""),
        "bucket": v["bucket"].as_str().unwrap_or(""),
        "region": v["region"].as_str().unwrap_or(""),
        "access_key": v["access_key"].as_str().unwrap_or(""),
        "has_secret": v["secret"].is_object(),
        "set_by": v["set_by"], "set_at": v["set_at"],
    })
}

impl Store {
    /// The client for the object store this hub uses.
    pub fn object_storage(&self) -> StorageClient {
        self.objects.read().expect("object storage").clone()
    }

    /// Use another object store client (the server does at start-up; tests do).
    pub fn set_object_storage(&self, c: StorageClient) {
        *self.objects.write().expect("object storage") = c;
    }

    async fn object_store_doc(&self) -> Result<Value> {
        let rows = self
            .g_aql(
                "FOR s IN @@s FILTER s._key == @k RETURN s.value",
                json!({"@s": SETTINGS, "k": setting_key()}),
            )
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .unwrap_or_else(|| json!({"store": "local"})))
    }

    /// The chosen object store, without its secret.
    pub async fn object_store(&self) -> Result<Value> {
        Ok(public_choice(&self.object_store_doc().await?))
    }

    /// The chosen object store as the storage service needs it (the secret decrypted; never
    /// logged, never returned by the API).
    pub async fn object_store_choice(&self) -> Result<StoreChoice> {
        let v = self.object_store_doc().await?;
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let secret_key = if v["secret"].is_object() {
            crate::credentials::decrypt(
                v["secret"]["nonce"].as_str().unwrap_or(""),
                v["secret"]["ciphertext"].as_str().unwrap_or(""),
            )?
        } else {
            String::new()
        };
        Ok(StoreChoice {
            store: v["store"].as_str().unwrap_or("local").to_string(),
            url: s("url"),
            bucket: s("bucket"),
            region: s("region"),
            access_key: s("access_key"),
            secret_key,
        })
    }

    /// Work out a new choice from what a person entered (`{store, url, bucket, region,
    /// access_key, secret_key}`), without saving it. For an S3 bucket the secret key may be
    /// left out to keep the one already stored for the same access key. Only the system
    /// admin, signed in as a person, may choose.
    pub async fn object_store_draft(&self, by: &Principal, input: &Value) -> Result<StoreChoice> {
        if !(by.is_human() && by.is_admin) {
            return Err(StoreError::Invalid(
                "only the system admin chooses the object store".into(),
            ));
        }
        let store = input["store"].as_str().unwrap_or("");
        if !STORES.contains(&store) {
            return Err(StoreError::Invalid(
                "object store must be `local`, `seaweedfs` or `s3`".into(),
            ));
        }
        if store != "s3" {
            return Ok(StoreChoice {
                store: store.into(),
                ..Default::default()
            });
        }
        let s = |k: &str| input[k].as_str().unwrap_or("").trim().to_string();
        let mut c = StoreChoice {
            store: store.into(),
            url: s("url"),
            bucket: s("bucket"),
            region: s("region"),
            access_key: s("access_key"),
            secret_key: input["secret_key"].as_str().unwrap_or("").to_string(),
        };
        if !(c.url.starts_with("http://") || c.url.starts_with("https://")) {
            return Err(StoreError::Invalid(
                "the endpoint must be an http:// or https:// URL".into(),
            ));
        }
        if c.bucket.is_empty() || c.access_key.is_empty() {
            return Err(StoreError::Invalid(
                "an S3 bucket needs a bucket name and an access key".into(),
            ));
        }
        if c.secret_key.is_empty() {
            let old = self.object_store_choice().await?;
            if old.store == "s3" && old.access_key == c.access_key {
                c.secret_key = old.secret_key;
            }
        }
        if c.secret_key.is_empty() {
            return Err(StoreError::Invalid(
                "an S3 bucket needs its secret key".into(),
            ));
        }
        Ok(c)
    }

    /// Save a choice (after the storage service has accepted it). The secret is encrypted.
    pub async fn save_object_store(&self, by: &Principal, c: &StoreChoice) -> Result<Value> {
        if !(by.is_human() && by.is_admin) {
            return Err(StoreError::Invalid(
                "only the system admin chooses the object store".into(),
            ));
        }
        let mut value = json!({"store": c.store, "set_by": by.id(), "set_at": now_iso()});
        if c.store == "s3" {
            let (nonce, ciphertext) = crate::credentials::encrypt(&c.secret_key)?;
            value["url"] = json!(c.url);
            value["bucket"] = json!(c.bucket);
            value["region"] = json!(c.region);
            value["access_key"] = json!(c.access_key);
            value["secret"] = json!({"nonce": nonce, "ciphertext": ciphertext});
        }
        self.db
            .db_raw(
                Method::POST,
                &format!("/_api/document/{SETTINGS}?overwriteMode=replace"),
                Some(
                    &json!({"_key": setting_key(), "scope": "system", "key": "object_store",
                             "value": value, "set_by": by.id(), "set_at": now_iso()}),
                ),
            )
            .await?;
        Ok(public_choice(&value))
    }

    /// Bring the storage service in line with the saved choice (at start-up, and after the
    /// service restarts). Returns true when it had to change something. A hub without a
    /// storage service has nothing to bring in line.
    pub async fn sync_object_store(&self) -> Result<bool> {
        let client = self.object_storage();
        if !client.is_service() {
            return Ok(false);
        }
        let want = self.object_store_choice().await?;
        let live = client.config().await.map_err(storage_err)?;
        if live["fingerprint"] == json!(want.fingerprint()) {
            return Ok(false);
        }
        // never chosen: the service stays as it was deployed
        if want.store == "local" && live["store"] == "deployed" && live["mode"] != "cloud" {
            return Ok(false);
        }
        client.configure(&want).await.map_err(storage_err)?;
        Ok(true)
    }

    // ------------------------------------------------------------- large source bodies (H-3)

    /// Keep an image for the project's documents in object storage (DOC-11). The type is
    /// read from the bytes; the name is the content hash, so the same image is stored once.
    /// Returns the reference a document uses: `![alt](object:<name>)`.
    pub async fn put_document_image(&self, bytes: Vec<u8>) -> Result<Value> {
        use kodehub_core::markdown::{sniff_image, IMAGE_ROUTE, OBJECT_SCHEME};
        if bytes.is_empty() {
            return Err(StoreError::Invalid("the image is empty".into()));
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(StoreError::Invalid(format!(
                "the image is {} bytes; a document image is at most {MAX_IMAGE_BYTES} bytes",
                bytes.len()
            )));
        }
        let Some((ext, media)) = sniff_image(&bytes) else {
            return Err(StoreError::Invalid(
                "not an image a document can hold: PNG, JPEG, GIF or WebP".into(),
            ));
        };
        let project = self.db.require_project()?;
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let name = format!("{hash}.{ext}");
        let key = image_key(&project, &name);
        let size = bytes.len();
        self.object_storage()
            .put(BUCKET, &key, bytes)
            .await
            .map_err(storage_err)?;
        Ok(json!({
            "name": name, "ref": format!("{OBJECT_SCHEME}{name}"),
            "markdown": format!("![image]({OBJECT_SCHEME}{name})"),
            "url": format!("{IMAGE_ROUTE}{name}"),
            "content_type": media, "size": size, "hash": hash,
            "location": format!("{BUCKET}/{key}"),
        }))
    }

    /// The bytes and media type of a document image of the open project.
    pub async fn document_image(&self, name: &str) -> Result<(Vec<u8>, &'static str)> {
        use kodehub_core::markdown::{valid_image_name, IMAGE_TYPES};
        if !valid_image_name(name) {
            return Err(StoreError::NotFound(format!("image {name}")));
        }
        let project = self.db.require_project()?;
        let bytes = self
            .object_storage()
            .get(BUCKET, &image_key(&project, name))
            .await
            .map_err(storage_err)?
            .ok_or_else(|| StoreError::NotFound(format!("image {name}")))?;
        let (hash, ext) = name.split_once('.').unwrap_or_default();
        if blake3::hash(&bytes).to_hex().as_str() != hash {
            return Err(storage_err(format!("image {name} does not match its hash")));
        }
        let media = IMAGE_TYPES
            .iter()
            .find(|(e, _)| *e == ext)
            .map(|(_, m)| *m)
            .unwrap_or("application/octet-stream");
        Ok((bytes.to_vec(), media))
    }

    /// Move a version document's body to the object store when it is larger than the
    /// project's `source_inline_max_bytes`: the document keeps `body: ""` and
    /// `body_ref: {hash, location, size}`.
    pub async fn offload_source(&self, doc: &mut Value) -> Result<()> {
        let Some(body) = doc["body"].as_str() else {
            return Ok(());
        };
        if body.len() < MIN_OFFLOAD_BYTES || doc["body_ref"].is_object() {
            return Ok(());
        }
        let project = self.db.require_project()?;
        let limit = self
            .setting(&project, "source_inline_max_bytes")
            .await?
            .as_u64()
            .unwrap_or(0) as usize;
        if limit == 0 || body.len() <= limit {
            return Ok(());
        }
        let hash = blake3::hash(body.as_bytes()).to_hex().to_string();
        let key = source_key(&project, &hash);
        let client = self.object_storage();
        client
            .put(BUCKET, &key, body.as_bytes().to_vec())
            .await
            .map_err(storage_err)?;
        doc["body_ref"] = json!({"hash": hash, "location": format!("{BUCKET}/{key}"),
                                 "size": body.len()});
        doc["body"] = json!("");
        Ok(())
    }

    /// Put a body kept in the object store back into a version document (or a proposal's
    /// entry), unchanged: the bytes are checked against the stored hash.
    pub async fn hydrate_source(&self, doc: &mut Value) -> Result<()> {
        if !doc["body_ref"].is_object() || !doc["body"].as_str().unwrap_or("").is_empty() {
            return Ok(());
        }
        let hash = doc["body_ref"]["hash"].as_str().unwrap_or("").to_string();
        let location = doc["body_ref"]["location"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let Some((bucket, key)) = location.split_once('/') else {
            return Err(storage_err(format!("bad source location `{location}`")));
        };
        let bytes = self
            .object_storage()
            .get(bucket, key)
            .await
            .map_err(storage_err)?
            .ok_or_else(|| StoreError::NotFound(format!("source body {location}")))?;
        if blake3::hash(&bytes).to_hex().as_str() != hash {
            return Err(storage_err(format!(
                "source body {location} does not match its hash"
            )));
        }
        let text = String::from_utf8(bytes.to_vec())
            .map_err(|_| storage_err(format!("source body {location} is not text")))?;
        doc["body"] = json!(text);
        Ok(())
    }

    /// `hydrate_source` for a list of documents.
    pub async fn hydrate_sources(&self, docs: &mut [Value]) -> Result<()> {
        for d in docs.iter_mut() {
            self.hydrate_source(d).await?;
        }
        Ok(())
    }
}

/// Empty the inline body of an entry whose body is in the object store (before it is written
/// back to the graph).
pub fn strip_offloaded(entry: &mut Value) {
    if entry["body_ref"].is_object() {
        entry["body"] = json!("");
    }
}
