#!/usr/bin/env bash
# test-estate-gate.sh — the estate gate refuses a staged manifest in an
# authored commit, and lets through release prep, a merge bringing the
# merged-in branch's copy, and the repair that restores the fork point's.
#
#   1. a staged copy unlike HEAD's and the fork point's: refused (exit 1)
#   2. the same with NIKA_ESTATE_WRITE=1: passes (exit 0)
#   3. a merge in progress, staged equal to MERGE_HEAD's copy: passes
#   4. a merge in progress, staged unlike MERGE_HEAD's copy: refused
#   5. the fork point's copy restored over a branch that carries one: passes
#   6. nothing staged: passes
#   7. a linked worktree staging a copy of its own: refused
#
# Run directly: bash scripts/hooks/test-estate-gate.sh (CI: estate.yml).
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GATE="$HERE/estate-gate.sh"
REFUSAL='an authored pull request never carries it'
# Only this repository's own state decides: no global or system git config,
# no inherited GIT_DIR or index, a fixed identity.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR NIKA_ESTATE_WRITE
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t

fail=0
gate() { # <name> <want: refused|passes> <dir> [env...]
  local name=$1 want=$2 dir=$3 out rc
  shift 3
  out="$(cd "$dir" && env "$@" bash "$GATE" 2>&1)"
  rc=$?
  case "$want:$rc" in
    refused:1 | passes:0) ;;
    *)
      printf 'FAIL %s: exit %s, want %s\n%s\n' "$name" "$rc" "$want" "$out"
      fail=1
      return
      ;;
  esac
  if [ "$want" = refused ] && [[ $out != *"$REFUSAL"* ]]; then
    printf 'FAIL %s: refused without naming the rule\n%s\n' "$name" "$out"
    fail=1
    return
  fi
  printf 'ok   %s\n' "$name"
}
manifest() { printf 'estate_schema: 2\nrows: %s\n' "$2" >"$1/estate.yaml"; }

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
repo="$tmp/repo"
git init -q -b main "$repo"
mkdir -p "$repo/scripts"
printf 'import sys\nsys.exit(0)\n' >"$repo/scripts/estate.py"
manifest "$repo" base
git -C "$repo" add -A
git -C "$repo" commit -q -m base
git -C "$repo" update-ref refs/remotes/origin/main HEAD
git -C "$repo" checkout -q -b other
manifest "$repo" other
git -C "$repo" commit -q -am other
git -C "$repo" checkout -q -b feature main
manifest "$repo" carried
git -C "$repo" commit -q -am "a pull request that carries the manifest"

manifest "$repo" authored
git -C "$repo" add estate.yaml
gate "staged in an authored commit" refused "$repo"
gate "staged in release prep" passes "$repo" NIKA_ESTATE_WRITE=1

git -C "$repo" show other:estate.yaml >"$repo/estate.yaml"
git -C "$repo" add estate.yaml
git -C "$repo" rev-parse other >"$repo/.git/MERGE_HEAD"
gate "a merge bringing the merged-in copy" passes "$repo"
manifest "$repo" blended
git -C "$repo" add estate.yaml
gate "a merge staging another copy" refused "$repo"
rm -f "$repo/.git/MERGE_HEAD"

git -C "$repo" checkout -q origin/main -- estate.yaml
gate "the fork point's copy restored" passes "$repo"

git -C "$repo" checkout -q HEAD -- estate.yaml
gate "nothing staged" passes "$repo"

git -C "$repo" worktree add -q "$tmp/linked" -b linked main
manifest "$tmp/linked" linked
git -C "$tmp/linked" add estate.yaml
gate "a linked worktree staging its own copy" refused "$tmp/linked"

exit "$fail"
