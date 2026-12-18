//! `hosted-agent --role <role> --task <id>`: one agent container. See the library.

use clap::Parser;
use kodehub_hosted_agent::{known_role, private_access, work, Hub};

#[derive(Parser)]
#[command(
    name = "hosted-agent",
    about = "One Kodehub agent: takes a task from the hub, calls the model, reports, exits"
)]
struct Args {
    /// What this agent runs as: planning, architect, coding, test_author, design,
    /// documentation, review, security (or import, custom:<name>).
    #[arg(long, env = "KODEHUB_AGENT_ROLE")]
    role: String,
    /// The task to take from the hub.
    #[arg(long, env = "KODEHUB_AGENT_TASK")]
    task: String,
    /// The hub's address (its gateway).
    #[arg(long, env = "KODEHUB_HUB_URL")]
    hub: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    // `hosted-agent token-names <pattern>`: the NAMES (never the values) of the developer
    // token variables on this machine, for the settings screen of a hub on a laptop (D-021)
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).map(String::as_str) == Some("token-names") {
        let home = std::env::temp_dir().join("kodehub-agent");
        let wrapper = kodehub_hosted_agent::claude_code::install_wrapper(&home)?;
        let out = std::process::Command::new(wrapper)
            .arg("--list-names")
            .args(argv.get(2))
            .output()?;
        print!("{}", String::from_utf8_lossy(&out.stdout));
        return Ok(());
    }
    // `hosted-agent model-proxy`: the model proxy for terminal pods (D-180)
    if argv.get(1).map(String::as_str) == Some("model-proxy") {
        let need = |k: &str| {
            std::env::var(k)
                .ok()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| anyhow::anyhow!("{k} is required"))
        };
        let cfg = kodehub_hosted_agent::model_proxy::ProxyConfig::new(
            &need("KODEHUB_HUB_URL")?,
            &need("KODEHUB_MODEL_PROXY_SECRET")?,
            &std::env::var("KODEHUB_MODEL_UPSTREAM").unwrap_or_else(|_| {
                kodehub_hosted_agent::model_proxy::DEFAULT_UPSTREAM.to_string()
            }),
        )?;
        let port = std::env::var("KODEHUB_MODEL_PROXY_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(8790);
        return kodehub_hosted_agent::model_proxy::serve(cfg, port).await;
    }
    let a = Args::parse();
    anyhow::ensure!(known_role(&a.role), "unknown role `{}`", a.role);
    // an agent is a client of the API: with the hub's own data within reach it does not start
    let names: Vec<String> = std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .collect();
    let private = private_access(names.iter().map(String::as_str));
    anyhow::ensure!(
        private.is_empty(),
        "hosted-agent reaches the hub through its API only and must not be given {}",
        private.join(", ")
    );
    // the token is read from the environment only (never a flag: flags show in process lists)
    let token = std::env::var("KODEHUB_AGENT_TOKEN").unwrap_or_default();
    anyhow::ensure!(!token.is_empty(), "KODEHUB_AGENT_TOKEN is required");
    let ok = work(&Hub::new(&a.hub, &token), &a.role, &a.task).await?;
    eprintln!("agent task {} ({}) done: ok={ok}", a.task, a.role);
    if !ok {
        std::process::exit(1);
    }
    Ok(())
}
