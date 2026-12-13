//! Build spec step S6, the CLI's side (A4, A4.1, A4.5), run with the real `kodehub` binary
//! against real hubs.
//!
//! - C-22: one configuration (address, credential, project, mode 0600); the same commands
//!   against two hubs by changing the address.
//! - C-24, C-1, H-10: `kodehub agent start -- <any shell command>` runs the command through
//!   the user's interactive shell (functions and aliases work), heartbeats while the process
//!   lives, and the lease ends three beats after it dies; a hook signal is recorded.
//! - C-2, C-29: one contract suite against the CLI's local MCP endpoint and the gateway's
//!   MCP service; the drift check fails when the lists differ.
//! - C-3, C-6, C-7, C-8, A4.1: checkout, round trip, rename and new file through the CLI.
//! - C-5: profiles fetched, verified and pinned by the binary.
mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use common::*;
use kodehub_core::model::ProposalState;
use serde_json::{json, Value};

fn kodehub_bin() -> PathBuf {
    let p = repo().join("target/debug/kodehub");
    assert!(
        p.exists(),
        "{} is missing: run `cargo build --bins` (make build)",
        p.display()
    );
    p
}

async fn server(prefix: &str) -> TestServer {
    let t = TestServer::start_with(prefix, |st, _| st.dispatch = false).await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    t
}

async fn heartbeat_secs(t: &TestServer, secs: i64) {
    let pid = t.store.project_id().unwrap();
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{pid}/settings/agent_heartbeat_secs"),
        Some(json!({"value": secs})),
    )
    .await;
}

/// The CLI with its own home (so its own configuration) and none of the caller's settings.
fn kodehub(home: &Path) -> Command {
    let mut c = Command::new(kodehub_bin());
    for k in [
        "KODEHUB_SERVER_URL",
        "KODEHUB_TOKEN",
        "KODEHUB_PROJECT",
        "KODEHUB_MCP_URL",
        "KODEHUB_MCP_TOKEN",
        "KODEHUB_WORKDIR",
        "KUBERNETES_SERVICE_HOST",
    ] {
        c.env_remove(k);
    }
    c.env("KODEHUB_HOME", home)
        .env("KODEHUB_BIN", kodehub_bin());
    c
}

/// Run to the end. The hub under test runs on this test's own runtime, so the wait is
/// handed off (`block_in_place`) and the hub keeps answering while the CLI runs.
fn run(c: &mut Command) -> Output {
    tokio::task::block_in_place(|| c.output().expect("kodehub runs"))
}

fn out(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn ok_json(c: &mut Command) -> Value {
    let o = run(c);
    assert!(o.status.success(), "{}", out(&o));
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("json ({e}): {}", out(&o)))
}

/// `kodehub config set`, with the credential on standard input (never on the command line).
fn configure(home: &Path, hub: &str, token: &str, project: &str) -> Value {
    use std::io::Write;
    let mut child = kodehub(home)
        .args([
            "config",
            "set",
            "--hub",
            hub,
            "--token-stdin",
            "--project",
            project,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{token}\n").as_bytes())
        .unwrap();
    let o = tokio::task::block_in_place(|| child.wait_with_output().unwrap());
    assert!(o.status.success(), "{}", out(&o));
    serde_json::from_slice(&o.stdout).unwrap()
}

async fn queue(t: &TestServer, target: &str) -> String {
    t.ok(
        "POST",
        "/api/work-items",
        Some(
            json!({"agent_type": "coding", "kind": "implement", "target": target,
                    "acceptance_tests": ["tests/test_hashes_are_salted_argon2id"]}),
        ),
    )
    .await["_key"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn sessions(t: &TestServer) -> Vec<Value> {
    t.ok("GET", "/api/agent-sessions", None)
        .await
        .as_array()
        .unwrap()
        .clone()
}

/// Wait until `f` is true, or panic with what was last seen.
async fn wait_for<F, Fut>(what: &str, secs: u64, mut f: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let until = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < until {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    panic!("timed out waiting for: {what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_configuration_and_the_same_commands_against_two_hubs() {
    let a = server("s6cfga").await;
    let b = server("s6cfgb").await;
    let project = a.store.project_id().unwrap();
    assert_eq!(project, b.store.project_id().unwrap());
    // the two hubs differ in what is queued, so an answer shows which hub gave it
    let item_b = queue(&b, "code/hash_password").await;
    let home = tempfile::tempdir().unwrap();

    let shown = configure(home.path(), &a.url, &a.pat, &project);
    assert_eq!(shown["hub"], json!(a.url));
    assert_eq!(shown["project"], json!(project));
    assert!(
        !shown.to_string().contains(&a.pat),
        "the credential is never printed"
    );
    let file = home.path().join("cli.toml");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(&a.url) && text.contains(&a.pat) && text.contains(&project));
    let show = ok_json(kodehub(home.path()).args(["config", "show"]));
    assert_eq!(show["using"]["hub"], json!(a.url));
    assert_eq!(show["using"]["hub_from"], "configuration");
    assert_eq!(show["using"]["credential_from"], "configuration");
    assert!(!show.to_string().contains(&a.pat));

    // the same commands, word for word, against each hub
    let commands: Vec<Vec<&str>> = vec![
        vec!["requirements"],
        vec!["tool", "next_work", "{}"],
        vec!["tool", "intro", "{}"],
        vec!["tool", "list_locks", "{}"],
        vec!["--json", "coverage"],
        vec!["profile", "list"],
    ];
    let against = |home: &Path| -> Vec<Value> {
        commands
            .iter()
            .map(|args| ok_json(kodehub(home).args(args)))
            .collect()
    };
    let from_a = against(home.path());
    assert!(from_a[1]["work_item"].is_null(), "hub A has nothing queued");
    // every command used the configuration: without it, the same command has no credential
    let bare = tempfile::tempdir().unwrap();
    let o = run(kodehub(bare.path()).args(["--server", &a.url, "requirements"]));
    assert!(
        !o.status.success() && out(&o).contains("401"),
        "{}",
        out(&o)
    );

    // move to the other hub: the address and its credential change, nothing else
    configure(home.path(), &b.url, &b.pat, &project);
    let from_b = against(home.path());
    assert_eq!(
        from_b[1]["work_item"]["_key"],
        json!(item_b),
        "now answered by hub B"
    );
    let titles = |v: &Value| -> Vec<String> {
        v["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| format!("{}: {}", r["_key"], r["statement"]))
            .collect()
    };
    assert_eq!(titles(&from_a[0]).len(), 2);
    assert_eq!(
        titles(&from_a[0]),
        titles(&from_b[0]),
        "the same seed, the same requirements"
    );
    assert_eq!(from_a[2], from_b[2], "the intro is the same everywhere");
    assert_eq!(from_a[5], from_b[5]);
    // a flag still overrides the configured address for one command
    let o = run(kodehub(home.path()).args(["--server", "http://127.0.0.1:9", "requirements"]));
    assert!(
        !o.status.success() && out(&o).contains("cannot reach"),
        "{}",
        out(&o)
    );
    a.stop().await;
    b.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_cli_wraps_any_shell_command_heartbeats_while_it_lives_and_the_lease_ends_after() {
    let t = server("s6agent").await;
    heartbeat_secs(&t, 1).await;
    let item = queue(&t, "code/hash_password").await;
    let project = t.store.project_id().unwrap();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    configure(home.path(), &t.url, &t.pat, &project);

    // a harmless command, as a harness would be started: it uses the tools through the
    // CLI's local endpoint (the only thing it is given), then stays alive for a while
    // the CLI it is wrapped by is the `kodehub` it finds: named in KODEHUB_BIN and first on
    // its PATH, set by the wrapper and by nothing else
    let command = r#""$KODEHUB_BIN" tool claim '{}' > claim.json && kodehub tool lock '{"nodes": ["code/hash_password"]}' > lock.json && env | grep -c '^KODEHUB_TOKEN=' > leaked.txt; command -v kodehub > which.txt; sleep 4"#;
    let mut child = kodehub(home.path())
        .env_remove("KODEHUB_BIN")
        .env("PATH", "/usr/bin:/bin")
        .env("SHELL", "/bin/sh")
        .args(["agent", "start", "--name", "harmless", "--dir"])
        .arg(work.path())
        .arg("--")
        .arg(command)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // heartbeats arrive while the process is alive
    wait_for("three heartbeats", 15, || async {
        sessions(&t)
            .await
            .first()
            .is_some_and(|s| s["heartbeats"].as_i64().unwrap_or(0) >= 3)
    })
    .await;
    let s = sessions(&t).await.remove(0);
    let session = s["_key"].as_str().unwrap().to_string();
    assert_eq!(s["live"], true);
    assert_eq!(s["name"], "harmless");
    assert_eq!(s["heartbeat_secs"], 1);
    // the CLI holds the agent's process id, and that process is alive
    let pid = s["pid"]
        .as_i64()
        .expect("the pid is reported with the heartbeat");
    assert!(unsafe { libc_kill(pid as i32) }, "process {pid} is alive");
    // the wrapped command claimed and locked through the local endpoint, as the session
    let held = t.store.work_item(&item).await.unwrap();
    assert_eq!(held["state"], "claimed");
    assert_eq!(held["owner"], json!(format!("agent_sessions/{session}")));
    let locks = t.ok("GET", "/api/workflow/locks", None).await;
    assert_eq!(
        locks["locks"][0]["holder"],
        json!(format!("agent_sessions/{session}"))
    );
    assert_eq!(locks["locks"][0]["node"], json!(t.q("code/hash_password")));
    // three intervals have passed and the claim and lock are still there: the heartbeat
    // renewed them
    let claim: Value =
        serde_json::from_str(&std::fs::read_to_string(work.path().join("claim.json")).unwrap())
            .unwrap();
    assert_eq!(claim["work_item"]["_key"], json!(item));
    assert!(
        held["lease_expires"].as_str().unwrap() > claim["lease_expires"].as_str().unwrap(),
        "the lease moved forward"
    );

    // the process ends: the CLI exits with its code and the heartbeat stops
    let status = tokio::task::block_in_place(|| child.wait().unwrap());
    assert!(status.success());
    let which = std::fs::read_to_string(work.path().join("which.txt")).unwrap();
    assert_eq!(
        std::fs::canonicalize(which.trim()).unwrap(),
        std::fs::canonicalize(kodehub_bin()).unwrap(),
        "the agent's `kodehub` is the CLI that wraps it"
    );
    let mut stderr = String::new();
    use std::io::Read;
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(stderr.contains("heartbeat has stopped"), "{stderr}");
    assert!(
        !stderr.contains("khw_") && !stderr.contains(&t.pat),
        "no credential is printed: {stderr}"
    );
    // the agent was never given a credential of the hub
    assert_eq!(
        std::fs::read_to_string(work.path().join("leaked.txt"))
            .unwrap()
            .trim(),
        "0"
    );
    let mcp_json = std::fs::read_to_string(work.path().join(".kodehub/mcp.json")).unwrap();
    assert!(
        mcp_json.contains("127.0.0.1") && !mcp_json.contains("khw_") && !mcp_json.contains(&t.pat)
    );
    let ended = t.store.agent_session(&session).await.unwrap();
    let beats = ended["heartbeats"].as_i64().unwrap();
    assert!(beats >= 4, "about one a second over four seconds: {beats}");
    assert_eq!(
        ended["activity"].as_array().unwrap().last().unwrap()["kind"],
        "exit"
    );
    // right after the process died the lease is still running: it ends by missed beats
    assert_eq!(
        sessions(&t).await[0]["live"],
        true,
        "not ended by the exit itself"
    );
    assert_eq!(
        t.ok("GET", "/api/workflow/locks", None).await["locks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // three missed heartbeats later the session, its lock and its claim are gone
    wait_for("the lease to expire", 6, || async {
        sessions(&t).await[0]["live"] == false
    })
    .await;
    let after = t.store.agent_session(&session).await.unwrap();
    assert_eq!(
        after["heartbeats"].as_i64().unwrap(),
        beats,
        "no heartbeat came after the process died"
    );
    let last =
        chrono::DateTime::parse_from_rfc3339(after["last_heartbeat"].as_str().unwrap()).unwrap();
    let lease =
        chrono::DateTime::parse_from_rfc3339(after["lease_expires"].as_str().unwrap()).unwrap();
    assert_eq!(
        (lease - last).num_milliseconds(),
        3000,
        "a lease is three heartbeat intervals"
    );
    assert!(t.ok("GET", "/api/workflow/locks", None).await["locks"]
        .as_array()
        .unwrap()
        .is_empty());
    let next = t.ok("GET", "/api/workflow/next", None).await;
    assert_eq!(
        next["work_item"]["_key"],
        json!(item),
        "the claim expired with the lease"
    );

    // a command that fails gives its exit code back through the CLI
    let o = run(kodehub(home.path())
        .env("SHELL", "/bin/sh")
        .args(["agent", "start", "--dir"])
        .arg(work.path())
        .args(["--", "exit 7"]));
    assert_eq!(o.status.code(), Some(7), "{}", out(&o));
    // without a credential the CLI says what to do, and starts nothing
    let bare = tempfile::tempdir().unwrap();
    let o = run(kodehub(bare.path()).args(["--server", &t.url, "agent", "start", "--", "true"]));
    assert!(
        !o.status.success() && out(&o).contains("kodehub config set"),
        "{}",
        out(&o)
    );
    t.stop().await;
}

/// True when a process with this id exists (signal 0 delivers nothing).
unsafe fn libc_kill(pid: i32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    kill(pid, 0) == 0
}

/// An interactive shell with a profile that defines a function and an alias, the way a
/// user's own `~/.zshrc` defines `clauded`. Returns (shell, variable naming the profile's
/// directory).
fn shell_with_profile(dir: &Path) -> (String, &'static str) {
    let profile = r#"
fake_agent() {
  echo "agent $1 says hello" > "$KODEHUB_WORKDIR/hello-$1.txt"
  "$KODEHUB_BIN" agent signal --kind tool_call --detail "Edit src/x.rs" > "$KODEHUB_WORKDIR/signal-out-$1.txt" 2>&1
  "$KODEHUB_BIN" tool intro '{}' > "$KODEHUB_WORKDIR/intro-$1.json"
  sleep 2
}
alias aliased_agent='fake_agent 7'
"#;
    if Path::new("/bin/zsh").exists() {
        std::fs::write(dir.join(".zshrc"), profile).unwrap();
        ("/bin/zsh".into(), "ZDOTDIR")
    } else {
        // bash reads ~/.bashrc when interactive
        std::fs::write(dir.join(".bashrc"), profile).unwrap();
        ("/bin/bash".into(), "HOME")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shell_function_and_an_alias_from_the_users_profile_start_an_agent() {
    let t = server("s6func").await;
    heartbeat_secs(&t, 1).await;
    let project = t.store.project_id().unwrap();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let rc = tempfile::tempdir().unwrap();
    configure(home.path(), &t.url, &t.pat, &project);
    let (shell, var) = shell_with_profile(rc.path());

    // `fake_agent` is not a program on the PATH: only the interactive shell knows it
    let direct = Command::new("fake_agent").arg("2").output();
    assert!(direct.is_err(), "there is no such binary");
    for (command, n) in [("fake_agent 2", "2"), ("aliased_agent", "7")] {
        let o = run(kodehub(home.path())
            .env("SHELL", &shell)
            .env(var, rc.path())
            .args(["agent", "start", "--dir"])
            .arg(work.path())
            .arg("--")
            .args(command.split(' ')));
        assert!(o.status.success(), "{command}: {}", out(&o));
        let hello = std::fs::read_to_string(work.path().join(format!("hello-{n}.txt")))
            .unwrap_or_else(|_| panic!("{command} did not run: {}", out(&o)));
        assert_eq!(hello.trim(), format!("agent {n} says hello"));
        // the hook's signal printed nothing: nothing is added to the conversation
        assert_eq!(
            std::fs::read_to_string(work.path().join(format!("signal-out-{n}.txt"))).unwrap(),
            ""
        );
        // and the tools answered through the local endpoint
        let intro: Value = serde_json::from_str(
            &std::fs::read_to_string(work.path().join(format!("intro-{n}.json"))).unwrap(),
        )
        .unwrap();
        assert!(intro["text"].as_str().unwrap().contains("kodehub new-file"));
    }
    let all = sessions(&t).await;
    assert_eq!(all.len(), 2);
    for s in &all {
        assert!(
            s["heartbeats"].as_i64().unwrap() >= 2,
            "heartbeats arrived while the function ran: {s}"
        );
        assert!(s["pid"].is_i64());
        // C-1: the hook signal is recorded as activity, next to the heartbeat, not as one
        let activity = s["activity"].as_array().unwrap();
        let hook = activity
            .iter()
            .find(|a| a["kind"] == "tool_call")
            .expect("the hook signal");
        assert_eq!(hook["detail"], "Edit src/x.rs");
        assert_eq!(s["activity_count"], 2, "the hook signal and the exit: {s}");
        assert!(s["last_activity_at"].is_string());
    }
    // a signal outside a wrapped agent does nothing and says nothing (a hook must not break)
    let o = run(kodehub(home.path()).args(["agent", "signal", "--kind", "tool_call"]));
    assert!(o.status.success() && out(&o).is_empty(), "{}", out(&o));
    // after the functions returned the heartbeats stopped and the leases ran out
    wait_for("both leases to expire", 6, || async {
        sessions(&t).await.iter().all(|s| s["live"] == false)
    })
    .await;
    t.stop().await;
}

async fn graph_snapshot(t: &TestServer) -> BTreeMap<String, (usize, String)> {
    let o = kodehub_core::ontology::ontology();
    let mut names: Vec<String> = o
        .nodes
        .iter()
        .filter(|n| n.scope == kodehub_core::ontology::Scope::Project)
        .map(|n| n.collection.clone())
        .collect();
    names.extend(
        o.edges
            .iter()
            .filter(|e| e.scope == kodehub_core::ontology::Scope::Project)
            .map(|e| e.name.clone()),
    );
    let mut out = BTreeMap::new();
    for c in names {
        let docs = t
            .store
            .db
            .aql_raw("FOR d IN @@c SORT d._key RETURN d", json!({"@c": c}))
            .await
            .unwrap();
        out.insert(
            c,
            (
                docs.len(),
                blake3::hash(serde_json::to_string(&docs).unwrap().as_bytes())
                    .to_hex()
                    .to_string(),
            ),
        );
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn checkout_and_submit_through_the_cli_round_trip_rename_and_new_file() {
    let t = server("s6files").await;
    let item = queue(&t, "components/password-hashing").await;
    let project = t.store.project_id().unwrap();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    configure(home.path(), &t.url, &t.pat, &project);
    let before = graph_snapshot(&t).await;
    let agent = |script: String| {
        run(kodehub(home.path())
            .env("SHELL", "/bin/sh")
            .env("ITEM", &item)
            .args(["agent", "start", "--dir"])
            .arg(work.path())
            .arg("--")
            .arg(script))
    };
    let dir = "src/authentication/auth-service/password-hashing";

    // C-8: check out, change nothing, submit. First run: everything is downloaded.
    let o = agent(
        r#"set -e; K="$KODEHUB_BIN"
"$K" tool claim "{\"work_item\": \"$ITEM\"}" > /dev/null
"$K" tool lock '{"nodes": ["components/password-hashing"]}' > /dev/null
"$K" --json checkout > checkout1.json
"$K" --json checkout > checkout2.json
"$K" submit --work-item "$ITEM" --partial > submit1.json"#
            .into(),
    );
    assert!(o.status.success(), "{}", out(&o));
    let read = |name: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(work.path().join(name)).unwrap()).unwrap()
    };
    let first = read("checkout1.json");
    assert_eq!(first["files"].as_array().unwrap().len(), 4);
    // ordinary files, where the hub said, with the manifest that maps each path to its node
    let file = work.path().join(dir).join("check_password.rs");
    let original = std::fs::read_to_string(&file).unwrap();
    assert!(original.starts_with("fn check_password("));
    let manifest = kodehub_cli::files::Manifest::load(work.path());
    assert_eq!(manifest.files.len(), 4);
    assert_eq!(
        manifest.files[&format!("{dir}/check_password.rs")].node,
        t.q("code/check_password")
    );
    assert_ne!(manifest.files[&format!("{dir}/check_password.rs")].inode, 0);
    // H-9: the second checkout sent the hashes of what was here and nothing was transferred
    let second = read("checkout2.json");
    assert_eq!(second["match"], true);
    assert_eq!(second["files"].as_array().unwrap().len(), 0, "{second}");
    assert_eq!(second["unchanged"].as_array().unwrap().len(), 4);
    // the submit of unedited files changed nothing, anywhere in the graph
    let submitted = read("submit1.json");
    assert_eq!(submitted["accepted"], true);
    assert_eq!(submitted["changed"], json!([]));
    let after = graph_snapshot(&t).await;
    for (c, was) in &before {
        assert_eq!(
            &after[c], was,
            "collection `{c}` changed in a round trip with no edits"
        );
    }
    assert!(t.store.work_item(&item).await.unwrap()["proposal"].is_null());

    // wait out the first session's lease, then a second agent in the same directory
    heartbeat_secs(&t, 1).await;
    let pid = t.store.project_id().unwrap();
    let _ = pid;
    tokio::time::sleep(Duration::from_secs(1)).await;
    // (the first session used the default 30 s beat: end its lease by hand, as time would)
    t.store
        .db
        .aql_raw(
            "FOR s IN agent_sessions UPDATE s WITH {lease_expires: '2000-01-01T00:00:00.000Z'} IN agent_sessions",
            json!({}),
        )
        .await
        .unwrap();
    t.store
        .db
        .aql_raw(
            "FOR l IN locks UPDATE l WITH {lease_expires: '2000-01-01T00:00:00.000Z'} IN locks",
            json!({}),
        )
        .await
        .unwrap();
    t.store
        .db
        .aql_raw(
            "FOR w IN work_items FILTER w.state == 'claimed' UPDATE w WITH {lease_expires: '2000-01-01T00:00:00.000Z'} IN work_items",
            json!({}),
        )
        .await
        .unwrap();

    // an unknown file stops the submit with a question naming it (exit code 3)
    let o = agent(format!(
        r#"K="$KODEHUB_BIN"
"$K" tool claim "{{\"work_item\": \"$ITEM\"}}" > /dev/null || exit 1
"$K" tool lock '{{"nodes": ["components/password-hashing"]}}' > /dev/null || exit 1
"$K" --json checkout > checkout3.json || exit 1
printf 'fn stray() -> u8 {{\n    1\n}}\n' > {dir}/stray.rs
"$K" submit --work-item "$ITEM" > question.json
echo $? > question.code
rm {dir}/stray.rs
# a rename without the command (the same file under a new name), then an edit
mv {dir}/check_password.rs {dir}/check_pw.rs
sed -i.bak 's/{{/{{\n    let _renamed = 1;/' {dir}/check_pw.rs && rm {dir}/check_pw.rs.bak
# a new unit test, added with the command the intro names, then moved with the other one
"$K" new-file tests/t.rs --component password-hashing --tests-for code/check_password --verifies r2-hashed-storage || exit 1
"$K" move-file tests/t.rs tests/authentication/auth-service/password-hashing/check_pw_works.rs || exit 1
printf '#[test]\nfn check_pw_works() {{\n    assert!(check_password("pw", &hash_password("pw")));\n}}\n' > tests/authentication/auth-service/password-hashing/check_pw_works.rs
"$K" submit --work-item "$ITEM" > submit2.json || exit 1
"$K" tool report_test_results "{{\"work_item\": \"$ITEM\", \"results\": [{{\"test\": \"check_pw_works\", \"status\": \"passed\"}}]}}" > report.json"#
    ));
    assert!(o.status.success(), "{}", out(&o));
    // nothing needed downloading the second time round: the files were already here
    assert_eq!(read("checkout3.json")["files"].as_array().unwrap().len(), 0);
    let q = read("question.json");
    assert_eq!(
        std::fs::read_to_string(work.path().join("question.code"))
            .unwrap()
            .trim(),
        "3"
    );
    assert_eq!(q["accepted"], false);
    assert_eq!(q["questions"][0]["file"], json!(format!("{dir}/stray.rs")));
    assert!(q["questions"][0]["question"]
        .as_str()
        .unwrap()
        .contains("kodehub new-file"));
    // the renamed and edited file is still the same node; the new file is a new test node
    let done = read("submit2.json");
    assert_eq!(done["accepted"], true, "{done}");
    assert_eq!(done["state"], "reviewing");
    assert_eq!(done["flagged"], json!([t.q("code/check_password")]));
    let manifest = kodehub_cli::files::Manifest::load(work.path());
    assert_eq!(
        manifest.files[&format!("{dir}/check_pw.rs")].node,
        t.q("code/check_password")
    );
    assert!(!manifest
        .files
        .contains_key(&format!("{dir}/check_password.rs")));
    let p = t
        .ok("GET", &format!("/api/work-items/{item}/proposal"), None)
        .await;
    let proposed = p["proposals"].as_object().unwrap();
    assert_eq!(proposed.len(), 2, "{p}");
    let code = proposed.values().find(|x| x["kind"] != "test").unwrap();
    assert_eq!(code["node"], json!(t.q("code/check_password")));
    assert_eq!(code["new"], false);
    assert!(
        code["body"]
            .as_str()
            .unwrap()
            .starts_with("let _renamed = 1;"),
        "{code}"
    );
    let test = proposed.values().find(|x| x["kind"] == "test").unwrap();
    assert_eq!(test["display_name"], "check_pw_works");
    assert_eq!(test["new"], true);
    assert_eq!(test["tests_for"], json!([t.q("check_password")]));
    assert_eq!(test["verifies"], json!([t.q("r2-hashed-storage")]));
    assert_eq!(
        read("report.json"),
        json!({"recorded": 1, "passed": 1, "failed": 0})
    );
    // outside a wrapped agent the file commands that need the hub say what they need
    let o = run(kodehub(home.path()).args(["checkout"]));
    assert!(
        !o.status.success() && out(&o).contains("kodehub agent start"),
        "{}",
        out(&o)
    );
    t.stop().await;
}

/// D-131: a submission does not rewrite the manifest. A file added with `new-file` has no
/// node until the proposal is accepted, so it stays "new", and a second submit from the same
/// directory (more work after a partial one, or rework) sends it and the edited file again.
/// The hub keeps one proposal per node and per new name, so nothing is doubled. Once the
/// proposal is accepted the next checkout hands the node back and the file that is already
/// here becomes its file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_submit_from_the_same_directory_doubles_nothing_and_the_new_file_gets_its_node() {
    let t = server("s6twice").await;
    let item = queue(&t, "components/password-hashing").await;
    let project = t.store.project_id().unwrap();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    configure(home.path(), &t.url, &t.pat, &project);
    let agent = |item: &str, script: String| {
        run(kodehub(home.path())
            .env("SHELL", "/bin/sh")
            .env("ITEM", item)
            .args(["agent", "start", "--dir"])
            .arg(work.path())
            .arg("--")
            .arg(script))
    };
    let read = |name: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(work.path().join(name)).unwrap()).unwrap()
    };
    let dir = "src/authentication/auth-service/password-hashing";
    let mine = "tests/mine/check_pw_works.rs";
    let candidates = |t: &TestServer, item: &str| {
        let (store, item) = (t.store.clone(), item.to_string());
        async move {
            store
                .aql(
                    "FOR e IN @@has_version FILTER e.work_item == @w COLLECT n = e._from, s = e.state WITH COUNT INTO c SORT n RETURN [n, s, c]",
                    json!({"w": item}),
                )
                .await
                .unwrap()
        }
    };

    // one session: an edit and a new test handed in as partial work, then the test is
    // written further and everything is submitted again, from the same directory
    let o = agent(
        &item,
        format!(
            r#"K="$KODEHUB_BIN"
"$K" tool claim "{{\"work_item\": \"$ITEM\"}}" > /dev/null || exit 1
"$K" tool lock '{{"nodes": ["components/password-hashing"]}}' > /dev/null || exit 1
"$K" --json checkout > checkout1.json || exit 1
sed -i.bak 's/{{/{{\n    let _twice = 1;/' {dir}/check_password.rs && rm {dir}/check_password.rs.bak
"$K" new-file {mine} --component password-hashing --tests-for code/check_password --verifies r2-hashed-storage || exit 1
printf '#[test]\nfn check_pw_works() {{\n    assert!(check_password("pw", &hash_password("pw")));\n}}\n' > {mine}
"$K" submit --work-item "$ITEM" --partial > submit1.json || exit 1
cp .kodehub/manifest.json manifest1.json
printf '#[test]\nfn check_pw_works() {{\n    assert!(check_password("pw", &hash_password("pw")));\n    assert!(!check_password("no", &hash_password("pw")));\n}}\n' > {mine}
"$K" submit --work-item "$ITEM" > submit2.json || exit 1"#
        ),
    );
    assert!(o.status.success(), "{}", out(&o));
    let first = read("submit1.json");
    assert_eq!(first["accepted"], true, "{first}");
    assert_eq!(first["changed"].as_array().unwrap().len(), 2, "{first}");
    assert_eq!(first["state"], "building");
    let second = read("submit2.json");
    assert_eq!(second["accepted"], true, "{second}");
    assert_eq!(second["questions"], json!([]));
    assert_eq!(second["state"], "reviewing");
    // both files went again (neither is in the release yet), to the same two nodes
    let mut again: Vec<Value> = second["changed"].as_array().unwrap().clone();
    let mut once: Vec<Value> = first["changed"].as_array().unwrap().clone();
    again.sort_by_key(|v| v.to_string());
    once.sort_by_key(|v| v.to_string());
    assert_eq!(again, once, "{second}");
    assert!(once.contains(&json!(t.q("code/check_password"))), "{first}");
    assert!(
        once.contains(&json!(t.q("tests/check_pw_works"))),
        "{first}"
    );
    // the manifest is as the first submit left it: the new file has no node yet
    let manifest = kodehub_cli::files::Manifest::load(work.path());
    assert_eq!(
        serde_json::to_value(&manifest).unwrap(),
        read("manifest1.json")
    );
    assert_eq!(manifest.files.len(), 4);
    assert_eq!(manifest.new.keys().collect::<Vec<_>>(), vec![mine]);
    assert!(
        t.store
            .get_node(&t.q("tests/check_pw_works"))
            .await
            .is_err(),
        "a new node exists only once its proposal is accepted"
    );
    // one proposal per node, with what was submitted last; one candidate version of the
    // edited node, not two
    let p = t
        .ok("GET", &format!("/api/work-items/{item}/proposal"), None)
        .await;
    let proposed = p["proposals"].as_object().unwrap();
    assert_eq!(proposed.len(), 2, "{p}");
    let test = proposed.values().find(|x| x["kind"] == "test").unwrap();
    assert_eq!(test["new"], true);
    assert_eq!(test["display_name"], "check_pw_works");
    assert!(test["body"].as_str().unwrap().contains("\"no\""), "{test}");
    let code = proposed.values().find(|x| x["kind"] != "test").unwrap();
    assert_eq!(code["node"], json!(t.q("code/check_password")));
    assert_eq!(
        candidates(&t, &item).await,
        vec![json!([t.q("code/check_password"), "candidate", 1])]
    );

    // the hub's part, by hand: tests pass, a review by somebody else, acceptance
    let s = &t.store;
    for to in [ProposalState::Testing, ProposalState::Ready] {
        s.transition(&item, to, "orchestrator", "").await.unwrap();
    }
    let (g, touched) = s.overlay_graph(&item).await.unwrap();
    let affected = s.affected_tests(&item, &g, &touched).await.unwrap();
    assert!(
        affected.iter().any(|a| a.ends_with("check_pw_works")),
        "{affected:?}"
    );
    for a in affected {
        let sym = g.symbol(&a).unwrap();
        s.record_test_log(
            json!({"test": a, "test_version": sym.version, "closure_hash": g.closure_hash(&a).unwrap(),
                   "status": "pass", "formal": true, "output": "ok"}),
            None,
        )
        .await
        .unwrap();
    }
    s.submit_review(&item, &[], "lgtm", "reviewer", "engine_reviewer")
        .await
        .unwrap();
    s.accept_proposal(&item, "test", false).await.unwrap();
    let node = s.get_node(&t.q("tests/check_pw_works")).await.unwrap();
    assert_eq!(node["display_name"], "check_pw_works");

    // the first session's leases end, as time would end them
    for (coll, filter) in [
        ("agent_sessions", "true"),
        ("locks", "true"),
        ("work_items", "d.state == 'claimed'"),
    ] {
        s.db.aql_raw(
            &format!("FOR d IN {coll} FILTER {filter} UPDATE d WITH {{lease_expires: '2000-01-01T00:00:00.000Z'}} IN {coll}"),
            json!({}),
        )
        .await
        .unwrap();
    }

    // more work in the same directory: the checkout hands the new node back, the file that
    // is here is its file, and a submit with no edits writes nothing
    let next = queue(&t, "components/password-hashing").await;
    let o = agent(
        &next,
        r#"K="$KODEHUB_BIN"
"$K" tool claim "{\"work_item\": \"$ITEM\"}" > /dev/null || exit 1
"$K" tool lock '{"nodes": ["components/password-hashing"]}' > /dev/null || exit 1
"$K" --json checkout > checkout2.json || exit 1
"$K" submit --work-item "$ITEM" --partial > submit3.json || exit 1
find . -name '*.rs' | sort > files.txt"#
            .into(),
    );
    assert!(o.status.success(), "{}", out(&o));
    let checkout = read("checkout2.json");
    let sent: Vec<&str> = checkout["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["node"].as_str())
        .collect();
    assert_eq!(sent, vec![t.q("tests/check_pw_works")], "{checkout}");
    assert_eq!(checkout["unchanged"].as_array().unwrap().len(), 4);
    let manifest = kodehub_cli::files::Manifest::load(work.path());
    assert!(manifest.new.is_empty(), "{manifest:?}");
    assert_eq!(manifest.files.len(), 5);
    assert_eq!(manifest.files[mine].node, t.q("tests/check_pw_works"));
    let files = std::fs::read_to_string(work.path().join("files.txt")).unwrap();
    assert_eq!(
        files.lines().count(),
        5,
        "no second copy of the test: {files}"
    );
    assert!(files.contains(mine));
    let third = read("submit3.json");
    assert_eq!(third["accepted"], true, "{third}");
    assert_eq!(third["changed"], json!([]));
    assert_eq!(
        third["unchanged"],
        json!([]),
        "no file needed sending: the accepted edit is not an edit any more"
    );
    assert!(t.store.work_item(&next).await.unwrap()["proposal"].is_null());
    t.stop().await;
}

// ---------------------------------------------------------------------------------- C-29

async fn rpc(url: &str, token: &str, method: &str, params: Value) -> Value {
    let r = reqwest::Client::new()
        .post(url)
        .bearer_auth(token)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200, "{method} at {url}");
    r.json().await.unwrap()
}

async fn call(url: &str, token: &str, name: &str, args: Value) -> Value {
    rpc(
        url,
        token,
        "tools/call",
        json!({"name": name, "arguments": args}),
    )
    .await["result"]
        .clone()
}

/// The JSON type of a value, as a schema names it.
fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Check a tool's result against the result schema it declares: required properties are
/// there and every declared property has a declared type.
fn conforms(tool: &str, result: &Value, schema: &Value) {
    for r in schema["required"].as_array().unwrap() {
        assert!(
            result.get(r.as_str().unwrap()).is_some(),
            "{tool}: result has no `{r}`: {result}"
        );
    }
    for (name, prop) in schema["properties"].as_object().unwrap() {
        let Some(v) = result.get(name) else { continue };
        let allowed: Vec<&str> = match &prop["type"] {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => continue,
        };
        let t = type_of(v);
        assert!(
            allowed.contains(&t)
                || (t == "integer" && allowed.contains(&"number"))
                || (t == "null"
                    && !schema["required"]
                        .as_array()
                        .unwrap()
                        .contains(&json!(name))),
            "{tool}: `{name}` is {t}, declared {allowed:?}: {result}"
        );
    }
}

/// The contract suite: the same calls, in the same order, against one MCP endpoint. Returns
/// each tool's result so the two runs can be compared.
async fn contract_suite(
    url: &str,
    token: &str,
    item: &str,
    component: &str,
    node: &str,
) -> BTreeMap<String, Value> {
    let init = rpc(url, token, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "contract", "version": "0"}})).await;
    assert_eq!(init["result"]["serverInfo"]["name"], "kodehub");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(init["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("intro"));
    let list = rpc(url, token, "tools/list", json!({})).await["result"]["tools"].clone();
    let tools = list.as_array().unwrap();
    let mut out = BTreeMap::new();
    out.insert("tools/list".to_string(), list.clone());
    out.insert("initialize".to_string(), init["result"].clone());
    let calls: Vec<(&str, Value)> = vec![
        ("intro", json!({})),
        ("next_work", json!({})),
        ("claim", json!({"work_item": item})),
        ("claim", json!({"work_item": item, "heartbeat": true})),
        (
            "declare_intent",
            json!({"work_item": item, "nodes": [node], "description": "contract"}),
        ),
        ("lock", json!({"nodes": [component], "work_item": item})),
        ("lock", json!({"nodes": [component], "extend": true})),
        ("checkout", json!({})),
        (
            "submit_change",
            json!({"work_item": item, "files": [], "done": false}),
        ),
        (
            "report_test_results",
            json!({"work_item": item, "results": [{"test": "t", "status": "passed"}]}),
        ),
    ];
    for (i, (name, args)) in calls.into_iter().enumerate() {
        let def = tools
            .iter()
            .find(|t| t["name"] == json!(name))
            .unwrap_or_else(|| panic!("{name} is listed"));
        // the arguments the suite sends are ones the tool declares
        for k in args.as_object().unwrap().keys() {
            assert!(
                def["inputSchema"]["properties"].get(k).is_some(),
                "{name}: `{k}` is not a declared parameter"
            );
        }
        let r = call(url, token, name, args).await;
        assert_eq!(r["isError"], false, "{name} at {url}: {r}");
        let value: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            r["structuredContent"], value,
            "{name}: the structured result is the result"
        );
        conforms(name, &value, &def["outputSchema"]);
        out.insert(format!("{i}:{name}"), value);
    }
    // an unknown tool and a missing required parameter are errors in the same way
    let r = call(url, token, "no_such_tool", json!({})).await;
    assert_eq!(r["isError"], true);
    out.insert("unknown".into(), r);
    let r = call(url, token, "lock", json!({})).await;
    assert_eq!(r["isError"], true, "{r}");
    out
}

/// The top-level shape of a result: its keys and their JSON types.
fn shape(v: &Value) -> BTreeMap<String, &'static str> {
    v.as_object()
        .map(|o| o.iter().map(|(k, v)| (k.clone(), type_of(v))).collect())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_contract_suite_passes_on_the_local_endpoint_and_on_the_gateways_mcp() {
    let t = server("s6contract").await;
    let item_gw = queue(&t, "components/password-hashing").await;
    let item_cli = queue(&t, "components/credential-verification").await;

    // the gateway's MCP service, called with a session's credential
    let open = |name: &'static str| {
        let t = &t;
        async move {
            let (s, v) = t
                .req(
                    "POST",
                    "/api/agent-sessions",
                    Some(json!({"name": name, "command": "contract"})),
                )
                .await;
            assert_eq!(s, 200, "{v}");
            (
                v["token"].as_str().unwrap().to_string(),
                v["session"].as_str().unwrap().to_string(),
            )
        }
    };
    let (gw_token, _) = open("through-gateway").await;
    let gateway = format!("{}/mcp", t.url);

    // the CLI's local endpoint, as `kodehub agent start` serves it to the agent it wraps
    let (cli_token, cli_session) = open("through-cli").await;
    let mut client = kodehub_cli::Client::new(&t.url);
    client.token = Some(cli_token);
    client.project = t.store.project_id();
    let work = tempfile::tempdir().unwrap();
    let wrapped = kodehub_cli::agent::Wrapped {
        client: std::sync::Arc::new(tokio::sync::RwLock::new(client)),
        session: std::sync::Arc::new(tokio::sync::RwLock::new(cli_session)),
        local_token: std::sync::Arc::new("local-loopback-token".into()),
        workdir: work.path().to_path_buf(),
    };
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local = format!("http://{}/mcp", l.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(l, kodehub_cli::agent::local_router(wrapped))
            .await
            .unwrap()
    });
    // the local endpoint has its own token: the hub's is not accepted there, nor is none
    let r = reqwest::Client::new()
        .post(&local)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
    let r = reqwest::Client::new()
        .post(&local)
        .bearer_auth(&t.pat)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);

    let from_gw = contract_suite(
        &gateway,
        &gw_token,
        &item_gw,
        "components/password-hashing",
        "code/hash_password",
    )
    .await;
    let from_cli = contract_suite(
        &local,
        "local-loopback-token",
        &item_cli,
        "components/credential-verification",
        "code/verify_credentials",
    )
    .await;

    // identical tool signatures: names, parameters and results, byte for byte
    assert_eq!(from_gw["tools/list"], from_cli["tools/list"]);
    assert_eq!(from_gw["initialize"], from_cli["initialize"]);
    let tools = from_gw["tools/list"].as_array().unwrap();
    for name in kodehub_core::tools::WORKFLOW_TOOLS {
        let def = tools
            .iter()
            .find(|t| t["name"] == json!(name))
            .unwrap_or_else(|| panic!("{name}"));
        assert!(
            def["inputSchema"].is_object() && def["outputSchema"].is_object(),
            "{name} declares parameters and results"
        );
    }
    assert_eq!(kodehub_core::tools::WORKFLOW_TOOLS.len(), 8);
    // and the same results: every call answered with the same shape on both
    assert_eq!(
        from_gw.keys().collect::<Vec<_>>(),
        from_cli.keys().collect::<Vec<_>>()
    );
    for (k, v) in &from_gw {
        if k == "tools/list" || k == "initialize" {
            continue;
        }
        assert_eq!(shape(v), shape(&from_cli[k]), "{k}: {v} vs {}", from_cli[k]);
    }
    assert_eq!(from_gw["0:intro"], from_cli["0:intro"]);
    assert_eq!(from_gw["unknown"], from_cli["unknown"]);
    // the difference is behind the scenes: through the CLI the checkout also became files
    assert_eq!(from_gw["7:checkout"]["files"].as_array().unwrap().len(), 4);
    let manifest = kodehub_cli::files::Manifest::load(work.path());
    assert_eq!(
        manifest.files.len(),
        from_cli["7:checkout"]["files"].as_array().unwrap().len()
    );
    assert!(manifest.files.len() > 4);
    for path in manifest.files.keys() {
        assert!(work.path().join(path).is_file(), "{path}");
    }
    // and the refusal of C-28 is a behaviour of the same tool, not another signature
    let r = call(&gateway, &t.pat, "claim", json!({})).await;
    assert_eq!(r["isError"], true);
    assert!(r["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("CLI-wrapped sub-agent"));
    t.stop().await;
}

#[test]
fn the_drift_check_fails_when_either_tool_list_differs() {
    let script = repo().join("scripts/check-mcp-drift.sh");
    let dir = tempfile::tempdir().unwrap();
    let cli = kodehub_cli::mcp::tool_list(&kodehub_cli::agent::local_options(None));
    let gateway = kodehub_cli::mcp::tool_list(&kodehub_server::routes::oauth::mcp_options());
    let write = |name: &str, v: &Vec<Value>| -> PathBuf {
        let p = dir.path().join(name);
        std::fs::write(&p, serde_json::to_string(v).unwrap()).unwrap();
        p
    };
    let check = |a: &Path, b: &Path, contract: Option<&Path>| -> (bool, String) {
        let mut c = Command::new("bash");
        c.arg(&script).arg(a).arg(b);
        if let Some(x) = contract {
            c.arg(x);
        }
        let o = c.output().unwrap();
        (o.status.success(), out(&o))
    };
    let contract = repo().join("docs/mcp-contract.json");
    let (a, b) = (write("cli.json", &cli), write("gateway.json", &gateway));
    // as built: the two lists and the recorded contract agree
    let (ok, text) = check(&a, &b, Some(&contract));
    assert!(ok, "{text}");
    assert!(text.contains("identical"), "{text}");

    let find =
        |v: &mut Vec<Value>, name: &str| v.iter().position(|t| t["name"] == json!(name)).unwrap();
    // a tool missing from one side
    let mut v = gateway.clone();
    let i = find(&mut v, "claim");
    v.remove(i);
    let (ok, text) = check(&a, &write("g1.json", &v), None);
    assert!(
        !ok && text
            .contains("tool `claim` is in the CLI's endpoint but not in the gateway's MCP service"),
        "{text}"
    );
    assert!(text.contains("workflow tool `claim` is missing"), "{text}");
    // a tool only one side has
    let mut v = cli.clone();
    v.push(json!({"name": "secret_extra", "description": "x", "inputSchema": {"type": "object"}}));
    let (ok, text) = check(&write("c2.json", &v), &b, None);
    assert!(!ok && text.contains("tool `secret_extra`"), "{text}");
    // a parameter that differs
    let mut v = cli.clone();
    let i = find(&mut v, "lock");
    v[i]["inputSchema"]["properties"]["force"] = json!({"type": "boolean"});
    let (ok, text) = check(&write("c3.json", &v), &b, None);
    assert!(
        !ok && text.contains("tool `lock`: parameters differ"),
        "{text}"
    );
    // a result that differs
    let mut v = gateway.clone();
    let i = find(&mut v, "checkout");
    v[i]["outputSchema"]["properties"]["files"] = json!({"type": "string"});
    let (ok, text) = check(&a, &write("g4.json", &v), None);
    assert!(
        !ok && text.contains("tool `checkout`: result differ"),
        "{text}"
    );
    // a renamed tool
    let mut v = gateway.clone();
    let i = find(&mut v, "submit_change");
    v[i]["name"] = json!("submit");
    let (ok, text) = check(&a, &write("g5.json", &v), None);
    assert!(
        !ok && text.contains("`submit_change`") && text.contains("`submit`"),
        "{text}"
    );
    // both sides changed together but the recorded contract was not: still a failure
    let mut v = cli.clone();
    let i = find(&mut v, "next_work");
    v[i]["inputSchema"]["properties"]["limit"] = json!({"type": "integer"});
    let both = write("both.json", &v);
    let (ok, text) = check(&both, &both, Some(&contract));
    assert!(
        !ok && text.contains("tool `next_work`: parameters differ")
            && text.contains("recorded contract"),
        "{text}"
    );
    let (ok, _) = check(&both, &both, None);
    assert!(ok, "without a contract the two agree");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_cli_fetches_verifies_and_pins_profiles() {
    let t = TestServer::start("s6profcli").await;
    let project = t.store.project_id().unwrap();
    let home = tempfile::tempdir().unwrap();
    configure(home.path(), &t.url, &t.pat, &project);
    let list = ok_json(kodehub(home.path()).args(["profile", "list"]));
    assert!(list["profiles"].as_array().unwrap().len() >= 4);
    let o = run(kodehub(home.path()).args(["profile", "fetch", "security"]));
    assert!(o.status.success(), "{}", out(&o));
    assert!(
        out(&o).contains("security@1.1.0: signature verified"),
        "{}",
        out(&o)
    );
    assert!(String::from_utf8_lossy(&o.stdout).contains("Check dependencies too"));
    // pinned: that version is what the CLI fetches and accepts from now on
    let o = run(kodehub(home.path()).args(["profile", "pin", "security", "1.0.0"]));
    assert!(o.status.success(), "{}", out(&o));
    let p = ok_json(kodehub(home.path()).args(["--json", "profile", "fetch", "security"]));
    assert_eq!(p["version"], "1.0.0");
    assert!(!p["body"]
        .as_str()
        .unwrap()
        .contains("Check dependencies too"));
    let o = run(kodehub(home.path()).args(["profile", "fetch", "security", "--version", "1.1.0"]));
    assert!(
        !o.status.success() && out(&o).contains("pinned to 1.0.0"),
        "{}",
        out(&o)
    );
    let o = run(kodehub(home.path()).args(["profile", "pin", "security", "latest"]));
    assert!(!o.status.success(), "a pin is an exact version");
    run(kodehub(home.path()).args(["profile", "unpin", "security"]));
    let p = ok_json(kodehub(home.path()).args(["--json", "profile", "fetch", "security"]));
    assert_eq!(p["version"], "1.1.0");
    let o = run(kodehub(home.path()).args(["profile", "fetch", "nobody"]));
    assert!(!o.status.success());
    t.stop().await;
}

/// One real agent, started the way the owner starts one (`make live-agent-test`, not part
/// of `make check`). `KODEHUB_LIVE_AGENT_COMMAND` is the shell command of any agent harness
/// that accepts a prompt with `-p` and an MCP configuration with `--mcp-config`; a shell
/// function works, because the CLI runs the command in the user's interactive shell.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_real_agent_started_by_the_cli_heartbeats_and_claims_one_item() {
    let Ok(agent) = std::env::var("KODEHUB_LIVE_AGENT_COMMAND") else {
        eprintln!("skipped: KODEHUB_LIVE_AGENT_COMMAND not set (make live-agent-test)");
        return;
    };
    let t = server("s6live").await;
    heartbeat_secs(&t, 5).await;
    let item = queue(&t, "code/hash_password").await;
    let project = t.store.project_id().unwrap();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    configure(home.path(), &t.url, &t.pat, &project);
    let prompt = "Use the kodehub MCP server. First call its tool named intro. Then call its tool named claim with no arguments, exactly once. Then answer with the key of the work item you were given and stop. Do not edit any file and do not call any other tool.";
    let command = format!(r#"{agent} -p '{prompt}' --mcp-config "$KODEHUB_MCP_CONFIG""#);
    // the user's own shell and profile: nothing about the shell is set here
    let mut c = Command::new(kodehub_bin());
    for k in [
        "KODEHUB_SERVER_URL",
        "KODEHUB_TOKEN",
        "KODEHUB_PROJECT",
        "KODEHUB_MCP_URL",
        "KODEHUB_MCP_TOKEN",
    ] {
        c.env_remove(k);
    }
    c.env("KODEHUB_HOME", home.path())
        .args(["agent", "start", "--name", "live", "--dir"])
        .arg(work.path())
        .arg("--")
        .arg(&command);
    let o = run(&mut c);
    eprintln!("--- the agent said ---\n{}", out(&o));
    assert!(o.status.success(), "the agent command failed");
    let s = sessions(&t).await.remove(0);
    eprintln!(
        "session: heartbeats {}, pid {}, program {}",
        s["heartbeats"], s["pid"], s["program"]
    );
    assert!(
        s["heartbeats"].as_i64().unwrap() >= 1,
        "a heartbeat arrived while the agent ran: {s}"
    );
    assert!(s["pid"].is_i64());
    let w = t.store.work_item(&item).await.unwrap();
    assert_eq!(w["state"], "claimed", "the agent claimed the item: {w}");
    assert_eq!(
        w["owner"],
        json!(format!("agent_sessions/{}", s["_key"].as_str().unwrap()))
    );
    assert!(out(&o).contains(&item), "and reported its key");
    t.stop().await;
}

/// C-1 / H-10: ending the wrapping CLI ends the agent it started and everything below it.
/// The command runs through a shell and starts further processes (as a shell function that
/// starts a harness does); a plain `kill` of the CLI leaves none of them behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ending_the_cli_ends_the_agent_and_its_children() {
    let t = server("s6term").await;
    heartbeat_secs(&t, 1).await;
    let project = t.store.project_id().unwrap();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    configure(home.path(), &t.url, &t.pat, &project);

    // a "harness" two levels below the shell the CLI starts, writing its pid where the test
    // can read it; it would run for five minutes
    let command =
        r#"sh -c 'sh -c "echo \$\$ > grandchild.pid; exec sleep 300" & echo $! > child.pid; wait'"#;
    let mut child = kodehub(home.path())
        .env("SHELL", "/bin/sh")
        .args(["agent", "start", "--name", "orphan-check", "--dir"])
        .arg(work.path())
        .arg("--")
        .arg(command)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid_of = |name: &str| -> Option<i32> {
        std::fs::read_to_string(work.path().join(name))
            .ok()
            .and_then(|s| s.trim().parse().ok())
    };
    wait_for("the harness is running", 20, || async {
        pid_of("grandchild.pid").is_some()
            && pid_of("child.pid").is_some()
            && sessions(&t)
                .await
                .first()
                .is_some_and(|s| s["heartbeats"].as_i64().unwrap_or(0) >= 1)
    })
    .await;
    let (kid, grandkid) = (
        pid_of("child.pid").unwrap(),
        pid_of("grandchild.pid").unwrap(),
    );
    assert!(unsafe { libc_kill(kid) } && unsafe { libc_kill(grandkid) });

    // a plain `kill` (SIGTERM) of the CLI, as a process manager or a closed terminal sends
    let status = Command::new("kill")
        .arg(child.id().to_string())
        .status()
        .unwrap();
    assert!(status.success());
    let exit = tokio::task::block_in_place(|| child.wait().unwrap());
    wait_for("every process the agent started is gone", 10, || async {
        !unsafe { libc_kill(kid) } && !unsafe { libc_kill(grandkid) }
    })
    .await;
    assert!(
        !exit.success(),
        "the CLI reports that the agent was stopped"
    );
    let mut stderr = String::new();
    use std::io::Read;
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(stderr.contains("stopping the agent"), "{stderr}");
    assert!(stderr.contains("heartbeat has stopped"), "{stderr}");
    t.stop().await;
}
