//! What the Admin tab does (D-187): accounts, and defaults every project of an owner inherits.
mod common;

use common::*;
use serde_json::json;

#[tokio::test]
async fn an_admin_adds_and_blocks_accounts_and_nobody_else_does() {
    let t = TestServer::start("adminapi").await;
    // sign-up is closed; the admin still adds people
    t.uok(
        "PUT",
        "/api/scopes/app/settings/open_registration",
        Some(json!({"value": false})),
    )
    .await;
    let cara = json!({"username": "cara", "password": "password123", "display_name": "Cara"});
    let (s, _) = t
        .req_as(None, "POST", "/api/auth/register", Some(cara.clone()))
        .await;
    assert_eq!(s, 403);
    let made = t.uok("POST", "/api/users", Some(cara.clone())).await;
    assert_eq!(made["is_admin"], false, "{made}");
    assert!(made.get("password_hash").is_none() && made.get("token").is_none());

    let login = json!({"username": "cara", "password": "password123"});
    let (s, v) = t
        .req_as(None, "POST", "/api/auth/login", Some(login.clone()))
        .await;
    assert_eq!(s, 200, "{v}");
    let token = v["token"].as_str().unwrap().to_string();
    // a person who is not an admin, and an agent acting for the admin, may do none of it
    let dan = json!({"username": "dan", "password": "password123"});
    for (m, path, body) in [
        ("GET", "/api/users?all=true", None),
        ("POST", "/api/users", Some(dan)),
        (
            "PUT",
            "/api/users/cara/disabled",
            Some(json!({"disabled": true})),
        ),
    ] {
        let (s, v) = t.req_as(Some(&token), m, path, body.clone()).await;
        assert_eq!(s, 403, "{m} {path}: {v}");
        let (s, v) = t.req(m, path, body).await;
        assert_eq!(s, 403, "agent, {m} {path}: {v}");
    }

    t.uok(
        "PUT",
        "/api/users/cara/disabled",
        Some(json!({"disabled": true})),
    )
    .await;
    // her open session stops at once, and she cannot sign in
    assert_eq!(t.req_as(Some(&token), "GET", "/api/me", None).await.0, 401);
    let (s, _) = t
        .req_as(None, "POST", "/api/auth/login", Some(login.clone()))
        .await;
    assert_eq!(s, 401);
    let all = t.uok("GET", "/api/users?all=true", None).await;
    let row = |k: &str| {
        all.as_array()
            .unwrap()
            .iter()
            .find(|u| u["key"] == k)
            .cloned()
    };
    assert_eq!(row("cara").unwrap()["disabled"], true);
    let listed = t.uok("GET", "/api/users", None).await;
    assert!(!listed.to_string().contains("cara"), "{listed}");
    t.uok(
        "PUT",
        "/api/users/cara/disabled",
        Some(json!({"disabled": false})),
    )
    .await;
    let (s, _) = t.req_as(None, "POST", "/api/auth/login", Some(login)).await;
    assert_eq!(s, 200);

    let me = t.uok("GET", "/api/me", None).await["user"]["key"]
        .as_str()
        .unwrap()
        .to_string();
    let (s, v) = t
        .ui(
            "PUT",
            &format!("/api/users/{me}/disabled"),
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(s, 409, "{v}");
    t.stop().await;
}

#[tokio::test]
async fn a_project_inherits_its_owners_defaults_until_it_sets_its_own() {
    let t = TestServer::start("defaults").await;
    let org = t
        .uok("POST", "/api/orgs", Some(json!({"name": "Acme"})))
        .await;
    let o = org["_key"].as_str().or(org["key"].as_str()).unwrap();
    let scope = format!("/api/scopes/org:{o}/settings");
    let chain = json!([{"name": "dev"}, {"name": "blue"}, {"name": "green"}]);
    t.uok(
        "PUT",
        &format!("{scope}/environments"),
        Some(json!({"value": chain})),
    )
    .await;
    let p = t
        .uok(
            "POST",
            "/api/projects",
            Some(json!({"name": "Acme shop", "org": o})),
        )
        .await;
    let ps = format!("/api/scopes/project:{}/settings", p["id"].as_str().unwrap());
    let got = t.uok("GET", &ps, None).await["resolved"]["environments"].clone();
    assert_eq!(got["value"], chain);
    assert_eq!(got["source"], json!(format!("org:{o}")));

    // a later change of the default reaches the project; its own value then wins
    for (path, value, want) in [
        (format!("{scope}/retry_limit"), 5, 5),
        (format!("{ps}/retry_limit"), 2, 2),
        (format!("{scope}/retry_limit"), 7, 2),
    ] {
        t.uok("PUT", &path, Some(json!({"value": value}))).await;
        let now = t.uok("GET", &ps, None).await;
        assert_eq!(now["resolved"]["retry_limit"]["value"], want, "{path}");
    }
    t.stop().await;
}
