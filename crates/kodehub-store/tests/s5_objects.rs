//! Build spec H-3 and A7 at the store: a source body above the project's size setting lives in
//! the object store with only its hash and location in the graph, and every reader gets it
//! back unchanged; the choice of object store is kept with its secret encrypted.

use kodehub_core::model::ProposalState;
use kodehub_storage::{StorageClient, BUCKET};
use kodehub_store::proposals::ProposeVersion;
use kodehub_store::queue::NewWorkItem;
use kodehub_store::seed::import_dir;
use kodehub_store::testutil::{seed_dir, temp_store};
use kodehub_store::{version_content_from_doc, Principal, Store};
use serde_json::{json, Value};

/// A store whose objects go to a directory of its own, and its admin.
async fn setup(prefix: &str) -> (Store, tempfile::TempDir, Principal) {
    let s = temp_store(prefix).await.expect("arangodb reachable");
    let dir = tempfile::tempdir().unwrap();
    s.set_object_storage(StorageClient::new(
        &format!("file://{}", dir.path().display()),
        None,
    ));
    import_dir(&s, &seed_dir()).await.expect("seed imports");
    s.register_user("alice", "pw-alice-123", "Alice")
        .await
        .unwrap();
    let (token, _) = s.login("alice", "pw-alice-123").await.unwrap();
    let who = s.authenticate(&token).await.unwrap();
    (s, dir, who)
}

/// The version document exactly as the graph database holds it.
async fn raw(s: &Store, version_id: &str) -> Value {
    s.aql("RETURN DOCUMENT(@id)", json!({"id": version_id}))
        .await
        .unwrap()[0]
        .clone()
}

fn big(tag: &str, bytes: usize) -> String {
    let line = format!("    // {tag}: a line of a large source file, kept whole\n");
    let mut s = String::new();
    while s.len() < bytes {
        s.push_str(&line);
    }
    s.push_str("    password.len() as u64\n");
    s
}

#[tokio::test]
async fn a_large_source_body_lives_in_object_storage_and_reads_back_unchanged() {
    let (s, dir, who) = setup("h3big").await;
    let project = s.project_id().unwrap();
    // the size above which a body leaves the graph is a setting (default 256 KiB)
    assert_eq!(
        s.setting(&project, "source_inline_max_bytes")
            .await
            .unwrap(),
        json!(262144)
    );
    for bad in [json!(10), json!(-1), json!("big")] {
        assert!(s
            .set_setting(&who, "app", "source_inline_max_bytes", Some(bad))
            .await
            .is_err());
    }
    s.set_setting(&who, "app", "source_inline_max_bytes", Some(json!(4096)))
        .await
        .unwrap();

    let node = s.symbol_id("hash_password").await.unwrap();
    let v0 = s.version_in(&node, None).await.unwrap().unwrap();
    let mut content = version_content_from_doc(&s.get_node(&v0).await.unwrap()).unwrap();

    // below the limit: the body stays in the graph, nothing is written to the object store
    content.body = big("small", 2000);
    let small = s
        .write_version("hash_password", &content, "test")
        .await
        .unwrap();
    let doc = raw(&s, &format!("code_versions/{}", small.version)).await;
    assert_eq!(
        doc["body"].as_str().unwrap().len(),
        content.normalized().body.len()
    );
    assert!(doc["body_ref"].is_null());
    assert!(!dir.path().join(BUCKET).exists());

    // above it: the graph holds the hash and the location, the object store holds the bytes
    content.body = big("large", 40_000);
    let expected = content.normalized();
    let out = s
        .write_version("hash_password", &content, "test")
        .await
        .unwrap();
    let vid = format!("code_versions/{}", out.version);
    let doc = raw(&s, &vid).await;
    assert_eq!(
        doc["body"], "",
        "the body is not in the graph: {}",
        doc["body_ref"]
    );
    let r = &doc["body_ref"];
    assert_eq!(r["size"], expected.body.len());
    let hash = blake3::hash(expected.body.as_bytes()).to_hex().to_string();
    assert_eq!(r["hash"], hash);
    assert_eq!(
        r["location"],
        format!("{BUCKET}/projects/{project}/sources/{hash}")
    );
    let stored = std::fs::read_to_string(dir.path().join(r["location"].as_str().unwrap())).unwrap();
    assert_eq!(stored, expected.body);
    assert!(
        doc.to_string().len() < 2000,
        "the version document is small: {} bytes",
        doc.to_string().len()
    );

    // where the body lives changes no hash: the same content hash as the content itself
    assert_eq!(doc["content_hash"], expected.hash());

    // every reader gets the body back unchanged
    let read = s.get_node(&vid).await.unwrap();
    assert_eq!(read["body"].as_str().unwrap(), expected.body);
    assert_eq!(
        version_content_from_doc(&read).unwrap().hash(),
        expected.hash()
    );
    let g = s.load_code_graph().await.unwrap();
    assert_eq!(g.versions[&out.version].body, expected.body);
    let loaded = s
        .load_versions(std::slice::from_ref(&out.version))
        .await
        .unwrap();
    assert_eq!(loaded[&out.version].body, expected.body);
    // the documentation agent is given the source, not the empty body kept in the graph
    let input = s.documentation_input(&node).await.unwrap();
    assert_eq!(input["mode"], "code");
    assert_eq!(input["version"], vid.as_str());
    assert_eq!(input["code"].as_array().unwrap().len(), 1);
    assert_eq!(input["code"][0]["body"].as_str().unwrap(), expected.body);
    assert!(input["code"][0].get("body_ref").is_none());
    // so is the version history of the node, for every version, large or small
    let hist = s.version_history("hash_password").await.unwrap();
    let h = hist
        .iter()
        .find(|h| h["version_id"] == vid.as_str())
        .unwrap();
    assert_eq!(h["body"].as_str().unwrap(), expected.body);
    assert!(hist
        .iter()
        .all(|h| !h["body"].as_str().unwrap_or("").is_empty()));
    // a listing of versions and a walk that reaches one
    let listed = s
        .query_nodes(
            "code_versions",
            json!({"_key": doc["_key"]}).as_object().unwrap(),
            10,
        )
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["body"].as_str().unwrap(), expected.body);
    let walk = s
        .traverse(&node, "outbound", &["has_version".to_string()], 1)
        .await
        .unwrap();
    let reached = walk["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["_id"] == doc["_id"])
        .expect("the walk reaches the version");
    assert_eq!(reached["body"].as_str().unwrap(), expected.body);
    // the release's root hash is recomputed from the content, object store included
    let release = s.current_release().await.unwrap();
    let check = s.verify_release(&release).await.unwrap();
    assert_eq!(check["ok"], true, "{check}");

    // writing the same content again is a no-op, and stores nothing twice
    let again = s
        .write_version("hash_password", &content, "test")
        .await
        .unwrap();
    assert!(!again.changed && !again.created_version);

    // a body that was tampered with in the object store is refused, not returned
    let path = dir.path().join(r["location"].as_str().unwrap());
    std::fs::write(&path, "fn hacked() {}").unwrap();
    let e = s.get_node(&vid).await.unwrap_err().to_string();
    assert!(e.contains("does not match its hash"), "{e}");
    for e in [
        s.documentation_input(&node).await.unwrap_err().to_string(),
        s.version_history("hash_password")
            .await
            .unwrap_err()
            .to_string(),
    ] {
        assert!(e.contains("does not match its hash"), "{e}");
    }
    let check = s.verify_release(&release).await;
    assert!(check.is_err() || check.unwrap()["ok"] == false);
    std::fs::write(&path, &expected.body).unwrap();

    // 0 keeps every body in the graph
    s.set_setting(
        &who,
        &format!("project:{project}"),
        "source_inline_max_bytes",
        Some(json!(0)),
    )
    .await
    .unwrap();
    content.body = big("inline", 50_000);
    let inline = s
        .write_version("hash_password", &content, "test")
        .await
        .unwrap();
    let doc = raw(&s, &format!("code_versions/{}", inline.version)).await;
    assert!(doc["body_ref"].is_null());
    assert_eq!(doc["body"].as_str().unwrap(), content.normalized().body);
    s.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_large_proposed_body_is_offloaded_and_accepted_unchanged() {
    let (s, dir, who) = setup("h3prop").await;
    let project = s.project_id().unwrap();
    s.set_setting(&who, "app", "source_inline_max_bytes", Some(json!(4096)))
        .await
        .unwrap();
    let w = s
        .enqueue(&NewWorkItem {
            project: project.clone(),
            agent_type: "coding".into(),
            kind: "implement".into(),
            target: Some("code/hash_password".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let wi = w["_key"].as_str().unwrap().to_string();
    s.open_proposal(&wi, "change", "test", &[], "test")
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

    let node = s.symbol_id("hash_password").await.unwrap();
    let v0 = s.version_in(&node, None).await.unwrap().unwrap();
    let base = s.get_node(&v0).await.unwrap();
    let body = big("proposed", 30_000);
    let entry = s
        .propose_version(
            &wi,
            &ProposeVersion {
                symbol: Some("hash_password".into()),
                signature: base["signature"].as_str().unwrap().into(),
                body: body.clone(),
                by: Some("coder".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let key = s.db.pkey("hash_password").unwrap();
    let entry = if entry["proposals"].is_object() {
        entry["proposals"][&key].clone()
    } else {
        entry
    };
    let vid = entry["version_id"].as_str().unwrap().to_string();

    // neither the candidate version nor the proposal's own entry holds the body in the graph
    let doc = raw(&s, &vid).await;
    assert_eq!(doc["body"], "");
    let location = doc["body_ref"]["location"].as_str().unwrap().to_string();
    let item = raw(&s, &format!("work_items/{wi}")).await;
    let stored_entry = &item["proposal"]["proposals"][&key];
    assert_eq!(stored_entry["body"], "", "{}", stored_entry["body_ref"]);
    assert_eq!(stored_entry["body_ref"]["location"], location);
    assert!(
        item.to_string().len() < 20_000,
        "{} bytes",
        item.to_string().len()
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&location))
            .unwrap()
            .trim_end(),
        body.trim_end()
    );

    // readers of the proposal get the body back, and a later patch does not write it back in
    let p = s.get_proposal(&wi).await.unwrap();
    assert_eq!(
        p["proposals"][&key]["body"].as_str().unwrap().trim_end(),
        body.trim_end()
    );
    s.patch_proposal(&wi, json!({"proposals": p["proposals"]}))
        .await
        .unwrap();
    let item = raw(&s, &format!("work_items/{wi}")).await;
    assert_eq!(item["proposal"]["proposals"][&key]["body"], "");
    // a patch that says nothing about the proposed versions leaves them as they are
    s.patch_proposal(&wi, json!({"note": "unrelated"}))
        .await
        .unwrap();
    let item = raw(&s, &format!("work_items/{wi}")).await;
    assert_eq!(item["proposal"]["note"], "unrelated");
    assert_eq!(
        item["proposal"]["proposals"][&key]["body_ref"]["location"],
        location
    );

    // the overlay (what tests and reviews see) has the whole body
    let (g, touched) = s.overlay_graph(&wi).await.unwrap();
    assert!(touched.contains(&key));
    let v = g.symbol(&key).unwrap().version.clone();
    assert_eq!(g.versions[&v].body.trim_end(), body.trim_end());
    s.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_object_store_choice_is_saved_with_its_secret_encrypted() {
    let (s, _dir, who) = setup("a7choice").await;
    // nothing chosen yet: the storage service's own disk
    let c = s.object_store().await.unwrap();
    assert_eq!(
        (c["store"].as_str(), c["has_secret"].as_bool()),
        (Some("local"), Some(false))
    );

    // only the system admin, signed in as a person, chooses
    s.register_user("bob", "pw-bob-12345", "Bob").await.unwrap();
    let (bt, _) = s.login("bob", "pw-bob-12345").await.unwrap();
    let bob = s.authenticate(&bt).await.unwrap();
    assert!(!bob.is_admin);
    assert!(s
        .object_store_draft(&bob, &json!({"store": "seaweedfs"}))
        .await
        .is_err());

    // what a person may enter
    for bad in [
        json!({"store": "tape"}),
        json!({"store": "s3", "url": "ftp://x", "bucket": "b", "access_key": "a", "secret_key": "s"}),
        json!({"store": "s3", "url": "https://s3.example", "bucket": "", "access_key": "a", "secret_key": "s"}),
        json!({"store": "s3", "url": "https://s3.example", "bucket": "b", "access_key": "a"}),
    ] {
        assert!(s.object_store_draft(&who, &bad).await.is_err(), "{bad}");
    }
    let input = json!({"store": "s3", "url": "https://s3.example", "bucket": "acme-kodehub",
                       "region": "eu-west-1", "access_key": "AKIAEXAMPLE", "secret_key": "s3-very-secret"});
    let draft = s.object_store_draft(&who, &input).await.unwrap();
    assert!(s.save_object_store(&bob, &draft).await.is_err());
    let saved = s.save_object_store(&who, &draft).await.unwrap();
    assert_eq!(saved["has_secret"], true);
    assert!(!saved.to_string().contains("s3-very-secret"));

    // in the graph the secret is ciphertext; the API's view has no secret at all
    let rows = s
        .aql(
            "FOR x IN settings FILTER x.key == 'object_store' RETURN x",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(
        !rows[0].to_string().contains("s3-very-secret"),
        "{}",
        rows[0]
    );
    assert!(rows[0]["value"]["secret"]["ciphertext"].is_string());
    let public = s.object_store().await.unwrap();
    assert_eq!(public["bucket"], "acme-kodehub");
    assert!(public.get("secret").is_none() && public.get("secret_key").is_none());
    // it is not one of the layered settings anyone can list
    let app = s.scope_settings("app").await.unwrap();
    assert!(!app.contains_key("object_store"));

    // the storage service gets the secret back in clear
    let choice = s.object_store_choice().await.unwrap();
    assert_eq!(choice.secret_key, "s3-very-secret");
    assert_eq!(choice.fingerprint(), draft.fingerprint());

    // the same access key without a secret keeps the stored one; a new key needs its secret
    let mut again = input.clone();
    again.as_object_mut().unwrap().remove("secret_key");
    again["region"] = json!("us-east-2");
    let kept = s.object_store_draft(&who, &again).await.unwrap();
    assert_eq!(
        (kept.secret_key.as_str(), kept.region.as_str()),
        ("s3-very-secret", "us-east-2")
    );
    again["access_key"] = json!("AKIAOTHER");
    assert!(s.object_store_draft(&who, &again).await.is_err());

    // choosing the hub's own disk forgets the bucket and its secret
    let local = s
        .object_store_draft(&who, &json!({"store": "local"}))
        .await
        .unwrap();
    s.save_object_store(&who, &local).await.unwrap();
    let rows = s
        .aql(
            "FOR x IN settings FILTER x.key == 'object_store' RETURN x.value",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(rows[0]["store"], "local");
    assert!(rows[0]["secret"].is_null() && rows[0]["access_key"].is_null());
    // a hub without a storage service has nothing to bring in line
    assert!(!s.sync_object_store().await.unwrap());
    s.drop_db().await.unwrap();
}

/// Build spec P-1: the default test images follow the `core-worker-` names, in projects
/// created before the rename too.
#[tokio::test]
async fn default_test_images_are_named_core_worker() {
    let (s, _dir, _who) = setup("p1images").await;
    let types = s.test_container_types().await.unwrap();
    assert!(types.len() >= 3);
    for t in &types {
        let image = t["image"].as_str().unwrap();
        assert_eq!(
            image,
            format!("kodehub/core-worker-{}:dev", t["name"].as_str().unwrap())
        );
    }
    // a default written under the old name is brought up to date; a customised one is kept
    s.aql(
        "FOR t IN container_images FILTER t.name == 'rust' UPDATE t WITH {image: 'kodehub/test-rust:dev'} IN container_images",
        json!({}),
    )
    .await
    .unwrap();
    s.aql(
        "FOR t IN container_images FILTER t.name == 'python' UPDATE t WITH {image: 'registry.example/mine:1', source: 'test_author'} IN container_images",
        json!({}),
    )
    .await
    .unwrap();
    let types = s.test_container_types().await.unwrap();
    let image = |n: &str| {
        types.iter().find(|t| t["name"] == n).unwrap()["image"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(image("rust"), "kodehub/core-worker-rust:dev");
    assert_eq!(image("python"), "registry.example/mine:1");
    s.drop_db().await.unwrap();
}
