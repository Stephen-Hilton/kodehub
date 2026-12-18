//! A terminal in its own pod (UI review 4.5 and 16.2, D-177). On Kubernetes every terminal
//! session gets a short-lived pod of the agent image, which has Claude Code and the `kodehub`
//! CLI, with the Kodehub MCP server already registered with Claude Code. The person's shell
//! runs there, never in the orchestrator: the hub's own process, files and credentials are
//! not reachable from it.
//!
//! The pod is given a session of its own for the person (so the CLI and the MCP tools act as
//! them, in the project they opened the terminal in) and, when they keep a subscription token
//! for a project they own, that token for the official `claude` CLI. Both are in a Secret
//! owned by the pod. When the terminal closes, the pod (and with it the Secret) is deleted and
//! the session ended; a pod left behind stops itself after `MAX_SECS`.
//!
//! The browser's socket is bridged to the pod's exec stream (`v4.channel.k8s.io`): channel 0
//! is the keyboard, 1 and 2 the screen, 3 the exit status, 4 a resize.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use futures::{SinkExt, StreamExt};
use kodehub_runner::jobs::Kubernetes;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest};

/// The longest a terminal pod lives (it is deleted earlier, when its terminal closes).
pub const MAX_SECS: i64 = 8 * 3600;

/// What a new terminal pod is given.
pub struct PodPlan {
    pub name: String,
    pub image: String,
    pub pull_policy: String,
    pub server_url: String,
    pub project: Option<String>,
    pub user: String,
    /// The model proxy for this project, when Claude Code signs in with an API key (D-180).
    pub model_base_url: Option<String>,
}

/// The commands the pod runs before it waits: register the Kodehub MCP server with Claude
/// Code (user scope, so it is there in every folder), and say so in the shell's greeting.
const SETUP: &str = r#"mkdir -p "$HOME" && cd "$HOME"
if claude mcp add --scope user kodehub -- kodehub --server "$KODEHUB_SERVER_URL" mcp >/dev/null 2>&1; then
  m="The Kodehub MCP tools are registered with Claude Code: run claude to use them."
else
  m="Claude Code is here; registering the Kodehub MCP tools failed (run: claude mcp add kodehub -- kodehub --server \$KODEHUB_SERVER_URL mcp)."
fi
if [ -n "$CLAUDE_CODE_OAUTH_TOKEN" ]; then
  s="Claude Code is signed in with your subscription."
elif [ -n "$ANTHROPIC_BASE_URL" ]; then
  s="Claude Code uses the API key of this project through Kodehub: the key stays outside this pod."
else
  s="No model credential is set for you or this project: sign in to Claude Code with /login."
fi
printf '%s\n' "echo 'Kodehub terminal: your own pod, deleted when this terminal closes.'" "echo '$m'" "echo '$s'" > "$HOME/.kodehub-greeting"
cat > "$HOME/.bashrc" <<'RC'
PS1='\[\e[36m\]kodehub\[\e[0m\]:\w\$ '
[ -f "$HOME/.kodehub-greeting" ] && . "$HOME/.kodehub-greeting"
RC
cp "$HOME/.bashrc" "$HOME/.profile"
exec sleep MAX"#;

/// The pod's manifest (pure, so a unit test can check it).
pub fn pod_manifest(p: &PodPlan, secret: &str) -> Value {
    let mut env = vec![
        json!({"name": "HOME", "value": "/home/kodehub"}),
        json!({"name": "TERM", "value": "xterm-256color"}),
        json!({"name": "KODEHUB_SERVER_URL", "value": p.server_url}),
        json!({"name": "KODEHUB_HOME", "value": "/home/kodehub/.kode"}),
        json!({"name": "KODEHUB_TOKEN", "valueFrom": {"secretKeyRef": {"name": secret, "key": "KODEHUB_TOKEN"}}}),
        json!({"name": "CLAUDE_CODE_OAUTH_TOKEN", "valueFrom": {"secretKeyRef": {"name": secret, "key": "CLAUDE_CODE_OAUTH_TOKEN", "optional": true}}}),
    ];
    if let Some(pr) = &p.project {
        env.push(json!({"name": "KODEHUB_PROJECT", "value": pr}));
    }
    // an API key is used through the model proxy: Claude Code signs its requests with the
    // pod's own terminal session, which the proxy trades for the key outside the pod (D-180)
    if let Some(u) = &p.model_base_url {
        env.push(json!({"name": "ANTHROPIC_BASE_URL", "value": u}));
        env.push(json!({"name": "ANTHROPIC_AUTH_TOKEN", "valueFrom": {"secretKeyRef": {"name": secret, "key": "KODEHUB_TOKEN"}}}));
    }
    json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {"name": p.name, "labels": {
            "app": "terminal", "kodehub/layer": "terminal",
            "kodehub/user": label_value(&p.user),
        }},
        "spec": {
            "restartPolicy": "Never",
            "activeDeadlineSeconds": MAX_SECS,
            "automountServiceAccountToken": false,
            "terminationGracePeriodSeconds": 2,
            "containers": [{
                "name": "terminal",
                "image": p.image,
                "imagePullPolicy": p.pull_policy,
                "command": ["/bin/sh", "-c", SETUP.replace("MAX", &MAX_SECS.to_string())],
                "env": env,
                "workingDir": "/home/kodehub",
                "volumeMounts": [{"name": "home", "mountPath": "/home/kodehub"}],
                "resources": {
                    "requests": {"cpu": "100m", "memory": "256Mi"},
                    "limits": {"memory": "2Gi"},
                },
            }],
            "volumes": [{"name": "home", "emptyDir": {}}],
        }
    })
}

/// A Kubernetes label value: letters, digits, `-`, `_` and `.`, at most 63.
fn label_value(s: &str) -> String {
    let v: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '-'
            }
        })
        .take(63)
        .collect();
    v.trim_matches(|c: char| !c.is_ascii_alphanumeric())
        .to_string()
}

async fn say(socket: &mut WebSocket, text: &str) -> bool {
    socket
        .send(Message::Text(text.to_string().into()))
        .await
        .is_ok()
}

/// Make the pod and its Secret, wait for it, and bridge the socket to a shell in it. Whatever
/// happens, the pod is deleted and `on_end` runs when the terminal closes.
pub async fn session(
    mut socket: WebSocket,
    k: Arc<Kubernetes>,
    plan: PodPlan,
    secrets: Vec<(String, String)>,
    on_end: impl std::future::Future<Output = ()>,
) {
    let ns = k.namespace.clone();
    let name = plan.name.clone();
    say(&mut socket, "\x1b[2mStarting your terminal pod…\x1b[0m\r\n").await;
    let made = create(&k, &plan, &secrets).await;
    if let Err(e) = &made {
        say(&mut socket, &format!("terminal unavailable: {e}\r\n")).await;
    } else if let Err(e) = wait_running(&k, &name, &mut socket).await {
        say(&mut socket, &format!("terminal unavailable: {e}\r\n")).await;
    } else if let Err(e) = bridge(&mut socket, &k, &name).await {
        say(&mut socket, &format!("\r\nterminal closed: {e}\r\n")).await;
    }
    // the Secret is owned by the pod and goes with it
    let _ = k
        .call(
            reqwest::Method::DELETE,
            &format!("/api/v1/namespaces/{ns}/pods/{name}?gracePeriodSeconds=1"),
            None,
        )
        .await;
    let _ = k
        .call(
            reqwest::Method::DELETE,
            &format!("/api/v1/namespaces/{ns}/secrets/{name}"),
            None,
        )
        .await;
    on_end.await;
}

async fn create(
    k: &Kubernetes,
    plan: &PodPlan,
    secrets: &[(String, String)],
) -> Result<(), String> {
    let ns = &k.namespace;
    let data: serde_json::Map<String, Value> =
        secrets.iter().map(|(a, b)| (a.clone(), json!(b))).collect();
    let pod = k
        .call(
            reqwest::Method::POST,
            &format!("/api/v1/namespaces/{ns}/pods"),
            Some(&pod_manifest(plan, &plan.name)),
        )
        .await
        .map_err(|e| e.to_string())?;
    // the Secret belongs to the pod: deleting the pod deletes it
    let owner = json!([{"apiVersion": "v1", "kind": "Pod", "name": plan.name, "uid": pod["metadata"]["uid"]}]);
    k.call(
        reqwest::Method::POST,
        &format!("/api/v1/namespaces/{ns}/secrets"),
        Some(&json!({
            "apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": plan.name, "labels": {"kodehub/layer": "terminal"}, "ownerReferences": owner},
            "type": "Opaque", "stringData": data,
        })),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

async fn wait_running(k: &Kubernetes, name: &str, socket: &mut WebSocket) -> Result<(), String> {
    let ns = &k.namespace;
    let start = std::time::Instant::now();
    let mut told = false;
    loop {
        let p = k
            .call(
                reqwest::Method::GET,
                &format!("/api/v1/namespaces/{ns}/pods/{name}"),
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
        match p["status"]["phase"].as_str() {
            Some("Running") => {
                // the setup writes the greeting last; give it a moment
                tokio::time::sleep(Duration::from_millis(600)).await;
                return Ok(());
            }
            Some("Failed") | Some("Succeeded") => return Err("the terminal pod stopped".into()),
            _ => {}
        }
        if let Some(w) = p["status"]["containerStatuses"][0]["state"]["waiting"]["reason"].as_str()
        {
            if [
                "ErrImagePull",
                "ImagePullBackOff",
                "InvalidImageName",
                "CreateContainerConfigError",
            ]
            .contains(&w)
            {
                return Err(format!("the terminal pod cannot start: {w}"));
            }
        }
        if !told && start.elapsed() > Duration::from_secs(4) {
            told = true;
            say(socket, "\x1b[2mWaiting for a node to start it…\x1b[0m\r\n").await;
        }
        if start.elapsed() > Duration::from_secs(120) {
            return Err("the terminal pod did not start within two minutes".into());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// The cluster's TLS: its own CA, from the service account.
fn tls() -> Result<Arc<rustls::ClientConfig>, String> {
    use rustls_pki_types::{pem::PemObject, CertificateDer};
    let mut roots = rustls::RootCertStore::empty();
    for c in CertificateDer::pem_file_iter("/var/run/secrets/kubernetes.io/serviceaccount/ca.crt")
        .map_err(|e| format!("cluster CA: {e}"))?
    {
        roots
            .add(c.map_err(|e| format!("cluster CA: {e}"))?)
            .map_err(|e| format!("cluster CA: {e}"))?;
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

async fn bridge(socket: &mut WebSocket, k: &Kubernetes, name: &str) -> Result<(), String> {
    let url = format!(
        "{}/api/v1/namespaces/{}/pods/{name}/exec?container=terminal&stdin=true&stdout=true&stderr=true&tty=true&command=/bin/bash&command=-l",
        k.api.replacen("https://", "wss://", 1),
        k.namespace
    );
    let mut req = url.into_client_request().map_err(|e| e.to_string())?;
    let h = req.headers_mut();
    h.insert(
        "authorization",
        format!("Bearer {}", k.bearer())
            .parse()
            .map_err(|_| "token".to_string())?,
    );
    h.insert(
        "sec-websocket-protocol",
        "v4.channel.k8s.io".parse().expect("a header"),
    );
    let (pod, _) = tokio_tungstenite::connect_async_tls_with_config(
        req,
        None,
        false,
        Some(tokio_tungstenite::Connector::Rustls(tls()?)),
    )
    .await
    .map_err(|e| format!("cannot attach to the terminal pod: {e}"))?;
    let (mut to_pod, mut from_pod) = pod.split();
    loop {
        tokio::select! {
            m = from_pod.next() => match m {
                Some(Ok(tungstenite::Message::Binary(b))) if !b.is_empty() => match b[0] {
                    1 | 2 => {
                        let text = String::from_utf8_lossy(&b[1..]).to_string();
                        if socket.send(Message::Text(text.into())).await.is_err() { break; }
                    }
                    3 => {
                        // the shell ended: its status, then the end of the terminal
                        let st: Value = serde_json::from_slice(&b[1..]).unwrap_or(Value::Null);
                        let msg = if st["status"] == "Success" { "shell exited".to_string() } else { st["message"].as_str().unwrap_or("shell ended").to_string() };
                        say(socket, &format!("\r\n\x1b[2m[{msg}: close and reopen the terminal for a new one]\x1b[0m\r\n")).await;
                        break;
                    }
                    _ => {}
                },
                Some(Ok(tungstenite::Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
            m = socket.recv() => match m {
                Some(Ok(Message::Text(t))) => {
                    let v: Value = serde_json::from_str(&t).unwrap_or(json!({"type": "input", "data": t.to_string()}));
                    let frame = match v["type"].as_str() {
                        Some("resize") => {
                            let size = json!({"Width": v["cols"].as_u64().unwrap_or(100), "Height": v["rows"].as_u64().unwrap_or(24)});
                            let mut f = vec![4u8];
                            f.extend(size.to_string().into_bytes());
                            f
                        }
                        _ => {
                            let mut f = vec![0u8];
                            f.extend(v["data"].as_str().unwrap_or_default().as_bytes());
                            f
                        }
                    };
                    if to_pod.send(tungstenite::Message::Binary(frame.into())).await.is_err() { break; }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            }
        }
    }
    let _ = to_pod.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_pod_is_bounded_labelled_and_given_no_cluster_access() {
        let p = PodPlan {
            name: "kh-term-abc".into(),
            image: "reg/kodehub/hosted-agent:dev".into(),
            pull_policy: "Always".into(),
            server_url: "http://core-gateway:7878".into(),
            project: Some("ui_test".into()),
            user: "Ui.Test@x".into(),
            model_base_url: None,
        };
        let m = pod_manifest(&p, "kh-term-abc");
        let spec = &m["spec"];
        assert_eq!(spec["activeDeadlineSeconds"], json!(MAX_SECS));
        assert_eq!(spec["automountServiceAccountToken"], json!(false));
        assert_eq!(m["metadata"]["labels"]["kodehub/layer"], "terminal");
        assert_eq!(m["metadata"]["labels"]["kodehub/user"], "Ui.Test-x");
        let c = &spec["containers"][0];
        assert_eq!(c["image"], "reg/kodehub/hosted-agent:dev");
        assert_eq!(c["imagePullPolicy"], "Always");
        assert!(c["resources"]["limits"]["memory"].is_string());
        assert!(c["resources"]["requests"]["memory"].is_string());
        let env = c["env"].as_array().unwrap();
        let named = |n: &str| env.iter().find(|e| e["name"] == n).cloned();
        // secrets come from the pod's own Secret, never as plain values
        assert!(named("KODEHUB_TOKEN").unwrap()["value"].is_null());
        assert_eq!(
            named("CLAUDE_CODE_OAUTH_TOKEN").unwrap()["valueFrom"]["secretKeyRef"]["optional"],
            json!(true)
        );
        assert_eq!(named("KODEHUB_PROJECT").unwrap()["value"], "ui_test");
        // never the variable that would bill API credits
        assert!(named(&["ANTHROPIC", "API_KEY"].join("_")).is_none());
        let script = c["command"][2].as_str().unwrap();
        assert!(script.contains("claude mcp add --scope user kodehub"));
        assert!(script.contains(&format!("sleep {MAX_SECS}")));
        assert!(named("ANTHROPIC_BASE_URL").is_none());
    }

    #[test]
    fn with_an_api_key_claude_code_signs_in_through_the_proxy_with_the_terminal_session() {
        let p = PodPlan {
            name: "kh-term-abc".into(),
            image: "kodehub/hosted-agent:dev".into(),
            pull_policy: "IfNotPresent".into(),
            server_url: "http://core-gateway:7878".into(),
            project: Some("ui_test".into()),
            user: "u".into(),
            model_base_url: Some("http://model-proxy:8790/p/ui_test".into()),
        };
        let m = pod_manifest(&p, "kh-term-abc");
        let env = m["spec"]["containers"][0]["env"]
            .as_array()
            .unwrap()
            .clone();
        let named = |n: &str| env.iter().find(|e| e["name"] == n).cloned();
        assert_eq!(
            named("ANTHROPIC_BASE_URL").unwrap()["value"],
            "http://model-proxy:8790/p/ui_test"
        );
        // the pod's own session, not a key: the key never enters the pod
        assert_eq!(
            named("ANTHROPIC_AUTH_TOKEN").unwrap()["valueFrom"]["secretKeyRef"]["key"],
            "KODEHUB_TOKEN"
        );
        assert!(named(&["ANTHROPIC", "API_KEY"].join("_")).is_none());
    }
}
