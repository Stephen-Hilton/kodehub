//! The packaging check (build spec A7, P-1 and P-3), run by `scripts/check-packaging.sh`.
//!
//! Given the root of a repository it fails unless:
//!
//! 1. every manifest is in a layer directory, `deploy/k8s/core/` or `deploy/k8s/hosted/`,
//!    and both exist (P-3);
//! 2. every object in a layer directory carries the label `kodehub/layer: <that layer>`, and
//!    so does the pod template of every workload (P-1);
//! 3. every workload and service is named `<layer>-…` (P-1). Stock software is exempt from
//!    the name, not from the label: a workload whose images are all someone else's (ArangoDB,
//!    SeaweedFS) and a service that selects such a workload;
//! 4. every Kodehub image a manifest starts is named `core-…` in the core layer, and `core-…`
//!    or `hosted-…` in the hosted layer;
//! 5. every image this repository builds or starts is named `core-…` or `hosted-…`: the
//!    Dockerfiles in `deploy/images/`, and every `kodehub/<name>:<tag>` in the deploy files,
//!    the scripts, the Makefile and the Rust sources.
//!
//! Usage: `cargo run -p kodehub-core --example check_packaging -- <root>`

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

const LAYERS: &[&str] = &["core", "hosted"];
const WORKLOADS: &[&str] = &[
    "Deployment",
    "StatefulSet",
    "DaemonSet",
    "Job",
    "CronJob",
    "Pod",
    "ReplicaSet",
];
/// Label keys that share the image namespace's spelling.
const LABEL_KEYS: &[&str] = &["layer", "role", "user"];
/// The image namespace of everything this repository builds.
const OURS: &str = "kodehub/";

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !matches!(name, "target" | "node_modules" | ".git" | ".kode") {
                files(&p, out);
            }
        } else {
            out.push(p);
        }
    }
}

/// `kodehub/core-web:dev` → `core-web`; someone else's image → None.
fn our_image(image: &str) -> Option<&str> {
    let rest = &image[image.find(OURS)? + OURS.len()..];
    Some(rest.split([':', '@']).next().unwrap_or(rest))
}

fn layer_of_name(name: &str) -> Option<&'static str> {
    LAYERS
        .iter()
        .copied()
        .find(|l| name.starts_with(&format!("{l}-")))
}

/// The pod template of a workload (a Pod is its own template; a CronJob nests one deeper).
fn pod_template(doc: &Value) -> &Value {
    match doc["kind"].as_str() {
        Some("Pod") => doc,
        Some("CronJob") => &doc["spec"]["jobTemplate"]["spec"]["template"],
        _ => &doc["spec"]["template"],
    }
}

fn images(doc: &Value) -> Vec<String> {
    let spec = &pod_template(doc)["spec"];
    ["containers", "initContainers"]
        .iter()
        .flat_map(|k| spec[*k].as_array().cloned().unwrap_or_default())
        .filter_map(|c| c["image"].as_str().map(str::to_string))
        .collect()
}

fn check_manifests(root: &Path, bad: &mut Vec<String>) -> usize {
    let k8s = root.join("deploy/k8s");
    let mut count = 0;
    // 1. nothing outside a layer directory
    let mut all = Vec::new();
    files(&k8s, &mut all);
    for f in &all {
        let rel = f.strip_prefix(&k8s).unwrap_or(f);
        let first = rel
            .components()
            .next()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .unwrap_or_default();
        if rel.components().count() < 2 || !LAYERS.contains(&first.as_str()) {
            bad.push(format!(
                "deploy/k8s/{}: a manifest belongs in deploy/k8s/core/ or deploy/k8s/hosted/ (P-3)",
                rel.display()
            ));
        }
    }
    for layer in LAYERS {
        let dir = k8s.join(layer);
        if !dir.is_dir() {
            bad.push(format!(
                "deploy/k8s/{layer}/ is missing (P-3: one directory per layer)"
            ));
            continue;
        }
        let mut fs = Vec::new();
        files(&dir, &mut fs);
        let mut docs: Vec<(String, Value)> = Vec::new();
        for f in fs.iter().filter(|f| {
            matches!(
                f.extension().and_then(|e| e.to_str()),
                Some("yaml") | Some("yml")
            )
        }) {
            let rel = f.strip_prefix(root).unwrap_or(f).display().to_string();
            let text = match std::fs::read_to_string(f) {
                Ok(t) => t,
                Err(e) => {
                    bad.push(format!("{rel}: {e}"));
                    continue;
                }
            };
            for d in serde_yaml::Deserializer::from_str(&text) {
                match Value::deserialize(d) {
                    Ok(v) if v.is_object() => docs.push((rel.clone(), v)),
                    Ok(_) => {}
                    Err(e) => {
                        // (the reader yields the same error for ever after the first)
                        bad.push(format!("{rel}: not valid YAML: {e}"));
                        break;
                    }
                }
            }
        }
        // stock workloads of this layer (every image is someone else's), by their `app` label
        let stock: BTreeSet<String> = docs
            .iter()
            .filter(|(_, d)| WORKLOADS.contains(&d["kind"].as_str().unwrap_or("")))
            .filter(|(_, d)| {
                let i = images(d);
                !i.is_empty() && i.iter().all(|i| our_image(i).is_none())
            })
            .filter_map(|(_, d)| {
                pod_template(d)["metadata"]["labels"]["app"]
                    .as_str()
                    .map(str::to_string)
            })
            .collect();
        for (file, d) in &docs {
            count += 1;
            let kind = d["kind"].as_str().unwrap_or("?");
            let name = d["metadata"]["name"].as_str().unwrap_or("?");
            let what = format!("{file}: {kind} `{name}`");
            if kind == "Namespace" {
                continue;
            }
            // 2. the layer label
            match d["metadata"]["labels"]["kodehub/layer"].as_str() {
                Some(l) if l == *layer => {}
                Some(l) => bad.push(format!(
                    "{what}: labelled kodehub/layer: {l} in the {layer} directory (P-1, P-3)"
                )),
                None => bad.push(format!("{what}: no kodehub/layer label (P-1)")),
            }
            let workload = WORKLOADS.contains(&kind);
            if workload {
                if pod_template(d)["metadata"]["labels"]["kodehub/layer"].as_str() != Some(*layer) {
                    bad.push(format!(
                        "{what}: its pods do not carry kodehub/layer: {layer} (P-1)"
                    ));
                }
                let imgs = images(d);
                // 4. the images it starts
                for i in &imgs {
                    if let Some(n) = our_image(i) {
                        let ok = match layer_of_name(n) {
                            Some("core") => true,
                            Some("hosted") => *layer == "hosted",
                            _ => false,
                        };
                        if !ok {
                            bad.push(format!(
                                "{what}: image `{i}` is not a {} image (P-1)",
                                if *layer == "core" {
                                    "core-"
                                } else {
                                    "core- or hosted-"
                                }
                            ));
                        }
                    }
                }
                // 3. its name
                let is_stock = !imgs.is_empty() && imgs.iter().all(|i| our_image(i).is_none());
                if !is_stock && !name.starts_with(&format!("{layer}-")) {
                    bad.push(format!(
                        "{what}: a {layer} workload is named `{layer}-…` (P-1)"
                    ));
                }
            }
            if kind == "Service" {
                let selects_stock = d["spec"]["selector"]["app"]
                    .as_str()
                    .is_some_and(|a| stock.contains(a));
                if !selects_stock && !name.starts_with(&format!("{layer}-")) {
                    bad.push(format!(
                        "{what}: a {layer} service is named `{layer}-…` (P-1)"
                    ));
                }
            }
        }
    }
    count
}

fn check_images(root: &Path, bad: &mut Vec<String>) -> usize {
    let mut names: BTreeSet<String> = BTreeSet::new();
    // the Dockerfiles: `core.Dockerfile` holds the core targets, the others are named after
    // the image they build
    let mut dockerfiles = Vec::new();
    files(&root.join("deploy/images"), &mut dockerfiles);
    for f in dockerfiles
        .iter()
        .filter(|f| f.extension().and_then(|e| e.to_str()) == Some("Dockerfile"))
    {
        let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if !LAYERS.contains(&stem) && layer_of_name(stem).is_none() {
            bad.push(format!(
                "deploy/images/{stem}.Dockerfile: an image is named `core-…` or `hosted-…` (P-1)"
            ));
        }
    }
    // every `kodehub/<name>:<tag>` (and `kodehub/<prefix>-` used to build a name) the
    // repository builds, loads or starts
    let re = regex::Regex::new(
        r#"(?:^|[\s"'`=(,\[])kodehub/([a-z0-9][a-z0-9._-]*)(:[A-Za-z0-9._-]+|["'])"#,
    )
    .expect("regex");
    let mut scan = Vec::new();
    for d in ["deploy", "scripts"] {
        files(&root.join(d), &mut scan);
    }
    scan.push(root.join("Makefile"));
    let mut crates = Vec::new();
    files(&root.join("crates"), &mut crates);
    scan.extend(crates.into_iter().filter(|f| {
        f.extension().and_then(|e| e.to_str()) == Some("rs")
            && f.components().any(|c| c.as_os_str() == "src")
    }));
    for f in &scan {
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        let rel = f.strip_prefix(root).unwrap_or(f).display().to_string();
        for (n, line) in text.lines().enumerate() {
            for c in re.captures_iter(line) {
                // `kodehub/layer`, `kodehub/role` and `kodehub/user` are label keys, not images
                if !c[2].starts_with(':') && LABEL_KEYS.contains(&&c[1]) {
                    continue;
                }
                let name = c[1].trim_end_matches('-');
                names.insert(name.to_string());
                if layer_of_name(&c[1]).is_none() {
                    bad.push(format!(
                        "{rel}:{}: image `kodehub/{}` is not named `core-…` or `hosted-…` (P-1)",
                        n + 1,
                        &c[1]
                    ));
                }
            }
        }
    }
    names.len()
}

fn main() {
    let root = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut bad = Vec::new();
    let objects = check_manifests(&root, &mut bad);
    let images = check_images(&root, &mut bad);
    if bad.is_empty() {
        println!(
            "check-packaging: {objects} manifest object(s) in their layer, {images} image name(s), all core- or hosted-"
        );
        return;
    }
    eprintln!("check-packaging: FAILED (build spec A7: names, labels and layers)");
    for b in &bad {
        eprintln!("  {b}");
    }
    std::process::exit(1);
}
