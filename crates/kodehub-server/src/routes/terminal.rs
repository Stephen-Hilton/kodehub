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

pub async fn ws(
    ws: WebSocketUpgrade,
    State(s): State<AppState>,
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
    ws.on_upgrade(move |socket| session(socket, url))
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
