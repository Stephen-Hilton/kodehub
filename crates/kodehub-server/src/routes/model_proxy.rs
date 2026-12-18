//! The model proxy's place in the cluster (D-180). A terminal pod's Claude Code reaches the
//! model through `hosted-model-proxy`, a small service of the hosted-agent image (the hosted
//! layer: the hub itself never reaches a model). Like the agents' containers, the core starts
//! it: the first terminal that needs it makes sure it exists, runs the current image and knows
//! the current secret.

use kodehub_runner::jobs::Kubernetes;
use reqwest::Method;
use serde_json::{json, Value};

/// The service's name (hosted layer, P-1) and port.
pub const NAME: &str = "hosted-model-proxy";
pub const PORT: u16 = 8790;

/// Where terminal pods reach it.
pub fn url(namespace: &str) -> String {
    format!("http://{NAME}.{namespace}.svc:{PORT}")
}

/// The Deployment (pure, so a unit test can check it).
pub fn deployment(k_image: &str, pull_policy: &str, hub: &str, secret_rev: &str) -> Value {
    json!({
        "apiVersion": "apps/v1", "kind": "Deployment",
        "metadata": {"name": NAME, "labels": {"app": NAME, "kodehub/layer": "hosted"}},
        "spec": {
            "replicas": 1,
            "selector": {"matchLabels": {"app": NAME}},
            "template": {
                "metadata": {
                    "labels": {"app": NAME, "kodehub/layer": "hosted"},
                    // a new secret restarts the proxy, which reads it at start
                    "annotations": {"kodehub.dev/secret-rev": secret_rev},
                },
                "spec": {
                    "automountServiceAccountToken": false,
                    "containers": [{
                        "name": "model-proxy",
                        "image": k_image,
                        "imagePullPolicy": pull_policy,
                        "command": ["hosted-agent", "model-proxy"],
                        "env": [
                            {"name": "KODEHUB_HUB_URL", "value": hub},
                            {"name": "KODEHUB_MODEL_PROXY_PORT", "value": PORT.to_string()},
                            {"name": "KODEHUB_MODEL_PROXY_SECRET", "valueFrom": {"secretKeyRef": {"name": NAME, "key": "secret"}}},
                        ],
                        "ports": [{"containerPort": PORT}],
                        "readinessProbe": {"httpGet": {"path": "/healthz", "port": PORT}, "periodSeconds": 5},
                        "resources": {
                            "requests": {"cpu": "20m", "memory": "32Mi"},
                            "limits": {"memory": "256Mi"},
                        },
                    }],
                },
            },
        },
    })
}

fn service() -> Value {
    json!({
        "apiVersion": "v1", "kind": "Service",
        "metadata": {"name": NAME, "labels": {"app": NAME, "kodehub/layer": "hosted"}},
        "spec": {"type": "ClusterIP", "selector": {"app": NAME},
                 "ports": [{"name": "http", "port": PORT, "targetPort": PORT}]},
    })
}

fn missing(e: &kodehub_runner::RunnerError) -> bool {
    e.to_string().contains("404")
}

/// Make sure the proxy runs the current image with the current secret; its address.
pub async fn ensure(k: &Kubernetes, hub: &str) -> anyhow::Result<String> {
    let ns = &k.namespace;
    let secret = kodehub_store::credentials::model_proxy_secret()?;
    let rev = &secret[..12];
    // the secret
    let path = format!("/api/v1/namespaces/{ns}/secrets/{NAME}");
    let want = json!({
        "apiVersion": "v1", "kind": "Secret",
        "metadata": {"name": NAME, "labels": {"app": NAME, "kodehub/layer": "hosted"}},
        "type": "Opaque", "stringData": {"secret": secret},
    });
    match k.call(Method::GET, &path, None).await {
        Ok(cur) => {
            let have = cur["data"]["secret"].as_str().unwrap_or("");
            use base64::Engine;
            let now = base64::engine::general_purpose::STANDARD.encode(&secret);
            if have != now {
                k.call(Method::DELETE, &path, None).await?;
                k.call(
                    Method::POST,
                    &format!("/api/v1/namespaces/{ns}/secrets"),
                    Some(&want),
                )
                .await?;
            }
        }
        Err(e) if missing(&e) => {
            k.call(
                Method::POST,
                &format!("/api/v1/namespaces/{ns}/secrets"),
                Some(&want),
            )
            .await?;
        }
        Err(e) => return Err(e.into()),
    }
    // the deployment: created, or replaced so it runs the current image
    let mut d = deployment(&k.images.agent, &k.images.pull_policy, hub, rev);
    let path = format!("/apis/apps/v1/namespaces/{ns}/deployments/{NAME}");
    match k.call(Method::GET, &path, None).await {
        Ok(cur) => {
            d["metadata"]["resourceVersion"] = cur["metadata"]["resourceVersion"].clone();
            k.call(Method::PUT, &path, Some(&d)).await?;
        }
        Err(e) if missing(&e) => {
            k.call(
                Method::POST,
                &format!("/apis/apps/v1/namespaces/{ns}/deployments"),
                Some(&d),
            )
            .await?;
        }
        Err(e) => return Err(e.into()),
    }
    // the service, once
    let path = format!("/api/v1/namespaces/{ns}/services/{NAME}");
    if let Err(e) = k.call(Method::GET, &path, None).await {
        if !missing(&e) {
            return Err(e.into());
        }
        k.call(
            Method::POST,
            &format!("/api/v1/namespaces/{ns}/services"),
            Some(&service()),
        )
        .await?;
    }
    Ok(url(ns))
}

/// The proxy's address once it has been made sure of in this process (`None` until then, or
/// when that failed: a terminal then signs in by hand).
pub async fn ensured(k: &Kubernetes, hub: &str) -> Option<String> {
    static DONE: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
    match DONE
        .get_or_try_init(|| async { ensure(k, hub).await })
        .await
    {
        Ok(u) => Some(u.clone()),
        Err(e) => {
            tracing::warn!("the model proxy could not be started: {e:#}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proxy_is_a_hosted_workload_with_no_cluster_access() {
        let d = deployment(
            "reg/kodehub/hosted-agent:dev",
            "Always",
            "http://core-gateway:7878",
            "abc",
        );
        assert_eq!(d["metadata"]["name"], "hosted-model-proxy");
        assert_eq!(d["metadata"]["labels"]["kodehub/layer"], "hosted");
        let t = &d["spec"]["template"];
        assert_eq!(t["metadata"]["labels"]["kodehub/layer"], "hosted");
        assert_eq!(t["spec"]["automountServiceAccountToken"], false);
        let c = &t["spec"]["containers"][0];
        assert_eq!(c["image"], "reg/kodehub/hosted-agent:dev");
        assert_eq!(c["command"], json!(["hosted-agent", "model-proxy"]));
        assert!(c["resources"]["limits"]["memory"].is_string());
        let env = c["env"].as_array().unwrap();
        let secret = env
            .iter()
            .find(|e| e["name"] == "KODEHUB_MODEL_PROXY_SECRET")
            .unwrap();
        assert!(secret["value"].is_null(), "the secret comes from a Secret");
        assert_eq!(url("kodehub"), "http://hosted-model-proxy.kodehub.svc:8790");
    }
}
