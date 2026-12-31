//! A new project from a Git repository (D-191), in two calls of the new-project form: read it
//! (a throwaway container clones it and hands back its code and a proposed layout), then,
//! once the person has looked at the layout, make the project. The hub itself runs no Git.

use std::collections::{BTreeMap, BTreeSet};

use axum::{extract::State, Extension, Json};
use kodehub_store::Principal;
use serde::Deserialize;
use serde_json::{json, Value};

use super::queue::{bring_in, GitImport};
use crate::error::{ApiError, ApiResult};
use crate::AppState;

#[derive(Deserialize)]
pub struct Read {
    #[serde(default)]
    pub url: String,
    /// A folder the caller's own machine has read (`kodehub import`, or `read_repository` of
    /// `kodehub mcp`): what `kodehub_cli::import::scan` gives. Then nothing is cloned.
    #[serde(default)]
    pub scan: Option<Value>,
    /// A folder on the caller's machine, which this hub cannot see.
    #[serde(default)]
    pub path: Option<String>,
    /// A branch or tag; the repository's own default when left out.
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
    /// For a private repository. Used for this one clone and not kept.
    #[serde(default)]
    pub token: Option<String>,
}

/// The person whose project it becomes: the caller, or the one an agent acts for.
fn maker(p: &Principal) -> Result<Principal, ApiError> {
    p.maker().ok_or_else(|| {
        ApiError::forbidden(
            "a project is made by a person who is signed in, or by an agent they connected for \
             all their projects (`kodehub connect`)",
        )
    })
}

/// The address to clone, from what people paste: `github.com/a/b`, `git@github.com:a/b.git`
/// and `https://github.com/a/b/` are the same. Only `https`, and only names that can be on
/// the internet or a company network: never this cluster's own services or a bare address.
fn address(raw: &str) -> Result<String, ApiError> {
    let bad = |m: &str| Err(ApiError::bad_request(m));
    let raw = raw.trim().trim_end_matches('/');
    if raw.starts_with("file://") && std::env::var("KODEHUB_FILE_REPOSITORIES").is_ok() {
        return Ok(raw.into());
    }
    let url = if let Some(r) = raw.strip_prefix("git@").or(raw.strip_prefix("ssh://git@")) {
        format!("https://{}", r.replacen(':', "/", 1))
    } else if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let Ok(u) = reqwest::Url::parse(&url) else {
        return bad(
            "that is not the address of a repository, such as https://github.com/owner/name",
        );
    };
    if u.scheme() != "https" {
        return bad("use the https address of the repository");
    }
    if !u.username().is_empty() || u.password().is_some() {
        return bad(
            "leave the name and password out of the address; an access token has its own field",
        );
    }
    let host = u.host_str().unwrap_or_default().trim_end_matches('.');
    let inside = [".svc", ".local", ".localhost", ".internal"];
    if !host.contains('.')
        || host.starts_with('[')
        || host.parse::<std::net::IpAddr>().is_ok()
        || inside.iter().any(|x| host.ends_with(x))
    {
        return bad("the repository's server needs a full name, such as github.com");
    }
    if u.path().trim_matches('/').is_empty() {
        return bad("the address names a server, not a repository");
    }
    // a link to a page of the repository (…/tree/main) is not its address
    let path = u.path().trim_end_matches('/');
    let path = path.split("/tree/").next().unwrap_or(path);
    let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
    Ok(format!("https://{host}{port}{path}"))
}

/// What was read last for a person: one at a time, replaced by the next.
fn kept(p: &Principal) -> String {
    let user: String = p
        .user
        .rsplit('/')
        .next()
        .unwrap_or("unknown")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "_-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("users/{user}/repository")
}

pub async fn read(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<Read>,
) -> ApiResult<Value> {
    let p = maker(&p)?;
    let storage = s.store.object_storage();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let base = kept(&p);
    if let Some(scan) = b.scan {
        let some = |k: &str| scan[k].as_array().is_some_and(|a| !a.is_empty());
        if !some("units") || !some("files") || !scan["layout"].is_object() {
            return Err(ApiError::bad_request(
                "there is nothing in that folder Kodehub can read",
            ));
        }
        return keep(&storage, &base, &id, scan).await;
    }
    if b.path.is_some_and(|x| !x.is_empty()) {
        return Err(ApiError::bad_request(
            "this hub cannot see folders on your machine: connect with `kodehub connect`, which \
             reads them there, or give the address of a repository",
        ));
    }
    let url = address(&b.url)?;
    let (input, output) = (
        format!("{base}/{id}-in.json"),
        format!("{base}/{id}-out.json"),
    );
    let err = |e: anyhow::Error| ApiError::internal(e.to_string());
    let reference = b
        .reference
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty());
    let body = serde_json::to_vec(&json!({"url": url, "ref": reference})).unwrap_or_default();
    storage
        .put(kodehub_storage::BUCKET, &input, body)
        .await
        .map_err(err)?;
    let jobs = kodehub_runner::jobs::JobRuntime::from_env();
    let mut env = Vec::new();
    if jobs.name() == "local" {
        // a job on this machine shares the hub's local object store
        env.push((
            "KODEHUB_HOME".into(),
            s.runner.home.to_string_lossy().into(),
        ));
    }
    let token = b
        .token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let ran = jobs
        .run(&kodehub_runner::jobs::JobSpec {
            kind: "repository".into(),
            container_type: None,
            input_key: input.clone(),
            output_key: output.clone(),
            timeout: std::time::Duration::from_secs(300),
            env,
            secret_env: token
                .map(|t| ("KODEHUB_GIT_TOKEN".into(), t))
                .into_iter()
                .collect(),
            name: format!("repository-{}", &id[..8]),
            resources: None,
        })
        .await;
    let got = storage.get(kodehub_storage::BUCKET, &output).await;
    for k in [&input, &output] {
        let _ = storage.delete(kodehub_storage::BUCKET, k).await;
    }
    let out: Value = match got.map_err(err)? {
        Some(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        None => {
            ran?;
            return Err(ApiError::internal(
                "the container that reads the repository handed back nothing",
            ));
        }
    };
    if out["ok"] != true {
        return Err(ApiError::bad_request(
            out["error"]
                .as_str()
                .unwrap_or("the repository could not be read"),
        ));
    }
    keep(&storage, &base, &id, out).await
}

/// Keep what was read until the person has looked at the layout.
async fn keep(
    storage: &kodehub_storage::StorageClient,
    base: &str,
    id: &str,
    mut out: Value,
) -> ApiResult<Value> {
    out["id"] = json!(id);
    storage
        .put(
            kodehub_storage::BUCKET,
            &format!("{base}/read.json"),
            serde_json::to_vec(&out).unwrap_or_default(),
        )
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let count = |k: &str| out[k].as_array().map_or(0, Vec::len);
    Ok(Json(
        json!({"id": id, "url": out["repo_url"], "commit": out["commit"], "pieces": count("units"),
                   "files": count("files"), "left_out": out["left_out"], "layout": out["layout"]}),
    ))
}

#[derive(Deserialize)]
pub struct Make {
    /// The `id` that reading it gave.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub org: Option<String>,
    /// `[{name, description, context, components: [{name, description, files}]}]`; the
    /// proposed layout when left out.
    #[serde(default)]
    pub containers: Option<Vec<Value>>,
}

/// The mapping an import takes, from the layout the person agreed to. Every file is in one
/// component, and no two nodes of a level have the same name.
fn mapping(containers: &[Value], files: &BTreeSet<String>, about: &str) -> Result<Value, ApiError> {
    fn bad<T>(m: String) -> Result<T, ApiError> {
        Err(ApiError::bad_request(m))
    }
    let text = |v: &Value| v.as_str().unwrap_or_default().trim().to_string();
    let (mut contexts, mut cont, mut comp) = (BTreeMap::new(), Vec::new(), Vec::new());
    let (mut names, mut placed) = (BTreeSet::new(), BTreeSet::new());
    let mut named = |level: &str, name: &str| {
        let slug = kodehub_store::slug(name);
        if slug.is_empty() {
            return bad(format!("every {level} needs a name"));
        }
        if !names.insert((level.to_string(), slug.clone())) {
            return bad(format!("two {level}s are named `{name}`"));
        }
        Ok(slug)
    };
    for c in containers {
        let parts = c["components"].as_array().cloned().unwrap_or_default();
        if parts.is_empty() {
            continue;
        }
        let (name, context) = (text(&c["name"]), text(&c["context"]));
        let slug = named("container", &name)?;
        let in_context = kodehub_store::slug(&context);
        if in_context.is_empty() {
            return bad(format!("the container `{name}` needs a context"));
        }
        let first = contexts.is_empty();
        contexts.entry(in_context.clone()).or_insert_with(
            || json!({"name": context, "description": if first { about } else { "" }}),
        );
        cont.push(json!({"name": name, "description": text(&c["description"]),
                         "parent": format!("contexts/{in_context}")}));
        for k in &parts {
            let name = text(&k["name"]);
            named("component", &name)?;
            let list: Vec<String> = k["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(text)
                .collect();
            for f in &list {
                if !files.contains(f) {
                    return bad(format!("`{f}` is not in the repository"));
                }
                if !placed.insert(f.clone()) {
                    return bad(format!("`{f}` is in two components"));
                }
            }
            if list.is_empty() {
                return bad(format!("the component `{name}` holds no file"));
            }
            comp.push(json!({"name": name, "description": text(&k["description"]),
                             "parent": format!("containers/{slug}"), "units": list}));
        }
    }
    if let Some(f) = files.difference(&placed).next() {
        return bad(format!("`{f}` is in no component"));
    }
    Ok(
        json!({"contexts": contexts.into_values().collect::<Vec<_>>(), "containers": cont, "components": comp}),
    )
}

pub async fn make(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<Make>,
) -> ApiResult<Value> {
    let by_agent = !p.is_human();
    let p = maker(&p)?;
    let name = b.name.trim().to_string();
    if kodehub_store::slug(&name).is_empty() {
        return Err(ApiError::bad_request("the project needs a name"));
    }
    let storage = s.store.object_storage();
    let key = format!("{}/read.json", kept(&p));
    let err = |e: anyhow::Error| ApiError::internal(e.to_string());
    let read: Value = storage
        .get(kodehub_storage::BUCKET, &key)
        .await
        .map_err(err)?
        .and_then(|d| serde_json::from_slice(&d).ok())
        .filter(|v: &Value| v["id"] == json!(b.id))
        .ok_or_else(|| {
            ApiError::conflict("that repository was read too long ago: read it again")
        })?;
    let units = read["units"].as_array().cloned().unwrap_or_default();
    let files = units
        .iter()
        .filter_map(|u| u["file"].as_str().map(str::to_string))
        .collect();
    let proposed = &read["layout"];
    let containers = b.containers.unwrap_or_else(|| {
        proposed["containers"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    });
    let about = match b.description.trim() {
        "" => proposed["description"].as_str().unwrap_or_default().trim(),
        d => d,
    }
    .to_string();
    let mapping = mapping(&containers, &files, &about)?;
    let made = kodehub_store::hubs::creating_in_hub(
        &s.store,
        "projects",
        None,
        s.store
            .create_owned_project(&p, &name, &about, b.org.as_deref()),
    )
    .await?;
    let id = made["id"].as_str().unwrap_or_default().to_string();
    // to its end even when the browser goes away: never half a project
    let (s2, p2, id2) = (s.clone(), p.clone(), id.clone());
    let import = GitImport {
        repo_url: read["repo_url"].as_str().unwrap_or_default().into(),
        commit: read["commit"].as_str().map(str::to_string),
        summary: read["summary"].clone(),
        units: Some(units),
        files: read["files"].as_array().cloned().unwrap_or_default(),
        mapping: Some(mapping),
    };
    let done = kodehub_store::spawn_scoped(async move {
        let out = fill(&s2, &p2, &id2, import, !by_agent).await;
        if out.is_err() {
            if let Err(e) = s2.store.delete_project(&id2).await {
                tracing::error!("project {id2} of a failed import stays: {e}");
            }
        }
        out
    })
    .await
    .map_err(|e| ApiError::internal(format!("the import stopped: {e}")))?;
    let applied = done?;
    let _ = storage.delete(kodehub_storage::BUCKET, &key).await;
    Ok(Json(
        json!({"id": id, "name": name, "owner": made["owner"], "applied": applied["applied"],
               "left_out": read["left_out"]}),
    ))
}

async fn fill(
    s: &AppState,
    p: &Principal,
    id: &str,
    import: GitImport,
    open: bool,
) -> Result<Value, ApiError> {
    super::project_init::initialize(s, p, id, None, None, &[]).await?;
    // Kodehub cannot build imported code yet (D-153): every test of it would fail, and each
    // failure would ask an agent for a fix. Its owner turns these on in Configuration.
    let off = json!({"testing": false, "build_release": false, "agent_roles": []});
    s.store
        .set_setting(p, &format!("project:{id}"), "hub_runs", Some(off))
        .await?;
    let out = bring_in(s, &s.store.for_project(id), id, p, import).await?;
    // an agent working in the background does not change what the person has open
    if open {
        s.store.set_default_project(&p.user, id).await?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_people_paste_becomes_one_address_and_nothing_inside_is_reached() {
        for a in [
            "github.com/a/b",
            "https://github.com/a/b/",
            "git@github.com:a/b",
            "ssh://git@github.com/a/b",
            "https://github.com/a/b/tree/main/src",
        ] {
            assert_eq!(address(a).ok().unwrap(), "https://github.com/a/b", "{a}");
        }
        for a in [
            "",
            "http://github.com/a/b",
            "file:///etc",
            "ext::sh -c id",
            "https://u:p@github.com/a/b",
            "https://10.0.0.1/a",
            "https://2130706433/a",
            "https://[::1]/a",
            "https://arangodb/a",
            "https://github.com",
            "https://core-storage.kodehub.svc/a",
            "https://x.svc.cluster.local/a",
            "https://localhost./a",
        ] {
            assert!(address(a).is_err(), "{a}");
        }
    }

    #[test]
    fn a_layout_places_every_file_once() {
        let files: BTreeSet<String> = ["a", "b"].map(String::from).into();
        let one = |list: &[&str]| json!([{"name": "App", "context": "App", "components": [{"name": "x", "files": list}]}]);
        let go = |v: Value| mapping(v.as_array().unwrap(), &files, "about");
        let m = go(one(&["a", "b"])).ok().unwrap();
        assert_eq!(m["containers"][0]["parent"], "contexts/app");
        assert_eq!(m["components"][0]["parent"], "containers/app");
        assert_eq!(m["contexts"][0]["description"], "about");
        for bad in [one(&["a"]), one(&["a", "b", "b"]), one(&["a", "b", "c"])] {
            assert!(go(bad).is_err());
        }
    }
}
