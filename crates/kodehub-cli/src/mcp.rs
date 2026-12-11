//! Minimal MCP server over stdio (JSON-RPC 2.0, newline-delimited). Exposes the graph API tool
//! catalog; each call is forwarded to the HTTP API.

use std::collections::BTreeSet;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::Client;

const SUPPORTED: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

pub struct McpOptions {
    pub read_only: bool,
    pub allow: Option<BTreeSet<String>>,
    /// Work item key injected into proposal tools (agent sessions).
    pub work_item: Option<String>,
    /// The CLI's local endpoint only: the working directory of the agent it wraps. With it,
    /// `checkout` also writes the files there and `submit_change` without `files` submits
    /// what changed there. The tools' signatures are the same either way (C-29); this is
    /// where the call is routed, behind the scenes.
    pub workdir: Option<std::path::PathBuf>,
}

/// A tool's answer as MCP content. A tool that declares what it returns also carries the
/// value itself (`structuredContent`).
fn tool_result(name: &str, v: &Value) -> Value {
    let mut r = json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(v).unwrap_or_default()}], "isError": false});
    if kodehub_core::tools::result_schema(name).is_some() && v.is_object() {
        r["structuredContent"] = v.clone();
    }
    r
}

/// Call a tool. Through the CLI's local endpoint, the two file tools also do their work in
/// the agent's working directory.
async fn call_tool(
    client: &Client,
    opts: &McpOptions,
    name: &str,
    args: &Value,
) -> anyhow::Result<Value> {
    let Some(dir) = opts.workdir.as_deref() else {
        return client.tool(name, args).await;
    };
    let mut args = args.clone();
    match name {
        "checkout" => {
            // tell the hub what is already here, so only what differs is downloaded (H-9)
            if args.get("have").is_none() {
                let (have, root) = crate::files::have(dir);
                if !have.is_empty() {
                    args["have"] = json!(have);
                    args["root"] = json!(root);
                }
            }
            let v = client.tool(name, &args).await?;
            crate::files::write_checkout(dir, &v).map_err(|e| anyhow::anyhow!(e))?;
            Ok(v)
        }
        "submit_change" if args.get("files").is_none_or(Value::is_null) => {
            // work out which nodes changed, and ask about any file that cannot be matched
            let c = crate::files::collect(dir, &[]).map_err(|e| anyhow::anyhow!(e))?;
            if !c.questions.is_empty() {
                return Ok(
                    json!({"accepted": false, "changed": [], "unchanged": c.unchanged,
                                 "questions": c.questions, "flagged": [], "state": null}),
                );
            }
            args["files"] = json!(c.files);
            client.tool(name, &args).await
        }
        _ => client.tool(name, &args).await,
    }
}

pub fn tool_list(opts: &McpOptions) -> Vec<Value> {
    kodehub_core::tools::catalog()
        .into_iter()
        .filter(|t| !opts.read_only || t.read_only)
        .filter(|t| opts.allow.as_ref().map(|a| a.contains(t.name)).unwrap_or(true))
        .map(|t| {
            let mut v = json!({"name": t.name, "description": t.description, "inputSchema": t.input_schema});
            // the workflow tools also say what they return (build spec C-29)
            if let Some(out) = kodehub_core::tools::result_schema(t.name) {
                v["outputSchema"] = out;
            }
            v
        })
        .collect()
}

pub async fn handle(client: &Client, opts: &McpOptions, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg["method"].as_str().unwrap_or("");
    let result: Result<Value, (i64, String)> = match method {
        "initialize" => {
            let asked = msg["params"]["protocolVersion"]
                .as_str()
                .unwrap_or(SUPPORTED[0]);
            let v = if SUPPORTED.contains(&asked) {
                asked
            } else {
                SUPPORTED[0]
            };
            Ok(json!({
                "protocolVersion": v,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "kodehub", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Kodehub: code lives as code and test nodes with immutable versions, organised in C4 and releases, linked to requirements and tests. Call `intro` first: it explains how work is done (next_work, claim, declare_intent, lock, checkout, submit_change, report_test_results). Use list_requirements, coverage, get_symbol, impact and traverse to read.",
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tool_list(opts)})),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("").to_string();
            let mut args = msg["params"]["arguments"].clone();
            if !args.is_object() {
                args = json!({});
            }
            let allowed = tool_list(opts).iter().any(|t| t["name"] == json!(name));
            if !allowed {
                Ok(
                    json!({"content": [{"type": "text", "text": format!("tool `{name}` is not available in this session")}], "isError": true}),
                )
            } else {
                // A session scoped to a work item can only act on that work item's proposal.
                if let (Some(wi), Some(o)) = (&opts.work_item, args.as_object_mut()) {
                    let scoped = o.contains_key("work_item")
                        || name.contains("proposal")
                        || name.starts_with("propose")
                        || name == "submit_review";
                    if scoped {
                        o.insert("work_item".into(), json!(wi));
                    }
                }
                match call_tool(client, opts, &name, &args).await {
                    Ok(v) => Ok(tool_result(&name, &v)),
                    Err(e) => Ok(
                        json!({"content": [{"type": "text", "text": e.to_string()}], "isError": true}),
                    ),
                }
            }
        }
        m if m.starts_with("notifications/") => return None,
        other => Err((-32601, format!("method not found: {other}"))),
    };
    let id = id?; // notifications get no response
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err((code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
        }
    })
}

pub async fn serve_stdio(client: Client, opts: McpOptions) -> anyhow::Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}});
                out.write_all(format!("{err}\n").as_bytes()).await?;
                out.flush().await?;
                continue;
            }
        };
        if let Some(resp) = handle(&client, &opts, &msg).await {
            out.write_all(format!("{resp}\n").as_bytes()).await?;
            out.flush().await?;
        }
    }
    Ok(())
}
