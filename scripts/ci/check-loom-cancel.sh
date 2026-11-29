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

# One crate's models: the target that holds them (`--lib <filter>`, or `--test <name>`, the
# name of an integration test target, for a model kept out of an L0.5 crate's src, which
# spawns nothing), and every model its listing must hold. A model missing from the listing,
# or a missing target, fails the gate, so deleting or renaming one is never a quieter proof.
prove() {
  local crate="$1" kind="$2" target="$3" witness
  shift 3
  cargo test --locked -p "$crate" "$kind" "$target" -- --list >"$listing"
  for witness in "$@"; do
    if ! grep -qx "$witness: test" "$listing"; then
      cat "$listing"
      echo "FAIL: the $crate Loom model was not discovered ($witness)" >&2
      exit 1
    fi
  done
  # Even an accidentally ignored model must execute in the proof gate.
  cargo test --locked -p "$crate" "$kind" "$target" -- --include-ignored
}

prove nika-types --lib loom_cancel \
  'cancel::loom_cancel::cancel_propagates_to_clone_under_all_interleavings' \
  'cancel::loom_cancel::cancel_propagates_across_three_clones' \
  'cancel::loom_cancel::begin_and_cancel_begun_agree_under_all_interleavings' \
  'cancel::loom_cancel::a_parent_cancel_reaches_its_child' \
  'cancel::loom_cancel::cancellation_publishes_preceding_payload'
prove nika-kernel-ai --test loom_stop \
  'a_request_answers_true_only_while_a_guard_is_alive' \
  'a_guard_held_across_the_request_is_always_seen' \
  'a_serving_waiter_is_always_woken' \
  'a_waiter_survives_the_last_guard_forgetting_the_wakers'
