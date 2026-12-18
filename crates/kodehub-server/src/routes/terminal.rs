//! Embedded terminal (doc 05): a PTY on the server bridged to xterm.js over a WebSocket.
//! Client → server: `{"type":"input","data":"..."}` / `{"type":"resize","cols":N,"rows":N}`.
//! Server → client: raw terminal output as text frames.

use std::io::{Read, Write};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use axum::Json;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use serde_json::{json, Value};

use crate::error::ApiResult;
use crate::AppState;

/// The command that registers Kodehub's MCP server with Claude Code.
pub async fn mcp_command(State(s): State<AppState>) -> ApiResult<Value> {
    // a terminal pod has it registered already (D-177): show where, and change nothing
    if pod_runtime().is_some() {
        return Ok(Json(
            json!({"command": "claude mcp list", "registered": true}),
        ));
    }
    let bin = crate::kodehub_cli_bin();
    let url = s
        .engine
        .as_ref()
        .map(|e| e.server_url.clone())
        .unwrap_or_else(|| "http://127.0.0.1:7878".into());
    let cmd = format!(
        "claude mcp add kodehub --scope local -- {} --server {} mcp",
        bin.display(),
        url
    );
    Ok(Json(json!({"command": cmd})))
}

/// Header the model proxy proves itself with (D-180).
pub const MODEL_PROXY_HEADER: &str = "x-kodehub-model-proxy";

/// The project's API key, for the model proxy only (D-180). Claude Code in a terminal pod
/// signs its model requests with the pod's terminal session; the proxy, which runs apart from
/// the hub and from the pod, asks here for the key and sends the request on with it. Both must
/// be shown: the proxy's own secret (which no pod has) and a live terminal session, so the key
/// never reaches the pod, and closing the terminal ends its use.
pub async fn model_key(
    State(s): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::Extension(p): axum::Extension<crate::auth::ProjectCtx>,
    axum::Extension(who): axum::Extension<kodehub_store::Principal>,
) -> ApiResult<Value> {
    use crate::error::ApiError;
    let want = kodehub_store::credentials::model_proxy_secret()
        .map_err(|_| ApiError::not_found("no model proxy is configured"))?;
    let given = headers
        .get(MODEL_PROXY_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !same(given.as_bytes(), want.as_bytes()) {
        return Err(ApiError::forbidden(
            "only the model proxy reads a model key",
        ));
    }
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    let user = s
        .store
        .terminal_session_user(token)
        .await
        .map_err(|_| ApiError::forbidden("only a terminal session uses the model proxy"))?;
    if user != who.user {
        return Err(ApiError::forbidden(
            "only a terminal session uses the model proxy",
        ));
    }
    match s.store.resolve_model_credential(&p.id, Some(&who), "api").await? {
        Some(k) => Ok(Json(json!({"key": k.expose()}))),
        None => Err(ApiError::not_found(
            "no Anthropic API key is set for you, this project or its owner (Configuration → Credentials)",
        )),
    }
}

/// Equal in constant time.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

pub async fn ws(
    ws: WebSocketUpgrade,
    State(s): State<AppState>,
    who: Option<axum::Extension<kodehub_store::Principal>>,
    headers: axum::http::HeaderMap,
) -> Response {
    use axum::response::IntoResponse;
    // a shell only for a signed-in human (the auth layer marks those requests)
    if !crate::from_ui(&s, &headers) {
        return (
            axum::http::StatusCode::FORBIDDEN,
            "terminal is only available from the Kodehub app",
        )
            .into_response();
    }
    let url = s
        .engine
        .as_ref()
        .map(|e| e.server_url.clone())
        .unwrap_or_default();
    // on Kubernetes the shell runs in a pod of its own, never in this process (D-177)
    if let (Some(k), Some(axum::Extension(who))) = (pod_runtime(), who) {
        let store = s.store.clone();
        let project = store.db.project();
        let user = who.user.clone();
        let token = match store
            .issue_terminal_session(&user, super::terminal_pod::MAX_SECS)
            .await
        {
            Ok(t) => t,
            Err(e) => {
                return (axum::http::StatusCode::FORBIDDEN, e.to_string()).into_response();
            }
        };
        let mut secrets = vec![("KODEHUB_TOKEN".to_string(), token.clone())];
        // the person's own subscription token, for a project they own, goes only to the
        // official `claude` CLI in their pod; otherwise an API key is used through the model
        // proxy, which the pod reaches with its terminal session and never sees the key (D-180)
        let mut model_base_url = None;
        if let Some(p) = &project {
            if let Ok(Some(c)) = store
                .resolve_model_credential(p, Some(&who), "claude_code")
                .await
            {
                secrets.push(("CLAUDE_CODE_OAUTH_TOKEN".into(), c.expose().to_string()));
            } else if let Ok(Some(_)) = store.resolve_model_credential(p, Some(&who), "api").await {
                if let Some(proxy) = super::model_proxy::ensured(&k, &url).await {
                    model_base_url = Some(format!("{proxy}/p/{p}"));
                }
            }
        }
        let plan = super::terminal_pod::PodPlan {
            name: format!(
                "kh-term-{}",
                &uuid::Uuid::new_v4().simple().to_string()[..10]
            ),
            image: k.images.agent.clone(),
            pull_policy: k.images.pull_policy.clone(),
            server_url: url,
            project,
            user,
            model_base_url,
        };
        return ws.on_upgrade(move |socket| {
            super::terminal_pod::session(socket, k, plan, secrets, async move {
                let _ = store.logout(&token).await;
            })
        });
    }
    ws.on_upgrade(move |socket| session(socket, url))
}

/// The Kubernetes API, when this hub runs its jobs there.
fn pod_runtime() -> Option<std::sync::Arc<kodehub_runner::jobs::Kubernetes>> {
    static K: std::sync::OnceLock<Option<std::sync::Arc<kodehub_runner::jobs::Kubernetes>>> =
        std::sync::OnceLock::new();
    K.get_or_init(|| {
        (std::env::var("KODEHUB_RUNTIME").as_deref() == Ok("kubernetes"))
            .then(kodehub_runner::jobs::Kubernetes::in_cluster)
            .and_then(Result::ok)
            .map(std::sync::Arc::new)
    })
    .clone()
}

async fn session(mut socket: WebSocket, server_url: String) {
    let pty = native_pty_system();
    let pair = match pty.openpty(PtySize {
        rows: 24,
        cols: 100,
        pixel_width: 0,
        pixel_height: 0,
    }) {
        Ok(p) => p,
        Err(e) => {
            let _ = socket
                .send(Message::Text(
                    format!("terminal unavailable: {e}\r\n").into(),
                ))
                .await;
            return;
        }
    };
    let Some(shell) = pick_shell(std::env::var("SHELL").ok().as_deref()) else {
        let _ = socket
            .send(Message::Text(
                "terminal unavailable: this installation has no shell (/bin/sh is missing)\r\n"
                    .into(),
            ))
            .await;
        return;
    };
    let mut cmd = CommandBuilder::new(shell);
    cmd.arg("-l");
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    cmd.cwd(cwd);
    cmd.env("TERM", "xterm-256color");
    cmd.env("KODEHUB_SERVER_URL", &server_url);
    cmd.env_remove("ANTHROPIC_API_KEY");
    let mut child = match pair.slave.spawn_command(cmd) {
        Ok(c) => c,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("cannot start shell: {e}\r\n").into()))
                .await;
            return;
        }
    };
    drop(pair.slave);
    let mut reader = match pair.master.try_clone_reader() {
        Ok(r) => r,
        Err(_) => return,
    };
    let mut writer = match pair.master.take_writer() {
        Ok(w) => w,
        Err(_) => return,
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    loop {
        tokio::select! {
            out = rx.recv() => match out {
                Some(bytes) => {
                    if socket.send(Message::Text(String::from_utf8_lossy(&bytes).to_string().into())).await.is_err() { break; }
                }
                None => break,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Text(t))) => {
                    let v: Value = serde_json::from_str(&t).unwrap_or(json!({"type": "input", "data": t.to_string()}));
                    match v["type"].as_str() {
                        Some("resize") => {
                            let _ = pair.master.resize(PtySize {
                                rows: v["rows"].as_u64().unwrap_or(24) as u16,
                                cols: v["cols"].as_u64().unwrap_or(100) as u16,
                                pixel_width: 0, pixel_height: 0,
                            });
                        }
                        _ => {
                            if let Some(d) = v["data"].as_str() {
                                let _ = writer.write_all(d.as_bytes());
                                let _ = writer.flush();
                            }
                        }
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            }
        }
    }
    let _ = child.kill();
}

/// The shell the terminal runs: the one `SHELL` names when it exists, else the first of zsh,
/// bash and sh this machine has. (The cluster image has no zsh and sets no `SHELL`.)
pub fn pick_shell(preferred: Option<&str>) -> Option<String> {
    preferred
        .into_iter()
        .chain(["/bin/zsh", "/bin/bash", "/bin/sh"])
        .find(|s| !s.is_empty() && std::path::Path::new(s).is_file())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::pick_shell;

    #[test]
    fn the_terminal_falls_back_to_a_shell_that_exists() {
        // every Unix this runs on has /bin/sh
        assert_eq!(pick_shell(Some("/bin/sh")).as_deref(), Some("/bin/sh"));
        let fallback = pick_shell(Some("/no/such/shell")).expect("a shell");
        assert!(std::path::Path::new(&fallback).is_file(), "{fallback}");
        assert_ne!(fallback, "/no/such/shell");
        assert!(pick_shell(None).is_some());
        assert!(pick_shell(Some("")).is_some());
    }
}
