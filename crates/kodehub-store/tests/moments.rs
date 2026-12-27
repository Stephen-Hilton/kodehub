//! The timeline (D-186): the project at any point in time, and putting back what it held.
use kodehub_store::seed::import_dir;
use kodehub_store::testutil::{seed_dir, temp_store};
use kodehub_store::tree::TreeChanges;
use kodehub_store::{version_content_from_doc, Store};
use serde_json::{json, Value};

const BY: &str = "users/test";

/// A time after everything so far and before everything next.
async fn tick() -> String {
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let t = kodehub_core::model::now_iso();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    t
}

async fn edit(s: &Store, node: &str, f: impl Fn(&str) -> String) -> String {
    let v = s
        .tree(None)
        .await
        .unwrap()
        .version(node)
        .unwrap()
        .to_string();
    let mut c = version_content_from_doc(&s.get_node(&v).await.unwrap()).unwrap();
    c.body = f(&c.body);
    let (vid, _) = s.put_leaf_version(node, &c, BY, None, None).await.unwrap();
    let mut ch = TreeChanges::default();
    ch.leaves.insert(node.to_string(), Some(vid.clone()));
    s.apply_tree_changes(None, &ch, BY, None).await.unwrap();
    vid
}

async fn calls(s: &Store, node: &str) -> Vec<Value> {
    s.aql(
        "FOR e IN @@calls FILTER e._from == @n SORT e._to RETURN e._to",
        json!({"n": node}),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn any_point_in_time_and_back_with_one_release() {
    let s = temp_store("moments").await.unwrap();
    let before_all = "2020-01-01T00:00:00Z";
    import_dir(&s, &seed_dir()).await.unwrap();
    assert_eq!(
        s.list_releases().await.unwrap().len(),
        1,
        "one open release"
    );
    let seeded = s.tree(None).await.unwrap();
    let t0 = tick().await;

    // nothing before the project; the seed at t0, node for node, version for version
    assert!(s
        .tree_at(before_all)
        .await
        .unwrap()
        .tree
        .version_of
        .is_empty());
    let p = s.tree_at(&t0).await.unwrap();
    assert_eq!(p.tree.version_of, seeded.version_of);
    assert_eq!(p.tree.parent, seeded.parent);

    // code: edit, then look back, then put the old version back
    let vc = s.symbol_id("verify_credentials").await.unwrap();
    let v1 = seeded.version(&vc).unwrap().to_string();
    let had = calls(&s, &vc).await;
    let v2 = edit(&s, &vc, |b| format!("// tweak\n{b}")).await;
    let t1 = tick().await;
    assert_eq!(
        s.tree_at(&t0).await.unwrap().tree.version(&vc),
        Some(v1.as_str())
    );
    assert_eq!(
        s.tree_at(&t1).await.unwrap().tree.version(&vc),
        Some(v2.as_str())
    );
    let r = s.restore_at(&vc, &t0, None, BY).await.unwrap();
    assert_eq!(r["restored"], 1);
    assert_eq!(
        r["retests"].as_array().unwrap().len(),
        1,
        "changed code is retested"
    );
    assert_eq!(s.tree(None).await.unwrap().version(&vc), Some(v1.as_str()));
    assert_eq!(calls(&s, &vc).await, had);
    // forward again: history was not rewritten
    assert_eq!(
        s.tree_at(&t1).await.unwrap().tree.version(&vc),
        Some(v2.as_str())
    );
    s.restore_at(&vc, &t1, None, BY).await.unwrap();
    assert_eq!(s.tree(None).await.unwrap().version(&vc), Some(v2.as_str()));
    assert_eq!(calls(&s, &vc).await, had);

    // code expired in the only release comes back
    let t2 = tick().await;
    s.expire_node(&vc, None, BY).await.unwrap();
    assert!(s.tree(None).await.unwrap().version(&vc).is_none());
    s.restore_at(&vc, &t2, None, BY).await.unwrap();
    assert_eq!(s.tree(None).await.unwrap().version(&vc), Some(v2.as_str()));
    assert!(s.get_node(&vc).await.unwrap()["expired_at"].is_null());

    // a component with everything in it, the same way
    let comp = s.db.qid("components/credential-verification").unwrap();
    let whole = s.tree(None).await.unwrap();
    let t3 = tick().await;
    s.expire_node(&comp, None, BY).await.unwrap();
    let gone = s.tree(None).await.unwrap();
    assert!(gone.version_of.len() < whole.version_of.len());
    let t4 = tick().await;
    s.restore_at(&comp, &t3, None, BY).await.unwrap();
    let back = s.tree(None).await.unwrap();
    assert_eq!(back.version_of, whole.version_of);
    assert_eq!(back.parent, whole.parent);
    assert!(s.tree_at(&t4).await.unwrap().tree.version(&comp).is_none());
    // restoring what is already so changes nothing
    let rev = back.rev;
    assert_eq!(
        s.restore_at(&comp, &t3, None, BY).await.unwrap()["restored"],
        0
    );
    assert_eq!(s.tree(None).await.unwrap().rev, rev);
    // it was not there at t4
    assert!(s.restore_at(&comp, &t4, None, BY).await.is_err());

    // moved, then put back in its old box
    let other = s.db.qid("components/password-hashing").unwrap();
    let t5 = tick().await;
    s.move_node(&vc, Some(&other), BY).await.unwrap();
    assert_eq!(s.tree(None).await.unwrap().parent[&vc], other);
    s.restore_at(&vc, &t5, None, BY).await.unwrap();
    assert_eq!(s.tree(None).await.unwrap().parent[&vc], comp);

    // every change is on the timeline, in words
    let notes: Vec<String> = s
        .list_moments()
        .await
        .unwrap()
        .iter()
        .filter_map(|m| m["note"].as_str().map(str::to_string))
        .collect();
    for want in [
        "Changed verify_credentials",
        "Expired verify_credentials",
        "Restored verify_credentials",
        "Moved verify_credentials",
    ] {
        assert!(notes.iter().any(|n| n == want), "{want} in {notes:?}");
    }
    assert!(s.check_invariants().await.unwrap().is_empty());
    s.drop_db().await.unwrap();
}

#[tokio::test]
async fn design_nodes_expire_and_come_back_with_what_is_in_them() {
    let s = temp_store("momplan").await.unwrap();
    s.current_release().await.unwrap();
    // drawn by a person (in the release at once), and waiting for approval (in no release yet)
    for (name, approval) in [("Billing", Value::Null), ("Shipping", json!("pending"))] {
        let plan = |level: &str, name: &str, parent: Value| {
            json!({"level": level, "name": name, "parent": parent, "planned_by": BY,
                   "approval": approval})
        };
        let ctx = s
            .create_planned_node(&plan("context", name, Value::Null))
            .await
            .unwrap();
        let con = s
            .create_planned_node(&plan("container", &format!("{name} api"), json!(ctx)))
            .await
            .unwrap();
        let t0 = tick().await;
        s.expire_node(&ctx, None, BY).await.unwrap();
        let t1 = tick().await;
        let there = |at: String| {
            let (s, ctx, con) = (&s, &ctx, &con);
            async move {
                let p = s.tree_at(&at).await.unwrap();
                let planned = s.planned_at(&p).await.unwrap();
                [ctx, con].map(|n| p.tree.version(n).is_some() || planned.contains(n))
            }
        };
        assert_eq!(there(t0.clone()).await, [true, true], "{name} before");
        assert_eq!(there(t1).await, [false, false], "{name} after");
        s.restore_at(&ctx, &t0, None, BY).await.unwrap();
        assert_eq!(there(tick().await).await, [true, true], "{name} restored");
        for n in [&ctx, &con] {
            let d = s.get_node(n).await.unwrap();
            assert!(
                d["expired_at"].is_null() && d["expired_with"].is_null(),
                "{d}"
            );
        }
    }
    s.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_project_from_before_the_timeline_gets_its_past_back() {
    let s = temp_store("mompast").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    // changes further apart than one change's own writes
    tokio::time::sleep(std::time::Duration::from_millis(1700)).await;
    let t0 = kodehub_core::model::now_iso();
    let whole = s.tree(None).await.unwrap();
    let comp = s.db.qid("components/credential-verification").unwrap();
    s.expire_node(&comp, None, BY).await.unwrap();
    // as a hub of the version before left it
    s.aql("FOR m IN @@moments REMOVE m IN @@moments", json!({}))
        .await
        .unwrap();
    let p = s.tree_at(&t0).await.unwrap();
    assert_eq!(p.moment.unwrap()["approximate"], true);
    assert_eq!(p.tree.version_of, whole.version_of);
    s.restore_at(&comp, &t0, None, BY).await.unwrap();
    assert_eq!(s.tree(None).await.unwrap().version_of, whole.version_of);
    s.drop_db().await.unwrap();
}
