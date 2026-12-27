//! Build spec Part B (releases and versions): the B5 acceptance checks at the store.
//!
//! Plan step S1 (docs/11-build-spec-audit-and-plan.md), criteria 1, 3 – 9 and 11. The label
//! ordering rules themselves (criterion 2) are unit tests in `kodehub_core::semver`; the API
//! side is `crates/kodehub-server/tests/b1_releases_api.rs`.
use std::collections::BTreeMap;

use kodehub_core::model::{DOCUMENT_COLLECTIONS, EDGE_COLLECTIONS};
use kodehub_store::migrate::OLD_RELEASES;
use kodehub_store::queue::NewWorkItem;
use kodehub_store::releases::{root_hash, NewRelease};
use kodehub_store::seed::import_dir;
use kodehub_store::testutil::{seed_dir, temp_store};
use kodehub_store::tree::TreeChanges;
use kodehub_store::{edge_key, version_content_from_doc, Arango, ArangoConfig, Store, StoreError};
use reqwest::Method;
use serde_json::{json, Value};

async fn count(s: &Store, coll: &str) -> usize {
    s.aql("RETURN COUNT(FOR x IN @@c RETURN 1)", json!({"@c": coll}))
        .await
        .unwrap()[0]
        .as_u64()
        .unwrap() as usize
}

/// How many documents every project collection holds.
async fn census(s: &Store) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for c in DOCUMENT_COLLECTIONS.iter().chain(EDGE_COLLECTIONS) {
        m.insert(c.to_string(), count(s, c).await);
    }
    m
}

/// A new version of a code node (body changed) and the tree change that puts it in a release.
async fn new_leaf_version(s: &Store, key: &str, release: Option<&str>, tag: &str) -> TreeChanges {
    let node = s.symbol_id(key).await.unwrap();
    let v = s
        .tree(release)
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
    ch
}

async fn edit(s: &Store, key: &str, release: Option<&str>, tag: &str) {
    let ch = new_leaf_version(s, key, release, tag).await;
    s.apply_tree_changes(release, &ch, "test", None)
        .await
        .unwrap();
}

async fn labels(s: &Store) -> Vec<String> {
    s.list_releases()
        .await
        .unwrap()
        .iter()
        .map(|r| r["label"].as_str().unwrap().to_string())
        .collect()
}

fn numbers(major: Option<u64>, minor: Option<u64>, patch: Option<u64>) -> NewRelease {
    NewRelease {
        major,
        minor,
        patch,
        ..Default::default()
    }
}

/// Criteria 2 and 3 (B4.6, B4.7, B5.2, B5.3, N-4, N-10): label fields, saved fill defaults,
/// semantic-versioning order, relabelling.
#[tokio::test]
async fn labels_are_filled_saved_ordered_and_computed() {
    let s = temp_store("b1label").await.unwrap();
    // a project's first release
    let r1 = s.current_release().await.unwrap();
    let d1 = s.get_node(&r1).await.unwrap();
    assert_eq!(
        (&d1["major"], &d1["minor"], &d1["patch"], &d1["label"]),
        (&json!(0), &json!(1), &json!(0), &json!("0.1.0"))
    );
    assert_eq!(d1["state"], "open");
    assert_eq!(d1["root_hash"].as_str().unwrap().len(), 64);
    // optional properties are not stored as nulls (N-3)
    for k in ["name", "prerelease", "build_metadata"] {
        assert!(d1.get(k).is_none(), "{k} is stored only when given: {d1}");
    }
    // the project reaches it by `has_release`, never `has_version`
    let project = s.project_node().unwrap();
    let out = s
        .aql(
            "RETURN {rel: (FOR e IN @@has_release FILTER e._from == @p RETURN e._to),
                     ver: COUNT(FOR e IN @@has_version FILTER e._from == @p RETURN 1)}",
            json!({"p": project}),
        )
        .await
        .unwrap();
    assert_eq!(out[0]["rel"], json!([r1]));
    assert_eq!(out[0]["ver"], 0);

    // no numbers given: the previous major and minor, patch plus one — saved
    let r2 = s.create_release(None, Some(&r1), "test").await.unwrap();
    assert_eq!(
        (&r2["major"], &r2["minor"], &r2["patch"], &r2["label"]),
        (&json!(0), &json!(1), &json!(1), &json!("0.1.1"))
    );
    let r2_id = r2["_id"].as_str().unwrap().to_string();
    let stored = s.get_node(&r2_id).await.unwrap();
    assert_eq!(stored["patch"], 1, "the default is saved on the document");
    // only the minor given: patch starts at 0; only the major: minor and patch start at 0
    let r3 = s
        .create_release_with(&numbers(None, Some(2), None), "test")
        .await
        .unwrap();
    assert_eq!(r3["label"], "0.2.0");
    let r4 = s
        .create_release_with(&numbers(Some(1), None, None), "test")
        .await
        .unwrap();
    assert_eq!(r4["label"], "1.0.0");
    // a pre-release, then the plain number; build metadata is part of the label only
    let pre = s
        .create_release_with(
            &NewRelease {
                prerelease: Some("beta.1".into()),
                ..numbers(Some(1), Some(0), Some(1))
            },
            "test",
        )
        .await
        .unwrap();
    assert_eq!(pre["label"], "1.0.1-beta.1");
    assert_eq!(pre["prerelease"], "beta.1");
    let plain = s
        .create_release_with(
            &NewRelease {
                build_metadata: Some("win".into()),
                name: Some("Winter".into()),
                ..numbers(Some(1), Some(0), Some(1))
            },
            "test",
        )
        .await
        .unwrap();
    assert_eq!(plain["label"], "1.0.1+win");
    assert_eq!(plain["name"], "Winter");
    // `1.0.1+linux` is the same release as `1.0.1+win` for ordering, so it is not a new one
    let err = s
        .create_release_with(
            &NewRelease {
                build_metadata: Some("linux".into()),
                ..numbers(Some(1), Some(0), Some(1))
            },
            "test",
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err:?}");
    let err = s
        .create_release_with(
            &NewRelease {
                prerelease: Some("not ok".into()),
                ..Default::default()
            },
            "test",
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err:?}");
    // numeric segments are numbers: 0.2.10 comes after 0.2.9
    for patch in [10, 9] {
        s.create_release_with(&numbers(Some(0), Some(2), Some(patch)), "test")
            .await
            .unwrap();
    }
    assert_eq!(
        labels(&s).await,
        vec![
            "1.0.1+win",
            "1.0.1-beta.1",
            "1.0.0",
            "0.2.10",
            "0.2.9",
            "0.2.0",
            "0.1.1",
            "0.1.0"
        ],
        "newest first by semantic-versioning order, not by creation or by text"
    );
    // a release is found by its label
    assert_eq!(
        s.resolve_release("0.2.10").await.unwrap(),
        s.list_releases().await.unwrap()[3]["_id"].as_str().unwrap()
    );
    assert_eq!(s.resolve_release("r1").await.unwrap(), r1);
    assert!(s.resolve_release("9.9.9").await.unwrap_err().is_not_found());

    // one stream (B3, D-142): opening the next release froze the one before it, so only the
    // last one made is open on the stream, and a frozen release keeps its label
    let states: Vec<(String, String)> = s
        .list_releases()
        .await
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["label"].as_str().unwrap().to_string(),
                r["state"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let open: Vec<&str> = states
        .iter()
        .filter(|(_, st)| st == "open")
        .map(|(l, _)| l.as_str())
        .collect();
    assert_eq!(open, ["0.2.9"], "{states:?}");
    let err = s
        .update_release(&r1, &json!({"patch": 5}), "test")
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Immutable(_)), "{err:?}");
    // an earlier release that is still open is a hotfix of a frozen one
    let early = s.create_hotfix(&r1, None, "test").await.unwrap()["_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(s.get_node(&early).await.unwrap()["label"], "0.1.2");

    // relabelling an earlier release: the label is recomputed, and the numbers saved on the
    // releases filled from it do not move
    let before: Vec<Value> = s.list_releases().await.unwrap();
    let relabelled = s
        .update_release(
            &early,
            &json!({"minor": 0, "patch": 5, "name": "First"}),
            "test",
        )
        .await
        .unwrap();
    assert_eq!(relabelled["label"], "0.0.5");
    assert_eq!(relabelled["name"], "First");
    for b in before.iter().filter(|b| b["_id"] != json!(early)) {
        let now = s.get_node(b["_id"].as_str().unwrap()).await.unwrap();
        for k in ["major", "minor", "patch", "label"] {
            assert_eq!(now[k], b[k], "{k} of {} is saved once", b["_id"]);
        }
    }
    assert_eq!(s.get_node(&r2_id).await.unwrap()["label"], "0.1.1");
    // clearing an optional property removes it
    let cleared = s
        .update_release(&early, &json!({"name": null}), "test")
        .await
        .unwrap();
    assert!(cleared.get("name").is_none());
    // computed and system properties cannot be written; a taken label is refused
    for bad in [
        json!({"label": "9.9.9"}),
        json!({"root_hash": "abc"}),
        json!({"state": "frozen"}),
        json!({"frozen_at": "2026-01-01"}),
        json!({"tree_rev": 7}),
        json!({"nonsense": 1}),
        json!({"patch": "five"}),
    ] {
        let err = s.update_release(&early, &bad, "test").await.unwrap_err();
        assert!(matches!(err, StoreError::Invalid(_)), "{bad}: {err:?}");
    }
    let err = s
        .update_release(&early, &json!({"minor": 1, "patch": 1}), "test")
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err:?}");
    assert_eq!(s.get_node(&early).await.unwrap()["label"], "0.0.5");
    // a frozen release refuses edits, its label included
    s.freeze_release(&early, "test", "milestone").await.unwrap();
    let err = s
        .update_release(&early, &json!({"patch": 6}), "test")
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Immutable(_)), "{err:?}");
    assert_eq!(s.get_node(&early).await.unwrap()["label"], "0.0.5");
    s.drop_db().await.unwrap();
}

/// Criterion 4 (B4.8, B5.4, H-29): the root hash.
#[tokio::test]
async fn the_root_hash_follows_the_tree_and_only_the_tree() {
    let s = temp_store("b1root").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let r1 = s.current_release().await.unwrap();
    let root = |d: Value| d["root_hash"].as_str().unwrap().to_string();
    let h1 = root(s.get_node(&r1).await.unwrap());
    assert_eq!(h1.len(), 64);
    assert_ne!(
        h1,
        root_hash(&[]),
        "a release with a tree is not the empty hash"
    );
    let v = s.verify_release(&r1).await.unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["computed"], json!(h1));
    assert_eq!(
        v["versions"],
        s.tree(Some(&r1)).await.unwrap().version_of.len()
    );

    // changing one code node changes the open release's root hash
    edit(&s, "verify_credentials", None, "one").await;
    let h1b = root(s.get_node(&r1).await.unwrap());
    assert_ne!(h1b, h1);
    assert_eq!(s.verify_release(&r1).await.unwrap()["ok"], true);
    // a relabel does not: the hash is its own field, not part of the label
    s.update_release(&r1, &json!({"patch": 3}), "test")
        .await
        .unwrap();
    assert_eq!(root(s.get_node(&r1).await.unwrap()), h1b);

    // freezing opens the next release with the same tree: equal root hashes
    s.freeze_release(&r1, "test", "milestone").await.unwrap();
    let r2 = s.current_release().await.unwrap();
    assert_ne!(r2, r1);
    assert_eq!(root(s.get_node(&r2).await.unwrap()), h1b);
    // changing one code node changes the next release's hash and no earlier one's
    edit(&s, "hash_password", Some(&r2), "two").await;
    let h2 = root(s.get_node(&r2).await.unwrap());
    assert_ne!(h2, h1b);
    assert_eq!(
        root(s.get_node(&r1).await.unwrap()),
        h1b,
        "the frozen release is untouched"
    );
    // undoing the change by content brings the same hash back: it depends on content only
    let hotfix = s.create_hotfix(&r1, None, "test").await.unwrap();
    assert_eq!(root(hotfix.clone()), h1b);
    assert_eq!(hotfix["based_on"], json!(r1));
    for r in [&r1, &r2, &hotfix["_id"].as_str().unwrap().to_string()] {
        let v = s.verify_release(r).await.unwrap();
        assert_eq!(v["ok"], true, "{v}");
        assert!(v["mismatches"].as_array().unwrap().is_empty());
    }
    // every release carries one
    for r in s.list_releases().await.unwrap() {
        assert_eq!(r["root_hash"].as_str().map(str::len), Some(64), "{r}");
    }

    // tampering with content behind the store's back is found by verify
    let node = s.symbol_id("hash_password").await.unwrap();
    let vid = s
        .tree(Some(&r2))
        .await
        .unwrap()
        .version(&node)
        .unwrap()
        .to_string();
    s.db.aql_raw(
        "UPDATE PARSE_IDENTIFIER(@v).key WITH {body: 'tampered()'} IN code_versions",
        json!({"v": vid}),
    )
    .await
    .unwrap();
    let v = s.verify_release(&r2).await.unwrap();
    assert_eq!(v["ok"], false, "{v}");
    assert!(v["mismatches"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["version"] == json!(vid) && m["field"] == "content_hash"));
    s.drop_db().await.unwrap();
}

/// Criterion 5 (B5.5, B2): reading release N costs the same with 1 and with 30 releases.
#[tokio::test]
async fn reading_a_release_costs_the_same_however_many_exist() {
    let s = temp_store("b1cost").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let r1 = s.current_release().await.unwrap();
    assert_eq!(count(&s, "releases").await, 1);
    let one = s.tree_read_cost(&r1).await.unwrap();
    let tree_one = s.load_tree(&r1, 0, None).await.unwrap();
    assert_eq!(one["documents"], tree_one.version_of.len());
    assert!(one["documents"].as_u64().unwrap() > 20, "{one}");
    assert!(
        one["scanned_index"].as_u64().is_some(),
        "statistics are reported: {one}"
    );

    // 29 more releases, each with its own change so the trees differ and versions pile up
    let mut prev = r1.clone();
    for i in 0..29 {
        let r = s.create_release(None, Some(&prev), "test").await.unwrap();
        prev = r["_id"].as_str().unwrap().to_string();
        edit(&s, "hash_password", Some(&prev), &format!("release {i}")).await;
    }
    assert_eq!(count(&s, "releases").await, 30);
    let thirty = s.tree_read_cost(&r1).await.unwrap();
    assert_eq!(thirty, one, "same documents, edges and index lookups");
    assert_eq!(thirty["scanned_full"], 0, "no collection scan");
    let tree_thirty = s.load_tree(&r1, 0, None).await.unwrap();
    assert_eq!(tree_thirty.version_of, tree_one.version_of);
    // … and the same holds for the newest release
    let last = s.tree_read_cost(&prev).await.unwrap();
    assert_eq!(last["documents"], one["documents"]);
    assert_eq!(last["scanned_index"], one["scanned_index"]);
    s.drop_db().await.unwrap();
}

/// Criterion 6 (B5.6, B4.11): what one code change writes, and the compare-and-set.
#[tokio::test]
async fn one_code_change_writes_one_version_per_level_and_nothing_else() {
    let s = temp_store("b1write").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let r1 = s.current_release().await.unwrap();
    let t1 = s.tree(None).await.unwrap();
    let vc = s.symbol_id("verify_credentials").await.unwrap();
    let chain = t1.ancestors(&vc);
    // code → component → container → context → project
    assert_eq!(chain.len(), 5, "{chain:?}");
    let (comp, cont, ctx) = (&chain[1], &chain[2], &chain[3]);
    let children: usize = [comp, cont, ctx]
        .iter()
        .map(|n| t1.child_nodes(n).len())
        .sum();

    // the new code version is written first (a candidate, in no tree yet)
    let ch = new_leaf_version(&s, "verify_credentials", None, "tweak").await;
    let before = census(&s).await;
    let root_before = s
        .aql(
            "FOR e IN @@contains FILTER e._from == @r RETURN e._to",
            json!({"r": r1}),
        )
        .await
        .unwrap();
    s.apply_tree_changes(None, &ch, "test", Some(t1.rev))
        .await
        .unwrap();
    let after = census(&s).await;
    let delta: BTreeMap<&str, i64> = after
        .iter()
        .map(|(k, v)| (k.as_str(), *v as i64 - before[k] as i64))
        .filter(|(_, d)| *d != 0)
        .collect();
    let expected: BTreeMap<&str, i64> = [
        ("component_versions", 1),
        ("container_versions", 1),
        ("context_versions", 1),
        // one `has_version` edge per new ancestor version
        ("has_version", 3),
        // each new ancestor version lists all of its children; the release's root edge moves
        // (one removed, one added)
        ("contains", children as i64),
        // and the moment the timeline finds this tree by (D-186)
        ("moments", 1),
    ]
    .into();
    assert_eq!(delta, expected, "nothing else is written");
    let t2 = s.tree(None).await.unwrap();
    assert_eq!(t2.rev, t1.rev + 1);
    let root_after = s
        .aql(
            "FOR e IN @@contains FILTER e._from == @r RETURN e._to",
            json!({"r": r1}),
        )
        .await
        .unwrap();
    assert_eq!(root_after.len(), root_before.len());
    assert_ne!(root_after, root_before, "the release's root edge moved");
    assert_eq!(root_after, vec![json!(t2.version(ctx).unwrap())]);
    for n in [&vc, comp, cont, ctx] {
        assert_ne!(t2.version(n), t1.version(n), "{n} has a new version");
    }
    let untouched = t1
        .version_of
        .iter()
        .filter(|(n, v)| t2.version(n) == Some(v.as_str()))
        .count();
    assert_eq!(untouched, t1.version_of.len() - 4);

    // a writer holding a stale revision is refused, and nothing of its change is kept
    let stale = new_leaf_version(&s, "hash_password", None, "stale").await;
    let before = census(&s).await;
    let err = s
        .apply_tree_changes(None, &stale, "test", Some(t1.rev))
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err:?}");
    assert_eq!(census(&s).await, before, "a refused change writes nothing");
    assert_eq!(s.tree(None).await.unwrap().rev, t2.rev);
    // … and goes through when retried on the current revision
    let t3 = s
        .apply_tree_changes(None, &stale, "test", Some(t2.rev))
        .await
        .unwrap();
    assert_eq!(t3.rev, t2.rev + 1);

    // two writers racing on the same revision: exactly one moves the root
    let a = new_leaf_version(&s, "verify_credentials", None, "racer a").await;
    let b = new_leaf_version(&s, "hash_password", None, "racer b").await;
    let (ra, rb) = tokio::join!(
        s.apply_tree_changes(None, &a, "a", Some(t3.rev)),
        s.apply_tree_changes(None, &b, "b", Some(t3.rev)),
    );
    assert_eq!(
        [ra.is_ok(), rb.is_ok()].iter().filter(|x| **x).count(),
        1,
        "{:?} / {:?}",
        ra.as_ref().err(),
        rb.as_ref().err()
    );
    let rev = s.get_node(&r1).await.unwrap()["tree_rev"].as_i64().unwrap();
    assert_eq!(rev, t3.rev + 1);
    let (loser, name) = if ra.is_ok() {
        (&b, "hash_password")
    } else {
        (&a, "verify_credentials")
    };
    let t5 = s
        .apply_tree_changes(None, loser, "retry", Some(rev))
        .await
        .unwrap();
    assert_eq!(t5.rev, rev + 1);
    let node = s.symbol_id(name).await.unwrap();
    assert_eq!(t5.version(&node), loser.leaves[&node].as_deref());
    assert!(s.check_invariants().await.unwrap().is_empty());
    assert_eq!(s.verify_release(&r1).await.unwrap()["ok"], true);
    s.drop_db().await.unwrap();
}

/// Criterion 7 (B5.7): requirements and intents attach to identity nodes and survive versions.
/// (Locks arrive with plan step S6 and get the same check there.)
#[tokio::test]
async fn requirements_and_intents_attach_to_identity_nodes_across_versions() {
    let s = temp_store("b1ident").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let vc = s.symbol_id("verify_credentials").await.unwrap();
    let wi = s
        .enqueue(&NewWorkItem {
            project: s.project_id().unwrap(),
            agent_type: "coding".into(),
            kind: "implement".into(),
            target: Some(vc.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    let wi_key = wi["_key"].as_str().unwrap().to_string();
    s.register_intent(
        &wi_key,
        std::slice::from_ref(&vc),
        "tighten the check",
        false,
    )
    .await
    .unwrap();
    let edges = |coll: &'static str| {
        let s = &s;
        async move {
            s.aql(
                "FOR e IN @@c SORT e._key RETURN {k: e._key, f: e._from, t: e._to}",
                json!({"@c": coll}),
            )
            .await
            .unwrap()
        }
    };
    let applies = edges("applies_to").await;
    let intends = edges("intends_changes").await;
    assert!(
        applies.iter().any(|e| e["t"] == json!(vc)),
        "a requirement applies to the code node"
    );
    assert_eq!(intends.len(), 1);
    assert_eq!(intends[0]["t"], json!(vc));
    let reqs_before = s.requirements_for(&vc).await.unwrap()["requirements"].clone();
    assert!(!reqs_before.as_array().unwrap().is_empty());

    // three new versions of the node
    let v0 = s.version_in(&vc, None).await.unwrap();
    let mut seen = vec![v0.clone()];
    for i in 0..3 {
        edit(&s, "verify_credentials", None, &format!("v{i}")).await;
        let v = s.version_in(&vc, None).await.unwrap();
        assert!(!seen.contains(&v), "a new version each time");
        seen.push(v);
    }
    assert_eq!(
        s.version_history("verify_credentials").await.unwrap().len(),
        4
    );

    assert_eq!(
        edges("applies_to").await,
        applies,
        "requirement links are untouched"
    );
    assert_eq!(
        edges("intends_changes").await,
        intends,
        "the intent is untouched"
    );
    assert_eq!(
        s.requirements_for(&vc).await.unwrap()["requirements"],
        reqs_before
    );
    // none of them points at a version node
    for coll in ["applies_to", "intends_changes", "verified_by"] {
        for e in edges(coll).await {
            for end in [e["f"].as_str().unwrap(), e["t"].as_str().unwrap()] {
                assert!(!end.contains("_versions/"), "{coll}: {end}");
            }
        }
    }
    s.drop_db().await.unwrap();
}

/// Record a formal pass for every test of a release (optionally on a platform).
async fn pass_all(s: &Store, release: &str, platform: Option<&str>) {
    let g = s.load_code_graph_at(Some(release)).await.unwrap();
    for sym in g.symbols.values() {
        if sym.kind != kodehub_core::model::Kind::Test {
            continue;
        }
        let mut doc = json!({"test": sym.id, "test_version": sym.version,
                             "closure_hash": g.closure_hash(&sym.id).unwrap(),
                             "status": "pass", "formal": true, "output": "ok"});
        if let Some(p) = platform {
            doc["platform"] = json!(p);
        }
        s.record_test_log(doc, None).await.unwrap();
    }
}

/// Criteria 8 and 9 (B4.9, B4.10, H-28, N-11, N-12): candidate, frozen, hotfix; build targets
/// inherited from the container; `platform` on builds; completeness per declared target.
#[tokio::test]
async fn candidate_complete_and_build_targets() {
    let s = temp_store("b1targets").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let r1 = s.current_release().await.unwrap();
    let container = s.db.qid("containers/auth-service").unwrap();
    let hashing = s.db.qid("components/password-hashing").unwrap();
    let verification = s.db.qid("components/credential-verification").unwrap();

    // open, tests not passed: the candidate release
    let st = s.release_status(&r1).await.unwrap();
    assert_eq!(st["tests"], 9);
    assert_eq!(st["tests_passed"], false);
    assert_eq!(st["candidate"], true);
    assert_eq!(st["complete"], false);
    assert_eq!(st["use_cases_passed"], true, "no live use case yet");
    // … until every test has passed there: no build targets declared, so it is complete
    pass_all(&s, &r1, None).await;
    let st = s.release_status(&r1).await.unwrap();
    assert_eq!(st["tests_passed"], true, "{st}");
    assert_eq!(st["candidate"], false);
    assert_eq!(st["build_targets"], json!([]));
    assert_eq!(st["complete"], true, "no targets and the tests pass: {st}");
    let full = s.get_release(&r1).await.unwrap();
    for k in [
        "label",
        "state",
        "tests_passed",
        "use_cases_passed",
        "complete",
        "candidate",
        "root_hash",
    ] {
        assert!(!full[k].is_null(), "a release exposes `{k}`: {full}");
    }

    // a live use case whose test has not passed holds the release back
    let test_node = s.symbol_id("test_generic_failure_message").await;
    let any_test = match test_node {
        Ok(t) => t,
        Err(_) => s
            .tree(None)
            .await
            .unwrap()
            .nodes_in("tests")
            .next()
            .unwrap()
            .clone(),
    };
    let uc = s
        .create_use_case(
            json!({"name": "Sign in", "description": "A user signs in"}),
            "test",
        )
        .await
        .unwrap();
    let uc_key = uc["_key"].as_str().unwrap().to_string();
    s.link_use_case(uc["_id"].as_str().unwrap(), "verified_by", &any_test)
        .await
        .unwrap();
    s.db.aql_raw(
        "UPDATE @k WITH {state: 'live'} IN use_cases",
        json!({"k": uc_key}),
    )
    .await
    .unwrap();
    assert_eq!(
        s.release_status(&r1).await.unwrap()["use_cases_passed"],
        true
    );
    // a new version of what the test covers: the test has not passed at the new closure
    edit(&s, "verify_credentials", None, "after the pass").await;
    let st = s.release_status(&r1).await.unwrap();
    assert_eq!(
        st["tests_passed"], false,
        "a changed closure needs a new pass"
    );
    assert_eq!(st["candidate"], true);
    pass_all(&s, &r1, None).await;
    let st = s.release_status(&r1).await.unwrap();
    assert_eq!(
        (
            &st["tests_passed"],
            &st["use_cases_passed"],
            &st["complete"]
        ),
        (&json!(true), &json!(true), &json!(true)),
        "{st}"
    );

    // ---- build targets: declared on the container, inherited by its components at read time
    let none = s.effective_build_targets(&hashing).await.unwrap();
    assert_eq!(none["build_targets"], json!([]));
    let set = s
        .set_build_targets(&container, Some(&json!(["macOS", "linux"])))
        .await
        .unwrap();
    assert_eq!(set["build_targets"], json!(["linux", "macos"]));
    let inh = s.effective_build_targets(&hashing).await.unwrap();
    assert_eq!(inh["build_targets"], json!(["linux", "macos"]));
    assert_eq!(inh["inherited"], true);
    assert_eq!(inh["source"], json!(container));
    assert!(
        s.get_node(&hashing)
            .await
            .unwrap()
            .get("build_targets")
            .is_none(),
        "inherited, never copied to the child"
    );
    // the component's own value wins; clearing it restores inheritance
    let own = s
        .set_build_targets(&hashing, Some(&json!(["windows"])))
        .await
        .unwrap();
    assert_eq!(own["build_targets"], json!(["windows"]));
    assert_eq!(own["inherited"], false);
    // changing the container does not touch the child that set its own
    s.set_build_targets(&container, Some(&json!(["linux"])))
        .await
        .unwrap();
    assert_eq!(
        s.effective_build_targets(&hashing).await.unwrap()["build_targets"],
        json!(["windows"])
    );
    let back = s.set_build_targets(&hashing, None).await.unwrap();
    assert_eq!(back["build_targets"], json!(["linux"]));
    assert_eq!(back["inherited"], true);
    // the generic node API takes the same property, checked
    let patched = s
        .update_node(
            "components",
            "password-hashing",
            &json!({"build_targets": ["Linux", "windows"]}),
        )
        .await
        .unwrap();
    assert_eq!(patched["build_targets"], json!(["linux", "windows"]));
    s.update_node(
        "components",
        "password-hashing",
        &json!({"build_targets": null}),
    )
    .await
    .unwrap();
    assert!(s
        .get_node(&hashing)
        .await
        .unwrap()
        .get("build_targets")
        .is_none());
    for (coll, key, bad) in [
        (
            "components",
            "password-hashing",
            json!({"build_targets": "linux"}),
        ),
        (
            "components",
            "password-hashing",
            json!({"build_targets": ["two words"]}),
        ),
        (
            "contexts",
            "authentication",
            json!({"build_targets": ["linux"]}),
        ),
    ] {
        if s.get_node(&s.db.qid(&format!("{coll}/{key}")).unwrap())
            .await
            .is_err()
        {
            continue;
        }
        let err = s.update_node(coll, key, &bad).await.unwrap_err();
        assert!(
            matches!(err, StoreError::Invalid(_)),
            "{coll} {bad}: {err:?}"
        );
    }
    assert!(matches!(
        s.set_build_targets(&vc_context(&s).await, Some(&json!(["linux"])))
            .await
            .unwrap_err(),
        StoreError::Invalid(_)
    ));
    // an interpreted component has none, whatever its container declares
    let py = s
        .insert_node(
            "components",
            json!({"_key": "report-scripts", "title": "report-scripts", "language": "python"}),
        )
        .await
        .unwrap();
    let py_id = py["_id"].as_str().unwrap().to_string();
    s.insert_edge("contains", &container, &py_id, json!({}))
        .await
        .unwrap();
    let interp = s.effective_build_targets(&py_id).await.unwrap();
    assert_eq!(interp["build_targets"], json!([]));
    assert_eq!(interp["source"], "interpreted");

    // ---- a release with declared targets is complete only when each is built and tested
    // (placing the new component and declaring targets did not change any test's closure)
    let st = s.release_status(&r1).await.unwrap();
    assert_eq!(st["tests_passed"], true, "{st}");
    let rows = st["build_targets"].as_array().unwrap();
    let wanted: Vec<(String, String)> = rows
        .iter()
        .map(|t| {
            (
                t["component"].as_str().unwrap().into(),
                t["platform"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        wanted,
        vec![
            (verification.clone(), "linux".to_string()),
            (hashing.clone(), "linux".to_string())
        ],
        "one row per compiled component and declared target; the interpreted one has none"
    );
    assert!(rows.iter().all(|t| t["built"] == false && t["ok"] == false));
    assert_eq!(st["complete"], false, "declared targets are not built yet");

    // builds record their platform; the same closure built for two platforms is two builds
    let tree = s.tree(Some(&r1)).await.unwrap();
    let hashing_version = tree.version(&hashing).unwrap().to_string();
    let b_linux = s
        .record_build(
            "closure-h",
            "rust",
            json!({"status": "ok", "platform": "Linux"}),
            std::slice::from_ref(&hashing_version),
            None,
        )
        .await
        .unwrap();
    assert_eq!(b_linux["platform"], "linux");
    let b_mac = s
        .record_build(
            "closure-h",
            "rust",
            json!({"status": "ok", "platform": "macos"}),
            std::slice::from_ref(&hashing_version),
            None,
        )
        .await
        .unwrap();
    assert_eq!(b_mac["platform"], "macos");
    assert_ne!(b_mac["_key"], b_linux["_key"]);
    let b_plain = s
        .record_build(
            "closure-plain",
            "python",
            json!({"status": "ok", "platform": null}),
            &[],
            None,
        )
        .await
        .unwrap();
    assert!(
        b_plain.get("platform").is_none(),
        "optional: not stored when not given"
    );
    // the platform a run is recorded with, decided by the component's targets
    let hp = s.symbol_id("hash_password").await.unwrap();
    let hp_version = tree.version(&hp).unwrap().to_string();
    assert_eq!(
        s.platform_if_targeted(std::slice::from_ref(&hp_version), "linux")
            .await
            .unwrap(),
        Some("linux".to_string())
    );

    let st = s.release_status(&r1).await.unwrap();
    let row = |st: &Value, comp: &str| -> Value {
        st["build_targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["component"] == comp)
            .cloned()
            .unwrap()
    };
    assert_eq!(row(&st, &hashing)["built"], true);
    assert_eq!(
        row(&st, &hashing)["tests_passed"],
        false,
        "built, but not tested on linux"
    );
    assert_eq!(row(&st, &verification)["built"], false);
    assert_eq!(st["complete"], false);
    // tests passing on another platform do not count for linux
    pass_all(&s, &r1, Some("macos")).await;
    assert_eq!(s.release_status(&r1).await.unwrap()["complete"], false);
    pass_all(&s, &r1, Some("linux")).await;
    let st = s.release_status(&r1).await.unwrap();
    assert_eq!(row(&st, &hashing)["ok"], true, "{st}");
    assert_eq!(row(&st, &verification)["tests_passed"], true);
    assert_eq!(
        st["complete"], false,
        "one declared target still has no build"
    );
    // a failed build is not a build
    let verification_version = tree.version(&verification).unwrap().to_string();
    s.record_build(
        "closure-v-bad",
        "rust",
        json!({"status": "failed", "platform": "linux"}),
        std::slice::from_ref(&verification_version),
        None,
    )
    .await
    .unwrap();
    assert_eq!(s.release_status(&r1).await.unwrap()["complete"], false);
    s.record_build(
        "closure-v",
        "rust",
        json!({"status": "ok", "platform": "linux"}),
        std::slice::from_ref(&verification_version),
        None,
    )
    .await
    .unwrap();
    let st = s.release_status(&r1).await.unwrap();
    assert!(
        st["build_targets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["ok"] == true),
        "{st}"
    );
    assert_eq!(
        st["complete"], true,
        "every declared target is built and passes: {st}"
    );
    // without the targets the platform is not recorded
    s.set_build_targets(&container, None).await.unwrap();
    assert_eq!(
        s.platform_if_targeted(std::slice::from_ref(&hp_version), "linux")
            .await
            .unwrap(),
        None
    );
    s.set_build_targets(&container, Some(&json!(["linux"])))
        .await
        .unwrap();

    // ---- frozen on the first deployment beyond the lowest environment; edits refused;
    //      a hotfix is a new release based on the frozen one
    for (env, state) in [("dev", "open"), ("test", "frozen")] {
        let d = s
            .create_deployment(&r1, env, "test", "promote", true)
            .await
            .unwrap();
        let k = d["_key"].as_str().unwrap().to_string();
        assert_eq!(d["release"], json!(r1));
        assert_eq!(d["release_label"], "0.1.0");
        s.start_deployment(&k).await.unwrap();
        s.finish_deployment(&k, true, json!({"ok": true}), "test")
            .await
            .unwrap();
        assert_eq!(
            s.get_node(&r1).await.unwrap()["state"],
            state,
            "after {env}"
        );
    }
    let frozen = s.get_release(&r1).await.unwrap();
    assert!(frozen["frozen_at"].is_string());
    assert_eq!(
        frozen["candidate"], false,
        "a frozen release is not a candidate"
    );
    assert_eq!(frozen["complete"], true);
    let ch = new_leaf_version(&s, "hash_password", Some(&r1), "too late").await;
    let err = s
        .apply_tree_changes(Some(&r1), &ch, "test", None)
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Immutable(_)), "{err:?}");
    let err = s
        .update_release(&r1, &json!({"name": "x"}), "test")
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Immutable(_)), "{err:?}");
    // freezing opened the next release as current: 0.1.1, based on the frozen one
    let r2 = s.current_release().await.unwrap();
    let r2_doc = s.get_node(&r2).await.unwrap();
    assert_eq!(
        (&r2_doc["label"], &r2_doc["based_on"]),
        (&json!("0.1.1"), &json!(r1))
    );
    // the hotfix: the next free patch on the frozen release's line, with its tree
    let hot = s
        .create_hotfix(&r1, Some("login fix"), "test")
        .await
        .unwrap();
    assert_eq!(hot["label"], "0.1.2");
    assert_eq!(hot["state"], "open");
    assert_eq!(hot["based_on"], json!(r1));
    assert_eq!(hot["hotfix_of"], json!(r1));
    assert_eq!(hot["root_hash"], frozen["root_hash"]);
    let based: Vec<Value> = s
        .aql(
            "FOR e IN @@based_on FILTER e._from == @h RETURN e._to",
            json!({"h": hot["_id"]}),
        )
        .await
        .unwrap();
    assert_eq!(based, vec![json!(r1)]);
    // an open release is changed directly, not hotfixed
    assert!(matches!(
        s.create_hotfix(&r2, None, "test").await.unwrap_err(),
        StoreError::Invalid(_)
    ));
    s.drop_db().await.unwrap();
}

async fn vc_context(s: &Store) -> String {
    s.tree(None)
        .await
        .unwrap()
        .nodes_in("contexts")
        .next()
        .unwrap()
        .clone()
}

/// Criterion 11 (B3, H-18): one stream, no branches.
#[tokio::test]
async fn there_are_no_branch_or_line_collections() {
    let s = temp_store("b1stream").await.unwrap();
    s.current_release().await.unwrap();
    let all =
        s.db.db_raw(Method::GET, "/_api/collection", None)
            .await
            .unwrap();
    let names: Vec<String> = all["result"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["isSystem"] != true)
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"releases".to_string()) && names.contains(&"has_release".to_string()));
    const BRANCH_WORDS: &[&str] = &[
        "branch", "branches", "line", "lines", "stream", "streams", "head", "heads", "merge",
        "merges", "ref", "refs",
    ];
    for n in &names {
        let l = n.to_lowercase();
        assert!(
            !l.split('_').any(|w| BRANCH_WORDS.contains(&w)),
            "`{n}` looks like a branch or line collection"
        );
    }
    // the same for the ontology's own lists, whatever the database holds
    for n in DOCUMENT_COLLECTIONS.iter().chain(EDGE_COLLECTIONS) {
        assert!(!n.split('_').any(|w| BRANCH_WORDS.contains(&w)), "{n}");
    }
    assert!(!names.iter().any(|n| n == OLD_RELEASES));
    // a release document has no pointer to a line either
    let r = s
        .get_node(&s.current_release().await.unwrap())
        .await
        .unwrap();
    for k in ["branch", "line", "stream", "head"] {
        assert!(r.get(k).is_none());
    }
    s.drop_db().await.unwrap();
}

/// Criterion 1 (B4.5, B5.1, N-9): a database written by the previous build is migrated.
#[tokio::test]
async fn a_database_from_the_previous_build_is_migrated() {
    let mut cfg = ArangoConfig::from_env();
    cfg.database = format!(
        "lt_b1mig_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..10]
    );
    let db = Arango::new(cfg.clone());
    db.ensure_database().await.unwrap();
    let old = OLD_RELEASES; // the old collection name
    let old_field = old.trim_end_matches('s'); // the old reference field
    let old_id = |k: &str| format!("{old}/{k}");
    for (name, edge) in [
        ("projects", false),
        (old, false),
        ("contexts", false),
        ("context_versions", false),
        ("deployments", false),
        ("environments", false),
        ("work_items", false),
        ("has_version", true),
        ("contains", true),
        ("based_on", true),
        ("has_work_item", true),
        ("has_deployment", true),
    ] {
        db.db_raw(
            Method::POST,
            "/_api/collection",
            Some(&json!({"name": name, "type": if edge { 3 } else { 2 }})),
        )
        .await
        .unwrap();
    }
    // the previous build's named graph: its edge definitions name the old collection
    db.db_raw(Method::POST, "/_api/gharial", Some(&json!({"name": "kodehub", "edgeDefinitions": [
        {"collection": "has_version", "from": ["projects"], "to": [old, "context_versions"]},
        {"collection": "contains", "from": [old, "context_versions"], "to": ["context_versions"]},
        {"collection": "based_on", "from": [old], "to": [old]},
        {"collection": "has_work_item", "from": [old], "to": ["work_items"]},
        {"collection": "has_deployment", "from": [old, "environments"], "to": ["deployments"]},
    ]})))
    .await
    .unwrap();
    let (r1, r2) = (old_id("p1.r1"), old_id("p1.r2"));
    let insert = |coll: &'static str, doc: Value| {
        let db = &db;
        async move {
            db.db_raw_unchecked(Method::POST, &format!("/_api/document/{coll}"), Some(&doc))
                .await
                .unwrap_or_else(|e| panic!("{coll}: {e:?}"));
        }
    };
    let edge = |coll: &'static str, from: &str, to: &str, extra: Value| {
        let mut d = extra;
        d["_key"] = json!(edge_key(coll, from, to));
        d["_from"] = json!(from);
        d["_to"] = json!(to);
        d["project"] = json!("p1");
        insert(coll, d)
    };
    insert(
        "projects",
        json!({"_key": "p1", "name": "Old project", "description": "",
                               "created_at": "2026-11-01T00:00:00.000Z", "current_version": r2}),
    )
    .await;
    db.db_raw_unchecked(Method::POST, &format!("/_api/document/{old}"), Some(&json!([
        {"_key": "p1.r1", "project": "p1", "name": "r1", "number": 1, "state": "frozen",
         "based_on": null, "tree_rev": 1, "frozen_at": "2026-11-02T00:00:00.000Z",
         "created_at": "2026-11-01T00:00:00.000Z", "created_by": "kodehub"},
        {"_key": "p1.r2", "project": "p1", "name": "r2", "number": 2, "state": "open",
         "based_on": r1, "tree_rev": 0, "created_at": "2026-11-02T00:00:00.000Z", "created_by": "kodehub"},
    ])))
    .await
    .unwrap();
    insert(
        "contexts",
        json!({"_key": "p1.shop", "project": "p1", "title": "shop"}),
    )
    .await;
    insert(
        "context_versions",
        json!({"_key": "p1.cv1", "project": "p1", "node": "contexts/p1.shop",
        "definition": {"level": "contexts", "title": "shop"}, "content_hash": "c1",
        "tree_hash": "t1", "children": []}),
    )
    .await;
    insert(
        "environments",
        json!({"_key": "p1.test", "project": "p1", "name": "test", "order": 1}),
    )
    .await;
    insert(
        "deployments",
        json!({"_key": "p1.d1", "project": "p1", "name": "d1", old_field: r1,
        format!("{old_field}_name"): "r1", "environment": "test", "state": "succeeded",
        "targets": ["default"], "finished_at": "2026-11-02T00:00:00.000Z"}),
    )
    .await;
    insert(
        "work_items",
        json!({"_key": "wi-old", "project": "p1", "state": "done",
        "agent_type": "coding", "kind": "implement", old_field: r2,
        "proposal": {"state": "accepted", "accepted_into": r1}}),
    )
    .await;
    for r in [&r1, &r2] {
        edge(
            "has_version",
            "projects/p1",
            r,
            json!({"state": "accepted"}),
        )
        .await;
        edge("contains", r, "context_versions/p1.cv1", json!({})).await;
    }
    edge(
        "has_version",
        "contexts/p1.shop",
        "context_versions/p1.cv1",
        json!({"state": "accepted", "seq": 1, "accepted_into": r1}),
    )
    .await;
    edge("based_on", &r2, &r1, json!({})).await;
    edge("has_work_item", &r2, "work_items/wi-old", json!({})).await;
    edge("has_deployment", &r1, "deployments/p1.d1", json!({})).await;
    edge(
        "has_deployment",
        "environments/p1.test",
        "deployments/p1.d1",
        json!({}),
    )
    .await;
    let n = |q: &'static str| {
        let db = &db;
        async move { db.aql_raw(q, json!({})).await.unwrap()[0].as_u64().unwrap() }
    };
    let mut edges_before = BTreeMap::new();
    for c in [
        "has_version",
        "contains",
        "based_on",
        "has_work_item",
        "has_deployment",
    ] {
        let v = db
            .aql_raw("RETURN COUNT(FOR e IN @@c RETURN 1)", json!({"@c": c}))
            .await
            .unwrap();
        edges_before.insert(c, v[0].as_u64().unwrap());
    }
    let releases_before = db
        .aql_raw("RETURN COUNT(FOR r IN @@c RETURN 1)", json!({"@c": old}))
        .await
        .unwrap()[0]
        .as_u64()
        .unwrap();
    let deployments_before = n("RETURN COUNT(FOR d IN deployments RETURN 1)").await;
    assert_eq!((releases_before, deployments_before), (2, 1));

    // ---- start the new build on it
    let s = Store::open(cfg.clone()).await.unwrap();
    assert_eq!(s.project_id().as_deref(), Some("p1"));

    // the old collection is gone; `releases` and `has_release` hold the data
    let gone =
        s.db.db_raw(Method::GET, &format!("/_api/collection/{old}"), None)
            .await;
    assert!(
        matches!(gone, Err(StoreError::Arango { num: 1203, .. })),
        "{gone:?}"
    );
    assert_eq!(count(&s, "releases").await as u64, releases_before);
    assert_eq!(
        n("RETURN COUNT(FOR d IN deployments RETURN 1)").await,
        deployments_before
    );
    let mut edges_after = BTreeMap::new();
    for c in [
        "has_version",
        "contains",
        "based_on",
        "has_work_item",
        "has_deployment",
        "has_release",
    ] {
        // opening the project also gives it its project document (DOC-2, step S4): that
        // document's own `has_version` edge is new data, not a migrated edge, so the edges of
        // `docs` are left out of the comparison
        let v =
            s.db.aql_raw(
                "RETURN COUNT(FOR e IN @@c FILTER e.project == 'p1'
                                AND NOT STARTS_WITH(e._from, 'docs/') RETURN 1)",
                json!({"@c": c}),
            )
            .await
            .unwrap();
        edges_after.insert(c, v[0].as_u64().unwrap());
    }
    // the two project → release edges moved from has_version to has_release; nothing was lost
    assert_eq!(edges_after["has_release"], 2);
    assert_eq!(edges_after["has_version"], edges_before["has_version"] - 2);
    for c in ["contains", "based_on", "has_work_item", "has_deployment"] {
        assert_eq!(edges_after[c], edges_before[c], "{c}");
    }
    assert_eq!(
        edges_after.values().sum::<u64>(),
        edges_before.values().sum::<u64>(),
        "the same number of edges before and after"
    );
    // no edge anywhere still names the old collection
    let all =
        s.db.db_raw(Method::GET, "/_api/collection", None)
            .await
            .unwrap();
    for c in all["result"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == 3 && c["isSystem"] != true)
    {
        let left = s.db.aql_raw(
            "RETURN COUNT(FOR e IN @@c FILTER STARTS_WITH(e._from, @old) OR STARTS_WITH(e._to, @old) RETURN 1)",
            json!({"@c": c["name"], "old": format!("{old}/")}),
        ).await.unwrap();
        assert_eq!(left[0], 0, "{}", c["name"]);
    }
    // the edges connect the same things, by their new ids and keys
    let (n1, n2) = ("releases/p1.r1".to_string(), "releases/p1.r2".to_string());
    for (coll, from, to) in [
        ("has_release", "projects/p1", n1.as_str()),
        ("has_release", "projects/p1", n2.as_str()),
        ("contains", n1.as_str(), "context_versions/p1.cv1"),
        ("contains", n2.as_str(), "context_versions/p1.cv1"),
        ("based_on", n2.as_str(), n1.as_str()),
        ("has_work_item", n2.as_str(), "work_items/wi-old"),
        ("has_deployment", n1.as_str(), "deployments/p1.d1"),
        (
            "has_deployment",
            "environments/p1.test",
            "deployments/p1.d1",
        ),
    ] {
        let e =
            s.db.aql_raw(
                "FOR e IN @@c FILTER e._key == @k RETURN [e._from, e._to]",
                json!({"@c": coll, "k": edge_key(coll, from, to)}),
            )
            .await
            .unwrap();
        assert_eq!(e, vec![json!([from, to])], "{coll} {from} → {to}");
    }
    // the named graph no longer names the old collection, and knows has_release
    let g =
        s.db.db_raw(Method::GET, "/_api/gharial/kodehub", None)
            .await
            .unwrap();
    let defs = g["graph"]["edgeDefinitions"].as_array().unwrap();
    assert!(!defs.is_empty());
    assert!(
        !g.to_string().contains(old),
        "the graph still names the old collection"
    );
    let hr = defs
        .iter()
        .find(|d| d["collection"] == "has_release")
        .expect("has_release is in the graph");
    assert_eq!(
        (&hr["from"], &hr["to"]),
        (&json!(["projects"]), &json!(["releases"]))
    );
    let hv = defs
        .iter()
        .find(|d| d["collection"] == "has_version")
        .unwrap();
    assert!(!hv["from"].as_array().unwrap().contains(&json!("projects")));

    // the releases: same keys and states, label numbers in creation order, a root hash
    let d1 = s.get_node(&n1).await.unwrap();
    let d2 = s.get_node(&n2).await.unwrap();
    assert_eq!(
        (&d1["label"], &d1["state"], &d1["number"]),
        (&json!("0.1.0"), &json!("frozen"), &json!(1))
    );
    assert_eq!(
        (&d2["label"], &d2["state"], &d2["number"]),
        (&json!("0.1.1"), &json!("open"), &json!(2))
    );
    assert_eq!(
        (&d2["major"], &d2["minor"], &d2["patch"]),
        (&json!(0), &json!(1), &json!(1))
    );
    assert_eq!(d1["name"], "r1", "the old name is kept as the human name");
    assert_eq!(d2["based_on"], json!(n1));
    let expected_root = root_hash(&[("contexts/p1.shop".to_string(), "t1".to_string())]);
    assert_eq!(d1["root_hash"], json!(expected_root));
    assert_eq!(d2["root_hash"], json!(expected_root));
    // stored references
    let p =
        s.db.db_raw(Method::GET, "/_api/document/projects/p1", None)
            .await
            .unwrap();
    assert_eq!(p["default_release"], json!(n2));
    assert!(p.get("current_version").is_none());
    assert_eq!(s.current_release().await.unwrap(), n2);
    let d =
        s.db.db_raw(Method::GET, "/_api/document/deployments/p1.d1", None)
            .await
            .unwrap();
    assert_eq!(
        (&d["release"], &d["release_label"]),
        (&json!(n1), &json!("0.1.0"))
    );
    assert!(d.get(old_field).is_none() && d.get(format!("{old_field}_name")).is_none());
    let w =
        s.db.db_raw(Method::GET, "/_api/document/work_items/wi-old", None)
            .await
            .unwrap();
    assert_eq!(
        (&w["release"], &w["proposal"]["accepted_into"]),
        (&json!(n2), &json!(n1))
    );
    assert!(w.get(old_field).is_none());
    let hv_edge =
        s.db.aql_raw(
            "FOR e IN has_version FILTER e._from == 'contexts/p1.shop' RETURN e.accepted_into",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(hv_edge, vec![json!(n1)]);

    // the migrated project works: where it runs, and the next release continues the labels
    assert_eq!(s.running_in(&n1).await.unwrap(), vec!["test"]);
    assert_eq!(s.tree(Some(&n2)).await.unwrap().version_of.len(), 1);
    let next = s.create_release(None, Some(&n2), "test").await.unwrap();
    assert_eq!(
        (&next["label"], &next["number"]),
        (&json!("0.1.2"), &json!(3))
    );
    // opening it again changes nothing (the migration is idempotent)
    drop(s);
    let again = Store::open(cfg).await.unwrap();
    assert_eq!(count(&again, "releases").await, 3);
    assert_eq!(again.get_node(&n1).await.unwrap()["label"], "0.1.0");
    again.drop_db().await.unwrap();
}

/// Found in the UAT (D-167). A project that is deleted and made again takes the same id, so
/// its release has the same id too and soon the same tree revision. A process that had read
/// the first project's tree (the scheduler, next to the orchestrator) must not go on reading
/// the second project from its cache: the versions it names are gone.
#[tokio::test]
async fn a_project_made_again_under_the_same_id_is_not_read_from_the_tree_cached_for_the_first() {
    let s = temp_store("b1twin").await.unwrap();
    let body_of = |g: &kodehub_core::graph::CodeGraph| {
        let sym = g
            .symbols
            .values()
            .find(|x| x.display_name == "check_password")
            .expect("check_password");
        g.versions[&sym.version].body.clone()
    };
    let first = s.create_project("Twin", "").await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let a = s.for_project(&first);
    import_dir(&a, &seed_dir()).await.unwrap();
    edit(&a, "check_password", None, "first").await;
    let release = a.current_release().await.unwrap();
    let rev = a.get_node(&release).await.unwrap()["tree_rev"].clone();
    // another process: the same database, its own cache
    let mut other = s.for_project(&first);
    other.trees = Default::default();
    assert!(body_of(&other.load_code_graph().await.unwrap()).contains("first"));

    s.delete_project(&first).await.unwrap();
    let second = s.create_project("Twin", "").await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(second, first, "the id is taken again");
    let b = s.for_project(&second);
    import_dir(&b, &seed_dir()).await.unwrap();
    edit(&b, "check_password", None, "second").await;
    assert_eq!(b.current_release().await.unwrap(), release);
    assert_eq!(
        b.get_node(&release).await.unwrap()["tree_rev"],
        rev,
        "the same release id at the same revision: only its birth tells the two apart"
    );
    // the other process reads the project that is there now
    let g = other
        .load_code_graph()
        .await
        .expect("the new project's tree, not the old one's");
    assert!(body_of(&g).contains("second"), "{}", body_of(&g));
    s.drop_db().await.unwrap();
}
