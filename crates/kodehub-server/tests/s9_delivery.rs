//! Build step S9, criterion 8 (build spec F-6, F-7): a release and its artifacts can be
//! downloaded; deploying to a target the customer names happens only with a credential the
//! customer stored, which is kept encrypted, never logged, never written to the graph in
//! plain text, and handed to the deploy container only for its run.
mod common;

use std::collections::BTreeMap;
use std::io::Read;
use std::sync::{Arc, Mutex};

use common::*;
use serde_json::{json, Value};

const SECRET: &str = "deploy-credential-7f3a9c-do-not-leak";

fn untar(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut ar = tar::Archive::new(std::io::Cursor::new(bytes));
    for e in ar.entries().unwrap() {
        let mut e = e.unwrap();
        let path = e.path().unwrap().to_string_lossy().to_string();
        let mut data = Vec::new();
        e.read_to_end(&mut data).unwrap();
        out.insert(path, data);
    }
    out
}

async fn download(t: &TestServer, token: Option<&str>, release: &str) -> (u16, Vec<u8>, String) {
    let mut r = reqwest::Client::new().get(format!("{}/api/releases/{release}/download", t.url));
    if let Some(tok) = token {
        r = r.bearer_auth(tok);
    }
    let resp = r.send().await.unwrap();
    let status = resp.status().as_u16();
    let disposition = resp
        .headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    (status, resp.bytes().await.unwrap().to_vec(), disposition)
}

/// What the customer's own server received.
#[derive(Default, Clone)]
struct Target(Arc<Mutex<Vec<Delivery>>>);

/// The Authorization header, the release label and the body of one delivery.
type Delivery = (String, String, Vec<u8>);

async fn customer_target() -> (String, Target) {
    let seen = Target::default();
    let s2 = seen.clone();
    let app = axum::Router::new()
        .route(
            "/releases",
            axum::routing::put(
                |axum::extract::State(t): axum::extract::State<Target>,
                 headers: axum::http::HeaderMap,
                 body: axum::body::Bytes| async move {
                    let h = |k: &str| {
                        headers
                            .get(k)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string()
                    };
                    let auth = h("authorization");
                    if auth != format!("Bearer {SECRET}") {
                        return axum::http::StatusCode::UNAUTHORIZED;
                    }
                    t.0.lock()
                        .unwrap()
                        .push((auth, h("x-kodehub-release"), body.to_vec()));
                    axum::http::StatusCode::OK
                },
            ),
        )
        .layer(axum::extract::DefaultBodyLimit::max(256 * 1024 * 1024))
        .with_state(s2);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/releases", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_release_is_downloaded_and_deployed_to_a_customer_target_only_with_their_credential() {
    let t = TestServer::start_with("s9delivery", |st, _| st.dispatch = false).await;
    let pid = t.store.project_id().unwrap();
    t.ok("POST", "/api/seed", Some(json!({"path": seed_path()})))
        .await;
    let releases = t.ok("GET", "/api/releases", None).await;
    let rel = releases
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["current"] == true)
        .unwrap_or(&releases[0])
        .clone();
    let rkey = rel["_key"].as_str().unwrap().to_string();

    // a built artifact of this release, kept in object storage by its closure hash
    let storage = t.store.object_storage();
    let artifact_key = format!("projects/{pid}/artifacts/closure-abc123.tar");
    storage
        .put(
            kodehub_storage::BUCKET,
            &artifact_key,
            b"the built artifact".to_vec(),
        )
        .await
        .unwrap();
    {
        let store = t.store.clone();
        let (rkey, akey) = (rkey.clone(), artifact_key.clone());
        kodehub_store::with_project(pid.clone(), async move {
            let tree = store.tree(Some(&rkey)).await.unwrap();
            let version = tree
                .version_of
                .values()
                .find(|v| v.starts_with("code_versions/"))
                .expect("the seed has code")
                .clone();
            store
                .record_build(
                    "abc123",
                    "rust-test",
                    json!({"status": "ok", "storage_key": akey, "path": akey}),
                    &[version],
                    None,
                )
                .await
                .unwrap();
        })
        .await;
    }

    // ---- F-6: everything is handed back, to download
    let (s, bytes, disposition) = download(&t, Some(&t.session), &rkey).await;
    assert_eq!(s, 200);
    assert!(
        disposition.contains("attachment") && disposition.contains(".tar"),
        "{disposition}"
    );
    let files = untar(&bytes);
    let root = files
        .keys()
        .next()
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let manifest: Value = serde_json::from_slice(&files[&format!("{root}/manifest.json")]).unwrap();
    let release_doc: Value =
        serde_json::from_slice(&files[&format!("{root}/release.json")]).unwrap();
    assert_eq!(release_doc["_key"], json!(rkey));
    assert_eq!(manifest["release"]["label"], rel["label"]);
    assert_eq!(manifest["release"]["root_hash"], rel["root_hash"]);
    let sources = manifest["source"].as_array().unwrap();
    assert!(sources.len() > 3, "{manifest}");
    for f in sources {
        let path = format!("{root}/source/{}", f["path"].as_str().unwrap());
        assert!(
            files.contains_key(&path),
            "{path} is in the manifest and not in the archive"
        );
    }
    assert!(
        files
            .keys()
            .any(|k| k.ends_with(".rs") || k.ends_with(".py")),
        "{:?}",
        files.keys()
    );
    let artifacts = manifest["artifacts"].as_array().unwrap();
    let a = artifacts
        .iter()
        .find(|a| a["closure_hash"] == "abc123")
        .expect("the artifact is listed");
    assert_eq!(a["included"], true);
    assert_eq!(
        files[&format!("{root}/{}", a["file"].as_str().unwrap())],
        b"the built artifact"
    );
    // the same contents, without the bytes
    let contents = t
        .ok("GET", &format!("/api/releases/{rkey}/contents"), None)
        .await;
    assert_eq!(contents["manifest"]["artifacts"], manifest["artifacts"]);
    assert_eq!(contents["bytes"], bytes.len());
    // by its label too, with a token that reads the project (the CLI); never without one
    let label = rel["label"].as_str().unwrap();
    let (s, by_label, _) = download(&t, Some(&t.pat), label).await;
    assert_eq!(s, 200);
    assert_eq!(untar(&by_label).len(), files.len());
    let (s, _, _) = download(&t, None, &rkey).await;
    assert_eq!(s, 401);
    let (s, _, _) = download(&t, Some(&t.session), "no-such-release").await;
    assert_eq!(s, 404);

    // ---- F-7: deploy to a target the customer names
    let envs = t.ok("GET", "/api/environments", None).await;
    let lowest = envs[0]["name"].as_str().unwrap().to_string();
    let deployer = envs[0]["deployers"][0].clone();
    assert_eq!(deployer["kind"], "k8s_namespace", "{deployer}");
    let dkey = format!("{lowest}-default");
    let (url, seen) = customer_target().await;
    // set by a person who administers the project; an address holds no credential
    let (s, _) = t
        .req(
            "PUT",
            &format!("/api/deployers/{dkey}"),
            Some(json!({"kind": "customer_target", "address": url})),
        )
        .await;
    assert_eq!(s, 403, "an agent does not choose where releases go");
    for bad in [
        json!({"kind": "customer_target"}),
        json!({"kind": "customer_target", "address": "ftp://server/releases"}),
        json!({"kind": "customer_target", "address": format!("https://deploy:{SECRET}@server/releases")}),
        json!({"kind": "ssh", "address": url}),
    ] {
        let (s, v) = t
            .ui("PUT", &format!("/api/deployers/{dkey}"), Some(bad.clone()))
            .await;
        assert_eq!(s, 400, "{bad}: {v}");
    }
    let d = t
        .uok(
            "PUT",
            &format!("/api/deployers/{dkey}"),
            Some(json!({"kind": "customer_target", "address": url})),
        )
        .await;
    assert_eq!(d["kind"], "customer_target");
    assert_eq!(d["address"], json!(url));

    // without a stored credential: it does not happen
    let out = t
        .uok(
            "POST",
            "/api/deployments",
            Some(json!({"release": rkey, "environment": lowest})),
        )
        .await;
    assert_eq!(out["deployed"], false, "{out}");
    assert!(
        out["deployer"]["error"]
            .as_str()
            .unwrap()
            .contains("only with a credential"),
        "{out}"
    );
    assert_eq!(out["deployment"]["state"], "failed");
    assert!(seen.0.lock().unwrap().is_empty(), "nothing was sent");

    // the customer stores the credential for that target: on the project, encrypted
    let provider = format!("deploy:{dkey}");
    let (s, v) = t
        .ui("POST", "/api/credentials",
            Some(json!({"scope": "user:tester", "provider": provider, "kind": "deploy_key", "secret": SECRET})))
        .await;
    assert_eq!(s, 400, "a deploy key belongs to a project: {v}");
    let (s, _) = t
        .req("POST", "/api/credentials",
             Some(json!({"scope": format!("project:{pid}"), "provider": provider, "kind": "deploy_key", "secret": SECRET})))
        .await;
    assert!(s == 400 || s == 403, "an agent stores no credentials: {s}");
    let stored = t
        .uok("POST", "/api/credentials",
             Some(json!({"scope": format!("project:{pid}"), "provider": provider, "kind": "deploy_key",
                         "secret": SECRET, "label": "our release server"})))
        .await;
    assert!(
        !stored.to_string().contains(SECRET),
        "shown never: {stored}"
    );

    // now the deployment runs: the deploy container delivers the release with the credential
    let out = t
        .uok(
            "POST",
            "/api/deployments",
            Some(json!({"release": rkey, "environment": lowest})),
        )
        .await;
    assert_eq!(out["deployed"], true, "{out}");
    let got = seen.0.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, format!("Bearer {SECRET}"));
    assert_eq!(got[0].1, label);
    let delivered = untar(&got[0].2);
    assert_eq!(
        delivered.keys().collect::<Vec<_>>(),
        files.keys().collect::<Vec<_>>(),
        "the same archive as the download"
    );

    // the credential is nowhere but in the encrypted secret: not in the graph, the deploy
    // logs, the audit trail, the API's answers, or the job's files (which are gone)
    let graph = t.store.export_project(&pid).await.unwrap().to_string();
    assert!(
        !graph.contains(SECRET),
        "the credential is in the project's graph"
    );
    let everything = t
        .store
        .db
        .aql_raw(
            "FOR c IN ['secrets', 'audit_log', 'deploy_logs', 'deployments', 'deployers', 'work_items', 'notifications', 'settings', 'ops_actions']
               FOR d IN COLLECTION(c) RETURN d",
            json!({}),
        )
        .await;
    let everything = match everything {
        Ok(rows) => json!(rows).to_string(),
        // COLLECTION() is not available everywhere: read each collection by name
        Err(_) => {
            let mut all = String::new();
            for c in [
                "secrets",
                "audit_log",
                "deploy_logs",
                "deployments",
                "deployers",
                "work_items",
                "notifications",
                "settings",
                "ops_actions",
            ] {
                let rows = t
                    .store
                    .db
                    .aql_raw(&format!("FOR d IN {c} RETURN d"), json!({}))
                    .await
                    .unwrap();
                all.push_str(&json!(rows).to_string());
            }
            all
        }
    };
    assert!(
        everything.contains("ciphertext"),
        "the secret is stored, encrypted"
    );
    assert!(
        !everything.contains(SECRET),
        "the credential is stored in plain text somewhere"
    );
    for path in [
        "/api/deployments",
        &format!("/api/credentials?scope=project:{pid}"),
        "/api/audit?limit=500",
        "/api/environments",
        &format!(
            "/api/deployments/{}",
            out["deployment"]["_key"].as_str().unwrap()
        ),
    ] {
        let v = t.uok("GET", path, None).await;
        assert!(!v.to_string().contains(SECRET), "{path}");
    }
    assert!(!out.to_string().contains(SECRET));
    let left = storage
        .list(kodehub_storage::BUCKET, &format!("projects/{pid}/jobs/"))
        .await
        .unwrap();
    assert!(
        left.is_empty(),
        "the deploy job's files are removed: {left:?}"
    );

    // the deploy container itself: the credential comes in its environment only, and it
    // prints and writes none of it, whether the target accepts or not
    let home = t.state.runner.home.clone();
    for (address, ok) in [
        (url.clone(), true),
        ("http://127.0.0.1:9/releases".to_string(), false),
    ] {
        storage
            .put(kodehub_storage::BUCKET, "jobs/d/release.tar", bytes.clone())
            .await
            .unwrap();
        storage
            .put(kodehub_storage::BUCKET, "jobs/d/input.json",
                 serde_json::to_vec(&json!({"archive_key": "jobs/d/release.tar", "address": address,
                                            "file_name": "release.tar", "release": {"label": label}})).unwrap())
            .await
            .unwrap();
        let run = std::process::Command::new(repo().join("target/debug/kodehub-worker"))
            .args([
                "deploy",
                "--input",
                "jobs/d/input.json",
                "--output",
                "jobs/d/output.json",
            ])
            .env("KODEHUB_HOME", &home)
            .env_remove("KODEHUB_STORAGE_URL")
            .env("KODEHUB_DEPLOY_CREDENTIAL", SECRET)
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(run.status.success(), ok, "{address}: {said}");
        assert!(
            !said.contains(SECRET),
            "the deploy container logged the credential: {said}"
        );
        let output = storage
            .get(kodehub_storage::BUCKET, "jobs/d/output.json")
            .await
            .unwrap()
            .unwrap();
        let output = String::from_utf8_lossy(&output).to_string();
        assert!(!output.contains(SECRET), "{output}");
        assert_eq!(serde_json::from_str::<Value>(&output).unwrap()["ok"], ok);
    }
    // and with no credential in its environment it delivers nothing
    let before = seen.0.lock().unwrap().len();
    let run = std::process::Command::new(repo().join("target/debug/kodehub-worker"))
        .args([
            "deploy",
            "--input",
            "jobs/d/input.json",
            "--output",
            "jobs/d/output.json",
        ])
        .env("KODEHUB_HOME", &home)
        .env_remove("KODEHUB_STORAGE_URL")
        .env_remove("KODEHUB_DEPLOY_CREDENTIAL")
        .output()
        .unwrap();
    assert!(!run.status.success());
    assert_eq!(seen.0.lock().unwrap().len(), before);

    // the credential removed: deploying there stops again
    let creds = t
        .uok(
            "GET",
            &format!("/api/credentials?scope=project:{pid}"),
            None,
        )
        .await;
    let id = creds[0]["id"].as_str().unwrap();
    t.uok("DELETE", &format!("/api/credentials/{id}"), None)
        .await;
    let out = t
        .uok(
            "POST",
            "/api/deployments",
            Some(json!({"release": rkey, "environment": lowest})),
        )
        .await;
    assert_eq!(out["deployed"], false, "{out}");
    // and back in this cluster's own namespace it deploys as before, with no credential
    t.uok(
        "PUT",
        &format!("/api/deployers/{dkey}"),
        Some(json!({"kind": "k8s_namespace"})),
    )
    .await;
    let out = t
        .uok(
            "POST",
            "/api/deployments",
            Some(json!({"release": rkey, "environment": lowest})),
        )
        .await;
    assert_eq!(out["deployed"], true, "{out}");
    t.stop().await;
}
