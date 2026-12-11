//! `core-web`: serves the admin web application's static files, and nothing else. It holds no
//! data and no credential; the application calls the API through the gateway.

use clap::Parser;

#[derive(Parser)]
#[command(
    name = "core-web",
    about = "Kodehub admin web application (static files)"
)]
struct Args {
    #[arg(long, env = "KODEHUB_WEB_BIND", default_value = "127.0.0.1:8080")]
    bind: String,
    /// The built application (`app/dist`).
    #[arg(long, env = "KODEHUB_STATIC_DIR")]
    static_dir: std::path::PathBuf,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Args::parse();
    anyhow::ensure!(
        args.static_dir.join("index.html").exists(),
        "{} has no index.html",
        args.static_dir.display()
    );
    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    tracing::info!("core-web listening on http://{}", args.bind);
    axum::serve(listener, kodehub_server::web_router(&args.static_dir)).await?;
    Ok(())
}
