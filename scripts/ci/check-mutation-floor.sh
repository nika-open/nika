#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#
# check-mutation-floor.sh — REAL Gate 5 (mutation ≥90%) enforcement.
#
# ADR-003 Gate 5 = "MUTATION ≥90% killed (or documented exemption)". Until now
# it was honor-system: check-crate-gates.sh only checked that the crate-spec
# *mentions* "Mutation". This runs cargo-mutants and enforces a configurable
# kill-floor, AND honours the ADR-003 Rule-2 exemption as a VERIFIABLE BUDGET
# (not a skip) — the antifragile reframe.
#
# Two modes:
#   FLOOR mode (no exemption · normal crate): kill ratio = caught / viable
#     (viable = caught + missed + timeout; unviable excluded per cargo-mutants).
#     Pass iff ratio ≥ floor.
#   BUDGET mode (the crate-spec declares `<!-- GATE5-EXEMPT: N -->`): require
#     survivors ≤ N — every uncaught viable mutant must be within a documented
#     budget; a regression adding a survivor beyond N → RED. The count lives
#     ONCE in the spec (SSOT). This MECHANISM is correct, but a cross-platform
#     crate (a11y/screen/ocr) reports MORE survivors than the spec's reachable
#     count, because `cargo mutants -- --lib` mutates the cfg'd-out other-OS
#     arms too (platform-inactive, not real test gaps). So BUDGET mode is only
#     reproducible once the crate ships a `mutants.toml` exclude_re for its
#     cfg'd-out code — a deferred-with-trigger follow-up. Until then those
#     crates carry NO GATE5-EXEMPT marker and run FLOOR mode (where their
#     platform-inactive survivors would false-RED — so do NOT FLOOR-gate a
#     cross-platform crate until its mutants.toml exclude lands).
#
#   Known limitation (count-based, not identity-based): the gate counts
#   survivors, not identities — a dev could "fix" an exempt mutant and let a
#   new one survive (net count unchanged). The crate-spec § lists the exact
#   exempt mutants for human review; the mutants.toml exclude_re is the
#   identity-based upgrade path.
#
#   Memory cap (CI only): the mutation workflow runs every test binary under
#   an address-space cap (scripts/ci/mutants-test-runner.sh). A mutant that
#   allocates without end therefore aborts its test there and counts as
#   CAUGHT, where an uncapped run reads it as a TIMEOUT (a survivor) or loses
#   the machine. A budget measured uncapped can hold such mutants, so on CI
#   it has that much slack, and the slack could hide a new real survivor.
#   The uploaded outcome lists name every caught mutant; a log line "memory
#   allocation of … failed" marks the ones the cap stopped.
#
# Runs with `-- --lib` (the diamond convention: lib-tests only, matches every
# crate-spec's documented `cargo mutants -p X -- --lib` invocation + the
# CLAUDE.md "always --lib" no-Keychain rule).
#
# Tier: ADMISSION / CI — NOT pre-commit (cargo-mutants is minutes-slow).
#
# SHARDS · a crate whose whole run does not fit one CI job runs as N shards
# (`cargo mutants --shard K/N`), and the verdict is taken on their SUM, never
# per shard: a budget of 6 is not six survivors per shard. So a shard gives no
# verdict. It writes a RECORD (crate, shard, summary line, its MISSED/TIMEOUT
# lines) and exits 0; one later call reads every record, refuses unless shard
# 0..N-1 of this crate are each present exactly once, sums the counts, and
# judges that sum like a whole run. A missing shard is a tooling fault (exit
# 3), never a smaller sum: a shard that timed out or lost its runner left no
# record, and counting without it would read as fewer survivors.
#
# Usage: scripts/ci/check-mutation-floor.sh <crate> [floor_pct]   (floor default 90)
#        scripts/ci/check-mutation-floor.sh <crate> --shard K/N --record FILE
#        scripts/ci/check-mutation-floor.sh <crate> [floor_pct] --sum-shards N DIR
#   (FILE and DIR resolve from the engine root; DIR holds the N records.)
# Exit: 0 pass (or shard recorded) · 2 fail (below floor / over budget) ·
#       3 tooling/usage error.
#
# Test seam: MUTATION_FLOOR_TEST_SUMMARY="<a cargo-mutants summary line>" skips
# the real run (for fast arithmetic TDD).
set -uo pipefail

ENGINE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ENGINE_ROOT" || exit 3

usage() {
  printf 'usage: %s <crate> [floor_pct] [--shard K/N --record FILE | --sum-shards N DIR]\n' "$0" >&2
  exit 3
}

crate="${1:-}"
if [ -z "$crate" ]; then
  usage
fi
shift
floor=90
floor_set=""
shard=""
record=""
sum_n=""
sum_dir=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --shard)
      [ "$#" -ge 2 ] || usage
      shard="$2"
      shift 2
      ;;
    --record)
      [ "$#" -ge 2 ] || usage
      record="$2"
      shift 2
      ;;
    --sum-shards)
      [ "$#" -ge 3 ] || usage
      sum_n="$2"
      sum_dir="$3"
      shift 3
      ;;
    -*)
      # Fail closed: a mistyped option (`--shards`) must not become the floor.
      echo "unknown option: $1"
      usage
      ;;
    *)
      if [ -n "$floor_set" ]; then
        echo "a second floor: $1"
        usage
      fi
      floor="$1"
      floor_set=1
      shift
      ;;
  esac
done
# A floor that is not a whole number would make the comparison below error,
# and an erroring test reads as false: the crate would print OK.
if ! [[ "$floor" =~ ^[0-9]+$ ]]; then
  echo "invalid floor ${floor}: expected a whole percentage"
  usage
fi
if [ ! -f "crates/${crate}/Cargo.toml" ]; then
  echo "no such crate: crates/${crate}"
  exit 3
fi
if [ -n "$shard" ] && [ -n "$sum_n" ]; then
  usage
fi
if [ -n "$shard" ]; then
  if ! [[ "$shard" =~ ^(0|[1-9][0-9]*)/([1-9][0-9]*)$ ]] \
    || [ "${BASH_REMATCH[1]}" -ge "${BASH_REMATCH[2]}" ]; then
    echo "invalid --shard ${shard}: expected K/N with 0 <= K < N"
    exit 3
  fi
  if [ -z "$record" ]; then
    echo "--shard needs --record FILE: a shard gives no verdict, only a record for --sum-shards"
    exit 3
  fi
fi
if [ -n "$sum_n" ]; then
  if ! [[ "$sum_n" =~ ^[1-9][0-9]*$ ]]; then
    echo "invalid --sum-shards ${sum_n}: expected a shard count N >= 1"
    exit 3
  fi
  if [ ! -d "$sum_dir" ]; then
    echo "no shard records directory: ${sum_dir}"
    exit 3
  fi
fi

# --- exemption budget (SSOT: the crate-spec marker) -------------------------
spec="docs/crate-specs/${crate}.md"
exempt=0
if [ -f "$spec" ]; then
  # NB: extract the number AFTER the colon — a naive [0-9]+ would match the
  # "5" in "GATE5-EXEMPT" first.
  m="$(sed -nE 's/.*GATE5-EXEMPT: *([0-9]+).*/\1/p' "$spec" | head -1)"
  exempt="${m:-0}"
fi

# The count before `word` in a summary line, empty when the line has none.
count_in() { printf '%s\n' "$1" | grep -oE "[0-9]+ $2" | grep -oE '[0-9]+' | head -1; }

# --- SUM mode: one summary line from the N shard records -------------------
# Sets `summary` and `out` like a whole run would, so every check below (the
# accounting, the zero-caught guard, the budget, the floor) judges the sum.
sum_records() {
  local rec r_crate r_shard r_summary k t c m x u lines="" missing=""
  local s_total=0 s_caught=0 s_missed=0 s_timeout=0 s_unviable=0
  local -a got=()
  for rec in "$sum_dir"/*; do
    [ -f "$rec" ] || continue
    r_crate="$(sed -n 's/^crate: //p' "$rec" | head -1)"
    r_shard="$(sed -n 's/^shard: //p' "$rec" | head -1)"
    r_summary="$(sed -n 's/^summary: //p' "$rec" | head -1)"
    if [ "$r_crate" != "$crate" ]; then
      echo "shard record ${rec} is for crate '${r_crate}', not ${crate}"
      return 3
    fi
    if ! [[ "$r_shard" =~ ^(0|[1-9][0-9]*)/([1-9][0-9]*)$ ]] \
      || [ "${BASH_REMATCH[2]}" != "$sum_n" ] \
      || [ "${BASH_REMATCH[1]}" -ge "$sum_n" ]; then
      echo "shard record ${rec} names shard '${r_shard}', not one of 0..$((sum_n - 1)) of ${sum_n}"
      return 3
    fi
    k="${BASH_REMATCH[1]}"
    if [ -n "${got[$k]:-}" ]; then
      echo "shard ${k}/${sum_n} of ${crate} is recorded twice: ${got[$k]} and ${rec}"
      return 3
    fi
    got[k]="$rec"
    t="$(count_in "$r_summary" 'mutants tested')"
    c="$(count_in "$r_summary" caught)"
    m="$(count_in "$r_summary" missed)"
    x="$(count_in "$r_summary" timeout)"
    u="$(count_in "$r_summary" unviable)"
    c="${c:-0}" m="${m:-0}" x="${x:-0}" u="${u:-0}"
    if [ -z "$t" ] || [ $((c + m + x + u)) -ne "$t" ]; then
      echo "shard record ${rec} has no summary that accounts for every mutant:"
      printf '  %s\n' "$r_summary"
      return 3
    fi
    s_total=$((s_total + t))
    s_caught=$((s_caught + c))
    s_missed=$((s_missed + m))
    s_timeout=$((s_timeout + x))
    s_unviable=$((s_unviable + u))
    lines="${lines}$(grep -E 'MISSED|TIMEOUT' "$rec")"$'\n'
  done
  for ((k = 0; k < sum_n; k++)); do
    if [ -z "${got[$k]:-}" ]; then
      missing="${missing} ${k}/${sum_n}"
    fi
  done
  if [ -n "$missing" ]; then
    echo "missing shard record(s) for ${crate}:${missing}"
    for k in $missing; do
      echo "  ${k}: missing (the shard did not upload its record: see its job)"
    done
    echo "  Summing the others would read as fewer survivors, so there is no verdict"
    echo "  without every shard."
    return 3
  fi
  summary="${s_total} mutants tested in ${sum_n} shards: ${s_caught} caught, ${s_missed} missed, ${s_timeout} timeouts, ${s_unviable} unviable"
  out="${lines}${summary}"
}

# --- obtain the cargo-mutants summary line ---------------------------------
if [ -n "$sum_n" ]; then
  sum_records || exit 3
  echo "summed ${sum_n} shard records of ${crate}: ${summary}"
elif [ -n "${MUTATION_FLOOR_TEST_SUMMARY:-}" ]; then
  summary="$MUTATION_FLOOR_TEST_SUMMARY"
  out="$summary"
else
  if ! command -v cargo-mutants >/dev/null 2>&1; then
    echo "cargo-mutants not installed (run: cargo install cargo-mutants)"
    exit 3
  fi
  # Every outcome is printed (`--caught --unviable`), not only the
  # survivors, and the run's output reaches the job log as each mutant
  # finishes (the `tee` below) instead of once at the end. A job whose
  # runner dies mid-run leaves no record and no summary; its log then still
  # names the last mutant that finished, so the next one in the run's order
  # is the one that was running.
  mutants_args=(mutants -p "$crate" --caught --unviable)
  if [ -n "$shard" ]; then
    # Round-robin (mutant i on shard i % N) gives every shard about 1/N of
    # the crate's time. The default, slice, hands each shard a contiguous run
    # of files, so one slow file sets one shard's time, and the per-shard CI
    # limit is sized as the crate's time over N.
    mutants_args+=(--shard "$shard" --sharding round-robin)
  fi
  out="$(cargo "${mutants_args[@]}" -- --lib 2>&1 | tee /dev/stderr)"
  # Canonical summary, e.g.:
  #   "3 mutants tested in 11s: 1 caught, 2 unviable"
  #   "41 mutants tested in 2m: 34 caught, 7 missed"
  summary="$(printf '%s\n' "$out" | grep -E '[0-9]+ mutants tested' | tail -1)"
fi
if [ -z "$summary" ]; then
  echo "could not parse cargo-mutants summary:"
  printf '%s\n' "$out" | tail -5
  exit 3
fi

num() { count_in "$summary" "$1"; }
caught="$(num caught)"
caught="${caught:-0}"
missed="$(num missed)"
missed="${missed:-0}"
timeout_n="$(num timeout)"
timeout_n="${timeout_n:-0}"

survivors=$((missed + timeout_n))
viable=$((caught + survivors))

# --- ACCOUNTING: every mutant lands in exactly one bucket ------------------
# Found 2026-08-13 by the regression suite this gate never had. The empty
# check above catches an ABSENT summary; it cannot catch a summary that is
# present but unreadable. A truncated line ("12 mutants tested in 3s:") or an
# upstream format change yields caught=missed=timeout=0, which reads as
# "no viable mutants · nothing to kill" and scores as a PASS. Garbage in,
# green out — for every crate at once, silently, the day the format moves.
#
# So the totals must reconcile: caught + missed + timeout + unviable has to
# equal the mutants the run says it tested. When it does not, the script has
# no verdict to give and says so (exit 3) rather than inventing one.
total="$(printf '%s\n' "$summary" | grep -oE '[0-9]+ mutants tested' | grep -oE '[0-9]+' | head -1)"
unviable="$(num unviable)"
unviable="${unviable:-0}"
if [ -z "$total" ]; then
  echo "could not read a mutant total from the cargo-mutants summary:"
  printf '  %s\n' "$summary"
  exit 3
fi
if [ $((caught + missed + timeout_n + unviable)) -ne "$total" ]; then
  echo "could not account for every mutant in the cargo-mutants summary:"
  printf '  %s\n' "$summary"
  echo "  ${caught} caught + ${missed} missed + ${timeout_n} timeout + ${unviable} unviable != ${total} tested"
  echo "  The summary format moved or the line is truncated. No ratio is trustworthy here."
  exit 3
fi

# --- SHARD mode: record, never judge ----------------------------------------
# Only an accounted summary is recorded: a shard whose line is unreadable
# exits 3 above and leaves no record, so the sum refuses for its absence.
if [ -n "$shard" ]; then
  if ! mkdir -p "$(dirname "$record")"; then
    echo "could not create the directory of the shard record ${record}"
    exit 3
  fi
  {
    printf 'crate: %s\n' "$crate"
    printf 'shard: %s\n' "$shard"
    printf 'summary: %s\n' "$summary"
    printf '%s\n' "$out" | grep -E 'MISSED|TIMEOUT'
  } >"$record"
  if ! grep -q '^summary: ' "$record" 2>/dev/null; then
    echo "could not write the shard record ${record}"
    exit 3
  fi
  echo "RECORDED (${crate} shard ${shard}: ${summary} · the verdict is taken on the sum of all shards)"
  exit 0
fi

if [ "$viable" -eq 0 ]; then
  echo "OK (${crate}: no viable mutants — nothing to kill · $summary)"
  exit 0
fi

# --- HARNESS GUARD: zero caught over N viable is an INSTRUMENT fault --------
# A suite that kills NONE of N viable mutants has not run. A weak suite still
# catches something; a ratio of exactly 0% is the signature of a test command
# that executed nothing. Printing it as a FLOOR failure sends a human to repair
# a crate that is not broken, and that is the more expensive lie: a red that
# accuses the wrong subject.
#
# The dominant cause is SCOPE. This script runs `-- --lib` (the diamond
# convention + the macOS no-Keychain rule), so a crate whose tests live ONLY in
# tests/ has zero test executed. Measured 2026-08-13: nika-tui-core, 0 caught of
# 165 viable, with 1047 LOC of tests sitting in crates/nika-tui-core/tests/.
# Exactly two crates in the workspace sit in that hole (nika-acp · nika-tui-core);
# the other 61 keep their unit tests inline and are measured correctly.
#
# Exit 3 (tooling/usage), never 2 (below floor): the run produced no verdict.
if [ "$caught" -eq 0 ]; then
  # WHICH cause decides the EXIT CODE, not merely the message. The first
  # version of this guard printed two different causes and returned 3 for
  # both, so the detection was decoration: an adversarial review named it
  # "diagnostic theatre, not diagnostic logic" and it was right. A crate
  # whose tests are INLINE is fully reachable under `-- --lib`, so 0 caught
  # there is the textbook signature of a vacuous suite — a DESERVED floor
  # failure. Classifying it as tooling would buy exactly the green this
  # whole file exists to refuse.
  inline_tests="$(grep -rl 'cfg(test)' "crates/${crate}/src" 2>/dev/null | wc -l | tr -d ' ')"
  if [ "${inline_tests:-0}" -eq 0 ] && [ -d "crates/${crate}/tests" ]; then
    echo "MUTATION HARNESS FAULT: ${crate} caught 0 of ${viable} viable mutants."
    echo "  The test run executed nothing. This is NOT a kill ratio and must not be read as one."
    echo "  cause: crates/${crate}/src carries no #[cfg(test)] and crates/${crate}/tests/ exists,"
    echo "         so the '-- --lib' invocation cannot reach this crate's tests."
    echo "  fix:   measure this crate without the --lib restriction (mind the macOS Keychain"
    echo "         rule in .claude/CLAUDE.md), or move its unit tests inline into src/."
    exit 3
  fi
  echo "MUTATION FLOOR FAILED: ${crate} killed 0% · 0/${viable} viable · ${missed} survived, ${timeout_n} timeout"
  echo "  This crate's tests are reachable under '-- --lib' and killed NOTHING."
  echo "  That is a vacuous suite, not a broken instrument: a real Gate 5 failure."
  printf '%s\n' "$out" | grep -iE 'MISSED|survived' | head -10
  exit 2
fi

# --- BUDGET mode (documented exemption) ------------------------------------
if [ "$exempt" -gt 0 ]; then
  if [ "$survivors" -le "$exempt" ]; then
    echo "OK (${crate}: ${survivors} survivor(s) ≤ ${exempt} documented-exempt budget · ${caught}/${viable} caught · Rule-2 exemption honoured)"
    exit 0
  fi
  over=$((survivors - exempt))
  echo "MUTATION BUDGET FAILED: ${crate} has ${survivors} survivor(s) > ${exempt} documented-exempt (${over} beyond budget) · ${caught}/${viable} caught · a survivor regressed past the Rule-2 exemption"
  printf '%s\n' "$out" | grep -iE 'MISSED|survived' | head -10
  exit 2
fi

# --- FLOOR mode (no exemption) ---------------------------------------------
ratio=$(((caught * 100) / viable))
if [ "$ratio" -lt "$floor" ]; then
  echo "MUTATION FLOOR FAILED: ${crate} killed ${ratio}% (< ${floor}%) · ${caught}/${viable} viable · ${missed} survived, ${timeout_n} timeout"
  printf '%s\n' "$out" | grep -iE 'MISSED|survived' | head -10
  exit 2
fi

echo "OK (${crate}: ${ratio}% killed ≥ ${floor}% floor · ${caught}/${viable} viable)"
exit 0
