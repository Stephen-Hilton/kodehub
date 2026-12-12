//! Client for the storage service (used by the orchestrator, build and test containers).

use anyhow::{bail, Result};
use bytes::Bytes;

use crate::backend::{parse_list_xml, ObjectInfo};

#[derive(Debug, Clone)]
pub struct StorageClient {
    pub base: String,
    pub token: Option<String>,
    http: reqwest::Client,
    /// `file://<dir>`: talk to a local directory directly (laptop runs without the service).
    local: Option<crate::backend::LocalBackend>,
}

/// The bucket Kodehub keeps project data in.
pub const BUCKET: &str = "kodehub";

/// Object key of a build artifact: `projects/<project>/artifacts/<closure>/<target>.tar`.
pub fn artifact_key(project: &str, closure_hash: &str, target: &str) -> String {
    format!("projects/{project}/artifacts/{closure_hash}/{target}.tar")
}

impl StorageClient {
    pub fn new(base: &str, token: Option<String>) -> Self {
        let local = base
            .strip_prefix("file://")
            .map(|d| crate::backend::LocalBackend { root: d.into() });
        StorageClient {
            base: base.trim_end_matches('/').to_string(),
            token: token.filter(|t| !t.is_empty()),
            http: reqwest::Client::new(),
            local,
        }
    }

    /// `KODEHUB_STORAGE_URL` / `KODEHUB_STORAGE_TOKEN`.
    pub fn from_env() -> Option<Self> {
        let base = std::env::var("KODEHUB_STORAGE_URL")
            .ok()
            .filter(|s| !s.is_empty())?;
        Some(Self::new(
            &base,
            std::env::var("KODEHUB_STORAGE_TOKEN").ok(),
        ))
    }

    /// The configured service, else a local directory under `home` (laptop default).
    pub fn from_env_or_local(home: &std::path::Path) -> Self {
        Self::from_env().unwrap_or_else(|| {
            Self::new(&format!("file://{}", home.join("objects").display()), None)
        })
    }

    fn req(&self, m: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let r = self.http.request(m, format!("{}/{}", self.base, path));
        match &self.token {
            Some(t) => r.bearer_auth(t),
            None => r,
        }
    }

    pub async fn put(&self, bucket: &str, key: &str, data: impl Into<Bytes>) -> Result<String> {
        if let Some(l) = &self.local {
            return l.put(bucket, key, data.into()).await;
        }
        let r = self
            .req(reqwest::Method::PUT, &format!("{bucket}/{key}"))
            .body(data.into())
            .send()
            .await?;
        if !r.status().is_success() {
            bail!(
                "storage PUT {key}: {} {}",
                r.status(),
                r.text().await.unwrap_or_default()
            );
        }
        Ok(r.headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim_matches('"')
            .to_string())
    }

    pub async fn get(&self, bucket: &str, key: &str) -> Result<Option<Bytes>> {
        if let Some(l) = &self.local {
            return l.get(bucket, key).await;
        }
        let r = self
            .req(reqwest::Method::GET, &format!("{bucket}/{key}"))
            .send()
            .await?;
        if r.status().as_u16() == 404 {
            return Ok(None);
        }
        if !r.status().is_success() {
            bail!("storage GET {key}: {}", r.status());
        }
        Ok(Some(r.bytes().await?))
    }

    pub async fn exists(&self, bucket: &str, key: &str) -> Result<bool> {
        if let Some(l) = &self.local {
            return Ok(l.get(bucket, key).await?.is_some());
        }
        let r = self
            .req(reqwest::Method::HEAD, &format!("{bucket}/{key}"))
            .send()
            .await?;
        Ok(r.status().is_success())
    }

    /// The size of a stored object in bytes, or `None` when there is none.
    pub async fn size(&self, bucket: &str, key: &str) -> Result<Option<u64>> {
        if let Some(l) = &self.local {
            return Ok(l.get(bucket, key).await?.map(|b| b.len() as u64));
        }
        let r = self
            .req(reqwest::Method::HEAD, &format!("{bucket}/{key}"))
            .send()
            .await?;
        if !r.status().is_success() {
            return Ok(None);
        }
        let told = r
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|n| *n > 0);
        match told {
            Some(n) => Ok(Some(n)),
            // a store that does not say: read it once
            None => Ok(self.get(bucket, key).await?.map(|b| b.len() as u64)),
        }
    }

    pub async fn delete(&self, bucket: &str, key: &str) -> Result<()> {
        if let Some(l) = &self.local {
            l.delete(bucket, key).await?;
            return Ok(());
        }
        let r = self
            .req(reqwest::Method::DELETE, &format!("{bucket}/{key}"))
            .send()
            .await?;
        if !r.status().is_success() && r.status().as_u16() != 404 {
            bail!("storage DELETE {key}: {}", r.status());
        }
        Ok(())
    }

    pub async fn list(&self, bucket: &str, prefix: &str) -> Result<Vec<ObjectInfo>> {
        if let Some(l) = &self.local {
            return l.list(bucket, prefix).await;
        }
        let r = self
            .req(reqwest::Method::GET, bucket)
            .query(&[("list-type", "2"), ("prefix", prefix)])
            .send()
            .await?;
        if !r.status().is_success() {
            bail!("storage LIST {prefix}: {}", r.status());
        }
        Ok(parse_list_xml(&r.text().await?))
    }

    /// True when this client talks to a storage service (not a local directory).
    pub fn is_service(&self) -> bool {
        self.local.is_none()
    }

    /// Where the service keeps objects right now (`GET /_config`, no secrets). A local
    /// directory has one answer.
    pub async fn config(&self) -> Result<serde_json::Value> {
        if self.local.is_some() {
            return Ok(
                serde_json::json!({"service": false, "store": "local", "mode": "local",
                "choices": {"local": true, "seaweedfs": false, "s3": false}}),
            );
        }
        let r = self.req(reqwest::Method::GET, "_config").send().await?;
        if !r.status().is_success() {
            bail!("storage config: {}", r.status());
        }
        Ok(r.json().await?)
    }

    /// Change where the service keeps objects (`PUT /_config`). Takes effect at once; an
    /// unreachable store is refused and nothing changes.
    pub async fn configure(&self, choice: &crate::StoreChoice) -> Result<serde_json::Value> {
        if self.local.is_some() {
            if choice.store == "local" {
                return self.config().await;
            }
            bail!("this hub runs without a storage service, so objects stay on its own disk");
        }
        let r = self
            .req(reqwest::Method::PUT, "_config")
            .json(choice)
            .send()
            .await?;
        let ok = r.status().is_success();
        let v: serde_json::Value = r.json().await.unwrap_or(serde_json::Value::Null);
        if !ok {
            bail!(
                "{}",
                v["error"].as_str().unwrap_or("the storage service refused")
            );
        }
        Ok(v)
    }

    pub async fn admin(
        &self,
        method: reqwest::Method,
        path: &str,
        project: Option<&str>,
    ) -> Result<serde_json::Value> {
        let mut r = self.req(method, path);
        if let Some(p) = project {
            r = r.query(&[("project", p)]);
        }
        let r = r.send().await?;
        let ok = r.status().is_success();
        let v: serde_json::Value = r.json().await.unwrap_or(serde_json::Value::Null);
        if !ok {
            bail!("storage {path}: {v}");
        }
        Ok(v)
    }
}
