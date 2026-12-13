#!/usr/bin/env python3
"""The C4 mapping of this repository, for `kodehub import . --mapping <file>`.

Reads the output of `kodehub --json import . --dry-run` (every unit with its file) and writes
the mapping: the contexts and containers of the real architecture (deploy/README.md, build
spec A1.1 and A7), and one component per Rust module (source file or module folder) or per
group of whole files. Units are named by their source file, so the mapping stays readable.

    kodehub --json import . --dry-run > scan.json
    scripts/uat/mapping.py scan.json > mapping.json

Deterministic: the same repository gives the same mapping.
"""
import json
import os
import re
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))

CONTEXTS = [
    ("Core hub",
     "The persistent core every offering runs (build spec A3, A5, A7): the gateway that is the "
     "one way in, the orchestrator that owns the graph and the work queue, object storage, the "
     "web application and the scheduler. The hub itself never calls a model."),
    ("Customer side",
     "What installs next to the customer's own agents (build spec A4, C-22, C-23): the kodehub "
     "CLI that wraps an agent, sends its heartbeat and maps files to nodes, the worker that "
     "builds and tests, and the desktop shell."),
    ("Hosted service",
     "What exists only when Kodehub runs parts for a customer (build spec A5, A6): the one "
     "program that calls a model, and the service that switches modules, budgets and usage."),
    ("Delivery",
     "How Kodehub is built, checked and deployed: the container images, the Kubernetes "
     "manifests of each layer, the Kind cluster, the checks behind `make check`, and the seed "
     "example."),
]

CONTAINERS = [
    ("core-gateway", "Core hub",
     "The one way in for the API, MCP and the web application. It authenticates and authorizes "
     "every caller, then routes inside the cluster or forwards to a hosted core (O-5)."),
    ("core-orchestrator", "Core hub",
     "The hub: the API behind the gateway, the work queue, locks and leases, negotiation, "
     "releases and deployments, and the only reader and writer of the graph (crates "
     "kodehub-server, kodehub-store and kodehub-agents)."),
    ("core-storage", "Core hub",
     "Objects by hash behind an S3-style API: build artifacts, large source bodies, document "
     "images, and backup and restore (H-30). Crate kodehub-storage."),
    ("core-web", "Core hub",
     "The web application (React, TypeScript, Cytoscape) and the small server that hands out "
     "its static files."),
    ("core-scheduler", "Core hub",
     "Timers and triggers: it puts work that is due on the queue. Crate kodehub-scheduler."),
    ("kodehub-core", "Core hub",
     "The shared library linked into every program: the model, canonical JSON and hashing, the "
     "ontology, semantic versions, node files, the tool catalogue."),
    ("kodehub-cli", "Customer side",
     "The `kodehub` command line: configuration, wrapping an agent with a heartbeat and a "
     "local MCP endpoint, checkout and submit, Git sync, import, backup and restore."),
    ("core-worker", "Customer side",
     "The worker: deterministic build, test, import and export containers, with the renderer "
     "(graph to crate or package) and the runner (crates kodehub-worker, kodehub-runner, "
     "kodehub-render). No model is called while a test runs."),
    ("kodehub-desktop", "Customer side",
     "The Tauri desktop shell around the web application."),
    ("hosted-agent", "Hosted service",
     "One agent role in its own container, a client of the hub's API. The only program that "
     "calls a model."),
    ("hosted-ops", "Hosted service",
     "The hosted layer's own service: which modules Kodehub runs for a customer, the budget "
     "cap, usage per module, and the orchestration agent's rules."),
    ("deploy", "Delivery",
     "Container images and Kubernetes manifests, by layer (core, hosted), and the Kind "
     "cluster."),
    ("checks", "Delivery",
     "The workspace, the Makefile and the scripts behind `make check`: packaging, layers, "
     "retired terms, no model in the hub, MCP drift, the live-hub guard, the cluster smoke "
     "test."),
    ("examples", "Delivery",
     "The seed project (authentication example) that the demo and many tests load."),
]

# package -> (container, component prefix, what the package's tests exercise)
PACKAGES = {
    "kodehub-server": ("core-orchestrator", "server", ["core-orchestrator", "core-gateway"]),
    "kodehub-store": ("core-orchestrator", "store", ["core-orchestrator"]),
    "kodehub-agents": ("core-orchestrator", "agents", ["core-orchestrator"]),
    "kodehub-scheduler": ("core-scheduler", "scheduler", ["core-scheduler"]),
    "kodehub-storage": ("core-storage", "storage", ["core-storage"]),
    "kodehub-core": ("kodehub-core", "core", ["kodehub-core"]),
    "kodehub-cli": ("kodehub-cli", "cli", ["kodehub-cli"]),
    "kodehub-worker": ("core-worker", "worker", ["core-worker"]),
    "kodehub-runner": ("core-worker", "runner", ["core-worker"]),
    "kodehub-render": ("core-worker", "render", ["core-worker"]),
    "kodehub-hosted-agent": ("hosted-agent", "hosted-agent", ["hosted-agent"]),
    "kodehub-hosted-ops": ("hosted-ops", "hosted-ops", ["hosted-ops"]),
    "kodehub-desktop": ("kodehub-desktop", "desktop", ["kodehub-desktop"]),
}

# modules of kodehub-server that are other containers' code
SERVER_SPECIAL = {
    "gateway": ("core-gateway", "gateway"),
    "bin::core_gateway": ("core-gateway", "gateway"),
    "bin::core_web": ("core-web", "web-server"),
}

# whole files: (path prefix or exact path) -> (container, component, description)
WHOLE = [
    ("app/src/screens/", "core-web", "web-screens",
     "The screens of the web application: projects, the project page, requirements, work, "
     "configuration."),
    ("app/src/components/", "core-web", "web-components",
     "The parts the screens are made of: the system map (Design and Configuration graphs), "
     "node panels, badges and overlays, documents, the ontology view, the terminal dock."),
    ("app/src/lib/", "core-web", "web-lib",
     "The web application's logic without a screen: the API client, events, the map model and "
     "layout, health, labels, documents, releases, settings; with their unit tests."),
    ("app/src/", "core-web", "web-shell",
     "The entry of the web application: App, main, the theme."),
    ("app/index.html", "core-web", "web-shell", ""),
    ("app/e2e/", "core-web", "web-e2e",
     "Playwright end-to-end tests of the web application, each on a database of its own."),
    ("app/src-tauri/", "kodehub-desktop", "desktop-shell",
     "The Tauri v2 shell: its entry point, capabilities and configuration."),
    ("app/", "core-web", "web-build",
     "How the web application is built and tested: package, TypeScript, Vite, Vitest and "
     "Playwright configuration."),
    ("deploy/images/", "deploy", "images",
     "The Dockerfiles: one base for the core programs and every worker, the worker images by "
     "role, and the hosted images."),
    ("deploy/k8s/core/", "deploy", "k8s-core",
     "The core layer's manifests: namespace, ArangoDB, storage, SeaweedFS, orchestrator, web, "
     "scheduler, worker, gateway."),
    ("deploy/k8s/hosted/", "deploy", "k8s-hosted",
     "The hosted layer's manifests: the modules and hosted-ops."),
    ("deploy/kind/", "deploy", "kind-cluster", "The Kind cluster Kodehub runs in on a laptop."),
    ("docker-compose.yml", "deploy", "kind-cluster", ""),
    ("scripts/", "checks", "scripts",
     "The scripts behind the Makefile: the cluster (images, deploy, smoke test), the checks "
     "for packaging, layers, retired terms, no model in the hub and MCP drift, the live-hub "
     "guard, and starting Claude with a named token."),
    ("Makefile", "checks", "workspace",
     "The Makefile (`make up`, `make check`) and the Cargo workspace."),
    ("Cargo.toml", "checks", "workspace", ""),
    ("docs/mcp-contract.json", "kodehub-core", "core-tools", ""),
    ("examples/auth-poc/", "examples", "auth-poc",
     "The authentication seed project: philosophy, requirements, contexts, containers, "
     "components, code, tests and edges as YAML."),
]


def module_doc(path):
    """The first paragraph of a Rust file's `//!` comment, on one line."""
    try:
        lines = open(os.path.join(ROOT, path), encoding="utf-8").read().splitlines()
    except OSError:
        return ""
    out = []
    for line in lines:
        if line.startswith("//!"):
            text = line[3:].strip()
            if not text:
                if out:
                    break
                continue
            out.append(text)
        elif out or line.strip():
            break
    return " ".join(out)


def rust_component(unit):
    """(container, component name, the file that describes it, exercises) of a Rust unit."""
    package, module, path = unit["package"], unit.get("module", ""), unit["file"]
    container, prefix, exercises = PACKAGES[package]
    parts = module.split("::") if module else []
    top = parts[0] if parts else ""
    # a package's `tests/` folder (integration tests and their helpers)
    in_tests_dir = "/tests/" in path and "/src/" not in path
    if in_tests_dir:
        return container, f"{prefix}-tests", "tests-dir", exercises
    if package == "kodehub-desktop":
        return container, "desktop-shell", None, []
    if package == "kodehub-server":
        key = "::".join(parts[:2]) if top == "bin" else top
        if key in SERVER_SPECIAL:
            c, name = SERVER_SPECIAL[key]
            return c, name, path, []
        if top == "routes":
            name = f"api-{parts[1].replace('_', '-')}" if len(parts) > 1 else "api-router"
            return container, name, path, []
    if top in ("examples", "build"):
        return container, f"{prefix}-{top}", path, []
    name = f"{prefix}-{top.replace('_', '-')}" if top else f"{prefix}-main"
    if name == f"{prefix}-{prefix}":
        name = prefix
    return container, name, path, []


def main():
    scan = json.load(open(sys.argv[1]))
    components = {}  # name -> {parent, description, files, exercises}
    order = []

    def add(container, name, path, description="", exercises=None, doc_file=None):
        c = components.get(name)
        if c is None:
            c = {"name": name, "parent": container, "description": "", "units": [], "_doc": None}
            components[name] = c
            order.append(name)
        elif c["parent"] != container:
            raise SystemExit(f"component {name} is in {c['parent']} and {container}")
        if path not in c["units"]:
            c["units"].append(path)
        if description and not c["description"]:
            c["description"] = description
        if exercises:
            c["exercises"] = exercises
        if doc_file == "tests-dir":
            c["_tests_dir"] = True
        elif doc_file and (c["_doc"] is None or doc_file.endswith(("mod.rs", "lib.rs"))):
            c["_doc"] = doc_file

    for u in scan["units"]:
        path = u["file"]
        if u["language"] == "rust" and u.get("decomposed"):
            container, name, doc_file, exercises = rust_component(u)
            add(container, name, path, exercises=exercises, doc_file=doc_file)
            continue
        # whole files
        m = re.match(r"crates/([^/]+)/(.*)", path)
        if m:
            package, rest = m.group(1), m.group(2)
            container, prefix, _ = PACKAGES[package]
            if rest == "Cargo.toml":
                add(container, "desktop-shell" if package == "kodehub-desktop" else f"{prefix}-main", path)
            elif rest.startswith("recordings/"):
                add(container, f"{prefix}-backend", path)
            elif rest.startswith("profiles/"):
                add(container, f"{prefix}-profiles", path)
            else:
                add(container, f"{prefix}-files", path, "Other files of the crate.")
            continue
        for prefix, container, name, description in WHOLE:
            if path == prefix or (prefix.endswith("/") and path.startswith(prefix)):
                add(container, name, path, description)
                break
        else:
            add("checks", "other-files", path, "Files that belong to no other component.")

    container_order = [c[0] for c in CONTAINERS]
    order.sort(key=lambda n: (container_order.index(components[n]["parent"]), n))
    out_components = []
    for name in order:
        c = components[name]
        if c.pop("_tests_dir", False):
            c["description"] = ("Integration tests of the crate (its `tests/` folder). Those "
                                "that need a database run against ArangoDB in the Kind "
                                "cluster, each on a database of its own.")
        elif name.endswith("-tests"):
            c["description"] = "Unit tests of the crate, in a module of their own."
        if not c["description"]:
            c["description"] = module_doc(c["_doc"]) if c["_doc"] else ""
        if not c["description"]:
            c["description"] = f"Module `{name}` of {c['parent']}."
        del c["_doc"]
        c["units"].sort()
        out_components.append(c)
    mapping = {
        "contexts": [{"name": n, "description": d} for n, d in CONTEXTS],
        "containers": [{"name": n, "parent": p, "description": d} for n, p, d in CONTAINERS],
        "components": out_components,
    }
    json.dump(mapping, sys.stdout, indent=1)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
