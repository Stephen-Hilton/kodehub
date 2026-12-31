//! A repository brought in by a person's own agent, and given back (D-194, D-195): connect in
//! the browser, read a local folder through `kodehub mcp`, make the project, write its files
//! out again as the same Git tree; then a change and a new function in their places.
mod common;

use std::path::Path;

use common::*;
use kodehub_cli::mcp::{handle, McpOptions};
use kodehub_cli::Client;
use kodehub_core::model::{Kind, Language};
use kodehub_store::proposals::ProposeVersion;
use kodehub_store::queue::NewWorkItem;
use serde_json::{json, Value};

fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// The Git tree of a folder: equal when every path, mode and byte is.
fn tree_of(dir: &Path) -> String {
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["add", "-A", "-f"]);
    git(dir, &["write-tree"])
}

async fn tool(c: &Client, local: bool, name: &str, args: Value) -> Result<Value, String> {
    let opts = McpOptions {
        read_only: false,
        allow: None,
        work_item: None,
        workdir: None,
        local,
    };
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": {"name": name, "arguments": args}});
    let r = handle(c, &opts, &msg).await.unwrap();
    let text = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    if r["result"]["isError"] == true {
        return Err(text);
    }
    Ok(serde_json::from_str(&text).unwrap())
}

#[tokio::test]
async fn an_agent_brings_a_folder_in_and_the_same_repository_comes_out() {
    let t = TestServer::start_behind_gateway("srcimp").await;

    // connect: the person signs in on the hub's page, here by posting its form
    let page = t.url.clone();
    let got = kodehub_cli::connect::sign_in(&t.url, "Claude Code on desk", move |url| {
        let q = reqwest::Url::parse(url).unwrap();
        let mut form: Vec<(String, String)> = q
            .query_pairs()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        for (k, v) in [
            ("username", "tester"),
            ("password", "password123"),
            ("approve", "yes"),
        ] {
            form.push((k.into(), v.into()));
        }
        tokio::spawn(async move {
            // the redirect is followed to the CLI's own address, as a browser does
            let r = reqwest::Client::new()
                .post(format!("{page}/oauth/authorize"))
                .form(&form)
                .send()
                .await
                .unwrap();
            assert!(r.text().await.unwrap().contains("Connected to Kodehub"));
        });
    })
    .await
    .unwrap();
    assert_eq!(got["user"], "tester");
    assert!(got["refresh_token"].is_null());
    let agent = Client::new(&t.url).with_token(got["access_token"].as_str().map(str::to_string));

    let src = tempfile::tempdir().unwrap();
    let w = |p: &str, s: &[u8]| {
        let p = src.path().join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    };
    w("README.md", b"# Disks\n\nLists disks.  \n\n");
    w("LICENSE", b"MIT\n");
    w(".gitignore", b"target\n");
    w(
        "Cargo.toml",
        b"[package]\nname = \"disks\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    w("Cargo.lock", b"version = 4\n");
    w("icons/a.png", &[0x89, 0x50, 0, 0xff, 1]);
    w("empty", b"");
    w("web/app.js", b"export const a = 1;\r\n");
    w("run.sh", b"#!/bin/sh\ncargo test\n");
    w(
        "tools/x.py",
        b"import os\nN = 2\n\n\ndef twice(a: int) -> int:\n    # double\n    return a * N\n",
    );
    w(
        "src/lib.rs",
        b"//! Disks.\nmod part;\npub use part::size;\n",
    );
    w(
        "src/part.rs",
        b"//! Partitions.\nuse std::fmt;\n\npub const SEC: u64 = 512;\n\n/// Bytes.\n#[inline]\npub(crate) fn raw(n: u64) -> u64 { n * SEC }\n\n/// How large.\npub fn size(\n    n: u64, // sectors\n) -> u64 {\n    raw(n)\n}\n\npub struct P;\nimpl fmt::Display for P {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        write!(f, \"p\")\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn counts() {\n        assert_eq!(size(2), 1024);\n    }\n}\n",
    );
    std::os::unix::fs::symlink("README.md", src.path().join("READ")).unwrap();
    std::fs::set_permissions(
        src.path().join("run.sh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let want = tree_of(src.path());
    w(".env", b"SECRET=1\n");

    // the hub's own MCP service cannot see the folder, and says what to do
    let path = src.path().to_str().unwrap();
    let e = tool(&agent, false, "read_repository", json!({"path": path})).await;
    assert!(e.unwrap_err().contains("kodehub connect"));
    let e = tool(&agent, false, "write_source", json!({"path": path})).await;
    assert!(e.unwrap_err().contains("kodehub connect"));

    let r = tool(&agent, true, "read_repository", json!({"path": path}))
        .await
        .unwrap();
    assert_eq!(r["left_out"][0]["path"], ".env", "{r}");
    assert_eq!(r["files"], 13);
    let made = json!({"id": r["id"], "name": "Disks"});
    let v = tool(&agent, true, "create_project_from_repository", made)
        .await
        .unwrap();
    assert_eq!(v["owner"], "users/tester", "it is the person's project");
    let id = v["id"].as_str().unwrap().to_string();
    let list = tool(&agent, true, "list_projects", json!({}))
        .await
        .unwrap();
    let one = list
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(id))
        .unwrap();
    assert_eq!(one["description"], "Lists disks.");

    // the files come out as the same Git tree
    let out = tempfile::tempdir().unwrap();
    let to = |d: &str| out.path().join(d);
    let write = |d: &str| json!({"path": to(d), "project": id});
    let r = tool(&agent, true, "write_source", write("a"))
        .await
        .unwrap();
    assert_eq!(r["changed"], json!([]));
    assert_eq!(tree_of(&to("a")), want);
    let e = tool(&agent, true, "write_source", write("a")).await;
    assert!(e.unwrap_err().contains("not empty"));
    // so does the download of the release
    let (_, dl) = t
        .req_as(
            Some(&t.session),
            "GET",
            &format!("/api/releases/current/source?check=true&project={id}"),
            None,
        )
        .await;
    assert_eq!((&dl["files"], &dl["problems"]), (&json!(13), &json!([])));

    // a changed body, a new function, a new test and a new file, accepted as one change
    let s = t.store.for_project(&id);
    let wi = s
        .enqueue(&NewWorkItem {
            project: id.clone(),
            agent_type: "coding".into(),
            kind: "change".into(),
            ..Default::default()
        })
        .await
        .unwrap()["_key"]
        .as_str()
        .unwrap()
        .to_string();
    let reqs = s
        .aql("FOR r IN @@requirements LIMIT 1 RETURN r._key", json!({}))
        .await
        .unwrap();
    let req = vec![reqs[0].as_str().unwrap().to_string()];
    s.open_proposal(&wi, "c", "c", &req, "users/tester")
        .await
        .unwrap();
    let size = s
        .aql(
            "FOR c IN @@code FILTER c.display_name == 'part::size'
               FOR k IN @@components FILTER CONTAINS(k._key, 'part') RETURN [c._key, k._key]",
            json!({}),
        )
        .await
        .unwrap()[0]
        .clone();
    let pv = |symbol: Option<&str>, name: &str, kind, language, signature: &str, body: &str| {
        ProposeVersion {
            symbol: symbol.map(str::to_string),
            display_name: Some(name.into()),
            kind: Some(kind),
            language: Some(language),
            visibility: None,
            signature: signature.into(),
            body: body.into(),
            attributes: None,
            component: size[1].as_str().map(str::to_string),
            member_of: None,
            verifies: vec![],
            tests_for: vec![],
            description: None,
            by: None,
        }
    };
    for v in [
        pv(
            size[0].as_str(),
            "part::size",
            Kind::Function,
            Language::Rust,
            "( n: u64, ) -> u64",
            "let r = raw(n);\nr",
        ),
        pv(
            None,
            "part::half",
            Kind::Function,
            Language::Rust,
            "(n: u64) -> u64",
            "size(n) / 2",
        ),
        pv(
            None,
            "docs/new.md",
            Kind::Module,
            Language::Text,
            "",
            "# New",
        ),
    ] {
        s.propose_version(&wi, &v).await.unwrap();
    }
    s.patch_proposal(&wi, json!({"import": true}))
        .await
        .unwrap();
    s.accept_import(&wi, "users/tester").await.unwrap();
    let r = tool(&agent, true, "write_source", write("b"))
        .await
        .unwrap();
    assert_eq!(r["changed"], json!(["docs/new.md", "src/part.rs"]));
    let part = std::fs::read_to_string(to("b").join("src/part.rs")).unwrap();
    let was = std::fs::read_to_string(to("a").join("src/part.rs")).unwrap();
    assert_eq!(
        part,
        was.replace("{\n    raw(n)\n}", "{\n    let r = raw(n);\n    r\n}")
            + "\npub fn half(n: u64) -> u64 {\n    size(n) / 2\n}\n"
    );
    assert_eq!(
        std::fs::read(to("b").join("docs/new.md")).unwrap(),
        b"# New\n"
    );

    // a token for one project makes no other; neither does the general route open to agents
    let (_, a) = t
        .req_as(Some(&t.session), "GET", "/api/agent-users", None)
        .await;
    let body =
        json!({"agent": a[0]["key"], "name": "one", "permission": "write", "projects": [id]});
    let (_, one) = t
        .req_as(Some(&t.session), "POST", "/api/tokens", Some(body))
        .await;
    let narrow = Client::new(&t.url).with_token(one["token"].as_str().map(str::to_string));
    let e = tool(&narrow, true, "read_repository", json!({"path": path})).await;
    assert!(e.unwrap_err().contains("all their projects"));
    assert!(agent
        .call("POST", "/api/projects", Some(&json!({"name": "x"})))
        .await
        .is_err());
}
