//! Build spec H-30 at the store: a dump of the whole database and the object store, restored
//! into an empty hub, gives back every collection (documents and edges) and every object; a
//! hub that is not empty is refused; a damaged dump changes nothing.

use std::collections::BTreeMap;

use kodehub_storage::dump::DumpTarget;
use kodehub_storage::{StorageClient, BUCKET};
use kodehub_store::seed::import_dir;
use kodehub_store::testutil::{seed_dir, temp_store};
use kodehub_store::{Store, StoreError};
use serde_json::{json, Value};

/// A hub with its own object directory.
async fn hub(prefix: &str) -> (Store, tempfile::TempDir) {
    let s = temp_store(prefix).await.expect("arangodb reachable");
    let dir = tempfile::tempdir().unwrap();
    s.set_object_storage(StorageClient::new(
        &format!("file://{}", dir.path().display()),
        None,
    ));
    (s, dir)
}

/// Every collection of a hub: name → (is edge, documents by key), as the database holds them.
async fn everything(s: &Store) -> BTreeMap<String, (bool, BTreeMap<String, Value>)> {
    let mut out = BTreeMap::new();
    for (name, edge) in s.dump_collections().await.unwrap() {
        let docs = s.dump_collection(&name).await.unwrap();
        let by_key = docs
            .into_iter()
            .map(|d| (d["_key"].as_str().unwrap().to_string(), d))
            .collect();
        out.insert(name, (edge, by_key));
    }
    out
}

async fn objects(s: &Store) -> BTreeMap<String, Vec<u8>> {
    let st = s.object_storage();
    let mut out = BTreeMap::new();
    for o in st.list(BUCKET, "").await.unwrap() {
        out.insert(
            o.key.clone(),
            st.get(BUCKET, &o.key).await.unwrap().unwrap().to_vec(),
        );
    }
    out
}

/// A hub with real content: the seed project (design, code, tests, requirements), a user, a
/// queued work item, a setting, a test result, and objects in the object store.
async fn filled(prefix: &str) -> (Store, tempfile::TempDir) {
    let (s, dir) = hub(prefix).await;
    import_dir(&s, &seed_dir()).await.expect("seed imports");
    s.register_user("alice", "pw-alice-123", "Alice")
        .await
        .unwrap();
    let project = s.project_id().unwrap();
    s.enqueue(&kodehub_store::queue::NewWorkItem {
        project: project.clone(),
        agent_type: "test_run".into(),
        kind: "test_now".into(),
        target: Some("project".into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let st = s.object_storage();
    st.put(
        BUCKET,
        &format!("projects/{project}/artifacts/abc123/rust-test.tar"),
        b"a build artifact, byte for byte \x00\x01\x02".to_vec(),
    )
    .await
    .unwrap();
    st.put(
        BUCKET,
        &format!("projects/{project}/sources/big"),
        vec![7u8; 70_000],
    )
    .await
    .unwrap();
    (s, dir)
}

#[tokio::test]
async fn a_full_dump_restored_into_an_empty_hub_gives_the_same_graph_and_objects() {
    let (a, _adir) = filled("h30a").await;
    let before = everything(&a).await;
    let objects_before = objects(&a).await;
    // the dump has real content in it: documents, edges and objects
    assert!(
        before["code"].1.len() >= 9 && before["contains"].0 && !before["contains"].1.is_empty()
    );
    assert!(before["users"].1.len() == 1 && before["work_items"].1.len() == 1);
    assert_eq!(objects_before.len(), 2);

    let out = tempfile::tempdir().unwrap();
    let target =
        DumpTarget::from_value(&json!({"kind": "folder", "path": out.path().join("dump")}))
            .unwrap();
    let manifest = a.dump_hub(&target).await.unwrap();
    assert_eq!(manifest.collections.len(), before.len());
    assert_eq!(manifest.objects.len(), 2);
    assert!(out.path().join("dump/manifest.json").exists());
    assert!(out.path().join("dump/db/code.json").exists());
    // dumping changed nothing in the hub it was taken from
    assert_eq!(everything(&a).await, before);

    // a second, empty hub: its own database and its own object store
    let (b, _bdir) = hub("h30b").await;
    assert_eq!(b.hub_not_empty(None).await.unwrap(), None);
    assert!(b.load_code_graph().await.unwrap().symbols.is_empty());
    let res = b.restore_hub(&target, None).await.unwrap();
    assert_eq!(res["restored"], true);
    assert_eq!(res["objects"], 2);

    // every collection, documents and edges, is the same; so is every object
    let after = everything(&b).await;
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>(),
        "the same collections"
    );
    for (name, (edge, docs)) in &before {
        let (edge_after, docs_after) = &after[name];
        assert_eq!(edge, edge_after, "{name} kept its type");
        assert_eq!(docs.len(), docs_after.len(), "{name}: document count");
        for (k, d) in docs {
            assert_eq!(Some(d), docs_after.get(k), "{name}/{k}");
        }
    }
    assert_eq!(objects(&b).await, objects_before);
    // the restored hub works from the backup's project
    assert_eq!(b.project_id().unwrap(), a.project_id().unwrap());
    // and it is usable: the release tree reads, the user signs in, invariants hold
    let g = b.load_code_graph().await.unwrap();
    assert_eq!(
        g.symbols.len(),
        a.load_code_graph().await.unwrap().symbols.len()
    );
    b.login("alice", "pw-alice-123").await.unwrap();
    assert!(b.check_invariants().await.unwrap().is_empty());

    // restoring again is refused: the hub is no longer empty, and nothing changes
    let now = everything(&b).await;
    let err = b.restore_hub(&target, None).await.unwrap_err();
    assert!(
        matches!(&err, StoreError::Conflict(m) if m.contains("only into an empty hub")),
        "{err}"
    );
    assert_eq!(everything(&b).await, now);
    a.drop_db().await.unwrap();
    b.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_hub_with_content_or_another_user_is_not_empty() {
    let (s, _d) = hub("h30e").await;
    assert_eq!(s.hub_not_empty(None).await.unwrap(), None);
    // the person who signed up to run the restore does not make it non-empty; anyone else does
    let admin = s
        .register_user("admin", "pw-admin-123", "Admin")
        .await
        .unwrap();
    let me = admin["key"].as_str().unwrap();
    assert_eq!(s.hub_not_empty(Some(me)).await.unwrap(), None);
    assert!(s
        .hub_not_empty(None)
        .await
        .unwrap()
        .unwrap()
        .contains("user account"));
    // an object in the store
    s.object_storage()
        .put(BUCKET, "projects/x/y", b"z".to_vec())
        .await
        .unwrap();
    assert!(s
        .hub_not_empty(Some(me))
        .await
        .unwrap()
        .unwrap()
        .contains("object"));
    s.object_storage()
        .delete(BUCKET, "projects/x/y")
        .await
        .unwrap();
    // design or code
    import_dir(&s, &seed_dir()).await.unwrap();
    let why = s.hub_not_empty(Some(me)).await.unwrap().unwrap();
    assert!(why.contains("context") || why.contains("code"), "{why}");
    s.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_damaged_or_unfinished_dump_is_refused_and_changes_nothing() {
    let (a, _adir) = filled("h30c").await;
    let out = tempfile::tempdir().unwrap();
    let root = out.path().join("dump");
    let target = DumpTarget::from_value(&json!({"kind": "folder", "path": root})).unwrap();
    a.dump_hub(&target).await.unwrap();

    let (b, _bdir) = hub("h30d").await;
    let blank = everything(&b).await;
    // one collection entry was changed after the dump
    let code = root.join("db/code.json");
    let original = std::fs::read(&code).unwrap();
    std::fs::write(&code, b"[]").unwrap();
    let err = b.restore_hub(&target, None).await.unwrap_err();
    assert!(err.to_string().contains("damaged"), "{err}");
    assert_eq!(everything(&b).await, blank, "nothing was replaced");
    std::fs::write(&code, original).unwrap();
    // no manifest: the dump never finished
    std::fs::remove_file(root.join("manifest.json")).unwrap();
    let err = b.restore_hub(&target, None).await.unwrap_err();
    assert!(err.to_string().contains("no manifest.json"), "{err}");
    assert_eq!(everything(&b).await, blank);
    a.drop_db().await.unwrap();
    b.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_backup_destination_is_an_admin_setting_and_scheduled_backups_follow_it() {
    let (s, _d) = filled("h30s").await;
    let (token, _) = s.login("alice", "pw-alice-123").await.unwrap();
    let alice = s.authenticate(&token).await.unwrap();
    assert!(alice.is_admin, "the first user is the system admin");
    let project = s.project_id().unwrap();
    // default: per-project dumps into the object store, no whole-hub dump
    assert_eq!(
        s.backup_destination().await.unwrap(),
        json!({"kind": "storage"})
    );
    assert_eq!(s.backup_hub_to_destination().await.unwrap(), None);
    // not at project scope, and not by someone who is not the admin
    let out = tempfile::tempdir().unwrap();
    let dest = json!({"kind": "folder", "path": out.path()});
    assert!(s
        .set_setting(
            &alice,
            &format!("project:{project}"),
            "backup_destination",
            Some(dest.clone())
        )
        .await
        .is_err());
    s.register_user("bob", "pw-bob-12345", "Bob").await.unwrap();
    let (bt, _) = s.login("bob", "pw-bob-12345").await.unwrap();
    let bob = s.authenticate(&bt).await.unwrap();
    assert!(s
        .set_setting(&bob, "app", "backup_destination", Some(dest.clone()))
        .await
        .is_err());
    assert!(s
        .set_setting(
            &alice,
            "app",
            "backup_destination",
            Some(json!({"kind": "tape"}))
        )
        .await
        .is_err());
    s.set_setting(&alice, "app", "backup_destination", Some(dest))
        .await
        .unwrap();
    // the backup schedule (a `schedules` node of kind backup) exists and carries the action
    let schedules = s.ensure_default_schedules(&project).await.unwrap();
    let backup = schedules
        .iter()
        .find(|x| x["action"] == "backup")
        .expect("a backup schedule");
    assert_eq!(backup["level"], "backup");
    // what the schedule runs: a dump of the whole hub in its own folder under the destination
    let done = s.backup_hub_to_destination().await.unwrap().unwrap();
    assert_eq!(done["hub"], true);
    let folder = std::path::PathBuf::from(done["where"].as_str().unwrap());
    assert!(folder.starts_with(out.path()) && folder.join("manifest.json").exists());
    let m = DumpTarget::Folder(folder).read_manifest().await.unwrap();
    assert!(m
        .collections
        .iter()
        .any(|c| c.name == "code" && c.count >= 9));
    assert_eq!(m.objects.len(), 2);
    assert_eq!(
        s.last_hub_backup().await.unwrap().unwrap()["at"],
        done["at"]
    );
    // an S3 destination's secret is stored sealed and opens again
    s.set_setting(
        &alice,
        "app",
        "backup_destination",
        Some(
            json!({"kind": "s3", "endpoint": "http://127.0.0.1:1", "bucket": "b",
                    "access_key": "AK", "secret_key": "s3-secret-value"}),
        ),
    )
    .await
    .unwrap();
    let stored = s.backup_destination().await.unwrap();
    assert!(!stored.to_string().contains("s3-secret-value"), "{stored}");
    assert_eq!(
        kodehub_store::hubdump::open_destination(&stored).unwrap()["secret_key"],
        "s3-secret-value"
    );
    s.drop_db().await.unwrap();
}
