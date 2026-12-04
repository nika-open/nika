#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#
# mutants-test-runner.sh — the target runner of a mutation job: runs one test binary under a memory
# cap, so a mutant that allocates without end stops its own test instead of
# the runner.
#
# Why: a mutant that breaks a loop's exit can allocate until the machine has
# nothing left. On a hosted runner that ends the whole job ("The runner has
# received a shutdown signal", "lost communication with the server"), with
# no record and no verdict; nika-schema's shards 1/4 and 3/4 ended that way
# on 2026-12-04. Under the cap the allocation fails, the test binary aborts,
# the test run fails, and cargo-mutants counts the mutant as caught: a test
# did fail on it.
#
# How: cargo runs every test binary through
# CARGO_TARGET_<triple>_RUNNER, and never a build script, a proc macro or
# rustc, so the compiler and the linker keep the runner's whole memory. The
# mutation workflow sets that variable to this file. MALLOC_ARENA_MAX keeps
# glibc from reserving an arena per thread, which would count against the
# address-space cap without holding any memory.
#
# Usage: mutants-test-runner.sh <test binary> [args...]
# Env:   MUTANT_TEST_MEMORY_KB  the address-space cap in KiB (default 8 GiB).
set -uo pipefail

cap_kb="${MUTANT_TEST_MEMORY_KB:-8388608}"
if ! [[ "$cap_kb" =~ ^[0-9]+$ ]] || [ "$cap_kb" -eq 0 ]; then
  echo "mutants-test-runner: MUTANT_TEST_MEMORY_KB must be a positive whole number of KiB" >&2
  exit 3
fi
if [ "$#" -eq 0 ]; then
  echo "usage: mutants-test-runner.sh <test binary> [args...]" >&2
  exit 3
fi

export MALLOC_ARENA_MAX="${MALLOC_ARENA_MAX:-2}"
ulimit -v "$cap_kb" || exit 3
exec "$@"
