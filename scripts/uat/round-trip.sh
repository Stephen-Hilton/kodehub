#!/bin/bash
# C-8 on a project: check everything out through the CLI, submit with no edits, and show
# that the graph is exactly as it was.
#
#   scripts/uat/round-trip.sh <work item key> <node to lock>...
#
# Run inside the wrapped agent: `kodehub agent start --dir <empty dir> -- scripts/uat/round-trip.sh ...`
# (the wrapper puts its own `kodehub` first on the PATH). Writes what each step answered
# (intro, claim, lock, checkout, submit) into <working directory>.out, beside the checked-out
# files and not among them, and exits 0 only when the submit reports nothing changed.
set -euo pipefail
K="${KODEHUB_BIN:-kodehub}"
ITEM="$1"; shift
NODES=$(printf '"%s",' "$@"); NODES="[${NODES%,}]"
OUT="$(pwd).out"; mkdir -p "$OUT"
"$K" tool intro '{}' > "$OUT/intro.json"
"$K" tool claim "{\"work_item\": \"$ITEM\"}" > "$OUT/claim.json"
"$K" tool lock "{\"nodes\": $NODES}" > "$OUT/lock.json"
"$K" --json checkout > "$OUT/checkout.json"
"$K" --json submit --work-item "$ITEM" --partial > "$OUT/submit.json"
OUT="$OUT" python3 - <<'PY'
import json, os
out = os.environ["OUT"]
c = json.load(open(out + "/checkout.json")); s = json.load(open(out + "/submit.json"))
files = c.get("files", c.get("written", []))
print("checked out:", len(files) if isinstance(files, list) else files, "files")
print("submit:", {k: (len(v) if isinstance(v, list) else v) for k, v in s.items()})
raise SystemExit(0 if not s.get("changed") and not s.get("questions") else 1)
PY
