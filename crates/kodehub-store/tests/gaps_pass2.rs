//! Gap closing, pass 2 (D-142 to D-146), at the store:
//! one stream with one open head (B3, H-18), work in flight when a release freezes (B4.9,
//! `has_work_item`), the work item's own properties (A10.2), the one resolver of an agent's
//! model (N-5), `written_against` (DOC-4) and nodes that hang from nothing (N-20).
use kodehub_core::model::ProposalState;
use kodehub_store::docs::DocWrite;
use kodehub_store::proposals::ProposeVersion;
use kodehub_store::queue::NewWorkItem;
use kodehub_store::releases::NewRelease;
use kodehub_store::seed::import_dir;
use kodehub_store::testutil::{seed_dir, temp_store};
use kodehub_store::{Store, StoreError};
use serde_json::{json, Value};

async fn work_item(s: &Store, target: &str, release: Option<&str>) -> String {
    let w = s
        .enqueue(&NewWorkItem {
            project: s.project_id().unwrap(),
            agent_type: "coding".into(),
            kind: "implement".into(),
            target: Some(target.into()),
            release: release.map(str::to_string),
            ..Default::default()
        })
        .await
        .unwrap();
    w["_key"].as_str().unwrap().to_string()
}

async fn building(s: &Store, wi: &str) {
    s.open_proposal(wi, "change", "test", &[], "test")
        .await
        .unwrap();
    s.set_plan(wi, json!({"summary": "x", "changes": []}), "orchestrator")
        .await
        .unwrap();
    s.transition(wi, ProposalState::Approved, "human", "")
        .await
        .unwrap();
    s.transition(wi, ProposalState::Building, "orchestrator", "")
        .await
        .unwrap();
}

async fn propose_body(s: &Store, wi: &str, symbol: &str, prefix: &str) {
    let node = s.symbol_id(symbol).await.unwrap();
    let release = s.work_item(wi).await.unwrap()["release"]
        .as_str()
        .map(str::to_string);
    let v = s
        .version_in(&node, release.as_deref())
        .await
        .unwrap()
        .unwrap();
    let doc = s.get_node(&v).await.unwrap();
    s.propose_version(
        wi,
        &ProposeVersion {
            symbol: Some(symbol.into()),
            signature: doc["signature"].as_str().unwrap().into(),
            body: format!("{prefix}\n{}", doc["body"].as_str().unwrap()),
            by: Some("coder".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
}

/// Reviewing → testing → ready, with a formal pass of every affected test and a review by
/// someone other than the author.
async fn make_ready(s: &Store, wi: &str) {
    for to in [
        ProposalState::Reviewing,
        ProposalState::Testing,
        ProposalState::Ready,
    ] {
        s.transition(wi, to, "orchestrator", "").await.unwrap();
    }
    let (g, touched) = s.overlay_graph(wi).await.unwrap();
    for t in s.affected_tests(wi, &g, &touched).await.unwrap() {
        let sym = g.symbol(&t).unwrap();
        s.record_test_log(
            json!({"test": t, "test_version": sym.version, "closure_hash": g.closure_hash(&t).unwrap(),
                   "status": "pass", "formal": true, "output": "ok"}),
            None,
        )
        .await
        .unwrap();
    }
    s.submit_review(wi, &[], "lgtm", "reviewer", "engine_reviewer")
        .await
        .unwrap();
}

async fn edges_to(s: &Store, wi: &str) -> Vec<Value> {
    s.aql(
        "FOR e IN @@has_work_item FILTER e._to == CONCAT('work_items/', @k) RETURN e._from",
        json!({"k": wi}),
    )
    .await
    .unwrap()
}

async fn state_of(s: &Store, release: &str) -> Value {
    s.get_node(release).await.unwrap()["state"].clone()
}

fn id_of(v: &Value) -> String {
    v["_id"].as_str().unwrap().to_string()
}

/// B3, H-18 (D-142): the stream has one open release, its head. Opening the next release
/// freezes the head; a hotfix of a frozen release is open beside the head and nothing
/// continues it; the head is never lost, whatever is refused.
#[tokio::test]
async fn the_stream_has_one_open_head_and_hotfixes_stand_beside_it() {
    let s = temp_store("p2stream").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let r1 = s.current_release().await.unwrap();
    assert_eq!(s.open_stream_releases().await.unwrap(), vec![r1.clone()]);

    // the next release: the head before it is now a fixed mark
    let r2 = s.create_release(None, None, "alice").await.unwrap();
    let r2_id = id_of(&r2);
    assert_eq!(r2["based_on"], json!(r1), "it follows the head");
    assert_eq!(state_of(&s, &r1).await, "frozen");
    assert_eq!(
        s.get_node(&r1).await.unwrap()["frozen_reason"],
        "the next release was opened"
    );
    assert_eq!(s.current_release().await.unwrap(), r2_id);
    assert_eq!(s.open_stream_releases().await.unwrap(), vec![r2_id.clone()]);
    assert_eq!(
        r2["root_hash"],
        s.get_node(&r1).await.unwrap()["root_hash"],
        "it starts with the same tree"
    );

    // however many are opened, one is open on the stream
    let mut head = r2_id.clone();
    for _ in 0..3 {
        let next = id_of(&s.create_release(None, Some(&head), "alice").await.unwrap());
        assert_eq!(state_of(&s, &head).await, "frozen");
        assert_eq!(s.open_stream_releases().await.unwrap(), vec![next.clone()]);
        assert_eq!(s.stream_head().await.unwrap(), Some(next.clone()));
        head = next;
    }

    // a hotfix of a frozen release is open beside the head; the head stays the current one
    let hot = s.create_hotfix(&r1, None, "alice").await.unwrap();
    let hot_id = id_of(&hot);
    assert_eq!(hot["hotfix_of"], json!(r1));
    assert_eq!(state_of(&s, &hot_id).await, "open");
    assert_eq!(
        state_of(&s, &head).await,
        "open",
        "a hotfix freezes nothing"
    );
    assert_eq!(s.current_release().await.unwrap(), head);
    assert_eq!(s.open_stream_releases().await.unwrap(), vec![head.clone()]);
    // the same through `based_on` a frozen release
    let hot2 = s
        .create_release_with(
            &NewRelease {
                based_on: Some(r2_id.clone()),
                ..Default::default()
            },
            "alice",
        )
        .await
        .unwrap();
    assert_eq!(hot2["hotfix_of"], json!(r2_id));
    assert_eq!(s.current_release().await.unwrap(), head);

    // nothing continues a hotfix: that would be a second head
    let n_before = s.list_releases().await.unwrap().len();
    let err = s
        .create_release(None, Some(&hot_id), "alice")
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err:?}");
    assert!(err.to_string().contains("one stream"), "{err}");
    // a refused label leaves the head open and makes nothing
    let taken = s.get_node(&r1).await.unwrap();
    let err = s
        .create_release_with(
            &NewRelease {
                major: taken["major"].as_u64(),
                minor: taken["minor"].as_u64(),
                patch: taken["patch"].as_u64(),
                ..Default::default()
            },
            "alice",
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err:?}");
    assert_eq!(state_of(&s, &head).await, "open");
    assert_eq!(s.list_releases().await.unwrap().len(), n_before);

    // a change goes into the head alone: no other release moves
    let before: Vec<(String, Value)> = s
        .list_releases()
        .await
        .unwrap()
        .iter()
        .map(|r| (id_of(r), r["root_hash"].clone()))
        .collect();
    let w = work_item(&s, "code/verify_credentials", None).await;
    assert_eq!(s.work_item(&w).await.unwrap()["release"], json!(head));
    building(&s, &w).await;
    propose_body(&s, &w, "verify_credentials", "// head").await;
    make_ready(&s, &w).await;
    s.accept_proposal(&w, "test", false).await.unwrap();
    for (id, hash) in &before {
        let now = s.get_node(id).await.unwrap()["root_hash"].clone();
        if *id == head {
            assert_ne!(&now, hash, "the head took the change");
        } else {
            assert_eq!(&now, hash, "{id} did not move");
        }
    }

    // freezing the head opens the next one; freezing a hotfix opens nothing
    s.set_current_release(&hot_id).await.unwrap();
    let n = s.list_releases().await.unwrap().len();
    s.freeze_release(&hot_id, "alice", "shipped").await.unwrap();
    assert_eq!(s.list_releases().await.unwrap().len(), n);
    assert_eq!(
        s.current_release().await.unwrap(),
        head,
        "the current release goes back to the head when the hotfix it pointed at froze"
    );
    s.freeze_release(&head, "alice", "milestone").await.unwrap();
    let heads = s.open_stream_releases().await.unwrap();
    assert_eq!(heads.len(), 1);
    assert_ne!(heads[0], head);
    assert_eq!(s.current_release().await.unwrap(), heads[0]);
    assert_eq!(
        s.get_node(&heads[0]).await.unwrap()["based_on"],
        json!(head)
    );
    assert!(s.check_invariants().await.unwrap().is_empty());
    s.drop_db().await.unwrap();
}

/// B4.9, A10.2 `has_work_item` (D-142): work in flight when its release freezes goes on in
/// the release that follows, and is accepted there. Finished work stays where it was accepted.
#[tokio::test]
async fn work_in_flight_follows_the_stream_when_its_release_freezes() {
    let s = temp_store("p2flight").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let r1 = s.current_release().await.unwrap();
    let vc = s.symbol_id("verify_credentials").await.unwrap();
    let hp = s.symbol_id("hash_password").await.unwrap();

    // one change accepted into r1, one still being built, one only queued
    let done = work_item(&s, "code/hash_password", None).await;
    building(&s, &done).await;
    propose_body(&s, &done, "hash_password", "// accepted in r1").await;
    make_ready(&s, &done).await;
    s.accept_proposal(&done, "test", false).await.unwrap();
    let flying = work_item(&s, "code/verify_credentials", None).await;
    building(&s, &flying).await;
    propose_body(&s, &flying, "verify_credentials", "// in flight").await;
    let queued = work_item(&s, "code/check_password", None).await;
    for w in [&done, &flying, &queued] {
        assert_eq!(s.work_item(w).await.unwrap()["release"], json!(r1));
    }
    let r1_tree = s.tree(Some(&r1)).await.unwrap();

    // the release freezes, as it does on its first deployment beyond the lowest environment
    s.freeze_release(&r1, "alice", "deployed to qa")
        .await
        .unwrap();
    let r2 = s.current_release().await.unwrap();
    assert_ne!(r2, r1);
    for w in [&flying, &queued] {
        assert_eq!(
            s.work_item(w).await.unwrap()["release"],
            json!(r2),
            "{w} goes on in the release that follows"
        );
        assert_eq!(edges_to(&s, w).await, vec![json!(r2)]);
    }
    assert_eq!(s.work_item(&done).await.unwrap()["release"], json!(r1));
    assert_eq!(edges_to(&s, &done).await, vec![json!(r1)]);
    assert_eq!(s.get_proposal(&flying).await.unwrap()["release"], json!(r2));

    // the work in flight is finished and accepted: into r2, and r1 is as it was frozen
    make_ready(&s, &flying).await;
    let checks = s.accept_proposal(&flying, "test", false).await.unwrap();
    assert!(checks.ok(), "{checks:?}");
    assert_eq!(
        s.get_proposal(&flying).await.unwrap()["state"],
        json!("accepted")
    );
    let r2_tree = s.tree(Some(&r2)).await.unwrap();
    assert_ne!(r2_tree.version(&vc), r1_tree.version(&vc));
    assert_eq!(r2_tree.version(&hp), r1_tree.version(&hp));
    let r1_again = s.tree(Some(&r1)).await.unwrap();
    assert_eq!(r1_again.version(&vc), r1_tree.version(&vc));
    assert_eq!(
        s.verify_release(&r1).await.unwrap()["ok"],
        true,
        "the frozen release still verifies"
    );

    // new work cannot name a frozen release
    let err = s
        .enqueue(&NewWorkItem {
            project: s.project_id().unwrap(),
            agent_type: "coding".into(),
            kind: "implement".into(),
            target: Some("code/verify_credentials".into()),
            release: Some(r1.clone()),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err:?}");
    assert!(err.to_string().contains("is frozen"), "{err}");

    // opening the next release by hand moves work the same way
    let r3 = id_of(&s.create_release(None, None, "alice").await.unwrap());
    assert_eq!(s.work_item(&queued).await.unwrap()["release"], json!(r3));
    assert_eq!(edges_to(&s, &queued).await, vec![json!(r3)]);
    assert_eq!(s.work_item(&flying).await.unwrap()["release"], json!(r2));

    // work in flight on a hotfix that freezes goes to the head of the stream
    let hot = id_of(&s.create_hotfix(&r1, None, "alice").await.unwrap());
    let fix = work_item(&s, "code/verify_credentials", Some(&hot)).await;
    assert_eq!(edges_to(&s, &fix).await, vec![json!(hot)]);
    s.freeze_release(&hot, "alice", "shipped").await.unwrap();
    assert_eq!(s.work_item(&fix).await.unwrap()["release"], json!(r3));
    assert_eq!(edges_to(&s, &fix).await, vec![json!(r3)]);
    s.drop_db().await.unwrap();
}

/// A10.2 (N-13): `plan`, `review_findings`, `test_results` and `change_log` are properties of
/// the work item itself, written as the work goes on.
#[tokio::test]
async fn a_work_item_carries_its_plan_findings_results_and_change_log() {
    let s = temp_store("p2props").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let w = work_item(&s, "code/verify_credentials", None).await;
    let fresh = s.work_item(&w).await.unwrap();
    for k in ["plan", "review_findings", "test_results", "change_log"] {
        assert!(fresh.get(k).is_none(), "{k} is optional: absent until set");
    }
    building(&s, &w).await;
    assert_eq!(s.work_item(&w).await.unwrap()["plan"], "x");
    s.patch_proposal(
        &w,
        json!({"plan": "Change the comparison to constant time."}),
    )
    .await
    .unwrap();
    assert_eq!(
        s.work_item(&w).await.unwrap()["plan"],
        "Change the comparison to constant time."
    );
    propose_body(&s, &w, "verify_credentials", "// p").await;
    s.submit_review(
        &w,
        &[json!({"severity": "minor", "location": "verify_credentials", "finding": "name it"})],
        "one note",
        "reviewer",
        "engine_reviewer",
    )
    .await
    .unwrap();
    s.submit_review(&w, &[], "fine now", "reviewer", "engine_reviewer")
        .await
        .unwrap();
    let doc = s.work_item(&w).await.unwrap();
    let findings = doc["review_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{doc}");
    assert_eq!(findings[0]["finding"], "name it");
    assert_eq!(findings[0]["round"], 0);
    assert_eq!(
        doc["proposal"]["reviews"].as_array().unwrap().len(),
        2,
        "the rounds stay in the proposal"
    );
    let results = json!([{"test": "tests/x", "name": "x", "status": "pass"}]);
    s.patch_proposal(&w, json!({"test_results": results}))
        .await
        .unwrap();
    assert_eq!(s.work_item(&w).await.unwrap()["test_results"], results);

    // the change log is written when the work is finished
    let claimed = s
        .claim_next("worker-1", &["coding".to_string()], 60)
        .await
        .unwrap();
    let key = match claimed {
        Some(c) => c["_key"].as_str().unwrap().to_string(),
        None => panic!("nothing to claim"),
    };
    assert_eq!(key, w);
    s.complete_work_item(
        &w,
        "worker-1",
        json!("Compared in constant time; no caller changed."),
        json!({}),
    )
    .await
    .unwrap();
    assert_eq!(
        s.work_item(&w).await.unwrap()["change_log"],
        "Compared in constant time; no caller changed."
    );
    s.drop_db().await.unwrap();
}

/// N-5, A10.2 `agents.model` (D-143): one resolver. The agent type's own model, else the
/// model setting when someone set it, else a default on the hub chain or the cluster; the
/// documentation agent falls back to its setting's built-in default.
#[tokio::test]
async fn an_agents_model_has_one_resolver() {
    let s = temp_store("p2model").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let project = s.project_id().unwrap();
    let doc_id = s.agent("documentation").await.unwrap()["_id"]
        .as_str()
        .unwrap()
        .to_string();
    let coding_id = s.agent("coding").await.unwrap()["_id"]
        .as_str()
        .unwrap()
        .to_string();

    // nothing set: the documentation agent runs on its setting's default, and that is what
    // the inherited-property read says; nobody chose for the coding agent
    let m = s.agent_model("documentation").await.unwrap();
    assert_eq!(m["value"], "claude-haiku-5-5", "{m}");
    assert_eq!(m["via"], "setting");
    assert_eq!(m["source"], "settings/documentation_model");
    assert_eq!(m["layer"], "default");
    assert_eq!(s.resolve_inherited(&doc_id, "model").await.unwrap(), m);
    assert_eq!(
        s.inherited(&doc_id).await.unwrap()["properties"]["model"],
        m
    );
    let c = s.agent_model("coding").await.unwrap();
    assert_eq!(c["value"], Value::Null, "{c}");
    assert_eq!(c["via"], "role");

    // a cluster default applies to both, and is what the engine's resolver returns
    s.set_cluster_defaults(&json!({"model": "cluster-model-x"}))
        .await
        .unwrap();
    for role in ["documentation", "coding"] {
        let m = s.agent_model(role).await.unwrap();
        assert_eq!(m["value"], "cluster-model-x", "{role}: {m}");
        assert_eq!(m["via"], "cluster");
    }
    assert_eq!(
        s.resolve_inherited(&coding_id, "model").await.unwrap()["value"],
        "cluster-model-x"
    );

    // a setting someone set is nearer than the cluster
    s.register_user("owner", "password123", "Owner")
        .await
        .unwrap();
    let (tok, _) = s.login("owner", "password123").await.unwrap();
    let owner = s.authenticate(&tok).await.unwrap();
    s.set_setting(
        &owner,
        &format!("project:{project}"),
        "agent_model",
        Some(json!("project-model-y")),
    )
    .await
    .unwrap();
    let c = s.agent_model("coding").await.unwrap();
    assert_eq!(c["value"], "project-model-y", "{c}");
    assert_eq!(c["via"], "setting");
    assert_eq!(c["source"], "settings/agent_model");
    assert_eq!(
        s.agent_model("documentation").await.unwrap()["value"],
        "cluster-model-x",
        "the documentation agent has its own setting"
    );

    // the agent type's own model is nearest
    s.set_inherited(&coding_id, "model", Some(&json!("own-model-z")))
        .await
        .unwrap();
    let c = s.agent_model("coding").await.unwrap();
    assert_eq!(c["value"], "own-model-z");
    assert_eq!(c["via"], "self");
    assert_eq!(c["inherited"], false);
    s.drop_db().await.unwrap();
}

/// DOC-4: `written_against` is an exact version of the documented node. A version that does
/// not exist, or one of another node, is refused; an earlier version of the node is kept.
#[tokio::test]
async fn written_against_names_a_version_of_the_documented_node() {
    let s = temp_store("p2against").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let comp = s.db.qid("components/credential-verification").unwrap();
    let other = s.db.qid("components/password-hashing").unwrap();
    let tree = s.tree(None).await.unwrap();
    let v_comp = tree.version(&comp).unwrap().to_string();
    let v_other = tree.version(&other).unwrap().to_string();
    let write = |against: Option<String>| DocWrite {
        body: "Checks a username and password.".into(),
        by: "users/alice".into(),
        human: true,
        written_against: against,
        work_item: None,
        reason: None,
    };
    for bad in [
        s.db.qid("component_versions/doesnotexist").unwrap(),
        v_other.clone(),
    ] {
        let err = s
            .write_document(&comp, &write(Some(bad.clone())))
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::Invalid(_)), "{bad}: {err:?}");
        assert!(
            err.to_string().contains("is not a version of"),
            "{bad}: {err}"
        );
    }
    assert!(
        s.document_of(&comp, None).await.unwrap()["id"].is_null()
            || s.document_of(&comp, None).await.unwrap()["current"].is_null(),
        "nothing was written by the refused calls"
    );
    // the node's own version is taken, and reported
    let d = s
        .write_document(&comp, &write(Some(v_comp.clone())))
        .await
        .unwrap();
    assert_eq!(d["written_against"], json!(v_comp));
    assert_eq!(d["stale"], false);
    // the project has no versions to be written against
    let err = s
        .write_document(&s.project_node().unwrap(), &write(Some(v_comp.clone())))
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err:?}");
    s.drop_db().await.unwrap();
}

/// N-20: project contents hang from the project node. A context, container or component
/// that no `contains` edge leads to is reported by the invariant check until it is placed.
#[tokio::test]
async fn a_node_that_hangs_from_nothing_is_reported() {
    let s = temp_store("p2hang").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    assert!(s.check_invariants().await.unwrap().is_empty());
    s.insert_node("contexts", json!({"_key": "ctx2", "title": "Ctx2"}))
        .await
        .unwrap();
    s.insert_node("components", json!({"_key": "loose", "title": "Loose"}))
        .await
        .unwrap();
    let problems = s.check_invariants().await.unwrap();
    for id in ["contexts/ctx2", "components/loose"] {
        let id = s.db.qid(id).unwrap();
        assert!(
            problems
                .iter()
                .any(|p| p.contains(&id) && p.contains("hangs from nothing")),
            "{id} is not reported: {problems:?}"
        );
    }
    // placed, they are in the tree and nothing is reported
    s.insert_edge(
        "contains",
        &s.project_node().unwrap(),
        "contexts/ctx2",
        json!({}),
    )
    .await
    .unwrap();
    s.insert_edge(
        "contains",
        "containers/auth-service",
        "components/loose",
        json!({}),
    )
    .await
    .unwrap();
    assert_eq!(s.check_invariants().await.unwrap(), Vec::<String>::new());
    // a context that waits for a person's approval is not placed yet, by design
    s.create_planned_node(&json!({
        "level": "context", "name": "Waiting", "approval": "pending",
        "approval_rationale": "new area", "requested_by": "agents/planning",
    }))
    .await
    .unwrap();
    assert_eq!(s.check_invariants().await.unwrap(), Vec::<String>::new());
    s.drop_db().await.unwrap();
}
