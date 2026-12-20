#!/usr/bin/env bash
# Vector 46: the kit's shell rails self-test — and are RUN.
#
# `.agents/plugins/nika/scripts/` ships the hooks that land in a user's
# editor: the run guard, the session context, the on-edit check. They
# come with `tests/*.test.sh` beside them.
#
# Nothing ran them. `session-context.test.sh` had been sitting there
# green-by-never-executing, which is the same failure as a check that
# cannot see: a verdict nobody asked for is not a verdict (2026-08-02).
#
# This vector runs every `tests/*.test.sh` and fails on the first red.
# RED, not yellow: these scripts gate a `nika run` in somebody else's
# editor, and the guard's own contract says an unjudged run is denied —
# the rails that enforce that cannot ship unproven.
#
# A directory with no tests is YELLOW (say so — silence would read as
# passing), never green.
#
# So is a test that could not judge. A kit test that finds no binary to
# judge with (a `nika` on the PATH that is a launcher reading HOME, no
# build in this tree) prints a line that opens with `SKIP ` and exits 0.
# Counted as `ok`, that exit made this vector say « N test(s) green »
# about tests that had asserted nothing. A skip is now named and the
# vector is YELLOW: set NIKA_BIN to a nika binary to have them judge.
#
# Each test also runs under a time limit when a `timeout` command exists
# (KIT_TEST_TIMEOUT_SECS, 300 by default; the longest test takes about
# half a minute): a test that never ends is RED under its own name,
# instead of the whole vector ending as an unnamed timeout of the board.
#
# No test is run with the git variables of a hook. The pre-push gate runs
# this vector, and git exports GIT_DIR and friends to it. Inherited, they
# win over `git -C <dir>` and over the folder `git init <dir>` names, so a
# test that builds a throwaway repository writes into the repository being
# pushed. One did (2026-12-19): its `git init` marked that repository bare
# for every work tree. A test still clears them itself, for a run by hand.
set -uo pipefail
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR GIT_NAMESPACE \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_PREFIX

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
DIR="$ROOT/.agents/plugins/nika/scripts/tests"

if [ ! -d "$DIR" ]; then
  echo "YELLOW: no kit script test directory at .agents/plugins/nika/scripts/tests"
  exit 1
fi

# Paths are records, not shell words. Keep discovery NUL-delimited so a
# checkout name containing spaces, glob characters or newlines stays intact.
tests=()
while IFS= read -r -d '' test_path; do
  tests+=("$test_path")
done < <(find "$DIR" -name '*.test.sh' -type f -print0)
if [ "${#tests[@]}" -eq 0 ]; then
  echo "YELLOW: .agents/plugins/nika/scripts/tests holds no *.test.sh"
  exit 1
fi

LIMIT_SECS="${KIT_TEST_TIMEOUT_SECS:-300}"
limit=()
if command -v timeout >/dev/null 2>&1; then
  limit=(timeout "$LIMIT_SECS")
elif command -v gtimeout >/dev/null 2>&1; then
  limit=(gtimeout "$LIMIT_SECS")
fi

fails=0
count=0
skipped=()
for t in "${tests[@]}"; do
  count=$((count + 1))
  rc=0
  out=$(${limit[@]+"${limit[@]}"} bash "$t" 2>&1) || rc=$?
  if [ "$rc" -eq 0 ] && grep -q '^SKIP ' <<<"$out"; then
    skipped+=("$(basename "$t")")
    printf '  skip %s\n' "$(basename "$t")"
  elif [ "$rc" -eq 0 ]; then
    printf '  ok   %s\n' "$(basename "$t")"
  elif [ "$rc" -eq 124 ] && [ "${#limit[@]}" -gt 0 ]; then
    fails=$((fails + 1))
    printf '  FAIL %s: no end after %ss (KIT_TEST_TIMEOUT_SECS)\n%s\n' \
      "$(basename "$t")" "$LIMIT_SECS" "$out" >&2
  else
    fails=$((fails + 1))
    printf '  FAIL %s\n%s\n' "$(basename "$t")" "$out" >&2
  fi
done

if [ "$fails" -gt 0 ]; then
  printf 'RED: %d of %d kit script test(s) failing — these rails ship into user editors\n' \
    "$fails" "$count" >&2
  exit 2
fi

if [ "${#skipped[@]}" -gt 0 ]; then
  printf 'YELLOW: %d of %d kit script test(s) asserted nothing (%s): set NIKA_BIN to a nika binary; the other %d are green\n' \
    "${#skipped[@]}" "$count" "${skipped[*]}" "$((count - ${#skipped[@]}))"
  exit 1
fi

printf 'OK: %d kit script test(s) green (the hooks that land in a user editor)\n' "$count"
