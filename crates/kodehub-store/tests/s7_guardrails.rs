//! Build spec step S7, the store's side:
//!
//! - H-19, H-20 (and H-4): rolling back an agent's work walks downstream, flags dependants
//!   and queues retests while keeping them; `revert` puts them back too; the action is in
//!   the audit log.
//! - H-23: per-agent rate limit and write quota; an agent whose changes fail tests N times in
//!   a window is suspended and its recent changes are rolled back. No LLM.
//! - H-24, H-25: one decision-model interface; queue priority, lock recommendation,
//!   negotiation outcome and anomaly score all ask it (a stub backend sees each use).
//! - H-11 to H-13: a blocked agent sees the holder and opens a negotiation; five outcomes;
//!   after two rounds without agreement the higher-priority item goes first.
use std::sync::{Arc, Mutex};

use kodehub_core::decision::{Decision, DecisionModel, Question, NEGOTIATION_OUTCOMES};
use kodehub_core::model::ProposalState;
use kodehub_store::identity::Permission;
use kodehub_store::proposals::ProposeVersion;
use kodehub_store::queue::NewWorkItem;
use kodehub_store::rollback::Rollback;
use kodehub_store::seed::import_dir;
use kodehub_store::testutil::{seed_dir, temp_store};
use kodehub_store::{Principal, Store, StoreError};
use serde_json::{json, Value};

struct Hub {
    s: Store,
    p: String,
    owner: Principal,
}

async fn hub(prefix: &str) -> Hub {
    let s = temp_store(prefix).await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let p = s.project_id().unwrap();
    s.register_user("owner", "password123", "Owner")
        .await
        .unwrap();
    let (tok, _) = s.login("owner", "password123").await.unwrap();
    let owner = s.authenticate(&tok).await.unwrap();
    // these tests are about what happens after acceptance, not about review
    set(&s, &owner, &p, "blind_review", json!(false)).await;
    Hub { s, p, owner }
}

async fn set(s: &Store, owner: &Principal, p: &str, key: &str, v: Value) {
    s.set_setting(owner, &format!("project:{p}"), key, Some(v))
        .await
        .unwrap();
}

/// A remote agent and one CLI-wrapped session of it: `(agent id, agent, session id)`.
async fn agent(h: &Hub, name: &str) -> (String, Principal, String) {
    let a = h.s.create_agent_user(&h.owner, name, None).await.unwrap();
    let key = a["key"].as_str().unwrap().to_string();
    let (tok, _) =
        h.s.issue_token(&h.owner, &key, "t", None, Permission::Write, None)
            .await
            .unwrap();
    let who = h.s.authenticate(&tok).await.unwrap();
    let (_, session) =
        h.s.start_agent_session(
            &who,
            &h.p,
            &json!({"pid": 1, "host": "test", "command": "agent", "name": name}),
        )
        .await
        .unwrap();
    (
        who.id(),
        who,
        format!("agent_sessions/{}", session["_key"].as_str().unwrap()),
    )
}

async fn item(h: &Hub, target: &str, priority: i64) -> String {
    let w =
        h.s.enqueue(&NewWorkItem {
            project: h.p.clone(),
            agent_type: "coding".into(),
            kind: "implement".into(),
            target: Some(target.into()),
            priority,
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
    let v = s.version_in(&node, None).await.unwrap().unwrap();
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

async fn accept(s: &Store, wi: &str) {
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
    s.accept_proposal(wi, "test", false).await.unwrap();
}

/// One accepted change of `symbol`, handed in by `session` (or by the hub's own agents).
async fn change(h: &Hub, symbol: &str, marker: &str, session: Option<&str>) -> String {
    let wi = item(h, &format!("code/{symbol}"), 50).await;
    if let Some(s) = session {
        h.s.patch_work_item(&wi, json!({"submitted_by": s}))
            .await
            .unwrap();
    }
    building(&h.s, &wi).await;
    propose_body(&h.s, &wi, symbol, marker).await;
    accept(&h.s, &wi).await;
    wi
}

async fn version(h: &Hub, symbol: &str) -> String {
    let node = h.s.symbol_id(symbol).await.unwrap();
    h.s.version_in(&node, None).await.unwrap().unwrap()
}

async fn retests(h: &Hub) -> Vec<Value> {
    h.s.list_work_items(Some(&h.p), None, 500)
        .await
        .unwrap()
        .into_iter()
        .filter(|w| w["kind"] == "retest_after_rollback")
        .collect()
}

#[tokio::test]
async fn a_rollback_flags_and_retests_dependants_or_reverts_them() {
    let h = hub("s7roll").await;
    let s = &h.s;
    let (bad, _, bad_session) = agent(&h, "bad").await;
    let hp = s.symbol_id("hash_password").await.unwrap();
    let add = s.symbol_id("UserStore-add_user").await.unwrap();
    let (hp0, add0) = (
        version(&h, "hash_password").await,
        version(&h, "UserStore-add_user").await,
    );

    // the bad agent changes hash_password; someone else then changes a function that calls it
    let a = change(
        &h,
        "hash_password",
        "// by the bad agent",
        Some(&bad_session),
    )
    .await;
    let hp1 = version(&h, "hash_password").await;
    assert_ne!(hp1, hp0);
    let b = change(&h, "UserStore-add_user", "// on top of it", None).await;
    let add1 = version(&h, "UserStore-add_user").await;
    assert_ne!(add1, add0);
    assert_eq!(
        s.setting(&h.p, "rollback_mode").await.unwrap(),
        json!("flag"),
        "flag and retest is the default (H-20)"
    );

    // roll the agent back: its change goes, the dependent change stays, flagged and retested
    let r = s
        .rollback_work(&Rollback {
            project: h.p.clone(),
            agent: Some(bad.clone()),
            by: h.owner.id(),
            reason: "its hashes were wrong".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(r["rolled_back"], true, "{r}");
    assert_eq!(r["mode"], "flag");
    assert_eq!(r["work_items"], json!([a]));
    assert_eq!(r["reverted"], json!([{"node": hp, "from": hp1, "to": hp0}]));
    assert_eq!(
        version(&h, "hash_password").await,
        hp0,
        "back to what it was"
    );
    assert_eq!(
        version(&h, "UserStore-add_user").await,
        add1,
        "the dependent change is kept"
    );
    assert_eq!(r["also_reverted"], json!([]));
    // downstream: everything that may depend on hash_password is flagged (H-19)
    let flagged: Vec<&str> = r["flagged"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for dependant in [
        add.as_str(),
        &s.symbol_id("test_hashes_are_salted_argon2id")
            .await
            .unwrap(),
        &s.symbol_id("test_valid_login_succeeds").await.unwrap(),
    ] {
        assert!(
            flagged.contains(&dependant),
            "{dependant} is flagged: {flagged:?}"
        );
    }
    assert!(
        !flagged.contains(&s.symbol_id("py-login").await.unwrap().as_str()),
        "what does not depend on it is left alone"
    );
    // retests are queued, at high priority, for the components that hold what is affected
    let queued = retests(&h).await;
    assert_eq!(queued.len(), 2, "{queued:?}");
    assert_eq!(r["retests"].as_array().unwrap().len(), 2);
    for w in &queued {
        assert_eq!(w["agent_type"], "test_run");
        assert_eq!(w["state"], "queued");
        assert_eq!(w["priority"], kodehub_store::queue::PRIORITY_HIGH);
        assert!(w["target"].as_str().unwrap().starts_with("components/"));
        assert_eq!(w["task"]["rollback"], r["_key"]);
    }
    // versions are immutable: the rolled-back version still exists, only the tree moved
    assert!(s.get_node(&hp1).await.is_ok());
    assert!(s.check_invariants().await.unwrap().is_empty());
    // the work item says so, the record is kept, and the action is in the audit log (H-20)
    let wa = s.work_item(&a).await.unwrap();
    assert_eq!(wa["rolled_back"]["rollback"], r["_key"]);
    assert_eq!(wa["rolled_back"]["dependent"], false);
    assert!(s.work_item(&b).await.unwrap()["rolled_back"].is_null());
    let records = s.list_rollbacks(&h.p).await.unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["agent"], json!(bad));
    assert_eq!(records[0]["reason"], "its hashes were wrong");
    let audit =
        s.db.aql_raw(
            "FOR a IN audit_log FILTER a.action == 'rollback' RETURN a",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(audit.len(), 1, "{audit:?}");
    assert_eq!(audit[0]["detail"]["rollback"], r["_key"]);
    assert_eq!(audit[0]["detail"]["mode"], "flag");
    assert_eq!(audit[0]["project"], json!(h.p));

    // a second rollback of the same agent finds nothing left to do
    let again = s
        .rollback_work(&Rollback {
            project: h.p.clone(),
            agent: Some(bad.clone()),
            by: h.owner.id(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(again["rolled_back"], false);
    assert_eq!(s.list_rollbacks(&h.p).await.unwrap().len(), 1);

    // `revert` mode: dependent changes are put back as well
    set(s, &h.owner, &h.p, "rollback_mode", json!("revert")).await;
    assert!(s
        .set_setting(
            &h.owner,
            &format!("project:{}", h.p),
            "rollback_mode",
            Some(json!("burn"))
        )
        .await
        .is_err());
    let hp_before = version(&h, "hash_password").await;
    let add_before = version(&h, "UserStore-add_user").await;
    let a2 = change(&h, "hash_password", "// bad again", Some(&bad_session)).await;
    let b2 = change(&h, "UserStore-add_user", "// on top again", None).await;
    // and a change to the same node on top of the bad one
    let c2 = change(&h, "hash_password", "// someone else, on top", None).await;
    let r2 = s
        .rollback_work(&Rollback {
            project: h.p.clone(),
            agent: Some(bad.clone()),
            by: h.owner.id(),
            reason: "again".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(r2["mode"], "revert", "{r2}");
    assert_eq!(version(&h, "hash_password").await, hp_before);
    assert_eq!(
        version(&h, "UserStore-add_user").await,
        add_before,
        "the dependent change is reverted too"
    );
    let also: Vec<&str> = r2["also_reverted"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["node"].as_str())
        .collect();
    assert!(
        also.contains(&hp.as_str()) && also.contains(&add.as_str()),
        "{r2}"
    );
    assert_eq!(
        s.work_item(&a2).await.unwrap()["rolled_back"]["dependent"],
        false
    );
    for dep in [&b2, &c2] {
        assert_eq!(
            s.work_item(dep).await.unwrap()["rolled_back"]["dependent"],
            true
        );
    }
    assert!(s.check_invariants().await.unwrap().is_empty());
    // the mode can be chosen for one rollback, and a rollback needs a subject
    assert!(matches!(
        s.rollback_work(&Rollback {
            project: h.p.clone(),
            by: h.owner.id(),
            ..Default::default()
        })
        .await,
        Err(StoreError::Invalid(_))
    ));
    assert!(
        s.rollback_work(&Rollback {
            project: h.p.clone(),
            work_items: vec![a.clone()],
            by: h.owner.id(),
            ..Default::default()
        })
        .await
        .is_err(),
        "work that is already rolled back cannot be rolled back again"
    );
    s.drop_db().await.unwrap();
}

#[tokio::test]
async fn quota_rate_limit_and_the_circuit_breaker() {
    let h = hub("s7guard").await;
    let s = &h.s;
    let (bad, _, bad_session) = agent(&h, "flaky").await;
    let (good, _, _) = agent(&h, "steady").await;

    // rate limit: calls per minute, per agent
    set(s, &h.owner, &h.p, "agent_rate_limit", json!(5)).await;
    for _ in 0..5 {
        assert_eq!(s.guard_call(Some(&h.p), &good, false).await.unwrap(), None);
    }
    let r = s
        .guard_call(Some(&h.p), &good, false)
        .await
        .unwrap()
        .expect("the sixth call in a minute is refused");
    assert_eq!(r.kind, "rate_limited");
    assert!(r.message.contains("limit is 5"), "{}", r.message);
    assert!(r.retry_after >= 1 && r.retry_after <= 60);
    // another agent has its own count
    assert_eq!(s.guard_call(Some(&h.p), &bad, false).await.unwrap(), None);
    set(s, &h.owner, &h.p, "agent_rate_limit", json!(0)).await;
    assert_eq!(
        s.guard_call(Some(&h.p), &good, false).await.unwrap(),
        None,
        "0 turns the limit off"
    );

    // write quota: writes per hour, per agent; reads are not writes
    set(s, &h.owner, &h.p, "agent_write_quota", json!(3)).await;
    for _ in 0..3 {
        assert_eq!(s.guard_call(Some(&h.p), &good, true).await.unwrap(), None);
    }
    let r = s
        .guard_call(Some(&h.p), &good, true)
        .await
        .unwrap()
        .expect("the fourth write in an hour is refused");
    assert_eq!(r.kind, "quota_exceeded");
    assert!(r.message.contains("quota is 3"), "{}", r.message);
    assert_eq!(s.guard_call(Some(&h.p), &good, false).await.unwrap(), None);
    let usage = s.agent_usage(&good).await.unwrap();
    assert_eq!(usage["writes_last_hour"], 3, "{usage}");
    assert!(usage["suspension"].is_null());
    set(s, &h.owner, &h.p, "agent_write_quota", json!(0)).await;

    // circuit breaker: the agent has accepted work, then its changes fail tests twice
    set(s, &h.owner, &h.p, "circuit_breaker_failures", json!(2)).await;
    let hp0 = version(&h, "hash_password").await;
    let a = change(&h, "hash_password", "// flaky work", Some(&bad_session)).await;
    assert_ne!(version(&h, "hash_password").await, hp0);
    // its next change fails its tests: the hub's tester records the results on the proposal
    let w = item(&h, "code/verify_password", 50).await;
    s.patch_work_item(&w, json!({"submitted_by": bad_session}))
        .await
        .unwrap();
    building(s, &w).await;
    propose_body(s, &w, "verify_password", "// broken").await;
    let fail = json!([{"test": "test_hashes_are_salted_argon2id", "status": "fail"}]);
    s.patch_proposal(&w, json!({"test_results": fail}))
        .await
        .unwrap();
    assert!(
        s.agent_suspension(&bad).await.unwrap().is_none(),
        "one failure is under the limit"
    );
    assert_eq!(s.guard_call(Some(&h.p), &bad, true).await.unwrap(), None);
    // passing results do not count
    s.patch_proposal(
        &w,
        json!({"test_results": [{"test": "test_hashes_are_salted_argon2id", "status": "pass"}]}),
    )
    .await
    .unwrap();
    assert!(s.agent_suspension(&bad).await.unwrap().is_none());
    s.patch_proposal(&w, json!({"test_results": fail}))
        .await
        .unwrap();

    // the second failure inside the window opens the breaker: suspended, and rolled back
    let sus = s
        .agent_suspension(&bad)
        .await
        .unwrap()
        .expect("the agent is suspended");
    assert_eq!(sus["by"], "circuit-breaker");
    assert!(sus["reason"].as_str().unwrap().contains("2 times"), "{sus}");
    assert_eq!(
        version(&h, "hash_password").await,
        hp0,
        "its recent accepted change is rolled back"
    );
    let rb = s.list_rollbacks(&h.p).await.unwrap();
    assert_eq!(rb.len(), 1);
    assert_eq!(rb[0]["by"], "circuit-breaker");
    assert_eq!(rb[0]["mode"], "flag", "by criterion 6: flag and retest");
    assert_eq!(rb[0]["work_items"], json!([a]));
    assert!(!retests(&h).await.is_empty());
    // every write of the suspended agent is refused; it can still read
    let r = s
        .guard_call(Some(&h.p), &bad, true)
        .await
        .unwrap()
        .expect("a suspended agent does not write");
    assert_eq!(r.kind, "agent_suspended");
    assert_eq!(s.guard_call(Some(&h.p), &bad, false).await.unwrap(), None);
    assert_eq!(s.guard_call(Some(&h.p), &good, true).await.unwrap(), None);
    assert_eq!(s.list_suspensions(Some(&h.p)).await.unwrap().len(), 1);
    let audit = s
        .db
        .aql_raw(
            "FOR a IN audit_log FILTER a.action IN ['agent.suspended', 'rollback'] SORT a.action RETURN a.action",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(audit, vec![json!("agent.suspended"), json!("rollback")]);
    // more failures while suspended change nothing
    s.patch_proposal(&w, json!({"test_results": fail}))
        .await
        .unwrap();
    assert_eq!(s.list_rollbacks(&h.p).await.unwrap().len(), 1);

    // a person lifts the suspension; the count starts again
    assert!(s.lift_suspension(&bad, &h.owner).await.unwrap());
    assert!(s.agent_suspension(&bad).await.unwrap().is_none());
    assert_eq!(s.guard_call(Some(&h.p), &bad, true).await.unwrap(), None);
    s.patch_proposal(&w, json!({"test_results": fail}))
        .await
        .unwrap();
    assert!(s.agent_suspension(&bad).await.unwrap().is_none());

    // failures outside the window do not count: with the breaker off nothing happens
    set(s, &h.owner, &h.p, "circuit_breaker_failures", json!(0)).await;
    for _ in 0..4 {
        s.patch_proposal(&w, json!({"test_results": fail}))
            .await
            .unwrap();
    }
    assert!(s.agent_suspension(&bad).await.unwrap().is_none());
    s.drop_db().await.unwrap();
}

/// A backend that remembers what it was asked and answers as told.
#[derive(Debug, Default)]
struct Stub {
    seen: Mutex<Vec<Question>>,
    outcome: Mutex<String>,
}

impl DecisionModel for Stub {
    fn name(&self) -> &str {
        "stub"
    }
    fn decide(&self, q: &Question) -> Decision {
        self.seen.lock().unwrap().push(q.clone());
        match q {
            Question::QueuePriority { .. } => Decision::Score(0.9),
            Question::LockRecommendation { collection, .. } => {
                Decision::YesNo(collection == "tests")
            }
            Question::NegotiationOutcome { .. } => {
                Decision::Choice(self.outcome.lock().unwrap().clone())
            }
            Question::AnomalyScore { .. } => Decision::Score(1.0),
        }
    }
}

#[tokio::test]
async fn every_fast_decision_goes_through_the_one_decision_model() {
    let h = hub("s7decide").await;
    let s = &h.s;
    // the hub ships plain rules
    assert_eq!(s.decisions.backend(), "rules");
    let plain = item(&h, "code/hash_password", 40).await;
    assert_eq!(s.work_item(&plain).await.unwrap()["priority"], 40);

    let stub = Arc::new(Stub::default());
    *stub.outcome.lock().unwrap() = "independent_then_merge".into();
    s.decisions.set(stub.clone());
    assert_eq!(s.decisions.backend(), "stub");
    let uses = |name: &str| {
        stub.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|q| q.use_name() == name)
            .count()
    };

    // 1. queue priority
    let wi = item(&h, "code/hash_password", 10).await;
    assert_eq!(uses("queue_priority"), 1);
    assert_eq!(
        s.work_item(&wi).await.unwrap()["priority"],
        90,
        "the queue stores the model's score"
    );
    assert!(matches!(
        stub.seen.lock().unwrap()[0],
        Question::QueuePriority { requested: 10, .. }
    ));

    // 2. lock recommendation
    let nodes = vec![
        s.symbol_id("hash_password").await.unwrap(),
        s.symbol_id("test_hashes_are_salted_argon2id")
            .await
            .unwrap(),
    ];
    let rec = s.recommend_locks(&h.p, None, &nodes).await.unwrap();
    assert_eq!(uses("lock_recommendation"), 2);
    assert_eq!(
        rec,
        vec![nodes[1].clone()],
        "the model said yes to the test only"
    );

    // 3. negotiation outcome
    let (_, a, a_session) = agent(&h, "holder").await;
    let (_, b, b_session) = agent(&h, "asker").await;
    s.lock_nodes(&h.p, &a_session, &a, &[nodes[0].clone()], None, false)
        .await
        .unwrap();
    let n = s
        .open_lock_negotiation(&h.p, &b_session, &b, &nodes[0], None, None, "")
        .await
        .unwrap();
    assert_eq!(uses("negotiation_outcome"), 1);
    assert_eq!(n["recommended"], "independent_then_merge");

    // 4. anomaly score: the stub says 1, so one failure opens the breaker
    let (bad, _, _) = agent(&h, "odd").await;
    let out = s
        .record_agent_failure(&h.p, &bad, None, "a test failed")
        .await
        .unwrap();
    assert_eq!(uses("anomaly_score"), 1);
    assert_eq!(out["suspended"], true, "{out}");
    assert!(s.agent_suspension(&bad).await.unwrap().is_some());

    // the hub counts every use, and names its backend
    let status = s.decisions.status();
    assert_eq!(status["backend"], "stub");
    for u in [
        "queue_priority",
        "lock_recommendation",
        "negotiation_outcome",
        "anomaly_score",
    ] {
        assert!(status["asked"][u].as_u64().unwrap() >= 1, "{status}");
    }

    // decisions are bounded: an answer that is not one of the options is not used
    *stub.outcome.lock().unwrap() = "toss_a_coin".into();
    s.negotiation_respond(
        &h.p,
        n["_key"].as_str().unwrap(),
        &a_session,
        Some("a_then_b"),
        false,
    )
    .await
    .unwrap();
    let n2 = s
        .negotiation_respond(
            &h.p,
            n["_key"].as_str().unwrap(),
            &b_session,
            Some("b_then_a"),
            false,
        )
        .await
        .unwrap();
    assert_eq!(n2["state"], "open", "{n2}");
    assert!(
        NEGOTIATION_OUTCOMES.contains(&n2["recommended"].as_str().unwrap()),
        "{n2}"
    );
    s.drop_db().await.unwrap();
}

/// A claimed work item of a session that holds a lock on `node`.
async fn claimed(
    h: &Hub,
    session: &str,
    who: &Principal,
    node: Option<&str>,
    priority: i64,
) -> String {
    let wi = item(h, "code/hash_password", priority).await;
    h.s.claim_for_session(&h.p, session, Some(&wi), None)
        .await
        .unwrap()
        .expect("claimed");
    if let Some(n) = node {
        h.s.lock_nodes(&h.p, session, who, &[n.to_string()], Some(&wi), false)
            .await
            .unwrap();
    }
    wi
}

async fn release_all(h: &Hub) {
    h.s.db
        .aql_raw("FOR l IN locks REMOVE l IN locks", json!({}))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_blocked_agent_negotiates_and_after_two_rounds_priority_decides() {
    let h = hub("s7nego").await;
    let s = &h.s;
    set(s, &h.owner, &h.p, "agent_caps", json!({"coding": 50})).await;
    let (a_id, a, sa) = agent(&h, "alpha").await;
    let (_, b, sb) = agent(&h, "beta").await;
    let node = s.symbol_id("hash_password").await.unwrap();
    assert_eq!(
        s.setting(&h.p, "negotiation_rounds").await.unwrap(),
        json!(2)
    );

    // the five outcomes, each chosen by agreement
    for outcome in NEGOTIATION_OUTCOMES {
        let wa = claimed(&h, &sa, &a, Some(&node), 50).await;
        let wb = claimed(&h, &sb, &b, None, 50).await;
        // H-11: B is refused the lock and the refusal says who holds it
        let err = s
            .lock_nodes(&h.p, &sb, &b, std::slice::from_ref(&node), Some(&wb), false)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("alpha") && msg.contains("negotiation"),
            "{msg}"
        );
        // the hub does not recommend locking what another agent holds (H-25, plain rules)
        assert_eq!(
            s.recommend_locks(&h.p, Some(&sb), std::slice::from_ref(&node))
                .await
                .unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            s.recommend_locks(&h.p, Some(&sa), std::slice::from_ref(&node))
                .await
                .unwrap(),
            vec![node.clone()]
        );
        // ...so it opens a negotiation record about the node
        let n = s
            .open_lock_negotiation(
                &h.p,
                &sb,
                &b,
                &node,
                Some(&wb),
                None,
                "what are you changing?",
            )
            .await
            .unwrap();
        let key = n["_key"].as_str().unwrap().to_string();
        assert_eq!(n["kind"], "negotiation");
        assert_eq!(n["state"], "open");
        assert_eq!(n["node"], json!(node));
        assert_eq!(n["parties"]["a"]["session"], json!(sa));
        assert_eq!(n["parties"]["a"]["agent"], json!(a_id));
        assert_eq!(n["parties"]["a"]["work_item"], json!(wa));
        assert_eq!(n["parties"]["b"]["session"], json!(sb));
        assert_eq!(n["parties"]["b"]["work_item"], json!(wb));
        assert_eq!(n["max_rounds"], 2);
        let offered: Vec<&str> = n["outcomes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|o| o["outcome"].as_str())
            .collect();
        assert_eq!(
            offered,
            NEGOTIATION_OUTCOMES.to_vec(),
            "five outcomes (H-12)"
        );
        assert!(NEGOTIATION_OUTCOMES.contains(&n["recommended"].as_str().unwrap()));
        assert!(
            n["messages"].as_array().is_some_and(|m| !m.is_empty()),
            "{n}"
        );
        // opening it again gives the same record
        let same = s
            .open_lock_negotiation(&h.p, &sb, &b, &node, Some(&wb), None, "")
            .await
            .unwrap();
        assert_eq!(same["_key"], n["_key"]);
        // an outcome that is not one of the five is refused, and so is a stranger
        assert!(s
            .negotiation_respond(&h.p, &key, &sa, Some("coin_toss"), false)
            .await
            .is_err());
        assert!(s
            .negotiation_respond(&h.p, &key, "agent_sessions/nobody", Some(outcome), false)
            .await
            .is_err());

        // both sides name the same outcome: agreed, and it takes effect
        let half = s
            .negotiation_respond(&h.p, &key, &sb, Some(outcome), false)
            .await
            .unwrap();
        assert_eq!(half["state"], "open");
        let done = s
            .negotiation_respond(&h.p, &key, &sa, Some(outcome), false)
            .await
            .unwrap();
        assert_eq!(done["state"], "agreed", "{outcome}: {done}");
        assert_eq!(done["outcome"], json!(outcome));
        assert_eq!(done["decided_by"], "agreement");
        let (ia, ib) = (
            s.work_item(&wa).await.unwrap(),
            s.work_item(&wb).await.unwrap(),
        );
        let holder = |locks: &[Value]| locks.iter().find(|l| l["node"] == json!(node)).cloned();
        let lock = holder(&s.list_locks(&h.p).await.unwrap()).expect("the node is still locked");
        match *outcome {
            "a_then_b" => {
                assert_eq!(lock["holder"], json!(sa));
                assert_eq!(ib["state"], "queued", "B waits in the queue");
                assert!(ib["depends_on"].as_array().unwrap().contains(&json!(wa)));
                assert_eq!(ia["state"], "claimed");
            }
            "b_then_a" => {
                assert_eq!(lock["holder"], json!(sb), "the lock is handed over");
                assert_eq!(lock["work_item"], json!(wb));
                assert_eq!(ia["state"], "queued");
                assert!(ia["depends_on"].as_array().unwrap().contains(&json!(wb)));
                assert_eq!(ib["state"], "claimed");
            }
            "a_absorbs_b" => {
                assert_eq!(lock["holder"], json!(sa));
                assert_eq!(ib["state"], "absorbed");
                assert_eq!(ib["absorbed_into"], json!(wa));
                assert!(ia["combined_with"].as_array().unwrap().contains(&json!(wb)));
            }
            "b_absorbs_a" => {
                assert_eq!(lock["holder"], json!(sb));
                assert_eq!(ia["state"], "absorbed");
                assert_eq!(ia["absorbed_into"], json!(wb));
                assert!(ib["combined_with"].as_array().unwrap().contains(&json!(wa)));
            }
            "independent_then_merge" => {
                assert_eq!(lock["holder"], json!(sa));
                assert_eq!(
                    lock["shared_with"],
                    json!([sb]),
                    "B may work under A's lock"
                );
                // B can now lock the node too, and a merge item waits for both
                let under = s
                    .lock_nodes(&h.p, &sb, &b, std::slice::from_ref(&node), Some(&wb), false)
                    .await
                    .unwrap();
                assert_eq!(under[0]["holder"], json!(sa), "the holder's lock stays");
                let merge = s
                    .work_item(done["effects"]["merge_item"].as_str().unwrap())
                    .await
                    .unwrap();
                assert_eq!(merge["kind"], "merge_after_negotiation");
                assert_eq!(merge["depends_on"], json!([wa, wb]));
                assert_eq!(merge["state"], "queued");
            }
            _ => unreachable!(),
        }
        // answering a settled negotiation changes nothing
        let after = s
            .negotiation_respond(&h.p, &key, &sb, Some("a_then_b"), false)
            .await
            .unwrap();
        assert_eq!(after["outcome"], json!(outcome));
        release_all(&h).await;
        for w in [&wa, &wb] {
            let _ = s.cancel_work_item(w, "test").await;
        }
    }

    // H-13: two rounds without agreement, then the higher priority goes first
    let wa = claimed(&h, &sa, &a, Some(&node), 30).await;
    let wb = claimed(&h, &sb, &b, None, 80).await;
    let n = s
        .open_lock_negotiation(&h.p, &sb, &b, &node, Some(&wb), Some("b_absorbs_a"), "")
        .await
        .unwrap();
    let key = n["_key"].as_str().unwrap().to_string();
    assert_eq!(n["wanted"]["b"], "b_absorbs_a");
    // round one: no agreement; the hub recommends again
    let r1 = s
        .negotiation_respond(&h.p, &key, &sa, Some("a_absorbs_b"), false)
        .await
        .unwrap();
    assert_eq!(r1["state"], "open", "{r1}");
    assert_eq!(r1["rounds"], 1);
    // round two: still none
    s.negotiation_respond(&h.p, &key, &sa, Some("a_then_b"), false)
        .await
        .unwrap();
    let r2 = s
        .negotiation_respond(&h.p, &key, &sb, Some("b_then_a"), false)
        .await
        .unwrap();
    assert_eq!(r2["state"], "decided", "{r2}");
    assert_eq!(r2["decided_by"], "default");
    assert_eq!(r2["rounds"], 2);
    assert_eq!(
        r2["outcome"], "b_then_a",
        "B's work item has the higher priority, so it goes first"
    );
    let lock = s
        .list_locks(&h.p)
        .await
        .unwrap()
        .into_iter()
        .find(|l| l["node"] == json!(node))
        .unwrap();
    assert_eq!(lock["holder"], json!(sb));
    let ia = s.work_item(&wa).await.unwrap();
    assert_eq!(ia["state"], "queued");
    assert_eq!(
        ia["depends_on"],
        json!([wb]),
        "A changes on top of B's finished work"
    );
    // nothing asked an agent or a model: no architect item exists
    assert!(s
        .list_work_items(Some(&h.p), None, 500)
        .await
        .unwrap()
        .iter()
        .all(|w| w["agent_type"] != "architect"));
    // accepting the hub's recommendation is the short way to agree
    release_all(&h).await;
    let wa = claimed(&h, &sa, &a, Some(&node), 50).await;
    let wb = claimed(&h, &sb, &b, None, 50).await;
    let n = s
        .open_lock_negotiation(&h.p, &sb, &b, &node, Some(&wb), None, "")
        .await
        .unwrap();
    let key = n["_key"].as_str().unwrap().to_string();
    s.negotiation_respond(&h.p, &key, &sa, None, true)
        .await
        .unwrap();
    let done = s
        .negotiation_respond(&h.p, &key, &sb, None, true)
        .await
        .unwrap();
    assert_eq!(done["state"], "agreed");
    assert_eq!(done["outcome"], n["recommended"]);
    let _ = wa;
    // nobody to negotiate with: the node is free
    release_all(&h).await;
    assert!(s
        .open_lock_negotiation(&h.p, &sb, &b, &node, None, None, "")
        .await
        .is_err());
    s.drop_db().await.unwrap();
}

/// B5.7 for locks: a lock is attached to the identity node, so it is still there, on the same
/// node, after the node gets a new version. A version node cannot be locked at all.
#[tokio::test]
async fn a_lock_stays_on_the_identity_node_across_new_versions() {
    let h = hub("s7lockver").await;
    let s = &h.s;
    let (_, a, sa) = agent(&h, "alpha").await;
    let (_, b, sb) = agent(&h, "beta").await;
    let node = s.symbol_id("hash_password").await.unwrap();
    let v1 = version(&h, "hash_password").await;
    assert!(v1.starts_with("code_versions/"), "{v1}");

    // a version node is not lockable: locks are on identity nodes only
    let err = s
        .lock_nodes(&h.p, &sa, &a, std::slice::from_ref(&v1), None, false)
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err}");
    assert!(s.list_locks(&h.p).await.unwrap().is_empty());

    // alpha locks the node, then its own accepted change gives the node a new version
    let held = claimed(&h, &sa, &a, Some(&node), 50).await;
    let before = s.list_locks(&h.p).await.unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(before[0]["node"], json!(node));
    change(&h, "hash_password", "// second version", Some(&sa)).await;
    let v2 = version(&h, "hash_password").await;
    assert_ne!(v1, v2, "the node has a new version");

    let after = s.list_locks(&h.p).await.unwrap();
    assert_eq!(after.len(), 1, "the lock survived the new version");
    assert_eq!(after[0]["node"], json!(node), "…on the identity node");
    assert_eq!(after[0]["holder"], json!(sa));
    assert_eq!(after[0]["work_item"], json!(held));
    assert_eq!(after[0]["locked_at"], before[0]["locked_at"]);
    // nothing about the lock names a version
    assert!(
        !after[0].to_string().contains("code_versions/"),
        "{}",
        after[0]
    );
    // and it still holds: beta is refused the node whose version changed under the lock
    let err = s
        .lock_nodes(&h.p, &sb, &b, std::slice::from_ref(&node), None, false)
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err}");
    // a third version, and the lock is still the same one
    change(&h, "hash_password", "// third version", Some(&sa)).await;
    assert_ne!(version(&h, "hash_password").await, v2);
    let last = s.list_locks(&h.p).await.unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0]["node"], json!(node));
    s.drop_db().await.unwrap();
}

/// F-2 / H-8: a lock a CLI-wrapped agent holds binds the hub's own agents and people as well.
/// Their proposals go through the same store call, and it refuses a node another holder has
/// locked (or whose component or container another holder has locked).
#[tokio::test]
async fn a_lock_binds_the_hubs_own_agents_and_people() {
    let h = hub("s7lockall").await;
    let s = &h.s;
    let (_, a, sa) = agent(&h, "alpha").await;
    let node = s.symbol_id("hash_password").await.unwrap();
    claimed(&h, &sa, &a, Some(&node), 50).await;

    // a work item the hub's own coding agent (or a person through MCP) is working on
    let other = item(&h, "code/hash_password", 50).await;
    // the hub's dispatcher leaves it in the queue while the node is locked by someone else
    let coding = ["coding".to_string()];
    assert!(
        s.claim_next("agents-hub", &coding, 60)
            .await
            .unwrap()
            .is_none(),
        "the hub's own agents do not start on a locked node"
    );
    building(s, &other).await;
    let v = s
        .get_node(&version(&h, "hash_password").await)
        .await
        .unwrap();
    let pv = |by: &str| ProposeVersion {
        symbol: Some("hash_password".into()),
        signature: v["signature"].as_str().unwrap().into(),
        body: format!("// not mine\n{}", v["body"].as_str().unwrap()),
        by: Some(by.into()),
        ..Default::default()
    };
    for by in ["agents/coding", "users/alice"] {
        let err = s.propose_version(&other, &pv(by)).await.unwrap_err();
        assert!(matches!(err, StoreError::Conflict(_)), "{by}: {err}");
        let msg = err.to_string();
        assert!(msg.contains("is locked") && msg.contains("alpha"), "{msg}");
    }
    assert!(
        s.get_proposal(&other).await.unwrap()["proposals"]
            .as_object()
            .is_none_or(|p| p.is_empty()),
        "nothing was proposed"
    );

    // a lock on the component above binds its code too
    release_all(&h).await;
    let tree = s.tree(None).await.unwrap();
    let component = tree
        .ancestors(&node)
        .into_iter()
        .find(|n| n.starts_with("components/"))
        .unwrap();
    s.lock_nodes(&h.p, &sa, &a, &[component], None, false)
        .await
        .unwrap();
    let err = s
        .propose_version(&other, &pv("agents/coding"))
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err}");

    // the holder's own work is not refused, and once the lock is gone neither is anyone's
    change(&h, "hash_password", "// the holder's change", Some(&sa)).await;
    release_all(&h).await;
    let v = s
        .get_node(&version(&h, "hash_password").await)
        .await
        .unwrap();
    s.propose_version(
        &other,
        &ProposeVersion {
            symbol: Some("hash_password".into()),
            signature: v["signature"].as_str().unwrap().into(),
            body: format!("// free again\n{}", v["body"].as_str().unwrap()),
            by: Some("agents/coding".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    // …and the dispatcher takes the item
    let w = s.claim_next("agents-hub", &coding, 60).await.unwrap();
    assert_eq!(w.unwrap()["_key"], json!(other));
    s.drop_db().await.unwrap();
}
