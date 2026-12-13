//! What an outside agent does through the hub (build spec A3.2, A3.3, A3.5, A4.5): agent
//! sessions with a heartbeat, the next work item and its claim, locks, checkout of locked
//! nodes as files, and submission.
//!
//! An **agent session** is one agent process wrapped by the Kodehub CLI. The CLI opens it
//! with its own credential and gets back a session credential (`khw_…`) that the agent's
//! calls travel under. The CLI sends a heartbeat every `agent_heartbeat_secs` (30 by default)
//! for as long as it sees the process alive; a session's lease, and with it every claim and
//! lock the session holds, lasts three heartbeats and ends by itself when they stop (H-10).
//! Nothing in the hub trusts the agent to remember anything.
//!
//! A **lock** is a lease record on an identity node (H-8): one document per node, naming the
//! session that holds it. A lock on a component covers the code and tests inside it.
//!
//! Sessions and locks are lease records like sign-in sessions and tokens: global collections
//! that carry their project, not nodes of the ontology (D-097).

use std::collections::{BTreeMap, BTreeSet};

use kodehub_core::model::{now_iso, Kind, Language, ProposalState};
use kodehub_core::nodefile;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::identity::{random_token, token_key, TokenScope, UserKind, TOKENS};
use crate::proposals::ProposeVersion;
use crate::queue::{NewWorkItem, WORK_ITEMS};
use crate::tree::TreeIndex;
use crate::{key_of, Permission, Principal, Result, Store, StoreError};

pub const AGENT_SESSIONS: &str = "agent_sessions";
pub const LOCKS: &str = "locks";
/// Prefix of the credential the CLI obtains for an agent it wraps.
pub const WRAPPED_PREFIX: &str = "khw_";
/// A lease lasts this many heartbeats (H-10: "three missed heartbeats").
pub const MISSED_HEARTBEATS: i64 = 3;
/// How many activity signals a session keeps (the count is kept for all of them).
const ACTIVITY_KEPT: usize = 50;
/// Identity collections a lock can be on.
pub const LOCKABLE: &[&str] = &["contexts", "containers", "components", "code", "tests"];
/// Collections an acceptance test can be named from: a test itself, or the requirement or use
/// case whose tests decide the work is done.
pub const ACCEPTANCE: &[&str] = &["tests", "requirements", "use_cases"];

/// What the refusal of a claim or a lock says to a session the CLI did not start (C-28).
pub const WRAP_REFUSAL: &str = "this session is not wrapped by the Kodehub CLI, so it cannot \
claim work or lock nodes. A direct session plans and defines: it reads the graph and writes \
requirements, use cases and tests. To do the work, start a CLI-wrapped sub-agent: run \
`kodehub agent start -- <your agent command>` and let that agent claim and lock. The CLI \
holds its heartbeat.";

fn until(secs: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::seconds(secs))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The folders of a node in the repository layout (build spec A4.3): its context, container
/// and component, outermost first. The same folders are used for a checkout (C-3) and for
/// the Git sync, so a node has one path.
pub(crate) fn layout_dirs(tree: &TreeIndex, node: &str) -> Vec<String> {
    let mut dirs: Vec<String> = tree
        .ancestors(node)
        .into_iter()
        .skip(1)
        .filter(|n| LOCKABLE.contains(&coll_of(n)))
        .map(|n| crate::arango::local_key(key_of(&n)).to_string())
        .collect();
    dirs.reverse();
    dirs
}

/// A code or test node as a file, from its identity and version documents:
/// `src/<context>/<container>/<component>/<name>.<ext>`; tests mirror it under `tests/`.
/// A file kept whole (a `module` node) keeps its own name. `None` for a node whose kind or
/// language the ontology does not know.
pub(crate) fn leaf_file(tree: &TreeIndex, node: &str, ident: &Value, v: &Value) -> Option<Value> {
    let version = tree.version(node)?;
    let (Ok(kind), Ok(language)) = (
        serde_json::from_value::<Kind>(ident["kind"].clone()),
        serde_json::from_value::<Language>(ident["language"].clone()),
    ) else {
        return None;
    };
    let name = ident["display_name"].as_str().unwrap_or_default();
    let content = nodefile::render(
        kind,
        language,
        name,
        v["signature"].as_str().unwrap_or(""),
        v["body"].as_str().unwrap_or(""),
    );
    let top = if coll_of(node) == "tests" {
        "tests"
    } else {
        "src"
    };
    let mut path = vec![top.to_string()];
    path.extend(layout_dirs(tree, node));
    let mut file = nodefile::file_name(kind, language, name);
    // two nodes of one component whose names differ only in case (`Submit` the type and
    // `submit` the function) would be one file on a file system that ignores case, and the
    // second would overwrite the first: every one after the first carries its place in
    // its file name. The place comes from the node keys, so it is the same in every
    // checkout, whichever nodes are asked for.
    let before = twins_before(tree, node);
    if before > 0 {
        let at = file.rfind('.');
        let mark = format!("~{}", before + 1);
        match at {
            Some(i) => file.insert_str(i, &mark),
            None => file.push_str(&mark),
        }
    }
    path.push(file);
    Some(json!({
        "node": node, "path": path.join("/"), "hash": nodefile::file_hash(&content),
        "version": version, "content": content, "whole": kind == Kind::Module,
    }))
}

/// How many nodes beside `node` (same parent, same collection) have a key that differs
/// from its key only in case and sorts before it.
fn twins_before(tree: &TreeIndex, node: &str) -> usize {
    let Some(parent) = tree.parent.get(node) else {
        return 0;
    };
    let lower = node.to_lowercase();
    tree.child_nodes(parent)
        .iter()
        .filter(|s| s.as_str() < node && s.to_lowercase() == lower)
        .count()
}

fn coll_of(id: &str) -> &str {
    id.split_once('/').map(|x| x.0).unwrap_or("")
}

fn lock_key(node: &str) -> String {
    blake3::hash(format!("lock|{node}").as_bytes()).to_hex()[..32].to_string()
}

/// One file of a submission.
#[derive(Debug, Clone, Deserialize)]
pub struct SubmitFile {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub component: Option<String>,
    #[serde(default)]
    pub tests_for: Vec<String>,
    #[serde(default)]
    pub verifies: Vec<String>,
}

/// The text the `intro` tool returns: the paradigm, for an agent that has never seen it.
pub fn intro_text() -> String {
    "Kodehub keeps code as a graph, not as files in a repository. Every function, type and \
test is a node with a stable identity and many immutable versions. Nodes sit inside \
components, containers and contexts, and a release is one snapshot of exact versions. There \
are no branches, commits or pull requests.\n\n\
How work is done:\n\
1. `next_work` shows the highest-priority work item you could take. Each item names its \
target node and its acceptance tests.\n\
2. `claim` takes it. A claim is a lease. The Kodehub CLI that started you renews it with a \
heartbeat for as long as your process is alive; you never send it yourself. If you were not \
started through the CLI you cannot claim or lock: you can read, plan and define \
requirements, use cases and tests, and you start a CLI-wrapped sub-agent to do the work \
(`kodehub agent start -- <agent command>`).\n\
3. `declare_intent` says which nodes you will change. The answer tells you who else declared \
or locked the same nodes. Settle an overlap before you write.\n\
4. `lock` the nodes. Others can see that you hold them. Locking a component covers the code \
and tests inside it. If another agent already holds a node, the refusal says who: call \
`open_negotiation` with the node (or run `kodehub negotiate open <node>`) to ask what it is \
doing. The hub recommends one of five outcomes (one side takes over the other's changes, \
both change independently and merge afterwards, or one goes first); answer with \
`respond_negotiation`. After two rounds without agreement the higher-priority work item goes \
first.\n\
5. `checkout` gives you the locked nodes as ordinary source files, one node per file. Edit \
them like any files.\n\
6. To add a file run `kodehub new-file <path> --component <component>`; to rename or move \
one run `kodehub move-file <from> <to>`. These keep the record of which file is which node. \
Do not copy a file to a new name and delete the old one. Name a new file the way its \
neighbours are named: `<package>__<module>__<item>.rs` is the node `package::module::item`, \
and a file that ends in `__<item>.<ext>` gives its node that whole name.\n\
7. Write unit tests for what you changed. `submit_change` sends your changes: everything at \
once, or one file at a time with `done` false until the last. Code without tests is \
refused. If a file cannot be matched to a node, nothing is accepted and `questions` says \
what to answer. A file you did not edit changes nothing.\n\
8. `report_test_results` records what you ran. Handing in releases your locks on the work \
item. A blind review and formal test runs then decide whether your change is accepted into \
the release, all or nothing. The hub does both itself, or leaves them to the project: the \
review is then a queued `review` work item that a session other than yours takes (its task \
says how: read the change with `get_proposal`, answer with `submit_review`), and the formal \
results are the ones the project's own worker reports. A change sent back comes into the \
queue again with what was found (`task.rework`); the checkout then holds your change as you \
handed it in."
        .to_string()
}

impl Store {
    // ------------------------------------------------------------------ agent sessions

    /// Heartbeat interval of a project's agent sessions, in seconds.
    pub async fn agent_heartbeat_secs(&self, project: &str) -> Result<i64> {
        Ok(self
            .setting(project, "agent_heartbeat_secs")
            .await?
            .as_i64()
            .unwrap_or(30)
            .max(1))
    }

    /// Open an agent session for a process the CLI wraps. Returns the session credential
    /// (shown once) and the session.
    pub async fn start_agent_session(
        &self,
        by: &Principal,
        project: &str,
        info: &Value,
    ) -> Result<(String, Value)> {
        if by.session.is_some() {
            return Err(StoreError::Invalid(
                "an agent session cannot open another: the CLI opens sessions with its own credential".into(),
            ));
        }
        let beat = self.agent_heartbeat_secs(project).await?;
        let key = crate::new_key("as");
        let now = now_iso();
        // the command line may carry secrets: only the program's name is kept
        let program = info["command"]
            .as_str()
            .unwrap_or("")
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();
        let doc = json!({
            "_key": key, "project": project, "agent": by.id(), "display_name": by.display_name,
            "name": info["name"].as_str().unwrap_or(""),
            "pid": info["pid"], "host": info["host"].as_str().unwrap_or(""), "program": program,
            "state": "active", "started_at": now, "last_heartbeat": now, "heartbeats": 0,
            "heartbeat_secs": beat, "lease_expires": until(beat * MISSED_HEARTBEATS),
            "activity": [], "activity_count": 0, "last_activity_at": null,
        });
        let created = self.g_insert(AGENT_SESSIONS, &doc).await?;
        let token = random_token(WRAPPED_PREFIX);
        let permission = by
            .scope
            .as_ref()
            .map(|s| s.permission.min(Permission::Write))
            .unwrap_or(Permission::Write);
        self.g_insert(
            TOKENS,
            &json!({
                "_key": token_key(&token), "kind": "wrapped", "user": by.user,
                "user_kind": by.kind, "acts_for": by.acts_for, "display_name": by.display_name,
                "scope": TokenScope { projects: Some(vec![project.to_string()]), permission, work_item: None },
                "session": key, "created_at": now, "created_by": by.id(),
                "expires_at": until(30 * 24 * 3600), "revoked": false,
            }),
        )
        .await?;
        Ok((token, created))
    }

    /// The principal behind a session credential. The credential is good only while the
    /// session's lease is: when the heartbeat stops, so does everything the agent can do.
    pub(crate) async fn authenticate_wrapped(&self, t: &Value, key: String) -> Result<Principal> {
        let unauth = || StoreError::Invalid("invalid or expired token".into());
        let session = t["session"].as_str().ok_or_else(unauth)?;
        let s = self
            .g_get(AGENT_SESSIONS, session)
            .await?
            .ok_or_else(unauth)?;
        if s["state"] != "active" || s["lease_expires"].as_str().unwrap_or("") < now_iso().as_str()
        {
            return Err(StoreError::Invalid(
                "the agent session's lease has expired (its heartbeat stopped)".into(),
            ));
        }
        let scope: TokenScope = serde_json::from_value(t["scope"].clone()).map_err(|_| unauth())?;
        let kind: UserKind =
            serde_json::from_value(t["user_kind"].clone()).map_err(|_| unauth())?;
        Ok(Principal {
            user: t["user"].as_str().unwrap_or_default().to_string(),
            kind,
            acts_for: t["acts_for"].as_str().map(str::to_string),
            via: crate::identity::AuthVia::Pat,
            scope: Some(scope),
            is_admin: false,
            display_name: t["display_name"].as_str().unwrap_or_default().to_string(),
            token_id: Some(key),
            session: Some(session.to_string()),
        })
    }

    pub async fn agent_session(&self, key: &str) -> Result<Value> {
        self.g_get(AGENT_SESSIONS, key)
            .await?
            .ok_or_else(|| StoreError::NotFound(format!("agent session {key}")))
    }

    /// Bring the records in step with leases that have run out (H-10, C-1, D-144). A session
    /// whose lease ended is `expired` (with `ended_at`), no longer `active`; a work item whose
    /// claim ended goes back to `queued` with no owner, and its history says whose lease ran
    /// out; locks that ended are removed. Nothing here ends a lease: it only writes down what
    /// the clock already decided, so a list never shows a dead agent's item as claimed.
    /// Returns the keys of the work items put back.
    pub async fn end_expired_leases(&self) -> Result<Vec<String>> {
        let now = now_iso();
        self.g_aql(
            "FOR s IN @@s FILTER s.state == 'active' AND s.lease_expires < @now
               UPDATE s WITH {state: 'expired', ended_at: s.lease_expires} IN @@s",
            json!({"@s": AGENT_SESSIONS, "now": now}),
        )
        .await?;
        self.g_aql(
            "FOR l IN @@l FILTER l.lease_expires < @now REMOVE l IN @@l",
            json!({"@l": LOCKS, "now": now}),
        )
        .await?;
        let back = self
            .g_aql(
                "FOR w IN @@w FILTER w.state == 'claimed' AND w.lease_expires != null
                     AND w.lease_expires < @now
                   UPDATE w WITH {state: 'queued', owner: null, lease_expires: null, updated_at: @now,
                                  history: APPEND(w.history || [], [{at: @now, outcome: 'lease_expired',
                                                                     by: w.owner, lease_expired_at: w.lease_expires}])}
                     IN @@w OPTIONS {keepNull: false}
                   RETURN NEW._key",
                json!({"@w": WORK_ITEMS, "now": now}),
            )
            .await?;
        Ok(back
            .iter()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect())
    }

    /// Agent sessions of a project, newest first, each with `live` (its lease has not ended).
    pub async fn list_agent_sessions(&self, project: &str) -> Result<Vec<Value>> {
        self.end_expired_leases().await?;
        self.g_aql(
            "FOR s IN @@s FILTER s.project == @p SORT s.started_at DESC LIMIT 200
               RETURN MERGE(UNSET(s, '_rev'), {live: s.state == 'active' AND s.lease_expires > @now})",
            json!({"@s": AGENT_SESSIONS, "p": project, "now": now_iso()}),
        )
        .await
    }

    /// One heartbeat: the session's lease, and every claim and lock it still holds, now last
    /// another three intervals. A lease that already ended is not brought back.
    pub async fn session_heartbeat(&self, session: &str, pid: Option<i64>) -> Result<Value> {
        let s = self.agent_session(session).await?;
        // one reading of the clock: the lease is exactly three intervals after this beat
        let at = chrono::Utc::now();
        let now = at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        if s["state"] != "active" || s["lease_expires"].as_str().unwrap_or("") < now.as_str() {
            return Err(StoreError::Conflict(format!(
                "agent session {session}: the lease has expired"
            )));
        }
        let beat = s["heartbeat_secs"].as_i64().unwrap_or(30).max(1);
        let lease = (at + chrono::Duration::seconds(beat * MISSED_HEARTBEATS))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let sid = format!("{AGENT_SESSIONS}/{session}");
        self.g_aql(
            "FOR w IN @@w FILTER w.owner == @o AND w.state == 'claimed' AND w.lease_expires > @now
               UPDATE w WITH {lease_expires: @until, updated_at: @now} IN @@w",
            json!({"@w": WORK_ITEMS, "o": sid, "until": lease, "now": now}),
        )
        .await?;
        self.g_aql(
            "FOR l IN @@l FILTER l.holder == @o AND l.lease_expires > @now
               UPDATE l WITH {lease_expires: @until} IN @@l",
            json!({"@l": LOCKS, "o": sid, "until": lease, "now": now}),
        )
        .await?;
        let out = self
            .g_aql(
                "FOR s IN @@s FILTER s._key == @k
                   UPDATE s WITH {lease_expires: @until, last_heartbeat: @now,
                                  heartbeats: s.heartbeats + 1, pid: @pid == null ? s.pid : @pid}
                     IN @@s RETURN NEW",
                json!({"@s": AGENT_SESSIONS, "k": session, "until": lease, "now": now, "pid": pid}),
            )
            .await?;
        out.into_iter()
            .next()
            .ok_or_else(|| StoreError::NotFound(format!("agent session {session}")))
    }

    /// An activity signal from an agent hook (C-1): recorded with the session, nothing else.
    /// It is not a heartbeat and renews nothing.
    pub async fn session_signal(&self, session: &str, kind: &str, detail: &str) -> Result<Value> {
        let s = self.agent_session(session).await?;
        let mut activity = s["activity"].as_array().cloned().unwrap_or_default();
        let now = now_iso();
        let detail: String = detail.chars().take(200).collect();
        activity.push(json!({"at": now, "kind": kind, "detail": detail}));
        let from = activity.len().saturating_sub(ACTIVITY_KEPT);
        self.g_patch(
            AGENT_SESSIONS,
            session,
            &json!({"activity": activity[from..], "last_activity_at": now,
                    "activity_count": s["activity_count"].as_i64().unwrap_or(0) + 1}),
        )
        .await
    }

    /// The session behind a wrapped principal, or the refusal a direct session gets (C-28).
    pub fn require_wrapped(p: &Principal) -> Result<String> {
        match &p.session {
            Some(s) => Ok(format!("{AGENT_SESSIONS}/{s}")),
            None => Err(StoreError::Invalid(WRAP_REFUSAL.into())),
        }
    }

    // ------------------------------------------------------------------ service identity

    /// Bind a Kubernetes service account to an agent user the caller manages, so a CLI
    /// running inside the cluster signs in as that agent with its service identity (C-25).
    /// `None` removes the binding.
    pub async fn set_agent_service_account(
        &self,
        by: &Principal,
        agent: &str,
        service_account: Option<&str>,
    ) -> Result<Value> {
        if !by.is_human() {
            return Err(StoreError::Invalid(
                "only a signed-in human can bind a service account".into(),
            ));
        }
        let managed = self.list_agent_users(by).await?;
        if !managed.iter().any(|a| a["key"] == json!(agent)) {
            return Err(StoreError::Invalid(format!(
                "you do not manage agent user `{agent}`"
            )));
        }
        if let Some(sa) = service_account {
            let parts: Vec<&str> = sa.split(':').collect();
            if parts.len() != 4
                || parts[0] != "system"
                || parts[1] != "serviceaccount"
                || parts[2].is_empty()
                || parts[3].is_empty()
            {
                return Err(StoreError::Invalid(
                    "a service account is named system:serviceaccount:<namespace>:<name>".into(),
                ));
            }
            let taken = self
                .g_aql(
                    "FOR u IN @@u FILTER u.service_account == @sa AND u._key != @k RETURN u._key",
                    json!({"@u": crate::identity::REMOTE_AGENTS, "sa": sa, "k": agent}),
                )
                .await?;
            if !taken.is_empty() {
                return Err(StoreError::Conflict(format!(
                    "service account {sa} is already bound to another agent user"
                )));
            }
        }
        self.g_patch(
            crate::identity::REMOTE_AGENTS,
            agent,
            &json!({"service_account": service_account}),
        )
        .await
        .map(|u| crate::identity::public_user(&u))
    }

    /// The agent user a verified Kubernetes service account signs in as. The caller has
    /// already had the cluster verify the token; being inside the cluster grants nothing by
    /// itself, and an account bound to no agent user is refused.
    pub async fn principal_for_service_account(&self, username: &str) -> Result<Principal> {
        let unauth = || StoreError::Invalid("invalid or expired token".into());
        let rows = self
            .g_aql(
                "FOR u IN @@u FILTER u.service_account == @sa AND u.disabled != true LIMIT 1 RETURN u",
                json!({"@u": crate::identity::REMOTE_AGENTS, "sa": username}),
            )
            .await?;
        let u = rows.into_iter().next().ok_or_else(unauth)?;
        let key = u["_key"].as_str().unwrap_or_default().to_string();
        let acts_for = self
            .g_aql(
                "FOR e IN @@a FILTER e._from == @u LIMIT 1 RETURN e._to",
                json!({"@a": crate::identity::ACTS_FOR, "u": u["_id"]}),
            )
            .await?
            .first()
            .and_then(Value::as_str)
            .map(str::to_string);
        // the human behind the agent must still be active
        if let Some(crate::Owner::User(h)) = acts_for.as_deref().and_then(crate::Owner::from_id) {
            let hu = self
                .g_get(crate::identity::USERS, &h)
                .await?
                .ok_or_else(unauth)?;
            if hu["disabled"] == true {
                return Err(unauth());
            }
        }
        Ok(Principal {
            user: key,
            kind: UserKind::Agent,
            acts_for,
            via: crate::identity::AuthVia::Pat,
            scope: Some(TokenScope {
                projects: None,
                permission: Permission::Write,
                work_item: None,
            }),
            is_admin: false,
            display_name: u["display_name"].as_str().unwrap_or_default().to_string(),
            token_id: None,
            session: None,
        })
    }

    // ------------------------------------------------------------------ the queue

    /// Check what an item must name before it enters the queue (H-6): a target node, and
    /// acceptance tests that exist. Acceptance tests left out are taken from the target: its
    /// tests, and the requirements that apply to it. Returns them, qualified.
    pub async fn check_new_work(
        &self,
        target: Option<&str>,
        acceptance: &[String],
        by_person: bool,
    ) -> Result<Vec<String>> {
        let target = target.map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| {
            StoreError::Invalid(
                "a work item names its target node (`target`: collection/key, or projects/<id> for the whole project)".into(),
            )
        })?;
        if !target.contains('/') {
            return Err(StoreError::Invalid(format!(
                "target `{target}` is not a node id (collection/key)"
            )));
        }
        let target = self.db.qid(target)?;
        // the target is a node of a type the ontology has (H-6): `symbols/x` names nothing.
        // That the node itself exists is not asked, because planning work is queued about
        // nodes that are still to be made (D-098)
        let coll = coll_of(&target);
        if kodehub_core::ontology::ontology().node(coll).is_none() {
            return Err(StoreError::Invalid(format!(
                "target `{target}`: `{coll}` is not a type of node (a target is contexts/…, containers/…, components/…, code/…, tests/…, requirements/… or projects/<id>)"
            )));
        }
        let mut out: Vec<String> = Vec::new();
        for a in acceptance {
            let id = self.db.qid(a.trim())?;
            if !ACCEPTANCE.contains(&coll_of(&id)) {
                return Err(StoreError::Invalid(format!(
                    "acceptance test `{a}` must be a test, a requirement or a use case (tests/…, requirements/…, use_cases/…)"
                )));
            }
            self.get_node(&id).await.map_err(|_| {
                StoreError::Invalid(format!("acceptance test `{a}` does not exist"))
            })?;
            if !out.contains(&id) {
                out.push(id);
            }
        }
        if out.is_empty() {
            // nothing named: what already decides the target is right. Its own tests, and
            // the requirements that apply to it or to what it is inside, up to its context.
            // What applies to the whole project (its hard rules, its decisions) still
            // applies to every change (it is inherited); it is not copied into every item,
            // or an item about one function would name every project requirement. Only a
            // target with nothing nearer takes the project's.
            let chain = self
                .ancestors(&target)
                .await
                .unwrap_or_else(|_| vec![target.clone()]);
            let rows = self
                .aql(
                    "LET tests = (FOR e IN @@tested_with FILTER e._from == @t RETURN e._to)
                     LET near = (FOR e IN @@applies_to FILTER e._to IN @chain
                         AND PARSE_IDENTIFIER(e._to).collection != 'projects' RETURN e._from)
                     LET nearer = UNION_DISTINCT(tests, near)
                     RETURN LENGTH(nearer) > 0 ? nearer
                       : UNIQUE(FOR e IN @@applies_to FILTER e._to IN @chain RETURN e._from)",
                    json!({"t": target, "chain": chain}),
                )
                .await
                .unwrap_or_default();
            out = rows
                .first()
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            out.sort();
        }
        // a person asking for the first code or the first test of a node that nothing
        // decides yet is the one case with nothing to name: the person who asked accepts
        // the result (D-098). Agents and tokens always name or inherit acceptance tests.
        if out.is_empty() && !by_person {
            return Err(StoreError::Invalid(format!(
                "a work item names its acceptance tests (`acceptance_tests`: ids of tests, requirements or use cases). `{target}` has no tests and no requirements to take them from"
            )));
        }
        Ok(out)
    }

    /// The highest-priority item of a project that could be claimed now. Nothing is claimed.
    /// For a session, the review of a change it handed in itself is left out: it cannot
    /// take it.
    pub async fn next_work(
        &self,
        project: &str,
        agent_type: Option<&str>,
        session: Option<&str>,
    ) -> Result<Option<Value>> {
        let types: Vec<String> = agent_type.map(|t| vec![t.to_string()]).unwrap_or_default();
        if self.claims_stopped(project).await?.is_some() {
            return Ok(None);
        }
        for w in self
            .claimable(&types, 200)
            .await?
            .into_iter()
            .filter(|w| w["project"] == json!(project) && Self::agent_work(w))
        {
            if let Some(s) = session {
                if self.is_own_change(&w, s).await? {
                    continue;
                }
            }
            return Ok(Some(w));
        }
        Ok(None)
    }

    /// Work an agent does (not a build, a test run or another container job).
    fn agent_work(w: &Value) -> bool {
        !crate::queue::CONTAINER_TYPES.contains(&w["agent_type"].as_str().unwrap_or(""))
    }

    /// Claim a work item for an agent session: the named one, or the next. The claim is a
    /// lease that the session's heartbeat renews.
    pub async fn claim_for_session(
        &self,
        project: &str,
        session: &str,
        work_item: Option<&str>,
        agent_type: Option<&str>,
    ) -> Result<Option<Value>> {
        let s = self.agent_session(key_of(session)).await?;
        let lease = s["heartbeat_secs"].as_i64().unwrap_or(30).max(1) * MISSED_HEARTBEATS;
        let types: Vec<String> = agent_type.map(|t| vec![t.to_string()]).unwrap_or_default();
        if let Some(why) = self.claims_stopped(project).await? {
            return Err(StoreError::Conflict(why));
        }
        let candidates = self.claimable(&types, 200).await?;
        for w in candidates
            .iter()
            .filter(|w| w["project"] == json!(project) && Self::agent_work(w))
        {
            if work_item.is_some_and(|k| w["_key"] != json!(key_of(k))) {
                continue;
            }
            // blind review: the session that handed a change in does not review it
            if self.is_own_change(w, session).await? {
                if work_item.is_some() {
                    return Err(StoreError::Conflict(format!(
                        "work item {} is the review of a change this session handed in: \
                         another session reviews it",
                        w["_key"].as_str().unwrap_or("")
                    )));
                }
                continue;
            }
            if let Some(c) = self.try_claim(w, session, lease).await? {
                return Ok(Some(c));
            }
        }
        match work_item {
            None => Ok(None),
            Some(k) => {
                let w = self.work_item(key_of(k)).await?;
                if w["project"] != json!(project) {
                    return Err(StoreError::NotFound(format!("work item {k}")));
                }
                Err(StoreError::Conflict(match w["state"].as_str() {
                    Some("claimed") => format!(
                        "work item {k} is claimed by {} until {}",
                        w["owner"].as_str().unwrap_or("another agent"),
                        w["lease_expires"].as_str().unwrap_or("?")
                    ),
                    Some("queued") => format!("work item {k} waits for work it depends on"),
                    st => format!(
                        "work item {k} is {} and cannot be claimed",
                        st.unwrap_or("?")
                    ),
                }))
            }
        }
    }

    /// Mark a node as suspicious or needing follow-up (H-7): a work item about it enters the
    /// queue. Its acceptance tests are the node's own tests and requirements, when it has any.
    pub async fn flag_node(
        &self,
        project: &str,
        node: &str,
        reason: &str,
        kind: &str,
        by: &str,
    ) -> Result<Value> {
        let node = self.db.qid(node)?;
        self.get_node(&node).await?;
        if reason.trim().is_empty() {
            return Err(StoreError::Invalid("a flag says why (`reason`)".into()));
        }
        let (agent_type, wkind, priority) = match kind {
            "" | "follow_up" => ("coding", "follow_up", crate::queue::PRIORITY_NORMAL),
            "security" => ("coding", "security_follow_up", crate::queue::PRIORITY_HIGH),
            "next_level_tests" => (
                "test_author",
                "next_level_tests",
                crate::queue::PRIORITY_NORMAL,
            ),
            other => {
                return Err(StoreError::Invalid(format!(
                    "flag kind `{other}` is not one of follow_up, security, next_level_tests"
                )))
            }
        };
        let acceptance = self.check_new_work(Some(&node), &[], true).await?;
        let w = self
            .enqueue(&NewWorkItem {
                project: project.to_string(),
                agent_type: agent_type.into(),
                kind: wkind.into(),
                target: Some(node.clone()),
                priority,
                task: json!({"flag": {"node": node, "reason": reason.trim(), "kind": wkind, "by": by}}),
                requested_by: Some(by.to_string()),
                title: Some(format!("{} {}", wkind.replace('_', " "), node)),
                acceptance_tests: acceptance,
                ..Default::default()
            })
            .await?;
        self.patch_work_item(
            w["_key"].as_str().unwrap_or_default(),
            json!({"flagged_by": by}),
        )
        .await
    }

    // ------------------------------------------------------------------ locks

    /// Live locks of a project: who holds which node, until when.
    pub async fn list_locks(&self, project: &str) -> Result<Vec<Value>> {
        self.end_expired_leases().await?;
        self.g_aql(
            "FOR l IN @@l FILTER l.project == @p AND l.lease_expires > @now SORT l.node
               RETURN UNSET(l, '_rev', '_id')",
            json!({"@l": LOCKS, "p": project, "now": now_iso()}),
        )
        .await
    }

    /// Node ids a lock on `node` would collide with: the node, what contains it and what it
    /// contains. (The project node is not lockable and is left out.)
    pub(crate) fn lock_span(tree: &TreeIndex, node: &str) -> BTreeSet<String> {
        let mut span: BTreeSet<String> = tree
            .ancestors(node)
            .into_iter()
            .filter(|n| LOCKABLE.contains(&coll_of(n)))
            .collect();
        span.extend(tree.descendants(node));
        span.insert(node.to_string());
        span
    }

    /// Lock identity nodes for an agent session, all or none. A node that another session
    /// holds (itself, or through a lock above or below it) refuses the whole call and says
    /// who holds it. With `extend`, renew locks the session already holds.
    pub async fn lock_nodes(
        &self,
        project: &str,
        session: &str,
        by: &Principal,
        nodes: &[String],
        work_item: Option<&str>,
        extend: bool,
    ) -> Result<Vec<Value>> {
        if nodes.is_empty() {
            return Err(StoreError::Invalid(
                "name the nodes to lock (`nodes`)".into(),
            ));
        }
        let s = self.agent_session(key_of(session)).await?;
        let lease = s["lease_expires"].clone();
        let tree = self.tree(None).await?;
        let now = now_iso();
        let mut ids = Vec::new();
        for n in nodes {
            let id = self.db.qid(n.trim())?;
            if !LOCKABLE.contains(&coll_of(&id)) {
                return Err(StoreError::Invalid(format!(
                    "`{n}` cannot be locked: locks are on contexts, containers, components, code and tests"
                )));
            }
            self.get_node(&id)
                .await
                .map_err(|_| StoreError::NotFound(format!("node {n}")))?;
            ids.push(id);
        }
        let live = self.list_locks(project).await?;
        for id in &ids {
            let span = Self::lock_span(&tree, id);
            if let Some(l) = live.iter().find(|l| {
                !Self::holds(l, session) && span.contains(l["node"].as_str().unwrap_or(""))
            }) {
                return Err(StoreError::Conflict(format!(
                    "{id} is locked: {} holds {} (session {}) until {}{}. Ask what it is doing by opening a negotiation about the node (`kodehub negotiate`, POST /api/workflow/negotiations), or wait",
                    l["agent_name"].as_str().filter(|n| !n.is_empty()).or(l["agent"].as_str()).unwrap_or("another agent"),
                    l["node"].as_str().unwrap_or(""),
                    l["holder"].as_str().unwrap_or(""),
                    l["lease_expires"].as_str().unwrap_or("?"),
                    l["work_item"].as_str().map(|w| format!(" for work item {w}")).unwrap_or_default(),
                )));
            }
            if extend
                && !live
                    .iter()
                    .any(|l| l["holder"] == json!(session) && l["node"] == json!(id))
            {
                return Err(StoreError::Conflict(format!(
                    "{id} is not locked by this session, so there is nothing to renew"
                )));
            }
        }
        let mut out = Vec::new();
        for id in &ids {
            let doc = json!({
                "_key": lock_key(id), "node": id, "project": project, "holder": session,
                "agent": by.id(), "agent_name": by.display_name,
                "work_item": work_item.map(key_of), "lease_expires": lease, "locked_at": now,
            });
            // one document per node: a lock another session took in the meantime stays
            let rows = self
                .g_aql(
                    "UPSERT {_key: @k} INSERT @doc
                       UPDATE ((OLD.holder == @h OR OLD.lease_expires <= @now)
                               ? MERGE(@doc, {locked_at: (OLD.holder == @h ? OLD.locked_at : @now)}) : {})
                       IN @@l OPTIONS {mergeObjects: false}
                     RETURN NEW",
                    json!({"@l": LOCKS, "k": lock_key(id), "doc": doc, "h": session, "now": now}),
                )
                .await?;
            let l = rows.into_iter().next().unwrap_or(Value::Null);
            // (a session a negotiation let in works under the holder's lock, which stays)
            if !Self::holds(&l, session) {
                return Err(StoreError::Conflict(format!(
                    "{id} was locked by {} a moment ago",
                    l["agent"].as_str().unwrap_or("another agent")
                )));
            }
            let mut l = l;
            if let Some(o) = l.as_object_mut() {
                o.remove("_rev");
                o.remove("_id");
            }
            out.push(l);
        }
        Ok(out)
    }

    /// True when the lock is the session's: it holds it, or a negotiation let it work under
    /// it (both change independently and merge afterwards, H-12).
    fn holds(lock: &Value, session: &str) -> bool {
        lock["holder"] == json!(session)
            || lock["shared_with"]
                .as_array()
                .is_some_and(|a| a.contains(&json!(session)))
    }

    /// True when the session holds a live lock on the node or on something that contains it.
    fn covered(locks: &[Value], tree: &TreeIndex, session: &str, node: &str) -> bool {
        let up = tree.ancestors(node);
        locks
            .iter()
            .any(|l| Self::holds(l, session) && up.iter().any(|n| l["node"] == json!(n)))
    }

    /// A lock binds everyone who writes through the hub, not only CLI-wrapped agents (F-2,
    /// H-8): a proposed version of `node` is refused while another holder has a live lock on
    /// the node or on something that contains it. The work item's own session (the one that
    /// claimed it or handed it in) and a session a negotiation let in are not "another".
    pub(crate) async fn refuse_locked_by_another(
        &self,
        tree: &TreeIndex,
        node: &str,
        work_item: &Value,
    ) -> Result<()> {
        let project = self.db.require_project()?;
        let locks = self.list_locks(&project).await?;
        if locks.is_empty() {
            return Ok(());
        }
        let up = tree.ancestors(node);
        let mine: Vec<&str> = ["owner", "submitted_by"]
            .iter()
            .filter_map(|k| work_item[*k].as_str())
            .collect();
        for l in locks
            .iter()
            .filter(|l| up.iter().any(|n| l["node"] == json!(n)))
        {
            if mine.iter().any(|s| Self::holds(l, s)) {
                continue;
            }
            return Err(StoreError::Conflict(format!(
                "{node} is locked: {} holds {} (session {}) until {}{}. Nothing may change it \
                 until the lock is released or its lease runs out; open a negotiation about \
                 the node to ask what the holder is doing",
                l["agent_name"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .or(l["agent"].as_str())
                    .unwrap_or("another agent"),
                l["node"].as_str().unwrap_or(""),
                l["holder"].as_str().unwrap_or(""),
                l["lease_expires"].as_str().unwrap_or("?"),
                l["work_item"]
                    .as_str()
                    .map(|w| format!(" for work item {w}"))
                    .unwrap_or_default(),
            )));
        }
        Ok(())
    }

    // ------------------------------------------------------------------ checkout

    /// A code or test node of the current release as a file: path, content, hash.
    pub async fn node_file(&self, tree: &TreeIndex, node: &str) -> Result<Option<Value>> {
        let Some(version) = tree.version(node) else {
            return Ok(None);
        };
        let ident = self.get_node(node).await?;
        let v = self.get_node(version).await?;
        Ok(leaf_file(tree, node, &ident, &v))
    }

    /// The nodes a session has locked, as files (C-3). `have` maps node ids to the hash of
    /// the file the caller already holds: only files that differ are returned (H-9). When
    /// the caller's Merkle `root` equals the hub's, nothing is compared further.
    pub async fn checkout(
        &self,
        project: &str,
        session: &str,
        nodes: &[String],
        have: &BTreeMap<String, String>,
        root: Option<&str>,
    ) -> Result<Value> {
        let tree = self.tree(None).await?;
        let locks = self.list_locks(project).await?;
        let mine: Vec<String> = locks
            .iter()
            .filter(|l| l["holder"] == json!(session))
            .filter_map(|l| l["node"].as_str().map(str::to_string))
            .collect();
        let wanted: Vec<String> = if nodes.is_empty() {
            mine
        } else {
            let mut w = Vec::new();
            for n in nodes {
                let id = self.db.qid(n.trim())?;
                if !Self::covered(&locks, &tree, session, &id) {
                    return Err(StoreError::Conflict(format!(
                        "{id} is not locked by this session: lock it before checking it out"
                    )));
                }
                w.push(id);
            }
            w
        };
        // a lock on a component (or above) covers the code and tests inside it
        let mut leaves: BTreeSet<String> = BTreeSet::new();
        for n in &wanted {
            if matches!(coll_of(n), "code" | "tests") {
                leaves.insert(n.clone());
            } else {
                leaves.extend(
                    tree.descendants(n)
                        .into_iter()
                        .filter(|d| matches!(coll_of(d), "code" | "tests")),
                );
            }
        }
        // work this session took up again (a change sent back for rework): its files are
        // the change as it was handed in, new nodes included, not the release's
        let mut handed = self.handed_in_files(project, session, &tree).await?;
        for (n, f) in &handed {
            if f["new"] == true {
                let component = format!("components/{}", f["component"].as_str().unwrap_or(""));
                if tree
                    .ancestors(&component)
                    .iter()
                    .any(|a| wanted.contains(a))
                {
                    leaves.insert(n.clone());
                }
            }
        }
        let mut files = Vec::new();
        let mut hashes: BTreeMap<String, String> = BTreeMap::new();
        for n in &leaves {
            if let Some(f) = handed.remove(n) {
                hashes.insert(
                    n.clone(),
                    f["hash"].as_str().unwrap_or_default().to_string(),
                );
                files.push(f);
                continue;
            }
            if let Some(f) = self.node_file(&tree, n).await? {
                hashes.insert(
                    n.clone(),
                    f["hash"].as_str().unwrap_or_default().to_string(),
                );
                files.push(f);
            }
        }
        let hub_root = nodefile::merkle_root(&hashes);
        let matched = root.is_some_and(|r| r == hub_root);
        let mut unchanged = Vec::new();
        let mut differ = Vec::new();
        for f in files {
            let node = f["node"].as_str().unwrap_or_default().to_string();
            if matched || have.get(&node).is_some_and(|h| f["hash"] == json!(h)) {
                unchanged.push(node);
            } else {
                differ.push(f);
            }
        }
        Ok(json!({"files": differ, "unchanged": unchanged, "root": hub_root, "match": matched}))
    }

    // ------------------------------------------------------------------ submit

    /// Submit changed files for a work item the session claimed (H-14, H-15, H-22, C-7,
    /// C-8). Everything is checked before anything is written: the claim, a lock on every
    /// node touched, that each file reads as one item, and (when `done`) that code comes
    /// with unit tests. A file equal to the node's current version changes nothing, so a
    /// round trip with no edits writes nothing at all.
    pub async fn submit_change(
        &self,
        project: &str,
        session: &str,
        by: &Principal,
        work_item: &str,
        files: &[SubmitFile],
        done: bool,
    ) -> Result<Value> {
        let wi = key_of(work_item).to_string();
        let w = self.work_item(&wi).await?;
        if w["project"] != json!(project) {
            return Err(StoreError::NotFound(format!("work item {wi}")));
        }
        let now = now_iso();
        if w["state"] != "claimed"
            || w["owner"] != json!(session)
            || w["lease_expires"].as_str().unwrap_or("") < now.as_str()
        {
            return Err(StoreError::Conflict(format!(
                "work item {wi} is not claimed by this session: claim it before submitting"
            )));
        }
        let tree = self.tree(None).await?;
        let locks = self.list_locks(project).await?;
        let mut questions: Vec<Value> = Vec::new();
        let mut unchanged: Vec<String> = Vec::new();
        let mut proposals: Vec<(String, ProposeVersion, Kind)> = Vec::new();
        let author = by.id();
        // a change taken up again: the new nodes it handed in before are known by their file
        let handed = if w["proposal"].is_object() {
            self.handed_in_files(project, session, &tree).await?
        } else {
            BTreeMap::new()
        };
        for f in files {
            let Some(language) = nodefile::language_of(&f.path) else {
                questions.push(json!({"file": f.path, "question": "the hub keeps no files of this type (it knows source, configuration and script files by their name). Which node is it, and in which language?"}));
                continue;
            };
            // a new file whose item already exists by name is a change to that node
            let parsed = nodefile::parse(language, &f.content);
            let mut node = match &f.node {
                Some(n) => Some(self.db.qid(n.trim())?),
                None => None,
            };
            // the name a new node gets: the whole name its file carries
            // (`pkg__module__item.rs` is `pkg::module::item`), else the item's own
            let named = parsed
                .as_ref()
                .map(|p| nodefile::name_from_file(&f.path, &p.name));
            if node.is_none() && f.component.is_some() {
                if let (Some(p), Some(named)) = (&parsed, &named) {
                    let rows = self
                        .aql(
                            "FOR s IN UNION((FOR x IN @@code RETURN x), (FOR x IN @@tests RETURN x))
                               FILTER s.language == @l AND (s.display_name == @n OR s.display_name LIKE @suffix)
                               RETURN {id: s._id, name: s.display_name}",
                            json!({"l": language, "n": p.name,
                                   "suffix": format!("%::{}", p.name)}),
                        )
                        .await?;
                    // the node of exactly that name; else, when the file carries only the
                    // item's own name, the one node that ends in it
                    let exact: Vec<&Value> =
                        rows.iter().filter(|r| r["name"] == json!(named)).collect();
                    if exact.len() == 1 {
                        node = exact[0]["id"].as_str().map(str::to_string);
                    } else if *named == p.name && rows.len() == 1 {
                        node = rows[0]["id"].as_str().map(str::to_string);
                    }
                }
            }
            // a new node of this change, handed in before and not accepted yet
            if let Some(h) = node
                .as_ref()
                .and_then(|id| handed.get(id))
                .filter(|h| h["new"] == true)
            {
                let id = node.clone().unwrap_or_default();
                let component = format!("components/{}", h["component"].as_str().unwrap_or(""));
                if !Self::covered(&locks, &tree, session, &component) {
                    return Err(StoreError::Conflict(format!(
                        "{}: you have not locked {component}. Lock the component a new node goes into",
                        f.path
                    )));
                }
                // (a file sent again exactly as it was handed in is proposed again and
                // changes nothing: one proposal per node, D-131)
                let Some(p) = parsed else {
                    questions.push(json!({"file": f.path, "question": format!("this file does not read as one {} item (a function, type or test). What should {id} become?", language.as_str())}));
                    continue;
                };
                let before = &w["proposal"]["proposals"][key_of(&id)];
                let list = |k: &str| -> Vec<String> {
                    before[k]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let kind = if coll_of(&id) == "tests" {
                    Kind::Test
                } else {
                    p.kind
                };
                proposals.push((
                    id.clone(),
                    ProposeVersion {
                        symbol: None,
                        display_name: before["display_name"].as_str().map(str::to_string),
                        kind: Some(kind),
                        language: Some(language),
                        signature: p.signature,
                        body: p.body,
                        component: h["component"].as_str().map(str::to_string),
                        tests_for: list("tests_for"),
                        verifies: list("verifies"),
                        by: Some(author.clone()),
                        ..Default::default()
                    },
                    kind,
                ));
                continue;
            }
            match node {
                Some(id) => {
                    if !matches!(coll_of(&id), "code" | "tests") {
                        return Err(StoreError::Invalid(format!(
                            "{}: `{id}` is not a code or test node",
                            f.path
                        )));
                    }
                    if !Self::covered(&locks, &tree, session, &id) {
                        return Err(StoreError::Conflict(format!(
                            "{}: you have not locked {id}. Lock a node before you change it",
                            f.path
                        )));
                    }
                    // compared with the release, not with what was handed in before: a
                    // file sent again with the same edit is the same proposal again (D-131)
                    let Some(current) = self.node_file(&tree, &id).await? else {
                        return Err(StoreError::NotFound(format!(
                            "{id} is not in the current release"
                        )));
                    };
                    if current["hash"] == json!(nodefile::file_hash(&f.content)) {
                        unchanged.push(id);
                        continue;
                    }
                    // a node kept whole is its file, whatever the language
                    let parsed = if current["whole"] == true {
                        Some(nodefile::parse_whole(&f.content))
                    } else {
                        parsed
                    };
                    let Some(p) = parsed else {
                        questions.push(json!({"file": f.path, "question": format!("this file does not read as one {} item (a function, type or test). What should {id} become?", language.as_str())}));
                        continue;
                    };
                    let kind = if coll_of(&id) == "tests" {
                        Kind::Test
                    } else {
                        p.kind
                    };
                    proposals.push((
                        id.clone(),
                        ProposeVersion {
                            symbol: Some(id),
                            signature: p.signature,
                            body: p.body,
                            by: Some(author.clone()),
                            ..Default::default()
                        },
                        kind,
                    ));
                }
                None => {
                    let Some(component) = &f.component else {
                        questions.push(json!({"file": f.path, "question": "which node is this file? Name its node, or for a new node the component it belongs to (`kodehub new-file <path> --component <component>`, or `kodehub move-file <old> <new>` if it was renamed)"}));
                        continue;
                    };
                    let cid = self.db.qid(&if component.contains('/') {
                        component.clone()
                    } else {
                        format!("components/{component}")
                    })?;
                    if !Self::covered(&locks, &tree, session, &cid) {
                        return Err(StoreError::Conflict(format!(
                            "{}: you have not locked {cid}. Lock the component a new node goes into",
                            f.path
                        )));
                    }
                    let Some(p) = parsed else {
                        questions.push(json!({"file": f.path, "question": format!("this file does not read as one {} item (a function, type or test). What is it?", language.as_str())}));
                        continue;
                    };
                    // a file kept whole is named by its file name (`app__src__x.ts` is
                    // `app/src/x.ts`); a decomposed item by the item it declares
                    let mut p = p;
                    if p.kind == Kind::Module {
                        let file = f.path.rsplit('/').next().unwrap_or(&f.path);
                        p.name = file.replace("__", "/");
                    } else if let Some(named) = named {
                        // named like its neighbours, so the next import of the repository
                        // finds this node under the name it gives the item
                        p.name = named;
                    }
                    proposals.push((
                        format!("new:{}", p.name),
                        ProposeVersion {
                            symbol: None,
                            display_name: Some(p.name.clone()),
                            kind: Some(p.kind),
                            language: Some(language),
                            signature: p.signature,
                            body: p.body,
                            component: Some(key_of(&cid).to_string()),
                            tests_for: f.tests_for.iter().map(|t| key_of(t).to_string()).collect(),
                            verifies: f.verifies.iter().map(|t| key_of(t).to_string()).collect(),
                            by: Some(author.clone()),
                            ..Default::default()
                        },
                        p.kind,
                    ));
                }
            }
        }
        let existing = if w["proposal"].is_object() {
            w["proposal"]["proposals"]
                .as_object()
                .cloned()
                .unwrap_or_default()
        } else {
            Default::default()
        };
        if !questions.is_empty() {
            return Ok(
                json!({"accepted": false, "changed": [], "unchanged": unchanged,
                             "questions": questions, "flagged": [],
                             "state": w["proposal"]["state"]}),
            );
        }
        if proposals.is_empty() && existing.is_empty() {
            if w["agent_type"] == crate::docs::DOC_AGENT {
                // documentation work has no files: the document itself is the hand-in (DOC-8)
                return Err(StoreError::Invalid(format!(
                    "work item {wi} is documentation work: it is finished by writing the \
                     document of {} with `write_document`, not by submitting files",
                    w["target"].as_str().unwrap_or("its node")
                )));
            }
            // nothing changed: nothing is written (C-8)
            return Ok(
                json!({"accepted": true, "changed": [], "unchanged": unchanged,
                             "questions": [], "flagged": [], "state": null}),
            );
        }
        if done {
            // H-15: code comes with unit tests, in the same submission
            let code = proposals.iter().any(|(_, _, k)| *k != Kind::Test)
                || existing.values().any(|x| x["kind"] != "test");
            let tests = proposals.iter().any(|(_, _, k)| *k == Kind::Test)
                || existing.values().any(|x| x["kind"] == "test");
            if code && !tests {
                return Err(StoreError::Invalid(
                    "a code submission needs unit tests: submit the tests for what you changed in the same submission (a new or changed test file), then submit again".into(),
                ));
            }
        }
        if !w["proposal"].is_object() {
            let title = w["title"].as_str().unwrap_or("change").to_string();
            self.open_proposal(
                &wi,
                &title,
                "Submitted through the Kodehub CLI.",
                &[],
                &author,
            )
            .await?;
            self.set_plan(
                &wi,
                json!({"summary": format!("{title} (submitted through the CLI)"), "changes": []}),
                &author,
            )
            .await?;
            for to in [ProposalState::Approved, ProposalState::Building] {
                self.transition(&wi, to, &author, "submitted through the CLI")
                    .await?;
            }
        }
        let mut changed = Vec::new();
        for (_, pv, _) in &proposals {
            let p = self.propose_version(&wi, pv).await?;
            changed.push(p["node"].as_str().unwrap_or_default().to_string());
        }
        let mut flagged: Vec<String> = Vec::new();
        let mut state = self.get_proposal(&wi).await?["state"].clone();
        if done {
            let p = self.get_proposal(&wi).await?;
            // every changed code node needs the next level of testing (H-15)
            flagged = p["proposals"]
                .as_object()
                .map(|o| {
                    o.values()
                        .filter(|x| x["kind"] != "test")
                        .filter_map(|x| x["node"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            flagged.sort();
            if p["state"] == "building" {
                state = self
                    .transition(
                        &wi,
                        ProposalState::Reviewing,
                        &author,
                        "submitted for review and tests",
                    )
                    .await?["state"]
                    .clone();
            }
            self.patch_proposal(
                &wi,
                json!({"needs_next_level_tests": flagged, "submitted_at": now, "submitted_by": author,
                       "submitted_session": session, "rework": null, "waiting_for": null}),
            )
            .await?;
            if !flagged.is_empty() && w["next_level_item"].is_null() {
                let acceptance: Vec<String> = w["acceptance_tests"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let follow = self
                    .enqueue(&NewWorkItem {
                        project: project.to_string(),
                        agent_type: "test_author".into(),
                        kind: "next_level_tests".into(),
                        target: w["target"].as_str().map(str::to_string),
                        task: json!({"flag": {"kind": "next_level_tests", "nodes": flagged, "by": author,
                                              "reason": format!("changed by work item {wi}: needs the next level of testing")}}),
                        depends_on: vec![wi.clone()],
                        requested_by: Some(author.clone()),
                        title: Some(format!("next level tests after {wi}")),
                        acceptance_tests: acceptance.clone(),
                        ..Default::default()
                    })
                    .await?;
                self.patch_work_item(
                    follow["_key"].as_str().unwrap_or_default(),
                    json!({"flagged_by": author}),
                )
                .await?;
                self.patch_work_item(&wi, json!({"next_level_item": follow["_key"]}))
                    .await?;
            }
            // the work is handed in: the item leaves the claimable queue and waits for the
            // hub's review and tests (it settles when the proposal does)
            self.patch_work_item(
                &wi,
                json!({"state": "in_review", "owner": null, "lease_expires": null,
                       "submitted_by": session}),
            )
            .await?;
            // the locks taken for this work go with it: the session edits these nodes no
            // more, and a session that lives on (an interactive agent) would otherwise hold
            // them through the whole review
            self.g_aql(
                "FOR l IN @@l FILTER l.project == @p AND l.holder == @h AND l.work_item == @w
                   REMOVE l IN @@l",
                json!({"@l": LOCKS, "p": project, "h": session, "w": wi}),
            )
            .await?;
        }
        Ok(
            json!({"accepted": true, "changed": changed, "unchanged": unchanged, "questions": [],
                  "flagged": flagged, "state": state}),
        )
    }

    /// Test results an agent reports for a work item it claimed or submitted. They are kept
    /// as the agent's report; formal runs by the hub still decide acceptance.
    pub async fn report_test_results(
        &self,
        project: &str,
        session: &str,
        work_item: &str,
        results: &[Value],
        platform: Option<&str>,
    ) -> Result<Value> {
        let wi = key_of(work_item).to_string();
        let w = self.work_item(&wi).await?;
        if w["project"] != json!(project) {
            return Err(StoreError::NotFound(format!("work item {wi}")));
        }
        if w["owner"] != json!(session) && w["submitted_by"] != json!(session) {
            return Err(StoreError::Conflict(format!(
                "work item {wi} is not this session's: claim it before reporting on it"
            )));
        }
        let mut kept = w["agent_test_reports"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let (mut passed, mut failed) = (0, 0);
        let mut rows = Vec::new();
        for r in results {
            let status = match r["status"].as_str() {
                Some("passed" | "pass") => {
                    passed += 1;
                    "passed"
                }
                Some("failed" | "fail") => {
                    failed += 1;
                    "failed"
                }
                other => {
                    return Err(StoreError::Invalid(format!(
                        "a result's status is passed or failed (got {})",
                        other.unwrap_or("nothing")
                    )))
                }
            };
            let test = r["test"]
                .as_str()
                .filter(|t| !t.is_empty())
                .ok_or_else(|| StoreError::Invalid("a result names its test (`test`)".into()))?;
            let output: String = r["output"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(4000)
                .collect();
            rows.push(json!({"test": test, "status": status, "output": output}));
        }
        kept.push(
            json!({"at": now_iso(), "session": session, "platform": platform,
                         "results": rows, "formal": false}),
        );
        self.patch_work_item(&wi, json!({"agent_test_reports": kept}))
            .await?;
        Ok(json!({"recorded": rows.len(), "passed": passed, "failed": failed}))
    }
}
