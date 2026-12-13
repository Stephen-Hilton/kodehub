//! What the installation leaves to a project's own agents and workers once a change is
//! handed in (build spec A6, D-162).
//!
//! `hub_runs` says which agent roles and which test runs this installation does for a
//! project. It decides who claims queued work, and it decides the same for the two gates of
//! hard rule 6 after `kodehub submit`:
//!
//! - **Review.** Where the installation does not run the `review` role, the change is not
//!   reviewed by the hub's own agent. A `review` work item is queued for the project's own
//!   review agent. A session other than the one that handed the change in claims it, reads
//!   the change and answers through `POST /api/work-items/{key}/proposal/reviews`. That
//!   review is attested (source `project_reviewer`) and counts for hard rule 6.
//! - **Rework.** Where the installation does not run the `coding` role, a change the review
//!   or the tests send back goes into the queue again for the project's own coding agent,
//!   with the findings; its checkout holds the change as it was handed in.
//! - **Tests.** Where the installation does not run the project's tests, the formal results
//!   are the ones the project's own worker reports for the proposed versions
//!   (`POST /api/test-results` with `work_item`); the proposal waits for them.

use serde_json::{json, Value};

use crate::identity::Principal;
use crate::proposals::proposals_fingerprint;
use crate::queue::{NewWorkItem, PRIORITY_HIGH, WORK_ITEMS};
use crate::{key_of, Result, Store, StoreError};
use kodehub_core::model::now_iso;

/// `source` of a review by the project's own review agent, set by the hub and never taken
/// from a request.
pub const PROJECT_REVIEWER: &str = "project_reviewer";
/// Kind of the work item that asks for such a review.
pub const REVIEW_CHANGE: &str = "review_change";

fn review_instructions(work_item: &str) -> String {
    format!(
        "Review the change of work item {work_item} blind: from the requirements, the proposed \
         versions and the tests only. You did not write it, and you do not ask its author.\n\
         1. `claim` this work item (a session cannot review a change it handed in).\n\
         2. `get_proposal` with work_item `{work_item}`: `proposals` holds every proposed \
         version (signature and body, `base_version` for what it replaces, `new` for a new \
         node). `get_symbol` shows a node as it is in the release.\n\
         3. Check that the change does what the work item asks, that it breaks nothing it \
         touches, and that its tests test it.\n\
         4. Answer with `submit_review`: work_item `{work_item}`, a `summary`, and `findings` \
         (each: severity blocking, major, minor or info; location; finding). No blocking or \
         major finding means the review passes. Lock nothing and submit no files."
    )
}

impl Store {
    /// The project's `blind_review` setting (spec §5.6; on by default).
    pub async fn blind_review_on(&self, project: &str) -> Result<bool> {
        Ok(self
            .setting(project, "blind_review")
            .await?
            .as_bool()
            .unwrap_or(true))
    }

    /// Queue the review of a handed-in change for the project's own review agent, once per
    /// state of the change: the item of a change that has not moved since is given back.
    pub async fn queue_project_review(&self, work_item: &str) -> Result<Value> {
        let wi = key_of(work_item).to_string();
        let w = self.work_item(&wi).await?;
        let p = &w["proposal"];
        if !p.is_object() {
            return Err(StoreError::NotFound(format!(
                "work item {wi} has no proposal"
            )));
        }
        let fingerprint = proposals_fingerprint(p);
        if let Some(k) = p["review_item"].as_str() {
            if let Some(r) = self.g_get(WORK_ITEMS, k).await? {
                let open = matches!(r["state"].as_str(), Some("queued" | "claimed"));
                if open && r["task"]["fingerprint"] == json!(fingerprint) {
                    return Ok(r);
                }
                if open {
                    // the change moved on: nobody reviews what is no longer proposed
                    self.cancel_work_item(k, "the change was handed in again")
                        .await?;
                }
            }
        }
        let project = w["project"].as_str().unwrap_or_default().to_string();
        let title = w["title"].as_str().unwrap_or(&wi).to_string();
        let acceptance: Vec<String> = w["acceptance_tests"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let release = self.still_open(&project, w["release"].as_str()).await;
        let r = self
            .enqueue(&NewWorkItem {
                project,
                agent_type: "review".into(),
                kind: REVIEW_CHANGE.into(),
                target: w["target"].as_str().map(str::to_string),
                priority: PRIORITY_HIGH,
                task: json!({"proposal": wi, "fingerprint": fingerprint,
                             "round": p["reviews"].as_array().map(|a| a.len()).unwrap_or(0) + 1,
                             "handed_in_by": p["submitted_session"],
                             "instructions": review_instructions(&wi)}),
                requested_by: Some("internal/orchestrator".into()),
                title: Some(format!("review: {title}")),
                acceptance_tests: acceptance,
                release,
                ..Default::default()
            })
            .await?;
        let key = r["_key"].as_str().unwrap_or_default().to_string();
        self.patch_proposal(&wi, json!({"review_item": key, "waiting_for": "review"}))
            .await?;
        self.log_activity(
            &wi,
            json!({"role": "orchestrator", "message": format!(
                "This installation does not run the review role for this project: review \
                 queued for the project's own review agent (work item {key})")}),
            None,
        )
        .await?;
        Ok(r)
    }

    /// True when `session` may not review the change of work item `proposal_of`: it is the
    /// session that handed the change in (or claimed it).
    pub(crate) async fn is_own_change(&self, review_item: &Value, session: &str) -> Result<bool> {
        if review_item["kind"] != REVIEW_CHANGE {
            return Ok(false);
        }
        let Some(wi) = review_item["task"]["proposal"].as_str() else {
            return Ok(false);
        };
        let Some(w) = self.g_get(WORK_ITEMS, wi).await? else {
            return Ok(false);
        };
        Ok(w["submitted_by"] == json!(session)
            || w["owner"] == json!(session)
            || w["proposal"]["submitted_session"] == json!(session))
    }

    /// True when a review of this proposal by this caller is the project's own review
    /// agent's: the caller is a session that holds the claim on the proposal's review item.
    pub async fn holds_review_of(&self, work_item: &str, by: &Principal) -> Result<bool> {
        let Some(session) = by.session.as_ref().map(|k| format!("agent_sessions/{k}")) else {
            return Ok(false);
        };
        let w = self.work_item(key_of(work_item)).await?;
        let Some(k) = w["proposal"]["review_item"].as_str() else {
            return Ok(false);
        };
        let Some(r) = self.g_get(WORK_ITEMS, k).await? else {
            return Ok(false);
        };
        Ok(r["state"] == "claimed" && r["owner"] == json!(session))
    }

    /// The review of the project's own review agent (the session that claimed the review
    /// item). It is stored as an attested review and the review item is finished. Returns
    /// the review with `passes`.
    pub async fn project_review(
        &self,
        work_item: &str,
        by: &Principal,
        findings: &[Value],
        summary: &str,
    ) -> Result<Value> {
        let wi = key_of(work_item).to_string();
        let session = by
            .session
            .as_ref()
            .map(|k| format!("agent_sessions/{k}"))
            .ok_or_else(|| {
                StoreError::Invalid("a review item is answered by an agent session".into())
            })?;
        let w = self.work_item(&wi).await?;
        let p = &w["proposal"];
        if p["state"] != "reviewing" {
            return Err(StoreError::Conflict(format!(
                "the change of work item {wi} is {}: there is nothing to review now",
                p["state"].as_str().unwrap_or("not handed in")
            )));
        }
        let k = p["review_item"].as_str().unwrap_or_default().to_string();
        let r = self
            .g_get(WORK_ITEMS, &k)
            .await?
            .filter(|r| r["state"] == "claimed" && r["owner"] == json!(session))
            .ok_or_else(|| {
                StoreError::Conflict(format!(
                    "claim the review work item of {wi} before you answer it"
                ))
            })?;
        if self.is_own_change(&r, &session).await? {
            return Err(StoreError::Invalid(
                "a change is not reviewed by the session that handed it in".into(),
            ));
        }
        if r["task"]["fingerprint"] != json!(proposals_fingerprint(p)) {
            return Err(StoreError::Conflict(format!(
                "the change of work item {wi} was handed in again since this review was \
                 queued: take the new review item"
            )));
        }
        let review = self
            .submit_review(&wi, findings, summary, &session, PROJECT_REVIEWER)
            .await?;
        let open = review["findings"]
            .as_array()
            .map(|a| a.iter().filter(|f| needs_rework(f)).count())
            .unwrap_or(0);
        self.patch_proposal(&wi, json!({"waiting_for": null}))
            .await?;
        self.log_activity(
            &wi,
            json!({"role": "reviewer", "message": format!(
                "Blind review by the project's own review agent ({}): {} finding(s), {open} need rework",
                by.display_name,
                review["findings"].as_array().map(|a| a.len()).unwrap_or(0))}),
            None,
        )
        .await?;
        self.complete_work_item(
            &k,
            &session,
            json!(summary),
            json!({"reviewed": wi, "round": review["round"], "need_rework": open}),
        )
        .await?;
        let mut out = review;
        out["passes"] = json!(open == 0);
        out["review_item"] = json!(k);
        Ok(out)
    }

    /// What the project's own review agent said about the change as it is now: `None` when
    /// it has not reviewed this state of it, else the findings that need rework.
    pub async fn project_review_verdict(&self, work_item: &str) -> Result<Option<Vec<Value>>> {
        let p = self.get_proposal(work_item).await?;
        let Some(last) = p["reviews"].as_array().and_then(|r| r.last()) else {
            return Ok(None);
        };
        if last["source"] != PROJECT_REVIEWER
            || last["fingerprint"] != json!(proposals_fingerprint(&p))
        {
            return Ok(None);
        }
        Ok(Some(
            last["findings"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(needs_rework)
                .collect(),
        ))
    }

    /// Put a handed-in work item back into the queue for the project's own coding agent,
    /// with what the review or the tests found (`task.rework`). Its proposal stays: the next
    /// checkout holds the change as it was handed in. Returns false when the item is not
    /// waiting on its proposal (somebody already took it).
    pub async fn return_for_rework(&self, work_item: &str, rework: &Value) -> Result<bool> {
        let wi = key_of(work_item).to_string();
        let w = self.work_item(&wi).await?;
        if w["state"] != "in_review" {
            return Ok(false);
        }
        let mut task = if w["task"].is_object() {
            w["task"].clone()
        } else {
            json!({"task": w["task"]})
        };
        task["rework"] = rework.clone();
        let mut hist = w["history"].as_array().cloned().unwrap_or_default();
        hist.push(json!({"at": now_iso(), "outcome": "rework_requested",
            "findings": rework["findings"].as_array().map(|a| a.len()).unwrap_or(0),
            "failing_tests": !rework["failures"].as_str().unwrap_or("").is_empty()}));
        self.g_patch(
            WORK_ITEMS,
            &wi,
            &json!({"state": "queued", "owner": null, "lease_expires": null, "task": task,
                    "history": hist, "updated_at": now_iso()}),
        )
        .await?;
        self.patch_proposal(&wi, json!({"waiting_for": "rework"}))
            .await?;
        self.log_activity(
            &wi,
            json!({"role": "orchestrator", "message":
                "Changes requested: the work item is back in the queue for the project's own \
                 coding agent, with the findings (`task.rework`)"}),
            None,
        )
        .await?;
        Ok(true)
    }

    /// The proposed versions of the work items a session holds, as checkout files: a changed
    /// node as it was handed in, and a new node under the component it was proposed for.
    /// Keyed by node id.
    pub(crate) async fn handed_in_files(
        &self,
        project: &str,
        session: &str,
        tree: &crate::tree::TreeIndex,
    ) -> Result<std::collections::BTreeMap<String, Value>> {
        use kodehub_core::model::{Kind, Language};
        use kodehub_core::nodefile;
        let mut out = std::collections::BTreeMap::new();
        let items = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.state == 'claimed' AND w.owner == @s
                     AND w.proposal != null RETURN w._key",
                json!({"@w": WORK_ITEMS, "p": project, "s": session}),
            )
            .await?;
        for k in items.iter().filter_map(Value::as_str) {
            let p = self.get_proposal(k).await?;
            for x in p["proposals"]
                .as_object()
                .cloned()
                .unwrap_or_default()
                .values()
            {
                let (Some(node), Ok(kind), Ok(language)) = (
                    x["node"].as_str(),
                    serde_json::from_value::<Kind>(x["kind"].clone()),
                    serde_json::from_value::<Language>(x["language"].clone()),
                ) else {
                    continue;
                };
                let name = x["display_name"].as_str().unwrap_or_default();
                let content = nodefile::render(
                    kind,
                    language,
                    name,
                    x["signature"].as_str().unwrap_or(""),
                    x["body"].as_str().unwrap_or(""),
                );
                let path = if x["new"] == true {
                    let Some(c) = x["component"].as_str() else {
                        continue;
                    };
                    let cid = format!("components/{c}");
                    let mut path =
                        vec![if kind == Kind::Test { "tests" } else { "src" }.to_string()];
                    let mut dirs = crate::workflow::layout_dirs(tree, &cid);
                    dirs.push(crate::arango::local_key(c).to_string());
                    path.extend(dirs);
                    path.push(nodefile::file_name(kind, language, name));
                    path.join("/")
                } else {
                    match self.node_file(tree, node).await? {
                        Some(f) => f["path"].as_str().unwrap_or_default().to_string(),
                        None => continue,
                    }
                };
                out.insert(
                    node.to_string(),
                    json!({"node": node, "path": path, "hash": nodefile::file_hash(&content),
                           "version": x["version_id"], "content": content,
                           "whole": kind == Kind::Module, "proposed": true,
                           "new": x["new"] == true, "component": x["component"],
                           "work_item": k}),
                );
            }
        }
        Ok(out)
    }
}

/// A finding that sends a change back: blocking or major, and still open.
pub fn needs_rework(f: &Value) -> bool {
    f["status"] == "open" && (f["severity"] == "blocking" || f["severity"] == "major")
}
