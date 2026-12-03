#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#
# test-mutation-floor.sh — the regression proofs for check-mutation-floor.sh.
#
# The gate under test ships a documented test seam
# (MUTATION_FLOOR_TEST_SUMMARY) "for fast arithmetic TDD" and had, until
# 2026-08-13, ZERO tests of its own. An adversarial review found that its
# zero-caught guard returned the tooling code for BOTH of its two named
# causes, so a vacuous-but-reachable suite was classified as a broken
# instrument. That is the exact shape of green this gate exists to refuse,
# and nothing would have caught it, because nothing was watching the gate.
#
# Every case below pins an exit code, because the exit code is the whole
# product of this script. A message is a courtesy; the code is the verdict.
#
# Usage: bash scripts/test/test-mutation-floor.sh
# Exit: 0 all pass · 1 a case failed
#
# Co-Authored-By: Nika 🦋 <nika@supernovae.studio>

set -uo pipefail

ENGINE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ENGINE_ROOT" || exit 1

GATE="scripts/ci/check-mutation-floor.sh"
FAILURES=0

# A crate whose unit tests live INLINE in src/ — fully reachable under the
# `-- --lib` invocation, so any ratio it reports is a real measurement.
INLINE_CRATE="nika-cadence"
# A crate whose tests live ONLY in tests/ — unreachable under `-- --lib`,
# so any ratio it reports measures nothing.
SPLIT_CRATE="nika-tui-core"

# Guard the fixtures themselves: this file's whole argument rests on those
# two crates having the shapes named above. If a crate moves its tests, the
# cases below silently stop testing what they claim to.
check_fixture() {
  local crate="$1" want="$2" inline
  inline="$(grep -rl 'cfg(test)' "crates/${crate}/src" 2>/dev/null | wc -l | tr -d ' ')"
  case "$want" in
    inline)
      if [ "${inline:-0}" -eq 0 ]; then
        echo "FIXTURE STALE: ${crate} no longer has inline tests — the reachable-crate cases below test nothing"
        FAILURES=$((FAILURES + 1))
      fi
      ;;
    split)
      if [ "${inline:-0}" -ne 0 ] || [ ! -d "crates/${crate}/tests" ]; then
        echo "FIXTURE STALE: ${crate} is no longer tests/-only — the scope-hole case below tests nothing"
        FAILURES=$((FAILURES + 1))
      fi
      ;;
  esac
}

# case <name> <crate> <summary> <expected-exit>
case_is() {
  local name="$1" crate="$2" summary="$3" want="$4" got
  MUTATION_FLOOR_TEST_SUMMARY="$summary" bash "$GATE" "$crate" >/dev/null 2>&1
  got=$?
  if [ "$got" -ne "$want" ]; then
    echo "FAIL: ${name} — expected exit ${want}, got ${got}"
    echo "      crate=${crate} summary='${summary}'"
    FAILURES=$((FAILURES + 1))
  else
    echo "ok: ${name} (exit ${got})"
  fi
}

check_fixture "$INLINE_CRATE" inline
check_fixture "$SPLIT_CRATE" split

# ── the zero-caught fork · the whole point of the 2026-08-13 fix ────────
# Same summary, same zero, TWO different verdicts, decided by whether the
# instrument could see the crate at all.
case_is "zero caught on a tests/-only crate is a TOOLING fault" \
  "$SPLIT_CRATE" "165 mutants tested in 3m: 0 caught, 165 missed" 3

case_is "zero caught on an inline-test crate is a REAL floor failure" \
  "$INLINE_CRATE" "165 mutants tested in 3m: 0 caught, 165 missed" 2

# ── the ordinary verdicts must survive the guard ───────────────────────
case_is "a genuine below-floor ratio still fails" \
  "$INLINE_CRATE" "209 mutants tested in 4m: 186 caught, 23 missed" 2

case_is "a ratio at the floor passes" \
  "$INLINE_CRATE" "100 mutants tested in 1m: 90 caught, 10 missed" 0

case_is "a comfortable ratio passes" \
  "$INLINE_CRATE" "215 mutants tested in 5m: 200 caught, 15 missed" 0

# ── the edges ──────────────────────────────────────────────────────────
# No viable mutant is not a failure: there was nothing to kill. This arm
# runs BEFORE the zero-caught guard and must keep doing so, or an all-
# unviable crate would be read as a vacuous suite.
case_is "no viable mutants is not a failure" \
  "$INLINE_CRATE" "8 mutants tested in 9s: 8 unviable" 0

# A timeout is a survivor, not a kill.
case_is "a timeout counts against the ratio" \
  "$INLINE_CRATE" "100 mutants tested in 1m: 85 caught, 10 missed, 5 timeout" 2

# An unparseable summary is a tooling fault, never a verdict.
case_is "an unreadable summary refuses to score" \
  "$INLINE_CRATE" "cargo-mutants exploded" 3

# An unknown crate is a usage error.
case_is "an unknown crate is a usage error" \
  "nika-does-not-exist" "100 mutants tested: 100 caught" 3

# ── shards: a record per shard, ONE verdict on their sum ──────────────
# A crate too slow for one CI job runs as N shards. Its budget bounds the
# crate, not each shard, so the gate must sum before it compares: three
# shards each at the budget are three times over it.
BUDGET_CRATE="nika-types"
BUDGET="$(sed -nE 's/.*GATE5-EXEMPT: *([0-9]+).*/\1/p' "docs/crate-specs/${BUDGET_CRATE}.md" | head -1)"
if [ -z "$BUDGET" ] || [ "$BUDGET" -lt 1 ]; then
  echo "FIXTURE STALE: ${BUDGET_CRATE} no longer carries a GATE5-EXEMPT budget — the sum cases below test nothing"
  FAILURES=$((FAILURES + 1))
  BUDGET=1
fi
SCRATCH="$(mktemp -d)"
trap 'rm -rf "$SCRATCH"' EXIT

# run_is <name> <expected-exit> <gate args...>   (seam unset: shard and sum modes)
run_is() {
  local name="$1" want="$2" got
  shift 2
  bash "$GATE" "$@" >"${SCRATCH}/last.out" 2>&1
  got=$?
  if [ "$got" -ne "$want" ]; then
    echo "FAIL: ${name} — expected exit ${want}, got ${got}"
    sed 's/^/      /' "${SCRATCH}/last.out"
    FAILURES=$((FAILURES + 1))
  else
    echo "ok: ${name} (exit ${got})"
  fi
}

# said <name> <exact line>   (the last gate run printed that line)
said() {
  if grep -qxF -- "$2" "${SCRATCH}/last.out"; then
    echo "ok: ${1}"
  else
    echo "FAIL: ${1} — the gate did not print: $2"
    sed 's/^/      /' "${SCRATCH}/last.out"
    FAILURES=$((FAILURES + 1))
  fi
}

# record <dir> <file> <crate> <K/N> <summary>   (what a shard run writes)
record() {
  mkdir -p "$1"
  printf 'crate: %s\nshard: %s\nsummary: %s\n' "$3" "$4" "$5" >"${1}/${2}"
}

# A shard writes its record and gives no verdict, even on a summary that
# would fail the floor on its own.
shard_out="${SCRATCH}/shard/rec.txt"
MUTATION_FLOOR_TEST_SUMMARY="100 mutants tested in 1m: 50 caught, 50 missed" \
  run_is "a shard records its summary and gives no verdict" 0 \
  "$INLINE_CRATE" --shard 1/3 --record "$shard_out"
if [ "$(cat "$shard_out" 2>/dev/null)" = "$(printf 'crate: %s\nshard: 1/3\nsummary: %s' \
  "$INLINE_CRATE" "100 mutants tested in 1m: 50 caught, 50 missed")" ]; then
  echo "ok: the shard record names the crate, the shard and the summary"
else
  echo "FAIL: the shard record does not hold exactly the crate, the shard and the summary"
  sed 's/^/      /' "$shard_out" 2>/dev/null
  FAILURES=$((FAILURES + 1))
fi

# An unreadable shard summary leaves NO record, so the sum refuses for it.
lost="${SCRATCH}/lost/rec.txt"
MUTATION_FLOOR_TEST_SUMMARY="12 mutants tested in 3s:" \
  run_is "an unreadable shard summary refuses to record" 3 \
  "$INLINE_CRATE" --shard 0/2 --record "$lost"
if [ -e "$lost" ]; then
  echo "FAIL: an unreadable shard summary still wrote a record"
  FAILURES=$((FAILURES + 1))
else
  echo "ok: an unreadable shard summary wrote no record"
fi

# The arguments fail closed. A mistyped option or a floor that is not a number
# once became the floor, and the floor comparison then errored into an OK.
MUTATION_FLOOR_TEST_SUMMARY="100 mutants tested in 1m: 100 caught" \
  run_is "an unknown option is a usage error" 3 "$INLINE_CRATE" --shards 0/2
MUTATION_FLOOR_TEST_SUMMARY="100 mutants tested in 1m: 100 caught" \
  run_is "a floor that is not a number is a usage error" 3 "$INLINE_CRATE" abc

run_is "a shard without --record is a usage error" 3 "$INLINE_CRATE" --shard 0/2
run_is "a shard index at its count is a usage error" 3 \
  "$INLINE_CRATE" --shard 2/2 --record "${SCRATCH}/x.txt"
run_is "a shard of nothing is a usage error" 3 \
  "$INLINE_CRATE" --shard 0/0 --record "${SCRATCH}/x.txt"

# Each shard alone is AT the budget; together they are three times over it.
over="${SCRATCH}/over"
for k in 0 1 2; do
  record "$over" "s${k}.txt" "$BUDGET_CRATE" "${k}/3" \
    "$((50 + BUDGET)) mutants tested in 9m: 50 caught, ${BUDGET} missed"
done
run_is "shards each within the budget fail on their sum" 2 \
  "$BUDGET_CRATE" --sum-shards 3 "$over"
said "the sum adds every count of every shard" \
  "summed 3 shard records of ${BUDGET_CRATE}: $((150 + 3 * BUDGET)) mutants tested in 3 shards: 150 caught, $((3 * BUDGET)) missed, 0 timeouts, 0 unviable"

# The same survivors spread so that their sum is exactly the budget pass.
at="${SCRATCH}/at"
record "$at" "s0.txt" "$BUDGET_CRATE" "0/3" \
  "$((50 + BUDGET)) mutants tested in 9m: 50 caught, ${BUDGET} missed"
record "$at" "s1.txt" "$BUDGET_CRATE" "1/3" "52 mutants tested in 9m: 50 caught, 2 unviable"
record "$at" "s2.txt" "$BUDGET_CRATE" "2/3" "50 mutants tested in 9m: 50 caught"
run_is "shards whose sum is the budget pass" 0 "$BUDGET_CRATE" --sum-shards 3 "$at"

# A timeout in another shard is one survivor more, past the budget.
record "$at" "s2.txt" "$BUDGET_CRATE" "2/3" "51 mutants tested in 9m: 50 caught, 1 timeouts"
run_is "a timeout in another shard counts in the sum" 2 "$BUDGET_CRATE" --sum-shards 3 "$at"

# No verdict without every shard: a shard that timed out left no record.
gap="${SCRATCH}/gap"
record "$gap" "s0.txt" "$BUDGET_CRATE" "0/3" "50 mutants tested in 9m: 50 caught"
record "$gap" "s2.txt" "$BUDGET_CRATE" "2/3" "50 mutants tested in 9m: 50 caught"
run_is "a missing shard refuses to score" 3 "$BUDGET_CRATE" --sum-shards 3 "$gap"
said "the refusal names the missing shard" "missing shard record(s) for ${BUDGET_CRATE}: 1/3"
said "the refusal sends to the shard's job, whatever ended it" \
  "  1/3: missing (the shard did not upload its record: see its job)"

twice="${SCRATCH}/twice"
record "$twice" "a.txt" "$BUDGET_CRATE" "0/2" "50 mutants tested in 9m: 50 caught"
record "$twice" "b.txt" "$BUDGET_CRATE" "0/2" "50 mutants tested in 9m: 50 caught"
run_is "a shard recorded twice refuses to score" 3 "$BUDGET_CRATE" --sum-shards 2 "$twice"

other="${SCRATCH}/other"
record "$other" "s0.txt" "$BUDGET_CRATE" "0/2" "50 mutants tested in 9m: 50 caught"
record "$other" "s1.txt" "$INLINE_CRATE" "1/2" "50 mutants tested in 9m: 50 caught"
run_is "a record of another crate refuses to score" 3 "$BUDGET_CRATE" --sum-shards 2 "$other"

count="${SCRATCH}/count"
record "$count" "s0.txt" "$BUDGET_CRATE" "0/3" "50 mutants tested in 9m: 50 caught"
record "$count" "s1.txt" "$BUDGET_CRATE" "1/3" "50 mutants tested in 9m: 50 caught"
run_is "records of another shard count refuse to score" 3 "$BUDGET_CRATE" --sum-shards 2 "$count"

torn="${SCRATCH}/torn"
record "$torn" "s0.txt" "$BUDGET_CRATE" "0/2" "50 mutants tested in 9m: 50 caught"
record "$torn" "s1.txt" "$BUDGET_CRATE" "1/2" "60 mutants tested in 9m: 50 caught"
run_is "a record that does not account for its mutants refuses to score" 3 \
  "$BUDGET_CRATE" --sum-shards 2 "$torn"

if [ "$FAILURES" -gt 0 ]; then
  echo
  echo "check-mutation-floor.sh: ${FAILURES} case(s) failed"
  exit 1
fi

echo
echo "check-mutation-floor.sh: all cases pass"
exit 0
