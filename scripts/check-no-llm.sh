#!/usr/bin/env bash
# Fails when the hub could call a generative model (build spec A2 and O-3: "the hub itself
# runs no generative LLM, in any offering").
#
# A crate that calls a model says so in its Cargo.toml:
#
#   [package.metadata.kodehub]
#   layer = "hosted"
#   llm = true
#
# The hub is every `core` crate: `core-gateway` and `core-orchestrator` (the binaries of
# kodehub-server), the store, the scheduler, the storage service, the worker and the CLI.
# The check fails when
#   1. a core crate depends on an `llm` crate, directly or through other crates (normal,
#      build and dev dependencies alike), and it prints the path;
#   2. a crate marked `llm` is itself in the core layer;
#   3. the source of a core crate names a model provider's endpoint.
# Agents that do use a model (crate kodehub-hosted-agent, image hosted-agent) are clients of
# the hub's API and run where the model credentials are.
#
# Usage: scripts/check-no-llm.sh [DIR]
#   no argument: checks this repository.
#   DIR:         checks the workspace at DIR (used by the check's own test).
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
root="${1:-$repo}"
# A crate that calls a model is a member of this workspace, and only members can depend on a
# member, so the members' own dependency tables are the whole graph that matters (no
# download, no lock file needed).
meta="$(mktemp)"
trap 'rm -f "$meta"' EXIT
cargo metadata --no-deps --offline --format-version 1 --manifest-path "$root/Cargo.toml" > "$meta"
python3 - "$root" "$meta" <<'PY'
import json, os, re, sys
root = sys.argv[1]
with open(sys.argv[2], encoding="utf-8") as fh:
    meta = json.load(fh)
members = set(meta["workspace_members"])
pkgs = {p["id"]: p for p in meta["packages"]}
def kodehub(p):
    return (p.get("metadata") or {}).get("kodehub") or {}
llm = {i for i in members if kodehub(pkgs[i]).get("llm") is True}
core = sorted((i for i in members if kodehub(pkgs[i]).get("layer") == "core"),
              key=lambda i: pkgs[i]["name"])
by_name = {pkgs[i]["name"]: i for i in members}
deps = {i: [by_name[d["name"]] for d in pkgs[i]["dependencies"] if d["name"] in by_name]
        for i in members}
bad = []
for i in sorted(llm, key=lambda i: pkgs[i]["name"]):
    if kodehub(pkgs[i]).get("layer") != "hosted":
        bad.append("%s calls a model (llm = true) and must be in the hosted layer" % pkgs[i]["name"])
for c in core:
    # the shortest path from this core crate to a crate that calls a model
    seen, queue = {c: None}, [c]
    while queue:
        cur = queue.pop(0)
        if cur in llm and cur != c:
            path, x = [], cur
            while x is not None:
                path.append(pkgs[x]["name"])
                x = seen[x]
            bad.append("hub crate %s depends on %s, which calls a generative model (%s)" % (
                pkgs[c]["name"], pkgs[cur]["name"], " -> ".join(reversed(path))))
            break
        for d in deps.get(cur, []):
            if d not in seen:
                seen[d] = cur
                queue.append(d)
# a model provider's endpoint written into hub code
endpoint = re.compile(
    r"api\.anthropic\.com|/v1/messages|api\.openai\.com|/v1/chat/completions"
    r"|generativelanguage\.googleapis\.com|/api/generate\b|bedrock-runtime")
for c in core:
    src = os.path.join(os.path.dirname(pkgs[c]["manifest_path"]), "src")
    for dirpath, _, files in os.walk(src):
        for f in files:
            if not f.endswith(".rs"):
                continue
            path = os.path.join(dirpath, f)
            with open(path, encoding="utf-8", errors="replace") as fh:
                for n, line in enumerate(fh, 1):
                    m = endpoint.search(line)
                    if m:
                        bad.append("%s:%d names a model endpoint (%s) in hub crate %s" % (
                            os.path.relpath(path, root), n, m.group(0), pkgs[c]["name"]))
if bad:
    print("check-no-llm: FAILED (build spec A2, O-3: the hub itself never calls a generative model)", file=sys.stderr)
    for b in bad:
        print("  " + b, file=sys.stderr)
    sys.exit(1)
names = lambda ids: ", ".join(sorted(pkgs[i]["name"] for i in ids)) or "none"
print("check-no-llm: %d hub crate(s) (core-gateway and core-orchestrator among them) link no model client; crates that call a model: %s" % (
    len(core), names(llm)))
PY
