#!/usr/bin/env bash
# Prove the engine's concurrent primitives with Loom: CancelCtx publication (nika-types) and
# the harness stop (nika-kernel-ai). An absent model is a failed gate.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "$SCRIPT_DIR/../.." && pwd)"
cd -- "$REPO_ROOT"

export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--cfg loom"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/loom-cancel"
# A developer's debugging bounds/checkpoint must not shorten the CI proof.
unset LOOM_MAX_PERMUTATIONS LOOM_MAX_DURATION LOOM_MAX_PREEMPTIONS LOOM_CHECKPOINT_FILE
listing="$(mktemp)"
trap 'rm -f -- "$listing"' EXIT

# One model: its crate, its filter, and the test its listing must hold.
prove() {
  local crate="$1" filter="$2" witness="$3"
  cargo test --locked -p "$crate" --lib "$filter" -- --list >"$listing"
  if ! grep -qx "$witness: test" "$listing"; then
    cat "$listing"
    echo "FAIL: the $crate Loom model was not discovered ($witness)" >&2
    exit 1
  fi
  # Even an accidentally ignored model must execute in the proof gate.
  cargo test --locked -p "$crate" --lib "$filter" -- --include-ignored
}

prove nika-types loom_cancel 'cancel::loom_cancel::cancellation_publishes_preceding_payload'
prove nika-kernel-ai loom_stop \
  'harness::stop::loom_stop::a_waiter_survives_the_last_guard_forgetting_the_wakers'
