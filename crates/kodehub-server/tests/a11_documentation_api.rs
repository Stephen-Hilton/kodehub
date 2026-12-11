//! Build spec A11 (documentation) at the API and the agent dispatcher: plan step S4
//! (docs/11-build-spec-audit-and-plan.md), criteria 3, 4, 8, 9, 10 and the API side of 1, 2,
//! 5, 11. The store rules are in `crates/kodehub-store/tests/a11_documentation.rs`; the UI is
//! `app/e2e/docs.spec.ts`. No model credential: a recording answers for the agent.
mod common;

use std::sync::Arc;

use common::{seed_path, TestServer};
use kodehub_agents::{EngineOptions, RecordedBackend, Role};
use kodehub_core::model::ProposalState;
use kodehub_server::orchestrator::AgentDispatcher;
use kodehub_store::proposals::ProposeVersion;
use kodehub_store::queue::NewWorkItem;
use kodehub_store::{Permission, Store};
use serde_json::{json, Value};

const COMPONENT: &str = "components/credential-verification";

fn enc(s: &str) -> String {
    s.replace('/', "%2F")
}

async fn mcp_call(t: &TestServer, name: &str, args: Value) -> Value {
    reqwest::Client::new()
        .post(format!("{}/mcp", t.url))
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

/// Criteria 1, 2, 8, 9, 10, 11 at the API: the project page read by key with a cache that
/// follows revisions, sanitising on write and on render, who may write, one document per
/// node, children on demand.
#[tokio::test]
async fn documents_api_project_page_safety_and_authorship() {
    let t = TestServer::start("a11api").await;
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let pid = t.store.project_id().unwrap();
    let comp = t.q(COMPONENT);

    // no anonymous access
    let (status, _) = t
        .req_as(None, "GET", &format!("/api/projects/{pid}/document"), None)
        .await;
    assert_eq!(status, 401);

    // the project page: one document read through the primary index, HTML from the cache
    let page = t
        .uok("GET", &format!("/api/projects/{pid}/document"), None)
        .await;
    assert_eq!(page["exists"], true, "{page}");
    assert_eq!(page["kind"], "readme");
    assert_eq!(page["cost"]["documents"], 1);
    assert_eq!(page["cost"]["scanned_index"], 1);
    assert_eq!(page["cost"]["scanned_full"], 0);
    assert!(page["html"]
        .as_str()
        .unwrap()
        .contains("<h2>Philosophy</h2>"));
    // it carries no children: they are listed only when asked for
    assert!(page.get("children").is_none(), "{page}");

    // a person edits it: Markdown with a table and a diagram, and things that must never run
    let evil = "# Auth\n\n| env | url |\n|---|---|\n| dev | local |\n\n\
                ```mermaid\ngraph TD; A-->B;\n```\n\n\
                before <script>window.__pwned = 1</script> after\n\n\
                <iframe src=\"https://evil.example/x\"></iframe>\n\n\
                <style>body { display: none }</style>\n\n\
                <img src=\"x\" onerror=\"window.__pwned = 2\">\n\n\
                [click](javascript:window.__pwned=3)\n\n::children\n";
    let saved = t
        .uok(
            "PUT",
            "/api/documents",
            Some(json!({"node": "project", "body": evil})),
        )
        .await;
    assert_eq!(saved["written_by"], "users/tester");
    assert_eq!(saved["human"], true);
    let html = saved["html"].as_str().unwrap();
    assert!(
        html.contains("<table>") && html.contains("<td>dev</td>"),
        "{html}"
    );
    assert!(html.contains("<code class=\"language-mermaid\">"), "{html}");
    assert!(
        html.contains("<div class=\"doc-children\"></div>"),
        "{html}"
    );
    let lower = html.to_ascii_lowercase();
    for bad in [
        "<script",
        "<iframe",
        "<style",
        "onerror",
        "javascript:",
        "evil.example",
        "__pwned",
    ] {
        assert!(
            !lower.contains(bad),
            "`{bad}` reached the rendered HTML: {html}"
        );
    }
    // sanitised on write: the stored body no longer has them either
    let revs = t
        .uok("GET", "/api/documents/revisions?node=project", None)
        .await;
    let stored = revs[0]["body"].as_str().unwrap().to_ascii_lowercase();
    for bad in ["<script", "<iframe", "<style", "onerror", "__pwned = 1"] {
        assert!(!stored.contains(bad), "`{bad}` was stored: {stored}");
    }
    assert!(stored.contains("```mermaid"), "{stored}");
    // the cache entry changed with the revision, and the read is still one document
    let page2 = t
        .uok("GET", &format!("/api/projects/{pid}/document"), None)
        .await;
    assert_ne!(page2["version"], page["version"]);
    assert_eq!(page2["version"], saved["version"]);
    assert_eq!(page2["html"], saved["html"]);
    assert_eq!(page2["cost"]["documents"], 1);
    assert_eq!(page2["cost"]["scanned_index"], 1);
    // the editor's preview renders the same way and stores nothing
    let prev = t
        .uok(
            "POST",
            "/api/documents/render",
            Some(json!({"body": "**x** <script>y()</script>"})),
        )
        .await;
    assert!(prev["html"]
        .as_str()
        .unwrap()
        .contains("<strong>x</strong>"));
    assert!(!prev["html"].as_str().unwrap().contains("script"));
    assert_eq!(
        t.uok("GET", "/api/documents/revisions?node=project", None)
            .await
            .as_array()
            .unwrap()
            .len(),
        revs.as_array().unwrap().len()
    );

    // a node with no document: a plain empty state
    let none = t
        .uok(
            "GET",
            &format!("/api/documents?node={}", enc(COMPONENT)),
            None,
        )
        .await;
    assert_eq!(none["exists"], false);
    assert_eq!(none["title"], "credential-verification");
    assert_eq!(none["stale"], false);

    // the coding agent may not write a node document; the documentation agent may
    let coder = t
        .store
        .issue_internal_token("coding", &pid, "wi-x", Permission::Write, 600)
        .await
        .unwrap();
    let (status, body) = t
        .req_as(
            Some(&coder),
            "PUT",
            "/api/documents",
            Some(json!({"node": COMPONENT, "body": "I wrote the code and the prose."})),
        )
        .await;
    assert_eq!(status, 403, "{body}");
    assert!(body["error"]
        .as_str()
        .unwrap()
        .contains("never by the agent that wrote the code"));
    assert_eq!(
        t.uok(
            "GET",
            &format!("/api/documents?node={}", enc(COMPONENT)),
            None
        )
        .await["exists"],
        false
    );
    let docs_agent = t
        .store
        .issue_internal_token("documentation", &pid, "wi-x", Permission::Write, 600)
        .await
        .unwrap();
    let (status, d) = t
        .req_as(
            Some(&docs_agent),
            "POST",
            "/api/documents",
            Some(json!({"node": COMPONENT, "body": "Checks a username and password."})),
        )
        .await;
    assert_eq!(status, 200, "{d}");
    assert_eq!(d["written_by"], json!(t.q("agents/documentation")));
    assert_eq!(d["human"], false);
    assert_eq!(d["node"], json!(comp));
    assert!(d["written_against"]
        .as_str()
        .unwrap()
        .starts_with("component_versions/"));
    // a second document for the node is refused
    let (status, body) = t
        .req_as(
            Some(&docs_agent),
            "POST",
            "/api/documents",
            Some(json!({"node": COMPONENT, "body": "Another."})),
        )
        .await;
    assert_eq!(status, 409, "{body}");

    // a customer's own (remote) agent writes under the same rules (DOC-8); over a person's
    // revision its text is a proposal, and only a person decides
    let (status, r) = t
        .req(
            "PUT",
            "/api/documents",
            Some(json!({"node": COMPONENT, "body": "Remote agent text."})),
        )
        .await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(r["human"], false);
    assert!(
        r["written_by"]
            .as_str()
            .unwrap()
            .starts_with("remote_agents/"),
        "{r}"
    );
    let h = t
        .uok(
            "PUT",
            "/api/documents",
            Some(json!({"node": COMPONENT, "body": "A person's text."})),
        )
        .await;
    assert_eq!(h["written_by"], "users/tester");
    let (_, p) = t
        .req(
            "PUT",
            "/api/documents",
            Some(json!({"node": COMPONENT, "body": "Remote again."})),
        )
        .await;
    assert_eq!(
        p["version"], h["version"],
        "the person's revision stays current"
    );
    assert_eq!(p["html"], "<p>A person's text.</p>\n");
    let proposal = p["proposals"][0]["version"].as_str().unwrap().to_string();
    let (status, _) = t
        .req(
            "POST",
            "/api/documents/proposals/decide",
            Some(json!({"version": proposal, "accept": true})),
        )
        .await;
    assert_eq!(status, 403, "an agent cannot accept its own proposal");
    let decided = t
        .uok(
            "POST",
            "/api/documents/proposals/decide",
            Some(json!({"version": proposal, "accept": true})),
        )
        .await;
    assert_eq!(decided["html"], "<p>Remote again.</p>\n");

    // children come one level at a time, from the graph
    let kids = t
        .uok("GET", "/api/documents/children?node=project", None)
        .await;
    let ctxs = kids["children"].as_array().unwrap();
    assert_eq!(ctxs.len(), 1);
    assert_eq!(ctxs[0]["level"], "context");
    let ctx = ctxs[0]["node"].as_str().unwrap();
    let cdoc = t
        .uok("GET", &format!("/api/documents?node={}", enc(ctx)), None)
        .await;
    assert_eq!(cdoc["exists"], false);
    let containers = cdoc["children"].as_array().unwrap();
    assert_eq!(containers.len(), 1);
    assert_eq!(containers[0]["level"], "container");
    let cont = t
        .uok(
            "GET",
            &format!(
                "/api/documents/children?node={}",
                enc(containers[0]["node"].as_str().unwrap())
            ),
            None,
        )
        .await;
    let comps = cont["children"].as_array().unwrap();
    assert_eq!(comps.len(), 2);
    assert!(comps
        .iter()
        .any(|c| c["node"] == json!(comp) && c["has_doc"] == true));
    assert!(comps.iter().any(|c| c["has_doc"] == false));

    // the graph's buttons: current, stale or none per node
    let st = t.uok("GET", "/api/documents/status", None).await;
    assert_eq!(st[&comp]["state"], "current");
    assert_eq!(st[ctx]["state"], "none");
    assert_eq!(st[format!("projects/{pid}")]["state"], "current");

    // the same through MCP (DOC-8), and the documentation agent type is seeded with its
    // built-in profile, its permission and nothing else
    let r = mcp_call(&t, "get_document", json!({"node": COMPONENT})).await;
    let text = r["result"]["content"][0]["text"]
        .as_str()
        .expect("tool text");
    let via_mcp: Value = serde_json::from_str(text).unwrap();
    assert_eq!(via_mcp["html"], "<p>Remote again.</p>\n");
    let types = t.uok("GET", "/api/agent-types", None).await;
    let doc_type = types
        .as_array()
        .or(types["agents"].as_array())
        .unwrap()
        .iter()
        .find(|a| a["name"] == "documentation")
        .expect("documentation is a default agent type")
        .clone();
    assert_eq!(doc_type["builtin"], true);
    assert_eq!(doc_type["prompt_file"], "documentation");
    assert_eq!(doc_type["permissions"], json!(["write_documents"]));
    let coding = types
        .as_array()
        .or(types["agents"].as_array())
        .unwrap()
        .iter()
        .find(|a| a["name"] == "coding")
        .unwrap()
        .clone();
    assert!(!coding["permissions"]
        .as_array()
        .unwrap()
        .contains(&json!("write_documents")));
    // its own cheap model setting, layered like every setting
    let settings = t
        .uok("GET", &format!("/api/scopes/project:{pid}/settings"), None)
        .await;
    assert_eq!(
        settings["resolved"]["documentation_model"]["value"],
        "claude-haiku-5-5"
    );
    assert_eq!(
        settings["resolved"]["documentation_depth"]["value"],
        "components"
    );
    t.stop().await;
}

// ---------------------------------------------------------------------- the agent

async fn accept_a_change(s: &Store, symbol: &str, tag: &str, change_log: &str) -> String {
    let p = s.project_id().unwrap();
    let w = s
        .enqueue(&NewWorkItem {
            project: p,
            agent_type: "coding".into(),
            kind: "implement".into(),
            target: Some(format!("code/{symbol}")),
            ..Default::default()
        })
        .await
        .unwrap();
    let wi = w["_key"].as_str().unwrap().to_string();
    // a coding agent holds the item while it works
    s.try_claim(&w, "test-coder", 600)
        .await
        .unwrap()
        .expect("claimed");
    s.open_proposal(&wi, &format!("change {symbol}"), "test", &[], "test")
        .await
        .unwrap();
    s.set_plan(&wi, json!({"summary": "x", "changes": []}), "orchestrator")
        .await
        .unwrap();
    s.transition(&wi, ProposalState::Approved, "human", "")
        .await
        .unwrap();
    s.transition(&wi, ProposalState::Building, "orchestrator", "")
        .await
        .unwrap();
    let node = s.symbol_id(symbol).await.unwrap();
    let v = s.version_in(&node, None).await.unwrap().unwrap();
    let doc = s.get_node(&v).await.unwrap();
    s.propose_version(
        &wi,
        &ProposeVersion {
            symbol: Some(symbol.into()),
            signature: doc["signature"].as_str().unwrap().into(),
            body: format!("// {tag}\n{}", doc["body"].as_str().unwrap()),
            by: Some("coder".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    // the coding agent records its change log on the work item
    s.log_activity(&wi, json!({"role": "coder", "message": change_log}), None)
        .await
        .unwrap();
    for st in [ProposalState::Reviewing, ProposalState::Testing] {
        s.transition(&wi, st, "orchestrator", "").await.unwrap();
    }
    // nothing is queued for documentation before the tests pass
    assert!(doc_items(s)
        .await
        .iter()
        .all(|w| w["task"]["source_work_item"] != json!(wi)));
    let (g, touched) = s.overlay_graph(&wi).await.unwrap();
    for t in s.affected_tests(&wi, &g, &touched).await.unwrap() {
        let sym = g.symbol(&t).unwrap();
        s.record_test_log(
            json!({"test": t, "test_version": sym.version, "closure_hash": g.closure_hash(&t).unwrap(),
                   "status": "pass", "formal": true, "output": "ok"}),
            None,
        )
        .await
        .unwrap();
    }
    s.submit_review(&wi, &[], "lgtm", "reviewer", "engine_reviewer")
        .await
        .unwrap();
    s.transition(&wi, ProposalState::Ready, "orchestrator", "")
        .await
        .unwrap();
    s.accept_proposal(&wi, "orchestrator", false).await.unwrap();
    s.complete_work_item(&wi, "test-coder", json!(change_log), json!({}))
        .await
        .unwrap();
    wi
}

async fn doc_items(s: &Store) -> Vec<Value> {
    let p = s.project_id().unwrap();
    s.list_work_items(Some(&p), None, 2000)
        .await
        .unwrap()
        .into_iter()
        .filter(|w| w["agent_type"] == "documentation")
        .collect()
}

fn answers(bodies: &[&str]) -> Value {
    json!({"scenario": "a11-docs", "responses": bodies.iter().map(|b| json!({
        "role": "documentation", "label": "document", "output": {"body": b}})).collect::<Vec<_>>()})
}

/// Criteria 3, 4 and 5 (DOC-5, DOC-6, C6.5): the documentation agent is queued when a work
/// item's tests have passed and it is accepted, for the stale nodes only, one node per run,
/// deepest first; its input carries the work item's change log; a container is rolled up from
/// its components' documents with no code; and a person's revision is never replaced.
#[tokio::test]
async fn the_documentation_agent_documents_stale_nodes_one_at_a_time() {
    let recording = Arc::new(
        RecordedBackend::from_value(&answers(&[
            "COMPONENT DOC v2: verifies a username and password.",
            "CONTAINER DOC v2\n\n::children",
            "CONTEXT DOC v2\n\n::children",
            "COMPONENT DOC v3 by the agent.",
            "CONTAINER DOC v3\n\n::children",
            "CONTEXT DOC v3\n\n::children",
        ]))
        .unwrap(),
    );
    let rec = recording.clone();
    let t = TestServer::start_with("a11agent", move |st, _| {
        st.dispatch = false;
        kodehub_server::install_agents(st, "http://127.0.0.1:1", EngineOptions::default());
        let e = Arc::try_unwrap(st.engine.take().unwrap()).ok().unwrap();
        st.engine = Some(Arc::new(e.with_backend(rec)));
    })
    .await;
    let d = AgentDispatcher {
        store: t.store.clone(),
        engine: t.state.engine.clone().unwrap(),
        owner: "test-dispatcher".into(),
        events: t.state.events.clone(),
    };
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let s = &t.store;
    let comp = t.q(COMPONENT);
    let other = t.q("components/password-hashing");
    let tree = s.tree(None).await.unwrap();
    let container = tree.parent.get(&comp).unwrap().clone();
    let context = tree.parent.get(&container).unwrap().clone();
    // importing a repository queues no documentation by itself
    assert!(doc_items(s).await.is_empty());

    // every node already has a current document
    for (n, body) in [
        (&comp, "COMPONENT DOC v1"),
        (&other, "OTHER COMPONENT DOC v1"),
        (&container, "CONTAINER DOC v1\n\n::children"),
        (&context, "CONTEXT DOC v1\n\n::children"),
    ] {
        s.write_document(
            n,
            &kodehub_store::docs::DocWrite {
                body: body.to_string(),
                by: t.q("agents/documentation"),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
    assert!(s.documentation_backlog().await.unwrap().is_empty());

    // a coding work item's tests pass and it is accepted
    let wi = accept_a_change(
        s,
        "verify_credentials",
        "lock check",
        "Locked accounts are now refused before the password is checked.",
    )
    .await;
    // …the documentation agent is queued for the stale nodes only: not the untouched component
    let items = doc_items(s).await;
    let targets: Vec<&str> = items.iter().filter_map(|w| w["target"].as_str()).collect();
    assert_eq!(items.len(), 3, "{targets:?}");
    for n in [&comp, &container, &context] {
        assert!(targets.contains(&n.as_str()), "{n} in {targets:?}");
    }
    assert!(!targets.contains(&other.as_str()));
    assert!(items
        .iter()
        .all(|w| w["task"]["source_work_item"] == json!(wi) && w["state"] == "queued"));

    // one node per run, deepest first
    assert!(d.tick().await.unwrap());
    let calls = recording.calls();
    assert_eq!(calls.len(), 1, "one agent task for one node");
    let c0 = &calls[0];
    assert_eq!(c0.role, Role::Documentation);
    assert_eq!(c0.model, "claude-haiku-5-5", "its own cheap model");
    assert!(c0.input.contains(&format!("- id: {comp}")), "{}", c0.input);
    // the work item's change log is the reason, and the code is read cold
    assert!(c0
        .input
        .contains("Locked accounts are now refused before the password is checked."));
    assert!(c0.input.contains("- mode: code"));
    assert!(c0.input.contains("### verify_credentials"));
    assert!(
        c0.input.contains("// lock check"),
        "the new code is in the input"
    );
    assert!(c0
        .system
        .contains("You are not the agent that wrote the code"));
    let cd = s.document_of(&comp, None).await.unwrap();
    assert_eq!(cd["stale"], false);
    assert_eq!(cd["written_by"], json!(t.q("agents/documentation")));
    assert!(cd["html"].as_str().unwrap().contains("COMPONENT DOC v2"));
    // the others are still stale, and still queued
    assert_eq!(
        s.document_of(&container, None).await.unwrap()["stale"],
        true
    );
    assert_eq!(
        doc_items(s)
            .await
            .iter()
            .filter(|w| w["state"] == "queued")
            .count(),
        2
    );

    // the container is built from its components' documents: no code in its input
    assert!(d.tick().await.unwrap());
    let calls = recording.calls();
    assert_eq!(calls.len(), 2);
    let c1 = &calls[1];
    assert!(c1.input.contains(&format!("- id: {container}")));
    assert!(c1.input.contains("- mode: rollup"));
    assert!(c1
        .input
        .contains("COMPONENT DOC v2: verifies a username and password."));
    assert!(c1.input.contains("OTHER COMPONENT DOC v1"));
    assert!(!c1.input.contains("## Code beneath"), "{}", c1.input);
    assert!(!c1.input.contains("// lock check") && !c1.input.contains("signature:"));
    assert!(d.tick().await.unwrap());
    assert!(!d.tick().await.unwrap(), "nothing left to do");
    assert!(recording.calls()[2].input.contains("CONTAINER DOC v2"));
    assert!(s.documentation_backlog().await.unwrap().is_empty());
    assert!(doc_items(s).await.iter().all(|w| w["state"] == "done"));
    // the revision records why it was written and for which work item
    let revs = s.document_revisions(&comp).await.unwrap();
    assert_eq!(revs[0]["work_item"], json!(wi));
    assert!(revs[0]["reason"]
        .as_str()
        .unwrap()
        .contains("Locked accounts"));
    // only the documentation role was ever run for documents
    assert!(recording
        .calls()
        .iter()
        .all(|c| c.role == Role::Documentation));

    // a person edits the component's document in the app…
    let h = t
        .uok(
            "PUT",
            "/api/documents",
            Some(json!({"node": COMPONENT, "body": "Written by a person."})),
        )
        .await;
    assert_eq!(h["written_by"], "users/tester");
    assert_eq!(h["human"], true);
    // …the code changes again, and the agent runs again
    let wi2 = accept_a_change(
        s,
        "verify_credentials",
        "second change",
        "Rate limiting added.",
    )
    .await;
    assert_eq!(
        doc_items(s)
            .await
            .iter()
            .filter(|w| w["state"] == "queued")
            .count(),
        3
    );
    while d.tick().await.unwrap() {}
    assert_eq!(recording.calls().len(), 6);
    assert!(recording.calls()[3].input.contains("written by a person"));
    assert!(recording.calls()[3].input.contains("Rate limiting added."));
    // the person's revision is still the document; the agent's is a proposal on top
    let after = s.document_of(&comp, None).await.unwrap();
    assert_eq!(after["version"], h["version"]);
    assert_eq!(after["html"], "<p>Written by a person.</p>\n");
    assert_eq!(after["proposals"].as_array().unwrap().len(), 1);
    assert!(after["proposals"][0]["html"]
        .as_str()
        .unwrap()
        .contains("COMPONENT DOC v3"));
    let revs = s.document_revisions(&comp).await.unwrap();
    assert_eq!(revs[0]["state"], "proposed");
    assert_eq!(revs[0]["work_item"], json!(wi2));
    assert!(revs
        .iter()
        .any(|r| r["current"] == true && r["written_by"] == "users/tester"));
    let done = doc_items(s).await;
    let item = done
        .iter()
        .find(|w| w["target"] == json!(comp) && w["task"]["source_work_item"] == json!(wi2))
        .unwrap();
    assert_eq!(item["result"]["proposed"], true, "{item}");
    // it is not asked for again while the proposal waits
    assert!(s.queue_documentation(None).await.unwrap().is_empty());
    assert_eq!(recording.remaining(), 0);
    t.stop().await;
}

/// A recording with no documentation answers (the demo's) still documents in recorded mode:
/// the built-in recorded answer names the node, and no model credential is needed.
#[tokio::test]
async fn recorded_mode_documents_without_scripted_answers() {
    let recording = Arc::new(
        RecordedBackend::from_value(&json!({"scenario": "empty", "responses": []})).unwrap(),
    );
    let rec = recording.clone();
    let t = TestServer::start_with("a11rec", move |st, _| {
        st.dispatch = false;
        kodehub_server::install_agents(st, "http://127.0.0.1:1", EngineOptions::default());
        let e = Arc::try_unwrap(st.engine.take().unwrap()).ok().unwrap();
        st.engine = Some(Arc::new(e.with_backend(rec)));
    })
    .await;
    let d = AgentDispatcher {
        store: t.store.clone(),
        engine: t.state.engine.clone().unwrap(),
        owner: "test-dispatcher".into(),
        events: t.state.events.clone(),
    };
    t.uok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    // a person asks for the documents now
    let q = t.uok("POST", "/api/documents/refresh", None).await;
    assert_eq!(q["queued"].as_array().unwrap().len(), 4);
    let mut runs = 0;
    while d.tick().await.unwrap() {
        runs += 1;
        assert_eq!(recording.calls().len(), runs, "one node per run");
    }
    assert_eq!(runs, 4);
    let comp = t
        .uok(
            "GET",
            &format!("/api/documents?node={}", enc(COMPONENT)),
            None,
        )
        .await;
    assert_eq!(comp["exists"], true);
    assert_eq!(comp["stale"], false);
    assert!(comp["html"]
        .as_str()
        .unwrap()
        .contains("<strong>credential-verification</strong> is a component"));
    assert!(comp["html"]
        .as_str()
        .unwrap()
        .contains("no model was called"));
    assert!(t.store.documentation_backlog().await.unwrap().is_empty());
    t.stop().await;
}
