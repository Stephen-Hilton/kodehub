#!/usr/bin/env bash
# Fails when core code depends on hosted code (build spec P-4, A7).
#
# Every crate of the workspace names its layer in Cargo.toml:
#
#   [package.metadata.kodehub]
#   layer = "core"        # or "hosted"
#
# `core` is what every offering needs; `hosted` is what exists only to run Kodehub as a hosted
# service. Hosted code may use core code. Core code never uses hosted code: the check fails
# when a core crate lists a hosted crate among its dependencies (normal, build or dev), and
# when a crate names no layer. It also fails when a core manifest (deploy/k8s/core/) starts a
# hosted image, because Local deploys only the core.
#
# Usage: scripts/check-layers.sh [DIR]
#   no argument: checks this repository.
#   DIR:         checks the workspace at DIR (used by the check's own test).
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
root="${1:-$repo}"
meta="$(cargo metadata --no-deps --offline --format-version 1 --manifest-path "$root/Cargo.toml")"
fail=0
python3 - "$meta" <<'PY' || fail=1
import json, sys
meta = json.loads(sys.argv[1])
members = set(meta["workspace_members"])
pkgs = [p for p in meta["packages"] if p["id"] in members]
layer = {}
bad = []
for p in pkgs:
    l = ((p.get("metadata") or {}).get("kodehub") or {}).get("layer")
    if l not in ("core", "hosted"):
        bad.append("%s: no layer (add [package.metadata.kodehub] layer = \"core\" or \"hosted\")" % p["name"])
    layer[p["name"]] = l
for p in pkgs:
    if layer[p["name"]] != "core":
        continue
    for d in p["dependencies"]:
        if layer.get(d["name"]) == "hosted":
            kind = d.get("kind") or "normal"
            bad.append("core crate %s depends on hosted crate %s (%s dependency)" % (p["name"], d["name"], kind))
if bad:
    print("check-layers: FAILED (build spec P-4: core code never depends on hosted code)", file=sys.stderr)
    for b in bad:
        print("  " + b, file=sys.stderr)
    sys.exit(1)
print("check-layers: %d core and %d hosted crate(s); no core crate depends on a hosted one" % (
    sum(1 for l in layer.values() if l == "core"), sum(1 for l in layer.values() if l == "hosted")))
PY
# Local deploys only the core: a core manifest must not start a hosted image
if [ -d "$root/deploy/k8s/core" ]; then
  hits="$(grep -rnE 'image:[[:space:]]*"?[^[:space:]"]*/?hosted-[a-z0-9-]*' "$root/deploy/k8s/core" || true)"
  if [ -n "$hits" ]; then
    echo "check-layers: FAILED: a core manifest starts a hosted image:" >&2
    echo "$hits" >&2
    fail=1
  fi
fi
exit $fail
