//! Text embeddings for finding templates by idea, not only by words (UI review 18.5, D-184).
//!
//! By default Kodehub embeds with its own small model, served in the cluster by `core-embedder`
//! (nomic-embed-text v1.5, 768 dimensions, about 113 MB). A project may use another embedding
//! service instead (its `embedding` setting): any service that answers the OpenAI-style
//! `POST /v1/embeddings`, with an API key kept as a credential of provider `embedding`.
//! An embedding model is not a generative model: the hub may call one (the hub never calls an LLM).

use serde_json::{json, Value};

use crate::{Result, Store, StoreError};

/// The model `core-embedder` serves.
pub const LOCAL_MODEL: &str = "nomic-embed-text-v1.5";
pub const LOCAL_DIMENSIONS: usize = 768;
/// The credential provider name an embedding service's API key is kept under.
pub const CREDENTIAL_PROVIDER: &str = "embedding";

/// Where `core-embedder` answers.
pub fn local_url() -> String {
    std::env::var("KODEHUB_EMBEDDER_URL").unwrap_or_else(|_| "http://core-embedder:8080".into())
}

/// What a text is embedded as: models trained with task prefixes embed a query and a document
/// differently.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Query,
    Document,
}

#[derive(Clone, Debug)]
pub struct EmbedConfig {
    /// `local` or `openai_compatible`.
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub dimensions: Option<usize>,
    /// The API key, for a service that needs one (never logged).
    pub key: Option<String>,
}

impl EmbedConfig {
    pub fn local() -> Self {
        EmbedConfig {
            provider: "local".into(),
            base_url: local_url(),
            model: LOCAL_MODEL.into(),
            dimensions: Some(LOCAL_DIMENSIONS),
            key: None,
        }
    }
    /// The name vectors are stored under: vectors of different models are never compared.
    pub fn id(&self) -> String {
        format!("{}:{}", self.provider, self.model)
    }
}

/// Check an `embedding` setting value.
pub fn validate_setting(v: &Value) -> std::result::Result<(), String> {
    let Some(m) = v.as_object() else {
        return Err("must be an object: {provider, …}".into());
    };
    match m.get("provider").and_then(Value::as_str) {
        Some("local") => Ok(()),
        Some("openai_compatible") => {
            let url = m
                .get("base_url")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("base_url must be an http(s) URL".into());
            }
            if m.get("model")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                return Err("model is required".into());
            }
            if let Some(d) = m.get("dimensions") {
                if !d.is_null() && d.as_u64().is_none_or(|d| d == 0 || d > 8192) {
                    return Err("dimensions must be a positive number".into());
                }
            }
            Ok(())
        }
        _ => Err("provider must be local or openai_compatible".into()),
    }
}

fn normalize(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
    v
}

impl Store {
    /// The embedding service a project uses (its `embedding` setting; the local model when unset).
    pub async fn embedding_config(&self, project: &str) -> Result<EmbedConfig> {
        let v = self
            .setting(project, "embedding")
            .await
            .unwrap_or(Value::Null);
        if v["provider"] != "openai_compatible" {
            return Ok(EmbedConfig::local());
        }
        let mut key = None;
        for scope in self.project_scope_chain(project).await? {
            if let Some(s) = self
                .credential_secret_at(&scope, CREDENTIAL_PROVIDER, "api_key")
                .await?
            {
                key = Some(s);
                break;
            }
        }
        Ok(EmbedConfig {
            provider: "openai_compatible".into(),
            base_url: v["base_url"]
                .as_str()
                .unwrap_or_default()
                .trim_end_matches('/')
                .to_string(),
            model: v["model"].as_str().unwrap_or_default().to_string(),
            dimensions: v["dimensions"].as_u64().map(|d| d as usize),
            key,
        })
    }

    /// Embed texts (unit vectors, in order).
    pub async fn embed(
        &self,
        cfg: &EmbedConfig,
        texts: &[String],
        purpose: Purpose,
    ) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        // nomic models were trained with task prefixes
        let input: Vec<String> = if cfg.model.contains("nomic") {
            let p = match purpose {
                Purpose::Query => "search_query: ",
                Purpose::Document => "search_document: ",
            };
            texts.iter().map(|t| format!("{p}{t}")).collect()
        } else {
            texts.to_vec()
        };
        let url = if cfg.base_url.ends_with("/v1") {
            format!("{}/embeddings", cfg.base_url)
        } else {
            format!("{}/v1/embeddings", cfg.base_url)
        };
        let mut body = json!({"input": input, "model": cfg.model});
        if cfg.provider != "local" {
            if let Some(d) = cfg.dimensions {
                body["dimensions"] = json!(d);
            }
        }
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()?;
        let mut req = client.post(&url).json(&body);
        if let Some(k) = &cfg.key {
            req = req.bearer_auth(k);
        }
        let res = req.send().await.map_err(|e| {
            StoreError::Invalid(format!(
                "the embedding service at {} did not answer: {e}",
                cfg.base_url
            ))
        })?;
        let status = res.status();
        let v: Value = res.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(StoreError::Invalid(format!(
                "the embedding service answered {status}: {}",
                v["error"]["message"]
                    .as_str()
                    .or(v["error"].as_str())
                    .unwrap_or("no reason given")
            )));
        }
        let mut rows: Vec<(usize, Vec<f32>)> = v["data"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let at = d["index"].as_u64().map(|x| x as usize).unwrap_or(i);
                let e = d["embedding"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_f64().map(|f| f as f32))
                            .collect()
                    })
                    .unwrap_or_default();
                (at, e)
            })
            .collect();
        rows.sort_by_key(|r| r.0);
        if rows.len() != texts.len() || rows.iter().any(|r| r.1.is_empty()) {
            return Err(StoreError::Invalid(
                "the embedding service gave no vectors".into(),
            ));
        }
        Ok(rows.into_iter().map(|r| normalize(r.1)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_checked() {
        assert!(validate_setting(&json!({"provider": "local"})).is_ok());
        assert!(validate_setting(&json!({"provider": "openai_compatible", "base_url": "https://api.voyageai.com/v1", "model": "voyage-3"})).is_ok());
        assert!(validate_setting(&json!({"provider": "openai_compatible", "model": "x"})).is_err());
        assert!(validate_setting(&json!({"provider": "other"})).is_err());
        assert_eq!(EmbedConfig::local().id(), "local:nomic-embed-text-v1.5");
    }

    #[test]
    fn vectors_are_unit_length() {
        let v = normalize(vec![3.0, 4.0]);
        assert!((v[0] - 0.6).abs() < 1e-6 && (v[1] - 0.8).abs() < 1e-6);
    }
}
