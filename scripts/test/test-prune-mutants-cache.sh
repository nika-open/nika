#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#
# test-prune-mutants-cache.sh — the mutants cache keeps dependency builds only.
#
# Builds a fake `target` where a workspace crate and a dependency share a name
# (the workspace has a test target named `proptest`), runs the prune, and
# checks that every file of the workspace units is gone and every file of the
# dependency is kept, byte for byte.
set -uo pipefail

ENGINE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ENGINE_ROOT" || exit 1
PRUNE="scripts/ci/prune-mutants-cache.sh"
FAILURES=0
SCRATCH="$(mktemp -d)"
trap 'rm -rf "$SCRATCH"' EXIT

t="${SCRATCH}/target"
p="${t}/debug"
ws=1111111111111111  # a unit of the workspace package nika-cel
wsb=2222222222222222 # the build-script run of a workspace package
dep=3333333333333333 # a unit of the proptest dependency
mkdir -p "${p}/.fingerprint/nika-cel-${ws}" "${p}/.fingerprint/nika-error-${wsb}" \
  "${p}/.fingerprint/proptest-${dep}" "${p}/build/nika-error-${wsb}/out" \
  "${p}/deps" "${p}/incremental/nika_cel-x" "${p}/examples"
for f in "nika_cel-${ws}" "nika_cel-${ws}.d" "libnika_cel-${ws}.rlib" \
  "proptest-${ws}" "proptest-${ws}.d"; do
  printf 'workspace\n' >"${p}/deps/${f}"
done
for f in "libproptest-${dep}.rlib" "libproptest-${dep}.rmeta" "proptest-${dep}.d" \
  "proptest-${dep}.proptest.abc-cgu.0.rcgu.o"; do
  printf 'dependency\n' >"${p}/deps/${f}"
done
printf 'dependency\n' >"${p}/.fingerprint/proptest-${dep}/lib-proptest"
printf 'uplifted\n' >"${p}/libnika_cel.rlib"
printf 'lock\n' >"${p}/.cargo-lock"

if ! bash "$PRUNE" "$t" >"${SCRATCH}/out" 2>&1; then
  echo "FAIL: the prune exited non-zero"
  sed 's/^/      /' "${SCRATCH}/out"
  FAILURES=$((FAILURES + 1))
fi

gone() {
  if [ -e "$2" ]; then
    echo "FAIL: ${1} is still there: ${2#"${t}"/}"
    FAILURES=$((FAILURES + 1))
  else
    echo "ok: ${1} is gone"
  fi
}
kept() {
  if [ "$(cat "$2" 2>/dev/null)" = "$3" ]; then
    echo "ok: ${1} is kept"
  else
    echo "FAIL: ${1} was removed or changed: ${2#"${t}"/}"
    FAILURES=$((FAILURES + 1))
  fi
}

gone "the workspace fingerprint" "${p}/.fingerprint/nika-cel-${ws}"
gone "the workspace build-script output" "${p}/build/nika-error-${wsb}"
gone "the workspace library" "${p}/deps/libnika_cel-${ws}.rlib"
gone "the workspace test binary" "${p}/deps/nika_cel-${ws}"
gone "the workspace test target named like a dependency" "${p}/deps/proptest-${ws}"
gone "its dep-info" "${p}/deps/proptest-${ws}.d"
gone "the incremental state" "${p}/incremental"
gone "the examples directory" "${p}/examples"
gone "the uplifted workspace library" "${p}/libnika_cel.rlib"
kept "the dependency fingerprint" "${p}/.fingerprint/proptest-${dep}/lib-proptest" "dependency"
kept "the dependency library" "${p}/deps/libproptest-${dep}.rlib" "dependency"
kept "the dependency metadata" "${p}/deps/libproptest-${dep}.rmeta" "dependency"
kept "the dependency dep-info" "${p}/deps/proptest-${dep}.d" "dependency"
kept "the dependency object file" "${p}/deps/proptest-${dep}.proptest.abc-cgu.0.rcgu.o" "dependency"
kept "cargo's lock file" "${p}/.cargo-lock" "lock"

if bash "$PRUNE" "${SCRATCH}/none" >"${SCRATCH}/out" 2>&1; then
  echo "ok: a target that was never built is nothing to prune"
else
  echo "FAIL: a target that was never built made the prune fail"
  FAILURES=$((FAILURES + 1))
fi

if [ "$FAILURES" -gt 0 ]; then
  echo
  echo "prune-mutants-cache.sh: ${FAILURES} case(s) failed"
  exit 1
fi
echo
echo "prune-mutants-cache.sh: all cases pass"
exit 0
