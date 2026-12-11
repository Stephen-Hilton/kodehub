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
    /// Base URL of core-orchestrator (the Local form: route to the services in this cluster).
    #[arg(long, env = "KODEHUB_ORCHESTRATOR_URL")]
    orchestrator: Option<String>,
    /// Forward mode (build spec O-5): the address of the hosted core. Every API and MCP call
    /// is passed on to it; this gateway then opens no database and needs no orchestrator.
    #[arg(long, env = "KODEHUB_FORWARD_URL")]
    forward: Option<String>,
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
    let web = args.web.as_deref().filter(|w| !w.is_empty());
    let forward = args.forward.as_deref().filter(|f| !f.is_empty());
    let orchestrator = args.orchestrator.as_deref().filter(|o| !o.is_empty());
    let mut g = match (forward, orchestrator) {
        (Some(_), Some(_)) => anyhow::bail!(
            "give KODEHUB_FORWARD_URL (forward to a hosted core) or KODEHUB_ORCHESTRATOR_URL \
             (the services in this cluster), not both: a gateway is a proxy to one hub"
        ),
        (Some(core), None) => Gateway::forwarding(core, web),
        (None, Some(orchestrator)) => {
            // the secret is read from the environment only (never a flag: flags show in
            // process lists)
            let secret = std::env::var("KODEHUB_GATEWAY_SECRET").unwrap_or_default();
            anyhow::ensure!(
                !secret.is_empty(),
                "KODEHUB_GATEWAY_SECRET is required (the secret shared with core-orchestrator)"
            );
            let store = Store::open(ArangoConfig::from_env()).await?;
            Gateway::new(store, orchestrator, web, &secret)
        }
        (None, None) => anyhow::bail!(
            "KODEHUB_ORCHESTRATOR_URL (the services in this cluster) or KODEHUB_FORWARD_URL \
             (a hosted core) is required"
        ),
    };
    // the gateway's own origin (the web application is served through it)
    let mut origins = (*g.origins).clone();
    if let Some(port) = args.bind.rsplit(':').next() {
        origins.push(format!("http://127.0.0.1:{port}"));
        origins.push(format!("http://localhost:{port}"));
    }
    g.origins = std::sync::Arc::new(origins);
    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    match forward {
        Some(core) => tracing::info!(
            "core-gateway listening on http://{} in forward mode (hosted core {core}, web {})",
            args.bind,
            web.unwrap_or("the core's")
        ),
        None => tracing::info!(
            "core-gateway listening on http://{} (orchestrator {}, web {})",
            args.bind,
            orchestrator.unwrap_or(""),
            web.unwrap_or("none")
        ),
    }
    kodehub_server::gateway::serve(listener, g).await?;
    Ok(())
}
