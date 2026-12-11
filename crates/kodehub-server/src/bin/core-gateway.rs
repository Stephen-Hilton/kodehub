//! `core-gateway`: the single entry point into a hub (build spec O-5). See
//! `kodehub_server::gateway`.

use clap::Parser;
use kodehub_server::gateway::Gateway;
use kodehub_store::{ArangoConfig, Store};

#[derive(Parser)]
#[command(
    name = "core-gateway",
    about = "Kodehub gateway: API and MCP entry point"
)]
struct Args {
    /// Address to bind.
    #[arg(long, env = "KODEHUB_GATEWAY_BIND", default_value = "127.0.0.1:7878")]
    bind: String,
    /// Base URL of core-orchestrator.
    #[arg(long, env = "KODEHUB_ORCHESTRATOR_URL")]
    orchestrator: String,
    /// Base URL of core-web (the admin web application). Without it only the API is served.
    #[arg(long, env = "KODEHUB_WEB_URL")]
    web: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Args::parse();
    // the secret is read from the environment only (never a flag: flags show in process lists)
    let secret = std::env::var("KODEHUB_GATEWAY_SECRET").unwrap_or_default();
    anyhow::ensure!(
        !secret.is_empty(),
        "KODEHUB_GATEWAY_SECRET is required (the secret shared with core-orchestrator)"
    );
    let store = Store::open(ArangoConfig::from_env()).await?;
    let mut g = Gateway::new(
        store,
        &args.orchestrator,
        args.web.as_deref().filter(|w| !w.is_empty()),
        &secret,
    );
    // the gateway's own origin (the web application is served through it)
    let mut origins = (*g.origins).clone();
    if let Some(port) = args.bind.rsplit(':').next() {
        origins.push(format!("http://127.0.0.1:{port}"));
        origins.push(format!("http://localhost:{port}"));
    }
    g.origins = std::sync::Arc::new(origins);
    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    tracing::info!(
        "core-gateway listening on http://{} (orchestrator {}, web {})",
        args.bind,
        args.orchestrator,
        args.web.as_deref().unwrap_or("none")
    );
    kodehub_server::gateway::serve(listener, g).await?;
    Ok(())
}
