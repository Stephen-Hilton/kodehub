#!/usr/bin/env python3
"""Report the tests of this repository, run here with cargo, to the KodeHub project as
formal results from outside (build spec O-7: a customer's CI).

    cargo test --workspace --lib --bins        > unit.log 2>&1
    cargo test --workspace --no-fail-fast --test '*' > integration.log 2>&1
    KODEHUB_URL=http://127.0.0.1:17878 KODEHUB_TOKEN_FILE=.kode/uat/ci-token \
        scripts/uat/report-tests.py <project id> unit.log integration.log

The hub cannot build this workspace from its graph yet (D-153), so the tests run where the
code was imported from. Each `test <path> ... ok|FAILED` line of cargo's output is matched to
the test node of the same name: cargo prints the path inside one test program, and the
graph's name has the package and the program in front (`kodehub_cli::import::tests::x`,
`kodehub_server::tests::s9_git::x`). The hub records a result against the version and
closure hash the test has in the open release, and refuses a name it does not have. A test
cargo did not run (ignored, or not in the logs) is not reported. Nothing is made up: a
FAILED line is reported as failed.

With `--work-item <key>` the results are for a change that is still a proposal: the tests
were run here with that change applied, and the hub records them against the versions the
change proposes (a test the change adds included). That is what lets the change pass the
acceptance gate in a project whose tests the hub does not run (`hub_runs.testing` false,
D-162): the gate needs a formal pass of every test the change affects.

    scripts/uat/report-tests.py <project id> --work-item wi-… unit.log

The token is a worker's (an agent user marked as a worker); it is read from a file and
never printed.
"""
import collections
import json
import os
import platform
import re
import sys
import urllib.error
import urllib.request

URL = os.environ.get("KODEHUB_URL", "http://127.0.0.1:17878").rstrip("/")
TOKEN = open(os.environ["KODEHUB_TOKEN_FILE"]).read().strip()
ARGS = sys.argv[1:]
WORK_ITEM = None
if "--work-item" in ARGS:
    i = ARGS.index("--work-item")
    WORK_ITEM = ARGS[i + 1]
    del ARGS[i:i + 2]
PROJECT = ARGS[0]
LOGS = ARGS[1:]
RUNNING = re.compile(r"^\s*Running (unittests )?(\S+) \(target/\S*/deps/([A-Za-z0-9_]+)-[0-9a-f]+\)")
TEST = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)")


def call(method, path, body=None):
    req = urllib.request.Request(URL + path, method=method, headers={
        "content-type": "application/json", "Authorization": "Bearer " + TOKEN,
        "x-kodehub-project": PROJECT},
        data=json.dumps(body).encode() if body is not None else None)
    try:
        with urllib.request.urlopen(req, timeout=600) as r:
            return r.status, json.load(r)
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()[:500]


def programs():
    """Every test program of the logs: (source path, program name, {test path: status})."""
    out = []
    for log in LOGS:
        current = None
        for line in open(log, errors="replace"):
            m = RUNNING.match(line)
            if m:
                current = (m.group(2), m.group(3), {})
                out.append(current)
                continue
            m = TEST.match(line)
            if m and current is not None and m.group(2) != "ignored":
                current[2][m.group(1)] = "pass" if m.group(2) == "ok" else "fail"
    return [p for p in out if p[2]]


def prefixes(source, program, packages):
    """The names a test program's tests can have in front, most likely first."""
    if source.startswith("tests/"):
        stem = source[len("tests/"):-len(".rs")].replace("/", "::")
        return ["%s::tests::%s" % (p, stem) for p in packages]
    if source.startswith("src/bin/"):
        stem = source[len("src/bin/"):-len(".rs")].replace("-", "_")
        return ["%s::bin::%s" % (p, stem) for p in packages]
    # src/lib.rs or src/main.rs: the program is named after the package or its binary
    first = [p for p in packages if p == program]
    return first + [p for p in packages if p != program]


def main():
    status, tests = call("GET", "/api/nodes/tests?limit=10000000")
    assert status == 200, tests
    names = {t["display_name"] for t in tests}
    if WORK_ITEM:
        # the tests the change adds have no node yet: their names are in the proposal
        status, p = call("GET", "/api/work-items/%s/proposal" % WORK_ITEM)
        assert status == 200, p
        names |= {v["display_name"] for v in (p.get("proposals") or {}).values()
                  if v.get("kind") == "test" and v.get("display_name")}
    packages = sorted({n.split("::")[0] for n in names})
    results, unmatched, seen = [], [], set()
    for source, program, found in programs():
        # the package whose names fit the most tests of this program
        best = max(prefixes(source, program, packages),
                   key=lambda pre: sum(1 for t in found if "%s::%s" % (pre, t) in names),
                   default=None)
        for path, outcome in sorted(found.items()):
            name = "%s::%s" % (best, path)
            if best is None or name not in names:
                unmatched.append("%s %s" % (source, path))
            elif name not in seen:
                seen.add(name)
                results.append({"test": name, "status": outcome,
                                "output": "cargo test, %s (%s): %s" % (source, program, outcome)})
    os_name = {"Darwin": "macos", "Linux": "linux", "Windows": "windows"}[platform.system()]
    recorded, refused, finished = 0, [], []
    for i in range(0, len(results), 1000):
        body = {"platform": os_name, "results": results[i:i + 1000]}
        if WORK_ITEM:
            body["work_item"] = WORK_ITEM
        status, v = call("POST", "/api/test-results", body)
        assert status == 200, (status, v)
        finished += v.get("finished_runs") or []
        recorded += v["recorded"] if isinstance(v["recorded"], int) else len(v["recorded"])
        refused += v.get("refused", [])
    tally = collections.Counter(r["status"] for r in results)
    print("tests in the project%s: %d" % (" and in the change" if WORK_ITEM else "", len(names)))
    print("run by cargo and matched to a test node: %d (%d pass, %d fail)" % (
        len(results), tally["pass"], tally["fail"]))
    print("recorded by the hub as formal results from %s: %d; refused: %d" % (os_name, recorded, len(refused)))
    if WORK_ITEM:
        print("recorded for the change of work item %s (its proposed versions)" % WORK_ITEM)
    if finished:
        print("scheduled project runs that waited for a worker and are finished by this report: %s" % ", ".join(map(str, finished)))
    for r in refused[:10]:
        print("  refused:", json.dumps(r)[:200])
    print("run by cargo with no test node of that name: %d" % len(unmatched))
    for u in unmatched[:10]:
        print("  no node:", u)
    print("test nodes cargo did not run: %d" % len(names - seen))
    for n in sorted(names - seen)[:10]:
        print("  not run:", n)


main()
