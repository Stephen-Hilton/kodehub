//! Hub membership survives bulk removals (N-14, N-15, N-19), and a database an earlier build
//! wrote is brought into line with the ontology once (N-2, N-3, N-8).

use kodehub_core::ontology::{ontology, HAS_MEMBER};
use kodehub_store::queue::NewWorkItem;
use kodehub_store::testutil::temp_store;
use kodehub_store::Store;
use reqwest::Method;
use serde_json::{json, Value};

async fn one(s: &Store, q: &str) -> i64 {
    s.db.aql_raw(q, json!({})).await.unwrap()[0]
        .as_i64()
        .unwrap()
}

async fn count(s: &Store, hub: &str) -> i64 {
    s.get_hub(hub).await.unwrap()["member_count"]
        .as_i64()
        .unwrap()
}

/// The counter equals the edges, and no edge points at a document that is gone.
async fn assert_membership_is_exact(s: &Store) {
    for hub in ["work_queue", "projects", "users", "audit_logs"] {
        let edges = one(
            s,
            &format!(
                "RETURN LENGTH(FOR e IN {HAS_MEMBER} FILTER e._from == 'hubs/{hub}' RETURN 1)"
            ),
        )
        .await;
        assert_eq!(count(s, hub).await, edges, "hubs/{hub}.member_count");
    }
    let dangling = one(
        s,
        &format!("RETURN LENGTH(FOR e IN {HAS_MEMBER} FILTER DOCUMENT(e._to) == null RETURN 1)"),
    )
    .await;
    assert_eq!(dangling, 0, "has_member edges to deleted documents");
}

fn item(project: &str, n: usize) -> NewWorkItem {
    NewWorkItem {
        project: project.to_string(),
        agent_type: "test_run".into(),
        kind: "test_now".into(),
        target: Some(format!("project-{n}")),
        ..Default::default()
    }
}

#[tokio::test]
async fn deleting_a_project_takes_its_work_items_out_of_the_hub() {
    let s = temp_store("g1del").await.unwrap();
    let keep = s.project_id().unwrap();
    s.enqueue(&item(&keep, 0)).await.unwrap();
    let gone = s.create_project("Critic tmp", "").await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let before = count(&s, "work_queue").await;
    let projects_before = count(&s, "projects").await;
    for n in 0..5 {
        s.enqueue(&item(&gone, n)).await.unwrap();
    }
    assert_eq!(count(&s, "work_queue").await, before + 5);
    assert_membership_is_exact(&s).await;

    s.delete_project(&gone).await.unwrap();
    assert_eq!(count(&s, "work_queue").await, before, "five members left");
    assert_eq!(count(&s, "projects").await, projects_before - 1);
    assert_membership_is_exact(&s).await;

    // rows an older build left for a project that no longer exists: the start-up clean-up
    // removes them with their membership too
    for n in 0..3 {
        s.enqueue(&item(&gone, n)).await.unwrap();
    }
    assert_eq!(count(&s, "work_queue").await, before + 3);
    assert_eq!(
        kodehub_store::migrate::remove_orphaned_project_rows(&s.db)
            .await
            .unwrap(),
        3
    );
    assert_eq!(count(&s, "work_queue").await, before);
    assert_membership_is_exact(&s).await;
    s.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_database_with_dangling_memberships_is_repaired_once() {
    let s = temp_store("g1fix").await.unwrap();
    let pid = s.project_id().unwrap();
    let mut ids = vec![];
    for n in 0..4 {
        ids.push(
            s.enqueue(&item(&pid, n)).await.unwrap()["_id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let before = count(&s, "work_queue").await;
    // what a build before this fix did: the documents go, the edges and the counter stay
    for id in &ids[..3] {
        s.db.db_raw(Method::DELETE, &format!("/_api/document/{id}"), None)
            .await
            .unwrap();
    }
    assert_eq!(count(&s, "work_queue").await, before, "the counter drifted");
    // a new database is marked as having nothing to repair; an old one has no marker
    s.db.db_raw_unchecked(Method::DELETE, "/_api/document/meta/repairs", None)
        .await
        .unwrap();
    let ran = kodehub_store::repair::run_once(&s.db).await.unwrap();
    assert_eq!(ran["hub_membership"]["dangling_edges_removed"], json!(3));
    assert_eq!(count(&s, "work_queue").await, before - 3);
    assert_membership_is_exact(&s).await;
    // once per database
    assert!(kodehub_store::repair::run_once(&s.db)
        .await
        .unwrap()
        .is_empty());
    s.drop_db().await.unwrap();
}

/// Every stored document of every validated collection passes the ontology: no null, no
/// undescribed property, every needed property present.
async fn out_of_line(s: &Store) -> Vec<String> {
    let o = ontology();
    let mut bad = vec![];
    let colls = o
        .nodes
        .iter()
        .map(|t| t.collection.clone())
        .chain(o.edges.iter().map(|e| e.name.clone()));
    for coll in colls {
        let Some((known, needed)) = o.stored_names(&coll) else {
            continue;
        };
        let rows =
            s.db.aql_raw(
                "FOR d IN @@c
                   LET attrs = ATTRIBUTES(d, true)
                   FILTER LENGTH(attrs[* FILTER d[CURRENT] == null OR CURRENT NOT IN @known]) > 0
                       OR LENGTH(@needed[* FILTER !HAS(d, CURRENT)]) > 0
                   RETURN d._id",
                json!({"@c": coll, "known": known, "needed": needed}),
            )
            .await
            .unwrap();
        bad.extend(rows.iter().filter_map(|v| v.as_str().map(str::to_string)));
    }
    bad
}

#[tokio::test]
async fn documents_an_earlier_build_wrote_are_brought_into_line_with_the_ontology() {
    let s = temp_store("g8fix").await.unwrap();
    let pid = s.project_id().unwrap();
    kodehub_store::seed::import_dir(&s, &kodehub_store::testutil::seed_dir())
        .await
        .unwrap();
    assert_eq!(
        out_of_line(&s).await,
        Vec::<String>::new(),
        "a new database is clean"
    );

    // the shapes the audit of the live database found (G8), written past every check
    let raw = |coll: &'static str, doc: Value| {
        let s = s.clone();
        async move {
            s.db.db_raw_unchecked(
                Method::POST,
                &format!("/_api/document/{coll}?skipDocumentValidation=true"),
                Some(&doc),
            )
            .await
            .unwrap()["_id"]
                .as_str()
                .unwrap()
                .to_string()
        }
    };
    let code = s
        .aql("FOR c IN @@code LIMIT 1 RETURN c", json!({}))
        .await
        .unwrap()[0]
        .clone();
    let code_id = code["_id"].as_str().unwrap().to_string();
    // a null where an optional property was left out
    let mut nulled = code.clone();
    nulled["description"] = Value::Null;
    nulled["lifecycle"] = Value::Null;
    s.db.db_raw_unchecked(
        Method::PUT,
        &format!("/_api/document/{code_id}?skipDocumentValidation=true"),
        Some(&nulled),
    )
    .await
    .unwrap();
    // a work item without the saved defaults, with nulls
    let wi = raw(
        "work_items",
        json!({"_key": "wi-old", "project": pid, "agent_type": "coding", "kind": "implement",
               "target": code_id, "state": "done", "priority": 50, "owner": null,
               "lease_expires": null, "retry_of": null, "task": null,
               "failing_tests": [], "depends_on": [], "history": [], "retry_count": 0,
               "combined_with": []}),
    )
    .await;
    // a test log from before the releases rename, with no creation stamp
    let log = raw(
        "test_logs",
        json!({"_key": format!("{pid}.old-log"), "project": pid,
               concat!("project", "_version"): format!("releases/{pid}.r1"),
               "kind": "test", "ran_at": "2026-11-26T10:00:00Z", "status": "pass"}),
    )
    .await;
    // an edge with no creation stamp: it takes the time of the node it points at
    let ctx = s
        .aql("FOR c IN @@contexts LIMIT 1 RETURN c", json!({}))
        .await
        .unwrap()[0]
        .clone();
    let edge = raw(
        "contains",
        json!({"_key": format!("{pid}.old-edge"), "_from": ctx["_id"], "_to": code_id,
               "project": pid}),
    )
    .await;
    let bad = out_of_line(&s).await;
    for id in [&code_id, &wi, &log, &edge] {
        assert!(
            bad.contains(id),
            "{id} is out of line before the repair: {bad:?}"
        );
    }

    let summary = kodehub_store::repair::repair_documents(&s.db)
        .await
        .unwrap();
    assert_eq!(out_of_line(&s).await, Vec::<String>::new(), "{summary}");
    assert_eq!(summary["work_items"]["repaired"], json!(1), "{summary}");

    let get = |id: String| {
        let s = s.clone();
        async move {
            s.db.db_raw(Method::GET, &format!("/_api/document/{id}"), None)
                .await
                .unwrap()
        }
    };
    let w = get(wi).await;
    assert_eq!(w["title"], json!(format!("implement {code_id}")));
    assert_eq!(w["acceptance_tests"], json!([]));
    assert!(w.get("owner").is_none() && w.get("task").is_none(), "{w}");
    assert_eq!(w["state"], "done", "what was stored is kept");
    assert_eq!(w["created_by"], "system");
    let l = get(log).await;
    assert!(l.get(concat!("project", "_version")).is_none());
    assert_eq!(
        l["created_at"], "2026-11-26T10:00:00Z",
        "its own time, not the repair's"
    );
    let e = get(edge).await;
    assert_eq!(e["created_at"], code["created_at"]);
    let c = get(code_id).await;
    assert!(c.get("description").is_none() && c.get("lifecycle").is_none());
    assert_eq!(c["display_name"], code["display_name"]);

    // a second pass finds nothing
    let again = kodehub_store::repair::repair_documents(&s.db)
        .await
        .unwrap();
    assert_eq!(again, json!({}));
    s.drop_db().await.unwrap();
}
