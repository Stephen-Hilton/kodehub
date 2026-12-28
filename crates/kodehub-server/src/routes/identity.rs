//! Accounts, sessions, orgs, projects and sharing, agent users and tokens, layered settings,
//! credentials and the audit log (spec §6, §11, §12.1, §13A).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::{Extension, Json};
use kodehub_store::audit::AuditFilter;
use kodehub_store::identity::{Owner, Permission};
use kodehub_store::Principal;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::AppState;

fn forbid(m: impl Into<String>) -> ApiError {
    ApiError {
        status: axum::http::StatusCode::FORBIDDEN,
        kind: "forbidden",
        message: m.into(),
    }
}

fn human(p: &Principal) -> Result<(), ApiError> {
    if p.is_human() {
        Ok(())
    } else {
        Err(forbid("this action needs a signed-in human"))
    }
}

// ---------------------------------------------------------------------- auth

#[derive(Deserialize)]
pub struct Register {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub display_name: String,
    /// Optional e-mail address (A10.2 `users.email`).
    #[serde(default)]
    pub email: Option<String>,
    /// The hub of users the new user joins; the top hub when left out (N-15).
    #[serde(default)]
    pub hub: Option<String>,
}

pub async fn status(State(s): State<AppState>) -> ApiResult<Value> {
    let users = s.store.user_count().await?;
    let open = s
        .store
        .resolve_chain(&["app".into()])
        .await?
        .get("open_registration")
        .map(|v| v["value"] == true)
        .unwrap_or(true);
    Ok(Json(
        json!({"has_users": users > 0, "open_registration": open || users == 0}),
    ))
}

async fn create_account(s: &AppState, b: &Register) -> Result<Value, ApiError> {
    let email = b.email.as_deref().map(str::trim).filter(|e| !e.is_empty());
    if let Some(e) = email {
        if !kodehub_store::identity::valid_email(e) {
            return Err(ApiError::bad_request(format!(
                "`{e}` is not an e-mail address"
            )));
        }
    }
    let mut user = kodehub_store::hubs::creating_in_hub(
        &s.store,
        "users",
        b.hub.as_deref(),
        s.store
            .register_user(&b.username, &b.password, &b.display_name),
    )
    .await?;
    if email.is_some() {
        let key = user["key"].as_str().unwrap_or_default().to_string();
        user = s.store.set_user_email(&key, email).await?;
    }
    Ok(user)
}

pub async fn register(State(s): State<AppState>, Json(b): Json<Register>) -> ApiResult<Value> {
    let st = status(State(s.clone())).await?.0;
    if st["open_registration"] != true {
        return Err(forbid("registration is closed; ask an admin"));
    }
    let user = create_account(&s, &b).await?;
    let (token, _) = s.store.login(&b.username, &b.password).await?;
    Ok(Json(json!({"token": token, "user": user})))
}

#[derive(Deserialize)]
pub struct MePatch {
    /// The caller's e-mail address; null or empty removes it.
    #[serde(default, deserialize_with = "present")]
    pub email: Option<Option<String>>,
    /// The name the caller is shown by.
    #[serde(default)]
    pub display_name: Option<String>,
}

/// `Some(None)` for an explicit null, `None` when the property is left out.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Ok(Some(Option::<String>::deserialize(d)?))
}

/// A signed-in person changes what they may change about their own account: the e-mail
/// address (A10.2 `users.email`).
pub async fn patch_me(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<MePatch>,
) -> ApiResult<Value> {
    human(&p)?;
    if b.email.is_none() && b.display_name.is_none() {
        return Err(ApiError::bad_request(
            "nothing to change: a person can set `email` and `display_name` here",
        ));
    }
    let mut user = Value::Null;
    if let Some(name) = b.display_name.as_deref() {
        user = s.store.set_display_name(&p.user, name).await?;
    }
    if let Some(email) = b.email {
        user = s.store.set_user_email(&p.user, email.as_deref()).await?;
    }
    Ok(Json(user))
}

#[derive(Deserialize)]
pub struct PasswordChange {
    pub current: String,
    pub new: String,
}

/// A signed-in person changes their own password. Their other sessions end; this one stays.
pub async fn change_password(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    headers: HeaderMap,
    Json(b): Json<PasswordChange>,
) -> ApiResult<Value> {
    human(&p)?;
    let keep = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    s.store
        .change_password(&p.user, &b.current, &b.new, keep)
        .await?;
    Ok(Json(json!({"changed": true})))
}

#[derive(Deserialize)]
pub struct Login {
    pub username: String,
    pub password: String,
}

pub async fn login(State(s): State<AppState>, Json(b): Json<Login>) -> ApiResult<Value> {
    let (token, user) = s
        .store
        .login(&b.username, &b.password)
        .await
        .map_err(|_| ApiError {
            status: axum::http::StatusCode::UNAUTHORIZED,
            kind: "unauthorized",
            message: "wrong username or password".into(),
        })?;
    Ok(Json(json!({"token": token, "user": user})))
}

pub async fn logout(State(s): State<AppState>, headers: HeaderMap) -> ApiResult<Value> {
    if let Some(t) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    {
        s.store.logout(t.trim()).await?;
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn me(State(s): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Value> {
    let user = match p.via {
        kodehub_store::identity::AuthVia::Internal => Value::Null,
        _ => kodehub_store::identity::public_user(&s.store.get_user(&p.user).await?),
    };
    let orgs = if p.is_human() {
        s.store.orgs_of(&p.user).await?
    } else {
        vec![]
    };
    // the caller's time zone, found by walking up: the user, its hubs, the cluster (N-5,
    // N-17). The web application shows exact times in it.
    let time_zone = if p.is_human() {
        s.store
            .resolve_inherited(&p.id(), "time_zone")
            .await
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    // how the web application explains itself to this person: tutorial mode and how long a
    // pointer rests before help appears (inherited like the time zone)
    let mut ui = json!({});
    if p.is_human() {
        for prop in ["tutorial_mode", "hover_help_delay"] {
            ui[prop] = s
                .store
                .resolve_inherited(&p.id(), prop)
                .await
                .unwrap_or(Value::Null);
        }
    }
    Ok(Json(json!({
        "principal": p, "human": p.is_human(), "user": user,
        "actor_class": kodehub_store::audit::actor_class(&p), "orgs": orgs,
        "time_zone": time_zone, "ui": ui,
    })))
}

/// Delete the caller's own account (a signed-in person). Their projects go first: an account
/// that still owns one is refused.
pub async fn delete_me(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
) -> ApiResult<Value> {
    human(&p)?;
    s.store.delete_user(&p.user).await?;
    Ok(Json(json!({"deleted": p.id()})))
}

#[derive(Deserialize)]
pub struct UsersQ {
    /// `all=true`: every account with whether it is an admin or blocked (a system admin only).
    #[serde(default)]
    pub all: bool,
}

pub async fn users(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Query(q): Query<UsersQ>,
) -> ApiResult<Value> {
    human(&p)?;
    if q.all {
        system_admin(&p)?;
        let rows = s
            .store
            .db
            .aql_raw(
                "FOR u IN users FILTER u.kind == 'human' SORT u.username
                   RETURN {key: u._key, display_name: u.display_name, created_at: u.created_at,
                           is_admin: u.is_admin == true, disabled: u.disabled == true}",
                json!({}),
            )
            .await?;
        return Ok(Json(json!(rows)));
    }
    let rows = s
        .store
        .db
        .aql_raw(
            "FOR u IN users FILTER u.kind == 'human' AND u.disabled != true
               SORT u.username RETURN {key: u._key, display_name: u.display_name}",
            json!({}),
        )
        .await?;
    Ok(Json(json!(rows)))
}

fn system_admin(p: &Principal) -> Result<(), ApiError> {
    if p.is_human() && p.is_admin {
        return Ok(());
    }
    Err(forbid(
        "only a system admin, signed in as a person, manages accounts",
    ))
}

/// A system admin adds an account for someone, also when sign-up is closed (D-187). The person
/// changes the first password under Security.
pub async fn add_user(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<Register>,
) -> ApiResult<Value> {
    system_admin(&p)?;
    Ok(Json(create_account(&s, &b).await?))
}

/// Block an account or let it in again (a system admin only). Nothing it made is removed.
pub async fn set_disabled(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(user): Path<String>,
    Json(b): Json<Disable>,
) -> ApiResult<Value> {
    system_admin(&p)?;
    let user = user.trim().to_ascii_lowercase();
    if user == p.user && b.disabled {
        return Err(ApiError::conflict("you cannot block your own account"));
    }
    s.store.get_user(&user).await?;
    s.store.set_user_disabled(&p, &user, b.disabled).await?;
    Ok(Json(json!({"user": user, "disabled": b.disabled})))
}

#[derive(Deserialize)]
pub struct SetAdmin {
    pub admin: bool,
}

/// Make a person a system admin, or take that away (a system admin only). The first account
/// of a hub is its admin; this is how a second person becomes one, for example the owner of
/// a hub whose first account was someone else's.
pub async fn set_admin(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(user): Path<String>,
    Json(b): Json<SetAdmin>,
) -> ApiResult<Value> {
    if !(p.is_human() && p.is_admin) {
        return Err(forbid(
            "only a system admin, signed in as a person, changes who is an admin",
        ));
    }
    Ok(Json(s.store.set_admin(&user, b.admin).await?))
}

// ---------------------------------------------------------------------- projects

pub async fn list_projects(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
) -> ApiResult<Value> {
    Ok(Json(json!(s.store.visible_projects(&p).await?)))
}

#[derive(Deserialize)]
pub struct NewProject {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Owner org (default: the caller).
    #[serde(default)]
    pub org: Option<String>,
    /// The hub of projects it joins; the top hub when left out (N-15).
    #[serde(default)]
    pub hub: Option<String>,
    /// Users to share with: `{user: permission}`.
    #[serde(default)]
    pub share_users: std::collections::BTreeMap<String, String>,
    /// Share with the owner org's members (org-owned projects are shared with the org already).
    #[serde(default)]
    pub share_org: Option<String>,
    #[serde(default)]
    pub philosophy: Option<String>,
    /// A raw speech transcript of the philosophy (the architect cleans it up, spec §14.1).
    #[serde(default)]
    pub raw_transcript: Option<String>,
    /// `master` (the built-in template), `project:<id>` (copy another project's contexts and
    /// requirements) or none (start from scratch).
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub contexts: Vec<String>,
}

pub async fn create_project(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<NewProject>,
) -> ApiResult<Value> {
    human(&p)?;
    let created = kodehub_store::hubs::creating_in_hub(
        &s.store,
        "projects",
        b.hub.as_deref(),
        s.store
            .create_owned_project(&p, &b.name, &b.description, b.org.as_deref()),
    )
    .await?;
    let id = created["id"].as_str().unwrap_or_default().to_string();
    for (u, perm) in &b.share_users {
        s.store
            .share_project(
                &p,
                &id,
                &Owner::User(u.clone()),
                Some(Permission::parse(perm)?),
            )
            .await?;
    }
    if let Some(o) = &b.share_org {
        s.store
            .share_project(&p, &id, &Owner::Org(o.clone()), Some(Permission::Write))
            .await?;
    }
    let mut out = created;
    let mut contexts_in = b.contexts.clone();
    let master = b.template.as_deref() == Some("master");
    if master {
        for c in crate::routes::project_init::master_template()["contexts"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            if let Some(c) = c.as_str() {
                if !contexts_in.iter().any(|x| x == c) {
                    contexts_in.push(c.to_string());
                }
            }
        }
    }
    let init = crate::routes::project_init::initialize(
        &s,
        &p,
        &id,
        b.philosophy.as_deref(),
        b.raw_transcript.as_deref(),
        &contexts_in,
    )
    .await?;
    if master {
        let ps = s.store.for_project(&id);
        for r in crate::routes::project_init::master_template()["requirements"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            let ctx = ps.db.pid(
                "contexts",
                &kodehub_store::slug(r["context"].as_str().unwrap_or("")),
            )?;
            let mut doc = r.clone();
            doc.as_object_mut().map(|m| m.remove("context"));
            let d = ps.create_requirement(doc).await?;
            let rid = d["_id"].as_str().unwrap_or_default().to_string();
            ps.insert_edge("applies_to", &rid, &ctx, json!({})).await?;
        }
        out["template"] = json!("master");
    } else if let Some(from) = b
        .template
        .as_deref()
        .and_then(|t| t.strip_prefix("project:"))
    {
        if s.store.project_permission(&p, from).await?.is_none() {
            return Err(forbid(format!("no access to template project `{from}`")));
        }
        out["template"] = crate::routes::project_init::copy_template(&s, from, &id).await?;
    }
    // the kickoff chain (spec §14.2): architect → planning agents → tests → code
    let contexts: Vec<String> = init["contexts"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if !contexts.is_empty()
        && s.store
            .setting(&id, "kickoff")
            .await?
            .as_bool()
            .unwrap_or(false)
    {
        let chain = crate::orchestrator::enqueue_kickoff(
            &s.store,
            &id,
            &contexts,
            b.raw_transcript.is_some(),
            &p.id(),
        )
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
        out["kickoff"] = json!(chain.iter().map(|w| w["_key"].clone()).collect::<Vec<_>>());
    }
    out["initialized"] = init;
    s.store.set_default_project(&p.user, &id).await?;
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct PatchProject {
    pub name: Option<String>,
    pub description: Option<String>,
}

async fn require_admin(s: &AppState, p: &Principal, id: &str) -> Result<(), ApiError> {
    if s.store.project_permission(p, id).await? != Some(Permission::Admin) {
        return Err(forbid(format!(
            "admin access to project `{id}` is required"
        )));
    }
    Ok(())
}

pub async fn patch_project(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
    Json(b): Json<PatchProject>,
) -> ApiResult<Value> {
    require_admin(&s, &p, &id).await?;
    let out = s
        .store
        .update_project(&id, b.name.as_deref(), b.description.as_deref())
        .await?;
    // the project document carries the name and description (DOC-2)
    s.store.for_project(&id).refresh_project_document().await?;
    Ok(Json(out))
}

pub async fn delete_project(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    human(&p)?;
    require_admin(&s, &p, &id).await?;
    if s.store.project_id().as_deref() == Some(id.as_str()) {
        // the server's fallback project: hand the fallback to another project first
        if let Some(other) = s
            .store
            .list_projects()
            .await?
            .iter()
            .filter_map(|x| x["id"].as_str())
            .find(|x| *x != id)
        {
            s.store.switch_project(other).await?;
        }
    }
    s.store.delete_project(&id).await?;
    Ok(Json(json!({"deleted": id})))
}

/// Make a project the caller's default (what the UI opens).
pub async fn open_project(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    if s.store.project_permission(&p, &id).await?.is_none() {
        return Err(forbid(format!("no access to project `{id}`")));
    }
    if p.is_human() {
        s.store.set_default_project(&p.user, &id).await?;
    }
    Ok(Json(json!({"project": id})))
}

/// Start the build of a project (UI review 1.7): the kickoff chain — architect, then one
/// planning agent per top-level context. Creating a project no longer starts agents unless
/// the `kickoff` setting is on; a person starts it here, once.
pub async fn kickoff(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    human(&p)?;
    if !matches!(
        s.store.project_permission(&p, &id).await?,
        Some(Permission::Write | Permission::Admin)
    ) {
        return Err(forbid(format!(
            "write access to project `{id}` is required"
        )));
    }
    let ps = s.store.for_project(&id);
    let started = ps
        .aql(
            "FOR w IN work_items FILTER w.project == @p AND w.task.kickoff == true LIMIT 1 RETURN w._key",
            json!({"p": id}),
        )
        .await?;
    if !started.is_empty() {
        return Err(ApiError::conflict(
            "the build of this project has already started",
        ));
    }
    let (contexts, raw) = kodehub_store::with_project(id.clone(), async {
        let root = ps.project_node()?;
        let contexts: Vec<String> = ps
            .aql(
                "FOR e IN contains FILTER e._from == @r AND STARTS_WITH(e._to, 'contexts/') RETURN e._to",
                json!({"r": root}),
            )
            .await?
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let raw = ps
            .get_philosophy()
            .await?
            .is_some_and(|ph| ph["raw_transcript"].is_string());
        Ok::<_, ApiError>((contexts, raw))
    })
    .await?;
    if contexts.is_empty() {
        return Err(ApiError::bad_request(
            "add at least one context to the Design graph before starting the build",
        ));
    }
    let chain = crate::orchestrator::enqueue_kickoff(&s.store, &id, &contexts, raw, &p.id())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({
        "kickoff": chain.iter().map(|w| w["_key"].clone()).collect::<Vec<_>>(),
        "contexts": contexts,
    })))
}

pub async fn shares(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    if s.store.project_permission(&p, &id).await?.is_none() {
        return Err(forbid("no access"));
    }
    Ok(Json(json!({
        "owner": s.store.project_owner(&id).await?.map(|o| o.id()),
        "shares": s.store.project_shares(&id).await?,
    })))
}

#[derive(Deserialize)]
pub struct Share {
    /// `users/<u>` or `orgs/<o>` (or `user:<u>` / `org:<o>`).
    pub grantee: String,
    /// read | write | admin; null removes the share.
    pub permission: Option<String>,
}

fn parse_grantee(g: &str) -> Result<Owner, ApiError> {
    if let Some(o) = Owner::from_id(g) {
        return Ok(o);
    }
    match g.split_once(':') {
        Some(("user", u)) => Ok(Owner::User(u.into())),
        Some(("org", o)) => Ok(Owner::Org(o.into())),
        _ => Err(ApiError::bad_request(
            "grantee must be user:<name> or org:<name>",
        )),
    }
}

pub async fn put_share(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
    Json(b): Json<Share>,
) -> ApiResult<Value> {
    human(&p)?;
    let perm = b.permission.as_deref().map(Permission::parse).transpose()?;
    s.store
        .share_project(&p, &id, &parse_grantee(&b.grantee)?, perm)
        .await?;
    shares(State(s), Extension(p), Path(id)).await
}

// ---------------------------------------------------------------------- orgs

pub async fn list_orgs(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
) -> ApiResult<Value> {
    Ok(Json(json!(
        s.store
            .orgs_of(&kodehub_store::settings::human_of(&p))
            .await?
    )))
}

#[derive(Deserialize)]
pub struct NewOrg {
    pub name: String,
    /// The hub of orgs it joins; the top hub when left out (N-15).
    #[serde(default)]
    pub hub: Option<String>,
}

pub async fn create_org(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<NewOrg>,
) -> ApiResult<Value> {
    human(&p)?;
    Ok(Json(
        kodehub_store::hubs::creating_in_hub(
            &s.store,
            "orgs",
            b.hub.as_deref(),
            s.store.create_org(&p, &b.name),
        )
        .await?,
    ))
}

pub async fn org_members(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(o): Path<String>,
) -> ApiResult<Value> {
    if s.store
        .org_role(&o, &kodehub_store::settings::human_of(&p))
        .await?
        .is_none()
    {
        return Err(forbid("not a member"));
    }
    Ok(Json(
        json!({"org": s.store.get_org(&o).await?, "members": s.store.org_members(&o).await?}),
    ))
}

#[derive(Deserialize)]
pub struct Member {
    pub role: String,
}

pub async fn put_member(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path((o, u)): Path<(String, String)>,
    Json(b): Json<Member>,
) -> ApiResult<Value> {
    human(&p)?;
    s.store.set_org_member(&p, &o, &u, &b.role).await?;
    org_members(State(s), Extension(p), Path(o)).await
}

pub async fn delete_member(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path((o, u)): Path<(String, String)>,
) -> ApiResult<Value> {
    human(&p)?;
    s.store.remove_org_member(&p, &o, &u).await?;
    Ok(Json(json!({"org": s.store.get_org(&o).await?})))
}

// ---------------------------------------------------------------------- agent users & tokens

pub async fn list_agent_users(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
) -> ApiResult<Value> {
    human(&p)?;
    Ok(Json(json!(s.store.list_agent_users(&p).await?)))
}

#[derive(Deserialize)]
pub struct NewAgent {
    pub name: String,
    #[serde(default)]
    pub org: Option<String>,
    /// A worker or CI identity: it takes build and test work and reports formal results
    /// (build spec O-4, O-8).
    #[serde(default)]
    pub worker: bool,
    /// The hub of remote agents it joins; the top hub when left out (N-15).
    #[serde(default)]
    pub hub: Option<String>,
    /// Where its signed, versioned public agent profile is published (A10.2
    /// `remote_agents.profile`, optional).
    #[serde(default)]
    pub profile: Option<String>,
}

pub async fn create_agent_user(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<NewAgent>,
) -> ApiResult<Value> {
    human(&p)?;
    let mut created = kodehub_store::hubs::creating_in_hub(
        &s.store,
        "remote_agents",
        b.hub.as_deref(),
        s.store.create_agent_user(&p, &b.name, b.org.as_deref()),
    )
    .await?;
    if b.worker {
        let key = created["key"].as_str().unwrap_or_default().to_string();
        let acts_for = created["acts_for"].clone();
        created = s.store.set_agent_worker(&p, &key, true).await?;
        created["acts_for"] = acts_for;
    }
    if b.profile.as_deref().is_some_and(|x| !x.trim().is_empty()) {
        let key = created["key"].as_str().unwrap_or_default().to_string();
        let acts_for = created["acts_for"].clone();
        created = s
            .store
            .set_agent_profile(&p, &key, b.profile.as_deref())
            .await?;
        created["acts_for"] = acts_for;
    }
    Ok(Json(created))
}

#[derive(Deserialize)]
pub struct AgentProfile {
    /// The reference, or null to remove it.
    pub profile: Option<String>,
}

/// Set or remove the public profile a remote agent points at.
pub async fn set_agent_profile(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(key): Path<String>,
    Json(b): Json<AgentProfile>,
) -> ApiResult<Value> {
    human(&p)?;
    Ok(Json(
        s.store
            .set_agent_profile(&p, &key, b.profile.as_deref())
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct WorkerFlag {
    pub worker: bool,
}

/// Make an agent user a worker (or stop it being one).
pub async fn set_worker(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(key): Path<String>,
    Json(b): Json<WorkerFlag>,
) -> ApiResult<Value> {
    human(&p)?;
    Ok(Json(s.store.set_agent_worker(&p, &key, b.worker).await?))
}

#[derive(Deserialize)]
pub struct ServiceAccount {
    /// `system:serviceaccount:<namespace>:<name>`, or null to remove the binding.
    #[serde(default)]
    pub service_account: Option<String>,
}

/// Bind a Kubernetes service account to an agent user, so a CLI inside the cluster signs in
/// as that agent with the cluster's own service identity (build spec C-25).
pub async fn set_service_account(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(key): Path<String>,
    Json(b): Json<ServiceAccount>,
) -> ApiResult<Value> {
    human(&p)?;
    Ok(Json(
        s.store
            .set_agent_service_account(&p, &key, b.service_account.as_deref())
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct Disable {
    #[serde(default = "yes")]
    pub disabled: bool,
}

fn yes() -> bool {
    true
}

pub async fn disable_agent_user(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(key): Path<String>,
    Json(b): Json<Disable>,
) -> ApiResult<Value> {
    human(&p)?;
    s.store.set_user_disabled(&p, &key, b.disabled).await?;
    Ok(Json(json!({"user": key, "disabled": b.disabled})))
}

pub async fn list_tokens(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
) -> ApiResult<Value> {
    human(&p)?;
    Ok(Json(json!(s.store.list_tokens(&p).await?)))
}

#[derive(Deserialize)]
pub struct NewToken {
    pub agent: String,
    pub name: String,
    #[serde(default)]
    pub projects: Option<Vec<String>>,
    #[serde(default = "write")]
    pub permission: String,
    #[serde(default)]
    pub expires_in_days: Option<i64>,
}

fn write() -> String {
    "write".into()
}

pub async fn create_token(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<NewToken>,
) -> ApiResult<Value> {
    human(&p)?;
    let (token, rec) = s
        .store
        .issue_token(
            &p,
            &b.agent,
            &b.name,
            b.projects,
            Permission::parse(&b.permission)?,
            b.expires_in_days,
        )
        .await?;
    Ok(Json(json!({"token": token, "record": rec,
                   "note": "This token is shown once. Store it in your assistant's MCP settings."})))
}

pub async fn revoke_token(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    human(&p)?;
    s.store.revoke_token(&p, &id).await?;
    Ok(Json(json!({"revoked": id})))
}

// ---------------------------------------------------------------------- layered settings

pub async fn scope_settings(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(scope): Path<String>,
) -> ApiResult<Value> {
    if !s.store.can_view_scope(&p, &scope).await? {
        return Err(forbid(format!("you may not view settings at {scope}")));
    }
    let mut stored = s.store.scope_settings(&scope).await?;
    let mut resolved = match kodehub_store::settings::parse_scope(&scope)? {
        ("project", id) => s.store.resolve_settings(id, Some(&p)).await?,
        ("app", _) => s.store.resolve_chain(&["app".into()]).await?,
        _ => {
            s.store
                .resolve_chain(&["app".into(), scope.clone()])
                .await?
        }
    };
    // the backup destination's secret is sealed at rest; not even its ciphertext is shown
    if let Some(v) = stored.get_mut("backup_destination") {
        *v = kodehub_store::hubdump::public_destination(v);
    }
    if let Some(v) = resolved.get_mut("backup_destination") {
        v["value"] = kodehub_store::hubdump::public_destination(&v["value"]);
    }
    Ok(Json(json!({
        "scope": scope, "stored": stored, "resolved": resolved,
        "can_edit": s.store.can_manage_scope(&p, &scope).await?,
        // the agent types every project has: what defaults can be set for (D-188)
        "agent_types": kodehub_store::agents::BUILTIN.iter()
            .map(|b| json!({"name": b.name, "description": b.description, "builtin": true}))
            .collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct SetValue {
    pub value: Value,
}

pub async fn put_setting(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path((scope, key)): Path<(String, String)>,
    Json(b): Json<SetValue>,
) -> ApiResult<Value> {
    s.store.set_setting(&p, &scope, &key, Some(b.value)).await?;
    scope_settings(State(s), Extension(p), Path(scope)).await
}

pub async fn delete_setting(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path((scope, key)): Path<(String, String)>,
) -> ApiResult<Value> {
    s.store.set_setting(&p, &scope, &key, None).await?;
    scope_settings(State(s), Extension(p), Path(scope)).await
}

// ---------------------------------------------------------------------- credentials

#[derive(Deserialize)]
pub struct ScopeQ {
    pub scope: String,
}

pub async fn list_credentials(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Query(q): Query<ScopeQ>,
) -> ApiResult<Value> {
    Ok(Json(json!(s.store.list_credentials(&p, &q.scope).await?)))
}

#[derive(Deserialize)]
pub struct NewCredential {
    pub scope: String,
    #[serde(default = "anthropic")]
    pub provider: String,
    pub kind: String,
    pub secret: String,
    #[serde(default)]
    pub label: String,
    /// Optional end date (RFC 3339): from then on the credential is not used (A10.2
    /// `secrets.expires_at`).
    #[serde(default)]
    pub expires_at: Option<String>,
}

fn anthropic() -> String {
    "anthropic".into()
}

pub async fn put_credential(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(b): Json<NewCredential>,
) -> ApiResult<Value> {
    human(&p)?;
    Ok(Json(
        s.store
            .put_credential_until(
                &p,
                &b.scope,
                &b.provider,
                &b.kind,
                &b.secret,
                &b.label,
                b.expires_at.as_deref(),
            )
            .await?,
    ))
}

pub async fn delete_credential(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    human(&p)?;
    s.store.delete_credential(&p, &id).await?;
    Ok(Json(json!({"deleted": id})))
}

// ---------------------------------------------------------------------- audit

#[derive(Deserialize, Default)]
pub struct AuditQ {
    pub project: Option<String>,
    pub user: Option<String>,
    /// human | external_agent | containerized_agent
    pub class: Option<String>,
    #[serde(default)]
    pub limit: usize,
}

pub async fn audit(
    State(s): State<AppState>,
    Extension(p): Extension<Principal>,
    Query(q): Query<AuditQ>,
) -> ApiResult<Value> {
    human(&p)?;
    let mut f = AuditFilter {
        project: q.project.clone(),
        user: q.user.clone(),
        actor_class: q.class.clone(),
        limit: q.limit,
    };
    if !p.is_admin {
        match &q.project {
            Some(id) if s.store.project_permission(&p, id).await? == Some(Permission::Admin) => {}
            // non-admins see their own actions and their agents'
            _ => f.user = Some(p.id()),
        }
    }
    Ok(Json(json!(s.store.list_audit(&f).await?)))
}
