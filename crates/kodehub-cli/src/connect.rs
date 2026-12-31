//! `kodehub connect` (D-195): connect this machine to a hub in the browser, and tell Claude
//! Code about it. The person signs in on the hub's own page; the CLI never sees the password.
//! What it gets is a token of an agent that acts for the person, which the hub lists and the
//! person can revoke.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::config::CliConfig;

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// 32 bytes from the system's random source.
fn random() -> String {
    let mut b = [0u8; 32];
    b[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    b[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    b64(&b)
}

fn encode(s: &str) -> String {
    reqwest::Url::parse_with_params("http://x/", [("a", s)])
        .map(|u| u.query().unwrap_or("a=")[2..].to_string())
        .unwrap_or_default()
}

/// The `code` of the request the browser comes back with. `None` for any other request.
fn code_of(request: &str, state: &str) -> Option<Result<String>> {
    let target = request.split_whitespace().nth(1)?;
    let u = reqwest::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if u.path() != "/callback" {
        return None;
    }
    let get = |k: &str| {
        u.query_pairs()
            .find(|(a, _)| a == k)
            .map(|x| x.1.to_string())
    };
    if get("state").as_deref() != Some(state) {
        return Some(Err(anyhow::anyhow!(
            "the answer does not belong to this request: run it again"
        )));
    }
    Some(get("code").context("the hub did not approve it"))
}

fn open_browser(url: &str) {
    let (cmd, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else {
        ("xdg-open", &[])
    };
    let _ = std::process::Command::new(cmd)
        .args(args)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Sign in to `hub` in the browser. `open` is given the address of the page. Answers with
/// what the hub gave: `access_token` and `user`.
pub async fn sign_in(hub: &str, name: &str, open: impl FnOnce(&str)) -> Result<Value> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;
    let answer = |r: reqwest::Response| async move {
        let ok = r.status().is_success();
        let v: Value = r.json().await.context("that is not a Kodehub hub")?;
        if !ok {
            let why = v["error_description"].as_str().or(v["error"].as_str());
            bail!("the hub refused: {}", why.unwrap_or("no reason given"));
        }
        Ok(v)
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let back = format!(
        "http://127.0.0.1:{}/callback",
        listener.local_addr()?.port()
    );
    let registered = http
        .post(format!("{hub}/oauth/register"))
        .json(&json!({"client_name": name, "redirect_uris": [back]}))
        .send()
        .await
        .with_context(|| format!("cannot reach {hub}"))?;
    let client = answer(registered).await?;
    let client = client["client_id"].as_str().context("no client_id")?;
    let (verifier, state) = (random(), random());
    let challenge = {
        use sha2::Digest;
        b64(&sha2::Sha256::digest(verifier.as_bytes()))
    };
    open(&format!(
        "{hub}/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&state={state}&code_challenge={challenge}&code_challenge_method=S256&scope={}",
        encode(client),
        encode(&back),
        encode("kodehub:machine"),
    ));
    let wait = async {
        loop {
            let (mut s, _) = listener.accept().await?;
            let mut buf = vec![0u8; 8192];
            let read = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf)).await;
            let Ok(Ok(n)) = read else { continue };
            let got = code_of(&String::from_utf8_lossy(&buf[..n]), &state);
            let (status, text) = match &got {
                None => ("404 Not Found", "Nothing here."),
                Some(Ok(_)) => ("200 OK", "Connected to Kodehub. You can close this page."),
                Some(Err(_)) => ("400 Bad Request", "Not connected. See the terminal."),
            };
            let _ = s
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                        text.len()
                    )
                    .as_bytes(),
                )
                .await;
            if let Some(code) = got {
                return code;
            }
        }
    };
    let code = tokio::time::timeout(Duration::from_secs(600), wait)
        .await
        .context("nobody signed in within ten minutes")??;
    let r = http
        .post(format!("{hub}/oauth/token"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("client_id", client),
            ("redirect_uri", &back),
            ("code_verifier", &verifier),
        ])
        .send()
        .await?;
    answer(r).await
}

/// `kodehub connect`: sign in, keep the token, and add Kodehub to Claude Code.
pub async fn run(hub: &str, claude: bool) -> Result<()> {
    let hub = hub.trim_end_matches('/');
    let url = reqwest::Url::parse(hub).context("the hub's address looks like http://host:7878")?;
    if !matches!(url.scheme(), "http" | "https") {
        bail!("the hub's address starts with http:// or https://");
    }
    let machine = std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .map(|h| h.split('.').next().unwrap_or_default().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this machine".into());
    let got = sign_in(hub, &format!("Claude Code on {machine}"), |page| {
        println!("Sign in to Kodehub in your browser. If it does not open, go to:\n\n  {page}\n");
        open_browser(page);
    })
    .await?;
    let mut cfg = CliConfig::load();
    if cfg.hub.as_deref() != Some(hub) {
        cfg.project = None; // a project of another hub
    }
    cfg.hub = Some(hub.to_string());
    cfg.token = Some(
        got["access_token"]
            .as_str()
            .context("the hub gave no token")?
            .to_string(),
    );
    cfg.save()?;
    println!(
        "Connected to {hub}. Agents on this machine now act for {}.",
        got["user"].as_str().unwrap_or("you")
    );
    if !claude {
        return Ok(());
    }
    let me = std::env::current_exe()?.display().to_string();
    let run = |args: &[&str]| {
        std::process::Command::new("claude")
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
    };
    let _ = run(&["mcp", "remove", "--scope", "user", "kodehub"]);
    match run(&["mcp", "add", "--scope", "user", "kodehub", "--", &me, "mcp"]) {
        Ok(o) if o.status.success() => println!(
            "Claude Code has the Kodehub tools in every folder. Start a new session to use them."
        ),
        _ => println!(
            "Claude Code was not set up. Where it is installed, run:\n\n  claude mcp add --scope user kodehub -- {me} mcp"
        ),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answer_to_this_request_is_taken() {
        let r = |t: &str| code_of(&format!("GET {t} HTTP/1.1\r\n\r\n"), "s1");
        assert!(r("/favicon.ico").is_none());
        assert_eq!(r("/callback?code=a%2Bb&state=s1").unwrap().unwrap(), "a+b");
        assert!(r("/callback?code=a&state=other").unwrap().is_err());
        assert!(r("/callback?state=s1").unwrap().is_err());
        assert_eq!(encode("http://a/b?c d"), "http%3A%2F%2Fa%2Fb%3Fc+d");
        assert_ne!(random(), random());
    }
}
