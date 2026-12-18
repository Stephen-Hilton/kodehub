//! Bug reports and test validity (UI review 17, D-178).
//!
//! **A bug becomes a test.** A person reports a bug or pastes an error message; the report is
//! queued for the test author agent (`kind: bug`). The agent finds where in the C4 graph the
//! fault lives and writes a test that reproduces it at that level (a component, or for a
//! cross-cutting fault a container or a context). The test is marked `origin: bug` with the
//! report, and a coding work item is queued to make it pass. From then on the test is part of
//! every release: a project test run with it failing is not a passing run, so no release
//! becomes a release candidate while the bug is back.
//!
//! **A test can go out of date.** The test review agent (`test_review`) is queued before each
//! release (and on request). It reads the tests — bug tests first — against the code they test
//! and gives each a verdict: valid, obsolete or unsure. An obsolete verdict never removes a
//! test by itself: it waits for a human (an approval of kind `retire_test`). Approving retires
//! the test: it leaves the open release, so it runs no more; earlier releases keep it.

use kodehub_core::model::now_iso;
use serde_json::{json, Value};

use crate::queue::{NewWorkItem, PRIORITY_HIGH, PRIORITY_NORMAL, WORK_ITEMS};
use crate::store::key_of;
use crate::tree::TreeChanges;
use crate::{Result, Store, StoreError};

/// Work item kind of a bug report (agent type `test_author`).
pub const BUG_KIND: &str = "bug";
/// The test review agent type and its work item kind.
pub const TEST_REVIEW: &str = "test_review";
/// Verdicts the test review agent gives.
pub const VERDICTS: &[&str] = &["valid", "obsolete", "unsure"];
/// Longest report kept (an error message with its stack trace fits).
const MAX_REPORT: usize = 20_000;

impl Store {
    /// Queue a bug report for the test author agent. `node` is where the person saw it, when
    /// they know (`components/x`, `containers/y`, …); the agent decides where the test goes.
    pub async fn report_bug(
        &self,
        project: &str,
        title: &str,
        report: &str,
        node: Option<&str>,
        by: &str,
    ) -> Result<Value> {
        let title = title.trim();
        let report = report.trim();
        if title.is_empty() {
            return Err(StoreError::Invalid(
                "a bug report needs a short title".into(),
            ));
        }
        if report.is_empty() {
            return Err(StoreError::Invalid(
                "say what happened, or paste the error message".into(),
            ));
        }
        if report.len() > MAX_REPORT || title.len() > 200 {
            return Err(StoreError::Invalid(format!(
                "a bug report is at most {MAX_REPORT} characters, its title 200"
            )));
        }
        let node = match node.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => {
                let id = self.db.qid(n)?;
                let coll = id.split('/').next().unwrap_or("");
                if !["contexts", "containers", "components", "code", "tests"].contains(&coll) {
                    return Err(StoreError::Invalid(format!(
                        "a bug is seen on a context, container, component or code node, not {id}"
                    )));
                }
                self.get_node(&id).await?;
                Some(id)
            }
            None => None,
        };
        let bug = json!({
            "title": title, "report": report, "node": node,
            "reported_by": by, "reported_at": now_iso(),
        });
        self.enqueue(&NewWorkItem {
            project: project.to_string(),
            agent_type: "test_author".into(),
            kind: BUG_KIND.into(),
            target: node,
            priority: PRIORITY_HIGH,
            task: json!({"bug": bug,
                         "instructions": "Write a test that reproduces this bug, at the C4 level where the fault lives."}),
            requested_by: Some(by.to_string()),
            ..Default::default()
        })
        .await
    }

    /// Mark the tests a bug's work item wrote as bug tests, with the report. Returns their ids.
    pub async fn mark_bug_tests(&self, work_item: &str, bug: &Value) -> Result<Vec<String>> {
        let mut bug = bug.clone();
        bug["work_item"] = json!(work_item);
        let ids = self
            .aql(
                "FOR t IN @@tests FILTER t.work_item == @w
                   UPDATE t WITH {origin: 'bug', bug: @bug} IN @@tests RETURN NEW._id",
                json!({"w": work_item, "bug": bug}),
            )
            .await?;
        Ok(ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect())
    }

    /// The project's bug tests: each with its report, where it sits, whether it passes in the
    /// current release, the review's verdict, and whether it was retired.
    pub async fn bug_tests(&self) -> Result<Vec<Value>> {
        let view = self.view(None).await?;
        let rows = self
            .aql(
                "FOR t IN @@tests FILTER t.origin == 'bug'
                   LET at = FIRST(FOR e IN @@contains FILTER e._to == t._id RETURN e._from)
                   SORT t.bug.reported_at DESC
                   RETURN {id: t._id, key: t._key, name: t.display_name, bug: t.bug,
                           validity: t.validity, retired_at: t.retired_at, placed_in: at,
                           placed_name: DOCUMENT(at).title || DOCUMENT(at).name}",
                json!({}),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|mut r| {
                let id = r["id"].as_str().unwrap_or_default().to_string();
                let k = r["key"].as_str().unwrap_or_default().to_string();
                let in_release = view.tree.version(&id).is_some();
                let status = view.states.get(&k).map(|s| s.status.clone());
                r["in_release"] = json!(in_release);
                r["status"] = json!(status.unwrap_or_else(|| "not run".into()));
                r
            })
            .collect())
    }

    /// The project's contexts, containers and components with what holds each: where a bug's
    /// test can go.
    pub async fn c4_outline(&self) -> Result<Vec<Value>> {
        self.aql(
            "FOR n IN UNION((FOR x IN @@contexts RETURN x), (FOR x IN @@containers RETURN x),
                            (FOR x IN @@components RETURN x))
               FILTER n.approval == null OR n.approval == 'approved'
               LET parent = FIRST(FOR e IN @@contains FILTER e._to == n._id RETURN e._from)
               SORT n._id LIMIT 400
               RETURN {id: n._id, name: n.title || n.name, parent,
                       description: LEFT(n.description || '', 300)}",
            json!({}),
        )
        .await
    }

    /// Queue the test review agent, unless a review is already waiting or running.
    pub async fn queue_test_review(
        &self,
        project: &str,
        reason: &str,
        by: &str,
    ) -> Result<Option<Value>> {
        let open = self
            .g_aql(
                "FOR w IN @@w FILTER w.project == @p AND w.agent_type == @t
                   AND w.state IN ['queued', 'claimed', 'blocked'] LIMIT 1 RETURN w._key",
                json!({"@w": WORK_ITEMS, "p": project, "t": TEST_REVIEW}),
            )
            .await?;
        if !open.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            self.enqueue(&NewWorkItem {
                project: project.to_string(),
                agent_type: TEST_REVIEW.into(),
                kind: TEST_REVIEW.into(),
                priority: PRIORITY_NORMAL,
                task: json!({"reason": reason}),
                requested_by: Some(by.to_string()),
                ..Default::default()
            })
            .await?,
        ))
    }

    /// What the test review agent reads: the tests of the current release, bug tests first,
    /// each with its body, what it tests and where it sits, and its last verdict.
    pub async fn tests_for_review(&self, limit: usize) -> Result<Vec<Value>> {
        let view = self.view(None).await?;
        let ids: Vec<String> = view.tree.nodes_in("tests").cloned().collect();
        let mut rows = self
            .aql(
                "FOR id IN @ids LET t = DOCUMENT(id) FILTER t != null
                   LET at = FIRST(FOR e IN @@contains FILTER e._to == id RETURN e._from)
                   LET tests_for = (FOR e IN @@tested_with FILTER e._to == id
                                      RETURN DOCUMENT(e._from).display_name)
                   LET verifies = (FOR e IN @@verified_by FILTER e._to == id
                                      RETURN DOCUMENT(e._from).title)
                   SORT t.origin == 'bug' DESC, t.validity.at ASC
                   LIMIT @n
                   RETURN {id, name: t.display_name, origin: t.origin, bug: t.bug,
                           placed_in: at, tests_for, verifies, last_verdict: t.validity}",
                json!({"ids": ids, "n": limit}),
            )
            .await?;
        for r in &mut rows {
            let id = r["id"].as_str().unwrap_or_default().to_string();
            if let Some(v) = view.tree.version(&id) {
                let mut doc = self.get_node(v).await?;
                self.hydrate_source(&mut doc).await?;
                let body = doc["body"].as_str().unwrap_or("");
                let cut: String = body.chars().take(2500).collect();
                r["body"] = json!(cut);
            }
            if let Some(s) = view.states.get(key_of(&id)) {
                r["status"] = json!(s.status);
            }
        }
        Ok(rows)
    }

    /// The test review agent's verdict on one test. `obsolete` asks a human to retire it.
    pub async fn set_test_validity(
        &self,
        test: &str,
        verdict: &str,
        reason: &str,
        by: &str,
        work_item: Option<&str>,
    ) -> Result<Value> {
        if !VERDICTS.contains(&verdict) {
            return Err(StoreError::Invalid(format!(
                "a test is valid, obsolete or unsure, not `{verdict}`"
            )));
        }
        let id = self.db.qid(
            if test.contains('/') {
                test.to_string()
            } else {
                format!("tests/{test}")
            }
            .as_str(),
        )?;
        if !id.starts_with("tests/") {
            return Err(StoreError::Invalid(format!("{id} is not a test")));
        }
        let t = self.get_node(&id).await?;
        if t["retired_at"].is_string() {
            return Ok(t["validity"].clone());
        }
        // a person's earlier decision to keep a test stands against the same verdict again
        let kept = t["validity"]["approval"] == "rejected" && verdict == "obsolete";
        let mut v = json!({"verdict": verdict, "reason": reason, "by": by, "at": now_iso(),
                           "work_item": work_item});
        if verdict == "obsolete" {
            v["approval"] = json!(if kept { "rejected" } else { "pending" });
            if kept {
                v["decided_by"] = t["validity"]["decided_by"].clone();
                v["note"] = t["validity"]["note"].clone();
            }
        }
        self.db
            .patch("tests", key_of(&id), &json!({"validity": v}), None)
            .await?;
        Ok(v)
    }

    /// A human retires an obsolete test: it leaves the open release (earlier releases keep it)
    /// and runs no more.
    pub(crate) async fn retire_test(&self, id: &str, by: &str) -> Result<()> {
        let release = self.current_release().await?;
        let tree = self.tree(Some(&release)).await?;
        if tree.version(id).is_some() {
            let mut changes = TreeChanges::default();
            changes.leaves.insert(id.to_string(), None);
            self.apply_tree_changes(Some(&release), &changes, by, None)
                .await?;
        }
        self.db
            .patch(
                "tests",
                key_of(id),
                &json!({"retired_at": now_iso(), "lifecycle": "retired"}),
                None,
            )
            .await?;
        Ok(())
    }
}
