//! Gaps found by the review of the build (D-133 to D-141), checked through the API: a hub
//! named at creation (N-15), a release's whole label and its unknown properties (REL-11,
//! N-2), inherited properties that are read where they are used (N-5), images of documents in
//! object storage (DOC-3), the documentation rule for agents outside the hub (DOC-5, DOC-8),
//! the hub-wide agent configuration (admin only), the example project by a relative path, a
//! change from Git carried to coding work (C-20), and locks that bind every writer (F-2).
mod common;

use base64::Engine as _;
use common::*;
use serde_json::{json, Value};

async fn server(prefix: &str) -> TestServer {
    let t = TestServer::start_with(prefix, |st, _| st.dispatch = false).await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    t
}

fn enc(s: &str) -> String {
    s.replace('/', "%2F")
}

/// What the CLI does before it starts an agent: a session with its own credential.
async fn wrap(t: &TestServer, name: &str) -> (String, String) {
    let (s, v) = t
        .req(
            "POST",
            "/api/agent-sessions",
            Some(json!({"pid": 4242, "host": "test", "command": "agent", "name": name})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    (
        v["token"].as_str().unwrap().to_string(),
        v["session"].as_str().unwrap().to_string(),
    )
}

/// One MCP tool call over HTTP as the remote agent; returns (is_error, text).
async fn mcp(t: &TestServer, token: &str, name: &str, args: Value) -> (bool, String) {
    let r: Value = reqwest::Client::new()
        .post(format!("{}/mcp", t.url))
        .bearer_auth(token)
        .header("x-kodehub-project", t.store.project_id().unwrap())
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": name, "arguments": args}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    (
        r["result"]["isError"] != false,
        r["result"]["content"][0]["text"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| r.to_string()),
    )
}

async fn member_hub(t: &TestServer, member: &str) -> Vec<String> {
    t.store
        .db
        .aql_raw(
            "FOR e IN has_member FILTER e._to == @m RETURN e._from",
            json!({"m": member}),
        )
        .await
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

async fn count_of(t: &TestServer, hub: &str) -> i64 {
    let hubs = t.uok("GET", "/api/hubs", None).await;
    hubs["hubs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["_key"] == hub || h["key"] == hub)
        .unwrap_or_else(|| panic!("hub {hub} in {hubs}"))["member_count"]
        .as_i64()
        .unwrap()
}

/// N-15: a user, an org, a project and a remote agent are created in the hub that is named,
/// in one step; the hub must exist and be of the right kind; without one it is the top hub.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_node_is_created_in_the_hub_that_is_named() {
    let t = server("gaphub").await;
    for (parent, name) in [
        ("users", "sales"),
        ("orgs", "partners"),
        ("projects", "internal"),
        ("remote_agents", "ci"),
    ] {
        t.uok(
            "POST",
            "/api/hubs",
            Some(json!({"parent": parent, "name": name})),
        )
        .await;
    }
    let top_users = count_of(&t, "users").await;

    // a person signs up into the sales hub
    let (s, v) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(
                json!({"username": "sally", "password": "sally-password-1", "hub": "users.sales"}),
            ),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(member_hub(&t, "users/sally").await, ["hubs/users.sales"]);
    assert_eq!(count_of(&t, "users.sales").await, 1);
    assert_eq!(
        count_of(&t, "users").await,
        top_users,
        "not counted in the top hub as well"
    );

    // an org, a project and a remote agent, each in its named hub
    let org = t
        .uok(
            "POST",
            "/api/orgs",
            Some(json!({"name": "Partner One", "hub": "orgs.partners"})),
        )
        .await;
    let org_id = org["_id"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("orgs/{}", org["_key"].as_str().unwrap()));
    assert_eq!(member_hub(&t, &org_id).await, ["hubs/orgs.partners"]);
    let proj = t
        .uok(
            "POST",
            "/api/projects",
            Some(json!({"name": "Inside", "hub": "projects.internal"})),
        )
        .await;
    let proj_key = proj["_key"]
        .as_str()
        .or(proj["id"].as_str())
        .unwrap_or_else(|| panic!("{proj}"))
        .to_string();
    assert_eq!(
        member_hub(&t, &format!("projects/{proj_key}")).await,
        ["hubs/projects.internal"]
    );
    let agent = t
        .uok(
            "POST",
            "/api/agent-users",
            Some(json!({"name": "builder", "hub": "remote_agents.ci"})),
        )
        .await;
    let agent_key = agent["key"]
        .as_str()
        .unwrap_or_else(|| panic!("{agent}"))
        .to_string();
    assert_eq!(
        member_hub(&t, &format!("remote_agents/{agent_key}")).await,
        ["hubs/remote_agents.ci"]
    );
    assert_eq!(count_of(&t, "remote_agents.ci").await, 1);

    // a hub of another kind, and a hub that does not exist, are refused and nothing is made
    let (s, v) = t
        .ui(
            "POST",
            "/api/orgs",
            Some(json!({"name": "Wrong Place", "hub": "users.sales"})),
        )
        .await;
    assert!(s == 400 || s == 404, "{s} {v}");
    let (s, v) = t
        .ui(
            "POST",
            "/api/projects",
            Some(json!({"name": "Nowhere", "hub": "projects.missing"})),
        )
        .await;
    assert!(s == 400 || s == 404, "{s} {v}");
    let orgs = t.uok("GET", "/api/orgs", None).await;
    assert!(!orgs.to_string().contains("Wrong Place"), "{orgs}");
    let projects = t.uok("GET", "/api/projects", None).await;
    assert!(!projects.to_string().contains("Nowhere"), "{projects}");

    // with no hub named, the top hub
    let (s, v) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(json!({"username": "tom", "password": "tom-password-12"})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(member_hub(&t, "users/tom").await, ["hubs/users"]);
    t.stop().await;
}

/// REL-11, REL-12, N-2: a release's label is given whole (`version`), with a pre-release and
/// build metadata; `1.2.3a` is read as the pre-release `a`; a property a release does not
/// have is refused, not dropped; an open release is relabelled the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_release_takes_its_whole_label_and_refuses_what_it_does_not_know() {
    let t = server("gaprel").await;
    let made = t
        .uok(
            "POST",
            "/api/releases",
            Some(json!({"version": "3.1.0-beta.2+win64"})),
        )
        .await;
    assert_eq!(made["label"], "3.1.0-beta.2+win64", "{made}");
    assert_eq!(
        (&made["major"], &made["minor"], &made["patch"]),
        (&json!(3), &json!(1), &json!(0))
    );
    assert_eq!(made["prerelease"], "beta.2");
    assert_eq!(made["build_metadata"], "win64");
    let key = made["_key"].as_str().unwrap().to_string();

    // an open release is relabelled; its build metadata goes when the new label has none
    let again = t
        .uok(
            "PATCH",
            &format!("/api/releases/{key}"),
            Some(json!({"version": "3.1.0-rc.1"})),
        )
        .await;
    assert_eq!(again["label"], "3.1.0-rc.1", "{again}");
    assert!(again.get("build_metadata").is_none_or(Value::is_null));

    // the short form. Opening it freezes the release before it (one stream, D-142), which
    // is why that one was relabelled first
    let short = t
        .uok("POST", "/api/releases", Some(json!({"version": "3.2.1a"})))
        .await;
    assert_eq!(short["label"], "3.2.1-a", "{short}");
    assert_eq!(short["prerelease"], "a");
    let (s, v) = t
        .ui(
            "PATCH",
            &format!("/api/releases/{key}"),
            Some(json!({"version": "3.1.0-rc.2"})),
        )
        .await;
    assert_eq!(s, 409, "a frozen release is not relabelled: {v}");
    let key = short["_key"].as_str().unwrap().to_string();

    // what is refused
    for (method, path, body, needle) in [
        (
            "POST",
            "/api/releases".to_string(),
            json!({"version": "4.0.0", "codename": "walrus"}),
            "`codename` is not a property of a release",
        ),
        (
            "PATCH",
            format!("/api/releases/{key}"),
            json!({"nickname": "x"}),
            "`nickname` is not a property of a release",
        ),
        (
            "POST",
            "/api/releases".to_string(),
            json!({"version": "4.0.0", "major": 4}),
            "either `version` or the separate label properties",
        ),
        (
            "POST",
            "/api/releases".to_string(),
            json!({"version": "four"}),
            "",
        ),
        (
            "POST",
            "/api/releases".to_string(),
            json!({"version": 4}),
            "is text",
        ),
    ] {
        let (s, v) = t.ui(method, &path, Some(body.clone())).await;
        assert_eq!(s, 400, "{body}: {v}");
        assert!(v["error"].as_str().unwrap().contains(needle), "{body}: {v}");
    }
    let all = t.uok("GET", "/api/releases", None).await;
    assert!(
        !all.to_string().contains("4.0.0"),
        "nothing was made: {all}"
    );
    t.stop().await;
}

/// N-5, N-11: inherited properties are read where they are used. A node's read carries the
/// resolved values with their source; the Design graph's nodes carry their colour; the
/// caller's time zone comes with `/api/me`; a remote agent's own rate limit bounds its calls.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inherited_properties_are_read_where_they_are_used() {
    let t = server("gapinh").await;
    let map = t.uok("GET", "/api/map", None).await;
    let nodes = map["nodes"].as_array().unwrap();
    let container = nodes
        .iter()
        .find(|n| n["level"] == "container")
        .unwrap_or_else(|| panic!("{map}"))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let component = nodes
        .iter()
        .find(|n| n["level"] == "component" && n["parent"] == json!(container))
        .expect("a component of the container")["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        nodes.iter().all(|n| n.get("color").is_none()),
        "no colour was chosen anywhere yet"
    );

    // a colour on the container reaches its components; the read says where it comes from
    t.uok(
        "PUT",
        "/api/inherited",
        Some(json!({"id": container, "property": "color", "value": "#3366cc"})),
    )
    .await;
    let n = t
        .uok("GET", &format!("/api/node?id={}", enc(&component)), None)
        .await;
    assert_eq!(n["inherited"]["color"]["value"], "#3366cc", "{n}");
    assert_eq!(n["inherited"]["color"]["source"], json!(container), "{n}");
    let map = t.uok("GET", "/api/map", None).await;
    let of = |id: &str| -> Value {
        map["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(of(&container)["color"], "#3366cc");
    assert_eq!(of(&container)["color_inherited"], false);
    assert_eq!(of(&component)["color"], "#3366cc");
    assert_eq!(of(&component)["color_inherited"], true);
    assert_eq!(of(&component)["color_source"], json!(container));
    // its own colour wins
    t.uok(
        "PUT",
        "/api/inherited",
        Some(json!({"id": component, "property": "color", "value": "teal"})),
    )
    .await;
    let map = t.uok("GET", "/api/map", None).await;
    let c = map["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == json!(component))
        .unwrap();
    assert_eq!(
        (&c["color"], &c["color_inherited"]),
        (&json!("teal"), &json!(false))
    );

    // the same through MCP, as an agent reads and sets it
    let (err, text) = mcp(&t, &t.pat, "get_inherited", json!({"id": component})).await;
    assert!(!err && text.contains("teal"), "{text}");
    // a remote agent reads them; setting one is not its to do (D-061: it changes no code,
    // build or presentation), the hub's own agents and people do
    let (err, text) = mcp(
        &t,
        &t.pat,
        "set_inherited",
        json!({"id": component, "property": "color"}),
    )
    .await;
    assert!(err && text.contains("403"), "{text}");
    t.uok(
        "PUT",
        "/api/inherited",
        Some(json!({"id": component, "property": "color"})),
    )
    .await;
    let (err, text) = mcp(&t, &t.pat, "get_inherited", json!({"id": component})).await;
    assert!(
        !err && text.contains("#3366cc") && !text.contains("teal"),
        "{text}"
    );
    let (err, text) = mcp(&t, &t.pat, "list_hubs", json!({"kind": "users"})).await;
    assert!(!err && text.contains("member_count"), "{text}");
    let (err, text) = mcp(&t, &t.pat, "get_build_targets", json!({"node": container})).await;
    assert!(!err, "{text}");

    // the time zone: the cluster's default, then the user's own
    t.uok(
        "PUT",
        "/api/cluster/defaults",
        Some(json!({"defaults": {"time_zone": "Europe/Zurich"}})),
    )
    .await;
    let me = t.uok("GET", "/api/me", None).await;
    assert_eq!(me["time_zone"]["value"], "Europe/Zurich", "{me}");
    t.uok(
        "PUT",
        "/api/global/inherited",
        Some(json!({"id": "users/tester", "property": "time_zone", "value": "Asia/Tokyo"})),
    )
    .await;
    let me = t.uok("GET", "/api/me", None).await;
    assert_eq!(me["time_zone"]["value"], "Asia/Tokyo", "{me}");
    assert_eq!(me["time_zone"]["source"], "users/tester", "{me}");

    // a remote agent's own rate limit bounds its calls, whatever the project's setting says
    let agent_id = t.store.authenticate(&t.pat).await.unwrap().id();
    assert!(agent_id.starts_with("remote_agents/"), "{agent_id}");
    t.uok(
        "PUT",
        "/api/global/inherited",
        Some(json!({"id": agent_id, "property": "rate_limit", "value": 3})),
    )
    .await;
    let mut refused = None;
    for i in 0..8 {
        let (s, v) = t.req("GET", "/api/requirements", None).await;
        if s == 429 {
            refused = Some((i, v));
            break;
        }
        assert_eq!(s, 200, "{v}");
    }
    let (after, v) = refused.expect("the agent's own limit of 3 a minute stops it");
    assert!(after <= 3, "stopped after {after} calls: {v}");
    assert!(v.to_string().contains("rate"), "{v}");
    // the limit is the agent's: cleared, the project's far higher limit applies again
    t.uok(
        "PUT",
        "/api/global/inherited",
        Some(json!({"id": agent_id, "property": "rate_limit"})),
    )
    .await;
    let (s, v) = t.req("GET", "/api/requirements", None).await;
    assert_eq!(s, 200, "{v}");
    t.stop().await;
}

// a 1×1 PNG
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

/// DOC-3: a document's image is kept in object storage, referred to by its content hash, and
/// served by the hub to a signed-in reader. Anything that is not an image is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_documents_image_is_kept_in_object_storage() {
    let t = server("gapimg").await;
    let up = t
        .uok("POST", "/api/documents/images", Some(json!({"data": PNG})))
        .await;
    let name = up["name"].as_str().unwrap().to_string();
    assert!(name.ends_with(".png") && name.len() > 60, "{up}");
    assert_eq!(up["ref"], json!(format!("object:{name}")), "{up}");
    assert_eq!(up["content_type"], "image/png");
    // the same bytes are the same object
    let again = t
        .uok(
            "POST",
            "/api/documents/images",
            Some(json!({"data": format!("data:image/png;base64,{PNG}")})),
        )
        .await;
    assert_eq!(again["name"], json!(name));

    // a document refers to it; the rendered page points at the hub's route
    let saved = t
        .uok(
            "PUT",
            "/api/documents",
            Some(json!({"node": "project",
                        "body": format!("# Overview\n\n![the layout](object:{name})\n\n![bad](object:../../etc/passwd)\n")})),
        )
        .await;
    let html = saved["html"].as_str().unwrap();
    assert!(
        html.contains(&format!("src=\"/api/documents/images/{name}\"")),
        "{html}"
    );
    assert!(!html.contains("passwd"), "{html}");
    let stored = t
        .store
        .db
        .aql_raw(
            "FOR v IN doc_versions FILTER v._id == @id RETURN v",
            json!({"id": saved["version"]}),
        )
        .await
        .unwrap();
    let stored = json!(stored);
    assert!(
        stored.to_string().contains(&format!("](object:{name})")),
        "the document keeps the reference, not the bytes: {stored}"
    );

    // served with its type, to a signed-in caller only
    let http = reqwest::Client::new();
    let url = format!("{}/api/documents/images/{name}", t.url);
    let r = http.get(&url).bearer_auth(&t.session).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "image/png");
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    let bytes = r.bytes().await.unwrap();
    assert_eq!(
        bytes.as_ref(),
        base64::engine::general_purpose::STANDARD
            .decode(PNG)
            .unwrap()
            .as_slice()
    );
    assert_eq!(http.get(&url).send().await.unwrap().status(), 401);
    let (s, _) = t.ui("GET", "/api/documents/images/nope.png", None).await;
    assert!(s == 400 || s == 404, "{s}");

    // not an image, not base64, too large
    let text = base64::engine::general_purpose::STANDARD.encode("<svg onload=alert(1)>");
    let big = base64::engine::general_purpose::STANDARD.encode({
        let mut b = base64::engine::general_purpose::STANDARD
            .decode(PNG)
            .unwrap();
        b.resize(1024 * 1024 + 1, 0);
        b
    });
    for data in [text, "not base64 at all!".to_string(), big] {
        let (s, v) = t
            .ui("POST", "/api/documents/images", Some(json!({"data": data})))
            .await;
        assert_eq!(s, 400, "{v}");
    }
    // an agent uploads through MCP
    let (err, text) = mcp(&t, &t.pat, "upload_document_image", json!({"data": PNG})).await;
    assert!(!err && text.contains(&name), "{text}");
    t.stop().await;
}

/// DOC-5 and DOC-8 for agents the CLI wraps: the session doing coding work is refused a
/// node's document; a session that claimed the documentation item writes it, and the item is
/// done with that.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_coding_agent_never_writes_the_document_and_the_documentation_item_closes() {
    let t = server("gapdoc").await;
    let map = t.uok("GET", "/api/map", None).await;
    let component = map["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["level"] == "component")
        .expect("the seed has a component")["id"]
        .as_str()
        .unwrap()
        .to_string();

    // a coding agent holds a coding item
    let (coder, coder_session) = wrap(&t, "coder").await;
    let item = t
        .ok(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement",
                        "target": t.q("code/hash_password"),
                        "acceptance_tests": ["tests/test_hashes_are_salted_argon2id"]})),
        )
        .await["_key"]
        .as_str()
        .unwrap()
        .to_string();
    let (s, v) = t
        .req_as(
            Some(&coder),
            "POST",
            "/api/workflow/claim",
            Some(json!({"work_item": item})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    for method in ["POST", "PUT"] {
        let (s, v) = t
            .req_as(
                Some(&coder),
                method,
                "/api/documents",
                Some(json!({"node": component, "body": "I wrote the code and its prose."})),
            )
            .await;
        assert_eq!(s, 403, "{method}: {v}");
        let why = v["error"].as_str().unwrap();
        assert!(
            why.contains("never by the agent that changes the code") && why.contains(&item),
            "{why}"
        );
    }
    let doc = t
        .uok(
            "GET",
            &format!("/api/documents?node={}", enc(&component)),
            None,
        )
        .await;
    assert!(
        doc["document"].is_null() || doc["body"].is_null(),
        "nothing was written: {doc}"
    );

    // a documentation item for the node, taken by a second agent started with the
    // documentation profile
    let doc_item = t
        .store
        .enqueue(&kodehub_store::queue::NewWorkItem {
            project: t.store.project_id().unwrap(),
            agent_type: "documentation".into(),
            kind: "document_node".into(),
            target: Some(component.clone()),
            requested_by: Some("users/tester".into()),
            ..Default::default()
        })
        .await
        .unwrap()["_key"]
        .as_str()
        .unwrap()
        .to_string();
    let (writer, writer_session) = wrap(&t, "documenter").await;
    let (s, v) = t
        .req_as(
            Some(&writer),
            "POST",
            "/api/workflow/claim",
            Some(json!({"work_item": doc_item})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = t
        .req_as(
            Some(&writer),
            "POST",
            "/api/documents",
            Some(json!({"node": component, "body": "Hashes and checks passwords."})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["completed_work_item"], json!(doc_item), "{v}");
    let done = t.store.work_item(&doc_item).await.unwrap();
    assert_eq!(done["state"], "done", "{done}");
    assert!(
        done.to_string()
            .contains(&format!("agent_sessions/{writer_session}")),
        "done by the session that wrote the document: {done}"
    );
    assert!(done["result"]["document"].is_string(), "{done}");
    // the coding item is untouched and still the coder's
    let held = t.store.work_item(&item).await.unwrap();
    assert_eq!(held["state"], "claimed");
    assert_eq!(
        held["owner"],
        json!(format!("agent_sessions/{coder_session}"))
    );
    t.stop().await;
}

/// The hub-wide agent configuration (which backend every project's agents use by default) is
/// the system admin's: another signed-in person and a remote agent are refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_hub_wide_agent_configuration_is_the_admins() {
    let t = server("gapadm").await;
    let (s, other) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(json!({"username": "second", "password": "second-password-1"})),
        )
        .await;
    assert_eq!(s, 200, "{other}");
    let second = other["token"].as_str().unwrap().to_string();
    let before = t.uok("GET", "/api/settings", None).await;
    let http = reqwest::Client::new();
    for token in [&second, &t.pat] {
        let r = http
            .patch(format!("{}/api/settings/agents", t.url))
            .header("Origin", "http://localhost:1420")
            .bearer_auth(token)
            .json(&json!({"backend": "api"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403, "{}", r.text().await.unwrap());
    }
    let after = t.uok("GET", "/api/settings", None).await;
    assert_eq!(after["agents"]["backend"], before["agents"]["backend"]);
    // the admin may
    let r = http
        .patch(format!("{}/api/settings/agents", t.url))
        .header("Origin", "http://localhost:1420")
        .bearer_auth(&t.session)
        .json(&json!({"backend": "recorded"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    t.stop().await;
}

/// The web application loads the example by a relative path: it is found under the
/// installation's own directory, wherever the hub was started from.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_example_is_found_by_its_relative_path() {
    assert!(
        !std::path::Path::new("examples/auth-poc").is_dir(),
        "the test does not run where the relative path resolves by itself"
    );
    let found = kodehub_server::routes::graph::seed_dir("examples/auth-poc");
    assert!(
        found.is_absolute() && found.join("seed.json").is_file() || found.is_dir(),
        "{found:?}"
    );
    assert_eq!(
        kodehub_server::routes::graph::seed_dir("/somewhere/else"),
        std::path::PathBuf::from("/somewhere/else")
    );
    let t = TestServer::start_with("gapseed", |st, _| st.dispatch = false).await;
    let r = t
        .uok(
            "POST",
            "/api/seed",
            Some(json!({"path": "examples/auth-poc"})),
        )
        .await;
    assert!(r.is_object(), "{r}");
    let map = t.uok("GET", "/api/map", None).await;
    assert!(map["nodes"].as_array().unwrap().len() > 5, "{map}");
    let (s, v) = t
        .ui("POST", "/api/seed", Some(json!({"path": "examples/none"})))
        .await;
    assert!(s >= 400, "{v}");
    t.stop().await;
}

/// C-20: a change found in Git is decided (apply, adapt, reject) and, unless rejected, carried
/// to coding work that names the nodes, the content and the tests that must pass. The decision
/// itself changes no code.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_from_git_is_decided_and_carried_to_coding_work() {
    let t = server("gapgit").await;
    let releases = t.uok("GET", "/api/releases", None).await;
    let label = releases
        .as_array()
        .or(releases["releases"].as_array())
        .unwrap()[0]["label"]
        .as_str()
        .unwrap()
        .to_string();
    let node = t.q("code/hash_password");
    let versions_before = t
        .store
        .db
        .aql_raw("RETURN LENGTH(code_versions)", json!({}))
        .await
        .unwrap();
    let mut pulled = vec![];
    for (commit, content) in [
        (
            "aaaa111122223333",
            "fn hash_password() { /* from git, one */ }",
        ),
        (
            "bbbb111122223333",
            "fn hash_password() { /* from git, two */ }",
        ),
        (
            "cccc111122223333",
            "fn hash_password() { /* from git, three */ }",
        ),
    ] {
        let (s, v) = t
            .req(
                "POST",
                "/api/sync/pull",
                Some(json!({"commit": commit, "based_on_release": label,
                            "files": [{"path": "src/passwords/hash_password.rs", "action": "modified",
                                       "node": node, "content": content}]})),
            )
            .await;
        assert_eq!(s, 200, "{v}");
        let key = v["work_item"]
            .as_str()
            .or(v["item"]["_key"].as_str())
            .or(v["_key"].as_str())
            .unwrap_or_else(|| panic!("{v}"))
            .to_string();
        pulled.push(key);
    }
    let w = t.store.work_item(&pulled[0]).await.unwrap();
    assert_eq!(w["kind"], "git_change");
    assert_eq!(
        w["target"],
        json!(node),
        "the item names what it is about: {w}"
    );
    assert!(
        !w["acceptance_tests"].as_array().unwrap().is_empty(),
        "and the tests of that node: {w}"
    );

    // apply: coding work with the file as it came
    let out = t
        .uok(
            "POST",
            &format!("/api/sync/changes/{}/decision", pulled[0]),
            Some(json!({"decision": "apply"})),
        )
        .await;
    let queued = out["queued"]
        .as_str()
        .expect("coding work was queued")
        .to_string();
    let c = t.store.work_item(&queued).await.unwrap();
    assert_eq!(
        (&c["agent_type"], &c["kind"], &c["state"]),
        (
            &json!("coding"),
            &json!("apply_git_change"),
            &json!("queued")
        ),
        "{c}"
    );
    assert_eq!(c["target"], json!(node));
    assert_eq!(c["acceptance_tests"], w["acceptance_tests"]);
    assert_eq!(c["based_on_release"], json!(label));
    assert_eq!(c["task"]["git_change"], json!(pulled[0]));
    assert_eq!(
        c["task"]["files"][0]["content"],
        "fn hash_password() { /* from git, one */ }"
    );
    let decided = t.store.work_item(&pulled[0]).await.unwrap();
    assert_eq!(decided["state"], "done", "{decided}");
    assert_eq!(decided["git"]["decision"]["decision"], "apply");
    assert_eq!(decided["git"]["decision"]["work_item"], json!(queued));
    // decided once
    let (s, v) = t
        .ui(
            "POST",
            &format!("/api/sync/changes/{}/decision", pulled[0]),
            Some(json!({"decision": "reject", "reason": "changed my mind"})),
        )
        .await;
    assert_eq!(s, 409, "{v}");

    // adapt, by an agent through MCP: says why and gives the content as it should read now
    let (err, text) = mcp(
        &t,
        &t.pat,
        "decide_git_change",
        json!({"work_item": pulled[1], "decision": "adapt"}),
    )
    .await;
    assert!(err && text.contains("say why"), "{text}");
    let (err, text) = mcp(
        &t,
        &t.pat,
        "decide_git_change",
        json!({"work_item": pulled[1], "decision": "adapt", "reason": "the hub renamed the salt"}),
    )
    .await;
    assert!(err && text.contains("adapted content"), "{text}");
    let (err, text) = mcp(
        &t,
        &t.pat,
        "decide_git_change",
        json!({"work_item": pulled[1], "decision": "adapt", "reason": "the hub renamed the salt",
               "files": [{"path": "src/passwords/hash_password.rs",
                          "content": "fn hash_password() { /* adapted */ }"}]}),
    )
    .await;
    assert!(!err, "{text}");
    let adapted = t.store.work_item(&pulled[1]).await.unwrap();
    let q2 = adapted["git"]["decision"]["work_item"].as_str().unwrap();
    let c2 = t.store.work_item(q2).await.unwrap();
    assert_eq!(c2["task"]["decision"], "adapt");
    assert_eq!(c2["task"]["reason"], "the hub renamed the salt");
    assert_eq!(
        c2["task"]["files"][0]["content"],
        "fn hash_password() { /* adapted */ }"
    );
    assert_eq!(c2["task"]["files"][0]["adapted"], true);

    // reject: a reason, and no coding work
    let (s, v) = t
        .ui(
            "POST",
            &format!("/api/sync/changes/{}/decision", pulled[2]),
            Some(json!({"decision": "reject"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    let out = t
        .uok(
            "POST",
            &format!("/api/sync/changes/{}/decision", pulled[2]),
            Some(json!({"decision": "reject", "reason": "superseded by the hub's own change"})),
        )
        .await;
    assert!(out["queued"].is_null(), "{out}");
    let rejected = t.store.work_item(&pulled[2]).await.unwrap();
    assert_eq!(rejected["state"], "done");
    assert_eq!(
        rejected["git"]["decision"]["reason"],
        "superseded by the hub's own change"
    );
    // an item that is not a change from Git, and a decision that is none
    let (s, v) = t
        .ui(
            "POST",
            &format!("/api/sync/changes/{queued}/decision"),
            Some(json!({"decision": "apply"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");

    // none of the decisions wrote code
    let versions_after = t
        .store
        .db
        .aql_raw("RETURN LENGTH(code_versions)", json!({}))
        .await
        .unwrap();
    assert_eq!(versions_before, versions_after);

    // the coding work is taken like any other: a CLI-wrapped coding agent claims it and has
    // the files and the tests in hand
    let (coder, _) = wrap(&t, "coder").await;
    let (s, v) = t
        .req_as(
            Some(&coder),
            "POST",
            "/api/workflow/claim",
            Some(json!({"work_item": queued})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["work_item"]["kind"], "apply_git_change", "{v}");
    assert_eq!(
        v["work_item"]["task"]["files"][0]["node"],
        json!(node),
        "{v}"
    );
    t.stop().await;
}

async fn queue_coding(t: &TestServer, node: &str) -> String {
    t.ok(
        "POST",
        "/api/work-items",
        Some(
            json!({"agent_type": "coding", "kind": "implement", "target": node,
                    "acceptance_tests": ["tests/test_hashes_are_salted_argon2id"]}),
        ),
    )
    .await["_key"]
        .as_str()
        .unwrap()
        .to_string()
}

/// F-2 / H-8: a lock held by one agent session binds every other writer, through the API and
/// MCP alike: another session's change to the locked node is refused with who holds it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lock_refuses_another_sessions_change_through_the_api() {
    let t = server("gaplock").await;
    let node = t.q("code/hash_password");
    let first = queue_coding(&t, &node).await;
    let (a, a_session) = wrap(&t, "a").await;
    let (s, v) = t
        .req_as(
            Some(&a),
            "POST",
            "/api/workflow/claim",
            Some(json!({"work_item": first})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = t
        .req_as(
            Some(&a),
            "POST",
            "/api/workflow/locks",
            Some(json!({"work_item": first, "nodes": [node]})),
        )
        .await;
    assert_eq!(s, 200, "{v}");

    // another work item's proposal for the same node, through the API, is refused while the
    // lock holds, whoever asks (a person here; the hub's own agents use the same path)
    let second = queue_coding(&t, &node).await;
    t.uok(
        "POST",
        &format!("/api/work-items/{second}/proposal"),
        Some(json!({"title": "another change to the same node"})),
    )
    .await;
    let (s, v) = t
        .ui(
            "POST",
            &format!("/api/work-items/{second}/proposal/versions"),
            Some(json!({"symbol": "hash_password", "signature": "fn hash_password(password: &str) -> String",
                        "body": "fn hash_password(password: &str) -> String { String::new() }"})),
        )
        .await;
    assert_eq!(s, 409, "{v}");
    let msg = v["error"].as_str().unwrap();
    assert!(
        msg.contains("lock") && msg.contains(&format!("agent_sessions/{a_session}")),
        "{msg}"
    );
    let p = t
        .uok("GET", &format!("/api/work-items/{second}/proposal"), None)
        .await;
    assert!(
        p["versions"].as_array().is_none_or(|v| v.is_empty()),
        "nothing was proposed: {p}"
    );
    t.stop().await;
}
