#!/usr/bin/env bash
# `make up` from nothing, without touching the hub in use (plan S10, criterion 1; D-130).
#
# Creates a second Kind cluster (`kodehub-fresh`, its own host ports and its own generated
# secrets), runs exactly what `make up` runs against it (images, deploy, the smoke test, the
# SeaweedFS check), checks that the new hub is left with no user and no project, and deletes
# the cluster again. The developer's own cluster `kodehub`, its database and its secrets are
# never read or changed.
#
#   scripts/fresh-up.sh          create, check, delete
#   KEEP=1 scripts/fresh-up.sh   leave the cluster running afterwards (http://127.0.0.1:27878)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export KODEHUB_KIND_CLUSTER=kodehub-fresh
export KODEHUB_HUB_PORT=27878
export KODEHUB_ARANGO_HOST_PORT=28529
export KODEHUB_STORAGE_HOST_PORT=29000
ARANGO="http://127.0.0.1:$KODEHUB_ARANGO_HOST_PORT"

gone() {
  # only ever this literal name: the developer's cluster is called `kodehub`. The throwaway
  # cluster's generated secrets (.kode/k8s-secrets-kodehub-fresh.env) are kept and reused.
  kind delete cluster --name kodehub-fresh >/dev/null 2>&1 || true
}

gone
[ "${KEEP:-}" = 1 ] || trap gone EXIT
start=$(date +%s)
echo "fresh: no cluster named $KODEHUB_KIND_CLUSTER; running \`make up\` against it"
# the test suites of `make up` (the SeaweedFS check) and the smoke test read these
export KODEHUB_ARANGO_URL="$ARANGO"
make -C "$ROOT" up
# a deployment from nothing leaves a hub nobody has signed up to: the smoke test took its own
# user and project away again, so the owner is the first to sign up (and so the system admin),
# and only the hub's built-in first project is there, without an owner
# The password is the Makefile's local development default unless overridden (as in k8s.sh).
ARANGO_ROOT="root:${KODEHUB_ARANGO_PASSWORD:-kodehub}"
count() {
  curl -sf -u "$ARANGO_ROOT" "$ARANGO/_db/kodehub/_api/cursor" \
    -d "{\"query\":\"RETURN LENGTH($1)\"}" | python3 -c 'import sys,json;print(json.load(sys.stdin)["result"][0])'
}
users=$(count users); projects=$(count projects); owned=$(count 'FOR p IN projects FILTER p.owner != null RETURN 1')
[ "$users" = 0 ] && [ "$projects" = 1 ] && [ "$owned" = 0 ] \
  || { echo "fresh: the new hub holds $users user(s) and $projects project(s), $owned with an owner" >&2; exit 1; }
curl -sf "http://127.0.0.1:$KODEHUB_HUB_PORT/health" | grep -q '"connected":true'
curl -sf "http://127.0.0.1:$KODEHUB_HUB_PORT/api/auth/status" | grep -q '"has_users":false'
echo "fresh: \`make up\` from a cluster that did not exist is green in $(( $(date +%s) - start ))s; nobody has an account in the new hub and its only project is the built-in one, without an owner"
