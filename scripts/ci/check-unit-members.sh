#!/usr/bin/env bash
# check-unit-members.sh — a member of an architectural unit is a dependency of that unit alone.
#
# A size-cap member split (ADR-127 · ADR-160) draws one architectural unit in
# several workspace members: the operator crate re-exports each member's public
# items at their historical paths, and every other crate reaches them through
# the operator crate. Layering (check-layering.sh) admits any lateral or
# downward edge, so it cannot tell a member from an ordinary crate of its
# layer; this ratchet can. A manifest whose crate is not an allowed dependent
# of a member and that names that member fails.
#
# Usage: bash scripts/ci/check-unit-members.sh [repo-root]
# Exit:  0 green · 1 a crate names a member it may not · 2 the table names a
#        member that is not a crate (an empty table checks nothing).
set -uo pipefail
ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
cd "$ROOT" || exit 2

# member|the crates that may name it
MEMBERS=(
  "nika-runtime-laws|nika-runtime nika-runtime-guard"
  "nika-runtime-guard|nika-runtime"
)

manifests="$(find . -name Cargo.toml -not -path '*/target/*' -not -path '*/node_modules/*' -not -path './Cargo.toml' | sort)"
if [ -z "$manifests" ]; then
  echo "FAIL  no member manifest found under $ROOT"
  exit 2
fi

fail=0
for row in "${MEMBERS[@]}"; do
  member="${row%%|*}"
  allowed=" ${row#*|} "
  if [ ! -f "crates/$member/Cargo.toml" ]; then
    echo "FAIL  the table names $member, which is not a crate of this workspace"
    exit 2
  fi
  while IFS= read -r manifest; do
    crate="$(sed -n 's/^name[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$manifest" | head -1)"
    [ "$crate" = "$member" ] && continue
    if grep -Eq "^[[:space:]]*${member}[[:space:]]*[=.]|^\[[^]]*dependencies\.${member}\]" "$manifest"; then
      case "$allowed" in
        *" $crate "*) ;;
        *)
          echo "FAIL  $manifest ($crate) names $member, a member of the runtime unit only${allowed% } may name"
          fail=1
          ;;
      esac
    fi
  done <<<"$manifests"
done

if [ "$fail" -eq 0 ]; then
  echo "OK  every member of the runtime unit is named only by its allowed dependents"
fi
exit "$fail"
