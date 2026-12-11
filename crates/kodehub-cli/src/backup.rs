//! `kodehub backup` and `kodehub restore` (build spec H-30): the whole hub, its database and
//! its object store, to and from a local folder or any S3-compatible store.
//!
//! The CLI is on the customer's side and holds no database or storage credential of the hub
//! (C-22): it reads the dump from the hub's API and writes it where the person says, and for a
//! restore it reads the dump and sends it to the hub, which loads it only when it is empty.
//! Both are for the installation's administrator, signed in as a person.

use anyhow::{bail, Context, Result};
use kodehub_storage::dump::{
    collection_entry, hash_of, object_entry, DumpCollection, DumpManifest, DumpObject, DumpTarget,
    FORMAT,
};
use serde_json::{json, Value};

use crate::Client;

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Where the dump goes or comes from: a folder path, or `s3://bucket/prefix` with the
/// endpoint given by flag or environment and the keys by environment only (a secret on a
/// command line ends up in the shell's history).
pub fn target(location: &str, endpoint: Option<&str>, region: Option<&str>) -> Result<DumpTarget> {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let endpoint = endpoint
        .map(str::to_string)
        .or_else(|| var("KODEHUB_BACKUP_S3_ENDPOINT"));
    let region = region
        .map(str::to_string)
        .or_else(|| var("KODEHUB_BACKUP_S3_REGION"));
    let location = if location.starts_with("s3://") {
        location.to_string()
    } else {
        // a folder: absolute, so the manifest's place does not depend on where it was run
        std::path::absolute(location)
            .with_context(|| format!("`{location}` is not a path"))?
            .display()
            .to_string()
    };
    DumpTarget::from_location(
        &location,
        endpoint.as_deref(),
        region.as_deref(),
        var("KODEHUB_BACKUP_S3_ACCESS_KEY").as_deref(),
        var("KODEHUB_BACKUP_S3_SECRET_KEY").as_deref(),
    )
}

/// Dump the whole hub to `to`. The manifest is written last, so a dump that was cut short is
/// never mistaken for a backup.
pub async fn backup(c: &Client, to: &DumpTarget) -> Result<DumpManifest> {
    let listing = c.call("GET", "/api/hub/dump", None).await?;
    if listing["format"] != FORMAT {
        bail!(
            "this hub writes `{}` backups and this CLI reads `{FORMAT}`: use the CLI of the hub's version",
            listing["format"].as_str().unwrap_or("?")
        );
    }
    to.prepare().await?;
    if to.get("manifest.json").await?.is_some() {
        bail!(
            "{} already holds a backup: choose an empty place",
            to.describe()
        );
    }
    let mut collections = Vec::new();
    for col in listing["collections"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let name = col["name"].as_str().context("collection name")?.to_string();
        let bytes = c
            .get_bytes(&format!("/api/hub/dump/collections/{}", enc(&name)))
            .await?;
        let docs: Vec<Value> = serde_json::from_slice(&bytes)
            .with_context(|| format!("collection {name} is not a list of documents"))?;
        collections.push(DumpCollection {
            name: name.clone(),
            kind: col["kind"].as_str().unwrap_or("document").to_string(),
            count: docs.len(),
            hash: hash_of(&bytes),
        });
        to.put(&collection_entry(&name), bytes).await?;
    }
    let mut objects = Vec::new();
    for o in listing["objects"].as_array().cloned().unwrap_or_default() {
        let (bucket, key) = (
            o["bucket"].as_str().context("object bucket")?.to_string(),
            o["key"].as_str().context("object key")?.to_string(),
        );
        // an object deleted since the listing is simply not in the dump
        let Some(bytes) = c
            .get_bytes_opt(&format!(
                "/api/hub/dump/object?key={}",
                enc(&key).replace('/', "%2F")
            ))
            .await?
        else {
            continue;
        };
        objects.push(DumpObject {
            bucket: bucket.clone(),
            key: key.clone(),
            size: bytes.len() as u64,
            hash: hash_of(&bytes),
        });
        to.put(&object_entry(&bucket, &key), bytes).await?;
    }
    let manifest = DumpManifest {
        format: FORMAT.into(),
        at: listing["at"].as_str().unwrap_or_default().to_string(),
        source: listing["source"].as_str().unwrap_or_default().to_string(),
        collections,
        objects,
    };
    to.write_manifest(&manifest).await?;
    Ok(manifest)
}

/// Load the dump at `from` into the hub. The hub refuses when it is not empty; the dump is
/// checked against its manifest here before anything is sent, and again by the hub before
/// anything is loaded.
pub async fn restore(c: &Client, from: &DumpTarget) -> Result<Value> {
    let manifest = from.read_manifest().await?;
    // refused here, before a single byte is sent, when the hub is not empty
    let begun = c.call("POST", "/api/hub/restore", Some(&json!({}))).await?;
    let id = begun["restore"].as_str().context("restore id")?.to_string();
    let put = |name: String, bytes| {
        let (c, id) = (c.clone(), id.clone());
        async move {
            c.put_bytes(
                &format!(
                    "/api/hub/restore/{id}/entries?name={}",
                    enc(&name).replace('/', "%2F")
                ),
                bytes,
            )
            .await
        }
    };
    for col in &manifest.collections {
        let name = collection_entry(&col.name);
        let bytes = from.need_verified(&name, &col.hash).await?;
        put(name, bytes).await?;
    }
    for o in &manifest.objects {
        let name = object_entry(&o.bucket, &o.key);
        let bytes = from.need_verified(&name, &o.hash).await?;
        put(name, bytes).await?;
    }
    put(
        "manifest.json".into(),
        serde_json::to_vec_pretty(&manifest)?.into(),
    )
    .await?;
    c.call(
        "POST",
        &format!("/api/hub/restore/{id}/apply"),
        Some(&json!({})),
    )
    .await
}
