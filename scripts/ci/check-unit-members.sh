#!/usr/bin/env bash
# check-unit-members.sh — a member of an architectural unit is a dependency of that unit alone.
#
# A size-cap member split (ADR-127 · ADR-160 · ADR-162) draws one architectural unit in
# several workspace members: the operator crate re-exports each member's public
# items at their historical paths, and every other crate reaches them through
# the operator crate. Layering (check-layering.sh) admits any lateral or
# downward edge, so it cannot tell a member from an ordinary crate of its
# layer; this ratchet can.
#
# - A manifest whose `[package]` is not an allowed dependent of a member (nor
#   the member itself) may not name the member on any line that is not a
#   comment, as a dependency key, a quoted key or a renamed `package =`.
# - The workspace root may list a member as a workspace member and give its
#   layer, but may not declare it in `[workspace.dependencies]` under any name.
#
# Usage: bash scripts/ci/check-unit-members.sh [repo-root]
# Exit:  0 green · 1 a manifest names a member it may not · 2 the table names a
#        member that is not a crate (an empty table checks nothing).
set -uo pipefail
ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
cd "$ROOT" || exit 2

# member|the crates that may name it
MEMBERS=(
  "nika-runtime-laws|nika-runtime nika-runtime-guard"
  "nika-runtime-guard|nika-runtime"
  "nika-cli-guard|nika-cli"
)

# The name a manifest's `[package]` section gives, never a `[[bin]]` or another table's.
package_name() {
  awk '
    /^[[:space:]]*\[/ { in_package = ($0 ~ /^[[:space:]]*\[package\][[:space:]]*$/); next }
    in_package && /^[[:space:]]*name[[:space:]]*=/ {
      sub(/^[^"]*"/, ""); sub(/".*$/, ""); print; exit
    }
  ' "$1"
}

# Lines of a manifest that name `member` as a whole word, comments left out.
names_member() {
  grep -v -E '^[[:space:]]*#' "$1" | grep -E "(^|[^A-Za-z0-9_-])$2([^A-Za-z0-9_-]|$)"
}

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
    crate="$(package_name "$manifest")"
    [ "$crate" = "$member" ] && continue
    case "$allowed" in *" $crate "*) continue ;; esac
    if names_member "$manifest" "$member" >/dev/null; then
      echo "FAIL  $manifest (${crate:-no [package]}) names $member, a unit member only${allowed% } may name"
      fail=1
    fi
  done <<<"$manifests"
  # The root may list the member and give its layer; a workspace dependency on it, under its
  # own name or renamed, would let any crate name it without naming it.
  if [ -f Cargo.toml ] && awk -v m="$member" -v q="'" '
    /^[[:space:]]*#/ { next }
    /^[[:space:]]*\[/ {
      in_deps = ($0 ~ /^[[:space:]]*\[workspace\.dependencies[].]/)
      if (in_deps && index($0, "dependencies." m "]")) { found = 1 }
      next
    }
    in_deps && (index($0, "\"" m "\"") || index($0, q m q) || $0 ~ "^[[:space:]]*" m "[[:space:]]*[=.]") { found = 1 }
    END { exit !found }
  ' Cargo.toml; then
    echo "FAIL  ./Cargo.toml declares $member in [workspace.dependencies]; only${allowed% } may name it"
    fail=1
  fi
done

if [ "$fail" -eq 0 ]; then
  echo "OK  every unit member of the table is named only by its allowed dependents"
fi
exit "$fail"
