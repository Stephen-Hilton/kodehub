//! `kodehub` CLI and MCP server. Both talk to the hub only through its API and MCP service
//! (build spec C-22). The CLI's narrow job (C-23): its configuration, wrapping an agent and
//! sending its heartbeat, file checkout and path mapping, and a small local MCP endpoint.

pub mod agent;
pub mod backup;
pub mod config;
pub mod connect;
pub mod deploy;
pub mod files;
pub mod import;
pub mod layout;
pub mod mcp;
pub mod profile;
pub mod source;
pub mod sync;

use serde_json::Value;

#[derive(Clone)]
pub struct Client {
    pub base: String,
    http: reqwest::Client,
    /// Bearer token (`KODEHUB_TOKEN`): an agent user's personal access token.
    pub token: Option<String>,
    /// Project to work in (`KODEHUB_PROJECT`); the token's default otherwise.
    pub project: Option<String>,
}

impl Client {
    pub fn new(base: &str) -> Self {
        Client {
            base: base.trim_end_matches('/').to_string(),
            http: reqwest::Client::new(),
            token: std::env::var("KODEHUB_TOKEN")
                .ok()
                .filter(|t| !t.is_empty()),
            project: std::env::var("KODEHUB_PROJECT")
                .ok()
                .filter(|t| !t.is_empty()),
        }
    }

    pub fn with_token(mut self, token: Option<String>) -> Self {
        if token.is_some() {
            self.token = token;
        }
        self
    }

    pub async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> anyhow::Result<Value> {
        let m = reqwest::Method::from_bytes(method.as_bytes())?;
        let mut req = self.http.request(m, format!("{}{}", self.base, path));
        if let Some(t) = &self.token {
            req = req.bearer_auth(t);
        }
        if let Some(p) = &self.project {
            req = req.header("x-kodehub-project", p);
        }
        if let Some(b) = body {
            req = req.json(b);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("cannot reach kodehub-server at {}: {e}", self.base))?;
        let status = resp.status();
        let text = resp.text().await?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        if !status.is_success() {
            let msg = v
                .get("error")
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(|| v.to_string());
            anyhow::bail!("{status}: {msg}");
        }
        Ok(v)
    }

    fn raw(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let mut req = self.http.request(method, format!("{}{}", self.base, path));
        if let Some(t) = &self.token {
            req = req.bearer_auth(t);
        }
        if let Some(p) = &self.project {
            req = req.header("x-kodehub-project", p);
        }
        req
    }

    async fn bytes_of(&self, path: &str, resp: reqwest::Response) -> anyhow::Result<bytes::Bytes> {
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"].as_str().map(String::from))
                .unwrap_or(text);
            anyhow::bail!("{path}: {status}: {msg}");
        }
        Ok(resp.bytes().await?)
    }

    /// The raw bytes of a GET (a backup's entries are not JSON objects).
    pub async fn get_bytes(&self, path: &str) -> anyhow::Result<bytes::Bytes> {
        let resp = self
            .raw(reqwest::Method::GET, path)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("cannot reach kodehub-server at {}: {e}", self.base))?;
        self.bytes_of(path, resp).await
    }

    /// As `get_bytes`; `None` when there is nothing at the path.
    pub async fn get_bytes_opt(&self, path: &str) -> anyhow::Result<Option<bytes::Bytes>> {
        let resp = self
            .raw(reqwest::Method::GET, path)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("cannot reach kodehub-server at {}: {e}", self.base))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        self.bytes_of(path, resp).await.map(Some)
    }

    pub async fn put_bytes(&self, path: &str, body: bytes::Bytes) -> anyhow::Result<()> {
        let resp = self
            .raw(reqwest::Method::PUT, path)
            .body(body)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("cannot reach kodehub-server at {}: {e}", self.base))?;
        self.bytes_of(path, resp).await.map(|_| ())
    }

    /// Sign in as a person (the administrator, for backup and restore): the session replaces
    /// the configured credential for this run. The password is never stored.
    pub async fn sign_in(&mut self, user: &str, password: &str) -> anyhow::Result<()> {
        let mut anon = self.clone();
        anon.token = None;
        let v = anon
            .call(
                "POST",
                "/api/auth/login",
                Some(&serde_json::json!({"username": user, "password": password})),
            )
            .await?;
        self.token = Some(
            v["token"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("the hub did not open a session"))?
                .to_string(),
        );
        Ok(())
    }

    /// Invoke a catalog tool by name.
    pub async fn tool(&self, name: &str, args: &Value) -> anyhow::Result<Value> {
        let defs = kodehub_core::tools::catalog();
        let def = defs
            .iter()
            .find(|d| d.name == name)
            .ok_or_else(|| anyhow::anyhow!("unknown tool {name}"))?;
        let (m, p, b) = kodehub_core::tools::to_request(def, args);
        self.call(&m, &p, b.as_ref()).await
    }
}

impl Client {
    /// The client the CLI's configuration describes (build spec C-22, C-25): inside a
    /// cluster the gateway's internal address and the service identity, otherwise the
    /// configured address and token. A flag or the environment overrides either.
    pub fn from_config(flag_url: Option<String>) -> Self {
        let r = config::resolve(flag_url);
        let mut c = Client::new(&r.url);
        c.token = r.token;
        c.project = r.project;
        c
    }
}

pub fn server_url(flag: Option<String>) -> String {
    config::resolve(flag).url
}
