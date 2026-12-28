//! Groups of environments, their order and rules, and deploy scripts (D-190).
mod common;
use common::*;
use serde_json::{json, Value};

const KEY: &str = "deploy-key-not-real-7391";

async fn start(tag: &str, envs: Value) -> (TestServer, String) {
    let t = TestServer::start_with(tag, |st, _| st.dispatch = false).await;
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    set(&t, envs).await;
    let r = t.store.current_release().await.unwrap();
    (t, r)
}
fn scope(t: &TestServer) -> String {
    format!("/api/scopes/project:{}", t.store.project_id().unwrap())
}
async fn set(t: &TestServer, envs: Value) {
    let p = format!("{}/settings/environments", scope(t));
    t.uok("PUT", &p, Some(json!({"value": envs}))).await;
}
async fn deploy(t: &TestServer, r: &str, env: &str) -> Value {
    let b = json!({"release": r, "environment": env, "reason": "hotfix"});
    t.uok("POST", "/api/deployments", Some(b)).await
}
async fn get(t: &TestServer, v: &Value) -> Value {
    let k = v["deployment"]["_key"].as_str().unwrap();
    t.ok("GET", &format!("/api/deployments/{k}"), None).await
}
/// `name:state` of every part, in the order they were made.
fn parts(d: &Value) -> Vec<String> {
    d["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            format!(
                "{}:{}",
                p["environment"].as_str().unwrap(),
                p["state"].as_str().unwrap()
            )
        })
        .collect()
}
fn log<'a>(d: &'a Value, step: &str) -> &'a Value {
    let l = d["logs"].as_array().unwrap();
    &l.iter()
        .find(|l| l["step"] == step)
        .unwrap_or_else(|| panic!("no {step} in {d}"))["detail"]
}

#[tokio::test]
async fn one_environment_with_a_script_is_enough_and_the_key_is_never_shown() {
    let (t, r) = start("envsolo", json!([{"name": "My Laptop Directory", "scripts": {
        "deploy": "ls; echo \"key $KODEHUB_DEPLOY_CREDENTIAL\"; echo \"kodehub: url=http://localhost/$KODEHUB_RELEASE\"; echo \"db [$KODEHUB_ARANGO_PASSWORD]\"",
        "after": "test \"$KODEHUB_ENVIRONMENT\" = 'My Laptop Directory'"}}])).await;
    let project = format!("project:{}", t.store.project_id().unwrap());
    let c = json!({"scope": project, "kind": "deploy_key", "secret": KEY,
                   "provider": "deploy:my-laptop-directory-default"});
    t.uok("POST", "/api/credentials", Some(c)).await;
    let v = t
        .uok(
            "POST",
            "/api/deployments",
            Some(json!({"release": r, "environment": "My Laptop Directory"})),
        )
        .await;
    assert_eq!(v["deployed"], true, "{v}");
    let d = get(&t, &v).await;
    let s = log(&d, "script deploy");
    let out = s["output"].as_str().unwrap();
    assert!(out.contains("key [hidden]") && out.contains("db []"), "{s}");
    assert!(
        s["reported"]["url"]
            .as_str()
            .unwrap()
            .starts_with("http://localhost/"),
        "{s}"
    );
    assert!(!d.to_string().contains(KEY));
    // releases start here, so this one stays open
    assert_eq!(t.store.get_node(&r).await.unwrap()["state"], "open");
}

#[tokio::test]
async fn a_group_goes_in_order_and_what_is_required_decides() {
    // three rings; Live needs two environments, and stops when that cannot be had any more
    let live = |fail: &str, required: Value| {
        json!([
            {"name": "Trial", "from": []},
            {"name": "Live", "group": true, "required": required,
             "from": [{"from": "Trial", "checks": ["build"]}],
             "scripts": {"deploy": format!("case \"$KODEHUB_ENVIRONMENT\" in {fail}) exit 7;; esac; echo \"$KODEHUB_GROUP $KODEHUB_PART/$KODEHUB_PARTS\"")}},
            {"name": "P1", "group": true, "in": "Live"},
            {"name": "aws-1", "in": "P1", "max_releases": 1}, {"name": "office", "in": "P1"},
            {"name": "P2", "in": "Live", "requires_human_approval": true},
            {"name": "P3", "in": "Live"},
        ])
    };
    let (t, r) = start("envgroups", live("office", json!(2))).await;
    // promotion follows the edge into the group, and only the group
    let p = |env: &str| json!({"release": r, "environment": env});
    let (s, v) = t.ui("POST", "/api/deployments", Some(p("Live"))).await;
    assert!(s == 400 && v.to_string().contains("Trial"), "{v}");
    let (s, v) = t.ui("POST", "/api/deployments", Some(p("P3"))).await;
    assert!(
        s == 400 && v.to_string().contains("reached through Live"),
        "{v}"
    );
    t.uok("POST", "/api/deployments", Some(p("Trial"))).await;
    let v = t.uok("POST", "/api/deployments", Some(p("Live"))).await;
    // P1 failed (office), which Live can do without; P2 waits for a person
    assert_eq!(v["waiting"], true, "{v}");
    let d = get(&t, &v).await;
    assert_eq!(parts(&d), ["P1:failed", "P2:awaiting_approval"], "{d}");
    let p2 = d["parts"][1]["_key"].as_str().unwrap();
    let a = t
        .uok("POST", &format!("/api/deployments/{p2}/approve"), None)
        .await;
    assert_eq!(a["deployed"], true, "{a}");
    let d = get(&t, &v).await;
    assert_eq!(
        parts(&d),
        ["P1:failed", "P2:succeeded", "P3:succeeded"],
        "{d}"
    );
    assert_eq!(d["state"], "succeeded");
    assert_eq!(d["gate"]["without"], json!(["P1"]));
    let p3 = t
        .ok(
            "GET",
            &format!(
                "/api/deployments/{}",
                d["parts"][2]["_key"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(log(&p3, "script deploy")["output"], "Live 3/3\n");
    // beyond where releases start it is frozen, and it runs in the environments and the group
    assert_eq!(t.store.get_node(&r).await.unwrap()["state"], "frozen");
    let runs = t.store.running_in(&r).await.unwrap();
    for e in ["Trial", "Live", "aws-1", "P2", "P3"] {
        assert!(runs.contains(&e.to_string()), "{e}: {runs:?}");
    }

    // every member is required: the first failure spares the rest, and a retry goes on from it
    set(&t, live("aws-1", Value::Null)).await;
    let v = deploy(&t, &r, "Live").await;
    assert_eq!(v["deployed"], false);
    let d = get(&t, &v).await;
    assert_eq!(parts(&d), ["P1:failed"], "{d}");
    assert_eq!(d["state"], "failed");
    set(&t, live("nothing", Value::Null)).await;
    let k = d["_key"].as_str().unwrap();
    let v = t
        .uok("POST", &format!("/api/deployments/{k}/retry"), None)
        .await;
    let d = get(&t, &v).await;
    assert_eq!(parts(&d), ["P1:succeeded", "P2:awaiting_approval"], "{d}");
    // giving up on the part a person will not sign ends the group's deployment too
    let p2 = d["parts"][1]["_key"].as_str().unwrap();
    t.uok("POST", &format!("/api/deployments/{p2}/cancel"), None)
        .await;
    let d = get(&t, &v).await;
    assert_eq!(d["state"], "failed", "{d}");
}

#[tokio::test]
async fn blue_and_green_take_turns_and_together_goes_to_all() {
    let (t, r) = start("envblue", json!([
        {"name": "Site", "group": true, "sequence": "rotate", "reach": 1, "scripts": {"deploy": "echo $KODEHUB_ENVIRONMENT"}},
        {"name": "blue", "in": "Site"}, {"name": "green", "in": "Site"},
        {"name": "Mirrors", "group": true, "sequence": "together", "required": 2, "scripts": {"deploy": "test $KODEHUB_ENVIRONMENT != m2"}},
        {"name": "m1", "in": "Mirrors"}, {"name": "m2", "in": "Mirrors"}, {"name": "m3", "in": "Mirrors"}])).await;
    for want in ["blue", "green", "blue"] {
        let v = deploy(&t, &r, "Site").await;
        assert_eq!(v["deployed"], true, "{v}");
        assert_eq!(parts(&get(&t, &v).await), [format!("{want}:succeeded")]);
    }
    let v = deploy(&t, &r, "Mirrors").await;
    assert_eq!(v["deployed"], true, "{v}");
    let d = get(&t, &v).await;
    assert_eq!(
        parts(&d),
        ["m1:succeeded", "m2:failed", "m3:succeeded"],
        "{d}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_run_on_your_own_machine_and_an_agents_script_waits_for_a_person() {
    let (t, r) = start(
        "envown",
        json!([
            {"name": "Home", "group": true, "run_on": "own_machine", "scripts": {"deploy": "true"}},
            {"name": "nas", "in": "Home"}, {"name": "pi", "in": "Home"}]),
    )
    .await;
    let v = deploy(&t, &r, "Home").await;
    let d = get(&t, &v).await;
    assert_eq!(parts(&d), ["nas:waiting_for_machine"], "{d}");
    let nas = d["parts"][0]["_key"].as_str().unwrap().to_string();
    let path = |k: &str, what: &str| format!("/api/deployments/{k}/{what}");
    // values can be added at any time; how it ended is said by who took it
    t.ok(
        "POST",
        &path(&nas, "report"),
        Some(json!({"values": {"traffic": "10%"}})),
    )
    .await;
    // an agent does not run scripts, unless a person made it a worker
    let (s, _) = t.req("POST", &path(&nas, "take"), None).await;
    assert_eq!(s, 403);
    let (s, _) = t
        .ui("POST", &path(&nas, "report"), Some(json!({"ok": true})))
        .await;
    assert_eq!(s, 400, "nobody took it yet");
    let got = t.uok("POST", &path(&nas, "take"), None).await;
    assert_eq!(got["steps"][0]["script"], "true");
    assert_eq!(got["steps"][0]["vars"]["KODEHUB_PARTS"], "2");
    let (s, _) = t.ui("POST", &path(&nas, "take"), None).await;
    assert_eq!(s, 409, "one machine takes it");
    let (s, _) = t
        .req("POST", &path(&nas, "report"), Some(json!({"ok": true})))
        .await;
    assert_eq!(s, 403);
    t.uok("POST", &path(&nas, "report"), Some(json!({"ok": true})))
        .await;
    let d = get(&t, &v).await;
    assert_eq!(
        parts(&d),
        ["nas:succeeded", "pi:waiting_for_machine"],
        "{d}"
    );

    // the command does the same, with a worker's token: files, script, report
    let w = t
        .uok(
            "POST",
            "/api/agent-users",
            Some(json!({"name": "pi", "worker": true})),
        )
        .await;
    let key = w["key"].as_str().unwrap();
    let project = t.store.project_id().unwrap();
    let b = json!({"agent": key, "name": "pi", "projects": [project], "permission": "write"});
    let tok = t.uok("POST", "/api/tokens", Some(b)).await;
    let home = tempfile::tempdir().unwrap();
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/kodehub");
    assert!(bin.exists(), "run `cargo build --bins` first");
    let go = |args: &[&str]| {
        let mut c = std::process::Command::new(&bin);
        c.args(args)
            .env("KODEHUB_HOME", home.path())
            .env("KODEHUB_SERVER_URL", &t.url)
            .env("KODEHUB_TOKEN", tok["token"].as_str().unwrap())
            .env("KODEHUB_PROJECT", &project);
        let o = tokio::task::block_in_place(|| c.output().unwrap());
        let text = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
        (o.status.success(), text.to_string())
    };
    let (ok, out) = go(&["deploy-here", "pi", "--show"]);
    assert!(ok && out.contains("deploy (set on Home)"), "{out}");
    let (ok, out) = go(&["deploy-here", "pi"]);
    assert!(ok && out.contains("runs in pi"), "{out}");
    let d = get(&t, &v).await;
    assert_eq!(parts(&d), ["nas:succeeded", "pi:succeeded"], "{d}");
    assert_eq!(d["state"], "succeeded");

    // an agent writes a script; it changes nothing until a person puts it to use
    let b = json!({"step": "after", "script": "echo done"});
    t.ok("POST", "/api/environments/Home/scripts", Some(b))
        .await;
    let envs = t.ok("GET", "/api/environments", None).await;
    assert_eq!(envs[0]["proposed_scripts"]["after"]["text"], "echo done");
    assert_eq!(envs[1]["scripts_in_force"], json!({"deploy": "Home"}));
    let (s, _) = t
        .req("DELETE", "/api/environments/Home/scripts/after", None)
        .await;
    assert_eq!(s, 403, "a person decides");
    t.uok("DELETE", "/api/environments/Home/scripts/after", None)
        .await;
    let envs = t.ok("GET", "/api/environments", None).await;
    assert!(envs[0]["proposed_scripts"]["after"].is_null(), "{envs}");
    // an agent does not change the environments themselves
    let p = format!("{}/settings/environments", scope(&t));
    let (s, _) = t
        .req("PUT", &p, Some(json!({"value": [{"name": "x"}]})))
        .await;
    assert_eq!(s, 403);
}
