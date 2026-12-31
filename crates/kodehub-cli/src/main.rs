use std::collections::BTreeSet;

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use kodehub_cli::config::CliConfig;
use kodehub_cli::mcp::{serve_stdio, McpOptions};
use kodehub_cli::Client;
use serde_json::{json, Value};

#[derive(Parser)]
#[command(
    name = "kodehub",
    about = "Kodehub command-line client (talks to the hub through its gateway: API and MCP)"
)]
struct Cli {
    /// Hub address (default: KODEHUB_SERVER_URL, then the cluster's gateway when inside a
    /// cluster, then `kodehub config`).
    #[arg(long, global = true)]
    server: Option<String>,
    /// Print raw JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Server and database health.
    Health,
    /// Import a YAML seed directory (e.g. examples/auth-poc).
    Seed { dir: std::path::PathBuf },
    /// Run a function now: kodehub run verify_credentials --args '{...}' --env dev
    Run {
        symbol: String,
        #[arg(long, default_value = "{}")]
        args: String,
        /// Default: the open release as it is now.
        #[arg(long)]
        env: Option<String>,
    },
    /// Run tests (all, or for one symbol/requirement).
    Test {
        #[arg(long)]
        symbol: Option<String>,
        #[arg(long)]
        requirement: Option<String>,
        #[arg(long)]
        force: bool,
    },
    /// Coverage of every requirement.
    Coverage { requirement: Option<String> },
    /// Symbols no requirement reaches.
    Orphans,
    /// Requirements at risk if a symbol changes.
    Impact { symbol: String },
    /// Symbols sharing a content hash.
    Duplicates,
    /// List requirements.
    Requirements,
    /// List work-item proposals (code changes in flight).
    Proposals {
        /// Only open ones.
        #[arg(long)]
        open: bool,
    },
    /// Releases: new | list | show R | verify R | freeze R | diff A B (R: a key or a label)
    Release {
        #[command(subcommand)]
        cmd: ReleaseCmd,
    },
    /// Build targets of a compiled container or component: show N | set N linux,macos | clear N
    BuildTargets {
        #[command(subcommand)]
        cmd: BuildTargetsCmd,
    },
    /// Inherited properties (color, language, time_zone, rate_limit): show ID | set ID PROP VALUE | clear ID PROP
    Inherited {
        #[command(subcommand)]
        cmd: InheritedCmd,
    },
    /// Hubs and their defaults: list | new PARENT NAME | members HUB | move MEMBER HUB |
    /// defaults HUB JSON | cluster-defaults JSON (changes need the system admin)
    Hub {
        #[command(subcommand)]
        cmd: HubCmd,
    },
    /// Deploy a release into an environment (production waits for a human approval
    /// in the app).
    Deploy { release: String, env: String },
    /// Run the deploy scripts that wait for a machine of yours: here, with your own logins.
    /// Name the environment, so this machine never runs a script meant for another.
    DeployHere {
        env: String,
        /// Keep waiting for the next one.
        #[arg(long)]
        watch: bool,
        /// Show the scripts that would run, and run nothing.
        #[arg(long)]
        show: bool,
    },
    /// Roll an environment back to the release it ran before.
    Rollback { env: String },
    /// Back up the whole hub (database and object store) to a folder or an S3-compatible
    /// store: kodehub backup --to /backups/today --user admin
    Backup {
        /// A folder, or s3://bucket/prefix (endpoint: --s3-endpoint or
        /// KODEHUB_BACKUP_S3_ENDPOINT; keys: KODEHUB_BACKUP_S3_ACCESS_KEY and
        /// KODEHUB_BACKUP_S3_SECRET_KEY).
        #[arg(long)]
        to: String,
        #[command(flatten)]
        with: BackupOpts,
    },
    /// Load a backup into an empty hub (refused when the hub is not empty):
    /// kodehub restore --from /backups/today --user admin
    Restore {
        #[arg(long)]
        from: String,
        #[command(flatten)]
        with: BackupOpts,
    },
    /// Ask the agent that holds a node what it is doing, and settle who changes it:
    /// kodehub negotiate open NODE | show KEY | accept KEY | choose KEY OUTCOME | list
    Negotiate {
        #[command(subcommand)]
        cmd: NegotiateCmd,
    },
    /// Call any graph API tool: kodehub tool coverage '{}'
    Tool {
        name: String,
        #[arg(default_value = "{}")]
        args: String,
    },
    /// The CLI's configuration: hub address, credential and project (file mode 0600).
    Config {
        #[command(subcommand)]
        cmd: ConfigCmd,
    },
    /// Start and wrap an agent, or send an activity signal from one of its hooks.
    Agent {
        #[command(subcommand)]
        cmd: AgentCmd,
    },
    /// Inside a wrapped agent: write the nodes it has locked as files (only what differs
    /// from what is already here is downloaded).
    Checkout {
        /// Node ids; default: every node the agent has locked.
        nodes: Vec<String>,
    },
    /// Inside a wrapped agent: submit what changed in the working directory.
    Submit {
        #[arg(long)]
        work_item: String,
        /// Submit only this file (repeatable): one file at a time.
        #[arg(long)]
        file: Vec<String>,
        /// More files follow: do not hand the work in yet.
        #[arg(long)]
        partial: bool,
    },
    /// Register a new file as a new node of a component (creates the file if missing).
    NewFile {
        path: std::path::PathBuf,
        /// The component the new node belongs to.
        #[arg(long)]
        component: String,
        /// For a test: the code node ids it exercises (repeatable).
        #[arg(long)]
        tests_for: Vec<String>,
        /// For a test: the requirement keys it verifies (repeatable).
        #[arg(long)]
        verifies: Vec<String>,
    },
    /// Rename or move a checked-out file; it stays the same node.
    MoveFile {
        from: std::path::PathBuf,
        to: std::path::PathBuf,
    },
    /// Git sync, run on this machine: plan | push | pull | run. One sync is one commit; a
    /// release sync tags it with the release label. The hub never touches Git.
    Sync {
        #[command(subcommand)]
        cmd: SyncCmd,
    },
    /// Bring an existing repository in, once: read a directory (or clone a repository) here,
    /// and send its functions, types and modules to the hub for the import agent to map.
    Import {
        /// A directory on this machine, or anything `git clone` accepts.
        source: String,
        /// The branch or tag to clone.
        #[arg(long = "ref")]
        reference: Option<String>,
        /// Your own C4 mapping, a JSON file: {"contexts": [{"name", "description"}],
        /// "containers": [{"name", "parent", "description"}], "components": [{"name",
        /// "parent", "description", "units": [unit id, id prefix or file], "exercises":
        /// [names of the nodes its tests exercise]}]}. With it the hub places the code at
        /// once and no import agent (and no model) is asked. Read the unit ids with
        /// --dry-run.
        #[arg(long)]
        mapping: Option<std::path::PathBuf>,
        /// Read the repository and print what would be sent (with --json every unit, without
        /// its body); nothing is sent to the hub.
        #[arg(long)]
        dry_run: bool,
        /// Make a new project of it with this name, laid out as Kodehub proposes, instead of
        /// bringing it into the project that is open.
        #[arg(long, conflicts_with = "mapping")]
        new_project: Option<String>,
        /// Sign in as this person (the password is read from KODEHUB_PASSWORD or standard
        /// input). Without it the configured credential is used.
        #[arg(long)]
        user: Option<String>,
    },
    /// Connect this machine to a hub: sign in in the browser, and add Kodehub to Claude Code.
    /// Agents here then act for you, and may bring in repositories as projects of yours.
    Connect {
        /// The hub's address, such as http://192.168.1.82:7878 (default: the configured one).
        hub: Option<String>,
        /// Only sign in; do not change Claude Code's settings.
        #[arg(long)]
        no_claude: bool,
    },
    /// Write an imported project's files to a folder: the repository, with every accepted
    /// change in its place, ready to build and run with its own tools.
    Source {
        /// The folder, new or empty.
        dir: std::path::PathBuf,
        /// Release key or label (default: the current release).
        #[arg(long)]
        release: Option<String>,
        /// Write into a folder that holds files. Files the release does not have stay.
        #[arg(long)]
        overwrite: bool,
    },
    /// Public agent profiles: list | fetch NAME | pin NAME VERSION | unpin NAME
    Profile {
        #[command(subcommand)]
        cmd: ProfileCmd,
    },
    /// Print the MCP tool list this CLI serves (names, parameters, results), as JSON.
    McpTools,
    /// Run the MCP server on stdio (for Claude Code: `claude mcp add kodehub -- kodehub mcp`).
    Mcp {
        /// Expose only read-only tools.
        #[arg(long)]
        read_only: bool,
        /// Comma-separated allowlist of tool names.
        #[arg(long)]
        tools: Option<String>,
        /// Work item whose proposal write tools act on (agent sessions).
        #[arg(long)]
        work_item: Option<String>,
    },
}

#[derive(clap::Args)]
struct SyncArgs {
    /// The repository to sync with (default: the project's `git_sync_remote` setting).
    #[arg(long)]
    remote: Option<String>,
    /// The branch (default: the setting's, else `main`).
    #[arg(long)]
    branch: Option<String>,
    /// The CLI's own clone (default: `.kodehub/sync/<project>` in the working directory).
    #[arg(long)]
    dir: Option<std::path::PathBuf>,
}

impl SyncArgs {
    fn opts(&self) -> kodehub_cli::sync::SyncOpts {
        kodehub_cli::sync::SyncOpts {
            remote: self.remote.clone(),
            branch: self.branch.clone(),
            dir: self.dir.clone(),
        }
    }
}

#[derive(Subcommand)]
enum SyncCmd {
    /// What is ready to sync at the project's granularity, and what waits and why.
    Plan,
    /// Read new commits from the remote, then push everything that is ready.
    Push {
        #[command(flatten)]
        at: SyncArgs,
    },
    /// Read new commits from the remote: each becomes a work item, labelled with the
    /// release it was based on. The hub's code is not changed.
    Pull {
        #[command(flatten)]
        at: SyncArgs,
    },
    /// Pull and push; with --watch keep doing it (this is what runs the timer).
    Run {
        #[command(flatten)]
        at: SyncArgs,
        #[arg(long)]
        watch: bool,
        /// Seconds between checks with --watch.
        #[arg(long, default_value_t = 60)]
        every: u64,
    },
}

#[derive(clap::Args)]
struct BackupOpts {
    /// The administrator's user name. The password is read from KODEHUB_PASSWORD, or from
    /// standard input. Without --user the configured credential is used.
    #[arg(long)]
    user: Option<String>,
    #[arg(long)]
    s3_endpoint: Option<String>,
    #[arg(long)]
    s3_region: Option<String>,
}

#[derive(Subcommand)]
enum NegotiateCmd {
    /// Open a negotiation about a node another agent has locked.
    Open {
        node: String,
        #[arg(long)]
        work_item: Option<String>,
        /// The outcome you would like (one of the five).
        #[arg(long)]
        outcome: Option<String>,
        #[arg(long, default_value = "")]
        message: String,
    },
    /// The negotiations of the project.
    List,
    Show {
        key: String,
    },
    /// Accept the outcome the hub recommends.
    Accept {
        key: String,
    },
    /// Name one of the five outcomes: a_absorbs_b, b_absorbs_a, independent_then_merge,
    /// a_then_b, b_then_a.
    Choose {
        key: String,
        outcome: String,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// Save the hub address, the credential and the project (each is optional).
    Set {
        /// The hub's address (its gateway), such as http://127.0.0.1:17878
        #[arg(long)]
        hub: Option<String>,
        /// A personal access token. Prefer --token-stdin, which keeps it out of the shell's
        /// history.
        #[arg(long)]
        token: Option<String>,
        /// Read the token from standard input.
        #[arg(long)]
        token_stdin: bool,
        #[arg(long)]
        project: Option<String>,
    },
    /// Show the configuration and what the CLI will use (the credential is never printed).
    Show,
}

#[derive(Subcommand)]
enum AgentCmd {
    /// Start any agent harness with any shell command and wrap it:
    /// kodehub agent start -- clauded 2
    ///
    /// The agent talks to Kodehub through a local MCP endpoint the CLI serves. Claude Code is
    /// given it by itself (`--mcp-config` is added to the command, also when the command is
    /// a shell function or alias that runs `claude`). Any other harness: say how it takes an
    /// MCP server with --mcp-args, or read KODEHUB_MCP_URL / KODEHUB_MCP_TOKEN /
    /// KODEHUB_MCP_CONFIG from the environment.
    Start {
        /// How the harness is told about the Kodehub tools: auto (default), claude or none.
        #[arg(long, default_value = "auto")]
        harness: String,
        /// Arguments added to the command for a harness that is not Claude Code. `{config}`
        /// is the MCP config file, `{url}` the endpoint, `{token}` its loopback token:
        /// --mcp-args '--mcp-url {url} --mcp-token {token}'
        #[arg(long)]
        mcp_args: Option<String>,
        /// Where the agent works and checked-out files go (default: the current directory).
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
        /// A name for the session, shown next to its locks.
        #[arg(long, default_value = "")]
        name: String,
        /// The shell command. It is run through your interactive shell, so functions and
        /// aliases from your profile work.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
    /// Record an activity signal (for agent hooks). Prints nothing.
    Signal {
        #[arg(long, default_value = "activity")]
        kind: String,
        #[arg(long, default_value = "")]
        detail: String,
    },
}

#[derive(Subcommand)]
enum ProfileCmd {
    /// Every profile the hub serves, with its versions.
    List,
    /// Fetch a profile, check its signature and print it (the pinned version, if pinned).
    Fetch {
        name: String,
        #[arg(long)]
        version: Option<String>,
    },
    /// Accept only this version of a profile from now on.
    Pin {
        name: String,
        version: String,
    },
    Unpin {
        name: String,
    },
}

#[derive(Subcommand)]
enum BuildTargetsCmd {
    /// The platforms a container or component is built for, and where the value comes from.
    Show { node: String },
    /// Declare them: kodehub build-targets set components/api linux,macos
    Set {
        node: String,
        /// Comma-separated: linux, macos, windows.
        targets: String,
    },
    /// Remove the node's own list, so it takes its container's again.
    Clear { node: String },
}

#[derive(Subcommand)]
enum InheritedCmd {
    /// Every inherited property of a node with its value and where it comes from. The id is
    /// collection/key: a node of the open project, or users/…, remote_agents/…, orgs/…,
    /// projects/….
    Show { id: String },
    /// Set one explicitly: kodehub inherited set containers/auth-service color blue
    Set {
        id: String,
        property: String,
        /// Text, or JSON for a number or a list.
        value: String,
    },
    /// Clear the node's own value, so it inherits again.
    Clear { id: String, property: String },
}

#[derive(Subcommand)]
enum HubCmd {
    /// The cluster and every hub: parent, defaults, member count.
    List {
        #[arg(long)]
        kind: Option<String>,
    },
    /// A child hub: kodehub hub new users Sales --defaults '{"time_zone":"Europe/Paris"}'
    New {
        parent: String,
        name: String,
        #[arg(long)]
        description: Option<String>,
        /// JSON: values for the members' inherited properties.
        #[arg(long)]
        defaults: Option<String>,
    },
    /// The members of a hub of orgs, users, remote agents or projects.
    Members { hub: String },
    /// Move a node into another hub of its kind: kodehub hub move users/bob users.sales
    Move { member: String, hub: String },
    /// Replace a hub's defaults: kodehub hub defaults users.sales '{"time_zone":"UTC"}'
    Defaults { hub: String, defaults: String },
    /// Replace the installation-wide defaults: kodehub hub cluster-defaults '{"time_zone":"UTC"}'
    ClusterDefaults { defaults: String },
}

/// A node id of the open project, or of an account-level node (which has its own route).
fn account_node(id: &str) -> bool {
    ["users/", "remote_agents/", "orgs/", "projects/"]
        .iter()
        .any(|p| id.starts_with(p))
}

/// A command-line value as JSON when it reads as JSON (a number, a list), else as text.
fn value_arg(v: &str) -> Value {
    match serde_json::from_str::<Value>(v) {
        Ok(j) if !j.is_string() => j,
        _ => json!(v),
    }
}

fn json_arg(what: &str, v: &str) -> anyhow::Result<Value> {
    let j: Value =
        serde_json::from_str(v).map_err(|e| anyhow::anyhow!("{what} must be JSON: {e}"))?;
    if !j.is_object() {
        anyhow::bail!("{what} must be a JSON object, such as '{{\"time_zone\":\"UTC\"}}'");
    }
    Ok(j)
}

#[derive(Subcommand)]
enum ReleaseCmd {
    /// Open a new release from the current one and make it current. Numbers left out are
    /// filled from the previous release (patch plus one).
    New {
        /// The whole label as text instead of the separate numbers: 1.2.3, 1.2.3-beta.1+win,
        /// or 1.2.3a (read as the pre-release `a`).
        version: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        major: Option<u64>,
        #[arg(long)]
        minor: Option<u64>,
        #[arg(long)]
        patch: Option<u64>,
        /// Such as beta.1 (orders before the plain number).
        #[arg(long)]
        prerelease: Option<String>,
        /// Such as win (ignored when ordering).
        #[arg(long)]
        build_metadata: Option<String>,
    },
    /// Every release, newest first.
    List,
    /// One release: label, state, root hash, candidate, complete.
    Show {
        release: String,
    },
    /// Recompute the root hash from the tree and compare it with the stored one.
    Verify {
        release: String,
    },
    /// Freeze a release (it never changes again).
    Freeze {
        key: String,
        #[arg(long)]
        reason: Option<String>,
    },
    Diff {
        from: String,
        to: String,
    },
}

fn icon(status: &str) -> &'static str {
    match status {
        "pass" => "✔",
        "fail" => "✘",
        "at_risk" | "not_run" => "◐",
        _ => "○",
    }
}

/// The working directory of the agent this command runs inside: `KODEHUB_WORKDIR`, else the
/// nearest directory at or above the current one that the CLI has checked files out into,
/// else the current directory.
fn workdir() -> anyhow::Result<std::path::PathBuf> {
    if let Some(d) = std::env::var_os("KODEHUB_WORKDIR").filter(|d| !d.is_empty()) {
        return Ok(d.into());
    }
    let cwd = std::env::current_dir()?;
    let mut d = cwd.as_path();
    loop {
        if d.join(kodehub_cli::files::DIR).is_dir() {
            return Ok(d.to_path_buf());
        }
        match d.parent() {
            Some(p) => d = p,
            None => return Ok(cwd),
        }
    }
}

/// Call a workflow tool through the local endpoint of the wrapping CLI.
async fn wrapped_tool(name: &str, args: &Value) -> anyhow::Result<Value> {
    let (url, token) = kodehub_cli::agent::local_endpoint().ok_or_else(|| {
        anyhow::anyhow!(
            "this command works inside an agent started with `kodehub agent start -- <command>`: only a CLI-wrapped agent locks, checks out and submits"
        )
    })?;
    kodehub_cli::agent::rpc_tool(&url, &token, None, name, args).await
}

/// Sign in as a person: the password is read from `KODEHUB_PASSWORD`, or from standard input.
async fn sign_in(c: &mut Client, user: &str) -> anyhow::Result<()> {
    let password = match std::env::var("KODEHUB_PASSWORD") {
        Ok(p) if !p.is_empty() => p,
        _ => {
            eprint!("password for {user}: ");
            let mut p = String::new();
            std::io::stdin().read_line(&mut p)?;
            p.trim_end_matches(['\n', '\r']).to_string()
        }
    };
    c.sign_in(user, &password).await
}

fn print_sync(v: &Value) {
    if let Some(e) = v["error"].as_str() {
        eprintln!("sync failed: {e}");
        return;
    }
    let pulled = &v["pulled"];
    if let Some(n) = pulled["note"].as_str() {
        println!("pull: {n}");
    }
    for i in pulled["items"].as_array().cloned().unwrap_or_default() {
        let sha: String = i["commit"].as_str().unwrap_or("").chars().take(8).collect();
        match i["work_item"].as_str() {
            Some(w) => println!(
                "pull: commit {sha} -> work item {w}, against release {} ({} file(s){})",
                i["based_on_release"].as_str().unwrap_or("?"),
                i["files"],
                if i["existing"] == true {
                    ", already known"
                } else {
                    ""
                }
            ),
            None => println!(
                "pull: commit {sha}: nothing taken{}",
                i["note"]
                    .as_str()
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default()
            ),
        }
        for r in i["rejected"].as_array().cloned().unwrap_or_default() {
            println!(
                "pull:   rejected {}: {}",
                r["path"].as_str().unwrap_or(""),
                r["reason"].as_str().unwrap_or("")
            );
        }
    }
    for p in v["pushed"].as_array().cloned().unwrap_or_default() {
        let what = match p["kind"].as_str().unwrap_or("") {
            "release" => format!("release {}", p["label"].as_str().unwrap_or("")),
            "timer" => "timer run".to_string(),
            k => format!("{k} {}", p["name"].as_str().unwrap_or("")),
        };
        match p["commit"].as_str() {
            Some(sha) => println!(
                "push: {what} -> commit {}{} ({} written, {} removed)",
                &sha[..sha.len().min(8)],
                p["tag"]
                    .as_str()
                    .map(|t| format!(", tag {t}"))
                    .unwrap_or_default(),
                p["written"].as_array().map_or(0, |a| a.len()),
                p["removed"].as_array().map_or(0, |a| a.len()),
            ),
            None => println!("push: {what}: nothing changed, no commit"),
        }
    }
    for w in v["waiting"].as_array().cloned().unwrap_or_default() {
        println!(
            "wait: {} {}: {}",
            w["kind"].as_str().unwrap_or(""),
            w["label"].as_str().or(w["name"].as_str()).unwrap_or(""),
            w["reason"].as_str().unwrap_or("")
        );
    }
}

/// The client for backup and restore: signed in as the administrator when `--user` is given.
async fn admin_client(mut c: Client, with: &BackupOpts) -> anyhow::Result<Client> {
    if let Some(user) = &with.user {
        sign_in(&mut c, user).await?;
    } else if c.token.is_none() {
        anyhow::bail!(
            "backup and restore are for the installation's administrator: give --user <name> \
             (the password is read from KODEHUB_PASSWORD or standard input)"
        );
    }
    Ok(c)
}

#[tokio::main]
async fn main() {
    if let Err(e) = real_main().await {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

async fn real_main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let pretty = |v: &Value| println!("{}", serde_json::to_string_pretty(v).unwrap());
    // commands that need no hub
    match &cli.cmd {
        Cmd::Config { cmd } => {
            match cmd {
                ConfigCmd::Set {
                    hub,
                    token,
                    token_stdin,
                    project,
                } => {
                    let mut cfg = CliConfig::load();
                    if let Some(h) = hub {
                        cfg.hub = Some(h.trim_end_matches('/').to_string());
                    }
                    if *token_stdin {
                        let mut t = String::new();
                        std::io::stdin().read_line(&mut t)?;
                        cfg.token = Some(t.trim().to_string());
                    } else if let Some(t) = token {
                        cfg.token = Some(t.clone());
                    }
                    if let Some(p) = project {
                        cfg.project = Some(p.clone());
                    }
                    cfg.save()?;
                    pretty(&cfg.shown());
                }
                ConfigCmd::Show => {
                    let r = kodehub_cli::config::resolve(cli.server.clone());
                    let mut v = CliConfig::load().shown();
                    v["using"] = json!({
                        "hub": r.url, "hub_from": r.url_from, "credential_from": r.token_from,
                        "project": r.project,
                        "in_cluster": kodehub_cli::config::in_cluster().map(|c| c.namespace),
                    });
                    pretty(&v);
                }
            }
            return Ok(());
        }
        Cmd::McpTools => {
            let opts = kodehub_cli::agent::local_options(None);
            pretty(&json!(kodehub_cli::mcp::tool_list(&opts)));
            return Ok(());
        }
        Cmd::NewFile {
            path,
            component,
            tests_for,
            verifies,
        } => {
            let rel =
                kodehub_cli::files::new_file(&workdir()?, path, component, tests_for, verifies)
                    .map_err(|e| anyhow::anyhow!(e))?;
            println!("{rel}: a new node of component {component} when submitted");
            return Ok(());
        }
        Cmd::MoveFile { from, to } => {
            let (a, b) = kodehub_cli::files::move_file(&workdir()?, from, to)
                .map_err(|e| anyhow::anyhow!(e))?;
            println!("{a} -> {b}");
            return Ok(());
        }
        Cmd::Agent {
            cmd: AgentCmd::Signal { kind, detail },
        } => {
            // a hook must never break or talk into the agent's conversation
            let _ = kodehub_cli::agent::signal(kind, detail).await;
            return Ok(());
        }
        _ => {}
    }
    let c = Client::from_config(cli.server.clone());
    match cli.cmd {
        Cmd::Config { .. } | Cmd::McpTools | Cmd::NewFile { .. } | Cmd::MoveFile { .. } => {}
        Cmd::Agent { cmd } => match cmd {
            AgentCmd::Signal { .. } => {}
            AgentCmd::Start {
                harness,
                mcp_args,
                dir,
                name,
                command,
            } => {
                if c.token.is_none() {
                    anyhow::bail!(
                        "no credential: run `kodehub config set --hub <address> --token-stdin --project <project>` first"
                    );
                }
                let harness = match mcp_args {
                    Some(a) => kodehub_cli::agent::Harness::Args(a),
                    None => kodehub_cli::agent::Harness::parse(&harness)
                        .map_err(|e| anyhow::anyhow!(e))?,
                };
                let code = kodehub_cli::agent::start(
                    c,
                    kodehub_cli::agent::StartOptions {
                        harness,
                        command: kodehub_cli::agent::command_line(&command),
                        workdir: match dir {
                            Some(d) => d,
                            None => std::env::current_dir()?,
                        },
                        name,
                    },
                )
                .await?;
                std::process::exit(code);
            }
        },
        Cmd::Checkout { nodes } => {
            let v = wrapped_tool("checkout", &json!({"nodes": nodes})).await?;
            if cli.json {
                pretty(&v)
            } else {
                for f in v["files"].as_array().cloned().unwrap_or_default() {
                    println!(
                        "{}  {}",
                        f["path"].as_str().unwrap_or(""),
                        f["node"].as_str().unwrap_or("")
                    );
                }
                println!(
                    "{} downloaded, {} already here",
                    v["files"].as_array().map(|a| a.len()).unwrap_or(0),
                    v["unchanged"].as_array().map(|a| a.len()).unwrap_or(0)
                );
            }
        }
        Cmd::Submit {
            work_item,
            file,
            partial,
        } => {
            let mut args = json!({"work_item": work_item, "done": !partial});
            if !file.is_empty() {
                // one file at a time: the CLI in this process reads the manifest itself
                let dir = workdir()?;
                let only: Vec<String> = file
                    .iter()
                    .map(|f| kodehub_cli::files::relative(&dir, std::path::Path::new(f)))
                    .collect::<Result<_, _>>()
                    .map_err(|e| anyhow::anyhow!(e))?;
                let col =
                    kodehub_cli::files::collect(&dir, &only).map_err(|e| anyhow::anyhow!(e))?;
                if !col.questions.is_empty() {
                    pretty(&json!({"accepted": false, "questions": col.questions}));
                    std::process::exit(3);
                }
                args["files"] = json!(col.files);
            }
            let v = wrapped_tool("submit_change", &args).await?;
            pretty(&v);
            if v["accepted"] != true {
                // a question is waiting for an answer
                std::process::exit(3);
            }
        }
        Cmd::Connect { hub, no_claude } => {
            let hub = hub.unwrap_or_else(|| c.base.clone());
            kodehub_cli::connect::run(&hub, !no_claude).await?;
        }
        Cmd::Source {
            dir,
            release,
            overwrite,
        } => {
            let v = kodehub_cli::source::write(&c, release.as_deref(), &dir, overwrite).await?;
            if cli.json {
                pretty(&v)
            } else {
                println!(
                    "{} files written to {}",
                    v["files"],
                    v["folder"].as_str().unwrap_or("")
                );
            }
        }
        Cmd::Profile { cmd } => {
            let mut cfg = CliConfig::load();
            let (url, token) = match kodehub_cli::agent::local_endpoint() {
                Some(e) => e,
                None => (
                    format!("{}/mcp", c.base),
                    c.token.clone().ok_or_else(|| {
                        anyhow::anyhow!("no credential: run `kodehub config set`")
                    })?,
                ),
            };
            match cmd {
                ProfileCmd::List => pretty(
                    &kodehub_cli::agent::rpc_tool(
                        &url,
                        &token,
                        c.project.as_deref(),
                        "list_agent_profiles",
                        &json!({}),
                    )
                    .await?,
                ),
                ProfileCmd::Fetch { name, version } => {
                    let p = kodehub_cli::profile::fetch(
                        &url,
                        &token,
                        c.project.as_deref(),
                        &name,
                        version.as_deref(),
                        &cfg,
                        kodehub_core::profiles::PUBLIC_KEY,
                    )
                    .await?;
                    if cli.json {
                        pretty(&json!(p))
                    } else {
                        eprintln!("{}@{}: signature verified", p.name, p.version);
                        print!("{}", p.body);
                    }
                }
                ProfileCmd::Pin { name, version } => {
                    kodehub_core::semver::ReleaseLabel::parse(&version)
                        .map_err(|e| anyhow::anyhow!(e))?;
                    cfg.pins.insert(name.clone(), version.clone());
                    cfg.save()?;
                    println!("{name} pinned to {version}");
                }
                ProfileCmd::Unpin { name } => {
                    cfg.pins.remove(&name);
                    cfg.save()?;
                    println!("{name} unpinned");
                }
            }
        }
        Cmd::Mcp {
            read_only,
            tools,
            work_item,
        } => {
            let allow = tools.map(|t| {
                t.split(',')
                    .map(|s| s.trim().to_string())
                    .collect::<BTreeSet<_>>()
            });
            serve_stdio(
                c,
                McpOptions {
                    read_only,
                    allow,
                    work_item,
                    workdir: None,
                    local: true,
                },
            )
            .await?;
        }
        Cmd::Health => pretty(&c.call("GET", "/health", None).await?),
        Cmd::Seed { dir } => {
            let p = std::fs::canonicalize(&dir)?;
            let v = c
                .call("POST", "/api/seed", Some(&json!({"path": p})))
                .await?;
            if cli.json {
                pretty(&v)
            } else {
                println!("seeded {}: {} symbols created, {} changed, {} new versions, {} documents, {} edges",
                    dir.display(), v["symbols_created"], v["symbols_changed"], v["versions_created"],
                    v["documents_created"], v["edges_created"]);
            }
        }
        Cmd::Run { symbol, args, env } => {
            let args: Value = serde_json::from_str(&args)
                .map_err(|e| anyhow::anyhow!("--args must be JSON: {e}"))?;
            let v = c
                .call(
                    "POST",
                    "/api/run",
                    Some(&json!({"symbol": symbol, "args": args, "environment": env})),
                )
                .await?;
            if cli.json {
                pretty(&v)
            } else {
                if !v["stdout"].as_str().unwrap_or("").is_empty() {
                    println!("{}", v["stdout"].as_str().unwrap());
                }
                if !v["stderr"].as_str().unwrap_or("").is_empty() {
                    eprintln!("{}", v["stderr"].as_str().unwrap());
                }
                println!("{}", serde_json::to_string_pretty(&v["result"]).unwrap());
                eprintln!(
                    "{} {} in {}ms ({}){}",
                    if v["ok"] == true { "✔" } else { "✘" },
                    v["display_name"].as_str().unwrap_or(""),
                    v["duration_ms"],
                    if v["cache_hit"] == true {
                        "cache hit"
                    } else {
                        "compiled"
                    },
                    if v["timed_out"] == true {
                        " — TIMED OUT"
                    } else {
                        ""
                    }
                );
                if v["ok"] != true {
                    std::process::exit(2);
                }
            }
        }
        Cmd::Test {
            symbol,
            requirement,
            force,
        } => {
            let scope = match (symbol, requirement) {
                (Some(s), _) => json!({"kind": "symbol", "id": s}),
                (_, Some(r)) => json!({"kind": "requirement", "id": r}),
                _ => json!({"kind": "all"}),
            };
            let v = c
                .call(
                    "POST",
                    "/api/tests/run",
                    Some(&json!({"scope": scope, "force": force})),
                )
                .await?;
            if cli.json {
                pretty(&v)
            } else {
                for r in v["results"].as_array().cloned().unwrap_or_default() {
                    println!(
                        "{} {:<40} {}{}",
                        icon(r["status"].as_str().unwrap_or("")),
                        r["name"].as_str().unwrap_or(""),
                        r["language"].as_str().unwrap_or(""),
                        if r["cached"] == true { " (cached)" } else { "" }
                    );
                }
                println!(
                    "{} passed, {} failed",
                    v["summary"]["passed"], v["summary"]["failed"]
                );
                if v["summary"]["failed"].as_u64().unwrap_or(0) > 0 {
                    std::process::exit(2);
                }
            }
        }
        Cmd::Coverage { requirement } => {
            let v = c
                .tool("coverage", &json!({"requirement": requirement}))
                .await?;
            if cli.json {
                pretty(&v)
            } else {
                for g in v["tags"].as_array().cloned().unwrap_or_default() {
                    println!(
                        "{} #{} ({} requirements)",
                        icon(g["status"].as_str().unwrap_or("")),
                        g["tag"].as_str().unwrap_or(""),
                        g["members"].as_array().map(|a| a.len()).unwrap_or(0)
                    );
                }
                for r in v["requirements"].as_array().cloned().unwrap_or_default() {
                    println!(
                        "  {} {:<36} {:<9} {} tests",
                        icon(r["status"].as_str().unwrap_or("")),
                        r["title"].as_str().unwrap_or(""),
                        r["status"].as_str().unwrap_or(""),
                        r["tests"].as_array().map(|a| a.len()).unwrap_or(0)
                    );
                }
            }
        }
        Cmd::Orphans => pretty(&c.tool("orphans", &json!({})).await?),
        Cmd::Impact { symbol } => pretty(&c.tool("impact", &json!({"symbol": symbol})).await?),
        Cmd::Duplicates => pretty(&c.tool("duplicates", &json!({})).await?),
        Cmd::Requirements => pretty(&c.tool("list_requirements", &json!({})).await?),
        Cmd::Proposals { open } => pretty(&c.tool("list_proposals", &json!({"open": open})).await?),
        Cmd::Release { cmd } => match cmd {
            ReleaseCmd::New {
                version,
                name,
                major,
                minor,
                patch,
                prerelease,
                build_metadata,
            } => {
                // only what was given is sent: the server fills the rest
                let mut args = serde_json::Map::new();
                for (k, v) in [
                    ("version", json!(version)),
                    ("name", json!(name)),
                    ("major", json!(major)),
                    ("minor", json!(minor)),
                    ("patch", json!(patch)),
                    ("prerelease", json!(prerelease)),
                    ("build_metadata", json!(build_metadata)),
                ] {
                    if !v.is_null() {
                        args.insert(k.into(), v);
                    }
                }
                pretty(&c.tool("new_release", &Value::Object(args)).await?)
            }
            ReleaseCmd::List => pretty(&c.tool("list_releases", &json!({})).await?),
            ReleaseCmd::Show { release } => {
                pretty(&c.tool("get_release", &json!({"release": release})).await?)
            }
            ReleaseCmd::Verify { release } => pretty(
                &c.tool("verify_release", &json!({"release": release}))
                    .await?,
            ),
            ReleaseCmd::Freeze { key, reason } => pretty(
                &c.tool("freeze_release", &json!({"release": key, "reason": reason}))
                    .await?,
            ),
            ReleaseCmd::Diff { from, to } => pretty(
                &c.call("GET", &format!("/api/releases/{from}/diff/{to}"), None)
                    .await?,
            ),
        },
        Cmd::BuildTargets { cmd } => match cmd {
            BuildTargetsCmd::Show { node } => {
                pretty(&c.tool("get_build_targets", &json!({"node": node})).await?)
            }
            BuildTargetsCmd::Set { node, targets } => {
                let list: Vec<&str> = targets
                    .split(',')
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .collect();
                pretty(
                    &c.tool(
                        "set_build_targets",
                        &json!({"node": node, "build_targets": list}),
                    )
                    .await?,
                )
            }
            BuildTargetsCmd::Clear { node } => {
                pretty(&c.tool("set_build_targets", &json!({"node": node})).await?)
            }
        },
        Cmd::Inherited { cmd } => {
            let get = |id: &str| -> (&'static str, &'static str) {
                if account_node(id) {
                    ("get_account_inherited", "set_account_inherited")
                } else {
                    ("get_inherited", "set_inherited")
                }
            };
            match cmd {
                InheritedCmd::Show { id } => pretty(&c.tool(get(&id).0, &json!({"id": id})).await?),
                InheritedCmd::Set {
                    id,
                    property,
                    value,
                } => pretty(
                    &c.tool(
                        get(&id).1,
                        &json!({"id": id, "property": property, "value": value_arg(&value)}),
                    )
                    .await?,
                ),
                InheritedCmd::Clear { id, property } => pretty(
                    &c.tool(get(&id).1, &json!({"id": id, "property": property}))
                        .await?,
                ),
            }
        }
        Cmd::Hub { cmd } => match cmd {
            HubCmd::List { kind } => pretty(&c.tool("list_hubs", &json!({"kind": kind})).await?),
            HubCmd::New {
                parent,
                name,
                description,
                defaults,
            } => {
                let mut args = json!({"parent": parent, "name": name});
                if let Some(d) = description {
                    args["description"] = json!(d);
                }
                if let Some(d) = defaults {
                    args["defaults"] = json_arg("--defaults", &d)?;
                }
                pretty(&c.tool("create_hub", &args).await?)
            }
            HubCmd::Members { hub } => {
                pretty(&c.tool("list_hub_members", &json!({"hub": hub})).await?)
            }
            HubCmd::Move { member, hub } => pretty(
                &c.tool("move_hub_member", &json!({"hub": hub, "member": member}))
                    .await?,
            ),
            HubCmd::Defaults { hub, defaults } => pretty(
                &c.tool(
                    "update_hub",
                    &json!({"hub": hub, "defaults": json_arg("defaults", &defaults)?}),
                )
                .await?,
            ),
            HubCmd::ClusterDefaults { defaults } => pretty(
                &c.tool(
                    "set_cluster_defaults",
                    &json!({"defaults": json_arg("defaults", &defaults)?}),
                )
                .await?,
            ),
        },
        Cmd::Deploy { release, env } => pretty(
            &c.tool("deploy", &json!({"release": release, "environment": env}))
                .await?,
        ),
        Cmd::DeployHere { env, watch, show } => {
            kodehub_cli::deploy::here(&c, &env, watch, show).await?
        }
        Cmd::Rollback { env } => pretty(&c.tool("rollback", &json!({"environment": env})).await?),
        Cmd::Sync { cmd } => match cmd {
            SyncCmd::Plan => {
                let v = kodehub_cli::sync::plan(&c).await?;
                if cli.json {
                    pretty(&v)
                } else {
                    println!(
                        "granularity: {}{}",
                        v["granularity"].as_str().unwrap_or(""),
                        if v["granularity"] == "timer" {
                            format!(
                                " (every {} minutes; not recommended: timer commits are not named releases)",
                                v["timer"]["minutes"]
                            )
                        } else {
                            String::new()
                        }
                    );
                    for p in v["push"].as_array().cloned().unwrap_or_default() {
                        println!(
                            "ready: {} {}",
                            p["kind"].as_str().unwrap_or(""),
                            p["label"].as_str().or(p["name"].as_str()).unwrap_or("")
                        );
                    }
                    print_sync(&json!({"waiting": v["waiting"]}));
                }
            }
            SyncCmd::Push { at } => {
                let v = kodehub_cli::sync::push(&c, &at.opts(), &workdir()?).await?;
                if cli.json {
                    pretty(&v)
                } else {
                    print_sync(&v)
                }
            }
            SyncCmd::Pull { at } => {
                let v = kodehub_cli::sync::pull(&c, &at.opts(), &workdir()?).await?;
                if cli.json {
                    pretty(&v)
                } else {
                    print_sync(&v)
                }
            }
            SyncCmd::Run { at, watch, every } => {
                let as_json = cli.json;
                kodehub_cli::sync::run(&c, &at.opts(), &workdir()?, watch, every, |v| {
                    if as_json {
                        println!("{}", serde_json::to_string(v).unwrap())
                    } else {
                        print_sync(v)
                    }
                })
                .await?;
            }
        },
        Cmd::Import {
            source,
            reference,
            mapping,
            dry_run,
            new_project,
            user,
        } => {
            let mut scanned = kodehub_cli::import::scan(&source, reference.as_deref())?;
            if dry_run {
                if cli.json {
                    let brief: Vec<Value> = scanned["units"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .map(|u| {
                                    let mut u = u.clone();
                                    if let Some(o) = u.as_object_mut() {
                                        o.remove("body");
                                        o.remove("references");
                                    }
                                    u
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    pretty(
                        &json!({"repo_url": scanned["repo_url"], "commit": scanned["commit"],
                                   "summary": scanned["summary"], "units": brief}),
                    );
                } else {
                    pretty(&scanned["summary"]);
                }
                return Ok(());
            }
            if let Some(file) = &mapping {
                let text = std::fs::read_to_string(file)
                    .with_context(|| format!("cannot read {}", file.display()))?;
                scanned["mapping"] = serde_json::from_str(&text)
                    .with_context(|| format!("{} is not JSON", file.display()))?;
            }
            let mut c = c;
            if let Some(u) = &user {
                sign_in(&mut c, u).await?;
            }
            if let Some(name) = new_project {
                let read = json!({"scan": scanned});
                let at = "/api/projects/from-repository";
                let r = c.call("POST", &format!("{at}/read"), Some(&read)).await?;
                let body = json!({"id": r["id"], "name": name});
                let v = c.call("POST", at, Some(&body)).await?;
                if cli.json {
                    pretty(&v)
                } else {
                    println!(
                        "Made the project {} ({}): {} files, {} pieces of code",
                        name,
                        v["id"].as_str().unwrap_or(""),
                        r["files"],
                        r["pieces"]
                    );
                    for l in v["left_out"].as_array().into_iter().flatten() {
                        println!(
                            "  left out: {} ({})",
                            l["path"].as_str().unwrap_or(""),
                            l["why"].as_str().unwrap_or("")
                        );
                    }
                }
                return Ok(());
            }
            let v = c.call("POST", "/api/git/import", Some(&scanned)).await?;
            if cli.json {
                pretty(&v)
            } else if mapping.is_some() {
                println!(
                    "{} code unit(s) sent and placed with your mapping (work item {}): {} code and test node(s), {} whole file(s)",
                    v["staged"],
                    v["work_item"].as_str().unwrap_or(""),
                    v["applied"]["imported"],
                    v["applied"]["opaque"],
                );
            } else {
                println!(
                    "{} code unit(s) sent; work item {} asks the import agent for the C4 mapping",
                    v["staged"],
                    v["work_item"].as_str().unwrap_or("")
                );
            }
        }
        Cmd::Backup { to, with } => {
            let c = admin_client(c, &with).await?;
            let target = kodehub_cli::backup::target(
                &to,
                with.s3_endpoint.as_deref(),
                with.s3_region.as_deref(),
            )?;
            let m = kodehub_cli::backup::backup(&c, &target).await?;
            let out = json!({
                "backup": target.describe(), "at": m.at, "collections": m.collections.len(),
                "documents": m.collections.iter().map(|c| c.count).sum::<usize>(),
                "objects": m.objects.len(),
            });
            if cli.json {
                pretty(&out)
            } else {
                println!(
                    "backed up to {}: {} collections, {} documents, {} objects",
                    target.describe(),
                    out["collections"],
                    out["documents"],
                    out["objects"]
                );
            }
        }
        Cmd::Restore { from, with } => {
            let c = admin_client(c, &with).await?;
            let target = kodehub_cli::backup::target(
                &from,
                with.s3_endpoint.as_deref(),
                with.s3_region.as_deref(),
            )?;
            let out = kodehub_cli::backup::restore(&c, &target).await?;
            if cli.json {
                pretty(&out)
            } else {
                println!(
                    "restored the backup of {}: {} collections, {} documents, {} objects. Sign in with an account from the backup.",
                    out["backup_at"].as_str().unwrap_or("?"),
                    out["collections"],
                    out["documents"],
                    out["objects"]
                );
            }
        }
        Cmd::Negotiate { cmd } => {
            // a negotiation is between two wrapped agents: inside one, the call carries the
            // session's credential through the CLI's local endpoint
            let (name, args) = match cmd {
                NegotiateCmd::Open {
                    node,
                    work_item,
                    outcome,
                    message,
                } => (
                    "open_negotiation",
                    json!({"node": node, "work_item": work_item, "outcome": outcome, "message": message}),
                ),
                NegotiateCmd::List => ("negotiations", json!({})),
                NegotiateCmd::Show { key } => ("get_negotiation", json!({"negotiation": key})),
                NegotiateCmd::Accept { key } => (
                    "respond_negotiation",
                    json!({"negotiation": key, "accept": true}),
                ),
                NegotiateCmd::Choose { key, outcome } => (
                    "respond_negotiation",
                    json!({"negotiation": key, "outcome": outcome}),
                ),
            };
            let v = match kodehub_cli::agent::local_endpoint() {
                Some((url, token)) => {
                    kodehub_cli::agent::rpc_tool(&url, &token, None, name, &args).await?
                }
                None => c.tool(name, &args).await?,
            };
            pretty(&v)
        }
        Cmd::Tool { name, args } => {
            let a: Value = serde_json::from_str(&args)?;
            // inside a wrapped agent every call goes through the CLI's local endpoint
            match kodehub_cli::agent::local_endpoint() {
                Some((url, token)) => {
                    pretty(&kodehub_cli::agent::rpc_tool(&url, &token, None, &name, &a).await?)
                }
                None => pretty(&c.tool(&name, &a).await?),
            }
        }
    }
    Ok(())
}
