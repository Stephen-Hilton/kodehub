//! Where a backup of the whole hub is written and read back from (build spec H-30): a local
//! folder, or an S3-compatible object store.
//!
//! A dump is a set of named entries under one root:
//!
//! ```text
//! manifest.json                 what the dump holds, written last (no manifest = not a dump)
//! db/<collection>.json          every document of one collection, as a JSON array
//! objects/<bucket>/<key>        every object of the object store, byte for byte
//! ```
//!
//! The hub writes dumps itself when a `schedules` node of kind `backup` fires; the CLI writes
//! and reads them on the customer's machine (`kodehub backup`, `kodehub restore`). Both use
//! this module, so the two always agree on the layout.

use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backend::{Upstream, UpstreamAuth};

/// The format name in `manifest.json`.
pub const FORMAT: &str = "kodehub-hub-backup/1";

/// One collection in a dump.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DumpCollection {
    pub name: String,
    /// `document` or `edge`.
    #[serde(rename = "type")]
    pub kind: String,
    pub count: usize,
    /// BLAKE3 of the entry's bytes.
    pub hash: String,
}

/// One object in a dump.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DumpObject {
    pub bucket: String,
    pub key: String,
    pub size: u64,
    /// BLAKE3 of the object's bytes.
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DumpManifest {
    pub format: String,
    pub at: String,
    /// The database the dump was taken from (a name for people; restore ignores it).
    #[serde(default)]
    pub source: String,
    pub collections: Vec<DumpCollection>,
    pub objects: Vec<DumpObject>,
}

pub fn hash_of(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// The entry name of a collection.
pub fn collection_entry(name: &str) -> String {
    format!("db/{name}.json")
}

/// The entry name of an object.
pub fn object_entry(bucket: &str, key: &str) -> String {
    format!("objects/{bucket}/{key}")
}

/// Where a dump lives.
#[derive(Debug, Clone)]
pub enum DumpTarget {
    Folder(PathBuf),
    /// An S3-compatible store (SigV4), or another Kodehub storage service (bearer token).
    /// Entries are keys under `prefix`.
    Store {
        upstream: Upstream,
        prefix: String,
    },
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").trim().to_string()
}

impl DumpTarget {
    /// From a destination document: `{kind: "folder", path}` or `{kind: "s3", endpoint,
    /// bucket, prefix, region, access_key, secret_key}` (`token` instead of the keys for a
    /// Kodehub storage service).
    pub fn from_value(v: &Value) -> Result<Self> {
        match v["kind"].as_str() {
            Some("folder") => {
                let p = text(v, "path");
                if p.is_empty() {
                    bail!("a folder destination names its path");
                }
                Ok(DumpTarget::Folder(p.into()))
            }
            Some("s3") => {
                let (endpoint, bucket) = (text(v, "endpoint"), text(v, "bucket"));
                if endpoint.is_empty() || bucket.is_empty() {
                    bail!("an S3 destination names its endpoint and bucket");
                }
                let token = text(v, "token");
                let auth = if !token.is_empty() {
                    UpstreamAuth::Bearer(token)
                } else {
                    let (access_key, secret_key) = (text(v, "access_key"), text(v, "secret_key"));
                    if access_key.is_empty() || secret_key.is_empty() {
                        bail!("an S3 destination needs an access key and a secret key");
                    }
                    let region = text(v, "region");
                    UpstreamAuth::SigV4 {
                        access_key,
                        secret_key,
                        region: if region.is_empty() {
                            "us-east-1".into()
                        } else {
                            region
                        },
                    }
                };
                Ok(DumpTarget::Store {
                    upstream: Upstream::new(&endpoint, &bucket, auth)?,
                    prefix: text(v, "prefix").trim_matches('/').to_string(),
                })
            }
            other => bail!(
                "a backup destination is a folder or an S3-compatible store (got kind {})",
                other.unwrap_or("nothing")
            ),
        }
    }

    /// From what a person types on the command line: a folder path, or
    /// `s3://<bucket>/<prefix>` with the endpoint and keys given separately.
    pub fn from_location(
        location: &str,
        endpoint: Option<&str>,
        region: Option<&str>,
        access_key: Option<&str>,
        secret_key: Option<&str>,
    ) -> Result<Self> {
        match location.strip_prefix("s3://") {
            None => Self::from_value(&serde_json::json!({"kind": "folder", "path": location})),
            Some(rest) => {
                let (bucket, prefix) = rest.split_once('/').unwrap_or((rest, ""));
                Self::from_value(&serde_json::json!({
                    "kind": "s3", "bucket": bucket, "prefix": prefix,
                    "endpoint": endpoint.context("an s3:// location needs --s3-endpoint (or KODEHUB_BACKUP_S3_ENDPOINT)")?,
                    "region": region.unwrap_or(""),
                    "access_key": access_key.context("an s3:// location needs an access key (KODEHUB_BACKUP_S3_ACCESS_KEY)")?,
                    "secret_key": secret_key.context("an s3:// location needs a secret key (KODEHUB_BACKUP_S3_SECRET_KEY)")?,
                }))
            }
        }
    }

    /// The same place, one level down (each scheduled dump gets its own folder).
    pub fn child(&self, name: &str) -> DumpTarget {
        match self {
            DumpTarget::Folder(p) => DumpTarget::Folder(p.join(name)),
            DumpTarget::Store { upstream, prefix } => DumpTarget::Store {
                upstream: upstream.clone(),
                prefix: if prefix.is_empty() {
                    name.to_string()
                } else {
                    format!("{prefix}/{name}")
                },
            },
        }
    }

    /// Where it is, for people (no secret).
    pub fn describe(&self) -> String {
        match self {
            DumpTarget::Folder(p) => p.display().to_string(),
            DumpTarget::Store { upstream, prefix } => format!(
                "{}/{}/{prefix}",
                upstream.endpoint.as_str().trim_end_matches('/'),
                upstream.bucket
            ),
        }
    }

    fn key(prefix: &str, name: &str) -> String {
        if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        }
    }

    fn check_name(name: &str) -> Result<()> {
        if !crate::backend::valid_key(name) {
            bail!("`{name}` is not a valid entry name");
        }
        Ok(())
    }

    /// Create the place when it can be created (a folder; a bucket that is missing).
    pub async fn prepare(&self) -> Result<()> {
        match self {
            DumpTarget::Folder(p) => {
                tokio::fs::create_dir_all(p)
                    .await
                    .with_context(|| format!("cannot create {}", p.display()))?;
            }
            DumpTarget::Store { upstream, .. } => {
                if matches!(upstream.auth, UpstreamAuth::SigV4 { .. }) {
                    upstream.ensure_bucket().await?;
                }
            }
        }
        Ok(())
    }

    pub async fn put(&self, name: &str, data: Bytes) -> Result<()> {
        Self::check_name(name)?;
        match self {
            DumpTarget::Folder(root) => {
                let p = root.join(name);
                if let Some(d) = p.parent() {
                    tokio::fs::create_dir_all(d).await?;
                }
                tokio::fs::write(&p, &data)
                    .await
                    .with_context(|| format!("cannot write {}", p.display()))?;
            }
            DumpTarget::Store { upstream, prefix } => {
                upstream.put(&Self::key(prefix, name), data).await?;
            }
        }
        Ok(())
    }

    pub async fn get(&self, name: &str) -> Result<Option<Bytes>> {
        Self::check_name(name)?;
        match self {
            DumpTarget::Folder(root) => match tokio::fs::read(root.join(name)).await {
                Ok(b) => Ok(Some(Bytes::from(b))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            },
            DumpTarget::Store { upstream, prefix } => upstream.get(&Self::key(prefix, name)).await,
        }
    }

    /// An entry that must be there.
    pub async fn need(&self, name: &str) -> Result<Bytes> {
        self.get(name)
            .await?
            .ok_or_else(|| anyhow!("the dump at {} has no `{name}`", self.describe()))
    }

    pub async fn write_manifest(&self, m: &DumpManifest) -> Result<()> {
        self.put("manifest.json", serde_json::to_vec_pretty(m)?.into())
            .await
    }

    pub async fn read_manifest(&self) -> Result<DumpManifest> {
        let b = self.get("manifest.json").await?.ok_or_else(|| {
            anyhow!(
                "{} holds no finished Kodehub backup (no manifest.json)",
                self.describe()
            )
        })?;
        let m: DumpManifest = serde_json::from_slice(&b).context("manifest.json")?;
        if m.format != FORMAT {
            bail!(
                "`{}` is not a backup this version reads ({FORMAT})",
                m.format
            );
        }
        Ok(m)
    }

    /// Read an entry and check it against the hash the manifest gives.
    pub async fn need_verified(&self, name: &str, hash: &str) -> Result<Bytes> {
        let b = self.need(name).await?;
        if hash_of(&b) != hash {
            bail!("`{name}` does not match the manifest: the dump is damaged");
        }
        Ok(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn a_folder_holds_entries_and_a_manifest_and_notices_damage() {
        let dir = tempfile::tempdir().unwrap();
        let t = DumpTarget::from_value(&json!({"kind": "folder", "path": dir.path().join("d")}))
            .unwrap();
        t.prepare().await.unwrap();
        // not a dump until the manifest is written
        assert!(t.read_manifest().await.is_err());
        let body = Bytes::from_static(b"[{\"_key\":\"a\"}]");
        t.put(&collection_entry("users"), body.clone())
            .await
            .unwrap();
        t.put(
            &object_entry("kodehub", "projects/p/x.tar"),
            Bytes::from_static(b"tar"),
        )
        .await
        .unwrap();
        let m = DumpManifest {
            format: FORMAT.into(),
            at: "2026-01-01T00:00:00Z".into(),
            source: "kodehub".into(),
            collections: vec![DumpCollection {
                name: "users".into(),
                kind: "document".into(),
                count: 1,
                hash: hash_of(&body),
            }],
            objects: vec![DumpObject {
                bucket: "kodehub".into(),
                key: "projects/p/x.tar".into(),
                size: 3,
                hash: hash_of(b"tar"),
            }],
        };
        t.write_manifest(&m).await.unwrap();
        assert_eq!(t.read_manifest().await.unwrap(), m);
        assert_eq!(
            t.need_verified("db/users.json", &m.collections[0].hash)
                .await
                .unwrap(),
            body
        );
        // a changed entry is noticed
        std::fs::write(dir.path().join("d/db/users.json"), b"[]").unwrap();
        assert!(t
            .need_verified("db/users.json", &m.collections[0].hash)
            .await
            .is_err());
        // an entry cannot leave the dump's root
        assert!(t.put("../outside", Bytes::new()).await.is_err());
        assert!(t.get("db/../../x").await.is_err());
    }

    #[test]
    fn destinations_are_a_folder_or_an_s3_store_and_say_what_is_missing() {
        assert!(DumpTarget::from_value(&json!({"kind": "ftp"})).is_err());
        assert!(DumpTarget::from_value(&json!({"kind": "folder"})).is_err());
        assert!(
            DumpTarget::from_value(&json!({"kind": "s3", "endpoint": "http://s3", "bucket": "b"}))
                .is_err(),
            "no keys"
        );
        let t = DumpTarget::from_location(
            "s3://backups/hub/nightly",
            Some("http://127.0.0.1:8333"),
            None,
            Some("ak"),
            Some("sk"),
        )
        .unwrap();
        assert_eq!(t.describe(), "http://127.0.0.1:8333/backups/hub/nightly");
        assert_eq!(
            t.child("2026").describe(),
            "http://127.0.0.1:8333/backups/hub/nightly/2026"
        );
        assert!(
            DumpTarget::from_location("s3://backups", None, None, Some("a"), Some("b")).is_err()
        );
        let f = DumpTarget::from_location("/tmp/kh-dump", None, None, None, None).unwrap();
        assert_eq!(f.child("x").describe(), "/tmp/kh-dump/x");
    }
}
