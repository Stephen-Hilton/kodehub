//! Delivery (build spec F-6, F-7): everything of a release handed back to the customer as one
//! archive to download. It holds the release record, a manifest, the project as files (the
//! same layout the Git sync writes), and every built artifact of the release that is kept in
//! object storage, by its `closure_hash`.

use kodehub_storage::BUCKET;
use serde_json::{json, Value};

use crate::{Result, Store, StoreError};

/// The archive of one release: its file name, its manifest and its bytes (a tar file).
pub struct ReleaseArchive {
    pub file_name: String,
    pub manifest: Value,
    pub bytes: Vec<u8>,
}

fn safe(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    s.trim_matches('-').to_string()
}

fn add(tb: &mut tar::Builder<Vec<u8>>, path: &str, data: &[u8]) -> Result<()> {
    let bad = |e: std::io::Error| StoreError::Invalid(format!("release archive: {path}: {e}"));
    // paths come from the graph: never absolute, never climbing out of the archive
    if path.starts_with('/') || path.split('/').any(|p| p == ".." || p.is_empty()) {
        return Err(StoreError::Invalid(format!(
            "release archive: unsafe path `{path}`"
        )));
    }
    let mut h = tar::Header::new_gnu();
    h.set_size(data.len() as u64);
    h.set_mode(0o644);
    h.set_mtime(0);
    h.set_cksum();
    tb.append_data(&mut h, path, data).map_err(bad)
}

impl Store {
    /// Build the archive of a release (any release of the active project).
    pub async fn release_archive(&self, release: &str) -> Result<ReleaseArchive> {
        let rid = self.resolve_release(release).await?;
        let rel = self.get_release(&rid).await?;
        let export = self
            .sync_export(Some(&rid), &Default::default(), None)
            .await?;
        let label = rel["label"].as_str().unwrap_or("release").to_string();
        let root = format!(
            "{}-{}",
            safe(export["project"].as_str().unwrap_or("project")),
            safe(&label)
        );
        let mut tb = tar::Builder::new(Vec::new());
        let mut sources = Vec::new();
        // an imported project is its repository; one whose changes cannot all be written into
        // the repository's files is delivered in Kodehub's own layout
        let repository = self
            .source_tree(Some(&rid))
            .await?
            .filter(|t| t.problems.is_empty());
        if let Some(t) = &repository {
            t.write_tar(&mut tb, &format!("{root}/source/"))?;
            sources.extend(t.files.iter().map(
                |f| json!({"path": f.path, "hash": blake3::hash(&f.bytes).to_hex().to_string()}),
            ));
        }
        let laid_out = match &repository {
            Some(_) => Vec::new(),
            None => export["files"].as_array().cloned().unwrap_or_default(),
        };
        for f in laid_out {
            let (Some(path), Some(content)) = (f["path"].as_str(), f["content"].as_str()) else {
                continue;
            };
            add(
                &mut tb,
                &format!("{root}/source/{path}"),
                content.as_bytes(),
            )?;
            sources.push(json!({"path": path, "node": f["node"], "hash": f["hash"]}));
        }
        let storage = self.object_storage();
        let mut artifacts = Vec::new();
        for b in self.release_builds(&rid).await? {
            let mut entry = json!({
                "closure_hash": b["closure_hash"], "target": b["target"], "platform": b["platform"],
                "status": b["status"], "built_at": b["built_at"],
            });
            // an artifact kept in object storage is in the archive; a build that exists
            // only in a build container's cache is listed, and can be built again by hash
            let stored = match b["storage_key"].as_str() {
                Some(key) if b["status"] == "ok" => storage
                    .get(BUCKET, key)
                    .await
                    .map_err(|e| StoreError::Invalid(format!("release archive: {key}: {e}")))?,
                _ => None,
            };
            match stored {
                Some(bytes) => {
                    let name = format!(
                        "artifacts/{}-{}{}.tar",
                        safe(b["target"].as_str().unwrap_or("build")),
                        safe(b["closure_hash"].as_str().unwrap_or("unknown")),
                        b["platform"]
                            .as_str()
                            .map(|p| format!("-{}", safe(p)))
                            .unwrap_or_default()
                    );
                    add(&mut tb, &format!("{root}/{name}"), &bytes)?;
                    entry["file"] = json!(name);
                    entry["bytes"] = json!(bytes.len());
                    entry["included"] = json!(true);
                }
                None => entry["included"] = json!(false),
            }
            artifacts.push(entry);
        }
        let manifest = json!({
            "project": export["project"], "project_name": export["project_name"],
            "release": {"key": rel["_key"], "label": label, "state": rel["state"],
                        "root_hash": rel["root_hash"], "finished": rel["state"] != "open"},
            "as_of": export["as_of"],
            "source": sources, "artifacts": artifacts,
        });
        let pretty = |v: &Value| serde_json::to_vec_pretty(v).unwrap_or_default();
        let mut public = rel.clone();
        if let Some(o) = public.as_object_mut() {
            o.retain(|k, _| !k.starts_with('_') || k == "_key");
        }
        add(&mut tb, &format!("{root}/release.json"), &pretty(&public))?;
        add(
            &mut tb,
            &format!("{root}/manifest.json"),
            &pretty(&manifest),
        )?;
        let bytes = tb
            .into_inner()
            .map_err(|e| StoreError::Invalid(format!("release archive: {e}")))?;
        Ok(ReleaseArchive {
            file_name: format!("{root}.tar"),
            manifest,
            bytes,
        })
    }
}
