//! Build spec A10 (store level): the ontology is stored in the graph and enforced on every write
//! (N-1 to N-8, N-13), inherited properties resolve at read time (N-5), and hubs group the
//! singular nodes (N-14 to N-19).

use std::collections::{BTreeMap, BTreeSet};

use kodehub_core::ontology::{
    ontology, Fill, PropType, Rule, Scope, CLUSTER_ID, EDGE_TYPES_COLLECTION, HAS_HUB, HAS_MEMBER,
    NODE_TYPES_COLLECTION,
};
use kodehub_store::seed::import_dir;
use kodehub_store::testutil::{seed_dir, temp_store};
use kodehub_store::{Store, StoreError};
use reqwest::Method;
use serde_json::{json, Map, Value};

fn uid() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

async fn human(s: &Store, name: &str) -> kodehub_store::Principal {
    s.register_user(name, "password123", name).await.unwrap();
    let (tok, _) = s.login(name, "password123").await.unwrap();
    s.authenticate(&tok).await.unwrap()
}

async fn raw_doc(s: &Store, id: &str) -> Value {
    s.db.db_raw(Method::GET, &format!("/_api/document/{id}"), None)
        .await
        .unwrap()
}

fn strip(mut docs: Vec<Value>) -> Vec<Value> {
    for d in docs.iter_mut() {
        let m = d.as_object_mut().unwrap();
        m.remove("_id");
        m.remove("_rev");
    }
    docs.sort_by_key(|d| d["_key"].as_str().unwrap().to_string());
    docs
}

/// A value of a property's type, different on every call where the type allows.
fn sample(t: &PropType) -> Value {
    match t {
        PropType::Text | PropType::Markdown | PropType::Hash | PropType::Bytes => {
            json!(format!("x{}", uid()))
        }
        PropType::Integer => json!(1),
        PropType::Number => json!(1.5),
        PropType::Boolean => json!(true),
        PropType::Time => json!("2026-01-01T00:00:00Z"),
        PropType::Color => json!("#123456"),
        PropType::Document => json!({}),
        PropType::List(_) => json!([]),
        PropType::Enum(v) => json!(v[0]),
        PropType::Ref(c) => json!(format!(
            "{}/x{}",
            c.first().map(String::as_str).unwrap_or("users"),
            uid()
        )),
        PropType::Any => json!("x"),
    }
}

// ------------------------------------------------------------------ N-1

#[tokio::test]
async fn the_ontology_is_stored_and_matches_the_definition_and_the_collections() {
    let s = temp_store("a10stored").await.unwrap();
    let o = ontology();

    // the stored documents are the in-code definition, type for type
    let stored_nodes =
        s.db.aql_raw(
            "FOR d IN @@c RETURN d",
            json!({"@c": NODE_TYPES_COLLECTION}),
        )
        .await
        .unwrap();
    let stored_edges =
        s.db.aql_raw(
            "FOR d IN @@c RETURN d",
            json!({"@c": EDGE_TYPES_COLLECTION}),
        )
        .await
        .unwrap();
    assert_eq!(strip(stored_nodes.clone()), strip(o.node_type_documents()));
    assert_eq!(strip(stored_edges.clone()), strip(o.edge_type_documents()));
    assert_eq!(stored_nodes.len(), o.nodes.len());
    assert_eq!(stored_edges.len(), o.edges.len());

    // every stored type lists its properties with a type and a rule, and defaults where filled
    for t in &stored_nodes {
        assert!(t["type"].is_string() && t["collection"].is_string(), "{t}");
        for p in t["properties"].as_array().unwrap() {
            assert!(p["name"].is_string() && p["type"].is_string(), "{p}");
            assert!(
                ["req", "fill", "inh", "opt", "sys"].contains(&p["rule"].as_str().unwrap()),
                "{p}"
            );
        }
    }
    let org = stored_nodes.iter().find(|t| t["_key"] == "org").unwrap();
    let archived = org["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "archived")
        .unwrap();
    assert_eq!(archived["rule"], "fill");
    assert_eq!(archived["default"], false);

    // no collection without an ontology entry, no entry without a collection
    let existing: BTreeSet<String> =
        s.db.db_raw(Method::GET, "/_api/collection?excludeSystem=true", None)
            .await
            .unwrap()["result"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect();
    let defined: BTreeSet<String> = o
        .nodes
        .iter()
        .map(|t| t.collection.clone())
        .chain(o.edges.iter().map(|e| e.name.clone()))
        .collect();
    assert_eq!(existing, defined);

    // each validated collection carries the schema generated from the same definition
    for t in o
        .nodes
        .iter()
        .filter(|t| t.validated() && !t.shared_collection)
    {
        let props =
            s.db.db_raw(
                Method::GET,
                &format!("/_api/collection/{}/properties", t.collection),
                None,
            )
            .await
            .unwrap();
        let want = o.collection_schema(&t.collection).unwrap();
        for part in ["rule", "level", "message"] {
            assert_eq!(
                props["schema"][part], want[part],
                "schema of {}",
                t.collection
            );
        }
    }
    s.drop_db().await.unwrap();
}

// ------------------------------------------------------------------ N-2, N-3, N-4

#[tokio::test]
async fn the_store_refuses_what_the_ontology_does_not_define() {
    let s = temp_store("a10refuse").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let invalid = |r: kodehub_store::Result<Value>, needle: &str| match r {
        Err(StoreError::Invalid(m)) => assert!(m.contains(needle), "{m}"),
        other => panic!("expected a refusal containing `{needle}`, got {other:?}"),
    };

    // an unknown node type
    invalid(
        s.db.insert("widgets", &json!({"title": "x"}), None).await,
        "`widgets` is not a node or edge type",
    );
    // an unknown property
    invalid(
        s.db.insert(
            "contexts",
            &json!({"_key": s.db.pkey("c1").unwrap(), "title": "C", "nickname": "c"}),
            None,
        )
        .await,
        "`nickname` is not a property of `context`",
    );
    // a value of the wrong type
    invalid(
        s.db.insert(
            "contexts",
            &json!({"_key": s.db.pkey("c1").unwrap(), "title": 7}),
            None,
        )
        .await,
        "`title` of a `context` must be text",
    );
    invalid(
        s.db.insert(
            "contexts",
            &json!({"_key": s.db.pkey("c1").unwrap(), "title": "C", "color": "not a color!"}),
            None,
        )
        .await,
        "`color` of a `context` must be color",
    );
    // a missing required property (N-3)
    invalid(
        s.db.insert(
            "contexts",
            &json!({"_key": s.db.pkey("c1").unwrap(), "description": "no title"}),
            None,
        )
        .await,
        "a `context` needs `title` (req)",
    );
    // an edge between a pair the edge type does not allow
    let code = s
        .aql("FOR c IN code LIMIT 1 RETURN c._id", json!({}))
        .await
        .unwrap()[0]
        .as_str()
        .unwrap()
        .to_string();
    let req = s
        .aql("FOR r IN requirements LIMIT 1 RETURN r._id", json!({}))
        .await
        .unwrap()[0]
        .as_str()
        .unwrap()
        .to_string();
    match s.insert_edge("calls", &req, &code, json!({})).await {
        Err(StoreError::Invalid(m)) => {
            assert!(
                m.contains("a `calls` edge cannot connect `requirements` to `code`"),
                "{m}"
            )
        }
        other => panic!("{other:?}"),
    }
    invalid(
        s.db.insert("contains", &json!({"_from": req, "_to": code}), None)
            .await,
        "a `contains` edge cannot connect",
    );
    // patches pass the same check
    let ctx = s
        .aql("FOR c IN contexts LIMIT 1 RETURN c", json!({}))
        .await
        .unwrap()[0]
        .clone();
    let key = ctx["_key"].as_str().unwrap();
    match s
        .db
        .patch("contexts", key, &json!({"nickname": "x"}), None)
        .await
    {
        Err(StoreError::Invalid(m)) => assert!(m.contains("`nickname` is not a property"), "{m}"),
        other => panic!("{other:?}"),
    }
    match s
        .db
        .patch("contexts", key, &json!({"title": null}), None)
        .await
    {
        Err(StoreError::Invalid(m)) => assert!(m.contains("cannot be removed"), "{m}"),
        other => panic!("{other:?}"),
    }
    s.drop_db().await.unwrap();
}

/// The same four refusals straight at ArangoDB, with the store's validator out of the way: the
/// collection schemas and the graph definitions are generated from the same ontology.
#[tokio::test]
async fn arangodb_itself_refuses_the_same_writes() {
    let s = temp_store("a10direct").await.unwrap();
    import_dir(&s, &seed_dir()).await.unwrap();
    let p = s.project_id().unwrap();
    let num = |r: kodehub_store::Result<Value>| match r {
        Err(StoreError::Arango { num, .. }) => num,
        other => panic!("expected ArangoDB to refuse, got {other:?}"),
    };
    let post = |coll: &str, doc: Value| {
        let s = s.clone();
        let path = format!("/_api/document/{coll}");
        async move { s.db.db_raw_unchecked(Method::POST, &path, Some(&doc)).await }
    };
    let base = json!({"project": p, "created_at": "2026-01-01T00:00:00Z", "created_by": "system"});
    let with = |extra: Value| {
        let mut d = base.clone();
        for (k, v) in extra.as_object().unwrap() {
            d[k] = v.clone();
        }
        d
    };

    // unknown node type: there is no such collection
    assert_eq!(num(post("widgets", json!({"title": "x"})).await), 1203);
    // a well-formed context is accepted
    post(
        "contexts",
        with(json!({"_key": format!("{p}.ok"), "title": "Fine"})),
    )
    .await
    .unwrap();
    // unknown property, wrong type, missing required property, null: schema validation (1620)
    assert_eq!(
        num(post(
            "contexts",
            with(json!({"_key": format!("{p}.a"), "title": "A", "nickname": 1}))
        )
        .await),
        1620
    );
    assert_eq!(
        num(post(
            "contexts",
            with(json!({"_key": format!("{p}.b"), "title": 7}))
        )
        .await),
        1620
    );
    assert_eq!(
        num(post(
            "contexts",
            with(json!({"_key": format!("{p}.c"), "description": "no title"}))
        )
        .await),
        1620
    );
    assert_eq!(
        num(post(
            "contexts",
            with(json!({"_key": format!("{p}.d"), "title": "D", "description": null}))
        )
        .await),
        1620
    );
    // the same through AQL
    assert_eq!(
        num(s
            .db
            .aql_raw(
                "INSERT {_key: @k, title: 'E', nickname: 'e', project: @p, created_at: 't', created_by: 'x'} INTO contexts RETURN NEW",
                json!({"k": format!("{p}.e"), "p": p}),
            )
            .await
            .map(Value::from)),
        1620
    );
    // hubs and other global nodes too
    assert_eq!(
        num(post("hubs", json!({"_key": "users.x", "kind": "teams", "name": "x", "created_at": "t", "created_by": "x"})).await),
        1620
    );

    // a disallowed edge pair: the graph definitions list each edge's endpoint collections
    let one = |coll: &'static str| {
        let s = s.clone();
        async move {
            s.aql(&format!("FOR d IN {coll} LIMIT 1 RETURN d._id"), json!({}))
                .await
                .unwrap()[0]
                .as_str()
                .unwrap()
                .to_string()
        }
    };
    let (code, req, version) = (
        one("code").await,
        one("requirements").await,
        one("code_versions").await,
    );
    let edge = |graph: &str, coll: &str, from: &str, to: &str| {
        let s = s.clone();
        let path = format!("/_api/gharial/{graph}/edge/{coll}");
        let mut body = with(json!({"_from": from, "_to": to}));
        // a complete edge of its type, so only the endpoints can be what is wrong
        for p in &ontology().edge(coll).unwrap().props {
            if p.rule == Rule::Req && !p.base {
                body[&p.name] = sample(&p.ty);
            }
        }
        async move {
            s.db.db_raw_unchecked(Method::POST, &path, Some(&body))
                .await
        }
    };
    // Through the graph API ArangoDB refuses an edge whose end is in a collection outside the
    // graph: a hub calls no code and has no versions. It does not check an
    // edge's ends against that edge's own definition, so the exact pairs are the store's check
    // (`the_store_refuses_what_the_ontology_does_not_define`); D-084 records the limit.
    let _ = &req;
    assert_eq!(
        num(edge("kodehub", "calls", "hubs/users", &code).await),
        1947
    );
    assert_eq!(
        num(edge("kodehub", "has_version", "hubs/users", &version).await),
        1947
    );
    // the allowed pair is accepted
    edge("kodehub", "has_version", &code, &version)
        .await
        .unwrap();
    // a hub holds no code
    let hub_edge = |from: String, to: String| {
        let s = s.clone();
        async move {
            s.db.db_raw_unchecked(
                Method::POST,
                "/_api/gharial/kodehub_global/edge/has_member",
                Some(&json!({"_from": from, "_to": to, "created_at": "t", "created_by": "x"})),
            )
            .await
        }
    };
    assert_eq!(num(hub_edge("hubs/users".into(), code.clone()).await), 1947);
    s.drop_db().await.unwrap();
}

#[tokio::test]
async fn fill_is_saved_once_opt_is_never_null_and_versions_are_immutable() {
    let s = temp_store("a10fill").await.unwrap();
    let alice = human(&s, "alice").await;

    // fill: an org's slug is computed from its name once and saved (N-4)
    let org = s.create_org(&alice, "Acme Rockets").await.unwrap();
    let key = org["_key"]
        .as_str()
        .or(org["key"].as_str())
        .unwrap()
        .to_string();
    let stored = raw_doc(&s, &format!("orgs/{key}")).await;
    assert_eq!(stored["slug"], "acme-rockets");
    assert_eq!(stored["archived"], false, "a constant default is saved too");
    // … and does not change when its source changes
    s.db.db_raw(
        Method::PATCH,
        &format!("/_api/document/orgs/{key}"),
        Some(&json!({"name": "Acme Spaceships"})),
    )
    .await
    .unwrap();
    let after = raw_doc(&s, &format!("orgs/{key}")).await;
    assert_eq!(after["name"], "Acme Spaceships");
    assert_eq!(after["slug"], "acme-rockets");
    // a fill property cannot be removed
    assert!(matches!(
        s.db.db_raw(
            Method::PATCH,
            &format!("/_api/document/orgs/{key}"),
            Some(&json!({"slug": null})),
        )
        .await,
        Err(StoreError::Invalid(_))
    ));

    // opt: left out (or given as null) means not stored; never a stored null (N-3)
    import_dir(&s, &seed_dir()).await.unwrap();
    let k = s.db.pkey("optctx").unwrap();
    s.db.insert(
        "contexts",
        &json!({"_key": k, "title": "Opt", "description": null}),
        None,
    )
    .await
    .unwrap();
    let ctx = raw_doc(&s, &format!("contexts/{k}")).await;
    assert!(ctx.get("description").is_none(), "{ctx}");
    assert!(
        ctx.get("color").is_none(),
        "an unset inherited property is not stored"
    );
    s.db.patch("contexts", &k, &json!({"description": "now set"}), None)
        .await
        .unwrap();
    s.db.patch("contexts", &k, &json!({"description": null}), None)
        .await
        .unwrap();
    let ctx = raw_doc(&s, &format!("contexts/{k}")).await;
    assert!(
        ctx.get("description").is_none(),
        "cleared, not nulled: {ctx}"
    );
    // no document anywhere holds a null
    let o = ontology();
    for t in o
        .nodes
        .iter()
        .filter(|t| t.validated() && !t.shared_collection)
    {
        let nulls = s
            .db
            .aql_raw(
                "FOR d IN @@c FILTER LENGTH(FOR a IN ATTRIBUTES(d) FILTER d[a] == null RETURN 1) > 0
                   LIMIT 1 RETURN d",
                json!({"@c": t.collection}),
            )
            .await
            .unwrap();
        assert!(
            nulls.is_empty(),
            "{} stores a null: {}",
            t.collection,
            nulls[0]
        );
    }

    // N-6 to N-8: every project-scoped document of the seed project has a qualified key, its
    // project, and who created it when
    let p = s.project_id().unwrap();
    let mut seen = 0;
    for t in o.nodes.iter().filter(|t| t.scope == Scope::Project) {
        let docs =
            s.db.aql_raw("FOR d IN @@c RETURN d", json!({"@c": t.collection}))
                .await
                .unwrap();
        for d in docs {
            seen += 1;
            assert!(
                d["_key"].as_str().unwrap().starts_with(&format!("{p}.")),
                "{d}"
            );
            assert_eq!(d["project"], p.as_str(), "{d}");
            assert!(d["created_at"].is_string(), "{d}");
            assert!(d["created_by"].is_string(), "{d}");
        }
    }
    assert!(seen > 50, "the seed project has documents ({seen})");
    for e in o.edges.iter().filter(|e| e.scope == Scope::Project) {
        let bad =
            s.db.aql_raw(
                "FOR d IN @@c FILTER d.project != @p OR !IS_STRING(d.created_at)
                   OR !IS_STRING(d.created_by) LIMIT 1 RETURN d",
                json!({"@c": e.name, "p": p}),
            )
            .await
            .unwrap();
        assert!(bad.is_empty(), "{}: {}", e.name, bad[0]);
    }

    // N-7: version nodes refuse updates
    for coll in [
        "code_versions",
        "component_versions",
        "test_versions",
        "requirement_versions",
    ] {
        let v = s
            .aql(&format!("FOR v IN {coll} LIMIT 1 RETURN v"), json!({}))
            .await
            .unwrap();
        let Some(v) = v.first() else {
            panic!("the seed has no {coll}")
        };
        let key = v["_key"].as_str().unwrap();
        let prop = if coll == "requirement_versions" {
            "text"
        } else {
            "content_hash"
        };
        match s.db.patch(coll, key, &json!({prop: "changed"}), None).await {
            Err(StoreError::Immutable(_)) => {}
            other => panic!("{coll} accepted an update: {other:?}"),
        }
        let r =
            s.db.db_raw(
                Method::PATCH,
                &format!("/_api/document/{coll}/{key}"),
                Some(&json!({prop: "changed"})),
            )
            .await;
        assert!(matches!(r, Err(StoreError::Immutable(_))), "{coll}: {r:?}");
        assert_eq!(
            raw_doc(&s, &format!("{coll}/{key}")).await["_rev"],
            v["_rev"]
        );
    }
    s.drop_db().await.unwrap();
}

// ------------------------------------------------------------------ N-13

/// One node of every type and one edge of every type, given only what the ontology says must
/// be given: the `req` properties (and the `fill` values only the writer can compute).
#[tokio::test]
async fn one_of_each_node_and_edge_with_only_required_properties() {
    let s = temp_store("a10each").await.unwrap();
    let p = s.project_id().unwrap();
    let o = ontology();
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    ids.insert("meta".into(), CLUSTER_ID.into());
    let given = |props: &[kodehub_core::ontology::Prop]| -> Map<String, Value> {
        props
            .iter()
            .filter(|p| p.stored() && !p.base)
            .filter(|p| p.rule == Rule::Req || matches!(p.fill, Some(Fill::Computed)))
            .map(|p| (p.name.clone(), sample(&p.ty)))
            .collect()
    };
    let mut made = 0;
    for t in o
        .nodes
        .iter()
        .filter(|t| t.validated() && !t.shared_collection)
    {
        let mut doc = given(&t.props);
        let key = match t.scope {
            Scope::Project => format!("{p}.n{}", uid()),
            _ => format!("n{}", uid()),
        };
        doc.insert("_key".into(), json!(key));
        let sent = doc.clone();
        let created = if t.scope == Scope::Project {
            s.db.insert(&t.collection, &Value::Object(doc), None).await
        } else {
            s.db.db_raw(
                Method::POST,
                &format!("/_api/document/{}", t.collection),
                Some(&Value::Object(doc)),
            )
            .await
        };
        created
            .unwrap_or_else(|e| panic!("a `{}` with only its required properties: {e}", t.label));
        let id = format!("{}/{key}", t.collection);
        let stored = raw_doc(&s, &id).await;
        for (k, v) in &sent {
            assert_eq!(&stored[k], v, "{id}.{k}");
        }
        for prop in t.props.iter().filter(|p| p.stored()) {
            let has = stored.get(&prop.name).is_some();
            match (&prop.rule, &prop.fill) {
                // every default is filled in and saved
                (Rule::Fill, Some(Fill::Const(v))) => {
                    assert_eq!(&stored[&prop.name], v, "{id}.{}", prop.name)
                }
                (Rule::Fill, Some(Fill::Copy(_) | Fill::Slug(_))) => {
                    assert!(has, "{id}.{}", prop.name)
                }
                // nothing optional or inherited is stored when it was not given
                (Rule::Opt | Rule::Inh, _) => assert!(!has, "{id} stores `{}`", prop.name),
                _ => {}
            }
        }
        if t.scope == Scope::Project {
            assert_eq!(stored["project"], p.as_str());
        }
        assert!(
            stored["created_at"].is_string() || t.prop("created_at").is_none(),
            "{id}"
        );
        ids.insert(t.collection.clone(), id);
        made += 1;
    }
    assert_eq!(
        made,
        o.nodes.iter().filter(|t| t.scope != Scope::System).count() - 1,
        "every node type but the singleton cluster"
    );
    assert!(raw_doc(&s, CLUSTER_ID).await["name"].is_string());

    for e in &o.edges {
        let pair = &e.pairs[0];
        let (from, to) = (&ids[&pair.0], &ids[&pair.1]);
        let mut doc = given(&e.props);
        let key = match e.scope {
            Scope::Project => format!("{p}.e{}", uid()),
            _ => format!("e{}", uid()),
        };
        doc.insert("_key".into(), json!(key));
        doc.insert("_from".into(), json!(from));
        doc.insert("_to".into(), json!(to));
        let created = if e.scope == Scope::Project {
            s.db.insert(&e.name, &Value::Object(doc), None).await
        } else {
            s.db.db_raw(
                Method::POST,
                &format!("/_api/document/{}", e.name),
                Some(&Value::Object(doc)),
            )
            .await
        };
        created.unwrap_or_else(|err| panic!("a `{}` edge {from} -> {to}: {err}", e.name));
        let stored = raw_doc(&s, &format!("{}/{key}", e.name)).await;
        assert!(
            stored["created_at"].is_string() && stored["created_by"].is_string(),
            "{stored}"
        );
        if e.scope == Scope::Project {
            assert_eq!(stored["project"], p.as_str(), "{stored}");
        }
    }
    s.drop_db().await.unwrap();
}

// ------------------------------------------------------------------ N-5, N-11

#[tokio::test]
async fn inherited_properties_resolve_up_the_chain_at_read_time() {
    let s = temp_store("a10inh").await.unwrap();
    let alice = human(&s, "alice").await;
    let org = s.create_org(&alice, "Acme").await.unwrap();
    let org_key = org["_key"]
        .as_str()
        .or(org["key"].as_str())
        .unwrap()
        .to_string();
    let proj = s
        .create_owned_project(&alice, "Shop", "", Some(&org_key))
        .await
        .unwrap();
    let pid = proj["id"].as_str().unwrap().to_string();
    let s = s.for_project(&pid);
    import_dir(&s, &seed_dir()).await.unwrap();

    // a component under a container under a context
    let row = s
        .aql(
            "FOR c IN components
               LET container = FIRST(FOR e IN contains FILTER e._to == c._id
                 AND IS_SAME_COLLECTION('containers', e._from) RETURN e._from)
               FILTER container != null
               LET context = FIRST(FOR e IN contains FILTER e._to == container
                 AND IS_SAME_COLLECTION('contexts', e._from) RETURN e._from)
               FILTER context != null
               LIMIT 1 RETURN {component: c._id, container, context}",
            json!({}),
        )
        .await
        .unwrap()[0]
        .clone();
    let (component, container, context) = (
        row["component"].as_str().unwrap().to_string(),
        row["container"].as_str().unwrap().to_string(),
        row["context"].as_str().unwrap().to_string(),
    );
    // start clean: nothing anywhere in the chain sets a color
    for id in [&component, &container, &context] {
        s.set_inherited(id, "color", None).await.unwrap();
    }
    let none = s.resolve_inherited(&component, "color").await.unwrap();
    assert_eq!(none["value"], Value::Null);
    assert_eq!(none["inherited"], false);

    let rev = |id: String| {
        let s = s.clone();
        async move { raw_doc(&s, &id).await["_rev"].clone() }
    };
    let before = rev(component.clone()).await;
    let expect = |r: &Value, value: &str, via: &str, source: &str| {
        assert_eq!(r["value"], value, "{r}");
        assert_eq!(r["via"], via, "{r}");
        assert_eq!(r["source"], source, "{r}");
        assert_eq!(r["inherited"], via != "self", "{r}");
    };

    // the chain, from the far end inwards: each nearer place wins over everything after it
    s.set_cluster_defaults(&json!({"color": "#000001"}))
        .await
        .unwrap();
    let r = s.resolve_inherited(&component, "color").await.unwrap();
    expect(&r, "#000001", "cluster", CLUSTER_ID);

    s.set_inherited(&format!("orgs/{org_key}"), "color", Some(&json!("#000002")))
        .await
        .unwrap();
    let r = s.resolve_inherited(&component, "color").await.unwrap();
    expect(&r, "#000002", "org", &format!("orgs/{org_key}"));

    s.update_hub("projects", &json!({"defaults": {"color": "#000003"}}))
        .await
        .unwrap();
    let r = s.resolve_inherited(&component, "color").await.unwrap();
    expect(&r, "#000003", "hub", "hubs/projects");

    let child = s
        .create_hub(
            "projects",
            None,
            "Retail",
            None,
            Some(&json!({"color": "#000004"})),
        )
        .await
        .unwrap();
    let child_key = child["_key"].as_str().unwrap().to_string();
    s.move_member(&format!("projects/{pid}"), &child_key)
        .await
        .unwrap();
    let r = s.resolve_inherited(&component, "color").await.unwrap();
    expect(&r, "#000004", "hub", &format!("hubs/{child_key}"));

    s.set_inherited(&format!("projects/{pid}"), "color", Some(&json!("#000005")))
        .await
        .unwrap();
    let r = s.resolve_inherited(&component, "color").await.unwrap();
    expect(&r, "#000005", "project", &format!("projects/{pid}"));

    s.set_inherited(&context, "color", Some(&json!("#000006")))
        .await
        .unwrap();
    let r = s.resolve_inherited(&component, "color").await.unwrap();
    expect(&r, "#000006", "contains", &context);

    s.set_inherited(&container, "color", Some(&json!("#000007")))
        .await
        .unwrap();
    let r = s.resolve_inherited(&component, "color").await.unwrap();
    expect(&r, "#000007", "contains", &container);

    // through all of that the component itself was never written: nothing is copied down
    assert_eq!(rev(component.clone()).await, before);
    assert!(raw_doc(&s, &component).await.get("color").is_none());

    // changing the container changes what the component reads, again without writing it
    s.set_inherited(&container, "color", Some(&json!("#0000aa")))
        .await
        .unwrap();
    let r = s.resolve_inherited(&component, "color").await.unwrap();
    expect(&r, "#0000aa", "contains", &container);
    assert_eq!(rev(component.clone()).await, before);

    // an explicit value on the node overrides …
    let r = s
        .set_inherited(&component, "color", Some(&json!("#00ff00")))
        .await
        .unwrap();
    expect(&r, "#00ff00", "self", &component);
    assert_eq!(raw_doc(&s, &component).await["color"], "#00ff00");
    // … and clearing it restores inheritance (the property is removed, not nulled)
    let r = s.set_inherited(&component, "color", None).await.unwrap();
    expect(&r, "#0000aa", "contains", &container);
    assert!(raw_doc(&s, &component).await.get("color").is_none());

    // a wrong value, or a property that is not inherited, is refused
    assert!(s
        .set_inherited(&component, "color", Some(&json!("no such color!")))
        .await
        .is_err());
    assert!(s
        .set_inherited(&component, "title", Some(&json!("x")))
        .await
        .is_err());
    assert!(s.resolve_inherited(&component, "title").await.is_err());

    // language and build targets use the same resolver (N-11)
    s.set_inherited(&component, "language", None).await.unwrap();
    s.set_inherited(&component, "build_targets", None)
        .await
        .unwrap();
    s.set_inherited(&container, "language", Some(&json!("rust")))
        .await
        .unwrap();
    s.set_inherited(&container, "build_targets", Some(&json!(["linux/arm64"])))
        .await
        .unwrap();
    let all = s.inherited(&component).await.unwrap();
    assert_eq!(all["type"], "component");
    assert_eq!(all["properties"]["language"]["value"], "rust");
    assert_eq!(all["properties"]["language"]["source"], container.as_str());
    assert_eq!(
        all["properties"]["build_targets"]["value"],
        json!(["linux/arm64"])
    );
    assert_eq!(all["properties"]["color"]["value"], "#0000aa");
    let t = s.effective_build_targets(&component).await.unwrap();
    assert_eq!(t["build_targets"], json!(["linux/arm64"]));
    assert_eq!(t["inherited"], true);
    assert_eq!(t["source"], container.as_str());
    assert_eq!(t["via"], "contains");
    // an interpreted language inherited from the container means no build targets
    s.set_inherited(&container, "language", Some(&json!("python")))
        .await
        .unwrap();
    let t = s.effective_build_targets(&component).await.unwrap();
    assert_eq!(t["build_targets"], json!([]));
    assert_eq!(t["source"], "interpreted");
    s.drop_db().await.unwrap();
}

// ------------------------------------------------------------------ N-14 to N-19

#[tokio::test]
async fn six_top_hubs_and_every_member_in_exactly_one() {
    let s = temp_store("a10hubs").await.unwrap();
    // the six top hubs hang from the cluster
    let tops =
        s.db.aql_raw(
            "FOR e IN @@hh FILTER e._from == @c SORT e._to RETURN e._to",
            json!({"@hh": HAS_HUB, "c": CLUSTER_ID}),
        )
        .await
        .unwrap();
    assert_eq!(
        tops,
        vec![
            json!("hubs/audit_logs"),
            json!("hubs/orgs"),
            json!("hubs/projects"),
            json!("hubs/remote_agents"),
            json!("hubs/users"),
            json!("hubs/work_queue"),
        ]
    );
    for h in s.list_hubs(None).await.unwrap() {
        assert_eq!(h["_key"], h["kind"], "a top hub is named after its kind");
        assert_eq!(h["name"], h["kind"]);
        assert_eq!(h["top"], true);
        assert_eq!(h["type"], "hub");
    }

    let alice = human(&s, "alice").await;
    let org = s.create_org(&alice, "Acme").await.unwrap();
    let org_key = org["_key"]
        .as_str()
        .or(org["key"].as_str())
        .unwrap()
        .to_string();
    let agent = s.create_agent_user(&alice, "helper", None).await.unwrap();
    let agent_key = agent["key"]
        .as_str()
        .or(agent["_key"].as_str())
        .unwrap()
        .to_string();
    let proj = s
        .create_owned_project(&alice, "Shop", "", None)
        .await
        .unwrap();
    let pid = proj["id"].as_str().unwrap().to_string();
    let w = s
        .enqueue(
            &serde_json::from_value(
                json!({"project": pid, "agent_type": "coding", "kind": "implement"}),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    s.audit(Some(&alice), Some(&pid), "test.action", 200, json!({}))
        .await
        .unwrap();
    let audit =
        s.db.aql_raw(
            "FOR a IN audit_log SORT a.at DESC LIMIT 1 RETURN a._id",
            json!({}),
        )
        .await
        .unwrap()[0]
            .as_str()
            .unwrap()
            .to_string();

    let members = [
        (format!("users/{}", alice.user), "users"),
        (format!("orgs/{org_key}"), "orgs"),
        (format!("remote_agents/{agent_key}"), "remote_agents"),
        (format!("projects/{pid}"), "projects"),
        (w["_id"].as_str().unwrap().to_string(), "work_queue"),
        (audit, "audit_logs"),
    ];
    for (id, hub) in &members {
        // exactly one has_member edge, from the top hub of its kind
        let edges =
            s.db.aql_raw(
                "FOR e IN @@hm FILTER e._to == @id RETURN e._from",
                json!({"@hm": HAS_MEMBER, "id": id}),
            )
            .await
            .unwrap();
        assert_eq!(edges, vec![json!(format!("hubs/{hub}"))], "{id}");
        assert_eq!(s.hub_of(id).await.unwrap().unwrap()["_key"], *hub, "{id}");
        // a second membership is refused, by the store …
        match s.join_hub(id, None).await {
            Err(StoreError::Conflict(m)) => assert!(m.contains("exactly one hub"), "{m}"),
            other => panic!("{id} joined twice: {other:?}"),
        }
        // … and by the database: the edge's key is the member
        let direct =
            s.db.db_raw(
                Method::POST,
                "/_api/document/has_member",
                Some(&json!({"_key": kodehub_store::hubs::member_edge_key(id),
                             "_from": format!("hubs/{hub}"), "_to": id})),
            )
            .await;
        assert!(direct.is_err_and(|e| e.is_unique_violation()), "{id}");
    }
    // no member of any kind is outside a hub
    for k in ontology().hub_kinds() {
        let loose =
            s.db.aql_raw(
                "FOR d IN @@c FILTER DOCUMENT(@@hm, CONCAT(@c, '.', d._key)) == null RETURN d._id",
                json!({"@c": k.member_collection, "c": k.member_collection, "@hm": HAS_MEMBER}),
            )
            .await
            .unwrap();
        assert!(loose.is_empty(), "{loose:?}");
    }

    // N-16: a child hub of the same kind; another kind is refused
    let sales = s
        .create_hub(
            "users",
            Some("users"),
            "Sales",
            Some("the sales team"),
            Some(&json!({"time_zone": "Europe/Paris"})),
        )
        .await
        .unwrap();
    assert_eq!(sales["_key"], "users.sales");
    assert_eq!(sales["kind"], "users");
    assert_eq!(sales["member_count"], 0);
    assert_eq!(
        s.hub_parent("users.sales").await.unwrap().as_deref(),
        Some("users")
    );
    match s
        .create_hub("users", Some("orgs"), "Partners", None, None)
        .await
    {
        Err(StoreError::Invalid(m)) => assert!(m.contains("parent's kind"), "{m}"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        s.create_hub("users", None, "Sales", None, None).await,
        Err(StoreError::Conflict(_))
    ));
    // a member cannot be put in a hub of another kind
    assert!(matches!(
        s.move_member(&format!("orgs/{org_key}"), "users.sales")
            .await,
        Err(StoreError::Invalid(_))
    ));

    // N-17: a user in `sales` resolves time_zone from itself, then sales, then users, then the
    // cluster
    let bob = human(&s, "bob").await;
    let bob_id = format!("users/{}", bob.user);
    s.move_member(&bob_id, "users.sales").await.unwrap();
    assert_eq!(
        s.hub_of(&bob_id).await.unwrap().unwrap()["_key"],
        "users.sales"
    );
    let chain: Vec<String> = s
        .hub_chain("users.sales")
        .await
        .unwrap()
        .iter()
        .map(|h| h["_key"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(chain, ["users.sales", "users"]);
    s.set_cluster_defaults(&json!({"time_zone": "UTC"}))
        .await
        .unwrap();
    s.update_hub(
        "users",
        &json!({"defaults": {"time_zone": "America/New_York"}}),
    )
    .await
    .unwrap();
    let tz = |id: String| {
        let s = s.clone();
        async move { s.resolve_inherited(&id, "time_zone").await.unwrap() }
    };
    let r = tz(bob_id.clone()).await;
    assert_eq!(
        (r["value"].as_str(), r["source"].as_str()),
        (Some("Europe/Paris"), Some("hubs/users.sales"))
    );
    // alice is in the top hub only
    let r = tz(format!("users/{}", alice.user)).await;
    assert_eq!(
        (r["value"].as_str(), r["source"].as_str()),
        (Some("America/New_York"), Some("hubs/users"))
    );
    s.update_hub("users.sales", &json!({"defaults": {}}))
        .await
        .unwrap();
    let r = tz(bob_id.clone()).await;
    assert_eq!(
        (r["value"].as_str(), r["source"].as_str()),
        (Some("America/New_York"), Some("hubs/users"))
    );
    s.update_hub("users", &json!({"defaults": {}}))
        .await
        .unwrap();
    let r = tz(bob_id.clone()).await;
    assert_eq!(
        (r["value"].as_str(), r["via"].as_str()),
        (Some("UTC"), Some("cluster"))
    );
    let r = s
        .set_inherited(&bob_id, "time_zone", Some(&json!("Asia/Tokyo")))
        .await
        .unwrap();
    assert_eq!(
        (r["value"].as_str(), r["via"].as_str()),
        (Some("Asia/Tokyo"), Some("self"))
    );

    // N-18: hub defaults are validated against the member kind
    for bad in [
        json!({"shoe_size": 44}),        // not a property of a user
        json!({"time_zone": 5}),         // wrong type
        json!({"username": "everyone"}), // a property, but not an inherited one
        json!({"rate_limit": 10}),       // inherited, but by remote agents, not users
    ] {
        match s.update_hub("users.sales", &json!({"defaults": bad})).await {
            Err(StoreError::Invalid(_)) => {}
            other => panic!("defaults {bad} accepted: {other:?}"),
        }
        assert!(s
            .create_hub("users", None, "Bad", None, Some(&bad))
            .await
            .is_err());
    }
    assert!(s
        .update_hub("remote_agents", &json!({"defaults": {"rate_limit": 10}}))
        .await
        .is_ok());
    // kind and member_count are not writable
    assert!(s
        .update_hub("users.sales", &json!({"kind": "orgs"}))
        .await
        .is_err());
    assert!(s
        .update_hub("users.sales", &json!({"member_count": 99}))
        .await
        .is_err());
    s.drop_db().await.unwrap();
}

#[tokio::test]
async fn member_count_is_maintained_and_large_hubs_are_never_walked() {
    let s = temp_store("a10count").await.unwrap();
    let pid = s.project_id().unwrap();
    let count = |hub: &'static str| {
        let s = s.clone();
        async move {
            s.get_hub(hub).await.unwrap()["member_count"]
                .as_i64()
                .unwrap()
        }
    };
    let start = count("work_queue").await;
    // 1,000 inserts, many at once (the counter is updated in the same query as the insert)
    let mut ids = vec![];
    for batch in 0..20 {
        let mut set = tokio::task::JoinSet::new();
        for i in 0..50 {
            let (s, pid) = (s.clone(), pid.clone());
            set.spawn(async move {
                s.enqueue(
                    &serde_json::from_value(json!({
                        "project": pid, "agent_type": "coding", "kind": "implement",
                        "target": format!("code/{pid}.t{batch}_{i}"),
                    }))
                    .unwrap(),
                )
                .await
                .unwrap()["_id"]
                    .as_str()
                    .unwrap()
                    .to_string()
            });
        }
        while let Some(r) = set.join_next().await {
            ids.push(r.unwrap());
        }
    }
    assert_eq!(ids.len(), 1000);
    assert_eq!(count("work_queue").await, start + 1000);
    // 10 removals
    for id in ids.iter().take(10) {
        s.leave_hub(id).await.unwrap();
        s.db.db_raw(Method::DELETE, &format!("/_api/document/{id}"), None)
            .await
            .unwrap();
    }
    assert_eq!(count("work_queue").await, start + 990);
    // the counter is the truth: it equals the edges, without anyone having to count them
    let edges =
        s.db.aql_raw(
            "RETURN LENGTH(FOR e IN @@hm FILTER e._from == 'hubs/work_queue' RETURN 1)",
            json!({"@hm": HAS_MEMBER}),
        )
        .await
        .unwrap()[0]
            .as_i64()
            .unwrap();
    assert_eq!(edges, start + 990);

    // the members of the work_queue and audit_logs hubs are not listed or walked
    for hub in ["work_queue", "audit_logs"] {
        match s.hub_members(hub, 10).await {
            Err(StoreError::Invalid(m)) => assert!(m.contains("not walked"), "{m}"),
            other => panic!("{hub} listed its members: {other:?}"),
        }
        for dir in ["outbound", "any"] {
            let r = s
                .traverse(&format!("hubs/{hub}"), dir, &[HAS_MEMBER.to_string()], 1)
                .await;
            assert!(
                matches!(r, Err(StoreError::Invalid(_))),
                "{hub} {dir}: {r:?}"
            );
        }
    }
    // from a work item, `any` would come back out through the hub
    let r = s
        .traverse(&ids[20], "any", &[HAS_MEMBER.to_string()], 2)
        .await;
    assert!(matches!(r, Err(StoreError::Invalid(_))), "{r:?}");
    // a small hub lists its members
    assert!(s
        .hub_members("projects", 10)
        .await
        .unwrap()
        .contains(&json!(format!("projects/{pid}"))));

    // work items are listed by an indexed query on their own collection
    for (by_project, by_state) in [(true, true), (true, false), (false, true)] {
        let q = kodehub_store::queue::work_items_query(by_project, by_state);
        assert!(!q.contains("has_member") && !q.contains("hubs"), "{q}");
        let mut bind = json!({"@w": "work_items", "l": 50});
        if by_project {
            bind["p"] = json!(pid);
        }
        if by_state {
            bind["s"] = json!("queued");
        }
        let plan =
            s.db.db_raw(
                Method::POST,
                "/_api/explain",
                Some(&json!({"query": q, "bindVars": bind})),
            )
            .await
            .unwrap();
        let nodes: Vec<&str> = plan["plan"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["type"].as_str().unwrap())
            .collect();
        assert!(
            nodes.contains(&"IndexNode"),
            "{by_project} {by_state}: {nodes:?}"
        );
        assert!(!nodes.contains(&"EnumerateCollectionNode"), "{nodes:?}");
        assert!(!nodes.contains(&"TraversalNode"), "{nodes:?}");
        let collections: Vec<&str> = plan["plan"]["collections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        assert_eq!(collections, ["work_items"]);
    }
    let listed = s
        .list_work_items(Some(&pid), Some("queued"), 2000)
        .await
        .unwrap();
    assert_eq!(listed.len(), 990);
    assert_eq!(listed[0]["type"], "work_item");
    s.drop_db().await.unwrap();
}
