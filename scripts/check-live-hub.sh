#!/usr/bin/env bash
# The hub in use is not a test fixture (plan S10, criterion 4).
#
#   scripts/check-live-hub.sh before   list the users and projects of the hub's own database,
#                                      and the databases of its ArangoDB, into a file
#                                      (fails at once if a test database is already there)
#   scripts/check-live-hub.sh after    list them again and fail if a user or a project was
#                                      added or removed in between, or if any test database
#                                      is present (new or old)
#   scripts/check-live-hub.sh sweep    drop the test databases (`lt_*`, `kodehub_e2e_*`) that
#                                      a failed or interrupted test run left; nothing else
#
# `make check` runs `before` first and `after` last. Integration tests use databases of their
# own (`lt_*`, dropped by each test), Playwright uses `kodehub_e2e_*` (dropped by its
# teardown), and the cluster smoke test deletes the user and project it creates. This check
# reads the database directly, so it also sees what an API would hide.
#
# `before` and `after` read and never write; only `sweep` drops, and only test databases.
# A test that fails before its last line leaves its database, so the next `make check` stops
# at `before` and names `make sweep-test-dbs`. A person who signs up or creates a project in the hub while
# `make check` runs will see it fail here, naming what was added.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ARANGO="${KODEHUB_LIVE_ARANGO_URL:-http://127.0.0.1:${KODEHUB_ARANGO_HOST_PORT:-18529}}"
DB="${KODEHUB_LIVE_DB:-kodehub}"
AUTH="root:${KODEHUB_ARANGO_PASSWORD:-kodehub}"
STATE="${KODEHUB_HOME:-$ROOT/.kode}/live-hub-before.json"

# One JSON object: {reachable, databases[], users[], projects[]}. A hub that is not there yet
# (no cluster, or no database before the first deployment) is an empty one.
snapshot() {
  ARANGO="$ARANGO" DB="$DB" AUTH="$AUTH" python3 - <<'PY'
import base64, json, os, urllib.request, urllib.error

base, db, auth = os.environ["ARANGO"], os.environ["DB"], os.environ["AUTH"]
headers = {"Authorization": "Basic " + base64.b64encode(auth.encode()).decode(),
           "content-type": "application/json"}

def call(path, body=None):
    req = urllib.request.Request(base + path, headers=headers,
                                 data=json.dumps(body).encode() if body is not None else None)
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.load(r)

out = {"reachable": False, "databases": [], "users": [], "projects": []}
try:
    out["databases"] = sorted(call("/_db/_system/_api/database")["result"])
    out["reachable"] = True
except (urllib.error.URLError, OSError):
    print(json.dumps(out)); raise SystemExit(0)
if db in out["databases"]:
    for name in ("users", "projects"):
        try:
            out[name] = sorted(call("/_db/%s/_api/cursor" % db,
                                    {"query": "FOR d IN %s RETURN d._key" % name, "batchSize": 100000})["result"])
        except urllib.error.HTTPError as e:
            if e.code != 404:
                raise
print(json.dumps(out))
PY
}

case "${1:-}" in
  before)
    mkdir -p "$(dirname "$STATE")"
    snapshot > "$STATE"
    python3 -c '
import json,sys
s=json.load(open(sys.argv[1]))
print("live hub before the checks: %d user(s), %d project(s), %d database(s)%s" % (
    len(s["users"]), len(s["projects"]), len(s["databases"]), "" if s["reachable"] else " (no ArangoDB yet)"))
stale=sorted(d for d in s["databases"] if d.startswith(("kodehub_e2e_","lt_")))
if stale:
    sys.exit("live hub: test databases left by an earlier run: %s\n  drop them with `make sweep-test-dbs` (no test may be running), then run the checks again" % ", ".join(stale))' "$STATE"
    ;;
  after)
    [ -f "$STATE" ] || { echo "live hub: no list was taken before the checks (run \`scripts/check-live-hub.sh before\`)" >&2; exit 1; }
    NOW="$(snapshot)" python3 -c '
import json,os,sys
before=json.load(open(sys.argv[1])); now=json.loads(os.environ["NOW"])
if not now["reachable"]:
    sys.exit("live hub: its ArangoDB is not reachable after the checks")
bad=[]
for kind in ("users","projects"):
    added=sorted(set(now[kind])-set(before[kind]))
    if added: bad.append("%s added to the hub in use: %s" % (kind, ", ".join(added)))
    gone=sorted(set(before[kind])-set(now[kind]))
    if gone: bad.append("%s removed from the hub in use: %s" % (kind, ", ".join(gone)))
left=sorted(d for d in now["databases"] if d.startswith(("kodehub_e2e_","lt_")))
if left: bad.append("test databases left behind: %s (drop them with `make sweep-test-dbs`)" % ", ".join(left))
if bad:
    sys.exit("live hub changed during the checks:\n  " + "\n  ".join(bad))
print("live hub after the checks: the same %d user(s) and %d project(s); no test database left behind" % (
    len(now["users"]), len(now["projects"])))' "$STATE"
    ;;
  sweep)
    ARANGO="$ARANGO" AUTH="$AUTH" python3 - <<'PY'
import base64, json, os, urllib.request

base, auth = os.environ["ARANGO"], os.environ["AUTH"]
headers = {"Authorization": "Basic " + base64.b64encode(auth.encode()).decode()}

def call(path, method="GET"):
    req = urllib.request.Request(base + path, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)

# Only names with a test prefix; the hub's own database can never match.
stale = sorted(d for d in call("/_db/_system/_api/database")["result"]
               if d.startswith(("kodehub_e2e_", "lt_")))
for d in stale:
    call("/_db/_system/_api/database/" + d, "DELETE")
    print("dropped test database " + d)
print("live hub: %d test database(s) dropped" % len(stale))
PY
    ;;
  *) echo "usage: $0 before|after|sweep" >&2; exit 2 ;;
esac
