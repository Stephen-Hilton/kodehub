//! `kodehub` CLI and MCP server. Both talk to the hub only through its API and MCP service
//! (build spec C-22). The CLI's narrow job (C-23): its configuration, wrapping an agent and
//! sending its heartbeat, file checkout and path mapping, and a small local MCP endpoint.

pub mod agent;
pub mod config;
pub mod files;
pub mod mcp;
pub mod profile;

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
