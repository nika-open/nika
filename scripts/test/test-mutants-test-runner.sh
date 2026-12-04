#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#
# test-mutants-test-runner.sh — a mutation job's test binaries run capped.
#
# The runner refuses a cap that is not a positive number of KiB and a call
# with no binary. Where the platform can cap the address space (Linux, where
# the mutation workflow runs), it runs the binary with its arguments under
# exactly that cap, passes its exit code through, and an allocation past the
# cap fails inside the binary instead of growing.
set -uo pipefail

ENGINE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ENGINE_ROOT" || exit 1
RUNNER="scripts/ci/mutants-test-runner.sh"
FAILURES=0

expect_rc() {
  local want="$1" what="$2"
  shift 2
  "$@" >/dev/null 2>&1
  local got=$?
  if [ "$got" -eq "$want" ]; then
    echo "ok: ${what} (exit ${got})"
  else
    echo "FAIL: ${what}: exit ${got}, expected ${want}"
    FAILURES=$((FAILURES + 1))
  fi
}

# Cargo starts the runner itself, not through bash: without the executable
# bit every crate's baseline would fail.
if [ -x "$RUNNER" ]; then
  echo "ok: the runner is executable"
else
  echo "FAIL: ${RUNNER} is not executable; cargo cannot start it"
  FAILURES=$((FAILURES + 1))
fi

expect_rc 3 "a cap that is not a number refuses" \
  env MUTANT_TEST_MEMORY_KB=8G bash "$RUNNER" true
expect_rc 3 "a zero cap refuses" \
  env MUTANT_TEST_MEMORY_KB=0 bash "$RUNNER" true
expect_rc 3 "no binary refuses" bash "$RUNNER"

if (ulimit -v 1048576) 2>/dev/null; then
  shown="$(MUTANT_TEST_MEMORY_KB=1048576 bash "$RUNNER" bash -c 'printf "%s %s %s %s %s" "$(ulimit -v)" "$(ulimit -c)" "$(nice)" "$MALLOC_ARENA_MAX" "$1"' _ 'an argument')"
  want="1048576 0 $(($(nice) + 10)) 2 an argument"
  if [ "$shown" = "$want" ]; then
    echo "ok: the binary runs with its argument under the cap, no core file, at nice +10"
  else
    echo "FAIL: the binary saw '${shown}', expected '${want}'"
    FAILURES=$((FAILURES + 1))
  fi
  expect_rc 7 "the binary's exit code passes through, started as cargo starts it" \
    env MUTANT_TEST_MEMORY_KB=1048576 "./${RUNNER}" bash -c 'exit 7'
  # A 64 MiB cap, then a binary that holds 256 MiB: the allocation fails
  # inside the binary, which ends non-zero instead of growing. The same
  # binary without the runner holds it and ends 0.
  # shellcheck disable=SC2016 # the child bash expands it
  grow='x="$(head -c 268435456 /dev/zero | tr "\0" a)"; [ "${#x}" -eq 268435456 ]'
  MUTANT_TEST_MEMORY_KB=65536 bash "$RUNNER" bash -c "$grow" >/dev/null 2>&1
  capped=$?
  bash -c "$grow" >/dev/null 2>&1
  free=$?
  if [ "$capped" -ne 0 ] && [ "$free" -eq 0 ]; then
    echo "ok: an allocation past the cap fails inside the binary (exit ${capped}; uncapped 0)"
  else
    echo "FAIL: an allocation past the cap: capped exit ${capped}, uncapped exit ${free}"
    FAILURES=$((FAILURES + 1))
  fi
else
  echo "skip: this platform cannot cap the address space (the mutation workflow runs on Linux)"
fi

if [ "$FAILURES" -ne 0 ]; then
  echo "mutants-test-runner.sh: ${FAILURES} case(s) failed"
  exit 1
fi
echo "mutants-test-runner.sh: all cases pass"
