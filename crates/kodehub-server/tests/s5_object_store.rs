//! Build spec A7 and H-3 over the API: the object store is chosen in settings and the storage
//! service follows without a redeploy; a large source body is kept there and read back
//! unchanged.
mod common;

use common::*;
use kodehub_storage::{LocalBackend, Mode, Storage, StorageClient, Upstream, UpstreamAuth, BUCKET};
use kodehub_store::version_content_from_doc;
use serde_json::json;

async fn serve_storage(s: Storage) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(l, kodehub_storage::server::router(s))
            .await
            .unwrap()
    });
    url
}

/// `core-storage` as deployed: its own disk, and the object store of the cluster next to it
/// (another storage service stands in for SeaweedFS; the real one is `make seaweed-check`).
async fn core_storage(disk: &std::path::Path, cluster_url: &str) -> String {
    serve_storage(
        Storage::new(
            Mode::Local,
            Some(LocalBackend { root: disk.into() }),
            Some(
                Upstream::new(
                    cluster_url,
                    "kodehub-objects",
                    UpstreamAuth::Bearer("cluster-secret".into()),
                )
                .unwrap(),
            ),
            Some("storage-token".into()),
        )
        .unwrap(),
    )
    .await
}

#[tokio::test]
async fn the_object_store_is_chosen_in_settings_and_takes_effect_at_once() {
    let t = TestServer::start("a7store").await;
    let (cluster_dir, disk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let cluster = serve_storage(
        Storage::new(
            Mode::Local,
            Some(LocalBackend {
                root: cluster_dir.path().into(),
            }),
            None,
            Some("cluster-secret".into()),
        )
        .unwrap(),
    )
    .await;
    let storage_url = core_storage(disk.path(), &cluster).await;
    t.store.set_object_storage(StorageClient::new(
        &storage_url,
        Some("storage-token".into()),
    ));

    // anyone signed in can see where objects are kept; nothing is chosen yet
    let v = t.ok("GET", "/api/object-store", None).await;
    assert_eq!(v["chosen"]["store"], "local");
    assert_eq!(
        (v["live"]["store"].as_str(), v["live"]["mode"].as_str()),
        (Some("deployed"), Some("local"))
    );
    assert_eq!(v["live"]["choices"]["seaweedfs"], true);
    let (s, _) = t.req_as(None, "GET", "/api/object-store", None).await;
    assert_eq!(s, 401);

    // only the system admin, in the app, chooses: not an agent, not another person
    let (s, _) = t
        .req(
            "PUT",
            "/api/object-store",
            Some(json!({"store": "seaweedfs"})),
        )
        .await;
    assert_eq!(s, 403);
    let (_, reg) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(json!({"username": "bob", "password": "password123"})),
        )
        .await;
    let bob = reg["token"].as_str().unwrap().to_string();
    let (s, v) = t
        .req_as(
            Some(&bob),
            "PUT",
            "/api/object-store",
            Some(json!({"store": "seaweedfs"})),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("system admin"), "{v}");
    assert_eq!(
        t.ok("GET", "/api/object-store", None).await["live"]["mode"],
        "local"
    );

    // large source bodies leave the graph above 4 KiB in this test
    t.uok(
        "PUT",
        "/api/scopes/app/settings/source_inline_max_bytes",
        Some(json!({"value": 4096})),
    )
    .await;
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let project = t.store.project_id().unwrap();
    let write_large = |tag: &'static str| {
        let store = t.store.clone();
        async move {
            let node = store.symbol_id("hash_password").await.unwrap();
            let v0 = store.version_in(&node, None).await.unwrap().unwrap();
            let mut c = version_content_from_doc(&store.get_node(&v0).await.unwrap()).unwrap();
            c.body = format!(
                "{}\n    password.len() as u64\n",
                format!("    // {tag}\n").repeat(800)
            );
            let out = store
                .write_version("hash_password", &c, "test")
                .await
                .unwrap();
            (out.version, c.normalized().body)
        }
    };

    // on the service's own disk first
    let (v1, body1) = write_large("on the disk").await;
    let raw = t
        .store
        .aql(
            "RETURN DOCUMENT(@id)",
            json!({"id": format!("code_versions/{v1}")}),
        )
        .await
        .unwrap()[0]
        .clone();
    assert_eq!(raw["body"], "");
    let loc1 = raw["body_ref"]["location"].as_str().unwrap().to_string();
    assert!(loc1.starts_with(&format!("{BUCKET}/projects/{project}/sources/")));
    assert_eq!(
        std::fs::read_to_string(disk.path().join(&loc1)).unwrap(),
        body1
    );

    // the admin chooses the object store in the cluster: the running service switches
    let v = t
        .uok(
            "PUT",
            "/api/object-store",
            Some(json!({"store": "seaweedfs"})),
        )
        .await;
    assert_eq!(v["chosen"]["store"], "seaweedfs");
    assert_eq!(
        (v["live"]["store"].as_str(), v["live"]["mode"].as_str()),
        (Some("seaweedfs"), Some("cloud"))
    );
    let (v2, body2) = write_large("in the cluster store").await;
    let raw = t
        .store
        .aql(
            "RETURN DOCUMENT(@id)",
            json!({"id": format!("code_versions/{v2}")}),
        )
        .await
        .unwrap()[0]
        .clone();
    let loc2 = raw["body_ref"]["location"].as_str().unwrap().to_string();
    assert!(
        !disk.path().join(&loc2).exists(),
        "not on the service's disk any more"
    );
    assert_eq!(
        std::fs::read_to_string(cluster_dir.path().join("kodehub-objects").join(&loc2)).unwrap(),
        body2
    );

    // reads through the API return both bodies unchanged, wherever they are kept
    for (v, body) in [(&v1, &body1), (&v2, &body2)] {
        let got = t.ok("GET", &format!("/api/versions/{v}"), None).await;
        assert_eq!(got["body"].as_str().unwrap(), body.as_str());
    }
    let detail = t.ok("GET", "/api/symbols/hash_password", None).await;
    assert!(detail.to_string().contains("in the cluster store"));

    // a bucket that cannot be reached is refused; the choice and the service stay as they were
    let (s, v) = t
        .ui(
            "PUT",
            "/api/object-store",
            Some(
                json!({"store": "s3", "url": "http://127.0.0.1:9", "bucket": "acme",
                        "access_key": "AKIAEXAMPLE", "secret_key": "s3-very-secret"}),
            ),
        )
        .await;
    assert_eq!(s, 400, "{v}");
    assert!(!v.to_string().contains("s3-very-secret"));
    let now = t.ok("GET", "/api/object-store", None).await;
    assert_eq!(
        (
            now["chosen"]["store"].as_str(),
            now["live"]["store"].as_str()
        ),
        (Some("seaweedfs"), Some("seaweedfs"))
    );
    let (s, _) = t
        .ui("PUT", "/api/object-store", Some(json!({"store": "tape"})))
        .await;
    assert_eq!(s, 400);

    // the storage service restarts (as deployed, on its disk): the hub brings it back in line
    let restarted = core_storage(disk.path(), &cluster).await;
    t.store
        .set_object_storage(StorageClient::new(&restarted, Some("storage-token".into())));
    assert_eq!(
        t.ok("GET", "/api/object-store", None).await["live"]["store"],
        "deployed"
    );
    assert!(t.store.sync_object_store().await.unwrap());
    assert_eq!(
        t.ok("GET", "/api/object-store", None).await["live"]["store"],
        "seaweedfs"
    );
    assert!(
        !t.store.sync_object_store().await.unwrap(),
        "nothing to do the second time"
    );

    // the choice is audited, and never holds a secret
    let audit = t.uok("GET", "/api/audit", None).await;
    assert!(audit
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["action"] == "PUT /api/object-store" && a["status"] == 200));
    t.stop().await;
}

/// The cluster smoke test removes the user and project it creates (plan S5, criterion 9): a
/// person can delete their project and then their own account, and nothing of theirs is left.
#[tokio::test]
async fn a_person_can_delete_their_project_and_their_account() {
    let t = TestServer::start("s5delete").await;
    let count = |coll: &'static str, filter: &'static str, v: String| {
        let store = t.store.clone();
        async move {
            store
                .aql(
                    &format!("RETURN COUNT(FOR x IN {coll} FILTER {filter} RETURN 1)"),
                    json!({"v": v}),
                )
                .await
                .unwrap()[0]
                .as_u64()
                .unwrap()
        }
    };
    let hub_members = || {
        let store = t.store.clone();
        async move {
            store
                .aql("FOR h IN hubs FILTER h.kind == 'users' AND h.name == 'users' RETURN h.member_count", json!({}))
                .await
                .unwrap()[0]
                .as_u64()
                .unwrap()
        }
    };
    let before_users = hub_members().await;
    let (_, reg) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(json!({"username": "smoke1", "password": "password123"})),
        )
        .await;
    let tok = reg["token"].as_str().unwrap().to_string();
    assert_eq!(hub_members().await, before_users + 1);
    let (s, p) = t
        .req_as(
            Some(&tok),
            "POST",
            "/api/projects",
            Some(json!({"name": "smoke"})),
        )
        .await;
    assert_eq!(s, 200, "{p}");
    let project = p["id"].as_str().unwrap().to_string();
    // an agent user with a token, a setting of their own
    let (_, agent) = t
        .req_as(
            Some(&tok),
            "POST",
            "/api/agent-users",
            Some(json!({"name": "bot"})),
        )
        .await;
    let (s, _) = t
        .req_as(
            Some(&tok),
            "POST",
            "/api/tokens",
            Some(json!({"agent": agent["key"], "name": "x", "permission": "read"})),
        )
        .await;
    assert_eq!(s, 200);
    let (s, _) = t
        .req_as(
            Some(&tok),
            "PUT",
            "/api/scopes/user:smoke1/settings/retry_limit",
            Some(json!({"value": 5})),
        )
        .await;
    assert_eq!(s, 200);

    // while the account owns a project it stays
    let (s, v) = t.req_as(Some(&tok), "DELETE", "/api/me", None).await;
    assert_eq!(s, 409, "{v}");
    // an agent cannot delete anyone; the system admin's account stays
    let (s, _) = t.req("DELETE", "/api/me", None).await;
    assert_eq!(s, 403);
    let (s, v) = t.ui("DELETE", "/api/me", None).await;
    assert_eq!(s, 409, "{v}");

    let (s, v) = t
        .req_as(
            Some(&tok),
            "DELETE",
            &format!("/api/projects/{project}"),
            None,
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = t.req_as(Some(&tok), "DELETE", "/api/me", None).await;
    assert_eq!(s, 200, "{v}");

    // nothing of theirs is left, and the session no longer works
    let (s, _) = t.req_as(Some(&tok), "GET", "/api/me", None).await;
    assert_eq!(s, 401);
    assert_eq!(count("users", "x._key == @v", "smoke1".into()).await, 0);
    assert_eq!(count("projects", "x._key == @v", project.clone()).await, 0);
    assert_eq!(
        count(
            "remote_agents",
            "x._key == @v",
            agent["key"].as_str().unwrap().into()
        )
        .await,
        0
    );
    assert_eq!(count("sessions", "x.user == @v", "smoke1".into()).await, 0);
    assert_eq!(
        count(
            "tokens",
            "x.user == @v",
            agent["key"].as_str().unwrap().into()
        )
        .await,
        0
    );
    assert_eq!(
        count("settings", "x.scope == @v", "user:smoke1".into()).await,
        0
    );
    assert_eq!(
        count("has_access", "x._from == @v", "users/smoke1".into()).await,
        0
    );
    assert_eq!(
        count("acts_for", "x._to == @v", "users/smoke1".into()).await,
        0
    );
    assert_eq!(
        hub_members().await,
        before_users,
        "the users hub counts its members"
    );
    // the name is free again, and the rest of the hub is untouched
    let me = t.uok("GET", "/api/me", None).await;
    assert_eq!(me["principal"]["user"], "tester");
    let (s, _) = t
        .req_as(
            None,
            "POST",
            "/api/auth/register",
            Some(json!({"username": "smoke1", "password": "password123"})),
        )
        .await;
    assert_eq!(s, 200);
    t.stop().await;
}
