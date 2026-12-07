#!/usr/bin/env bash
# test-check-pr-estate.sh — the pull request check refuses an authored pull
# request whose diff touches estate.yaml, and lets release prep of this
# repository through.
#
#   1. an authored pull request that changes the manifest: refused (exit 1)
#   2. one that deletes it: refused
#   3. one that leaves it alone: passes (exit 0)
#   4. release prep on release/X.Y.Z of this repository: passes
#   5. the same branch name from a fork: refused
#   6. a heal branch name (the bots start no run here): refused
#   7. a missing input: exit 2
#
# Run directly: bash scripts/ci/test-check-pr-estate.sh (CI: estate.yml).
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CHECK="$HERE/check-pr-estate.sh"
REFUSAL='an authored pull request never carries it'
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t

fail=0
check() { # <name> <want: refused|passes|missing> <head ref> <head repo> [env...]
  local name=$1 want=$2 head_ref=$3 head_repo=$4 out rc
  shift 4
  out="$(cd "$repo" && env BASE_SHA="$base" HEAD_REF="$head_ref" HEAD_REPO="$head_repo" \
    BASE_REPO=nika-open/nika "$@" bash "$CHECK" 2>&1)"
  rc=$?
  case "$want:$rc" in
    refused:1 | passes:0 | missing:2) ;;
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

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
repo="$tmp/repo"
git init -q -b main "$repo"
printf 'rows: base\n' >"$repo/estate.yaml"
printf 'a\n' >"$repo/src.txt"
git -C "$repo" add -A
git -C "$repo" commit -q -m base
base="$(git -C "$repo" rev-parse HEAD)"

printf 'rows: changed\n' >"$repo/estate.yaml"
git -C "$repo" commit -q -am "changes the manifest"
check "an authored change" refused feat/x nika-open/nika
check "release prep of this repository" passes release/0.127.0 nika-open/nika
check "release prep's name from a fork" refused release/9.9.9 someone/nika
check "a heal branch name" refused bot/spec-pin-abc123 nika-open/nika
check "a missing input" missing feat/x nika-open/nika BASE_REPO=
git -C "$repo" reset -q --hard "$base"

git -C "$repo" rm -q estate.yaml
git -C "$repo" commit -q -m "deletes the manifest"
check "an authored deletion" refused feat/x nika-open/nika
git -C "$repo" reset -q --hard "$base"

printf 'b\n' >"$repo/src.txt"
git -C "$repo" commit -q -am "leaves the manifest alone"
check "an authored change elsewhere" passes feat/x nika-open/nika

exit "$fail"
