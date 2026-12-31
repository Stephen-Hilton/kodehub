//! Git import (spec §13.1): the import container's code units are staged in the project (the
//! `import_staging` system collection, not graph data); the import agent maps them onto
//! contexts, containers and components; the mapping becomes the proposal of the agent's work
//! item, whose acceptance makes the code versions in the current release.
//!
//! Imported code arrives without Kodehub requirements, so every component gets a generated
//! requirement — "preserve the behaviour of the imported code" — that applies to it. That keeps
//! the code traceable (no orphans) until humans and agents write real requirements.

use std::collections::BTreeMap;

use kodehub_core::model::{now_iso, Kind, Language};
use serde_json::{json, Value};

use crate::proposals::ProposeVersion;
use crate::{Result, Store, StoreError};

fn unit_key(id: &str) -> String {
    blake3::hash(id.as_bytes()).to_hex()[..24].to_string()
}

impl Store {
    /// Stage parsed units of an import (replacing any earlier staging of the same import).
    pub async fn stage_import(&self, import: &str, meta: &Value, units: &[Value]) -> Result<usize> {
        let project = self.db.require_project()?;
        self.aql(
            "FOR u IN @@import_staging FILTER u.import == @i REMOVE u IN @@import_staging",
            json!({"i": import}),
        )
        .await?;
        for chunk in units.chunks(200) {
            let docs: Vec<Value> = chunk
                .iter()
                .map(|u| {
                    let mut d = u.clone();
                    d["_key"] = json!(crate::arango::qualify(
                        &project,
                        &unit_key(&format!("{import}|{}", u["id"].as_str().unwrap_or("")))
                    ));
                    d["import"] = json!(import);
                    d["repo_url"] = meta["repo_url"].clone();
                    d["commit"] = meta["commit"].clone();
                    d["state"] = json!("staged");
                    d
                })
                .collect();
            for d in docs {
                self.db.insert("import_staging", &d, None).await?;
            }
        }
        Ok(units.len())
    }

    pub async fn import_staging(&self, import: &str) -> Result<Vec<Value>> {
        self.aql(
            "FOR u IN @@import_staging FILTER u.import == @i AND u.state != 'source'
               SORT u.file, u.name RETURN u",
            json!({"i": import}),
        )
        .await
    }

    /// Accept an import proposal: the code is imported as it was, so there are no Kodehub
    /// tests to run yet and no code review; orphan checks still apply (each component has its
    /// generated requirement).
    pub async fn accept_import(
        &self,
        work_item: &str,
        by: &str,
    ) -> Result<crate::proposals::AcceptChecks> {
        let p = self.get_proposal(work_item).await?;
        if p["import"] != true {
            return Err(StoreError::Invalid("not an import proposal".into()));
        }
        let mut hist = p["history"].as_array().cloned().unwrap_or_default();
        hist.push(json!({"state": "ready", "at": now_iso(), "by": by, "note": "git import"}));
        self.patch_proposal(work_item, json!({"state": "ready", "history": hist}))
            .await?;
        self.accept_bypassing_tests(work_item, by).await
    }
}

/// The first paragraph of a doc comment, on one line.
fn first_paragraph(doc: &str) -> String {
    doc.split("\n\n")
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Apply a C4 mapping of an import, from the import agent or from the person who imports:
/// `{import, contexts: [{name, description}], containers: [{name, parent, description}],
///   components: [{name, parent, description, units: [unit id, id prefix or file],
///                 exercises: [names or ids of the nodes its tests exercise]}]}`.
///
/// A unit goes to the first component that names it. Rust and Python units become code and
/// test nodes; a file in any other language becomes one code node of kind `module`, kept
/// whole and marked not decomposed (v0.1 spec §13.1). `calls` and `depends_on` edges are
/// read from the bodies when the proposal is accepted, as for any change. A test that calls
/// no code node directly is attached (`tested_with`) to what its component `exercises`:
/// by default the component itself, or its parent when the component holds only tests.
pub async fn apply_mapping(s: &Store, m: &Value, work_item: &str, by: &str) -> Result<Value> {
    let import = m["import"]
        .as_str()
        .ok_or_else(|| StoreError::Invalid("the mapping names its import".into()))?;
    let units = s.import_staging(import).await?;
    if units.is_empty() {
        return Err(StoreError::Invalid(format!(
            "no units staged for import {import}"
        )));
    }
    let project = s.db.require_project()?;
    let id_of = |level: &str, name: &str| {
        let coll = match level {
            "context" => "contexts",
            "container" => "containers",
            _ => "components",
        };
        format!(
            "{coll}/{}",
            crate::arango::qualify(&project, &crate::slug(name))
        )
    };
    let named = |list: &str, x: &str| {
        m[list]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c["name"] == x))
    };
    let resolve_parent = |p: &Value, default: &str| -> String {
        match p.as_str() {
            Some(x) if x.contains('/') => s.db.qid(x).unwrap_or_else(|_| x.to_string()),
            Some(x) => {
                // a bare name: a container if one is mapped by that name, else a context
                id_of(
                    if named("containers", x) {
                        "container"
                    } else {
                        "context"
                    },
                    x,
                )
            }
            None => default.to_string(),
        }
    };
    let mut made = Vec::new();
    for c in m["contexts"].as_array().cloned().unwrap_or_default() {
        let mut n = c.clone();
        n["level"] = json!("context");
        n["parent"] = json!(s.philosophy_id()?);
        n["planned_by"] = json!(by);
        made.push(s.create_planned_node(&n).await?);
    }
    let first_ctx = made
        .first()
        .cloned()
        .map(Ok)
        .unwrap_or_else(|| s.philosophy_id())?;
    for c in m["containers"].as_array().cloned().unwrap_or_default() {
        let mut n = c.clone();
        n["level"] = json!("container");
        n["parent"] = json!(resolve_parent(&c["parent"], &first_ctx));
        made.push(s.create_planned_node(&n).await?);
    }
    // units → component
    let mut assigned: BTreeMap<String, String> = BTreeMap::new();
    let mut components = Vec::new();
    // component id → (its parent, the nodes its tests exercise when the mapping names them)
    let mut exercises: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    // a unit or a file named in full goes where it is named, before any prefix is looked at
    // (`src/main.js` is also how `src/main.jsx` starts)
    let mut in_full = BTreeMap::new();
    for c in m["components"].as_array().into_iter().flatten() {
        for pat in c["units"].as_array().into_iter().flatten() {
            if let Some(p) = pat.as_str().filter(|p| !p.is_empty()) {
                in_full
                    .entry(p.to_string())
                    .or_insert_with(|| crate::slug(c["name"].as_str().unwrap_or("imported")));
            }
        }
    }
    for c in m["components"].as_array().cloned().unwrap_or_default() {
        let name = c["name"].as_str().unwrap_or("imported").to_string();
        let mut n = c.clone();
        n["level"] = json!("component");
        let parent = resolve_parent(&c["parent"], &first_ctx);
        n["parent"] = json!(parent);
        let cid = s.create_planned_node(&n).await?;
        components.push((cid.clone(), name.clone()));
        let named_nodes: Vec<String> = c["exercises"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|x| {
                        if x.contains('/') {
                            s.db.qid(x).unwrap_or_else(|_| x.to_string())
                        } else if named("components", x) {
                            id_of("component", x)
                        } else if named("containers", x) {
                            id_of("container", x)
                        } else {
                            id_of("context", x)
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        exercises.insert(cid.clone(), (parent, named_nodes));
        for pat in c["units"].as_array().cloned().unwrap_or_default() {
            let pat = pat.as_str().unwrap_or("");
            for u in &units {
                let uid = u["id"].as_str().unwrap_or("");
                let named = in_full
                    .get(uid)
                    .or_else(|| in_full.get(u["file"].as_str().unwrap_or("")));
                if named.is_some_and(|n| *n != crate::slug(&name)) {
                    continue;
                }
                if !pat.is_empty()
                    && (uid == pat || uid.starts_with(pat) || u["file"].as_str() == Some(pat))
                {
                    assigned
                        .entry(uid.to_string())
                        .or_insert_with(|| cid.clone());
                }
            }
        }
    }
    // anything the mapping left out still lands somewhere visible
    let leftovers: Vec<&Value> = units
        .iter()
        .filter(|u| !assigned.contains_key(u["id"].as_str().unwrap_or("")))
        .collect();
    if !leftovers.is_empty() {
        let n = json!({"level": "component", "name": "unmapped imported code", "parent": first_ctx, "planned_by": by});
        let cid = s.create_planned_node(&n).await?;
        components.push((cid.clone(), "unmapped imported code".into()));
        exercises.insert(cid.clone(), (first_ctx.clone(), vec![]));
        for u in leftovers {
            assigned.insert(u["id"].as_str().unwrap_or("").to_string(), cid.clone());
        }
    }
    // one generated requirement per component keeps the imported code traceable
    let mut reqs = Vec::new();
    for (cid, name) in &components {
        let rk = s.db.pkey(&format!("imported-{}", crate::slug(name)))?;
        if s.db.get("requirements", &rk, None).await.is_err() {
            s.create_requirement(json!({
                "_key": rk, "title": format!("Preserve imported behaviour: {name}"),
                "statement": format!("{name} keeps the behaviour of the code imported from {}.", units[0]["repo_url"].as_str().unwrap_or("Git")),
                "intent": "Generated at import; replace with real requirements.", "kind": "technical",
                "covered_revision": 1, "tags": ["imported"],
            }))
            .await?;
        }
        let rid = format!("requirements/{rk}");
        s.db.insert_ignore(
            "applies_to",
            &json!({"_key": crate::edge_key("applies_to", &rid, cid), "_from": rid, "_to": cid}),
            None,
        )
        .await?;
        reqs.push(rk);
    }
    // the import proposal: every unit becomes a version of a new code or test node
    let cs = s
        .open_proposal(
            work_item,
            &format!(
                "Import {}",
                units[0]["repo_url"].as_str().unwrap_or("repository")
            ),
            &format!(
                "Git import {import} at {}",
                units[0]["commit"].as_str().unwrap_or("?")
            ),
            &reqs,
            by,
        )
        .await?;
    let key = cs["_key"].as_str().unwrap_or_default().to_string();
    s.patch_proposal(&key, json!({"import": true, "import_id": import}))
        .await?;
    let mut pvs: Vec<ProposeVersion> = Vec::new();
    let mut opaque = 0usize;
    for u in &units {
        let uid = u["id"].as_str().unwrap_or("");
        let comp = assigned.get(uid).cloned().unwrap_or_default();
        let file = u["file"].as_str().unwrap_or("");
        let language = u["language"]
            .as_str()
            .and_then(Language::from_name)
            .or_else(|| Language::of_file(file))
            .unwrap_or(Language::Text);
        let kind = match u["kind"].as_str() {
            Some("function") => Some(Kind::Function),
            Some("class") => Some(Kind::Class),
            Some("enum") => Some(Kind::Enum),
            Some("trait") => Some(Kind::Trait),
            Some("test") => Some(Kind::Test),
            _ => None,
        };
        let decomposed = u["decomposed"] == true && language.is_decomposed();
        let mut attributes = json!({"imported_from": u["file"], "import": import});
        let kind = match kind {
            Some(k) if decomposed => k,
            // a file kept whole: one code node per file, marked as not yet decomposed
            _ => {
                attributes["decomposed"] = json!(false);
                opaque += 1;
                Kind::Module
            }
        };
        if u["rust"].is_object() {
            attributes["rust"] = u["rust"].clone();
        }
        let doc = first_paragraph(u["rust"]["doc"].as_str().unwrap_or(""));
        pvs.push(ProposeVersion {
            symbol: None,
            display_name: u["name"].as_str().map(str::to_string),
            kind: Some(kind),
            language: Some(language),
            visibility: serde_json::from_value(u["visibility"].clone()).ok(),
            signature: u["signature"].as_str().unwrap_or("").into(),
            body: u["body"].as_str().unwrap_or("").into(),
            attributes: Some(attributes),
            component: Some(crate::key_of(&comp).to_string()),
            member_of: u["member_of"]
                .as_str()
                .filter(|_| kind != Kind::Test && kind != Kind::Module)
                .map(|t| crate::proposals::new_symbol_key(language, t)),
            verifies: vec![],
            tests_for: vec![],
            description: Some(if doc.is_empty() {
                format!("Imported from {file}")
            } else {
                doc
            }),
            by: Some(by.to_string()),
        });
    }
    let proposed = s.propose_new_versions(&key, &pvs).await?;
    if proposed > 0 {
        s.accept_import(&key, by).await?;
        // a test that no code node is tested with is attached to what its component
        // exercises, so every imported test hangs from something (`tested_with`)
        let loose = s
            .aql(
                "FOR t IN @@tests FILTER t.work_item == @w
                   FILTER LENGTH(FOR e IN @@tested_with FILTER e._to == t._id LIMIT 1 RETURN 1) == 0
                   LET c = FIRST(FOR e IN @@contains FILTER e._to == t._id RETURN e._from)
                   RETURN {test: t._id, component: c,
                           only_tests: LENGTH(FOR e IN @@contains FILTER e._from == c
                                                AND STARTS_WITH(e._to, 'code/') LIMIT 1 RETURN 1) == 0}",
                json!({"w": crate::key_of(&key)}),
            )
            .await?;
        let mut edges = Vec::new();
        for l in &loose {
            let (Some(t), Some(c)) = (l["test"].as_str(), l["component"].as_str()) else {
                continue;
            };
            let targets: Vec<String> = match exercises.get(c) {
                Some((_, named)) if !named.is_empty() => named.clone(),
                Some((parent, _))
                    if l["only_tests"] == true && !parent.starts_with("projects/") =>
                {
                    vec![parent.clone()]
                }
                _ => vec![c.to_string()],
            };
            for from in targets {
                edges.push(json!({"_key": crate::edge_key("tested_with", &from, t),
                                  "_from": from, "_to": t}));
            }
        }
        s.db.insert_many_ignore("tested_with", &edges, None).await?;
    }
    s.place_source(import, crate::key_of(&key), &units).await?;
    s.aql(
        "FOR u IN @@import_staging FILTER u.import == @i AND u.state == 'staged'
           UPDATE u WITH {state: 'imported'} IN @@import_staging",
        json!({"i": import}),
    )
    .await?;
    Ok(
        json!({"work_item": key, "imported": proposed - opaque.min(proposed), "opaque": opaque,
              "components": components.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), "nodes": made}),
    )
}
