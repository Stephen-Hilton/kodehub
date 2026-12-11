//! The packaging checks of build spec A7, both wired into `make check` (plan step S5,
//! criteria 1 and 7):
//!
//! - `scripts/check-packaging.sh` (P-1, P-3): names, layer labels and layer directories;
//! - `scripts/check-layers.sh` (P-4): core code never depends on hosted code;
//! - `scripts/check-no-llm.sh` (A2, O-3; plan step S9, criterion 4): the hub never links a
//!   client of a generative model.
//!
//! Each rule is broken on purpose in a scratch copy and the check must fail, naming what is
//! wrong; the clean copy and the repository itself must pass.
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("kodehub-packaging-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Run a check script: (passed, everything it printed).
fn run(script: &str, dir: Option<&Path>) -> (bool, String) {
    let mut c = Command::new("bash");
    c.arg(repo().join("scripts").join(script));
    if let Some(d) = dir {
        c.arg(d);
    }
    let out = c.output().expect("bash runs");
    (
        out.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

const GOOD_CORE: &str = r#"apiVersion: apps/v1
kind: Deployment
metadata:
  name: core-web
  namespace: kodehub
  labels: { app: core-web, kodehub/layer: core }
spec:
  selector: { matchLabels: { app: core-web } }
  template:
    metadata:
      labels: { app: core-web, kodehub/layer: core }
    spec:
      containers:
        - name: web
          image: kodehub/core-web:dev
---
apiVersion: v1
kind: Service
metadata:
  name: core-web
  labels: { app: core-web, kodehub/layer: core }
spec:
  selector: { app: core-web }
  ports: [{ port: 8080 }]
---
# stock software keeps its own name and still carries the label
apiVersion: apps/v1
kind: StatefulSet
metadata:
  name: arangodb
  labels: { app: arangodb, kodehub/layer: core }
spec:
  selector: { matchLabels: { app: arangodb } }
  template:
    metadata:
      labels: { app: arangodb, kodehub/layer: core }
    spec:
      containers:
        - name: arangodb
          image: arangodb:3.12
---
apiVersion: v1
kind: Service
metadata:
  name: arangodb
  labels: { app: arangodb, kodehub/layer: core }
spec:
  selector: { app: arangodb }
  ports: [{ port: 8529 }]
"#;

const GOOD_HOSTED: &str = r#"apiVersion: apps/v1
kind: Deployment
metadata:
  name: hosted-control
  labels: { app: hosted-control, kodehub/layer: hosted }
spec:
  selector: { matchLabels: { app: hosted-control } }
  template:
    metadata:
      labels: { app: hosted-control, kodehub/layer: hosted }
    spec:
      containers:
        - name: control
          image: kodehub/hosted-control:dev
        - name: helper
          image: kodehub/core-worker:dev
"#;

/// A small tree that follows every rule.
fn good_tree(name: &str) -> PathBuf {
    let d = scratch(name);
    write(&d, "deploy/k8s/core/10-web.yaml", GOOD_CORE);
    write(&d, "deploy/k8s/hosted/10-control.yaml", GOOD_HOSTED);
    write(&d, "deploy/images/core.Dockerfile", "FROM scratch\n");
    write(
        &d,
        "deploy/images/hosted-control.Dockerfile",
        "FROM scratch\n",
    );
    write(
        &d,
        "crates/x/src/lib.rs",
        "pub const IMAGE: &str = \"kodehub/core-worker-build:dev\";\npub const LABEL: &str = \"kodehub/layer\";\n",
    );
    write(
        &d,
        "Makefile",
        "images:\n\tdocker build -t kodehub/core-web:dev .\n",
    );
    d
}

#[test]
fn a_tree_that_follows_the_naming_rules_passes() {
    let d = good_tree("good");
    let (ok, out) = run("check-packaging.sh", Some(&d));
    assert!(ok, "{out}");
    assert!(out.contains("check-packaging:"), "{out}");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn every_broken_naming_rule_fails_the_check() {
    // (name, file to write or rewrite, its text, what the report must say)
    let core_named_wrong =
        GOOD_CORE.replacen("name: core-web\n  namespace", "name: web\n  namespace", 1);
    let core_no_label = GOOD_CORE.replacen(
        "  labels: { app: core-web, kodehub/layer: core }\nspec:\n  selector: { matchLabels",
        "  labels: { app: core-web }\nspec:\n  selector: { matchLabels",
        1,
    );
    let pods_no_label = GOOD_CORE.replacen(
        "      labels: { app: core-web, kodehub/layer: core }",
        "      labels: { app: core-web }",
        1,
    );
    let old_image = GOOD_CORE.replace("kodehub/core-web:dev", "kodehub/server:dev");
    let hosted_in_core = GOOD_CORE.replace("kodehub/core-web:dev", "kodehub/hosted-control:dev");
    let wrong_layer_label = GOOD_HOSTED.replacen(
        "kodehub/layer: hosted }\nspec",
        "kodehub/layer: core }\nspec",
        1,
    );
    let service_named_wrong = GOOD_CORE.replacen(
        "kind: Service\nmetadata:\n  name: core-web",
        "kind: Service\nmetadata:\n  name: web",
        1,
    );
    let stock_no_label = GOOD_CORE.replace(
        "labels: { app: arangodb, kodehub/layer: core }",
        "labels: { app: arangodb }",
    );
    let cases: Vec<(&str, &str, String, &str)> = vec![
        ("workload-name", "deploy/k8s/core/10-web.yaml", core_named_wrong, "Deployment `web`: a core workload is named `core-…`"),
        ("no-label", "deploy/k8s/core/10-web.yaml", core_no_label, "Deployment `core-web`: no kodehub/layer label"),
        ("pods-no-label", "deploy/k8s/core/10-web.yaml", pods_no_label, "its pods do not carry kodehub/layer: core"),
        ("old-image", "deploy/k8s/core/10-web.yaml", old_image, "image `kodehub/server:dev` is not a core- image"),
        ("hosted-in-core", "deploy/k8s/core/10-web.yaml", hosted_in_core, "image `kodehub/hosted-control:dev` is not a core- image"),
        ("wrong-layer", "deploy/k8s/hosted/10-control.yaml", wrong_layer_label, "labelled kodehub/layer: core in the hosted directory"),
        ("service-name", "deploy/k8s/core/10-web.yaml", service_named_wrong, "Service `web`: a core service is named `core-…`"),
        ("stock-no-label", "deploy/k8s/core/10-web.yaml", stock_no_label, "StatefulSet `arangodb`: no kodehub/layer label"),
        ("outside-a-layer", "deploy/k8s/30-extra.yaml", GOOD_HOSTED.to_string(), "deploy/k8s/30-extra.yaml: a manifest belongs in deploy/k8s/core/ or deploy/k8s/hosted/"),
        ("other-directory", "deploy/k8s/optional/30-extra.yaml", GOOD_HOSTED.to_string(), "deploy/k8s/optional/30-extra.yaml: a manifest belongs in"),
        ("dockerfile", "deploy/images/agent.Dockerfile", "FROM scratch\n".into(), "deploy/images/agent.Dockerfile: an image is named"),
        ("image-in-code", "crates/x/src/jobs.rs", "const I: &str = \"kodehub/agent:dev\";\n".into(), "crates/x/src/jobs.rs:1: image `kodehub/agent` is not named"),
        ("image-prefix-in-code", "crates/x/src/jobs.rs", "let i = format!(\"{}{t}:dev\", \"kodehub/test-\");\n".into(), "image `kodehub/test-` is not named"),
        ("image-in-script", "scripts/build.sh", "docker build -t kodehub/builder:dev .\n".into(), "scripts/build.sh:1: image `kodehub/builder` is not named"),
        ("image-in-makefile", "Makefile", "x:\n\tdocker build -t kodehub/kodehub:dev .\n".into(), "Makefile:2: image `kodehub/kodehub` is not named"),
        ("bad-yaml", "deploy/k8s/core/20-broken.yaml", "kind: [unclosed\n".into(), "not valid YAML"),
    ];
    for (name, file, text, want) in cases {
        let d = good_tree(name);
        write(&d, file, &text);
        let (ok, out) = run("check-packaging.sh", Some(&d));
        assert!(!ok, "{name}: the check passed a broken tree\n{out}");
        assert!(out.contains("check-packaging: FAILED"), "{name}: {out}");
        assert!(out.contains(want), "{name}: expected `{want}` in\n{out}");
        std::fs::remove_dir_all(&d).unwrap();
    }
    // a layer directory that is missing is a failure too
    let d = good_tree("no-hosted");
    std::fs::remove_dir_all(d.join("deploy/k8s/hosted")).unwrap();
    let (ok, out) = run("check-packaging.sh", Some(&d));
    assert!(
        !ok && out.contains("deploy/k8s/hosted/ is missing"),
        "{out}"
    );
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn this_repository_follows_the_naming_rules() {
    let (ok, out) = run("check-packaging.sh", None);
    assert!(ok, "{out}");
    // the real core, by name, is in the core layer's manifests
    let core = repo().join("deploy/k8s/core");
    let all: String = std::fs::read_dir(&core)
        .unwrap()
        .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    for workload in [
        "core-gateway",
        "core-orchestrator",
        "core-storage",
        "core-web",
        "core-scheduler",
        "arangodb",
        "seaweedfs",
    ] {
        assert!(
            all.contains(&format!("name: {workload}\n")),
            "{workload} is not in deploy/k8s/core/"
        );
    }
    assert!(repo().join("deploy/k8s/hosted").is_dir());
}

// ---- P-4: core never depends on hosted ----

/// A workspace of two crates; `dep` is the line in the core crate's dependency table.
fn workspace(name: &str, core_layer: &str, hosted_layer: &str, table: &str) -> PathBuf {
    let d = scratch(name);
    write(
        &d,
        "Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n",
    );
    write(
        &d,
        "crates/engine/Cargo.toml",
        &format!("[package]\nname = \"engine\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{core_layer}\n{table}\n"),
    );
    write(&d, "crates/engine/src/lib.rs", "");
    write(
        &d,
        "crates/billing/Cargo.toml",
        &format!("[package]\nname = \"billing\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{hosted_layer}\n"),
    );
    write(&d, "crates/billing/src/lib.rs", "");
    d
}

const CORE: &str = "[package.metadata.kodehub]\nlayer = \"core\"\n";
const HOSTED: &str = "[package.metadata.kodehub]\nlayer = \"hosted\"\n";

#[test]
fn a_core_crate_that_depends_on_a_hosted_crate_fails_the_check() {
    for (name, table, kind) in [
        (
            "normal",
            "[dependencies]\nbilling = { path = \"../billing\" }",
            "normal",
        ),
        (
            "dev",
            "[dev-dependencies]\nbilling = { path = \"../billing\" }",
            "dev",
        ),
        (
            "build",
            "[build-dependencies]\nbilling = { path = \"../billing\" }",
            "build",
        ),
    ] {
        let d = workspace(name, CORE, HOSTED, table);
        let (ok, out) = run("check-layers.sh", Some(&d));
        assert!(!ok, "{name}: the check passed a planted dependency\n{out}");
        assert!(
            out.contains(&format!(
                "core crate engine depends on hosted crate billing ({kind} dependency)"
            )),
            "{name}: {out}"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[test]
fn hosted_code_may_use_core_code_and_core_may_use_core() {
    // the same dependency the other way round is fine
    let d = scratch("hosted-uses-core");
    write(
        &d,
        "Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n",
    );
    write(
        &d,
        "crates/engine/Cargo.toml",
        &format!("[package]\nname = \"engine\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{CORE}"),
    );
    write(&d, "crates/engine/src/lib.rs", "");
    write(
        &d,
        "crates/billing/Cargo.toml",
        &format!("[package]\nname = \"billing\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{HOSTED}\n[dependencies]\nengine = {{ path = \"../engine\" }}\n"),
    );
    write(&d, "crates/billing/src/lib.rs", "");
    let (ok, out) = run("check-layers.sh", Some(&d));
    assert!(ok, "{out}");
    assert!(out.contains("1 core and 1 hosted crate(s)"), "{out}");
    std::fs::remove_dir_all(&d).unwrap();

    let d = workspace(
        "core-uses-core",
        CORE,
        CORE,
        "[dependencies]\nbilling = { path = \"../billing\" }",
    );
    let (ok, out) = run("check-layers.sh", Some(&d));
    assert!(ok, "{out}");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_crate_without_a_layer_and_a_core_manifest_with_a_hosted_image_fail() {
    let d = workspace("no-layer", CORE, "", "");
    let (ok, out) = run("check-layers.sh", Some(&d));
    assert!(!ok && out.contains("billing: no layer"), "{out}");
    std::fs::remove_dir_all(&d).unwrap();

    let d = workspace("hosted-image", CORE, HOSTED, "");
    write(
        &d,
        "deploy/k8s/core/10-x.yaml",
        "spec:\n  containers:\n    - image: kodehub/hosted-agent:dev\n",
    );
    let (ok, out) = run("check-layers.sh", Some(&d));
    assert!(
        !ok && out.contains("a core manifest starts a hosted image"),
        "{out}"
    );
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn this_repository_keeps_core_free_of_hosted_code() {
    let (ok, out) = run("check-layers.sh", None);
    assert!(ok, "{out}");
    assert!(
        out.contains("no core crate depends on a hosted one"),
        "{out}"
    );
}

/// Plan step S5, criterion 5: build and test containers start from one base image. Every
/// worker image is the `core-worker` base (directly, or through another worker image) and so
/// carries the one worker program, which is told its role when it starts.
#[test]
fn every_worker_image_is_built_on_the_one_worker_base() {
    let images = repo().join("deploy/images");
    let core = std::fs::read_to_string(images.join("core.Dockerfile")).unwrap();
    // the base: the worker program, no fixed role
    let base = core
        .split("\nFROM ")
        .find(|stage| {
            stage
                .lines()
                .next()
                .unwrap_or("")
                .ends_with("AS core-worker")
        })
        .expect("core.Dockerfile has a core-worker target");
    assert!(base.contains("/usr/local/bin/kodehub-worker"), "{base}");
    assert!(
        core.contains("\nFROM core-worker AS core-worker-build"),
        "the build image is the base plus toolchains"
    );
    let mut seen = 0;
    for entry in std::fs::read_dir(&images).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !name.starts_with("core-worker-") {
            continue;
        }
        seen += 1;
        let text = std::fs::read_to_string(&path).unwrap();
        let froms: Vec<&str> = text
            .lines()
            .filter_map(|l| l.strip_prefix("FROM "))
            .collect();
        let last = froms.last().copied().unwrap_or("");
        assert!(
            last.starts_with("kodehub/core-worker:dev") || last.starts_with("kodehub/core-worker-"),
            "{name}: the image starts FROM {last}, not from the worker base"
        );
    }
    assert!(
        seen >= 4,
        "rust, python, browser and transcribe worker images"
    );
    // the agent container is the same base with an agent harness added
    let agent = std::fs::read_to_string(images.join("hosted-agent.Dockerfile")).unwrap();
    let last = agent
        .lines()
        .filter_map(|l| l.strip_prefix("FROM "))
        .next_back()
        .unwrap();
    assert_eq!(last, "kodehub/core-worker:dev");
}

// ---- A2, O-3: the hub itself calls no generative model ----

const LLM: &str = "[package.metadata.kodehub]\nlayer = \"hosted\"\nllm = true\n";

/// Three crates: `hub` (core), `glue` (hosted), `modelclient` (hosted, calls a model).
fn llm_workspace(name: &str, hub_table: &str, glue_table: &str, hub_src: &str) -> PathBuf {
    let d = scratch(name);
    write(
        &d,
        "Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n",
    );
    let pkg = |n: &str, meta: &str, table: &str| {
        format!(
            "[package]\nname = \"{n}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{meta}\n{table}\n"
        )
    };
    write(&d, "crates/hub/Cargo.toml", &pkg("hub", CORE, hub_table));
    write(&d, "crates/hub/src/lib.rs", hub_src);
    write(&d, "crates/glue/Cargo.toml", &pkg("glue", CORE, glue_table));
    write(&d, "crates/glue/src/lib.rs", "");
    write(
        &d,
        "crates/modelclient/Cargo.toml",
        &pkg("modelclient", LLM, ""),
    );
    write(
        &d,
        "crates/modelclient/src/lib.rs",
        "pub const URL: &str = \"https://api.anthropic.com/v1/messages\";\n",
    );
    d
}

#[test]
fn a_hub_crate_that_links_a_model_client_fails_the_check() {
    const DEP: &str = "modelclient = { path = \"../modelclient\" }";
    for (name, hub_table, glue_table, path) in [
        (
            "llm-direct",
            format!("[dependencies]\n{DEP}"),
            String::new(),
            "hub -> modelclient",
        ),
        (
            "llm-dev",
            format!("[dev-dependencies]\n{DEP}"),
            String::new(),
            "hub -> modelclient",
        ),
        // through another crate: the path is printed
        (
            "llm-transitive",
            "[dependencies]\nglue = { path = \"../glue\" }".to_string(),
            format!("[dependencies]\n{DEP}"),
            "hub -> glue -> modelclient",
        ),
    ] {
        let d = llm_workspace(name, &hub_table, &glue_table, "");
        let (ok, out) = run("check-no-llm.sh", Some(&d));
        assert!(
            !ok,
            "{name}: the check passed a planted model client\n{out}"
        );
        assert!(
            out.contains("hub crate hub depends on modelclient, which calls a generative model"),
            "{name}: {out}"
        );
        assert!(out.contains(path), "{name}: {out}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[test]
fn a_model_endpoint_in_hub_source_and_a_core_crate_marked_llm_fail_the_check() {
    // no dependency at all, but the hub's own source talks to a model
    let d = llm_workspace(
        "llm-endpoint",
        "",
        "",
        "pub fn ask() -> &'static str {\n    \"https://api.openai.com/v1/chat/completions\"\n}\n",
    );
    let (ok, out) = run("check-no-llm.sh", Some(&d));
    assert!(!ok, "{out}");
    assert!(
        out.contains("crates/hub/src/lib.rs:2 names a model endpoint"),
        "{out}"
    );
    std::fs::remove_dir_all(&d).unwrap();

    // a crate that calls a model cannot be declared part of the core
    let d = llm_workspace("llm-in-core", "", "", "");
    write(
        &d,
        "crates/modelclient/Cargo.toml",
        "[package]\nname = \"modelclient\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[package.metadata.kodehub]\nlayer = \"core\"\nllm = true\n",
    );
    let (ok, out) = run("check-no-llm.sh", Some(&d));
    assert!(!ok, "{out}");
    assert!(
        out.contains("modelclient calls a model (llm = true) and must be in the hosted layer"),
        "{out}"
    );
    std::fs::remove_dir_all(&d).unwrap();

    // the clean tree passes: a model client exists, and nothing of the hub reaches it
    let d = llm_workspace(
        "llm-clean",
        "[dependencies]\nglue = { path = \"../glue\" }",
        "",
        "",
    );
    let (ok, out) = run("check-no-llm.sh", Some(&d));
    assert!(ok, "{out}");
    assert!(
        out.contains("crates that call a model: modelclient"),
        "{out}"
    );
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn this_repositorys_hub_links_no_model_client() {
    let (ok, out) = run("check-no-llm.sh", None);
    assert!(ok, "{out}");
    assert!(
        out.contains("crates that call a model: kodehub-hosted-agent"),
        "{out}"
    );
    // the two hub binaries of the plan's criterion are binaries of a core crate
    let manifest =
        std::fs::read_to_string(repo().join("crates/kodehub-server/Cargo.toml")).unwrap();
    for needle in [
        "name = \"core-gateway\"",
        "name = \"kodehub-server\"",
        "layer = \"core\"",
    ] {
        assert!(manifest.contains(needle), "{needle}");
    }
    assert!(!manifest.contains("kodehub-hosted-agent"));
}
