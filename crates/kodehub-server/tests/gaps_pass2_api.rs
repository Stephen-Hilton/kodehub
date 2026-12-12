//! Gap closing, pass 2 (D-142 to D-150), through the API: one stream with one open head and
//! work that follows it (B3, B4.9), the A10.2 properties that had no way in (N-13), the one
//! resolver of an agent's model (N-5), a context that hangs from the project (N-20),
//! `created_by` as a reference (N-8), `written_against` (DOC-4), a validated agent type name
//! (C1.6, C2.1), leases that have ended (H-10) and a work item's target (H-6).
mod common;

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

async fn releases(t: &TestServer) -> Vec<Value> {
    t.uok("GET", "/api/releases", None)
        .await
        .as_array()
        .unwrap()
        .clone()
}

fn open_on_stream(all: &[Value]) -> Vec<String> {
    all.iter()
        .filter(|r| r["state"] == "open" && !r["hotfix_of"].is_string())
        .map(|r| r["label"].as_str().unwrap().to_string())
        .collect()
}

/// B3, H-18, B4.9: opening the next release freezes the head and carries its unfinished work;
/// a hotfix stands beside the head; a second head cannot be made.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_stream_through_the_api_and_work_in_flight_follows_it() {
    let t = server("p2stream").await;
    let first = releases(&t).await;
    assert_eq!(first.len(), 1);
    let r1 = first[0]["_key"].as_str().unwrap().to_string();
    let r1_id = first[0]["_id"].as_str().unwrap().to_string();

    // work in flight on the open release
    let item = t
        .uok(
            "POST",
            "/api/proposals",
            Some(json!({"title": "in flight change"})),
        )
        .await;
    let wi = item["_key"].as_str().unwrap().to_string();
    assert_eq!(item["release"], json!(r1_id));
    assert_eq!(
        item["created_by"], "users/tester",
        "who asked is a reference, not a word (N-8)"
    );

    // the next release, four times: one open release on the stream at every step
    let mut last = Value::Null;
    for _ in 0..4 {
        last = t.uok("POST", "/api/releases", Some(json!({}))).await;
        assert_eq!(last["current"], true);
        let all = releases(&t).await;
        assert_eq!(
            open_on_stream(&all),
            vec![last["label"].as_str().unwrap().to_string()],
            "{all:?}"
        );
    }
    let head = last["_id"].as_str().unwrap().to_string();
    let all = releases(&t).await;
    let old = all.iter().find(|r| r["_key"] == json!(r1)).unwrap();
    assert_eq!(old["state"], "frozen");
    assert_eq!(old["frozen_reason"], "the next release was opened");

    // the work followed the stream, release by release, and is on the head now
    let w = t.uok("GET", &format!("/api/work-items/{wi}"), None).await;
    assert_eq!(w["release"], json!(head), "{w}");
    let from = t
        .store
        .aql(
            "FOR e IN @@has_work_item FILTER e._to == CONCAT('work_items/', @k) RETURN e._from",
            json!({"k": wi}),
        )
        .await
        .unwrap();
    assert_eq!(from, vec![json!(head)]);

    // freezing by hand does the same
    t.uok(
        "POST",
        &format!("/api/releases/{}/freeze", last["_key"].as_str().unwrap()),
        Some(json!({"reason": "milestone"})),
    )
    .await;
    let all = releases(&t).await;
    let open = open_on_stream(&all);
    assert_eq!(open.len(), 1, "{all:?}");
    let now_head = all
        .iter()
        .find(|r| r["current"] == true)
        .unwrap_or_else(|| panic!("{all:?}"));
    assert_eq!(now_head["based_on"], json!(head));
    let w = t.uok("GET", &format!("/api/work-items/{wi}"), None).await;
    assert_eq!(w["release"], now_head["_id"], "{w}");

    // a hotfix of a frozen release is open beside the head, and is not the current release
    let hot = t
        .uok(
            "POST",
            &format!("/api/releases/{r1}/hotfix"),
            Some(json!({})),
        )
        .await;
    assert_eq!(hot["hotfix_of"], json!(r1_id), "{hot}");
    let all = releases(&t).await;
    assert_eq!(
        open_on_stream(&all),
        open,
        "the head is still the one open stream release"
    );
    assert_eq!(
        all.iter().filter(|r| r["state"] == "open").count(),
        2,
        "the head and the hotfix: {all:?}"
    );
    // work may name the hotfix, and never a frozen release
    let on_hot = t
        .uok(
            "POST",
            "/api/proposals",
            Some(json!({"title": "the fix", "release": hot["_id"]})),
        )
        .await;
    assert_eq!(on_hot["release"], hot["_id"]);
    let (s, v) = t
        .ui(
            "POST",
            "/api/proposals",
            Some(json!({"title": "too late", "release": r1_id})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("is frozen"), "{v}");

    // what would make a second head is refused, and nothing is made by the refusals
    let n = releases(&t).await.len();
    for (body, needle) in [
        (
            json!({"based_on": hot["_id"]}),
            "no release continues it (there is one stream",
        ),
        (
            json!({"make_current": false}),
            "the next release on the stream is always the current one",
        ),
    ] {
        let (s, v) = t.ui("POST", "/api/releases", Some(body.clone())).await;
        assert_eq!(s, 400, "{body}: {v}");
        assert!(v["error"].as_str().unwrap().contains(needle), "{body}: {v}");
    }
    assert_eq!(releases(&t).await.len(), n);
    assert_eq!(open_on_stream(&releases(&t).await), open);
    t.stop().await;
}

/// N-13, A10.2: `users.email`, `remote_agents.profile` and `last_seen_at`, and
/// `secrets.expires_at` can be set (or are set by the hub) and are read back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn optional_and_system_properties_of_a10_2_have_a_way_in() {
    let t = server("p2props").await;

    // a person's e-mail address: at registration, and changed or removed afterwards
    let (s, v) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(
                json!({"username": "erin", "password": "password123", "email": "erin@example.org"}),
            ),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["user"]["email"], "erin@example.org");
    let erin = v["token"].as_str().unwrap().to_string();
    let (s, v) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(
                json!({"username": "frank", "password": "password123", "email": "not an address"}),
            ),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    let me = t.uok("GET", "/api/me", None).await;
    assert!(me["user"]["email"].is_null(), "optional: {me}");
    let v = t
        .uok(
            "PATCH",
            "/api/me",
            Some(json!({"email": "tester@example.org"})),
        )
        .await;
    assert_eq!(v["email"], "tester@example.org");
    assert_eq!(
        t.uok("GET", "/api/me", None).await["user"]["email"],
        "tester@example.org"
    );
    for bad in [
        json!({"email": "nope"}),
        json!({"email": "a b@c.d"}),
        json!({}),
    ] {
        let (s, v) = t.ui("PATCH", "/api/me", Some(bad.clone())).await;
        assert_eq!(s, 400, "{bad}: {v}");
    }
    t.uok("PATCH", "/api/me", Some(json!({"email": null})))
        .await;
    let stored = t
        .store
        .db
        .aql_raw(
            "FOR u IN users FILTER u._key == 'tester' RETURN u",
            json!({}),
        )
        .await
        .unwrap();
    assert!(
        stored[0].get("email").is_none(),
        "a removed optional property is not stored as null: {}",
        stored[0]
    );
    // one person cannot change another's
    let (s, v) = t
        .req_as(
            Some(&erin),
            "PATCH",
            "/api/me",
            Some(json!({"email": "erin@example.com"})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    assert!(t.uok("GET", "/api/me", None).await["user"]["email"].is_null());

    // a remote agent: its public profile, and when it last called
    let made = t
        .uok(
            "POST",
            "/api/agent-users",
            Some(json!({"name": "profiled", "profile": "https://agents.example.org/profiled/v3"})),
        )
        .await;
    assert_eq!(
        made["profile"], "https://agents.example.org/profiled/v3",
        "{made}"
    );
    let key = made["key"].as_str().unwrap().to_string();
    assert!(made["last_seen_at"].is_null(), "it has not called yet");
    let (s, v) = t
        .ui(
            "PUT",
            &format!("/api/agent-users/{key}/profile"),
            Some(json!({"profile": "two words"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    let v = t
        .uok(
            "PUT",
            &format!("/api/agent-users/{key}/profile"),
            Some(json!({"profile": null})),
        )
        .await;
    assert!(v["profile"].is_null(), "{v}");
    let tok = t
        .uok(
            "POST",
            "/api/tokens",
            Some(json!({"agent": key, "name": "p2", "permission": "read"})),
        )
        .await["token"]
        .as_str()
        .unwrap()
        .to_string();
    let before = chrono::Utc::now();
    let (s, _) = t.req_as(Some(&tok), "GET", "/api/map", None).await;
    assert_eq!(s, 200);
    let agents = t.uok("GET", "/api/agent-users", None).await;
    let seen = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == json!(key))
        .unwrap()["last_seen_at"]
        .as_str()
        .unwrap_or_else(|| panic!("last_seen_at was not set: {agents}"))
        .to_string();
    let at = chrono::DateTime::parse_from_rfc3339(&seen).unwrap();
    assert!(
        at >= before - chrono::Duration::seconds(2),
        "{seen} is when it called"
    );
    // a second call within the minute writes nothing
    let (s, _) = t.req_as(Some(&tok), "GET", "/api/map", None).await;
    assert_eq!(s, 200);
    let again = t.uok("GET", "/api/agent-users", None).await;
    assert_eq!(
        again
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["key"] == json!(key))
            .unwrap()["last_seen_at"],
        json!(seen)
    );
    // a person's call never writes it
    let stored = t
        .store
        .db
        .aql_raw("FOR u IN users RETURN u.last_seen_at", json!({}))
        .await
        .unwrap();
    assert!(stored.iter().all(Value::is_null), "{stored:?}");

    // a credential with an end date
    let project = t.store.project_id().unwrap();
    let scope = format!("project:{project}");
    let (s, v) = t
        .ui(
            "POST",
            "/api/credentials",
            Some(
                json!({"scope": scope, "kind": "api_key", "secret": "sk-ant-api03-test-0001",
                        "label": "old", "expires_at": "2020-01-01T00:00:00Z"}),
            ),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("in the past"), "{v}");
    let (s, v) = t
        .ui(
            "POST",
            "/api/credentials",
            Some(
                json!({"scope": scope, "kind": "api_key", "secret": "sk-ant-api03-test-0001",
                        "label": "x", "expires_at": "next week"}),
            ),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    let until = (chrono::Utc::now() + chrono::Duration::days(30))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let c = t
        .uok(
            "POST",
            "/api/credentials",
            Some(
                json!({"scope": scope, "kind": "api_key", "secret": "sk-ant-api03-test-0001",
                        "label": "thirty days", "expires_at": until}),
            ),
        )
        .await;
    assert!(
        c["expires_at"].as_str().unwrap().starts_with(&until[..19]),
        "{c}"
    );
    assert_eq!(c["expired"], false);
    assert!(c.get("secret").is_none() && c.get("ciphertext").is_none());
    let got = t
        .store
        .resolve_model_credential(&project, None, "api")
        .await
        .unwrap();
    assert!(got.is_some(), "a credential that has not expired is used");
    // past its end date it is listed as expired and handed to nothing
    let past = (chrono::Utc::now() - chrono::Duration::minutes(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    t.store
        .db
        .aql_raw(
            "FOR c IN secrets FILTER c.scope == @s UPDATE c WITH {expires_at: @at} IN secrets",
            json!({"s": scope, "at": past}),
        )
        .await
        .unwrap();
    let listed = t
        .uok("GET", &format!("/api/credentials?scope={scope}"), None)
        .await;
    assert_eq!(listed[0]["expired"], true, "{listed}");
    let got = t
        .store
        .resolve_model_credential(&project, None, "api")
        .await
        .unwrap();
    assert!(got.is_none(), "an expired credential is not handed out");
    // one without an end date never expires
    let c = t
        .uok(
            "POST",
            "/api/credentials",
            Some(
                json!({"scope": scope, "kind": "api_key", "secret": "sk-ant-api03-test-0002",
                        "label": "no end"}),
            ),
        )
        .await;
    assert!(c["expires_at"].is_null());
    assert_eq!(c["expired"], false);
    assert!(t
        .store
        .resolve_model_credential(&project, None, "api")
        .await
        .unwrap()
        .is_some());
    t.stop().await;
}

/// N-5 (D-143): the inherited-property API and the engine read an agent's model from the
/// same resolver, so the API reports the model the agent runs on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_api_reports_the_model_an_agent_runs_on() {
    let t = server("p2model").await;
    let doc_agent = t.q("agents/documentation");
    let read = |v: &Value| v["properties"]["model"].clone();
    let got = t
        .uok(
            "GET",
            &format!("/api/inherited?id={}", enc(&doc_agent)),
            None,
        )
        .await;
    let m = read(&got);
    assert_eq!(m["value"], "claude-haiku-5-5", "{got}");
    assert_eq!(m["via"], "setting");
    assert_eq!(m["source"], "settings/documentation_model");
    assert_eq!(
        t.store.agent_model("documentation").await.unwrap(),
        m,
        "the engine's resolver and the API agree"
    );

    t.uok(
        "PUT",
        "/api/cluster/defaults",
        Some(json!({"defaults": {"model": "cluster-model-x"}})),
    )
    .await;
    for role in ["documentation", "coding", "review"] {
        let id = t.q(&format!("agents/{role}"));
        let got = t
            .uok("GET", &format!("/api/inherited?id={}", enc(&id)), None)
            .await;
        let m = read(&got);
        assert_eq!(m["value"], "cluster-model-x", "{role}: {got}");
        assert_eq!(m["via"], "cluster");
        assert_eq!(t.store.agent_model(role).await.unwrap(), m, "{role}");
    }
    // the project's own setting is nearer than the cluster, for the role it is about
    let project = t.store.project_id().unwrap();
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{project}/settings/documentation_model"),
        Some(json!({"value": "docs-model-y"})),
    )
    .await;
    let got = t
        .uok(
            "GET",
            &format!("/api/inherited?id={}", enc(&doc_agent)),
            None,
        )
        .await;
    assert_eq!(read(&got)["value"], "docs-model-y", "{got}");
    assert_eq!(
        read(&got)["layer"],
        json!(format!("project:{project}")),
        "the layer the setting was set at"
    );
    assert_eq!(
        t.store.agent_model("documentation").await.unwrap()["value"],
        "docs-model-y"
    );
    assert_eq!(
        t.store.agent_model("coding").await.unwrap()["value"],
        "cluster-model-x"
    );
    t.stop().await;
}

/// N-20: a context made through the generic node API hangs from the project like one made on
/// the Design graph: it has a version, is in the open release and among the project's children.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_context_made_through_the_node_api_hangs_from_the_project() {
    let t = server("p2ctx").await;
    let made = t
        .uok(
            "POST",
            "/api/nodes/contexts",
            Some(json!({"title": "Ctx2"})),
        )
        .await;
    let id = made["_id"].as_str().unwrap().to_string();
    let count = |q: &'static str| {
        let (store, id) = (t.store.clone(), id.clone());
        async move {
            store.aql(q, json!({"n": id})).await.unwrap()[0]
                .as_u64()
                .unwrap()
        }
    };
    assert_eq!(
        count("RETURN COUNT(FOR e IN @@contains FILTER e._to == @n AND STARTS_WITH(e._from, 'projects/') RETURN 1)").await,
        1,
        "one `contains` edge from the project"
    );
    assert_eq!(
        count("RETURN COUNT(FOR e IN @@has_version FILTER e._from == @n RETURN 1)").await,
        1,
        "it has a version"
    );
    let tree = t.store.tree(None).await.unwrap();
    assert!(tree.version(&id).is_some(), "it is in the open release");
    let kids = t
        .uok("GET", "/api/documents/children?node=project", None)
        .await;
    assert!(kids.to_string().contains("Ctx2"), "{kids}");
    let map = t.uok("GET", "/api/map", None).await;
    assert!(map["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == json!(id)));
    let inv = t.uok("GET", "/api/invariants", None).await;
    assert_eq!(inv["ok"], true, "{inv}");

    // a component made the same way is placed by its `contains` edge; until then the
    // invariant check says so
    let comp = t
        .uok(
            "POST",
            "/api/nodes/components",
            Some(json!({"_key": "loose", "title": "Loose"})),
        )
        .await;
    let inv = t.uok("GET", "/api/invariants", None).await;
    assert_eq!(inv["ok"], false, "{inv}");
    assert!(
        inv["problems"].to_string().contains("hangs from nothing"),
        "{inv}"
    );
    t.uok(
        "POST",
        "/api/edges/contains",
        Some(json!({"from": "containers/auth-service", "to": comp["_id"]})),
    )
    .await;
    let inv = t.uok("GET", "/api/invariants", None).await;
    assert_eq!(inv["ok"], true, "{inv}");
    t.stop().await;
}

/// N-8, D-085: `created_by` is a reference to who wrote the document (`users/<name>`, an
/// agent id) or `system`. No document or edge written for a signed-in person carries a bare
/// word such as `seed`, `human` or `kodehub`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn created_by_names_a_node_or_system() {
    let t = server("p2by").await;
    // more writes on behalf of the person: a proposal, a release, a design node, a document
    t.uok("POST", "/api/proposals", Some(json!({"title": "a change"})))
        .await;
    t.uok("POST", "/api/releases", Some(json!({}))).await;
    t.uok(
        "POST",
        "/api/design/nodes",
        Some(json!({"level": "context", "name": "Billing"})),
    )
    .await;
    t.uok(
        "PUT",
        "/api/documents",
        Some(json!({"node": "contexts/authentication", "body": "Signing in."})),
    )
    .await;
    let o = kodehub_core::ontology::ontology();
    let mut checked = 0usize;
    let mut by_person = 0usize;
    for name in kodehub_core::model::DOCUMENT_COLLECTIONS
        .iter()
        .chain(kodehub_core::model::EDGE_COLLECTIONS)
    {
        let stamped = o
            .node(name)
            .map(|n| n.prop("created_by").is_some())
            .or_else(|| o.edge(name).map(|e| e.prop("created_by").is_some()))
            .unwrap_or(false);
        if !stamped {
            continue;
        }
        let rows = t
            .store
            .aql(
                "FOR d IN @@c COLLECT by = d.created_by WITH COUNT INTO n RETURN {by, n}",
                json!({"@c": name}),
            )
            .await
            .unwrap();
        for r in rows {
            let by = r["by"].as_str().unwrap_or_else(|| panic!("{name}: {r}"));
            checked += r["n"].as_u64().unwrap() as usize;
            assert!(
                by == "system"
                    || by
                        .split_once('/')
                        .is_some_and(|(c, k)| !c.is_empty() && !k.is_empty()),
                "`{name}` has documents with created_by `{by}`, which names no node"
            );
            if by == "users/tester" {
                by_person += r["n"].as_u64().unwrap() as usize;
            }
        }
    }
    assert!(checked > 50, "only {checked} documents were looked at");
    assert!(
        by_person > 20,
        "the person's writes carry their id ({by_person})"
    );
    // the seed's code, the first release and the proposal say who
    let rel = releases(&t).await;
    for r in &rel {
        let by = r["created_by"].as_str().unwrap();
        assert!(by == "system" || by == "users/tester", "{r}");
    }
    let code = t
        .store
        .aql("FOR c IN @@code LIMIT 1 RETURN c.created_by", json!({}))
        .await
        .unwrap();
    assert_eq!(code[0], "users/tester");
    t.stop().await;
}

/// DOC-4: the documents API refuses a `written_against` that is not a version of the node.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_documents_api_checks_written_against() {
    let t = server("p2doc").await;
    let comp = t.q("components/credential-verification");
    let other = t.q("components/password-hashing");
    let tree = t.store.tree(None).await.unwrap();
    let mine = tree.version(&comp).unwrap().to_string();
    let theirs = tree.version(&other).unwrap().to_string();
    for bad in [t.q("component_versions/doesnotexist"), theirs] {
        let (s, v) = t
            .ui(
                "PUT",
                "/api/documents",
                Some(json!({"node": comp, "body": "x1", "written_against": bad})),
            )
            .await;
        assert_eq!(s, 400, "{bad}: {v}");
        assert!(
            v["error"].as_str().unwrap().contains("is not a version of"),
            "{v}"
        );
    }
    let status = t.uok("GET", "/api/documents/status", None).await;
    assert_eq!(
        status[&comp]["state"], "none",
        "nothing was written: {status}"
    );
    let d = t
        .uok(
            "PUT",
            "/api/documents",
            Some(json!({"node": comp, "body": "x1", "written_against": mine})),
        )
        .await;
    assert_eq!(d["written_against"], json!(mine));
    assert_eq!(d["stale"], false);
    // left out, the hub records the node's version itself
    let d = t
        .uok(
            "PUT",
            "/api/documents",
            Some(json!({"node": other, "body": "x2"})),
        )
        .await;
    assert_eq!(d["written_against"], d["current_version"]);
    t.stop().await;
}

/// C1.6, C2.1: a new agent type's name is checked: a refused name is a 400 that says what a
/// name may be, never a database error.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_agent_types_name_is_validated() {
    let t = server("p2agent").await;
    let body = json!({"prompt": "You are the perf tuner.", "permissions": ["create_work_items"]});
    let before = t.uok("GET", "/api/agent-types", None).await["agents"]
        .as_array()
        .unwrap()
        .len();
    for bad in [
        "custom%3Aperf%20tuner",
        "custom%3Aa.b",
        "custom%3A-x",
        "custom%3A",
    ] {
        let (s, v) = t
            .ui(
                "PUT",
                &format!("/api/agent-types/{bad}"),
                Some(body.clone()),
            )
            .await;
        assert_eq!(s, 400, "{bad}: {v}");
        let msg = v["error"].as_str().unwrap();
        assert!(
            msg.contains("letters, digits") || msg.contains("custom:<name>"),
            "{bad}: {v}"
        );
        assert!(!msg.contains("database error"), "{bad}: {v}");
    }
    assert_eq!(
        t.uok("GET", "/api/agent-types", None).await["agents"]
            .as_array()
            .unwrap()
            .len(),
        before,
        "nothing was made by the refused calls"
    );
    let made = t
        .uok("PUT", "/api/agent-types/custom%3Aperf-tuner", Some(body))
        .await;
    assert_eq!(made["name"], "custom:perf-tuner", "{made}");
    t.stop().await;
}

/// H-10, C-1 (D-144): when a wrapped agent's lease has run out, the records say so: the
/// session is `expired`, its work item is `queued` again with no owner, its lock is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn records_follow_a_lease_that_has_ended() {
    let t = server("p2lease").await;
    let project = t.store.project_id().unwrap();
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{project}/settings/agent_heartbeat_secs"),
        Some(json!({"value": 1})),
    )
    .await;
    // nothing but the wrapped agent takes coding work
    t.uok(
        "PUT",
        &format!("/api/scopes/project:{project}/settings/hub_runs"),
        Some(json!({"value": {"agent_roles": []}})),
    )
    .await;
    let item = t
        .uok(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement", "target": "code/hash_password"})),
        )
        .await["_key"]
        .as_str()
        .unwrap()
        .to_string();
    let (s, v) = t
        .req(
            "POST",
            "/api/agent-sessions",
            Some(json!({"pid": 4242, "host": "test", "command": "agent", "name": "mortal"})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let (tok, session) = (
        v["token"].as_str().unwrap().to_string(),
        v["session"].as_str().unwrap().to_string(),
    );
    let (s, v) = t
        .req_as(
            Some(&tok),
            "POST",
            "/api/workflow/claim",
            Some(json!({"work_item": item})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = t
        .req_as(
            Some(&tok),
            "POST",
            "/api/workflow/locks",
            Some(json!({"nodes": ["code/hash_password"], "work_item": item})),
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let w = t.uok("GET", &format!("/api/work-items/{item}"), None).await;
    assert_eq!(w["state"], "claimed");
    assert_eq!(w["owner"], json!(format!("agent_sessions/{session}")));
    assert_eq!(
        t.uok("GET", "/api/workflow/locks", None).await["locks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // the agent dies: no heartbeat comes. Three intervals later the lease has run out
    tokio::time::sleep(std::time::Duration::from_millis(3600)).await;
    let listed = t.uok("GET", "/api/work-items", None).await;
    let w = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["_key"] == json!(item))
        .unwrap()
        .clone();
    assert_eq!(w["state"], "queued", "not shown as claimed: {w}");
    assert!(w["owner"].is_null(), "{w}");
    assert!(w["lease_expires"].is_null(), "{w}");
    let last = w["history"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["outcome"], "lease_expired", "{w}");
    assert_eq!(last["by"], json!(format!("agent_sessions/{session}")));
    assert!(t
        .uok("GET", "/api/work-items?state=claimed", None)
        .await
        .as_array()
        .unwrap()
        .is_empty());
    let sessions = t.uok("GET", "/api/agent-sessions", None).await;
    let s0 = sessions
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["_key"] == json!(session))
        .unwrap();
    assert_eq!(s0["state"], "expired", "{s0}");
    assert_eq!(s0["live"], false);
    assert_eq!(s0["ended_at"], s0["lease_expires"], "{s0}");
    assert!(t.uok("GET", "/api/workflow/locks", None).await["locks"]
        .as_array()
        .unwrap()
        .is_empty());
    let stored = t
        .store
        .db
        .aql_raw("RETURN LENGTH(locks)", json!({}))
        .await
        .unwrap();
    assert_eq!(stored[0], 0, "the ended lock is not kept");
    // the dead session's credential and claim are over
    let (s, _) = t
        .req_as(
            Some(&tok),
            "POST",
            &format!("/api/agent-sessions/{session}/heartbeat"),
            Some(json!({})),
        )
        .await;
    assert!(s == 401 || s == 409, "{s}");
    t.stop().await;
}

/// H-6: a work item's target is a node of a type the ontology has.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_work_items_target_is_of_a_known_type() {
    let t = server("p2target").await;
    for who in ["person", "agent"] {
        let body =
            json!({"agent_type": "coding", "kind": "implement", "target": "symbols/hash_password"});
        let (s, v) = if who == "person" {
            t.ui("POST", "/api/work-items", Some(body)).await
        } else {
            t.req("POST", "/api/work-items", Some(body)).await
        };
        assert_eq!(s, 400, "{who}: {v}");
        assert!(
            v["error"]
                .as_str()
                .unwrap()
                .contains("`symbols` is not a type of node"),
            "{who}: {v}"
        );
    }
    // the node under its real type is accepted, with the acceptance tests it already has
    let w = t
        .uok(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement", "target": "code/hash_password"})),
        )
        .await;
    assert!(!w["acceptance_tests"].as_array().unwrap().is_empty(), "{w}");
    t.stop().await;
}
