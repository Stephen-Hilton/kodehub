//! The files of an imported repository, kept beside the graph and written back from it
//! (D-194).
//!
//! Each file is one record of the import (`import_staging`, state `source`): its path, its
//! Git mode, its content (a text here, anything else in the object store) and the place of
//! every node made from it. The records never change. A release's repository is these files
//! with the versions of that release written into their places (`kodehub_core::source`), so
//! two releases differ exactly where their versions do.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use kodehub_core::model::{Kind, Language};
use kodehub_core::source::{added, rebuild, Now, Said, Span};
use kodehub_storage::BUCKET;
use serde_json::{json, Value};

use crate::{Result, Store, StoreError};

const LINK: &str = "120000";

fn invalid(m: impl Into<String>) -> StoreError {
    StoreError::Invalid(m.into())
}

/// A path inside the repository: relative, never climbing out, never Git's own folder.
fn inside(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0'])
        && path.split('/').enumerate().all(|(i, p)| {
            !matches!(p, "" | "." | "..") && !(i == 0 && p.eq_ignore_ascii_case(".git"))
        })
}

pub struct SourceFile {
    pub path: String,
    /// `100644`, `100755` or `120000` (the content is then the name the link holds).
    pub mode: String,
    pub bytes: Vec<u8>,
}

/// The repository of one release.
pub struct SourceTree {
    pub files: Vec<SourceFile>,
    /// The paths that differ from what was imported.
    pub changed: Vec<String>,
    /// Changes that could not be written into a file.
    pub problems: Vec<String>,
}

impl SourceTree {
    /// The files as a tar archive under `root` (`""` or `name/`). A link that leaves the
    /// repository is left out.
    pub fn write_tar(&self, tb: &mut tar::Builder<Vec<u8>>, root: &str) -> Result<()> {
        for f in &self.files {
            let bad = |e: std::io::Error| invalid(format!("archive: {}: {e}", f.path));
            let mut h = tar::Header::new_gnu();
            h.set_mtime(0);
            let path = format!("{root}{}", f.path);
            if f.mode == LINK {
                let to = String::from_utf8_lossy(&f.bytes).to_string();
                if !link_stays(&f.path, &to) {
                    continue;
                }
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_size(0);
                h.set_mode(0o777);
                tb.append_link(&mut h, path, to).map_err(bad)?;
                continue;
            }
            h.set_size(f.bytes.len() as u64);
            h.set_mode(if f.mode == "100755" { 0o755 } else { 0o644 });
            tb.append_data(&mut h, path, f.bytes.as_slice())
                .map_err(bad)?;
        }
        Ok(())
    }
}

impl SourceTree {
    /// The files alone, as a tar archive.
    pub fn tar(&self) -> Result<Vec<u8>> {
        let mut tb = tar::Builder::new(Vec::new());
        self.write_tar(&mut tb, "")?;
        tb.into_inner()
            .map_err(|e| invalid(format!("archive: {e}")))
    }
}

/// True when a link at `path` to `to` ends inside the repository.
fn link_stays(path: &str, to: &str) -> bool {
    let mut depth = path.split('/').count() as i64 - 1;
    !to.is_empty()
        && !to.starts_with('/')
        && to.split('/').all(|p| {
            match p {
                "" | "." => {}
                ".." => depth -= 1,
                _ => depth += 1,
            }
            depth >= 0
        })
}

fn said(name: &str, v: &Value) -> Result<Said> {
    let field = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Ok(Said {
        name: name.to_string(),
        kind: serde_json::from_value::<Kind>(v["kind"].clone())
            .map_err(|e| invalid(format!("{name}: {e}")))?,
        language: Language::from_name(v["language"].as_str().unwrap_or_default())
            .unwrap_or(Language::Text),
        signature: field("signature"),
        body: field("body"),
        attributes: v["attributes"].clone(),
    })
}

/// Which file a node made after the import goes into: the one of the longest module its name
/// starts with. Gives the file's index and the rest of the name.
fn home_of<'a>(records: &[Value], language: Language, name: &'a str) -> Option<(usize, &'a str)> {
    let sep = if language == Language::Python {
        "."
    } else {
        "::"
    };
    records
        .iter()
        .enumerate()
        .filter(|(_, r)| r["language"] == language.as_str())
        .filter_map(|(i, r)| {
            let module = r["module"].as_str()?;
            let rest = if module.is_empty() {
                name
            } else {
                name.strip_prefix(module)?.strip_prefix(sep)?
            };
            let spans = r["spans"].as_array().map_or(0, Vec::len);
            Some(((module.len(), spans, std::cmp::Reverse(i)), (i, rest)))
        })
        .max_by_key(|x| x.0)
        .map(|x| x.1)
}

impl Store {
    /// Keep the files of an import, before its code is placed.
    pub async fn stage_source(&self, import: &str, files: &[Value]) -> Result<()> {
        let project = self.db.require_project()?;
        let mut seen = BTreeSet::new();
        for f in files {
            let path = f["path"].as_str().unwrap_or_default();
            if !inside(path) || !seen.insert(path) {
                return Err(invalid(format!("`{path}` is not a path of a repository")));
            }
            let mode = f["mode"].as_str().unwrap_or("100644");
            if !["100644", "100755", LINK].contains(&mode) {
                return Err(invalid(format!(
                    "{path}: `{mode}` is not the mode of a file"
                )));
            }
            let mut doc = json!({
                "_key": crate::arango::qualify(&project,
                    &blake3::hash(format!("{import}|source|{path}").as_bytes()).to_hex()[..24]),
                "import": import, "state": "source", "file": path, "mode": mode,
                "module": f["module"], "language": f["language"], "spans": f["spans"],
            });
            let bytes = match (f["text"].as_str(), f["base64"].as_str()) {
                (Some(t), _) => t.as_bytes().to_vec(),
                (_, Some(b)) => base64::engine::general_purpose::STANDARD
                    .decode(b)
                    .map_err(|e| invalid(format!("{path}: {e}")))?,
                _ => return Err(invalid(format!("{path} has no content"))),
            };
            let hash = blake3::hash(&bytes).to_hex().to_string();
            doc["hash"] = json!(hash);
            doc["size"] = json!(bytes.len());
            match f["text"].as_str().filter(|t| t.len() <= 512 * 1024) {
                Some(t) => doc["text"] = json!(t),
                None => {
                    let key = crate::objects::source_key(&project, &hash);
                    self.object_storage()
                        .put(BUCKET, &key, bytes)
                        .await
                        .map_err(|e| invalid(format!("object storage: {path}: {e}")))?;
                    doc["location"] = json!(key);
                }
            }
            self.db.insert("import_staging", &doc, None).await?;
        }
        Ok(())
    }

    /// The import is applied: its files name the nodes and versions their units became.
    pub(crate) async fn place_source(
        &self,
        import: &str,
        work_item: &str,
        units: &[Value],
    ) -> Result<()> {
        let records = self.source_records(Some(import)).await?;
        if records.is_empty() {
            return Ok(());
        }
        let made = self
            .aql(
                "FOR c IN UNION((FOR x IN @@code FILTER x.work_item == @w RETURN x),
                                (FOR x IN @@tests FILTER x.work_item == @w RETURN x))
                   RETURN {id: c._id, name: c.display_name, language: c.language}",
                json!({"w": work_item}),
            )
            .await?;
        let tree = self.tree(None).await?;
        let key = |l: &Value, n: &Value| {
            format!("{}|{}", l.as_str().unwrap_or(""), n.as_str().unwrap_or(""))
        };
        let nodes: BTreeMap<String, &str> = made
            .iter()
            .filter_map(|m| Some((key(&m["language"], &m["name"]), m["id"].as_str()?)))
            .collect();
        let of_unit: BTreeMap<&str, &str> = units
            .iter()
            .filter_map(|u| {
                Some((
                    u["id"].as_str()?,
                    *nodes.get(&key(&u["language"], &u["name"]))?,
                ))
            })
            .collect();
        for r in &records {
            let mut spans: Vec<Span> = serde_json::from_value(r["spans"].clone())
                .map_err(|e| invalid(format!("{}: {e}", r["file"])))?;
            for s in &mut spans {
                let node = of_unit.get(s.node.as_str()).copied();
                let (Some(node), Some(v)) = (node, node.and_then(|n| tree.version(n))) else {
                    return Err(invalid(format!(
                        "`{}` of {} did not become a node",
                        s.node, r["file"]
                    )));
                };
                s.node = node.to_string();
                s.version = v.to_string();
            }
            self.aql(
                "UPDATE @k WITH {spans: @s} IN @@import_staging",
                json!({"k": r["_key"], "s": spans}),
            )
            .await?;
        }
        Ok(())
    }

    async fn source_records(&self, import: Option<&str>) -> Result<Vec<Value>> {
        self.aql(
            "FOR u IN @@import_staging FILTER u.state == 'source'
               FILTER @i == null OR u.import == @i SORT u.file RETURN u",
            json!({"i": import}),
        )
        .await
    }

    /// The repository of a release. `None` for a project that was not imported with its files.
    pub async fn source_tree(&self, release: Option<&str>) -> Result<Option<SourceTree>> {
        let records = self.source_records(None).await?;
        if records.is_empty() {
            return Ok(None);
        }
        let rid = match release {
            Some(r) => self.resolve_release(r).await?,
            None => self.current_release().await?,
        };
        let tree = self.tree(Some(&rid)).await?;
        let mut spans: Vec<Vec<Span>> = Vec::new();
        for r in &records {
            spans.push(
                serde_json::from_value(r["spans"].clone())
                    .map_err(|e| invalid(format!("{}: {e}", r["file"])))?,
            );
        }
        // what is not as it was imported
        let mut wanted: BTreeSet<String> = BTreeSet::new();
        let mut placed: BTreeSet<&str> = BTreeSet::new();
        for s in spans.iter().flatten() {
            placed.insert(&s.node);
            if let Some(v) = tree.version(&s.node).filter(|v| *v != s.version) {
                wanted.extend([v.to_string(), s.version.clone(), s.node.clone()]);
            }
        }
        let new: Vec<&String> = tree
            .nodes_in("code")
            .chain(tree.nodes_in("tests"))
            .filter(|n| !placed.contains(n.as_str()))
            .collect();
        for n in &new {
            wanted.insert(n.to_string());
            wanted.extend(tree.version(n).map(str::to_string));
        }
        let ids: Vec<String> = wanted.into_iter().collect();
        let mut docs: BTreeMap<String, Value> = BTreeMap::new();
        for chunk in ids.chunks(500) {
            let mut got = self
                .aql(
                    "FOR id IN @ids LET d = DOCUMENT(id) FILTER d != null RETURN d",
                    json!({"ids": chunk}),
                )
                .await?;
            self.hydrate_sources(&mut got).await?;
            docs.extend(
                got.into_iter()
                    .filter_map(|d| Some((d["_id"].as_str()?.to_string(), d))),
            );
        }
        let version = |node: &str, v: &str| -> Result<Said> {
            let name = docs
                .get(node)
                .and_then(|d| d["display_name"].as_str())
                .unwrap_or(node);
            let d = docs
                .get(v)
                .ok_or_else(|| StoreError::NotFound(format!("version {v} of {name}")))?;
            said(name, d)
        };

        let mut out = SourceTree {
            files: Vec::new(),
            changed: Vec::new(),
            problems: Vec::new(),
        };
        // new nodes, by the file they go into
        let mut additions: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for n in new {
            let Some(v) = tree.version(n) else { continue };
            let s = version(n, v)?;
            if s.kind == Kind::Module {
                if !inside(&s.name) || records.iter().any(|r| r["file"] == json!(s.name)) {
                    out.problems
                        .push(format!("`{}` is not the path of a new file", s.name));
                    continue;
                }
                out.changed.push(s.name.clone());
                out.files.push(SourceFile {
                    path: s.name.clone(),
                    mode: "100644".into(),
                    bytes: format!("{}\n", s.body.trim_end_matches('\n')).into_bytes(),
                });
                continue;
            }
            let public = docs
                .get(n.as_str())
                .is_some_and(|d| d["visibility"] == "public");
            let home = home_of(&records, s.language, &s.name).filter(|(_, rest)| {
                // what is left of the name is an item, a method of a type, or a test
                s.kind == Kind::Test
                    || match rest.rsplit_once(if s.language == Language::Python {
                        "."
                    } else {
                        "::"
                    }) {
                        None => true,
                        Some((ty, _)) => {
                            s.kind == Kind::Function
                                && !ty.contains([':', '.'])
                                && ty.starts_with(|c: char| c.is_uppercase())
                        }
                    }
            });
            match home {
                Some((i, rest)) => additions
                    .entry(i)
                    .or_default()
                    .push(added(&s, public, rest)),
                None => out.problems.push(format!(
                    "`{}` belongs to no file of the repository: start its name with the module of one",
                    s.name
                )),
            }
        }
        let storage = self.object_storage();
        for (i, (r, spans)) in records.iter().zip(&spans).enumerate() {
            let path = r["file"].as_str().unwrap_or_default().to_string();
            let bytes = match (r["text"].as_str(), r["location"].as_str()) {
                (Some(t), _) => t.as_bytes().to_vec(),
                (_, Some(key)) => storage
                    .get(BUCKET, key)
                    .await
                    .map_err(|e| invalid(format!("object storage: {path}: {e}")))?
                    .ok_or_else(|| StoreError::NotFound(format!("the content of {path}")))?
                    .to_vec(),
                _ => return Err(StoreError::NotFound(format!("the content of {path}"))),
            };
            if r["hash"] != json!(blake3::hash(&bytes).to_hex().to_string()) {
                return Err(invalid(format!("{path} is not what was imported")));
            }
            let mode = r["mode"].as_str().unwrap_or("100644").to_string();
            let whole = spans.len() == 1 && spans[0].start == 0 && spans[0].end == bytes.len();
            if whole && tree.version(&spans[0].node).is_none() {
                out.changed.push(path);
                continue; // the file was taken away
            }
            let touched = additions.contains_key(&i)
                || spans
                    .iter()
                    .any(|s| tree.version(&s.node) != Some(s.version.as_str()));
            if !touched {
                out.files.push(SourceFile { path, mode, bytes });
                continue;
            }
            let text =
                String::from_utf8(bytes).map_err(|_| invalid(format!("{path} is not text")))?;
            let mut missing = None;
            let new = rebuild(&text, spans, |node| {
                let Some(s) = spans.iter().find(|s| s.node == node) else {
                    return Now::Same;
                };
                match tree.version(node) {
                    None => Now::Gone,
                    Some(v) if v == s.version => Now::Same,
                    Some(v) => match (version(node, &s.version), version(node, v)) {
                        (Ok(was), Ok(now)) => Now::Changed {
                            was: Box::new(was),
                            now: Box::new(now),
                        },
                        (Err(e), _) | (_, Err(e)) => {
                            missing = Some(e);
                            Now::Same
                        }
                    },
                }
            });
            if let Some(e) = missing {
                return Err(e);
            }
            match new {
                Ok(mut new) => {
                    for a in additions.remove(&i).unwrap_or_default() {
                        if !new.is_empty() && !new.ends_with('\n') {
                            new.push('\n');
                        }
                        new.push('\n');
                        new.push_str(&a);
                    }
                    out.changed.push(path.clone());
                    out.files.push(SourceFile {
                        path,
                        mode,
                        bytes: new.into_bytes(),
                    });
                }
                Err(e) => out.problems.push(format!("{path}: {e}")),
            }
        }
        out.files.sort_by(|a, b| a.path.cmp(&b.path));
        out.changed.sort();
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_links_stay_inside() {
        assert!(inside("src/main.rs") && inside(".github/x.yml"));
        for p in [
            "",
            "/etc/x",
            "../x",
            "a/../b",
            "a//b",
            ".git/config",
            "a\\b",
        ] {
            assert!(!inside(p), "{p}");
        }
        assert!(link_stays("a/b", "../c") && link_stays("b", "c/d"));
        assert!(!link_stays("b", "../c") && !link_stays("a/b", "/etc/hosts"));
    }

    #[test]
    fn a_new_node_goes_to_the_file_of_its_module() {
        let r = [
            json!({"language": "rust", "module": "", "spans": [1]}),
            json!({"language": "rust", "module": "", "spans": [1, 2]}),
            json!({"language": "rust", "module": "disk", "spans": []}),
            json!({"language": "python", "module": "disk", "spans": []}),
        ];
        assert_eq!(home_of(&r, Language::Rust, "disk::f"), Some((2, "f")));
        assert_eq!(
            home_of(&r, Language::Rust, "diskette"),
            Some((1, "diskette"))
        );
        assert_eq!(home_of(&r, Language::Python, "disk.f"), Some((3, "f")));
        assert_eq!(home_of(&r, Language::Python, "other.f"), None);
    }
}
