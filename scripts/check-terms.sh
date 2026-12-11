#!/usr/bin/env bash
# Fails when a retired term comes back (build spec, "How to use this document" 4.1; B5).
#
# The data model moved on: a project's snapshot is a *release* (collection `releases`, edge
# `has_release`), a code change is a work item's *proposal*, a node's version in a release is
# decided by the release's tree. The old words must not reappear in code, prompts, UI text,
# scripts or current docs:
#
#   1. the old name of the releases collection and its spellings
#   2. the old word for a work item's proposal
#   3. validity intervals on versions (valid-from / valid-to fields)
#   4. release membership by `supports` edges
#
# Usage: scripts/check-terms.sh [DIR]
#   no argument: checks the repository's own files (tracked and untracked, not ignored),
#                minus the allow-list below.
#   DIR:         checks every file under DIR, no allow-list (used by the check's own test).
set -euo pipefail

# Patterns are assembled from pieces so that this file never contains a term it forbids.
P="project"; V="version"; C="change"; S="set"; VA="valid"; SU="supports"
PATTERNS=(
  "${P}[_ -]?${V}s?"
  "${C}[_-]?${S}s?"
  "\\b${VA}_?(from|to)\\b|\\bvalidity[_ -]intervals?\\b"
  "(@@|[\"'\`])${SU}([\"'\`]|\\b)|\\b${SU}[ _]edges?\\b|\\b(IN|INTO)[[:space:]]+${SU}\\b|\\b(OUTBOUND|INBOUND|ANY)[[:space:]]+[^[:space:]]+[[:space:]]+${SU}\\b"
)
NAMES=(
  "the old name of the releases collection (use: release, releases, has_release)"
  "the old word for a work item's proposal (use: proposal)"
  "validity intervals on versions (a release's tree decides membership)"
  "release membership by ${SU} edges (a release's tree decides membership)"
)

# Files that may name the old terms: history, the governing specs that describe the change,
# and project instructions this build does not edit. Everything else is checked.
ALLOW=(
  "docs/decisions.md"                 # the decision log records what was renamed
  "docs/0[0-9]-*"                     # the v0.05 / v0.1 design documents (historical)
  "docs/10-*"                         # the ontology step plan (historical)
  "docs/11-build-spec-audit-and-plan.md"  # the audit that lists the old terms to remove
  "docs/Kodehub *"                    # the governing specs (they describe the rename)
  "docs/Claude Code prompt*"          # the prompt the releases model came from
  "docs/reviews/*"                    # past reviews
  "docs/STATUS.md"                    # status history of earlier milestones
  "CLAUDE.md"                         # project instructions: changed by the owner only (D-081)
  "scripts/check-terms.sh"            # this check names what it looks for
  "Cargo.lock" "app/package-lock.json" "app/src-tauri/gen/*"   # generated
)

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
list="$(mktemp)"; trap 'rm -f "$list"' EXIT

if [ $# -ge 1 ]; then
  base="$1"
  (cd "$base" && find . -type f -print0) > "$list"
else
  base="$root"
  allowed() {
    local f="$1" a
    for a in "${ALLOW[@]}"; do
      # shellcheck disable=SC2254
      case "$f" in $a) return 0 ;; esac
    done
    return 1
  }
  (cd "$base" && git ls-files -z --cached --others --exclude-standard) |
    while IFS= read -r -d '' f; do
      [ -f "$base/$f" ] || continue
      allowed "$f" || printf '%s\0' "$f"
    done > "$list"
fi

fail=0
for i in "${!PATTERNS[@]}"; do
  hits="$(cd "$base" && xargs -0 grep -nIiE -- "${PATTERNS[$i]}" < "$list" 2>/dev/null || true)"
  if [ -n "$hits" ]; then
    fail=1
    echo "check-terms: found ${NAMES[$i]}:" >&2
    echo "$hits" | cut -c1-220 | head -40 >&2
  fi
done
if [ "$fail" -ne 0 ]; then
  echo "check-terms: FAILED (see docs/decisions.md D-081 for the terms and the allow-list)" >&2
  exit 1
fi
echo "check-terms: ok"
