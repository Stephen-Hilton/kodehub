#!/usr/bin/env bash
# Fails when a container image or workload breaks the naming rules of build spec A7 (P-1, P-3):
# every image and workload is named `core-…` or `hosted-…`, every object carries the
# `kodehub/layer` label of the layer directory it is in (deploy/k8s/core/ or
# deploy/k8s/hosted/), and no manifest sits outside a layer directory. Stock images (ArangoDB,
# SeaweedFS) keep their own names and still carry the label.
#
# The rules are in crates/kodehub-core/examples/check_packaging.rs (it parses the manifests).
#
# Usage: scripts/check-packaging.sh [DIR]
#   no argument: checks this repository.
#   DIR:         checks the tree at DIR (used by the check's own test).
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
exec cargo run -q --manifest-path "$repo/Cargo.toml" -p kodehub-core --example check_packaging -- "${1:-$repo}"
