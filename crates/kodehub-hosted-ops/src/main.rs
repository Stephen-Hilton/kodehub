//! `hosted-ops`: switch a customer's modules, set the budget and the model per role, and
//! report metering per module. See the library for the rules.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use kodehub_hosted_ops::{Hub, Selection, AGENT_ROLES, BUNDLES, MODULES};

#[derive(Parser)]
#[command(
    name = "hosted-ops",
    about = "Kodehub's hosted service layer: modules, metering, budgets"
)]
struct Args {
    /// The hub, through its gateway.
    #[arg(
        long,
        env = "KODEHUB_HUB_URL",
        global = true,
        default_value = "http://127.0.0.1:7878"
    )]
    hub: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the menu: modules, agent roles and standard bundles.
    Modules,
    /// Switch modules for a scope (app, org:<id>, user:<id>, project:<id>).
    Apply {
        #[arg(long, default_value = "app")]
        scope: String,
        /// A standard bundle: core, core_and_testing, core_testing_and_build, everything.
        #[arg(long, conflicts_with = "modules")]
        bundle: Option<String>,
        /// Modules, comma-separated: core, testing, build_release, agents:<role>+<role>, everything.
        #[arg(long)]
        modules: Option<String>,
        /// The budget cap in USD (F-5).
        #[arg(long)]
        budget_usd: Option<f64>,
    },
    /// What is chosen at a scope.
    Show {
        #[arg(long, default_value = "app")]
        scope: String,
    },
    /// Set or remove (`--usd none`) the budget cap of a scope.
    Budget {
        #[arg(long, default_value = "app")]
        scope: String,
        #[arg(long)]
        usd: String,
    },
    /// The model the customer chose for a role in a project (F-3).
    Model {
        #[arg(long)]
        project: String,
        #[arg(long)]
        role: String,
        #[arg(long)]
        model: String,
    },
    /// The compute level of a role in a project (F-3): a named level, or exact amounts.
    /// hosted-ops compute --project p --role coding --level large
    /// hosted-ops compute --project p --role review --cpu 3 --memory 6Gi
    Compute {
        #[arg(long)]
        project: String,
        /// An agent role, or `default` for every role with no level of its own.
        #[arg(long)]
        role: String,
        /// small, medium, large or xlarge; `none` goes back to the default.
        #[arg(long, conflicts_with_all = ["cpu", "memory"])]
        level: Option<String>,
        /// Cores, such as 2 or 500m (with --memory).
        #[arg(long, requires = "memory")]
        cpu: Option<String>,
        /// Such as 512Mi or 4Gi (with --cpu).
        #[arg(long, requires = "cpu")]
        memory: Option<String>,
    },
    /// What a project used, by module.
    Usage {
        #[arg(long)]
        project: String,
        #[arg(long)]
        json: bool,
    },
    /// Keep the hub in step with a directory of settings (the `hosted-modules` ConfigMap):
    /// the files `modules` or `bundle`, and optionally `scope` and `budget_usd`.
    Serve {
        #[arg(
            long,
            env = "KODEHUB_HOSTED_MODULES_DIR",
            default_value = "/etc/kodehub/hosted-modules"
        )]
        dir: std::path::PathBuf,
        #[arg(long, default_value_t = 30)]
        every: u64,
        /// Apply once and stop.
        #[arg(long)]
        once: bool,
    },
}

/// The operator's access to the hub: a session token (`KODEHUB_OPS_TOKEN`), or the account
/// to sign in with (`KODEHUB_OPS_USER`, `KODEHUB_OPS_PASSWORD`). Never printed.
async fn hub(url: &str) -> Result<Hub> {
    let var = |k: &str| std::env::var(k).ok().filter(|t| !t.is_empty());
    if let Some(token) = var("KODEHUB_OPS_TOKEN") {
        return Ok(Hub::new(url, &token));
    }
    match (var("KODEHUB_OPS_USER"), var("KODEHUB_OPS_PASSWORD")) {
        (Some(u), Some(p)) => Hub::sign_in(url, &u, &p).await,
        _ => bail!(
            "no access to the hub: set KODEHUB_OPS_TOKEN (an administrator's session token), \
             or KODEHUB_OPS_USER and KODEHUB_OPS_PASSWORD"
        ),
    }
}

fn selection(bundle: Option<&str>, modules: Option<&str>) -> Result<Selection> {
    match (bundle, modules) {
        (Some(b), None) => Selection::bundle(b.trim()),
        (None, Some(m)) => Selection::parse(m),
        _ => bail!("name a bundle (--bundle) or modules (--modules)"),
    }
}

fn describe(scope: &str, s: &Selection) -> String {
    format!(
        "{scope}: {}{}",
        s.modules().join(", "),
        match s.standard_bundle() {
            Some(b) => format!(" (bundle {b})"),
            None => " (outside the standard bundles)".into(),
        }
    )
}

fn read(dir: &std::path::Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn apply_dir(h: &Hub, dir: &std::path::Path) -> Result<String> {
    let scope = read(dir, "scope").unwrap_or_else(|| "app".into());
    let s = selection(
        read(dir, "bundle").as_deref(),
        read(dir, "modules").as_deref(),
    )
    .with_context(|| format!("{}", dir.display()))?;
    if h.chosen(&scope).await? != Some(s.clone()) {
        h.apply(&scope, &s).await?;
    }
    if let Some(b) = read(dir, "budget_usd") {
        h.set_budget(&scope, Some(b.parse().context("budget_usd is a number")?))
            .await?;
    }
    Ok(describe(&scope, &s))
}

#[tokio::main]
async fn main() -> Result<()> {
    let a = Args::parse();
    match a.cmd {
        Cmd::Modules => {
            println!("Modules:");
            for (m, what) in MODULES {
                println!("  {m:<14} {what}");
            }
            println!("Agent roles (agents:<role>+<role>): {}", AGENT_ROLES.join(", "));
            println!("Standard bundles:");
            for (b, modules) in BUNDLES {
                println!("  {b:<24} {}", modules.join(", "));
            }
        }
        Cmd::Apply { scope, bundle, modules, budget_usd } => {
            // refused before anything is sent when it is not on the menu
            let s = selection(bundle.as_deref(), modules.as_deref())?;
            let h = hub(&a.hub).await?;
            h.apply(&scope, &s).await?;
            if let Some(b) = budget_usd {
                h.set_budget(&scope, Some(b)).await?;
            }
            println!("{}", describe(&scope, &s));
        }
        Cmd::Show { scope } => match hub(&a.hub).await?.chosen(&scope).await? {
            Some(s) => println!("{}", describe(&scope, &s)),
            None => println!("{scope}: nothing chosen here (inherited; an installation that was never switched runs everything)"),
        },
        Cmd::Budget { scope, usd } => {
            let v = match usd.trim() {
                "none" | "" => None,
                n => Some(n.parse::<f64>().context("--usd is a number, or `none`")?),
            };
            hub(&a.hub).await?.set_budget(&scope, v).await?;
            println!("{scope}: budget {}", v.map_or("none".into(), |v| format!("{v:.2} USD")));
        }
        Cmd::Model { project, role, model } => {
            hub(&a.hub).await?.set_model(&project, &role, &model).await?;
            println!("{project}: {role} uses {}", model.trim());
        }
        Cmd::Compute { project, role, level, cpu, memory } => {
            let chosen = match (level.as_deref(), cpu, memory) {
                (Some("none"), _, _) => None,
                (Some(l), _, _) => Some(serde_json::json!(l)),
                (None, Some(c), Some(m)) => Some(serde_json::json!({"cpu": c, "memory": m})),
                _ => anyhow::bail!("give --level, or --cpu and --memory"),
            };
            let all = hub(&a.hub).await?.set_compute(&project, &role, chosen.clone()).await?;
            match chosen {
                Some(c) => println!("{project}: {role} runs with {c}"),
                None => println!("{project}: {role} runs with the default compute"),
            }
            println!("{project}: agent_compute = {}", serde_json::Value::Object(all.as_object().cloned().unwrap_or_default()));
        }
        Cmd::Usage { project, json } => {
            let m = hub(&a.hub).await?.usage(&project).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&m)?);
            } else {
                for l in kodehub_hosted_ops::usage_lines(&m) {
                    println!("{l}");
                }
            }
        }
        Cmd::Serve { dir, every, once } => {
            let h = hub(&a.hub).await?;
            let mut last = String::new();
            loop {
                match apply_dir(&h, &dir).await {
                    Ok(now) => {
                        if now != last {
                            println!("hosted-ops: {now}");
                            last = now;
                        }
                    }
                    Err(e) if once => return Err(e),
                    Err(e) => eprintln!("hosted-ops: {e:#}"),
                }
                if once {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_secs(every.max(1))).await;
            }
        }
    }
    Ok(())
}
