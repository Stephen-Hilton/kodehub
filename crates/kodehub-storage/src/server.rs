//! The storage service's HTTP interface: S3 path-style object operations
//! (`PUT/GET/HEAD/DELETE /<bucket>/<key>`, `GET /<bucket>?list-type=2&prefix=`), plus backup
//! administration (`POST /_backup`, `POST /_restore`, `GET /_backups`). Requests carry a bearer
//! token when one is configured; `/health` is public.
//!
//! Where the bytes live can be changed while the service runs (`GET/PUT /_config`, build spec
//! A7): this service's own disk, the object store configured at start (the one in the cluster,
//! SeaweedFS), or an S3 bucket named in the request. The hub applies the choice made in the web
//! application's settings; nothing is redeployed. Changing it moves no objects: a read that
//! misses in the chosen store falls back to the service's own disk and the store configured at
//! start.

use std::sync::Arc;

use anyhow::Result;
use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::backend::{list_xml, valid_bucket, valid_key, LocalBackend, Upstream};
use crate::backup;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Everything on the cluster's own disks.
    Local,
    /// Straight through to the upstream object store.
    Cloud,
    /// Local, with scheduled per-project backups to the upstream cold tier.
    Hybrid,
}

impl Mode {
    pub fn parse(s: &str) -> Result<Mode> {
        match s {
            "local" => Ok(Mode::Local),
            "cloud" => Ok(Mode::Cloud),
            "hybrid" => Ok(Mode::Hybrid),
            o => anyhow::bail!("storage mode must be local, cloud or hybrid (got `{o}`)"),
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Mode::Local => "local",
            Mode::Cloud => "cloud",
            Mode::Hybrid => "hybrid",
        }
    }
}

/// What is in force right now: the mode, the upstream it uses, and the choice it came from.
#[derive(Clone)]
struct Active {
    mode: Mode,
    upstream: Option<Upstream>,
    /// `local`, `seaweedfs` (the store configured at start), `s3`, or `deployed` (as started).
    store: String,
    /// Identifies the configuration without revealing it (the hub compares it with its setting).
    fingerprint: String,
}

#[derive(Clone)]
pub struct Storage {
    pub local: Option<LocalBackend>,
    /// The upstream configured at start: the object store in this cluster.
    pub preset: Option<Upstream>,
    pub token: Option<Arc<String>>,
    active: Arc<std::sync::RwLock<Active>>,
}

/// An object store chosen at run time (`PUT /_config`).
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
pub struct StoreChoice {
    /// `local` | `seaweedfs` | `s3`
    pub store: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub bucket: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub access_key: String,
    #[serde(default)]
    pub secret_key: String,
}

impl StoreChoice {
    /// A stable id of this choice that does not reveal the secret.
    pub fn fingerprint(&self) -> String {
        let region = if self.region.is_empty() {
            "us-east-1"
        } else {
            &self.region
        };
        let text = match self.store.as_str() {
            "s3" => format!(
                "s3|{}|{}|{region}|{}|{}",
                self.url.trim_end_matches('/'),
                self.bucket,
                self.access_key,
                self.secret_key
            ),
            other => other.to_string(),
        };
        blake3::hash(text.as_bytes()).to_hex()[..32].to_string()
    }
}

impl Storage {
    pub fn new(
        mode: Mode,
        local: Option<LocalBackend>,
        upstream: Option<Upstream>,
        token: Option<String>,
    ) -> Result<Self> {
        match mode {
            Mode::Local if local.is_none() => anyhow::bail!("local mode needs a directory"),
            Mode::Cloud if upstream.is_none() => anyhow::bail!("cloud mode needs an upstream"),
            Mode::Hybrid if local.is_none() || upstream.is_none() => {
                anyhow::bail!("hybrid mode needs a directory and an upstream")
            }
            _ => {}
        }
        Ok(Storage {
            local,
            preset: upstream.clone(),
            token: token.filter(|t| !t.is_empty()).map(Arc::new),
            active: Arc::new(std::sync::RwLock::new(Active {
                mode,
                upstream,
                store: "deployed".into(),
                fingerprint: String::new(),
            })),
        })
    }

    fn active(&self) -> Active {
        self.active.read().expect("storage config").clone()
    }

    /// The mode in force.
    pub fn mode(&self) -> Mode {
        self.active().mode
    }

    /// The upstream in force, if any.
    pub fn upstream(&self) -> Option<Upstream> {
        self.active().upstream
    }

    /// The upstream backups go to: the one in force, else the one configured at start.
    fn cold(&self) -> Option<Upstream> {
        self.active().upstream.or_else(|| self.preset.clone())
    }

    /// The configuration in force, without secrets.
    pub fn config(&self) -> serde_json::Value {
        let a = self.active();
        json!({"service": true, "store": a.store, "mode": a.mode.as_str(),
               "endpoint": a.upstream.as_ref().map(|u| u.endpoint.to_string()),
               "bucket": a.upstream.as_ref().map(|u| u.bucket.clone()),
               "fingerprint": a.fingerprint,
               "choices": {"local": self.local.is_some(), "seaweedfs": self.preset.is_some(), "s3": true}})
    }

    /// Change where objects are stored, now. The new store is reached first (its bucket is
    /// created when missing); when it cannot be, nothing changes.
    pub async fn configure(&self, c: &StoreChoice) -> Result<serde_json::Value> {
        let (mode, upstream) = match c.store.as_str() {
            "local" => {
                if self.local.is_none() {
                    anyhow::bail!("this storage service has no disk of its own");
                }
                (Mode::Local, None)
            }
            "seaweedfs" => match &self.preset {
                Some(u) => (Mode::Cloud, Some(u.clone())),
                None => anyhow::bail!("no object store is deployed in this cluster"),
            },
            "s3" => {
                if c.url.trim().is_empty() || c.bucket.trim().is_empty() {
                    anyhow::bail!("an S3 bucket needs an endpoint URL and a bucket name");
                }
                if c.access_key.is_empty() || c.secret_key.is_empty() {
                    anyhow::bail!("an S3 bucket needs an access key and a secret key");
                }
                if !valid_bucket(&c.bucket) {
                    anyhow::bail!("invalid bucket name");
                }
                let region = if c.region.trim().is_empty() {
                    "us-east-1"
                } else {
                    c.region.trim()
                };
                let up = Upstream::new(
                    c.url.trim(),
                    c.bucket.trim(),
                    crate::UpstreamAuth::SigV4 {
                        access_key: c.access_key.clone(),
                        secret_key: c.secret_key.clone(),
                        region: region.to_string(),
                    },
                )?;
                (Mode::Cloud, Some(up))
            }
            o => anyhow::bail!("object store must be local, seaweedfs or s3 (got `{o}`)"),
        };
        if let Some(u) = &upstream {
            match tokio::time::timeout(std::time::Duration::from_secs(15), u.ensure_bucket()).await
            {
                Ok(Ok(())) => {}
                Ok(Err(e)) => anyhow::bail!("the object store refused: {e}"),
                Err(_) => anyhow::bail!("the object store did not answer at {}", u.endpoint),
            }
        }
        *self.active.write().expect("storage config") = Active {
            mode,
            upstream,
            store: c.store.clone(),
            fingerprint: c.fingerprint(),
        };
        Ok(self.config())
    }

    /// In cloud mode a client bucket becomes a key prefix in the upstream bucket.
    fn up_key(bucket: &str, key: &str) -> String {
        format!("{bucket}/{key}")
    }

    /// The upstream objects are written to (cloud mode), if that is the mode in force.
    fn primary(&self) -> Option<Upstream> {
        let a = self.active();
        (a.mode == Mode::Cloud).then_some(a.upstream).flatten()
    }

    fn disk(&self) -> Result<&LocalBackend> {
        self.local
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("this storage service has no disk of its own"))
    }

    pub async fn put(&self, bucket: &str, key: &str, data: Bytes) -> Result<String> {
        match self.primary() {
            Some(u) => u.put(&Self::up_key(bucket, key), data).await,
            None => self.disk()?.put(bucket, key, data).await,
        }
    }

    /// Read from the store in force; an object written before the store was changed is still
    /// found on the service's own disk or in the store configured at start.
    pub async fn get(&self, bucket: &str, key: &str) -> Result<Option<Bytes>> {
        match self.primary() {
            Some(u) => {
                if let Some(b) = u.get(&Self::up_key(bucket, key)).await? {
                    return Ok(Some(b));
                }
                match &self.local {
                    Some(l) => l.get(bucket, key).await,
                    None => Ok(None),
                }
            }
            None => {
                if let Some(b) = self.disk()?.get(bucket, key).await? {
                    return Ok(Some(b));
                }
                match (self.mode(), &self.preset) {
                    // local mode only: in hybrid mode the upstream holds backups, not objects
                    (Mode::Local, Some(u)) => {
                        Ok(u.get(&Self::up_key(bucket, key)).await.unwrap_or(None))
                    }
                    _ => Ok(None),
                }
            }
        }
    }

    pub async fn delete(&self, bucket: &str, key: &str) -> Result<bool> {
        match self.primary() {
            Some(u) => {
                u.delete(&Self::up_key(bucket, key)).await?;
                if let Some(l) = &self.local {
                    let _ = l.delete(bucket, key).await;
                }
                Ok(true)
            }
            None => self.disk()?.delete(bucket, key).await,
        }
    }

    pub async fn list(&self, bucket: &str, prefix: &str) -> Result<Vec<crate::ObjectInfo>> {
        match self.primary() {
            Some(u) => {
                let p = format!("{bucket}/");
                Ok(u.list(&format!("{p}{prefix}"))
                    .await?
                    .into_iter()
                    .map(|mut o| {
                        o.key = o.key.strip_prefix(&p).unwrap_or(&o.key).to_string();
                        o
                    })
                    .collect())
            }
            None => self.disk()?.list(bucket, prefix).await,
        }
    }

    /// Back up every project (hybrid mode).
    pub async fn backup_all(&self) -> Result<Vec<backup::BackupReport>> {
        let (Some(l), Some(u)) = (&self.local, self.cold()) else {
            anyhow::bail!("backups need a local tier and an upstream (hybrid mode)");
        };
        let mut out = Vec::new();
        for p in backup::projects(l).await? {
            out.push(backup::backup_project(l, &u, &p).await?);
        }
        Ok(out)
    }
}

fn err(status: StatusCode, msg: impl ToString) -> Response {
    (status, Json(json!({"error": msg.to_string()}))).into_response()
}

async fn auth(State(s): State<Storage>, req: Request, next: Next) -> Response {
    if req.uri().path() == "/health" {
        return next.run(req).await;
    }
    if let Some(t) = &s.token {
        let ok = req
            .headers()
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|v| constant_eq(v.trim().as_bytes(), t.as_bytes()));
        if !ok {
            return err(StatusCode::UNAUTHORIZED, "storage token required");
        }
    }
    next.run(req).await
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn health(State(s): State<Storage>) -> Json<serde_json::Value> {
    let a = s.active();
    Json(
        json!({"status": "ok", "mode": a.mode.as_str(), "store": a.store,
                "upstream": a.upstream.as_ref().map(|u| u.endpoint.to_string())}),
    )
}

#[derive(Deserialize)]
struct ListQ {
    #[serde(default)]
    prefix: String,
}

async fn list(
    State(s): State<Storage>,
    Path(bucket): Path<String>,
    Query(q): Query<ListQ>,
) -> Response {
    if !valid_bucket(&bucket) {
        return err(StatusCode::BAD_REQUEST, "invalid bucket");
    }
    match s.list(&bucket, &q.prefix).await {
        Ok(items) => (
            [(axum::http::header::CONTENT_TYPE, "application/xml")],
            list_xml(&bucket, &q.prefix, &items),
        )
            .into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn object(
    State(s): State<Storage>,
    method: Method,
    Path((bucket, key)): Path<(String, String)>,
    _headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !valid_bucket(&bucket) || !valid_key(&key) {
        return err(StatusCode::BAD_REQUEST, "invalid bucket or key");
    }
    let res: Result<Response> = async {
        Ok(match method {
            Method::PUT => {
                let tag = s.put(&bucket, &key, body).await?;
                let mut r = StatusCode::OK.into_response();
                r.headers_mut()
                    .insert("etag", HeaderValue::from_str(&format!("\"{tag}\""))?);
                r
            }
            Method::GET | Method::HEAD => match s.get(&bucket, &key).await? {
                Some(b) => {
                    let tag = crate::backend::etag(&b);
                    let len = b.len();
                    let mut r = if method == Method::HEAD {
                        StatusCode::OK.into_response()
                    } else {
                        b.into_response()
                    };
                    r.headers_mut()
                        .insert("etag", HeaderValue::from_str(&format!("\"{tag}\""))?);
                    r.headers_mut()
                        .insert("x-object-size", HeaderValue::from_str(&len.to_string())?);
                    r
                }
                None => err(StatusCode::NOT_FOUND, "no such key"),
            },
            Method::DELETE => {
                s.delete(&bucket, &key).await?;
                StatusCode::NO_CONTENT.into_response()
            }
            _ => err(StatusCode::METHOD_NOT_ALLOWED, "unsupported method"),
        })
    }
    .await;
    res.unwrap_or_else(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))
}

#[derive(Deserialize)]
struct ProjectQ {
    project: Option<String>,
}

async fn run_backup(State(s): State<Storage>, Query(q): Query<ProjectQ>) -> Response {
    let res = match q.project {
        Some(p) => match (&s.local, s.cold()) {
            (Some(l), Some(u)) => backup::backup_project(l, &u, &p).await.map(|r| vec![r]),
            _ => Err(anyhow::anyhow!("backups need hybrid mode")),
        },
        None => s.backup_all().await,
    };
    match res {
        Ok(r) => Json(json!({"backups": r})).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

async fn run_restore(State(s): State<Storage>, Query(q): Query<ProjectQ>) -> Response {
    let Some(p) = q.project else {
        return err(
            StatusCode::BAD_REQUEST,
            "restore one project at a time: ?project=",
        );
    };
    let (Some(l), Some(u)) = (&s.local, s.cold()) else {
        return err(StatusCode::BAD_REQUEST, "restores need hybrid mode");
    };
    match backup::restore_project(l, &u, &p).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

async fn list_backups(State(s): State<Storage>, Query(q): Query<ProjectQ>) -> Response {
    let Some(u) = s.cold() else {
        return err(StatusCode::BAD_REQUEST, "no upstream configured");
    };
    let Some(p) = q.project else {
        return err(StatusCode::BAD_REQUEST, "?project= is required");
    };
    match backup::bundles(&u, &p).await {
        Ok(v) => Json(json!({"project": p, "bundles": v})).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn get_config(State(s): State<Storage>) -> Json<serde_json::Value> {
    Json(s.config())
}

async fn put_config(State(s): State<Storage>, Json(c): Json<StoreChoice>) -> Response {
    match s.configure(&c).await {
        Ok(v) => {
            tracing::info!("object store is now `{}`", c.store);
            Json(v).into_response()
        }
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

pub fn router(s: Storage) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/_config", get(get_config).put(put_config))
        .route("/_backup", post(run_backup))
        .route("/_restore", post(run_restore))
        .route("/_backups", get(list_backups))
        .route("/{bucket}", get(list))
        .route(
            "/{bucket}/{*key}",
            get(object).put(object).head(object).delete(object),
        )
        .layer(axum::extract::DefaultBodyLimit::max(512 * 1024 * 1024))
        .layer(axum::middleware::from_fn_with_state(s.clone(), auth))
        .with_state(s)
}

/// Run scheduled backups every `hours` (hybrid mode).
pub fn spawn_backups(s: Storage, hours: f64) {
    if s.mode() != Mode::Hybrid || hours <= 0.0 {
        return;
    }
    tokio::spawn(async move {
        let every = std::time::Duration::from_secs_f64(hours * 3600.0);
        loop {
            tokio::time::sleep(every).await;
            match s.backup_all().await {
                Ok(r) => tracing::info!("backup: {} project(s)", r.len()),
                Err(e) => tracing::warn!("backup failed: {e}"),
            }
        }
    });
}
