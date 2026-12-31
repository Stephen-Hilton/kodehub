//! Starting and wrapping an agent (build spec C-1, C-24, H-10).
//!
//! `kodehub agent start -- <command>` accepts any shell command that starts any agent
//! harness: Claude Code, an OpenAI or Qwen harness, a local model's runner, a script. The
//! command string is run through the user's interactive shell (`$SHELL -ic "<command>"`), so
//! shell functions and aliases from the user's own profile work exactly as they do when
//! typed.
//!
//! Around that process the CLI:
//!
//! - opens an **agent session** at the hub with its own credential and receives the session's
//!   credential. The agent never sees either;
//! - serves a small **local MCP endpoint** on the loopback interface, with the same tools and
//!   signatures as the gateway's MCP service. The agent talks only to it; the CLI forwards
//!   each call to the gateway under the session's identity;
//! - sends the **heartbeat** for as long as it sees the process alive, by its process id.
//!   When the process ends the heartbeat stops, and the session's claims and locks expire by
//!   themselves three intervals later.
//!
//! The agent finds the endpoint through its environment: `KODEHUB_MCP_URL`,
//! `KODEHUB_MCP_TOKEN` (good for the loopback endpoint only) and `KODEHUB_MCP_CONFIG`, a file
//! in the form agent harnesses read. A harness that takes the file as an argument gets it
//! added to its command: Claude Code (`--mcp-config`) is recognised by itself, also behind a
//! shell function such as `clauded 2`; any other harness is given its arguments with
//! `--mcp-args` (see [`wire_command`]).
//!
//! Ending the CLI (Ctrl-C, a hang-up, a plain `kill`) ends the agent and every process it
//! started, so no agent goes on editing files with no heartbeat behind it.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::mcp::McpOptions;
use crate::Client;

/// The shell a command is run through: the user's own.
pub fn user_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/sh".into())
}

/// The command line that runs `command` in the user's interactive shell. Interactive (`-i`)
/// is what loads the profile that defines the user's functions and aliases.
pub fn shell_command(shell: &str, command: &str) -> (String, Vec<String>) {
    (shell.to_string(), vec!["-ic".into(), command.to_string()])
}

/// One open agent session and the endpoint's state.
#[derive(Clone)]
pub struct Wrapped {
    /// The hub client under the session's credential. Replaced when a session is reopened.
    pub client: Arc<RwLock<Client>>,
    pub session: Arc<RwLock<String>>,
    /// The loopback endpoint's own token.
    pub local_token: Arc<String>,
    pub workdir: PathBuf,
}

/// Open an agent session with the CLI's own credential; the client that comes back carries
/// the session's credential.
pub async fn open_session(base: &Client, info: &Value) -> anyhow::Result<(Client, String, u64)> {
    let v = base.call("POST", "/api/agent-sessions", Some(info)).await?;
    let token = v["token"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("the hub answered without a session credential"))?
        .to_string();
    let session = v["session"].as_str().unwrap_or_default().to_string();
    let beat = v["heartbeat_secs"].as_u64().unwrap_or(30).max(1);
    let mut client = base.clone();
    client.token = Some(token);
    // the session is bound to one project: say which on every call
    if let Some(p) = v["project"].as_str() {
        client.project = Some(p.to_string());
    }
    Ok((client, session, beat))
}

/// The command line the shell runs, from the words given after `--`.
///
/// One word is a command string and is used exactly as given, so it may hold any shell
/// syntax (`'clauded 2 --mcp-config "$KODEHUB_MCP_CONFIG"'`). Several words are the words
/// of one command: each stays one word, so an argument with spaces (a prompt) survives.
/// Plain words are left bare, which keeps aliases and functions working.
pub fn command_line(words: &[String]) -> String {
    if let [one] = words {
        return one.clone();
    }
    let plain = |w: &str| {
        !w.is_empty()
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-./=:@%+,".contains(c))
    };
    words
        .iter()
        .map(|w| {
            if plain(w) {
                w.clone()
            } else {
                format!("'{}'", w.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the CLI's local MCP endpoint offers: every tool of the catalogue, the same list as
/// the gateway's MCP service (build spec C-29). The working directory is where the two file
/// tools do their work; it changes no signature.
pub fn local_options(workdir: Option<PathBuf>) -> McpOptions {
    McpOptions {
        read_only: false,
        allow: None,
        work_item: None,
        workdir,
        local: false,
    }
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
}

fn local_ok(w: &Wrapped, headers: &HeaderMap) -> bool {
    bearer(headers).is_some_and(|t| t == w.local_token.as_str())
}

/// The local MCP endpoint: JSON-RPC over HTTP, the same handler the gateway's MCP service
/// runs, forwarding as the session.
async fn local_mcp(
    State(w): State<Wrapped>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !local_ok(&w, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            "the local endpoint's token is required",
        )
            .into_response();
    }
    let msg: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return Json(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}}))
                .into_response()
        }
    };
    let client = w.client.read().await.clone();
    let opts = local_options(Some(w.workdir.clone()));
    let reply = match &msg {
        Value::Array(batch) => {
            let mut out = Vec::new();
            for m in batch {
                if let Some(r) = crate::mcp::handle(&client, &opts, m).await {
                    out.push(r);
                }
            }
            Some(Value::Array(out))
        }
        m => crate::mcp::handle(&client, &opts, m).await,
    };
    match reply {
        Some(v) => Json(v).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// An activity signal from an agent hook, passed on as the session (C-1).
async fn local_signal(
    State(w): State<Wrapped>,
    headers: HeaderMap,
    Json(b): Json<Value>,
) -> Response {
    if !local_ok(&w, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let client = w.client.read().await.clone();
    let session = w.session.read().await.clone();
    match client
        .call(
            "POST",
            &format!("/api/agent-sessions/{session}/signal"),
            Some(&b),
        )
        .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, e.to_string()).into_response(),
    }
}

pub fn local_router(w: Wrapped) -> Router {
    Router::new()
        .route("/mcp", post(local_mcp))
        .route("/signal", post(local_signal))
        .with_state(w)
}

fn random_hex() -> String {
    use std::io::Read;
    let mut b = [0u8; 24];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_err()
    {
        // no random device: time and process id still give a token no other user knows the
        // endpoint of, and the endpoint listens on the loopback interface only
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        return format!("{t:x}{:x}", std::process::id());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Write the file agent harnesses read to find an MCP server. It holds the loopback token,
/// so only its owner can read it.
fn write_mcp_config(workdir: &Path, url: &str, token: &str) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let dir = workdir.join(crate::files::DIR);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("mcp.json");
    let text = serde_json::to_string_pretty(&json!({"mcpServers": {"kodehub": {
        "type": "http", "url": url, "headers": {"Authorization": format!("Bearer {token}")},
    }}}))
    .expect("json");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(&path)?.write_all(text.as_bytes())?;
    Ok(path)
}

/// How the agent harness is told about the local MCP endpoint (C-24).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Harness {
    /// Look at the command: when it starts Claude Code (the word `claude`, or a shell
    /// function or alias that runs it, such as the owner's `clauded`), wire it like
    /// `Claude`; otherwise leave it as it is.
    #[default]
    Auto,
    /// Claude Code: `--mcp-config <file>` is added to the command.
    Claude,
    /// Nothing is added. The harness reads `KODEHUB_MCP_URL`, `KODEHUB_MCP_TOKEN` or
    /// `KODEHUB_MCP_CONFIG` itself, or the command names them.
    None,
    /// Any other harness: these arguments are added to the command. `{config}`, `{url}` and
    /// `{token}` stand for the MCP config file, the endpoint and its loopback token.
    Args(String),
}

impl Harness {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim() {
            "" | "auto" => Ok(Harness::Auto),
            "claude" => Ok(Harness::Claude),
            "none" => Ok(Harness::None),
            other => Err(format!(
                "unknown harness `{other}`: auto, claude or none (for any other harness use --mcp-args)"
            )),
        }
    }
}

const CLAUDE_MCP_ARGS: &str = "--mcp-config {config}";

/// True when the command already says where the endpoint is, so nothing must be added.
fn names_endpoint(command: &str) -> bool {
    [
        "--mcp-config",
        "KODEHUB_MCP_CONFIG",
        "KODEHUB_MCP_URL",
        "{config}",
        "{url}",
    ]
    .iter()
    .any(|m| command.contains(m))
}

/// The first word of a command line (after leading `VAR=value` words).
fn first_word(command: &str) -> &str {
    command
        .split_whitespace()
        .find(|w| !w.contains('=') || w.starts_with('-'))
        .unwrap_or("")
}

/// Does `word` start Claude Code? Its name says so, or the user's shell defines it as a
/// function or alias whose definition runs `claude`. The definition is looked at here and
/// never printed or kept: it can hold the user's own settings.
async fn runs_claude(shell: &str, word: &str) -> bool {
    let name = word.rsplit('/').next().unwrap_or(word);
    if name == "claude" {
        return true;
    }
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return false;
    }
    let probe = format!("whence -f -- {name} 2>/dev/null || type -- {name} 2>/dev/null");
    let out = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new(shell)
            .args(["-ic", &probe])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output(),
    )
    .await;
    match out {
        Ok(Ok(o)) => String::from_utf8_lossy(&o.stdout)
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .any(|w| w == "claude"),
        _ => false,
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The command as it is run: the user's command, with what tells its harness about the local
/// MCP endpoint added when the command does not already say it (C-24). `{config}`, `{url}`
/// and `{token}` are filled in wherever they appear.
pub async fn wire_command(
    command: &str,
    harness: &Harness,
    shell: &str,
    config: &Path,
    url: &str,
    token: &str,
) -> (String, &'static str) {
    let fill = |text: &str| {
        text.replace("{config}", &shell_quote(&config.to_string_lossy()))
            .replace("{url}", &shell_quote(url))
            .replace("{token}", &shell_quote(token))
    };
    let (extra, how): (Option<&str>, &'static str) = match harness {
        Harness::None => (None, "none"),
        Harness::Args(a) => (Some(a.as_str()), "args"),
        Harness::Claude => (Some(CLAUDE_MCP_ARGS), "claude"),
        Harness::Auto => {
            if runs_claude(shell, first_word(command)).await {
                (Some(CLAUDE_MCP_ARGS), "claude")
            } else {
                (None, "none")
            }
        }
    };
    match extra {
        // a command that names the endpoint itself is left alone, whatever the harness
        Some(a) if !names_endpoint(command) || matches!(harness, Harness::Args(_)) => {
            (format!("{} {}", fill(command), fill(a)), how)
        }
        _ => (
            fill(command),
            if names_endpoint(command) {
                "command"
            } else {
                how
            },
        ),
    }
}

/// Every process below `root` in the process tree (children first to last), from `ps`.
fn descendants(root: u32) -> Vec<u32> {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid="])
        .output()
    else {
        return vec![];
    };
    let pairs: Vec<(u32, u32)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
        })
        .collect();
    let mut found = vec![root];
    let mut i = 0;
    while i < found.len() {
        let parent = found[i];
        for (pid, ppid) in &pairs {
            if *ppid == parent && !found.contains(pid) {
                found.push(*pid);
            }
        }
        i += 1;
    }
    found.remove(0);
    found
}

fn signal_all(pids: &[u32], signal: &str) {
    if pids.is_empty() {
        return;
    }
    let _ = std::process::Command::new("kill")
        .arg(format!("-{signal}"))
        .args(pids.iter().map(u32::to_string))
        .stderr(Stdio::null())
        .status();
}

/// End the agent and everything it started (C-1, H-10). An interactive shell runs its
/// command as a job of its own, so ending the shell alone would leave the harness running
/// with no heartbeat and no endpoint. Every process below the shell is asked to stop, then
/// killed if it is still there after a moment.
async fn end_tree(child: &mut tokio::process::Child) {
    let Some(root) = child.id() else { return };
    let mut all = descendants(root);
    all.push(root);
    signal_all(&all, "TERM");
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        // a process started in the meantime belongs to the tree too
        for p in descendants(root) {
            if !all.contains(&p) {
                all.push(p);
            }
        }
        if matches!(child.try_wait(), Ok(Some(_))) && alive(&all).is_empty() {
            return;
        }
    }
    signal_all(&alive(&all), "KILL");
    let _ = child.start_kill();
}

fn alive(pids: &[u32]) -> Vec<u32> {
    pids.iter()
        .copied()
        .filter(|p| {
            std::process::Command::new("kill")
                .args(["-0", &p.to_string()])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
        .collect()
}

pub struct StartOptions {
    /// How the harness learns of the local MCP endpoint.
    pub harness: Harness,
    /// The shell command that starts the agent harness.
    pub command: String,
    /// Where the agent works and where checked-out files go.
    pub workdir: PathBuf,
    /// A name for the session, shown next to its locks.
    pub name: String,
}

/// Start the agent, wrap it, and return its exit code when it ends.
pub async fn start(base: Client, opts: StartOptions) -> anyhow::Result<i32> {
    std::fs::create_dir_all(&opts.workdir)?;
    let workdir = opts.workdir.canonicalize()?;
    let host = std::env::var("HOSTNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "localhost".into());
    let info = json!({"host": host, "command": opts.command, "name": opts.name});
    let (client, session, beat) = open_session(&base, &info).await?;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", listener.local_addr()?);
    let w = Wrapped {
        client: Arc::new(RwLock::new(client)),
        session: Arc::new(RwLock::new(session.clone())),
        local_token: Arc::new(random_hex()),
        workdir: workdir.clone(),
    };
    let router = local_router(w.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let mcp_config = write_mcp_config(&workdir, &url, &w.local_token)?;

    let shell = user_shell();
    let (command, wired) = wire_command(
        &opts.command,
        &opts.harness,
        &shell,
        &mcp_config,
        &url,
        &w.local_token,
    )
    .await;
    let (program, args) = shell_command(&shell, &command);
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .current_dir(&workdir)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        // the agent gets the loopback endpoint, never a credential of the hub
        .env_remove("KODEHUB_TOKEN")
        .env("KODEHUB_MCP_URL", &url)
        .env("KODEHUB_MCP_TOKEN", w.local_token.as_str())
        .env("KODEHUB_MCP_CONFIG", &mcp_config)
        .env("KODEHUB_AGENT_SESSION", &session)
        .env("KODEHUB_WORKDIR", &workdir)
        .kill_on_drop(true);
    // the agent runs the commands the intro names (`kodehub checkout`, `kodehub submit`)
    // with this same program, wherever it is installed: it is first on the agent's PATH and
    // named in KODEHUB_BIN
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let mut paths = vec![dir.to_path_buf()];
            paths.extend(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ));
            if let Ok(joined) = std::env::join_paths(paths) {
                cmd.env("PATH", joined);
            }
        }
        cmd.env("KODEHUB_BIN", exe);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("cannot start `{shell} -ic …`: {e}"))?;
    let pid = child.id().map(i64::from);
    eprintln!(
        "kodehub: agent session {session} started (pid {}, heartbeat every {beat} s, MCP at {url})",
        pid.map(|p| p.to_string()).unwrap_or_else(|| "?".into())
    );
    match wired {
        "claude" => eprintln!("kodehub: Claude Code was given the Kodehub tools (--mcp-config {})", mcp_config.display()),
        "args" => eprintln!("kodehub: the harness was given the Kodehub tools through --mcp-args"),
        "command" => {}
        _ => eprintln!(
            "kodehub: the command was started as given. The harness finds the Kodehub tools through KODEHUB_MCP_URL, KODEHUB_MCP_TOKEN or KODEHUB_MCP_CONFIG; if it reads none of them, pass --harness claude or --mcp-args '<arguments with {{config}}>'"
        ),
    }
    // ending the CLI ends the agent it wraps: Ctrl-C, a hang-up and a plain `kill` alike
    #[cfg(unix)]
    let (mut term, mut hup) = {
        use tokio::signal::unix::{signal, SignalKind};
        (
            signal(SignalKind::terminate())?,
            signal(SignalKind::hangup())?,
        )
    };
    let mut stopping = false;

    // the heartbeat: sent while the process is alive, first at once (it records the pid)
    let mut ticker = tokio::time::interval(Duration::from_secs(beat));
    let code = loop {
        tokio::select! {
            status = child.wait() => {
                break status.map(|s| s.code().unwrap_or(1)).unwrap_or(1);
            }
            _ = async {
                #[cfg(unix)]
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                    _ = hup.recv() => {}
                }
                #[cfg(not(unix))]
                let _ = tokio::signal::ctrl_c().await;
            }, if !stopping => {
                stopping = true;
                eprintln!("kodehub: stopping the agent and everything it started");
                end_tree(&mut child).await;
            }
            _ = ticker.tick() => {
                let client = w.client.read().await.clone();
                let current = w.session.read().await.clone();
                let r = client
                    .call("POST", &format!("/api/agent-sessions/{current}/heartbeat"), Some(&json!({"pid": pid})))
                    .await;
                if let Err(e) = r {
                    let msg = e.to_string();
                    if msg.starts_with("401") || msg.starts_with("409") {
                        // the lease ran out (the machine slept, the network was down): what
                        // the session held is gone. Open a new one so the agent can go on.
                        eprintln!("kodehub: the session's lease was lost ({msg}); opening a new session");
                        if let Ok((c, s, _)) = open_session(&base, &info).await {
                            *w.client.write().await = c;
                            *w.session.write().await = s;
                        }
                    } else {
                        eprintln!("kodehub: heartbeat not delivered ({msg}); trying again");
                    }
                }
            }
        }
    };
    // the process is gone: say so once, and send nothing more. The lease runs out by itself.
    let client = w.client.read().await.clone();
    let current = w.session.read().await.clone();
    let _ = client
        .call(
            "POST",
            &format!("/api/agent-sessions/{current}/signal"),
            Some(&json!({"kind": "exit", "detail": format!("the agent process ended with code {code}")})),
        )
        .await;
    eprintln!("kodehub: the agent ended (code {code}); its heartbeat has stopped");
    Ok(code)
}

/// The loopback endpoint of the agent this process runs inside, from its environment.
pub fn local_endpoint() -> Option<(String, String)> {
    let url = std::env::var("KODEHUB_MCP_URL")
        .ok()
        .filter(|u| !u.is_empty())?;
    let token = std::env::var("KODEHUB_MCP_TOKEN")
        .ok()
        .filter(|t| !t.is_empty())?;
    Some((url, token))
}

/// Call a tool on an MCP endpoint (the loopback one, or a hub's `/mcp`) and return its value.
pub async fn rpc_tool(
    url: &str,
    token: &str,
    project: Option<&str>,
    name: &str,
    args: &Value,
) -> anyhow::Result<Value> {
    let mut req = reqwest::Client::new()
        .post(url)
        .bearer_auth(token)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": name, "arguments": args}}));
    if let Some(p) = project {
        req = req.header("x-kodehub-project", p);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("cannot reach the MCP endpoint at {url}: {e}"))?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        anyhow::bail!("{status}: {text}");
    }
    let v: Value = serde_json::from_str(&text)?;
    if let Some(e) = v.get("error") {
        anyhow::bail!("{}", e["message"].as_str().unwrap_or("MCP error"));
    }
    let r = &v["result"];
    let body = r["content"][0]["text"].as_str().unwrap_or("");
    if r["isError"] == true {
        anyhow::bail!("{body}");
    }
    Ok(serde_json::from_str(body).unwrap_or_else(|_| Value::String(body.to_string())))
}

/// `kodehub agent signal`: an activity signal from an agent hook. It goes to the loopback
/// endpoint of the wrapping CLI and prints nothing, so nothing is added to the conversation.
pub async fn signal(kind: &str, detail: &str) -> anyhow::Result<()> {
    let (url, token) = local_endpoint()
        .ok_or_else(|| anyhow::anyhow!("not inside an agent started with `kodehub agent start`"))?;
    let url = format!("{}/signal", url.trim_end_matches("/mcp"));
    let resp = reqwest::Client::new()
        .post(url)
        .bearer_auth(token)
        .json(&json!({"kind": kind, "detail": detail}))
        .send()
        .await?;
    if !resp.status().is_success() {
        anyhow::bail!(
            "{}: {}",
            resp.status(),
            resp.text().await.unwrap_or_default()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_words_stay_several_words_and_one_word_is_a_command_string() {
        let w = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // the owner's own form: a shell function and its argument, left bare
        assert_eq!(command_line(&w(&["clauded", "2"])), "clauded 2");
        // an argument with spaces, quotes or shell characters stays one argument
        assert_eq!(
            command_line(&w(&[
                "claude",
                "-p",
                "Call intro; then it's done",
                "--model=x"
            ])),
            "claude -p 'Call intro; then it'\\''s done' --model=x"
        );
        assert_eq!(command_line(&w(&["agent", ""])), "agent ''");
        // one word is shell text, used as it is: variables and pipes are the shell's
        let text = r#"clauded 2 --mcp-config "$KODEHUB_MCP_CONFIG" | tee log"#;
        assert_eq!(command_line(&w(&[text])), text);
        // and the shell reads the quoted words back as the same words
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(command_line(&w(&[
                "printf", "%s|", "a b", "it's", "$HOME", "*",
            ])))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "a b|it's|$HOME|*|");
    }

    #[tokio::test]
    async fn the_harness_is_told_where_the_endpoint_is() {
        let cfg = Path::new("/tmp/work dir/.kodehub/mcp.json");
        let wire = |cmd: &'static str, h: Harness| async move {
            wire_command(cmd, &h, "/bin/sh", cfg, "http://127.0.0.1:9/mcp", "tok").await
        };
        // Claude Code by name: the flag is added, the path quoted
        let (c, how) = wire("claude -p 'fix it'", Harness::Auto).await;
        assert_eq!(
            c,
            "claude -p 'fix it' --mcp-config '/tmp/work dir/.kodehub/mcp.json'"
        );
        assert_eq!(how, "claude");
        let (c, _) = wire("/usr/local/bin/claude", Harness::Auto).await;
        assert!(
            c.ends_with("--mcp-config '/tmp/work dir/.kodehub/mcp.json'"),
            "{c}"
        );
        // said outright, for a wrapper the shell does not know
        let (c, how) = wire("my-wrapper 2", Harness::Claude).await;
        assert_eq!(
            c,
            "my-wrapper 2 --mcp-config '/tmp/work dir/.kodehub/mcp.json'"
        );
        assert_eq!(how, "claude");
        // a command that names the endpoint itself is left as it is
        let own = r#"claude --mcp-config "$KODEHUB_MCP_CONFIG" -p hi"#;
        let (c, how) = wire(own, Harness::Auto).await;
        assert_eq!(c, own);
        assert_eq!(how, "command");
        // any other harness: nothing is guessed
        let (c, how) = wire("sleep 5", Harness::Auto).await;
        assert_eq!((c.as_str(), how), ("sleep 5", "none"));
        let (c, how) = wire("claude", Harness::None).await;
        assert_eq!((c.as_str(), how), ("claude", "none"));
        // …and its own arguments are given with --mcp-args
        let (c, how) = wire(
            "qwen-agent run",
            Harness::Args("--mcp-url {url} --mcp-token {token}".into()),
        )
        .await;
        assert_eq!(
            c,
            "qwen-agent run --mcp-url 'http://127.0.0.1:9/mcp' --mcp-token 'tok'"
        );
        assert_eq!(how, "args");
        // a placeholder inside the command is filled in place
        let (c, _) = wire("agent --tools {config}", Harness::Auto).await;
        assert_eq!(c, "agent --tools '/tmp/work dir/.kodehub/mcp.json'");
        assert_eq!(first_word("FOO=1 BAR=2 clauded 2"), "clauded");
        assert!(Harness::parse("claude") == Ok(Harness::Claude) && Harness::parse("x").is_err());
    }

    #[tokio::test]
    async fn a_shell_function_that_runs_claude_is_recognised() {
        // the owner's form: `clauded` is a function in the shell profile that runs `claude`
        let home = std::env::temp_dir().join(format!("kh-shell-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let script = home.join("sh");
        // a stand-in shell: it answers the probe the way zsh answers `whence -f clauded`
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$2\" in *clauded*) printf 'clauded () {\\n\\tCLAUDE_CONFIG_DIR=~/.claude-$1 claude --dangerously-skip-permissions \"${@:2}\"\\n}\\n' ;; *) exit 1 ;; esac\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let sh = script.to_string_lossy().to_string();
        assert!(runs_claude(&sh, "clauded").await);
        assert!(!runs_claude(&sh, "sleep").await);
        assert!(!runs_claude(&sh, "bad;word").await);
        let (c, how) = wire_command(
            "clauded 2",
            &Harness::Auto,
            &sh,
            Path::new("/w/.kodehub/mcp.json"),
            "u",
            "t",
        )
        .await;
        assert_eq!(c, "clauded 2 --mcp-config '/w/.kodehub/mcp.json'");
        assert_eq!(how, "claude");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_command_string_goes_through_the_interactive_shell_unchanged() {
        let (program, args) =
            shell_command("/bin/zsh", "clauded 2 -p 'fix the tests' && echo done");
        assert_eq!(program, "/bin/zsh");
        assert_eq!(
            args,
            vec![
                "-ic".to_string(),
                "clauded 2 -p 'fix the tests' && echo done".to_string()
            ]
        );
    }
}
