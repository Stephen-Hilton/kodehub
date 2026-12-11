//! `kodehub-worker <build|test|git-import|git-export> --input <key> --output <key>`: one
//! deterministic container job; or `kodehub-worker serve`: the long-running worker that takes
//! build and test work from the hub through the API and starts those jobs (build spec O-4).

use clap::Parser;
use kodehub_runner::Runner;
use kodehub_storage::StorageClient;
use serde_json::json;

#[derive(Parser)]
#[command(name = "kodehub-worker", about = "Kodehub deterministic container job")]
struct Args {
    /// build | test | git-import | git-export | serve
    kind: String,
    #[arg(long, default_value = "")]
    input: String,
    #[arg(long, default_value = "")]
    output: String,
    /// With `serve`: stop when there is no work left (for tests and one-off runs).
    #[arg(long)]
    once: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let a = Args::parse();
    if a.kind == "serve" {
        return kodehub_worker::serve::Service::from_env()
            .await?
            .run(a.once)
            .await;
    }
    if a.input.is_empty() || a.output.is_empty() {
        anyhow::bail!("--input and --output are required for a {} job", a.kind);
    }
    let runner = Runner::from_env();
    std::fs::create_dir_all(&runner.home)?;
    let s = StorageClient::from_env_or_local(&runner.home);
    let out = match a.kind.as_str() {
        "build" => {
            let input = kodehub_worker::read_json(&s, &a.input).await?;
            kodehub_worker::build(&s, &runner, &input).await
        }
        "test" => {
            let input = kodehub_worker::read_json(&s, &a.input).await?;
            kodehub_worker::test(&s, &runner, &input).await
        }
        "agent" => {
            let input: serde_json::Value = kodehub_worker::read_json(&s, &a.input).await?;
            kodehub_worker::agent(&runner, &input).await
        }
        "transcribe" => {
            let input: serde_json::Value = kodehub_worker::read_json(&s, &a.input).await?;
            kodehub_worker::transcribe(&s, &input).await
        }
        "git-import" => {
            let input = kodehub_worker::read_json(&s, &a.input).await?;
            kodehub_worker::git::import(&input).await
        }
        "git-export" => {
            let input = kodehub_worker::read_json(&s, &a.input).await?;
            kodehub_worker::git::export(&input).await
        }
        other => Err(anyhow::anyhow!("unknown job kind `{other}`")),
    };
    let v = match out {
        Ok(v) => v,
        Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
    };
    kodehub_worker::write_json(&s, &a.output, &v).await?;
    eprintln!("{} job done: ok={}", a.kind, v["ok"]);
    if v["ok"] != true && v.get("error").is_some() {
        std::process::exit(1);
    }
    Ok(())
}
