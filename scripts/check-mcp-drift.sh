#!/usr/bin/env bash
# Fails when the tool list of the CLI's local MCP endpoint and the tool list of the gateway's
# MCP service differ, or when either differs from the recorded contract (build spec C-29).
#
# The two servers must have identical tool signatures: the same tool names, parameters and
# results. `kodehub mcp-tools` prints what the CLI's endpoint serves and
# `kodehub-server --print-mcp-tools` what the gateway's service serves. Both are compared
# with each other and with docs/mcp-contract.json, the contract as last agreed, so a change
# to any tool's name, parameters or result shows up as a change to that file in review.
#
# Usage: scripts/check-mcp-drift.sh                  compare the two binaries and the contract
#        scripts/check-mcp-drift.sh --update         rewrite the contract from the binaries
#                                                    (only when the two agree)
#        scripts/check-mcp-drift.sh CLI.json GW.json [CONTRACT.json]
#                                                    compare the given lists (the check's own test)
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
contract="$repo/docs/mcp-contract.json"
update=0
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
if [ "${1:-}" = "--update" ]; then
  update=1
  shift
fi
if [ $# -ge 2 ]; then
  cli="$1"
  gateway="$2"
  contract="${3:-}"
else
  bin="${KODEHUB_BIN_DIR:-$repo/target/debug}"
  for b in kodehub kodehub-server; do
    if [ ! -x "$bin/$b" ]; then
      echo "check-mcp-drift: $bin/$b is missing (run: cargo build --bins)" >&2
      exit 2
    fi
  done
  cli="$tmp/cli.json"
  gateway="$tmp/gateway.json"
  "$bin/kodehub" mcp-tools >"$cli"
  "$bin/kodehub-server" --print-mcp-tools >"$gateway"
fi
python3 - "$cli" "$gateway" "$contract" "$update" <<'PY'
import json, sys

cli_path, gw_path, contract_path, update = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4] == "1"
WORKFLOW = ["intro", "next_work", "claim", "declare_intent", "lock", "checkout",
            "submit_change", "report_test_results"]

def load(path):
    with open(path) as f:
        tools = json.load(f)
    return {t["name"]: {"parameters": t.get("inputSchema"), "result": t.get("outputSchema"),
                        "description": t.get("description")} for t in tools}

def diff(a_name, a, b_name, b, what=("parameters", "result")):
    out = []
    for n in sorted(set(a) - set(b)):
        out.append("tool `%s` is in %s but not in %s" % (n, a_name, b_name))
    for n in sorted(set(b) - set(a)):
        out.append("tool `%s` is in %s but not in %s" % (n, b_name, a_name))
    for n in sorted(set(a) & set(b)):
        for k in what:
            if a[n][k] != b[n][k]:
                out.append("tool `%s`: %s differ between %s and %s" % (n, k, a_name, b_name))
    return out

cli, gw = load(cli_path), load(gw_path)
problems = diff("the CLI's endpoint", cli, "the gateway's MCP service", gw,
                ("parameters", "result", "description"))
for n in WORKFLOW:
    for name, tools in (("the CLI's endpoint", cli), ("the gateway's MCP service", gw)):
        if n not in tools:
            problems.append("workflow tool `%s` is missing from %s" % (n, name))
        elif tools[n]["result"] is None:
            problems.append("workflow tool `%s` declares no result in %s" % (n, name))
if update:
    if problems:
        print("check-mcp-drift: not updating the contract while the two lists differ:")
        for p in problems:
            print("  " + p)
        sys.exit(1)
    with open(cli_path) as f:
        tools = json.load(f)
    with open(contract_path, "w") as f:
        json.dump([{"name": t["name"], "inputSchema": t.get("inputSchema"),
                    **({"outputSchema": t["outputSchema"]} if "outputSchema" in t else {})}
                   for t in tools], f, indent=2, sort_keys=True)
        f.write("\n")
    print("check-mcp-drift: contract written (%d tools)" % len(tools))
    sys.exit(0)
if contract_path:
    try:
        recorded = load(contract_path)
    except FileNotFoundError:
        problems.append("the contract %s is missing (run scripts/check-mcp-drift.sh --update)" % contract_path)
        recorded = None
    if recorded is not None:
        problems += diff("the CLI's endpoint", cli, "the recorded contract", recorded)
        problems += diff("the gateway's MCP service", gw, "the recorded contract", recorded)
if problems:
    print("check-mcp-drift: the MCP tool lists have drifted (build spec C-29):")
    seen = set()
    for p in problems:
        if p not in seen:
            print("  " + p)
            seen.add(p)
    print("If the change is intended on both servers, run scripts/check-mcp-drift.sh --update and commit docs/mcp-contract.json.")
    sys.exit(1)
print("check-mcp-drift: ok (%d tools, identical on the CLI's endpoint and the gateway's MCP service)" % len(cli))
PY
