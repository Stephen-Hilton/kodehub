//! Build spec A10 (API level): the ontology is read through the API and MCP (N-1), the API
//! refuses writes the ontology does not define (N-2, N-3), inherited values are marked with
//! their source (N-5), hubs are managed by the system admin and large hubs are never walked
//! (N-16 to N-19), and every node reports its singular type (N-22).
mod common;

use common::{seed_path, TestServer};
use kodehub_core::ontology::ontology;
use serde_json::{json, Value};

async fn mcp_call(t: &TestServer, name: &str, args: Value) -> Value {
    let http = reqwest::Client::new();
    http.post(format!("{}/mcp", t.url))
        .bearer_auth(&t.pat)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": name, "arguments": args}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn the_ontology_reads_the_same_through_the_api_and_mcp() {
    let t = TestServer::start("a10api").await;
    let o = ontology();

    // no anonymous access
    let (status, _) = t.req_as(None, "GET", "/api/ontology", None).await;
    assert_eq!(status, 401);

    let api = t.ok("GET", "/api/ontology", None).await;
    // every node type and edge type, each property with its type, rule and default
    assert_eq!(api["node_types"].as_array().unwrap().len(), o.nodes.len());
    assert_eq!(api["edge_types"].as_array().unwrap().len(), o.edges.len());
    for t_ in &o.nodes {
        let got = api["node_types"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["collection"] == t_.collection.as_str())
            .unwrap_or_else(|| panic!("{} is missing", t_.collection));
        // N-22: a singular type name and the plural collection that stores it
        assert_eq!(got["type"], t_.label.as_str());
        let props = got["properties"].as_array().unwrap();
        assert_eq!(props.len(), t_.props.len(), "{}", t_.collection);
        for p in &t_.props {
            let gp = props.iter().find(|x| x["name"] == p.name.as_str()).unwrap();
            assert_eq!(gp["rule"], p.rule.as_str());
            assert_eq!(gp["type"], p.ty.name());
        }
    }
    let requirement = api["node_types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["type"] == "requirement")
        .unwrap();
    let kind = requirement["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "kind")
        .unwrap();
    assert_eq!(kind["rule"], "fill");
    assert_eq!(kind["default"], "technical");
    // what the API returns is what the definition says
    let defined = o.to_json();
    assert_eq!(api["hubs"], defined["hubs"]);
    assert_eq!(api["rules"], defined["rules"]);

    // N-22: each of the six hubs is two things: the plural hub and the singular member type
    let pairs: Vec<(String, String, String)> = api["hubs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| {
            assert_eq!(h["edge"], "has_member");
            assert_eq!(h["cardinality"], "1:M");
            (
                h["hub"].as_str().unwrap().to_string(),
                h["member_type"].as_str().unwrap().to_string(),
                h["member_collection"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let want = [
        ("orgs", "org", "orgs"),
        ("users", "user", "users"),
        ("remote_agents", "remote_agent", "remote_agents"),
        ("projects", "project", "projects"),
        ("work_queue", "work_item", "work_items"),
        ("audit_logs", "audit_log", "audit_log"),
    ];
    assert_eq!(pairs.len(), 6);
    for (hub, member, coll) in want {
        assert!(
            pairs.contains(&(hub.to_string(), member.to_string(), coll.to_string())),
            "{hub} --has_member 1:M--> {member}: {pairs:?}"
        );
    }

    // MCP returns the same ontology
    let r = mcp_call(&t, "get_ontology", json!({})).await;
    assert_eq!(r["result"]["isError"], false, "{r}");
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    let via_mcp: Value = serde_json::from_str(text).expect("get_ontology returns JSON");
    assert_eq!(via_mcp, api);
    t.stop().await;
}

#[tokio::test]
async fn the_api_refuses_what_the_ontology_does_not_define() {
    let t = TestServer::start("a10apiw").await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let refused = |(status, body): (u16, Value), needle: &str| {
        assert_eq!(status, 400, "{body}");
        assert!(
            body["error"].as_str().unwrap_or_default().contains(needle),
            "expected `{needle}` in {body}"
        );
    };

    // an unknown node type
    refused(
        t.ui("POST", "/api/nodes/widgets", Some(json!({"title": "x"})))
            .await,
        "`widgets` is not a node or edge type",
    );
    // an unknown property
    refused(
        t.ui(
            "POST",
            "/api/nodes/contexts",
            Some(json!({"title": "Billing", "nickname": "b"})),
        )
        .await,
        "`nickname` is not a property of `context`",
    );
    // a value of the wrong type
    refused(
        t.ui("POST", "/api/nodes/contexts", Some(json!({"title": 7})))
            .await,
        "`title` of a `context` must be text",
    );
    // a missing required property
    refused(
        t.ui(
            "POST",
            "/api/nodes/contexts",
            Some(json!({"description": "no title"})),
        )
        .await,
        "a `context` needs `title`",
    );
    // a property only Kodehub sets (sys)
    refused(
        t.ui(
            "POST",
            "/api/nodes/contexts",
            Some(json!({"title": "Billing", "created_by": "users/somebody-else"})),
        )
        .await,
        "is set by Kodehub and cannot be written",
    );
    // a well-formed context is accepted, and reads back with its singular type
    let made = t
        .uok(
            "POST",
            "/api/nodes/contexts",
            Some(json!({"title": "Billing"})),
        )
        .await;
    let id = made["_id"].as_str().unwrap().to_string();
    let read = t.ok("GET", &format!("/api/node?id={id}"), None).await;
    assert_eq!(read["type"], "context");
    assert_eq!(read["created_by"], "users/tester", "{read}");
    assert!(read["created_at"].is_string());
    assert!(
        read.get("description").is_none(),
        "an optional property left out is not stored"
    );
    let key = made["_key"].as_str().unwrap();
    refused(
        t.ui(
            "PATCH",
            &format!("/api/nodes/contexts/{key}"),
            Some(json!({"nickname": "b"})),
        )
        .await,
        "`nickname` is not a property",
    );
    refused(
        t.ui(
            "PATCH",
            &format!("/api/nodes/contexts/{key}"),
            Some(json!({"created_at": "2020-01-01"})),
        )
        .await,
        "is set by Kodehub",
    );

    // an edge between a pair its type does not allow
    let code = t.ok("GET", "/api/nodes/code?limit=1", None).await[0]["_id"]
        .as_str()
        .unwrap()
        .to_string();
    let requirement = t.ok("GET", "/api/nodes/requirements?limit=1", None).await[0]["_id"]
        .as_str()
        .unwrap()
        .to_string();
    refused(
        t.ui(
            "POST",
            "/api/edges/applies_to",
            Some(json!({"from": code, "to": requirement})),
        )
        .await,
        "`applies_to` edge cannot connect `code` to `requirements`",
    );
    refused(
        t.ui(
            "POST",
            "/api/edges/befriends",
            Some(json!({"from": requirement, "to": code})),
        )
        .await,
        "`befriends` is not a node or edge type",
    );
    t.stop().await;
}

#[tokio::test]
async fn nodes_report_their_singular_type_and_global_nodes_are_not_read_generically() {
    let t = TestServer::start("a10types").await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;

    // member nodes read through the API carry the singular type (N-22)
    let projects = t.uok("GET", "/api/projects", None).await;
    assert_eq!(projects[0]["type"], "project", "{projects}");
    t.uok("POST", "/api/orgs", Some(json!({"name": "Acme"})))
        .await;
    let orgs = t.uok("GET", "/api/orgs", None).await;
    assert_eq!(orgs[0]["type"], "org", "{orgs}");
    let agents = t.uok("GET", "/api/agent-users", None).await;
    assert_eq!(agents[0]["type"], "remote_agent", "{agents}");
    let reg = t
        .req_as(
            None,
            "POST",
            "/api/auth/login",
            Some(json!({"username": "tester", "password": "password123"})),
        )
        .await
        .1;
    assert_eq!(reg["user"]["type"], "user", "{reg}");
    let w = t
        .uok(
            "POST",
            "/api/work-items",
            Some(json!({"agent_type": "coding", "kind": "implement", "target": "code/hash_password"})),
        )
        .await;
    let listed = t.ok("GET", "/api/work-items", None).await;
    assert_eq!(listed[0]["type"], "work_item", "{listed}");
    let one = t
        .ok(
            "GET",
            &format!("/api/work-items/{}", w["_key"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(one["type"], "work_item");
    assert!(
        one["title"].as_str().is_some_and(|s| !s.is_empty()),
        "filled in and saved: {one}"
    );
    let audit = t.uok("GET", "/api/audit", None).await;
    assert_eq!(audit[0]["type"], "audit_log", "{audit}");
    let pid = projects[0]["id"].as_str().unwrap();
    let project = t
        .ok("GET", &format!("/api/node?id=projects/{pid}"), None)
        .await;
    assert_eq!(project["type"], "project");
    let code = t.ok("GET", "/api/nodes/code?limit=1", None).await[0]["_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        t.ok("GET", &format!("/api/node?id={code}"), None).await["type"],
        "code"
    );

    // cluster-wide and system collections are never read through the generic graph API
    for path in [
        "/api/node?id=users/tester",
        "/api/nodes/users",
        "/api/nodes/tokens",
        "/api/nodes/sessions",
        "/api/nodes/secrets",
        "/api/nodes/hubs",
        "/api/nodes/audit_log",
        "/api/nodes/has_member",
    ] {
        let (status, body) = t.ui("GET", path, None).await;
        assert_eq!(status, 403, "{path}: {body}");
        assert!(!body.to_string().contains("password_hash"), "{path}");
    }
    for coll in ["users", "tokens", "secrets", "settings"] {
        let (status, body) = t
            .ui("POST", "/api/query", Some(json!({"collection": coll})))
            .await;
        assert_eq!(status, 403, "{coll}: {body}");
    }
    let (status, _) = t.ui("GET", "/api/nodes/widgets", None).await;
    assert_eq!(status, 400, "an unknown type");
    let (status, body) = t
        .ui(
            "POST",
            "/api/traverse",
            Some(json!({"start": "users/tester", "direction": "any", "depth": 2})),
        )
        .await;
    assert_eq!(status, 403, "{body}");
    t.stop().await;
}

#[tokio::test]
async fn hubs_and_inherited_values_through_the_api() {
    let t = TestServer::start("a10hubsapi").await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;

    // the cluster and its six top hubs, with maintained member counts
    let h = t.ok("GET", "/api/hubs", None).await;
    assert_eq!(h["cluster"]["type"], "cluster");
    let hubs = h["hubs"].as_array().unwrap();
    assert_eq!(hubs.len(), 6);
    let count = |hubs: &[Value], key: &str| {
        hubs.iter().find(|x| x["_key"] == key).unwrap()["member_count"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(count(hubs, "users"), 1, "tester");
    assert_eq!(count(hubs, "remote_agents"), 1, "the mcp agent user");
    assert_eq!(count(hubs, "projects"), 1);
    assert!(count(hubs, "audit_logs") > 0);

    // only the system admin (a human) changes hubs
    let new_hub =
        json!({"parent": "users", "name": "Sales", "defaults": {"time_zone": "Europe/Paris"}});
    let (status, _) = t.req("POST", "/api/hubs", Some(new_hub.clone())).await;
    assert_eq!(status, 403);
    let sales = t.uok("POST", "/api/hubs", Some(new_hub)).await;
    assert_eq!(sales["_key"], "users.sales");
    // a child hub of another kind is refused (N-16)
    let (status, body) = t
        .ui(
            "POST",
            "/api/hubs",
            Some(json!({"parent": "users", "kind": "orgs", "name": "Partners"})),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    // defaults that are not the member kind's inherited properties are refused (N-18)
    for bad in [
        json!({"shoe_size": 44}),
        json!({"time_zone": 5}),
        json!({"username": "x"}),
    ] {
        let (status, body) = t
            .ui(
                "PATCH",
                "/api/hubs/users.sales",
                Some(json!({"defaults": bad})),
            )
            .await;
        assert_eq!(status, 400, "{body}");
    }
    let (status, body) = t
        .ui(
            "PATCH",
            "/api/hubs/users.sales",
            Some(json!({"member_count": 5})),
        )
        .await;
    assert_eq!(status, 400, "{body}");

    // a user's time zone: itself, then its hub chain, then the cluster (N-17)
    t.uok(
        "PUT",
        "/api/hubs/users.sales/members",
        Some(json!({"member": "users/tester"})),
    )
    .await;
    let tz = t
        .uok("GET", "/api/global/inherited?id=users/tester", None)
        .await;
    assert_eq!(tz["type"], "user");
    assert_eq!(tz["properties"]["time_zone"]["value"], "Europe/Paris");
    assert_eq!(tz["properties"]["time_zone"]["source"], "hubs/users.sales");
    assert_eq!(tz["properties"]["time_zone"]["inherited"], true);
    let own = t
        .uok(
            "PUT",
            "/api/global/inherited",
            Some(json!({"id": "users/tester", "property": "time_zone", "value": "Asia/Tokyo"})),
        )
        .await;
    assert_eq!(own["inherited"], false);
    assert_eq!(own["source"], "users/tester");
    let counts = t.ok("GET", "/api/hubs?kind=users", None).await;
    assert_eq!(count(counts["hubs"].as_array().unwrap(), "users"), 0);
    assert_eq!(count(counts["hubs"].as_array().unwrap(), "users.sales"), 1);
    let members = t.uok("GET", "/api/hubs/users.sales/members", None).await;
    assert_eq!(members["members"], json!(["users/tester"]));

    // the members of the work queue and the audit log are never listed or walked (N-19)
    for hub in ["work_queue", "audit_logs"] {
        let (status, body) = t.ui("GET", &format!("/api/hubs/{hub}/members"), None).await;
        assert_eq!(status, 400, "{body}");
        assert!(
            body["error"].as_str().unwrap().contains("not walked"),
            "{body}"
        );
        let (status, body) = t
            .ui(
                "POST",
                "/api/traverse",
                Some(
                    json!({"start": format!("hubs/{hub}"), "direction": "outbound",
                            "edges": ["has_member"], "depth": 1}),
                ),
            )
            .await;
        assert!(status == 400 || status == 403, "{status} {body}");
        assert!(body.get("vertices").is_none(), "{body}");
    }

    // a component's color comes from its container, marked with its source (N-5)
    let row = t
        .store
        .aql(
            "FOR e IN contains FILTER IS_SAME_COLLECTION('containers', e._from)
               AND IS_SAME_COLLECTION('components', e._to) LIMIT 1
               RETURN {container: e._from, component: e._to}",
            json!({}),
        )
        .await
        .unwrap()[0]
        .clone();
    let (container, component) = (
        row["container"].as_str().unwrap(),
        row["component"].as_str().unwrap(),
    );
    for id in [container, component] {
        t.uok(
            "PUT",
            "/api/inherited",
            Some(json!({"id": id, "property": "color"})),
        )
        .await;
    }
    t.uok(
        "PUT",
        "/api/inherited",
        Some(json!({"id": container, "property": "color", "value": "#aa0000"})),
    )
    .await;
    let c = t
        .ok("GET", &format!("/api/inherited?id={component}"), None)
        .await;
    assert_eq!(c["type"], "component");
    assert_eq!(c["properties"]["color"]["value"], "#aa0000");
    assert_eq!(c["properties"]["color"]["inherited"], true);
    assert_eq!(c["properties"]["color"]["source"], container);
    assert_eq!(c["properties"]["color"]["via"], "contains");
    // set on the component: explicit; cleared: inherited again
    let set = t
        .uok(
            "PUT",
            "/api/inherited",
            Some(json!({"id": component, "property": "color", "value": "#00aa00"})),
        )
        .await;
    assert_eq!(
        (set["value"].as_str(), set["inherited"].as_bool()),
        (Some("#00aa00"), Some(false))
    );
    let cleared = t
        .uok(
            "PUT",
            "/api/inherited",
            Some(json!({"id": component, "property": "color", "value": null})),
        )
        .await;
    assert_eq!(
        (cleared["value"].as_str(), cleared["inherited"].as_bool()),
        (Some("#aa0000"), Some(true))
    );
    // cluster defaults end every chain; only the admin sets them, and only for inherited properties
    let (status, _) = t
        .req(
            "PUT",
            "/api/cluster/defaults",
            Some(json!({"defaults": {"color": "#000001"}})),
        )
        .await;
    assert_eq!(status, 403);
    let (status, body) = t
        .ui(
            "PUT",
            "/api/cluster/defaults",
            Some(json!({"defaults": {"title": "x"}})),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    t.uok(
        "PUT",
        "/api/cluster/defaults",
        Some(json!({"defaults": {"time_zone": "UTC"}})),
    )
    .await;
    assert_eq!(
        t.ok("GET", "/api/cluster", None).await["defaults"]["time_zone"],
        "UTC"
    );
    t.stop().await;
}
