#!/usr/bin/env bash
# `make up` from nothing, without touching the hub in use (plan S10, criterion 1; D-130).
#
# Creates a second Kind cluster (`kodehub-fresh`, its own host ports and its own generated
# secrets), runs exactly what `make up` runs against it (images, deploy, the smoke test, the
# SeaweedFS check), applies the hosted layer (deploy/k8s/hosted/) on top for real and takes it
# away again, checks that the new hub is left with no user and no project, and deletes the
# cluster again. The developer's own cluster `kodehub`, its database and its secrets are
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
# The hosted layer, for real (build spec A7: P-3, P-6; A6: F-1). Hosting adds the files of
# deploy/k8s/hosted/ on top of the core: here they are applied to the running core, with the
# Secret a hosted customer's set-up creates (the operator's account, an administrator of the
# core), and `hosted-ops` must come up, sign in through the gateway and switch the hub to the
# modules its ConfigMap names; changing the ConfigMap must change the hub. It is done in this
# throwaway cluster only: the developer's own hub is Local and never gets the hosted layer.
hosted_layer() {
  local hub="http://127.0.0.1:$KODEHUB_HUB_PORT" K="kubectl --context kind-$KODEHUB_KIND_CLUSTER -n kodehub"
  local op="operator$(date +%s)" pw tok first second
  pw="$(openssl rand -hex 12)"
  tok=$(curl -sf -X POST -H 'content-type: application/json' -d "{\"username\":\"$op\",\"password\":\"$pw\"}" \
    "$hub/api/auth/register" | python3 -c 'import sys,json;print(json.load(sys.stdin)["token"])')
  stored() {
    curl -sf -H "Authorization: Bearer $tok" "$hub/api/scopes/app/settings" \
      | python3 -c 'import sys,json;print(json.dumps(json.load(sys.stdin)["stored"].get("hub_runs"),sort_keys=True))'
  }
  [ "$(stored)" = null ] || { echo "fresh: the new hub already stores hub_runs" >&2; return 1; }
  $K create secret generic hosted-ops --from-literal=username="$op" --from-literal=password="$pw" >/dev/null
  $K label secret hosted-ops kodehub/layer=hosted >/dev/null
  $K apply -f "$ROOT/deploy/k8s/hosted/" >/dev/null
  $K rollout status deployment/hosted-ops --timeout=180s >/dev/null \
    || { echo "fresh: hosted-ops did not come up" >&2; $K logs deployment/hosted-ops --tail=20 >&2 || true; return 1; }
  # the ConfigMap says `modules: core`: the hub is switched to exactly that
  for _ in $(seq 1 60); do first=$(stored); [ "$first" != null ] && break; sleep 2; done
  [ "$first" != null ] || { echo "fresh: hosted-ops did not switch the hub" >&2; $K logs deployment/hosted-ops --tail=20 >&2 || true; return 1; }
  $K logs deployment/hosted-ops | grep -q '^hosted-ops: ' || { echo "fresh: hosted-ops reported nothing" >&2; return 1; }
  [ "$($K get deployments -l kodehub/layer=hosted -o jsonpath='{.items[*].metadata.name}')" = hosted-ops ] \
    || { echo "fresh: the hosted layer's workload is not labelled as hosted" >&2; return 1; }
  # the customer chooses Testing as well: only the setting changes, and the hub follows
  $K patch configmap hosted-modules --type merge -p '{"data":{"modules":"core,testing"}}' >/dev/null
  for _ in $(seq 1 120); do second=$(stored); [ "$second" != "$first" ] && break; sleep 2; done
  [ "$second" != "$first" ] && [ "$second" != null ] \
    || { echo "fresh: the hub did not follow the changed modules (still $first)" >&2; $K logs deployment/hosted-ops --tail=20 >&2 || true; return 1; }
  # something off the menu is refused and changes nothing (F-1)
  $K patch configmap hosted-modules --type merge -p '{"data":{"modules":"core,teleportation"}}' >/dev/null
  for _ in $(seq 1 90); do $K logs deployment/hosted-ops --tail=50 2>&1 | grep -qi 'teleportation' && break; sleep 2; done
  $K logs deployment/hosted-ops --tail=50 2>&1 | grep -qi 'teleportation' \
    || { echo "fresh: hosted-ops did not refuse a module that is not on the menu" >&2; return 1; }
  [ "$(stored)" = "$second" ] || { echo "fresh: a refused module changed the hub" >&2; return 1; }
  # Local again: the hosted files and the operator go, the core carries on
  $K delete -f "$ROOT/deploy/k8s/hosted/" --wait=true >/dev/null
  $K delete secret hosted-ops >/dev/null
  curl -sf -o /dev/null -X DELETE -H "Authorization: Bearer $tok" "$hub/api/scopes/app/settings/hub_runs"
  curl -sf -o /dev/null -X DELETE -H "Authorization: Bearer $tok" "$hub/api/me"
  [ -z "$($K get deployments,configmaps,secrets -l kodehub/layer=hosted -o name)" ] \
    || { echo "fresh: hosted files were left behind" >&2; return 1; }
  curl -sf "$hub/health" | grep -q '"connected":true'
  echo "fresh: the hosted layer was applied on top of the running core: hosted-ops came up, signed in as the operator through the gateway, switched the hub to its modules ($first), followed a change of them ($second), refused a module that is not on the menu, and was taken away again"
}
hosted_layer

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
