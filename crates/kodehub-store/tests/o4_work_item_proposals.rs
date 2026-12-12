//! Ontology step 4 (D-058): work items carry the proposal; acceptance moves the project
//! version's tree in one transaction.
use kodehub_core::model::{Kind, Language, ProposalState};
use kodehub_store::proposals::ProposeVersion;
use kodehub_store::queue::NewWorkItem;
use kodehub_store::seed::import_dir;
use kodehub_store::testutil::{seed_dir, temp_store};
use kodehub_store::{Store, StoreError};
use serde_json::json;

async fn work_item(s: &Store, target: &str) -> String {
    let p = s.project_id().unwrap();
    let w = s
        .enqueue(&NewWorkItem {
            project: p,
            agent_type: "coding".into(),
            kind: "implement".into(),
            target: Some(target.into()),
            ..Default::default()
        })
        .await
        .unwrap();
    w["_key"].as_str().unwrap().to_string()
}

/// Draft → planned → approved → building.
async fn building(s: &Store, wi: &str, reqs: &[String]) {
    s.open_proposal(wi, "change", "test", reqs, "test")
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

/// Record formal passes for every affected test at its overlay closure.
async fn pass_affected(s: &Store, wi: &str) {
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
}

async fn to_ready(s: &Store, wi: &str) {
    s.transition(wi, ProposalState::Reviewing, "orchestrator", "")
        .await
        .unwrap();
    s.transition(wi, ProposalState::Testing, "orchestrator", "")
        .await
        .unwrap();
    s.transition(wi, ProposalState::Ready, "orchestrator", "")
        .await
        .unwrap();
}

async fn propose_body(s: &Store, wi: &str, symbol: &str, prefix: &str, by: &str) {
    let node = s.symbol_id(symbol).await.unwrap();
    let v = s.version_in(&node, None).await.unwrap().unwrap();
    let doc = s.get_node(&v).await.unwrap();
    s.propose_version(
        wi,
        &ProposeVersion {
            symbol: Some(symbol.into()),
            signature: doc["signature"].as_str().unwrap().into(),
            body: format!("{prefix}\n{}", doc["body"].as_str().unwrap()),
            by: Some(by.into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn proposals_are_accepted_all_or_nothing_into_the_release() {
    let s = temp_store("o4prop").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let pv = s.current_release().await.unwrap();
    let vc = s.symbol_id("verify_credentials").await.unwrap();
    let before = s.tree(None).await.unwrap();

    // a work item names its open release (has_work_item)
    let a = work_item(&s, "code/verify_credentials").await;
    let w = s.work_item(&a).await.unwrap();
    assert_eq!(w["release"], json!(pv));
    let edge = s
        .aql(
            "FOR e IN @@has_work_item FILTER e._to == CONCAT('work_items/', @k) RETURN e._from",
            json!({"k": a}),
        )
        .await
        .unwrap();
    assert_eq!(edge, vec![json!(pv)]);

    // a proposal: the candidate version exists but no release sees it
    building(&s, &a, &[]).await;
    propose_body(&s, &a, "verify_credentials", "// A", "coder").await;
    assert_eq!(
        s.tree(None).await.unwrap().version(&vc),
        before.version(&vc)
    );
    let cand = s
        .aql(
            "FOR e IN @@has_version FILTER e._from == @n AND e.work_item == @w RETURN e.state",
            json!({"n": vc, "w": a}),
        )
        .await
        .unwrap();
    assert_eq!(cand, vec![json!("candidate")]);

    // gates: tests not run, no review → refused
    to_ready(&s, &a).await;
    let err = s.accept_proposal(&a, "test", false).await.unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err:?}");
    // a review by the author never counts
    pass_affected(&s, &a).await;
    s.submit_review(&a, &[], "self-review", "coder", "engine_reviewer")
        .await
        .unwrap();
    let (c, _, _) = s.accept_checks(&a).await.unwrap();
    assert!(c.tests_ok, "{c:?}");
    assert!(!c.review_ok && !c.review_attested);
    s.submit_review(&a, &[], "lgtm", "reviewer", "engine_reviewer")
        .await
        .unwrap();
    let (c, _, _) = s.accept_checks(&a).await.unwrap();
    assert!(c.ok(), "{c:?}");

    // a second work item on a disjoint component, built from the same base
    let b = work_item(&s, "code/hash_password").await;
    building(&s, &b, &[]).await;
    propose_body(&s, &b, "hash_password", "// B", "coder").await;

    // accept A: the tree moves; the candidate is accepted
    s.accept_proposal(&a, "test", false).await.unwrap();
    let after_a = s.tree(None).await.unwrap();
    assert_ne!(after_a.version(&vc), before.version(&vc));
    assert_eq!(
        s.get_proposal(&a).await.unwrap()["state"],
        json!("accepted")
    );
    let st = s
        .aql(
            "FOR e IN @@has_version FILTER e._from == @n AND e.work_item == @w RETURN e.state",
            json!({"n": vc, "w": a}),
        )
        .await
        .unwrap();
    assert_eq!(st, vec![json!("accepted")]);

    // accept B afterwards: built against the tree as it is now, so A's change survives
    to_ready(&s, &b).await;
    pass_affected(&s, &b).await;
    s.submit_review(&b, &[], "lgtm", "reviewer", "engine_reviewer")
        .await
        .unwrap();
    s.accept_proposal(&b, "test", false).await.unwrap();
    let after_b = s.tree(None).await.unwrap();
    let hp = s.symbol_id("hash_password").await.unwrap();
    assert_eq!(after_b.version(&vc), after_a.version(&vc), "no lost update");
    assert_ne!(after_b.version(&hp), after_a.version(&hp));
    assert!(s.check_invariants().await.unwrap().is_empty());

    // the orphan gate: new code no requirement reaches is refused (and nothing changes); a
    // context with no requirements holds a component for it
    s.insert_node("contexts", json!({"_key": "billing", "title": "Billing"}))
        .await
        .unwrap();
    s.insert_edge(
        "contains",
        &s.project_node().unwrap(),
        "contexts/billing",
        json!({}),
    )
    .await
    .unwrap();
    s.insert_node(
        "components",
        json!({"_key": "invoices", "title": "Invoices"}),
    )
    .await
    .unwrap();
    s.insert_edge(
        "contains",
        "contexts/billing",
        "components/invoices",
        json!({}),
    )
    .await
    .unwrap();
    let after_b = s.tree(None).await.unwrap();
    let c = work_item(&s, "components/invoices").await;
    building(&s, &c, &[]).await;
    s.propose_version(
        &c,
        &ProposeVersion {
            display_name: Some("lonely".into()),
            kind: Some(Kind::Function),
            language: Some(Language::Rust),
            signature: "() -> i32".into(),
            body: "42".into(),
            component: Some("invoices".into()),
            by: Some("coder".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let dry = s.accept_proposal(&c, "test", true).await.unwrap();
    assert_eq!(dry.orphans_ok, Some(false), "{dry:?}");
    assert!(dry.new_orphans.iter().any(|o| o.ends_with(".lonely")));
    let rev = s.tree(None).await.unwrap().rev;
    assert_eq!(rev, after_b.rev, "a dry run changes nothing");

    // with blind review off, an unreviewed proposal passes the review gate
    s.reject_proposal(&c, "test", "orphan").await.unwrap();
    let p = s.project_id().unwrap();
    s.register_user("owner", "password123", "Owner")
        .await
        .unwrap();
    let (tok, _) = s.login("owner", "password123").await.unwrap();
    let owner = s.authenticate(&tok).await.unwrap();
    s.set_setting(
        &owner,
        &format!("project:{p}"),
        "blind_review",
        Some(json!(false)),
    )
    .await
    .unwrap();
    let d = work_item(&s, "code/verify_password").await;
    building(&s, &d, &[]).await;
    propose_body(&s, &d, "verify_password", "// D", "coder").await;
    to_ready(&s, &d).await;
    pass_affected(&s, &d).await;
    let (c, _, _) = s.accept_checks(&d).await.unwrap();
    assert!(!c.review_required && c.review_ok, "{c:?}");
    s.accept_proposal(&d, "test", false).await.unwrap();
    s.drop_db().await.unwrap();
}

/// D-131 item 2: acceptance is one transaction, and ArangoDB refuses it with a write-write
/// conflict (error 1200) when another writer holds a document it writes. Here the other
/// writer is a transaction of the test's own that has written the work item and not yet
/// committed. While it stays open every attempt is refused, the error surfaces after the
/// last one and nothing of the acceptance is kept. Once the other writer is done the same
/// acceptance, made again from the start, goes through, exactly once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acceptance_that_meets_another_writer_is_made_again_and_lands_once() {
    use std::sync::atomic::Ordering;
    let s = temp_store("o4conflict").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let pv = s.current_release().await.unwrap();
    let vc = s.symbol_id("verify_credentials").await.unwrap();
    let before = s.tree(None).await.unwrap();
    let a = work_item(&s, "code/verify_credentials").await;
    building(&s, &a, &[]).await;
    propose_body(&s, &a, "verify_credentials", "// conflict", "coder").await;
    to_ready(&s, &a).await;
    pass_affected(&s, &a).await;
    s.submit_review(&a, &[], "lgtm", "reviewer", "engine_reviewer")
        .await
        .unwrap();
    assert!(s.accept_checks(&a).await.unwrap().0.ok());
    let accepted_versions = || async {
        s.aql(
            "FOR e IN @@has_version FILTER e._from == @n AND e.work_item == @w RETURN e.state",
            json!({"n": vc, "w": a}),
        )
        .await
        .unwrap()
    };
    let priority_before = s.work_item(&a).await.unwrap()["priority"].clone();
    assert_ne!(priority_before, 77);
    // another writer (the queue, giving the item a new priority): it has written the work
    // item and holds it until it commits
    let hold = || async {
        let trx = s.db.begin(&["work_items"], &[]).await.unwrap();
        s.db.patch("work_items", &a, &json!({"priority": 77}), Some(&trx))
            .await
            .unwrap();
        trx
    };

    // 1. the other writer never lets go: every attempt is refused, then the error surfaces
    let trx = hold().await;
    let err = s.accept_proposal(&a, "test", false).await.unwrap_err();
    assert!(
        kodehub_store::queue::is_conflict(&err),
        "a write-write conflict, after the last attempt: {err:?}"
    );
    assert_eq!(
        s.accept_conflicts.load(Ordering::Relaxed) as usize,
        kodehub_store::proposals::ACCEPT_ATTEMPTS - 1,
        "every attempt but the last was made again"
    );
    s.db.abort(&trx).await.unwrap();
    // all or nothing: the refused acceptance left nothing behind
    assert_eq!(s.get_proposal(&a).await.unwrap()["state"], "ready");
    assert_eq!(
        s.tree(None).await.unwrap().version(&vc),
        before.version(&vc)
    );
    assert_eq!(accepted_versions().await, vec![json!("candidate")]);
    assert_eq!(s.work_item(&a).await.unwrap()["priority"], priority_before);
    assert_eq!(s.verify_release(&pv).await.unwrap()["ok"], true);

    // 2. the other writer is at work when the acceptance starts and finishes while it is
    //    being made: no conflict surfaces
    let trx = hold().await;
    let at = s.accept_conflicts.load(Ordering::Relaxed);
    let accepting = {
        let (s, a) = (s.clone(), a.clone());
        tokio::spawn(async move { s.accept_proposal(&a, "test", false).await })
    };
    let started = std::time::Instant::now();
    while s.accept_conflicts.load(Ordering::Relaxed) == at {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "the acceptance never met the other writer"
        );
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    s.db.commit(&trx).await.unwrap();
    let checks = accepting.await.unwrap().expect("no conflict surfaces");
    assert!(checks.ok(), "{checks:?}");
    let met = s.accept_conflicts.load(Ordering::Relaxed) - at;
    assert!(
        (1..kodehub_store::proposals::ACCEPT_ATTEMPTS as u64).contains(&met),
        "made again {met} time(s)"
    );

    // accepted exactly once: one accepted version, one `accepted` entry in the history,
    // the other writer's change is still there, and a second acceptance is refused
    let p = s.get_proposal(&a).await.unwrap();
    assert_eq!(p["state"], "accepted", "{p}");
    assert_eq!(s.work_item(&a).await.unwrap()["priority"], 77);
    assert_eq!(
        p["history"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["state"] == "accepted")
            .count(),
        1,
        "{p}"
    );
    assert_eq!(accepted_versions().await, vec![json!("accepted")]);
    let after = s.tree(None).await.unwrap();
    assert_ne!(after.version(&vc), before.version(&vc));
    assert_eq!(after.rev, before.rev + 1, "the tree moved once");
    let err = s.accept_proposal(&a, "test", false).await.unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err:?}");
    assert_eq!(s.tree(None).await.unwrap().rev, after.rev);
    // and the release still verifies
    let v = s.verify_release(&pv).await.unwrap();
    assert_eq!(v["ok"], true, "{v}");
    s.drop_db().await.unwrap();
}
