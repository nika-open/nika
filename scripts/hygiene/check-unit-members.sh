#!/usr/bin/env bash
# Vector 53: a member of the runtime unit (nika-runtime-laws, nika-runtime-guard)
# is a dependency of the runtime alone, and nika-cli-guard of nika-cli alone;
# every other crate reaches their items through the operator crate's
# re-exports. The logic lives in
# scripts/ci/check-unit-members.sh; this wrapper gives the hygiene dashboard
# its summary line.
#
# Exit: 0 green · 2 red.
set -uo pipefail
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT" || exit 2
OUTPUT=$(bash scripts/ci/check-unit-members.sh 2>&1)
STATUS=$?
if [ "$STATUS" -eq 0 ]; then
  echo "$OUTPUT" | tail -1
  exit 0
fi
echo "$OUTPUT" | head -3
exit 2
