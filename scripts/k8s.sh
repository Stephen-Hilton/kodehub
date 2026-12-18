#!/usr/bin/env bash
# Kind cluster lifecycle for Kodehub (spec §3: Kubernetes everywhere, Kind on a laptop).
#   scripts/k8s.sh up        create the cluster (if missing), secrets, ArangoDB
#   scripts/k8s.sh images    build the core-* and hosted-* images and load them into Kind
#   scripts/k8s.sh deploy    apply the core layer (deploy/k8s/core/) and wait for the stack
#   scripts/k8s.sh smoke     the stack through its gateway, the layers, and an end-to-end run
#   scripts/k8s.sh seaweed-check   run the storage service's S3 test against in-cluster SeaweedFS
#   scripts/k8s.sh down      delete the cluster
# Local applies only deploy/k8s/core/. deploy/k8s/hosted/ is the hosted layer on top; it is
# validated (dry run) by the smoke test and never applied here. Image and workload names are
# listed in deploy/README.md. Where objects are kept (the storage service's disk, the SeaweedFS
# in this cluster, or your own S3 bucket) is chosen in the web application, not here.
#
# A second, throwaway cluster next to the developer's own (scripts/fresh-up.sh uses this to
# prove a deployment from nothing without deleting the hub in use): KODEHUB_KIND_CLUSTER names
# it, and KODEHUB_HUB_PORT, KODEHUB_ARANGO_HOST_PORT and KODEHUB_STORAGE_HOST_PORT are its host
# ports. It gets its own generated secrets. Unset, everything is the cluster `kodehub`.
set -euo pipefail
CLUSTER="${KODEHUB_KIND_CLUSTER:-kodehub}"
HUB_PORT="${KODEHUB_HUB_PORT:-17878}"
ARANGO_PORT="${KODEHUB_ARANGO_HOST_PORT:-18529}"
STORAGE_PORT="${KODEHUB_STORAGE_HOST_PORT:-19000}"
HUB="http://127.0.0.1:$HUB_PORT"
STORAGE="http://127.0.0.1:$STORAGE_PORT"
NS=kodehub
CTX="kind-$CLUSTER"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
K="kubectl --context $CTX"
CORE="$ROOT/deploy/k8s/core"
HOSTED="$ROOT/deploy/k8s/hosted"
# every image this repository builds (build spec P-1: core-* or hosted-*)
CORE_TARGETS="core-gateway core-orchestrator core-storage core-web core-scheduler core-worker core-worker-build"
WORKER_TYPES="core-worker-rust core-worker-python core-worker-transcribe core-embedder"
if [ "$CLUSTER" = kodehub ]; then
  SECRETS="${KODEHUB_HOME:-$ROOT/.kode}/k8s-secrets.env"
else
  SECRETS="${KODEHUB_HOME:-$ROOT/.kode}/k8s-secrets-$CLUSTER.env"
fi
SEAWEED_IMAGE=chrislusf/seaweedfs:3.97

# The Kind configuration: the committed one, or for another cluster name the same file with
# that name and its host ports.
kind_config() {
  local src="$ROOT/deploy/kind/cluster.yaml"
  if [ "$CLUSTER" = kodehub ] && [ "$HUB_PORT" = 17878 ] && [ "$ARANGO_PORT" = 18529 ] && [ "$STORAGE_PORT" = 19000 ]; then
    echo "$src"; return
  fi
  local out; out="$(mktemp -t kind-cluster.XXXXXX)"
  sed -e "s/^name: kodehub$/name: $CLUSTER/" \
      -e "s/hostPort: 18529/hostPort: $ARANGO_PORT/" \
      -e "s/hostPort: 17878/hostPort: $HUB_PORT/" \
      -e "s/hostPort: 19000/hostPort: $STORAGE_PORT/" "$src" > "$out"
  echo "$out"
}

ensure_cluster() {
  if ! kind get clusters 2>/dev/null | grep -qx "$CLUSTER"; then
    # kind switches the current kubectl context; put the developer's back afterwards
    local prev; prev=$(kubectl config current-context 2>/dev/null || true)
    kind create cluster --config "$(kind_config)" --wait 120s
    if [ -n "$prev" ]; then kubectl config use-context "$prev" >/dev/null; fi
  fi
  $K apply -f "$CORE/00-namespace.yaml" >/dev/null
  # secrets are generated once per laptop and never committed
  mkdir -p "$(dirname "$SECRETS")"
  if [ ! -f "$SECRETS" ]; then
    umask 077
    {
      echo "arango-password=${KODEHUB_ARANGO_PASSWORD:-kodehub}"
      echo "secret-key=$(head -c 32 /dev/urandom | base64)"
      echo "storage-token=$(head -c 24 /dev/urandom | base64 | tr -d '/+=')"
    } > "$SECRETS"
  fi
  # added after the first release of this script: S3 keys for the optional SeaweedFS tier
  if ! grep -q '^s3-access-key=' "$SECRETS"; then
    ( umask 077
      echo "s3-access-key=kodehub$(head -c 8 /dev/urandom | od -An -tx1 | tr -d ' \n')"
      echo "s3-secret-key=$(head -c 30 /dev/urandom | base64 | tr -d '/+=')" ) >> "$SECRETS"
  fi
  # added with the gateway: the secret core-gateway and core-orchestrator share (O-5)
  if ! grep -q '^gateway-secret=' "$SECRETS"; then
    ( umask 077; echo "gateway-secret=$(head -c 32 /dev/urandom | base64 | tr -d '/+=')" >> "$SECRETS" )
  fi
  # added with core-worker: the token the installation's own worker signs in with (O-4)
  # the orchestration agent's own token (build spec O-2): the hub and its gateway share it
  if ! grep -q '^orchestration-token=' "$SECRETS"; then
    ( umask 077; echo "orchestration-token=$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')" >> "$SECRETS" )
  fi
  if ! grep -q '^worker-token=' "$SECRETS"; then
    ( umask 077; echo "worker-token=$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')" >> "$SECRETS" )
  fi
  $K -n $NS create secret generic kodehub-secrets --from-env-file="$SECRETS" \
    --dry-run=client -o yaml | $K apply -f - >/dev/null
}

load_image() {
  local img="$1"
  # skip when the node already has this exact image id
  local want have
  want=$(docker image inspect --format '{{.Id}}' "$img")
  have=$(docker exec "$CLUSTER-control-plane" crictl inspecti -o go-template --template '{{.status.id}}' "$img" 2>/dev/null || true)
  if [ "$want" != "$have" ]; then
    # `kind load` imports --all-platforms, which fails for single-platform pulls of multi-arch
    # images; import just this platform through containerd instead
    docker save "$img" | docker exec -i "$CLUSTER-control-plane" \
      ctr --namespace=k8s.io images import --snapshotter=overlayfs - >/dev/null
  fi
}

# One read from the cluster's ArangoDB as root (path under its host port, 18529 by default).
# The password is the Makefile's local development default unless overridden.
ARANGO_ROOT="root:${KODEHUB_ARANGO_PASSWORD:-kodehub}"
arango_get() { curl -sf -u "$ARANGO_ROOT" "http://127.0.0.1:$ARANGO_PORT$1"; }

db() {
  ensure_cluster
  load_image arangodb:3.12
  $K apply -f "$CORE/10-arangodb.yaml" >/dev/null
  $K -n $NS rollout status statefulset/arangodb --timeout=240s >/dev/null
  for _ in $(seq 1 90); do
    arango_get /_api/version >/dev/null && return 0
    sleep 1
  done
  echo "ArangoDB in Kind is not reachable on 127.0.0.1:$ARANGO_PORT" >&2; exit 1
}

images() {
  ensure_cluster
  if [ -d "$ROOT/app/node_modules" ]; then (cd "$ROOT/app" && npm run --silent build >/dev/null); fi
  mkdir -p "$ROOT/app/dist"
  # one Dockerfile, one target per core image (the Rust build stage is shared and cached)
  for t in $CORE_TARGETS; do
    DOCKER_BUILDKIT=1 docker build -q -f "$ROOT/deploy/images/core.Dockerfile" --target "$t" -t "kodehub/$t:dev" "$ROOT" >/dev/null
  done
  # test container types and the transcribe role: the worker base plus what the type needs
  for t in $WORKER_TYPES; do
    DOCKER_BUILDKIT=1 docker build -q -f "$ROOT/deploy/images/$t.Dockerfile" -t "kodehub/$t:dev" "$ROOT/deploy/images" >/dev/null
  done
  # the hosted layer's programs come out of the same Rust build, as their own stage; the
  # images are built from it: the one small base image of the agents Kodehub runs (spec
  # §4.1, build spec A7) and hosted-ops (modules, metering, budgets)
  DOCKER_BUILDKIT=1 docker build -q -f "$ROOT/deploy/images/core.Dockerfile" --target hosted-bins -t kodehub/hosted-bins:dev "$ROOT" >/dev/null
  for t in hosted-agent hosted-ops; do
    DOCKER_BUILDKIT=1 docker build -q -f "$ROOT/deploy/images/$t.Dockerfile" -t "kodehub/$t:dev" "$ROOT/deploy/images" >/dev/null
  done
  docker image inspect "$SEAWEED_IMAGE" >/dev/null 2>&1 || docker pull -q "$SEAWEED_IMAGE" >/dev/null
  for t in $CORE_TARGETS $WORKER_TYPES hosted-agent hosted-ops; do
    # the worker base is built upon by the role images, and runs as the core-worker service
    load_image "kodehub/$t:dev"
  done
  load_image arangodb:3.12
  load_image "$SEAWEED_IMAGE"
}

images_browser() {
  ensure_cluster
  DOCKER_BUILDKIT=1 docker build -q -f "$ROOT/deploy/images/core-worker-browser.Dockerfile" -t kodehub/core-worker-browser:dev "$ROOT/deploy/images" >/dev/null
  load_image kodehub/core-worker-browser:dev
}

secret_val() { grep "^$1=" "$SECRETS" | cut -d= -f2-; }

# SeaweedFS, the object store in this cluster (part of the core, a stock image): its S3
# identity from the generated keys, and the same keys for core-storage, which is the only
# thing that talks to it. core-storage starts on its own disk; the web application's setting
# decides where objects go (build spec A7).
seaweed_config() {
  docker image inspect "$SEAWEED_IMAGE" >/dev/null 2>&1 || docker pull -q "$SEAWEED_IMAGE" >/dev/null
  load_image "$SEAWEED_IMAGE"
  local cfg; cfg=$(python3 -c 'import json,sys;print(json.dumps({"identities":[{"name":"kodehub","credentials":[{"accessKey":sys.argv[1],"secretKey":sys.argv[2]}],"actions":["Admin","Read","Write","List","Tagging"]}]}))' \
    "$(secret_val s3-access-key)" "$(secret_val s3-secret-key)")
  $K -n $NS create secret generic seaweedfs-s3 --from-literal=s3.json="$cfg" \
    --dry-run=client -o yaml | $K apply -f - >/dev/null
  $K -n $NS create configmap storage-profile \
    --from-literal=KODEHUB_STORAGE_MODE=local \
    --from-literal=KODEHUB_STORAGE_UPSTREAM_URL=http://seaweedfs-s3.$NS.svc:8333 \
    --from-literal=KODEHUB_STORAGE_UPSTREAM_AUTH=sigv4 \
    --from-literal=KODEHUB_STORAGE_UPSTREAM_BUCKET=kodehub-objects \
    --dry-run=client -o yaml | $K apply -f - >/dev/null
  $K -n $NS create secret generic storage-upstream \
    --from-literal=KODEHUB_STORAGE_UPSTREAM_ACCESS_KEY="$(secret_val s3-access-key)" \
    --from-literal=KODEHUB_STORAGE_UPSTREAM_SECRET_KEY="$(secret_val s3-secret-key)" \
    --dry-run=client -o yaml | $K apply -f - >/dev/null
}

seaweed() {
  ensure_cluster
  seaweed_config
  $K apply -f "$CORE/25-seaweedfs.yaml" >/dev/null
  $K -n $NS rollout status deployment/seaweedfs --timeout=180s >/dev/null
}

# Workloads under the names they had before the core was named (build spec P-1). Their
# volumes are kept: the new workloads mount the same claims.
retire_old_names() {
  $K -n $NS delete deployment kodehub-scheduler kodehub-server storage --ignore-not-found >/dev/null
  $K -n $NS delete jobs -l app=kodehub-job --ignore-not-found >/dev/null
  $K -n $NS wait --for=delete pod -l 'app in (kodehub-scheduler,kodehub-server,storage)' --timeout=180s >/dev/null 2>&1 || true
  $K -n $NS delete service kodehub-server storage --ignore-not-found >/dev/null
  $K -n $NS delete rolebinding kodehub-orchestrator --ignore-not-found >/dev/null
  $K -n $NS delete role kodehub-orchestrator --ignore-not-found >/dev/null
  $K -n $NS delete serviceaccount kodehub-orchestrator --ignore-not-found >/dev/null
}

# The storage service's S3 integration test against the in-cluster SeaweedFS, through a
# port-forward (the Kind cluster exposes no SeaweedFS host port)
# The S3 check makes two buckets a run (`kodehub-test-<time>` and `…-own`), and SeaweedFS
# gives every bucket seven volumes of 1 GB that it allocates in full. Left behind, 48 runs
# filled the cluster's disk (found in the UAT, D-161). They are removed before the check
# (what an interrupted run left) and after it. Only buckets of that name are touched.
sweep_test_buckets() {
  local pod names n=0 b
  pod=$($K -n $NS get pod -l app=seaweedfs -o jsonpath='{.items[0].metadata.name}' 2>/dev/null) || return 0
  [ -n "$pod" ] || return 0
  names=$($K -n $NS exec "$pod" -- sh -c 'echo s3.bucket.list | weed shell 2>/dev/null' \
            | awk '{for (i = 1; i <= NF; i++) if ($i ~ /^kodehub-test-[0-9]+(-own)?$/) print $i}') || return 0
  [ -n "$names" ] || return 0
  n=$(echo "$names" | wc -l | tr -d ' ')
  for b in $names; do echo "s3.bucket.delete -name $b"; done \
    | $K -n $NS exec -i "$pod" -- weed shell >/dev/null 2>&1 || true
  echo "seaweedfs: $n test bucket(s) removed"
}

seaweed_check() {
  seaweed
  sweep_test_buckets
  local port=18334 pf
  $K -n $NS port-forward svc/seaweedfs-s3 $port:8333 >/dev/null 2>&1 &
  pf=$!
  trap 'kill $pf 2>/dev/null || true' RETURN
  for _ in $(seq 1 30); do curl -sf "http://127.0.0.1:$port/healthz" >/dev/null && break; sleep 1; done
  KODEHUB_TEST_S3_URL="http://127.0.0.1:$port" \
  KODEHUB_TEST_S3_ACCESS_KEY="$(secret_val s3-access-key)" \
  KODEHUB_TEST_S3_SECRET_KEY="$(secret_val s3-secret-key)" \
    cargo test -q -p kodehub-storage --test s5_seaweedfs
  sweep_test_buckets
  echo "seaweedfs: the storage service's S3 path works against SeaweedFS in the cluster"
}

# Apply core manifests (files or the directory). The manifests name the web application's
# origin on the default host port; a cluster on another port is given its own.
apply_core() {
  if [ "$HUB_PORT" = 17878 ]; then
    local args=(); for f in "$@"; do args+=(-f "$f"); done
    $K apply "${args[@]}" >/dev/null
    return
  fi
  local f g files
  for f in "$@"; do
    if [ -d "$f" ]; then files=("$f"/*.yaml); else files=("$f"); fi
    for g in "${files[@]}"; do
      sed "s/127\.0\.0\.1:17878/127.0.0.1:$HUB_PORT/g; s/localhost:17878/localhost:$HUB_PORT/g" "$g" | $K apply -f - >/dev/null
    done
  done
}

deploy() {
  db
  if [ -n "${KODEHUB_STORAGE_BACKEND:-}" ]; then
    echo "note: KODEHUB_STORAGE_BACKEND is no longer read; choose the object store in the web application (Configuration, Object store)" >&2
  fi
  seaweed_config
  retire_old_names
  # Schedulers from the previous image must not work against a database the new orchestrator
  # has migrated (D-082): stop them, and wait until their pods are gone, before it restarts.
  if $K -n $NS get deployment/core-scheduler >/dev/null 2>&1; then
    $K -n $NS scale deployment/core-scheduler --replicas=0 >/dev/null
    $K -n $NS wait --for=delete pod -l app=core-scheduler --timeout=120s >/dev/null
  fi
  # storage, the object store, the orchestrator and the web application pick up freshly
  # loaded images (storage and the orchestrator are Recreate: no overlap)
  apply_core "$CORE/20-core-storage.yaml" "$CORE/25-seaweedfs.yaml" \
    "$CORE/30-core-orchestrator.yaml" "$CORE/35-core-web.yaml"
  $K -n $NS rollout restart deployment/core-storage deployment/core-orchestrator deployment/core-web >/dev/null
  $K -n $NS rollout status deployment/core-storage --timeout=180s >/dev/null
  $K -n $NS rollout status deployment/seaweedfs --timeout=180s >/dev/null
  $K -n $NS rollout status deployment/core-orchestrator --timeout=300s >/dev/null
  $K -n $NS rollout status deployment/core-web --timeout=180s >/dev/null
  # the rest of the core layer, and only the core layer (P-3): the schedulers and the gateway
  # start on the new image once the orchestrator is up
  apply_core "$CORE"
  $K -n $NS rollout restart deployment/core-gateway deployment/core-worker >/dev/null
  $K -n $NS rollout status deployment/core-scheduler --timeout=180s >/dev/null
  $K -n $NS rollout status deployment/core-gateway --timeout=180s >/dev/null
  $K -n $NS rollout status deployment/core-worker --timeout=180s >/dev/null
}

# Run a short Python program in a pod of the cluster (a worker image) and print its last line
# (kubectl can replay a pod's output when it attaches late).
in_cluster() {
  local name="core-worker-smoke-$$-$RANDOM"
  $K -n $NS run "$name" --rm -i --quiet --restart=Never --image=kodehub/core-worker-python:dev \
    --image-pull-policy=Never --labels="app=core-worker,kodehub/layer=core,kodehub/role=smoke" \
    --command -- python3 -c "$1" </dev/null 2>/dev/null | tail -1
}

# Build spec P-1 and P-3 on the running cluster, and the hosted layer as a dry run.
layers() {
  local fail=0 bad
  # every workload in the namespace carries the layer label and a core- or hosted- name
  # (ArangoDB and SeaweedFS are stock images: the label applies, the prefix does not)
  bad=$($K -n $NS get deployments,statefulsets,jobs,pods -o json | python3 -c '
import json,sys
bad=[]
for i in json.load(sys.stdin)["items"]:
    name=i["metadata"]["name"]; labels=i["metadata"].get("labels") or {}
    layer=labels.get("kodehub/layer")
    stock=name.startswith(("arangodb","seaweedfs"))
    if layer not in ("core","hosted"): bad.append("%s %s: no kodehub/layer label" % (i["kind"],name))
    elif not stock and not name.startswith(layer+"-"): bad.append("%s %s: name does not start with %s-" % (i["kind"],name,layer))
print("\n".join(bad))')
  [ -z "$bad" ] || { echo "workloads that break the naming rule (P-1):" >&2; echo "$bad" >&2; fail=1; }
  # the hosted layer is valid on top of the core, and Local has applied none of it
  $K apply --dry-run=server -f "$HOSTED/" >/dev/null || { echo "the hosted layer does not apply on top of the core" >&2; fail=1; }
  bad=$($K -n $NS get deployments,statefulsets,daemonsets,configmaps,services -l kodehub/layer=hosted -o name)
  [ -z "$bad" ] || { echo "Local applied hosted files: $bad" >&2; fail=1; }
  # the hosted layer's own program runs in the cluster from its image (it prints the menu of
  # modules; with no operator account it switches nothing). The Deployment itself needs the
  # operator's account of a hosted customer and is not part of Local (D-139).
  local menu
  menu=$($K -n $NS run "hosted-ops-smoke-$$-$RANDOM" --rm -i --quiet --restart=Never --image=kodehub/hosted-ops:dev \
    --image-pull-policy=Never --labels="app=hosted-ops,kodehub/layer=hosted,kodehub/role=smoke" \
    --command -- hosted-ops modules </dev/null 2>/dev/null || true)
  case "$menu" in *core*testing*|*testing*core*) ;; *) echo "hosted-ops did not run in the cluster: $menu" >&2; fail=1 ;; esac
  [ $fail = 0 ] && echo "layers: every workload is named and labelled by its layer; the hosted layer applies (dry run), its program runs from its image, and none of its files is deployed"
  return $fail
}

# Build spec O-5 (Local) and H-21 on the running cluster: the gateway is the entry point.
gateway() {
  local fail=0 out tok="$1"
  # the gateway is the only way in for the API and MCP: the orchestrator and the web
  # application have no port outside the cluster
  out=$($K -n $NS get services -o json | python3 -c '
import json,sys
for s in json.load(sys.stdin)["items"]:
    if s["spec"].get("type")=="NodePort": print(s["metadata"]["name"])' | sort | tr "\n" " ")
  [ "$out" = "arangodb core-gateway core-storage " ] || { echo "services with a port outside the cluster: $out" >&2; fail=1; }
  [ "$($K -n $NS get service core-orchestrator -o jsonpath='{.spec.type}')" = ClusterIP ] || { echo "core-orchestrator is exposed" >&2; fail=1; }
  [ "$(curl -s -o /dev/null -w '%{http_code}' $HUB/api/map)" = "401" ] || { echo "the gateway let an unauthenticated call through" >&2; fail=1; }
  [ "$(curl -s -o /dev/null -w '%{http_code}' -X POST -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' $HUB/mcp)" = "401" ] || { echo "the gateway let an unauthenticated MCP call through" >&2; fail=1; }
  [ "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $tok" $HUB/api/me)" = "200" ] || { echo "a signed-in call did not pass the gateway" >&2; fail=1; }
  curl -sf -X POST -H "Authorization: Bearer $tok" -H 'content-type: application/json' \
    -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' $HUB/mcp | grep -q '"tools"' || { echo "MCP through the gateway failed" >&2; fail=1; }
  # from inside the cluster: the orchestrator refuses a caller that did not come through the
  # gateway, even one with a valid session; the gateway refuses a caller without a credential
  out=$(in_cluster "
import urllib.request, urllib.error
def code(url, token=None):
    r = urllib.request.Request(url)
    if token: r.add_header('Authorization', 'Bearer ' + token)
    try: return urllib.request.urlopen(r, timeout=10).status
    except urllib.error.HTTPError as e: return e.code
t = '$tok'
print(code('http://core-orchestrator:7878/api/me'), code('http://core-orchestrator:7878/api/me', t),
      code('http://core-gateway:7878/api/me'), code('http://core-gateway:7878/api/me', t))
")
  [ "$out" = "401 401 401 200" ] || { echo "in-cluster access (orchestrator without/with a session, gateway without/with): got '$out', want '401 401 401 200'" >&2; fail=1; }
  [ $fail = 0 ] && echo "gateway: the only entry point; unauthenticated calls stop there; the orchestrator serves only the gateway"
  return $fail
}

# Build spec C-25 on the running cluster: a CLI inside a pod finds the gateway by itself and
# signs in with the pod's own service-account token, once a person bound that account to an
# agent user. An account nobody bound is refused. Also what a person does in the web
# application that only works when the image is right: the terminal opens a shell, and the
# example loads by its relative path.
in_cluster_cli() {
  local fail=0 api=$HUB tok="$1" proj="$2" sa="core-cli-smoke-$$" agent out code
  local H=(-H "Authorization: Bearer $tok" -H "x-kodehub-project: $proj" -H 'content-type: application/json')
  $K -n $NS create serviceaccount "$sa" >/dev/null
  $K -n $NS label serviceaccount "$sa" kodehub/layer=core >/dev/null
  cli_pod() { # name, then the command
    local name="$1"; shift
    $K -n $NS run "$name" --rm -i --quiet --restart=Never --image=kodehub/core-orchestrator:dev \
      --image-pull-policy=Never --labels="app=core-worker,kodehub/layer=core,kodehub/role=smoke" \
      --overrides="{\"spec\":{\"serviceAccountName\":\"$sa\"}}" \
      --env="KODEHUB_PROJECT=$proj" --env="KODEHUB_HOME=/tmp/kode" --command -- "$@" </dev/null 2>&1
  }
  # nobody bound the account yet: the cluster vouches for the token, the hub knows no agent
  out=$(cli_pod "core-cli-smoke-a-$$" kodehub requirements || true)
  case "$out" in *401*|*"invalid or expired"*|*"sign in"*) ;; *) echo "an unbound service account was not refused: $out" >&2; fail=1 ;; esac
  agent=$(curl -sf -X POST "${H[@]}" -d '{"name":"cluster-cli"}' $api/api/agent-users | python3 -c 'import sys,json;print(json.load(sys.stdin)["key"])')
  curl -sf -X PUT "${H[@]}" -d "{\"service_account\":\"system:serviceaccount:$NS:$sa\"}" "$api/api/agent-users/$agent/service-account" >/dev/null \
    || { echo "the service account could not be bound to an agent user" >&2; fail=1; }
  out=$(cli_pod "core-cli-smoke-b-$$" kodehub requirements || true)
  case "$out" in *R1*) ;; *) echo "the CLI inside the cluster did not sign in with its service account: $out" >&2; fail=1 ;; esac
  $K -n $NS delete serviceaccount "$sa" >/dev/null 2>&1 || true
  # the terminal: a WebSocket through the gateway, a shell behind it that runs a command
  out=$(python3 - "$api" "$tok" <<'PY' || true
import base64, json, os, socket, struct, sys, time
from urllib.parse import urlparse
u = urlparse(sys.argv[1]); tok = sys.argv[2]
s = socket.create_connection((u.hostname, u.port), timeout=20)
key = base64.b64encode(os.urandom(16)).decode()
s.sendall(("GET /api/terminal?token=%s HTTP/1.1\r\nHost: %s:%d\r\nOrigin: http://%s:%d\r\n"
           "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: %s\r\n"
           "Sec-WebSocket-Version: 13\r\n\r\n" % (tok, u.hostname, u.port, u.hostname, u.port, key)).encode())
head = b""
while b"\r\n\r\n" not in head:
    c = s.recv(4096)
    if not c: break
    head += c
status = head.split(b"\r\n")[0].decode(errors="replace")
if " 101 " not in status:
    print("no upgrade: " + status); sys.exit(0)
def send(text):
    p = text.encode(); m = os.urandom(4)
    h = bytes([0x81]) + (bytes([0x80 | len(p)]) if len(p) < 126 else bytes([0x80 | 126]) + struct.pack(">H", len(p)))
    s.sendall(h + m + bytes(b ^ m[i % 4] for i, b in enumerate(p)))
time.sleep(1)
send(json.dumps({"type": "input", "data": "echo kh-term-$((6*7))\n"}))
seen = head.split(b"\r\n\r\n", 1)[1]; end = time.time() + 20
s.settimeout(2)
while time.time() < end and b"kh-term-42" not in seen:
    try:
        c = s.recv(4096)
        if not c: break
        seen += c
    except socket.timeout:
        pass
print("shell ok" if b"kh-term-42" in seen else "no shell: " + seen[-200:].decode(errors="replace"))
PY
)
  [ "$out" = "shell ok" ] || { echo "the terminal in the cluster: $out" >&2; fail=1; }
  [ $fail = 0 ] && echo "in-cluster CLI: refused until its service account is bound to an agent user, then signed in by the cluster's token review; the terminal opens a shell"
  return $fail
}

# Build spec O-2 and O-12 on the running cluster: the orchestration agent's token reads
# operational metadata (the health of the cluster's own containers among it) and nothing
# else, and the agent is at work in core-orchestrator.
ops() {
  local fail=0 api=$HUB tok="$1" proj="$2" ot out
  ot=$(secret_val orchestration-token)
  out=$(curl -sf -H "Authorization: Bearer $ot" $api/api/ops/metrics | python3 -c '
import sys,json
m=json.load(sys.stdin)
names=sorted({c.get("workload") or "" for c in m["containers"]})
assert "core-orchestrator" in names and "core-gateway" in names, names
assert all(set(c)<={"name","workload","layer","ephemeral","phase","ready","restarts","waiting","not_ready_secs","healthy"} for c in m["containers"]), m["containers"][0]
print("%d containers" % len(m["containers"]))') || { echo "the orchestration agent cannot read the cluster's health" >&2; fail=1; }
  for path in /api/map /api/symbols /api/work-items /api/tests/results /api/audit "/api/projects/$proj/document"; do
    [ "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $ot" -H "x-kodehub-project: $proj" "$api$path")" = "403" ] \
      || { echo "the orchestration agent's token was not refused on $path" >&2; fail=1; }
  done
  [ "$(curl -s -o /dev/null -w '%{http_code}' -X POST -H "Authorization: Bearer $ot" -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' $api/mcp)" = "403" ] \
    || { echo "the orchestration agent's token opened MCP" >&2; fail=1; }
  # a person pauses the project in its settings; the agent acts on it, and resumes when cleared
  local H=(-H "Authorization: Bearer $tok" -H "x-kodehub-project: $proj" -H 'content-type: application/json') paused=""
  curl -sf -X PUT "${H[@]}" -d '{"value":true}' "$api/api/scopes/project:$proj/settings/pause_all_work" >/dev/null
  for _ in $(seq 1 60); do
    paused=$(curl -sf "${H[@]}" "$api/api/ops/status?project=$proj" | python3 -c 'import sys,json;print(json.load(sys.stdin)["project"]["paused"])')
    [ "$paused" = True ] && break; sleep 1
  done
  [ "$paused" = True ] || { echo "the orchestration agent did not pause claiming" >&2; fail=1; }
  curl -sf -X DELETE "${H[@]}" "$api/api/scopes/project:$proj/settings/pause_all_work" >/dev/null
  for _ in $(seq 1 60); do
    paused=$(curl -sf "${H[@]}" "$api/api/ops/status?project=$proj" | python3 -c 'import sys,json;print(json.load(sys.stdin)["project"]["paused"])')
    [ "$paused" = False ] && break; sleep 1
  done
  [ "$paused" = False ] || { echo "the orchestration agent did not resume claiming" >&2; fail=1; }
  [ $fail = 0 ] && echo "orchestration agent: reads the health of $out, is refused everything else, and paused and resumed claiming from the setting"
  return $fail
}

# Build spec A7 on the running cluster: the object store is changed while core-storage runs.
# With the setting still on the service's own disk, switch to the SeaweedFS in the cluster,
# write an object, find it in SeaweedFS itself, switch back (the object stays readable), and
# clean up. The setting itself is changed by the system admin in the web application; this
# makes the same call the orchestrator makes. Skipped when the admin chose another store.
object_store() {
  local tok="$1" st=$STORAGE was key="projects/smoke/switch-$$" port=18335 pf ok=0
  local A=(-H "Authorization: Bearer $tok")
  was=$(curl -sf "${A[@]}" $st/_config | python3 -c 'import sys,json;print(json.load(sys.stdin)["store"])')
  case "$was" in deployed|local) ;; *) echo "object store: the admin chose \`$was\`; the switch is not exercised"; return 0 ;; esac
  curl -sf -X PUT "${A[@]}" -H 'content-type: application/json' -d '{"store":"seaweedfs"}' $st/_config | grep -q '"store":"seaweedfs"' \
    || { echo "core-storage did not switch to the cluster's object store" >&2; return 1; }
  curl -sf -X PUT "${A[@]}" --data-binary "switched-$$" "$st/kodehub/$key" >/dev/null || ok=1
  # the object is in SeaweedFS itself (asked directly, with the S3 keys), not on the disk
  $K -n $NS port-forward svc/seaweedfs-s3 $port:8333 >/dev/null 2>&1 &
  pf=$!
  for _ in $(seq 1 30); do curl -sf "http://127.0.0.1:$port/healthz" >/dev/null && break; sleep 1; done
  [ "$(curl -sf --aws-sigv4 'aws:amz:us-east-1:s3' -u "$(secret_val s3-access-key):$(secret_val s3-secret-key)" \
        "http://127.0.0.1:$port/kodehub-objects/kodehub/$key")" = "switched-$$" ] || ok=1
  kill $pf 2>/dev/null || true
  # back to the disk, also without a restart; what went to SeaweedFS is still read
  curl -sf -X PUT "${A[@]}" -H 'content-type: application/json' -d '{"store":"local"}' $st/_config | grep -q '"store":"local"' || ok=1
  [ "$(curl -sf "${A[@]}" "$st/kodehub/$key")" = "switched-$$" ] || ok=1
  curl -sf -X PUT "${A[@]}" -H 'content-type: application/json' -d '{"store":"seaweedfs"}' $st/_config >/dev/null \
    && curl -sf -X DELETE "${A[@]}" "$st/kodehub/$key" >/dev/null || true
  curl -sf -X PUT "${A[@]}" -H 'content-type: application/json' -d '{"store":"local"}' $st/_config >/dev/null || ok=1
  [ $ok = 0 ] || { echo "the object store switch failed (core-storage is back on its own disk)" >&2; return 1; }
  echo "object store: switched to SeaweedFS and back while core-storage ran; the object was in SeaweedFS"
}

smoke() {
  local fail=0
  # NodePort routes settle a few seconds after a rollout
  for _ in $(seq 1 60); do
    curl -sf $HUB/health >/dev/null && curl -sf $STORAGE/health >/dev/null && break
    sleep 1
  done
  curl -sf $HUB/health | grep -q '"connected":true' || { echo "gateway /health failed" >&2; fail=1; }
  curl -sf $STORAGE/health | grep -q '"status":"ok"' || { echo "storage /health failed" >&2; fail=1; }
  arango_get /_api/version >/dev/null || { echo "arangodb unreachable" >&2; fail=1; }
  # an object round-trips through the in-cluster storage service
  local tok; tok=$(grep '^storage-token=' "$SECRETS" | cut -d= -f2-)
  curl -sf -X PUT -H "Authorization: Bearer $tok" --data-binary "smoke-$$" $STORAGE/kodehub/projects/smoke/object >/dev/null \
    && [ "$(curl -sf -H "Authorization: Bearer $tok" $STORAGE/kodehub/projects/smoke/object)" = "smoke-$$" ] \
    || { echo "storage round trip failed" >&2; fail=1; }
  curl -sf -X DELETE -H "Authorization: Bearer $tok" $STORAGE/kodehub/projects/smoke/object >/dev/null || true
  # the storage service knows the object store of this cluster, so it can be chosen in settings
  curl -sf -H "Authorization: Bearer $tok" $STORAGE/_config | grep -q '"seaweedfs":true' || { echo "core-storage does not offer the cluster's object store" >&2; fail=1; }
  object_store "$tok" || fail=1
  # the web application is served through the gateway (by core-web)
  curl -sf $HUB/ | grep -qi '<div id="root"' || { echo "UI not served" >&2; fail=1; }
  for d in core-gateway core-orchestrator core-storage core-web core-scheduler core-worker; do
    $K -n $NS get "deployment/$d" -o jsonpath='{.status.readyReplicas}' | grep -q '[1-9]' || { echo "$d not ready" >&2; fail=1; }
  done
  # the worker holds no database or object-store credential: the hub's address and its own
  # token are all it is given (build spec O-4)
  local wenv; wenv=$($K -n $NS get deployment/core-worker -o jsonpath='{.spec.template.spec.containers[0].env[*].name}')
  case " $wenv " in *ARANGO*|*STORAGE_TOKEN*|*SECRET_KEY*|*GATEWAY_SECRET*) echo "core-worker is given a hub credential: $wenv" >&2; fail=1 ;; esac
  [ "$($K -n $NS get deployment/core-orchestrator -o jsonpath='{.spec.template.spec.containers[0].env[?(@.name=="KODEHUB_BUILDS")].value}')" = worker ] \
    || { echo "the orchestrator does not leave build and test work to core-worker" >&2; fail=1; }
  [ $fail = 0 ] || return $fail
  e2e
  echo "k8s smoke: ok"
}

# End to end in the cluster: sign up, create a project, seed it, press "Test now", and wait
# for the scheduler → orchestrator → core-worker → build Job → test Jobs chain to record formal
# results (the worker takes the run, and hands artifacts and results back, through the API).
e2e() {
  local api=$HUB user="smoke$(date +%s)" tok proj item state
  tok=$(curl -sf -X POST -H 'content-type: application/json' \
    -d "{\"username\":\"$user\",\"password\":\"smoke-password-1\"}" $api/api/auth/register | python3 -c 'import sys,json;print(json.load(sys.stdin)["token"])')
  proj=$(curl -sf -X POST -H "Authorization: Bearer $tok" -H 'content-type: application/json' \
    -d '{"name":"smoke"}' $api/api/projects | python3 -c 'import sys,json;print(json.load(sys.stdin)["id"])')
  local H=(-H "Authorization: Bearer $tok" -H "x-kodehub-project: $proj" -H 'content-type: application/json')
  # whatever happens next, the smoke test takes its project and its user away again
  SMOKE_TOK="$tok"; SMOKE_PROJECT="$proj"
  trap smoke_cleanup EXIT
  gateway "$tok"
  ops "$tok" "$proj"
  # the example by the relative path the web application asks for ("Load example")
  curl -sf -X POST "${H[@]}" -d '{"path":"examples/auth-poc"}' $api/api/seed >/dev/null \
    || { echo "the example project did not load by its relative path" >&2; return 1; }
  in_cluster_cli "$tok" "$proj"
  # the project is new: it has no work yet (a deleted project's work goes with it, so an
  # earlier smoke project with the same id has left nothing behind)
  [ "$(curl -sf "${H[@]}" "$api/api/work-items" | python3 -c 'import sys,json;print(len(json.load(sys.stdin)))')" = 0 ] \
    || { echo "the new smoke project already has work items" >&2; return 1; }
  curl -sf -X POST "${H[@]}" -d '{"target":"project"}' $api/api/test-now >/dev/null
  for _ in $(seq 1 300); do
    item=$(curl -sf "${H[@]}" "$api/api/work-items" | python3 -c '
import sys,json
items=[w for w in json.load(sys.stdin) if w["agent_type"]=="test_run"]
print(json.dumps(items[0]) if items else "")')
    state=$(echo "$item" | python3 -c 'import sys,json;d=sys.stdin.read().strip();print(json.loads(d)["state"] if d else "")')
    case "$state" in
      done) break ;;
      failed|cancelled) echo "in-cluster test run $state: $item" >&2; return 1 ;;
    esac
    sleep 2
  done
  echo "$item" | python3 -c '
import sys,json
w=json.load(sys.stdin); r=w.get("result") or {}
assert w["state"]=="done", w["state"]
assert r.get("runtime")=="kubernetes", r
assert r.get("worker")=="internal/core-worker", r
assert r.get("tests")==9 and r.get("failed")==0, r
print("in-cluster: %d tests passed in containers (%d bundles built)" % (r["passed"], r["bundles_built"]))'
  # an agent task in its own container (recorded backend: no model credential needed)
  curl -sf -X PUT "${H[@]}" -d '{"value":"recorded"}' "$api/api/scopes/project:$proj/settings/agent_backend" >/dev/null
  curl -sf -X POST "${H[@]}" -d '{"agent_type":"planning","kind":"smoke","target":"philosophy/philosophy"}' $api/api/work-items >/dev/null
  for _ in $(seq 1 120); do
    item=$(curl -sf "${H[@]}" "$api/api/work-items" | python3 -c '
import sys,json
items=[w for w in json.load(sys.stdin) if w["kind"]=="smoke"]
print(json.dumps(items[0]) if items else "")')
    state=$(echo "$item" | python3 -c 'import sys,json;d=sys.stdin.read().strip();print(json.loads(d)["state"] if d else "")')
    case "$state" in done|failed|blocked) break ;; esac
    sleep 2
  done
  echo "$item" | python3 -c '
import sys,json
w=json.load(sys.stdin)
assert w["state"]=="done", w
assert (w.get("result") or {}).get("backend")=="recorded-in-container", w.get("result")
print("in-cluster: an agent task ran in its own container")'
  # speech to text in a transcription container (macOS `say` makes the audio)
  if command -v say >/dev/null; then
    local wav; wav="$(mktemp -d)/s.wav"
    say -o "$wav" --data-format=LEI16@16000 "Checkout never loses an order."
    curl -sf -X POST -H "Authorization: Bearer $tok" -H "x-kodehub-project: $proj" -H 'content-type: audio/wav' \
      --data-binary @"$wav" $api/api/transcribe | python3 -c '
import sys,json
t=json.load(sys.stdin)["text"].lower()
assert "order" in t, t
print("in-cluster: transcribed speech: %r" % t)'
  fi
  # the containers the run started are named and labelled by layer too
  layers
  smoke_cleanup
  [ "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $tok" $api/api/me)" = "401" ] \
    && ! arango_get "/_db/${KODEHUB_DB:-kodehub}/_api/document/users/$user" >/dev/null \
    && ! arango_get "/_db/${KODEHUB_DB:-kodehub}/_api/document/projects/$proj" >/dev/null \
    || { echo "the smoke test left its user or project behind" >&2; return 1; }
  echo "smoke: its user ($user) and project are removed again"
}

# Remove the project and the account the smoke test created (also on failure).
smoke_cleanup() {
  [ -n "${SMOKE_TOK:-}" ] || return 0
  local api=$HUB
  curl -s -o /dev/null -X DELETE -H "Authorization: Bearer $SMOKE_TOK" "$api/api/projects/$SMOKE_PROJECT" || true
  curl -s -o /dev/null -X DELETE -H "Authorization: Bearer $SMOKE_TOK" "$api/api/me" || true
  SMOKE_TOK=""
}

case "${1:-}" in
  up) db ;;
  db) db ;;
  images) images ;;
  images-browser) images_browser ;;
  deploy) deploy ;;
  smoke) smoke ;;
  layers) layers ;;
  seaweed-check) seaweed_check ;;
  sweep-test-buckets) sweep_test_buckets ;;
  down) kind delete cluster --name "$CLUSTER" ;;
  *) echo "usage: $0 up|db|images|deploy|smoke|seaweed-check|down" >&2; exit 2 ;;
esac
