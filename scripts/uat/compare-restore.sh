#!/bin/bash
# Proof that a restored hub holds the same KodeHub project as the hub the backup was taken
# from: the same account signs in to both, and node counts by type, edge counts by type, the
# release (label, state, root hash, tree revision), orphans and invariants are compared.
#
#   scripts/uat/compare-restore.sh <live hub URL> <restored hub URL>
#
# The account is the one in .kode/uat/credentials (it is in the backup, with its password
# hash). Exits 0 only when everything is identical.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"; D="$ROOT/.kode/uat"; P="$(cat "$D/project")"
LIVE="$1"; RESTORED="$2"
D="$D" RESTORED="$RESTORED" python3 - <<'PY'
import json, os, urllib.request
D, H = os.environ["D"], os.environ["RESTORED"]
kv = dict(l.strip().split("=", 1) for l in open(D + "/credentials"))
req = urllib.request.Request(H + "/api/auth/login", method="POST", headers={"content-type": "application/json"},
                             data=json.dumps({"username": kv["username"], "password": kv["password"]}).encode())
token = json.load(urllib.request.urlopen(req))["token"]
fd = os.open(D + "/restored-session", os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
os.write(fd, token.encode()); os.close(fd)
PY
KODEHUB_URL="$LIVE" KODEHUB_SESSION_FILE="$D/session" "$ROOT/scripts/uat/counts.py" "$P" --json > "$D/counts-live.json"
KODEHUB_URL="$RESTORED" KODEHUB_SESSION_FILE="$D/restored-session" "$ROOT/scripts/uat/counts.py" "$P" --json > "$D/counts-restored.json"
rm -f "$D/restored-session"
python3 - "$D/counts-live.json" "$D/counts-restored.json" <<'PY'
import json, sys
a, b = (json.load(open(p)) for p in sys.argv[1:3])
same = a == b
print("nodes: %d in %d types; edges: %d in %d types; release %s root %s" % (
    sum(a["nodes"].values()), len(a["nodes"]), sum(a["edges"].values()), len(a["edges"]),
    a["releases"][0]["label"], a["releases"][0]["root_hash"][:16]))
for part in ("nodes", "edges"):
    for k in sorted(set(a[part]) | set(b[part])):
        if a[part].get(k) != b[part].get(k):
            print("  %s %s: live %s, restored %s" % (part, k, a[part].get(k), b[part].get(k)))
for k in ("releases", "orphans", "invariants", "code_by_language_and_kind", "tests_by_language_and_kind"):
    if a.get(k) != b.get(k):
        print("  %s differs" % k)
print("restored hub and live hub: %s" % ("identical" if same else "DIFFERENT"))
raise SystemExit(0 if same else 1)
PY
