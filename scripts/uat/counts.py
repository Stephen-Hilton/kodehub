#!/usr/bin/env python3
"""Node and edge counts of one project, by type, read through the hub's API only.

    KODEHUB_URL=http://127.0.0.1:17878 KODEHUB_SESSION_FILE=.kode/uat/session \
        scripts/uat/counts.py <project id> [--json]

Every node type and edge type of the ontology (GET /api/ontology) is listed with
GET /api/nodes/<type>; a type the API does not list for a project, or that holds nothing in
it, is left out. Code nodes are also counted by kind and language, and the release is printed
with its label, state and root hash. The session token is read from a file and never printed.
"""
import collections
import json
import os
import sys
import urllib.error
import urllib.request

URL = os.environ.get("KODEHUB_URL", "http://127.0.0.1:17878").rstrip("/")
TOKEN = open(os.environ["KODEHUB_SESSION_FILE"]).read().strip()
PROJECT = sys.argv[1]


def get(path):
    req = urllib.request.Request(URL + path, headers={
        "Authorization": "Bearer " + TOKEN, "x-kodehub-project": PROJECT})
    try:
        with urllib.request.urlopen(req, timeout=300) as r:
            return json.load(r)
    except urllib.error.HTTPError:
        return None


def main():
    ontology = get("/api/ontology")
    out = {"project": PROJECT, "nodes": {}, "edges": {}}
    for t in ontology["node_types"]:
        name = t["collection"]
        rows = get("/api/nodes/%s?limit=10000000" % name)
        if isinstance(rows, list) and rows:
            out["nodes"][name] = len(rows)
            if name in ("code", "tests"):
                kinds = collections.Counter(
                    "%s %s" % (r.get("language", "?"), r.get("kind", "?")) for r in rows)
                out[name + "_by_language_and_kind"] = dict(sorted(kinds.items()))
    for t in ontology["edge_types"]:
        name = t.get("collection") or t["name"]
        rows = get("/api/nodes/%s?limit=10000000" % name)
        if isinstance(rows, list) and rows:
            out["edges"][name] = len(rows)
    out["releases"] = [
        {k: r.get(k) for k in ("label", "state", "current", "root_hash", "tree_rev")}
        for r in get("/api/releases") or []]
    out["orphans"] = get("/api/orphans")
    out["invariants"] = get("/api/invariants")
    if "--json" in sys.argv:
        print(json.dumps(out, indent=2, sort_keys=True))
        return
    for part in ("nodes", "edges"):
        print(part)
        for name, n in sorted(out[part].items(), key=lambda kv: -kv[1]):
            print("  %-22s %6d" % (name, n))
        print("  %-22s %6d" % ("total", sum(out[part].values())))
    for key in ("code_by_language_and_kind", "tests_by_language_and_kind"):
        if key in out:
            print(key.replace("_", " "))
            for name, n in out[key].items():
                print("  %-22s %6d" % (name, n))
    print("releases", json.dumps(out["releases"]))
    print("orphans", json.dumps(out["orphans"])[:300])
    print("invariants", json.dumps(out["invariants"]))


main()
