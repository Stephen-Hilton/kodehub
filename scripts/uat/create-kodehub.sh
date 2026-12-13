#!/bin/bash
# Kodehub in Kodehub: create the project "KodeHub" in a running hub and fill it with this
# repository, through the hub's API and the CLI only (docs/12-uat-kodehub-in-kodehub.md).
#
#   scripts/uat/create-kodehub.sh            # the hub at http://127.0.0.1:17878
#   KODEHUB_URL=http://host:port scripts/uat/create-kodehub.sh
#
# What it does, in order:
#   1. the account `uat`: registered on the first run with a generated password, kept in
#      .kode/uat/credentials (mode 600; .kode is not in Git). Never printed.
#   2. the project "KodeHub", shared with the owner's account when KODEHUB_UAT_SHARE_WITH
#      names one (default: stephen), as admin
#   3. `hub_runs` = {testing: false, build_release: false, agent_roles: []} before anything
#      is queued: the hub's own agents take no work of this project, and the hub does not
#      build or test it, because it cannot build this workspace from the graph yet (D-153,
#      D-158). Tests are run in the repository and reported (scripts/uat/report-tests.py).
#      `test_cadence` with the component, container and context levels "off": the hub plans
#      no timer for a level nobody here would run (D-163); the daily project run stays
#   4. `kodehub import . --dry-run` → scripts/uat/mapping.py → `kodehub import . --mapping`
#   5. scripts/uat/populate.py: philosophy, requirements, use cases, decisions, later work,
#      documents
#   6. an agent user `uat-agent` with a token for this project only, kept in
#      .kode/uat/agent-token (mode 600), and a CLI home for it in .kode/uat/agent-cli;
#      an agent user `uat-review` for the project's own review agent (it reviews what
#      another session handed in, D-162), its token in .kode/uat/review-token and its CLI
#      home in .kode/uat/review-cli;
#      an agent user `uat-ci` that is a worker (it may report formal test results, O-7),
#      its token in .kode/uat/ci-token
#   7. (nothing: until D-163 the test schedules were paused here one by one. The cadence of
#      step 3 now turns the levels off, and the one daily project run that is always kept is
#      finished by a full report from the project's worker)
#   8. scripts/uat/counts.py
#
# The project id is written to .kode/uat/project. Run once per hub: a second run makes a
# second project (delete the first with DELETE /api/projects/<id> if that is not wanted).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
export KODEHUB_URL="${KODEHUB_URL:-http://127.0.0.1:17878}"
K="${KODEHUB_BIN:-$ROOT/target/debug/kodehub}"
D="$ROOT/.kode/uat"
SHARE="${KODEHUB_UAT_SHARE_WITH-stephen}"
mkdir -p "$D/import"; chmod 700 "$D"
export KODEHUB_SESSION_FILE="$D/session"

# 1 and 2: the account, its session, the project
D="$D" SHARE="$SHARE" python3 - <<'PY'
import json, os, secrets, urllib.error, urllib.request
H, D, share = os.environ["KODEHUB_URL"], os.environ["D"], os.environ["SHARE"]

def call(method, path, body=None, token=None, project=None):
    headers = {"content-type": "application/json"}
    if token: headers["Authorization"] = "Bearer " + token
    if project: headers["x-kodehub-project"] = project
    req = urllib.request.Request(H + path, method=method, headers=headers,
                                 data=json.dumps(body).encode() if body is not None else None)
    try:
        with urllib.request.urlopen(req, timeout=120) as r:
            return r.status, json.load(r)
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()[:300]

def keep(path, text):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    os.write(fd, text.encode()); os.close(fd)

cred = os.path.join(D, "credentials")
if not os.path.exists(cred):
    pw = secrets.token_urlsafe(18)
    keep(cred, "username=uat\npassword=%s\n" % pw)
    s, v = call("POST", "/api/auth/register", {
        "username": "uat", "password": pw, "display_name": "UAT (Kodehub in Kodehub)"})
    assert s == 200, ("register", s, v)
    print("account uat: registered")
kv = dict(l.strip().split("=", 1) for l in open(cred))
s, v = call("POST", "/api/auth/login", {"username": kv["username"], "password": kv["password"]})
assert s == 200, ("sign in", s, v)
token = v["token"]
keep(os.path.join(D, "session"), token)
print("account uat: signed in (system admin: %s)" % v["user"].get("is_admin"))

s, v = call("POST", "/api/projects", {
    "name": "KodeHub", "description": "Kodehub, built in Kodehub: this repository as a graph."}, token)
assert s == 200, ("project", s, v)
project = v["id"]
keep(os.path.join(D, "project"), project)
print("project KodeHub:", project)
# 3: before anything is queued
s, v = call("PUT", "/api/scopes/project:%s/settings/hub_runs" % project,
            {"value": {"testing": False, "build_release": False, "agent_roles": []}}, token, project)
assert s == 200, ("hub_runs", s, v)
print("hub_runs: testing false, build_release false, agent_roles []")
s, v = call("PUT", "/api/scopes/project:%s/settings/test_cadence" % project,
            {"value": {"code": "on_landing", "component_hours": "off", "container_hours": "off",
                       "context_hours": "off", "project_hours": 24}}, token, project)
assert s == 200, ("test_cadence", s, v)
print("test_cadence: component, container and context off; the project run daily")
if share:
    s, v = call("PUT", "/api/projects/%s/shares" % project,
                {"grantee": "user:" + share, "permission": "admin"}, token, project)
    print("shared with %s as admin: %s" % (share, "yes" if s == 200 else "no (%s %s)" % (s, v)))
PY
P="$(cat "$D/project")"

# 4: the repository, read here, mapped by scripts/uat/mapping.py, placed by the hub
export KODEHUB_HOME="$D/cli"
"$K" config set --hub "$KODEHUB_URL" --project "$P" > /dev/null
"$K" --json import . --dry-run > "$D/import/scan.json"
scripts/uat/mapping.py "$D/import/scan.json" > "$D/import/mapping.json"
KODEHUB_PASSWORD="$(grep '^password=' "$D/credentials" | cut -d= -f2-)" \
  "$K" --json import . --user uat --mapping "$D/import/mapping.json" > "$D/import/result.json"
python3 -c '
import json, sys
r = json.load(open(sys.argv[1])); a = r["applied"]
print("import %s: %s; %d units placed, %d of them whole files, %d components, %d contexts and containers" % (
    r["import"], r["state"], a["imported"] + a["opaque"], a["opaque"], len(a["components"]), len(a["nodes"])))' "$D/import/result.json"

# 5: what people decide. The README's two figures are SVG; a document takes PNG, so they
# are rendered first (skipped where the app's packages are not installed: populate.py then
# names the figure in words)
if [ -d app/node_modules/@playwright ]; then
  for f in architecture-local-hosted agent-connection; do
    node app/uat/svg-to-png.mjs "docs/img/$f.svg" "$D/img/$f.png"
  done
fi
scripts/uat/populate.py "$P"

# 6: the agent user, its token, its CLI home
D="$D" P="$P" python3 - <<'PY'
import json, os, urllib.error, urllib.request
H, D, P = os.environ["KODEHUB_URL"], os.environ["D"], os.environ["P"]
T = open(os.path.join(D, "session")).read().strip()

def call(method, path, body=None):
    req = urllib.request.Request(H + path, method=method, headers={
        "content-type": "application/json", "Authorization": "Bearer " + T, "x-kodehub-project": P},
        data=json.dumps(body).encode() if body is not None else None)
    with urllib.request.urlopen(req, timeout=120) as r:
        return json.load(r)

def agent_user(name, token_file, worker=False):
    find = lambda: [a for a in call("GET", "/api/agent-users") if a.get("key", "").endswith("-" + name)]
    if not find():
        call("POST", "/api/agent-users", {"name": name})
    agent = find()[0]["key"]
    if worker:
        call("PUT", "/api/agent-users/%s/worker" % agent, {"worker": True})
    made = call("POST", "/api/tokens", {"agent": agent, "name": "uat " + P, "permission": "write", "projects": [P]})
    fd = os.open(os.path.join(D, token_file), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    os.write(fd, made["token"].encode()); os.close(fd)
    print("agent user %s%s: token %s… for %s only" % (agent, " (worker)" if worker else "", made["record"]["prefix"], P))

agent_user("uat-agent", "agent-token")
agent_user("uat-review", "review-token")
agent_user("uat-ci", "ci-token", worker=True)

PY
KODEHUB_HOME="$D/agent-cli" "$K" config set --hub "$KODEHUB_URL" --project "$P" --token-stdin < "$D/agent-token" > /dev/null
KODEHUB_HOME="$D/review-cli" "$K" config set --hub "$KODEHUB_URL" --project "$P" --token-stdin < "$D/review-token" > /dev/null

# 8
scripts/uat/counts.py "$P"
