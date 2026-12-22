#!/usr/bin/env bash
# COVERS: scripts/ci/check-unit-members.sh scripts/hygiene/check-unit-members.sh
#
# Mutation proof for the unit-member ratchet: a crate outside the table that
# names a member is red, the allowed dependents are green, and a table that
# names a crate the workspace lacks is red, because nothing to check is not
# nothing to fix.
set -uo pipefail
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR GIT_NAMESPACE \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_PREFIX
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
CHECK="$ROOT/scripts/ci/check-unit-members.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
fails=0

crate() { # <workspace> <name> [dependency lines…]
  local ws="$1" name="$2"
  shift 2
  mkdir -p "$ws/crates/$name"
  {
    printf '[package]\nname = "%s"\nversion = "0.0.0"\n\n[dependencies]\n' "$name"
    for dep in "$@"; do printf '%s\n' "$dep"; done
  } >"$ws/crates/$name/Cargo.toml"
}

expect() { # <label> <want exit> <workspace>
  local label="$1" want="$2" ws="$3" got
  bash "$CHECK" "$ws" >/dev/null 2>&1
  got=$?
  if [ "$got" -eq "$want" ]; then
    echo "  ok   $label"
  else
    echo "  FAIL $label (exit $got, want $want)" >&2
    fails=$((fails + 1))
  fi
}

base() { # <workspace>: the unit as it stands
  local ws="$1"
  printf '[workspace]\nmembers = ["crates/*"]\n' >"$ws/Cargo.toml"
  crate "$ws" nika-runtime-laws
  crate "$ws" nika-runtime-guard 'nika-runtime-laws = { path = "../nika-runtime-laws" }'
  crate "$ws" nika-runtime 'nika-runtime-laws = { path = "../nika-runtime-laws" }' \
    'nika-runtime-guard = { path = "../nika-runtime-guard" }'
  crate "$ws" nika-cli-guard 'nika-runtime = { path = "../nika-runtime" }'
  crate "$ws" nika-cli 'nika-runtime = { path = "../nika-runtime" }' \
    'nika-cli-guard = { path = "../nika-cli-guard" }'
}

ws="$WORK/allowed"
mkdir -p "$ws"
base "$ws"
expect "each unit and its members name each other as allowed" 0 "$ws"

ws="$WORK/cli-guard"
mkdir -p "$ws"
base "$ws"
crate "$ws" nika-mcp 'nika-cli-guard = { path = "../nika-cli-guard" }'
expect "a crate other than the CLI that names its guard is refused" 1 "$ws"

ws="$WORK/other"
mkdir -p "$ws"
base "$ws"
crate "$ws" nika-cli 'nika-runtime = { path = "../nika-runtime" }' \
  'nika-runtime-guard = { path = "../nika-runtime-guard" }'
expect "another crate that names a member is refused" 1 "$ws"

ws="$WORK/dev"
mkdir -p "$ws"
base "$ws"
printf '\n[dev-dependencies]\nnika-runtime-laws.workspace = true\n' >>"$ws/crates/nika-cli/Cargo.toml"
expect "a dev-dependency on a member is refused too" 1 "$ws"

ws="$WORK/renamed"
mkdir -p "$ws"
base "$ws"
crate "$ws" nika-cli 'nika-runtime = { path = "../nika-runtime" }' \
  'guard = { package = "nika-runtime-guard", path = "../nika-runtime-guard" }'
expect "a renamed dependency on a member is refused" 1 "$ws"

ws="$WORK/quoted"
mkdir -p "$ws"
base "$ws"
crate "$ws" nika-cli 'nika-runtime = { path = "../nika-runtime" }' \
  '"nika-runtime-laws" = { path = "../nika-runtime-laws" }'
expect "a quoted key naming a member is refused" 1 "$ws"

ws="$WORK/root"
mkdir -p "$ws"
base "$ws"
printf '\n[workspace.dependencies]\nguard = { package = "nika-runtime-guard", path = "crates/nika-runtime-guard" }\n' >>"$ws/Cargo.toml"
expect "a workspace dependency on a member, renamed, is refused" 1 "$ws"

ws="$WORK/root-table"
mkdir -p "$ws"
base "$ws"
printf '\n[workspace.dependencies.guard]\npackage = "nika-runtime-guard"\npath = "crates/nika-runtime-guard"\n' >>"$ws/Cargo.toml"
expect "a workspace dependency table on a member, renamed, is refused" 1 "$ws"

ws="$WORK/root-single"
mkdir -p "$ws"
base "$ws"
printf "\n[workspace.dependencies]\nguard = { package = 'nika-runtime-guard', path = 'crates/nika-runtime-guard' }\n" >>"$ws/Cargo.toml"
expect "a single-quoted workspace rename of a member is refused" 1 "$ws"

ws="$WORK/bin-name"
mkdir -p "$ws"
base "$ws"
mkdir -p "$ws/crates/nika-tool"
printf '[[bin]]\nname = "nika-runtime"\npath = "src/main.rs"\n\n[package]\nname = "nika-tool"\n\n[dependencies]\nnika-runtime-guard = { path = "../nika-runtime-guard" }\n' >"$ws/crates/nika-tool/Cargo.toml"
expect "a crate is named by its [package], never by a [[bin]]" 1 "$ws"

ws="$WORK/missing"
mkdir -p "$ws"
base "$ws"
rm -rf "$ws/crates/nika-runtime-guard"
expect "a table naming a crate the workspace lacks is refused" 2 "$ws"

expect "the live tree is green" 0 "$ROOT"

if [ "$fails" -eq 0 ]; then
  exit 0
fi
exit 2
