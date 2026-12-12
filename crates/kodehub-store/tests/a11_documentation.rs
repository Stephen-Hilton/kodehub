//! Build spec A11 (documentation) at the store: plan step S4
//! (docs/11-build-spec-audit-and-plan.md), criteria 1, 2, 4, 5, 6, 7 and the store side of 9.
//! The API, the documentation agent and the UI are tested in
//! `crates/kodehub-server/tests/a11_documentation_api.rs` and `app/e2e/docs.spec.ts`.
use kodehub_store::docs::{doc_local_key, DocWrite, DOC_AGENT};
use kodehub_store::seed::import_dir;
use kodehub_store::testutil::{seed_dir, temp_store};
use kodehub_store::tree::TreeChanges;
use kodehub_store::{version_content_from_doc, Store, StoreError};
use serde_json::{json, Value};

async fn count(s: &Store, q: &str, bind: Value) -> usize {
    s.aql(q, bind).await.unwrap()[0].as_u64().unwrap() as usize
}

/// Give a code node a new version in the current release (its ancestors get new versions too).
async fn edit(s: &Store, key: &str, tag: &str) {
    let node = s.symbol_id(key).await.unwrap();
    let v = s
        .tree(None)
        .await
        .unwrap()
        .version(&node)
        .unwrap()
        .to_string();
    let mut c = version_content_from_doc(&s.get_node(&v).await.unwrap()).unwrap();
    c.body = format!("// {tag}\n{}", c.body);
    let (vid, _) = s
        .put_leaf_version(&node, &c, "test", None, None)
        .await
        .unwrap();
    let mut ch = TreeChanges::default();
    ch.leaves.insert(node, Some(vid));
    s.apply_tree_changes(None, &ch, "test", None).await.unwrap();
}

fn agent(body: &str) -> DocWrite {
    DocWrite {
        body: body.into(),
        by: format!("agents/{DOC_AGENT}"),
        ..Default::default()
    }
}

fn human(body: &str) -> DocWrite {
    DocWrite {
        body: body.into(),
        by: "users/alice".into(),
        human: true,
        ..Default::default()
    }
}

const COMPONENT: &str = "components/credential-verification";

/// Criterion 1 (DOC-1): `docs` and `doc_versions` with `documents`, `summarizes` and
/// `has_version`; at most one active document per node; revisions are immutable.
#[tokio::test]
async fn one_document_per_node_with_immutable_revisions() {
    let s = temp_store("a11one").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let comp = s.db.qid(COMPONENT).unwrap();
    let v = s
        .create_document(&comp, &agent("Checks a password."))
        .await
        .unwrap();
    assert_eq!(v["exists"], true);
    assert_eq!(v["kind"], "node_doc");
    assert_eq!(v["title"], "credential-verification");
    assert_eq!(v["html"], "<p>Checks a password.</p>\n");
    let doc_id = v["id"].as_str().unwrap().to_string();
    assert_eq!(doc_id, s.doc_id_for(&comp).unwrap());
    assert!(doc_id.ends_with(&doc_local_key(&comp)));

    // the graph: documents → the node, has_version → the revision, owned by the project
    let edges = s
        .aql(
            "RETURN {documents: (FOR e IN @@documents FILTER e._from == @d RETURN e._to),
                     versions: (FOR e IN @@has_version FILTER e._from == @d RETURN [e._to, e.state, e.seq]),
                     owned: LENGTH(FOR e IN @@owns FILTER e._to == @d RETURN 1)}",
            json!({"d": doc_id}),
        )
        .await
        .unwrap();
    assert_eq!(edges[0]["documents"], json!([comp]));
    assert_eq!(edges[0]["versions"], json!([[v["version"], "accepted", 1]]));
    assert_eq!(edges[0]["owned"], 1);

    // a second document for the same node is refused
    let err = s
        .create_document(&comp, &agent("Another one."))
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err}");
    assert_eq!(
        count(
            &s,
            "RETURN COUNT(FOR d IN @@docs FILTER d.node == @n RETURN 1)",
            json!({"n": comp})
        )
        .await,
        1
    );

    // a new revision is a new node; the old one never changes
    let first = v["version"].as_str().unwrap().to_string();
    let v2 = s
        .write_document(&comp, &agent("Checks a password against its hash."))
        .await
        .unwrap();
    let second = v2["version"].as_str().unwrap().to_string();
    assert_ne!(first, second);
    assert_eq!(
        s.get_node(&first).await.unwrap()["body"],
        "Checks a password."
    );
    let err =
        s.db.patch(
            "doc_versions",
            first.split_once('/').unwrap().1,
            &json!({"body": "rewritten"}),
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Immutable(_)), "{err}");
    // the same content written again makes nothing new
    let again = s
        .write_document(&comp, &agent("Checks a password against its hash."))
        .await
        .unwrap();
    assert_eq!(again["version"], json!(second));
    let revs = s.document_revisions(&comp).await.unwrap();
    assert_eq!(revs.len(), 2);
    assert_eq!(revs[0]["current"], true);
    assert_eq!(revs[1]["current"], false);
    // deterministic content hash: same body against the same version, same hash
    assert_eq!(
        revs[0]["content_hash"],
        json!(kodehub_core::markdown::revision_hash(
            "Checks a password against its hash.",
            revs[0]["written_against"].as_str(),
            None
        ))
    );

    // nodes that are not documentable are refused
    let t = s.symbol_id("test_verify_ok").await;
    if let Ok(test_node) = t {
        assert!(s.write_document(&test_node, &agent("x")).await.is_err());
    }
    assert!(s
        .write_document("requirements/nope", &agent("x"))
        .await
        .is_err());

    // retiring frees the node for a new document (still one document node)
    s.retire_document(&comp).await.unwrap();
    assert_eq!(s.document_of(&comp, None).await.unwrap()["exists"], false);
    let back = s
        .create_document(&comp, &agent("Back again."))
        .await
        .unwrap();
    assert_eq!(back["exists"], true);
    assert_eq!(back["id"], json!(doc_id));

    // summarizes: a parent's document points at its children's documents
    let container = s
        .tree(None)
        .await
        .unwrap()
        .parent
        .get(&comp)
        .unwrap()
        .clone();
    let cdoc = s
        .write_document(&container, &agent("The auth service.\n\n::children"))
        .await
        .unwrap();
    let sums = s
        .aql(
            "FOR e IN @@summarizes FILTER e._from == @p RETURN e._to",
            json!({"p": cdoc["id"]}),
        )
        .await
        .unwrap();
    assert_eq!(sums, vec![json!(doc_id)]);
    s.drop_db().await.unwrap();
}

/// Criterion 2 (DOC-4): `written_against` is recorded; a new version of the node makes the
/// document stale, with both versions reported; staleness is not stored.
#[tokio::test]
async fn staleness_is_computed_from_written_against() {
    let s = temp_store("a11stale").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let comp = s.db.qid(COMPONENT).unwrap();
    let v1 = s
        .tree(None)
        .await
        .unwrap()
        .version(&comp)
        .unwrap()
        .to_string();
    let d = s
        .write_document(&comp, &agent("Verifies credentials."))
        .await
        .unwrap();
    assert_eq!(d["written_against"], json!(v1));
    assert_eq!(d["current_version"], json!(v1));
    assert_eq!(d["stale"], false);
    assert_eq!(
        s.document_status().await.unwrap()[&comp]["state"],
        "current"
    );

    edit(&s, "verify_credentials", "changed").await;
    let v2 = s
        .tree(None)
        .await
        .unwrap()
        .version(&comp)
        .unwrap()
        .to_string();
    assert_ne!(v1, v2);
    let d = s.document_of(&comp, None).await.unwrap();
    assert_eq!(d["stale"], true);
    assert_eq!(d["written_against"], json!(v1));
    assert_eq!(d["current_version"], json!(v2));
    let st = s.document_status().await.unwrap();
    assert_eq!(st[&comp]["state"], "stale");
    assert_eq!(st[&comp]["written_against"], json!(v1));
    assert_eq!(st[&comp]["current_version"], json!(v2));

    // nothing about staleness is written anywhere: the stored documents are as they were
    let stored = s.get_node(d["id"].as_str().unwrap()).await.unwrap();
    assert!(stored.get("stale").is_none(), "{stored}");
    assert_eq!(stored["rendered"]["written_against"], json!(v1));
    let rev = s.get_node(d["version"].as_str().unwrap()).await.unwrap();
    assert!(rev.get("stale").is_none());

    // a revision written against the new version is current again
    let d = s
        .write_document(&comp, &agent("Verifies credentials, v2."))
        .await
        .unwrap();
    assert_eq!(d["stale"], false);
    assert_eq!(d["written_against"], json!(v2));
    s.drop_db().await.unwrap();
}

/// Criterion 4 (C6.5, DOC-5): a person's revision is authored by the person; an agent's next
/// revision does not replace it but is kept as a proposal on top, which a person decides.
#[tokio::test]
async fn an_agent_proposes_on_top_of_a_human_revision() {
    let s = temp_store("a11human").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let comp = s.db.qid(COMPONENT).unwrap();
    s.write_document(&comp, &agent("Agent text."))
        .await
        .unwrap();
    let h = s
        .write_document(&comp, &human("Human text."))
        .await
        .unwrap();
    assert_eq!(h["written_by"], "users/alice");
    assert_eq!(h["human"], true);
    assert_eq!(h["html"], "<p>Human text.</p>\n");
    let human_version = h["version"].clone();

    // the node changes, the agent runs again: the person's revision stays current
    edit(&s, "verify_credentials", "changed").await;
    let after = s
        .write_document(&comp, &agent("Agent rewrite."))
        .await
        .unwrap();
    assert_eq!(after["version"], human_version);
    assert_eq!(after["html"], "<p>Human text.</p>\n");
    assert_eq!(after["proposals"].as_array().unwrap().len(), 1);
    assert_eq!(after["proposals"][0]["html"], "<p>Agent rewrite.</p>\n");
    let revs = s.document_revisions(&comp).await.unwrap();
    assert_eq!(revs[0]["state"], "proposed");
    assert_eq!(revs[0]["current"], false);
    assert_eq!(revs[0]["written_by"], format!("agents/{DOC_AGENT}"));
    assert!(revs
        .iter()
        .any(|r| r["current"] == true && r["written_by"] == "users/alice"));
    // the proposal was written against the node's current version, so it is not asked for again
    let backlog = s.documentation_backlog().await.unwrap();
    assert!(
        !backlog.iter().any(|b| b["node"] == json!(comp)),
        "{backlog:?}"
    );

    // discarding leaves the person's text; accepting makes the proposal current
    let proposed = revs[0]["version"].as_str().unwrap().to_string();
    let d = s
        .decide_document_proposal(&proposed, false, "users/alice")
        .await
        .unwrap();
    assert_eq!(d["version"], human_version);
    assert!(d["proposals"].as_array().unwrap().is_empty());
    assert!(s
        .decide_document_proposal(&proposed, true, "users/alice")
        .await
        .is_err());
    let again = s
        .write_document(&comp, &agent("Agent rewrite two."))
        .await
        .unwrap();
    let p2 = again["proposals"][0]["version"]
        .as_str()
        .unwrap()
        .to_string();
    let d = s
        .decide_document_proposal(&p2, true, "users/alice")
        .await
        .unwrap();
    assert_eq!(d["version"], json!(p2));
    assert_eq!(d["html"], "<p>Agent rewrite two.</p>\n");
    assert_eq!(d["stale"], false);
    s.drop_db().await.unwrap();
}

/// Criteria 5 and 6 (DOC-6, DOC-7, DOC-13, DOC-14): depth, roll-up input without code, parents
/// that only hold a placeholder, and a child list that comes from the graph.
#[tokio::test]
async fn depth_rollup_and_children_from_the_graph() {
    let s = temp_store("a11roll").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let project = s.project_id().unwrap();
    assert_eq!(s.documentation_depth(&project).await.unwrap(), "components");
    // default depth: contexts, containers and components need documents; code nodes do not
    let backlog = s.documentation_backlog().await.unwrap();
    let levels: Vec<&str> = backlog
        .iter()
        .map(|b| b["level"].as_str().unwrap())
        .collect();
    assert_eq!(
        levels,
        vec!["component", "component", "container", "context"]
    );
    assert!(backlog.iter().all(|b| b["reason"] == "missing"));

    // one work item per node, deepest first, nothing queued twice
    let queued = s.queue_documentation(None).await.unwrap();
    assert_eq!(queued.len(), 4);
    assert!(queued.iter().all(|w| w["agent_type"] == DOC_AGENT));
    assert!(queued[0]["priority"].as_i64() > queued[3]["priority"].as_i64());
    assert!(s.queue_documentation(None).await.unwrap().is_empty());

    // a component reads its code cold; a container reads its components' documents and no code
    let comp = s.db.qid(COMPONENT).unwrap();
    let t = s.tree(None).await.unwrap();
    let container = t.parent.get(&comp).unwrap().clone();
    let cin = s.documentation_input(&comp).await.unwrap();
    assert_eq!(cin["mode"], "code");
    assert!(cin["code"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == "verify_credentials" && !c["body"].as_str().unwrap().is_empty()));
    assert!(cin["children"].as_array().unwrap().is_empty());
    for c in t.child_nodes(&container) {
        if c.starts_with("components/") {
            s.write_document(&c, &agent(&format!("DOC OF {c}")))
                .await
                .unwrap();
        }
    }
    let rin = s.documentation_input(&container).await.unwrap();
    assert_eq!(rin["mode"], "rollup");
    assert!(
        rin["code"].as_array().unwrap().is_empty(),
        "no code in a roll-up"
    );
    let kids = rin["children"].as_array().unwrap();
    assert_eq!(kids.len(), 2);
    assert!(kids
        .iter()
        .any(|k| k["body"] == json!(format!("DOC OF {comp}"))));
    assert!(!rin.to_string().contains("fn "), "{rin}");

    // setting the depth to `code` adds the code nodes
    s.register_user("alice", "pw-alice-123", "Alice")
        .await
        .unwrap();
    let (token, _) = s.login("alice", "pw-alice-123").await.unwrap();
    let who = s.authenticate(&token).await.unwrap();
    s.set_setting(&who, "app", "documentation_depth", Some(json!("code")))
        .await
        .unwrap();
    let deep = s.documentation_backlog().await.unwrap();
    assert_eq!(deep.iter().filter(|b| b["level"] == "code").count(), 13);
    assert_eq!(deep[0]["level"], "code");
    let cin = s.documentation_input(&comp).await.unwrap();
    assert_eq!(
        cin["mode"], "rollup",
        "with code documented, a component rolls up"
    );
    assert!(s
        .set_setting(
            &who,
            "app",
            "documentation_depth",
            Some(json!("everything"))
        )
        .await
        .is_err());
    s.set_setting(&who, "app", "documentation_depth", None)
        .await
        .unwrap();

    // a parent's body holds only its own text and the place for its children
    let (page, _) = s.project_document().await.unwrap();
    let revs = s.document_revisions("project").await.unwrap();
    let body = revs[0]["body"].as_str().unwrap();
    assert!(body.contains("::children"));
    assert!(
        !body.contains("DOC OF"),
        "children are never copied: {body}"
    );
    assert!(page["html"]
        .as_str()
        .unwrap()
        .contains("<div class=\"doc-children\"></div>"));

    // adding a context changes the child list; the project document gets no new revision
    let before = s.document_children("project", None).await.unwrap();
    assert_eq!(before.len(), 1);
    let created = s
        .insert_node("contexts", json!({"title": "Billing"}))
        .await
        .unwrap();
    let ctx = created["_id"].as_str().unwrap().to_string();
    s.insert_edge("contains", &s.project_node().unwrap(), &ctx, json!({}))
        .await
        .unwrap();
    let after = s.document_children("project", None).await.unwrap();
    assert_eq!(after.len(), 2);
    assert!(after
        .iter()
        .any(|c| c["title"] == "Billing" && c["has_doc"] == false));
    assert_eq!(
        s.document_revisions("project").await.unwrap().len(),
        revs.len()
    );
    let (page2, _) = s.project_document().await.unwrap();
    assert_eq!(page2["version"], page["version"]);
    s.drop_db().await.unwrap();
}

/// Criteria 7 and 9 (DOC-2, DOC-3, DOC-9, DOC-15): the project document exists from creation
/// and is read by key; a release document is created with its release and frozen with it,
/// pinning child revisions.
#[tokio::test]
async fn project_and_release_documents() {
    let s = temp_store("a11rel").await.unwrap();
    // a fresh project already has its document and its first release's document
    let (page, cost) = s.project_document().await.unwrap();
    assert_eq!(page["exists"], true);
    assert_eq!(page["kind"], "readme");
    assert_eq!(page["written_by"], "system");
    assert!(page["html"]
        .as_str()
        .unwrap()
        .contains("<h2>Philosophy</h2>"));
    // read by key: one document through the primary index, no scan and no walk
    assert_eq!(cost["documents"], 1);
    assert_eq!(cost["scanned_full"], 0);
    assert_eq!(cost["scanned_index"], 1);

    // it is drawn from the philosophy, and the rendered cache follows each new revision
    s.set_philosophy("Small, **boring**, correct.", "alice")
        .await
        .unwrap();
    let (p2, cost2) = s.project_document().await.unwrap();
    assert_ne!(p2["version"], page["version"]);
    assert!(p2["html"]
        .as_str()
        .unwrap()
        .contains("<strong>boring</strong>"));
    assert_eq!(cost2["scanned_index"], 1);
    let stored = s.get_node(p2["id"].as_str().unwrap()).await.unwrap();
    assert_eq!(stored["rendered"]["version"], p2["version"]);
    assert_eq!(stored["rendered"]["html"], p2["html"]);
    // a person's edit is kept when the philosophy changes later
    s.write_document("project", &human("# Mine\n\n::children"))
        .await
        .unwrap();
    s.set_philosophy("Something else.", "alice").await.unwrap();
    let (p3, _) = s.project_document().await.unwrap();
    assert!(p3["html"].as_str().unwrap().contains("<h1>Mine</h1>"));

    import_dir(&s, &seed_dir()).await.unwrap();
    let comp = s.db.qid(COMPONENT).unwrap();
    let ctx = s
        .tree(None)
        .await
        .unwrap()
        .nodes_in("contexts")
        .next()
        .unwrap()
        .clone();
    let r1 = s.current_release().await.unwrap();
    let rd = s.document_of(&r1, None).await.unwrap();
    assert_eq!(rd["exists"], true);
    assert_eq!(rd["kind"], "release_doc");
    assert_eq!(rd["title"], "Release 0.1.0");
    assert_eq!(rd["final"], false, "an open release is not final");
    assert!(rd["html"].as_str().unwrap().contains("Release 0.1.0"));
    assert_eq!(rd["children"].as_array().unwrap().len(), 1);

    s.write_document(&comp, &agent("Component, as released."))
        .await
        .unwrap();
    s.write_document(&ctx, &agent("Context, as released."))
        .await
        .unwrap();
    // the open release follows the latest revision of each child
    let live = s.document_of(&comp, Some(&r1)).await.unwrap();
    assert_eq!(live["html"], "<p>Component, as released.</p>\n");

    // freezing the release freezes its document and pins each child revision
    s.freeze_release(&r1, "alice", "shipped").await.unwrap();
    let frozen = s.document_of(&r1, None).await.unwrap();
    assert_eq!(frozen["frozen"], true);
    assert_eq!(frozen["final"], true);
    let pins = s.document_revisions(&r1).await.unwrap()[0]["pins"].clone();
    assert_eq!(pins[&comp], live["version"]);
    assert!(pins[&ctx].is_string());
    let err = s
        .write_document(&r1, &human("rewrite history"))
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Immutable(_)), "{err}");

    // a later revision of a child does not change what the frozen release shows
    s.write_document(&comp, &agent("Component, later."))
        .await
        .unwrap();
    let pinned = s.document_of(&comp, Some(&r1)).await.unwrap();
    assert_eq!(pinned["html"], "<p>Component, as released.</p>\n");
    assert_eq!(pinned["pinned"], true);
    assert_eq!(pinned["version"], live["version"]);
    // …while the next (open) release, created by the freeze, follows the latest
    let r2 = s.current_release().await.unwrap();
    assert_ne!(r1, r2);
    let r2doc = s.document_of(&r2, None).await.unwrap();
    assert_eq!(r2doc["exists"], true);
    assert_eq!(r2doc["final"], false);
    assert!(r2doc["html"]
        .as_str()
        .unwrap()
        .contains("Based on release 0.1.0"));
    let now = s.document_of(&comp, Some(&r2)).await.unwrap();
    assert_eq!(now["html"], "<p>Component, later.</p>\n");
    // the release document summarizes its contexts' documents
    let sums = count(
        &s,
        "RETURN COUNT(FOR e IN @@summarizes FILTER e._from == @d RETURN 1)",
        json!({"d": frozen["id"]}),
    )
    .await;
    assert_eq!(sums, 1);
    s.drop_db().await.unwrap();
}

/// DOC-6 for every open release: a context's document is summarized by the document of each
/// open release that holds the context, not only the current one. A frozen release's document
/// is left as it was.
#[tokio::test]
async fn every_open_release_document_summarizes_its_contexts() {
    let s = temp_store("a11sum").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let ctx = s.db.qid("contexts/authentication").unwrap();
    let r1 = s.current_release().await.unwrap();
    // several releases are open at once: the head of the stream and two hotfixes of the
    // release before it (one stream, D-142), all made before any context document exists
    let head = s.create_release(None, Some(&r1), "alice").await.unwrap()["_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(s.current_release().await.unwrap(), head);
    assert_eq!(s.get_node(&r1).await.unwrap()["state"], "frozen");
    for _ in 0..2 {
        s.create_hotfix(&r1, None, "alice").await.unwrap();
    }
    // …and one that is frozen before the document is written
    let frozen = s.create_hotfix(&r1, None, "alice").await.unwrap()["_id"]
        .as_str()
        .unwrap()
        .to_string();
    s.freeze_release(&frozen, "alice", "shipped").await.unwrap();
    let open: Vec<String> = s
        .list_releases()
        .await
        .unwrap()
        .iter()
        .filter(|r| r["state"] != "frozen")
        .map(|r| r["_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(open.len(), 3, "{open:?}");
    assert!(open.contains(&head));

    let written = s
        .write_document(&ctx, &agent("Signing in and out."))
        .await
        .unwrap();
    let ctx_doc = written["id"].as_str().unwrap().to_string();
    for r in &open {
        let rdoc = s.doc_id_for(r).unwrap();
        let n = count(
            &s,
            "RETURN COUNT(FOR e IN @@summarizes FILTER e._from == @r AND e._to == @c RETURN 1)",
            json!({"r": rdoc, "c": ctx_doc}),
        )
        .await;
        assert_eq!(
            n, 1,
            "the document of open release {r} summarizes the context"
        );
    }
    let n = count(
        &s,
        "RETURN COUNT(FOR e IN @@summarizes FILTER e._from == @r RETURN 1)",
        json!({"r": s.doc_id_for(&frozen).unwrap()}),
    )
    .await;
    assert_eq!(n, 0, "a frozen release's document is not touched");
    s.drop_db().await.unwrap();
}
