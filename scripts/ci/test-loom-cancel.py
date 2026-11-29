#!/usr/bin/env python3
"""Exercise the real Loom gate against missing models and Cargo failures."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

# Each crate the gate proves: the target that holds its models (`--lib` and a filter, or
# `--test` and an integration test kept out of an L0.5 crate's src), and every model its
# listing must hold.
MODELS = [
    ("nika-types", "--lib", "loom_cancel", [
        "cancel::loom_cancel::cancel_propagates_to_clone_under_all_interleavings",
        "cancel::loom_cancel::cancel_propagates_across_three_clones",
        "cancel::loom_cancel::begin_and_cancel_begun_agree_under_all_interleavings",
        "cancel::loom_cancel::a_parent_cancel_reaches_its_child",
        "cancel::loom_cancel::cancellation_publishes_preceding_payload",
    ]),
    ("nika-kernel-ai", "--test", "loom_stop", [
        "a_request_answers_true_only_while_a_guard_is_alive",
        "a_guard_held_across_the_request_is_always_seen",
        "a_serving_waiter_is_always_woken",
        "a_waiter_survives_the_last_guard_forgetting_the_wakers",
    ]),
]

FAKE_CARGO = (
    "#!/usr/bin/env python3\n"
    "import json, os, pathlib, sys\n"
    "models = json.loads(os.environ['MODELS'])\n"
    "crate, kind, name = sys.argv[4], sys.argv[5], sys.argv[6]\n"
    "assert sys.argv[1:4] == ['test', '--locked', '-p']\n"
    "assert [crate, kind, name] in [[c, k, f] for c, k, f, _ in models], sys.argv\n"
    "assert '--cfg loom' in os.environ['RUSTFLAGS']\n"
    "assert not any(k in os.environ for k in ['LOOM_MAX_PERMUTATIONS', 'LOOM_MAX_DURATION', "
    "'LOOM_MAX_PREEMPTIONS', 'LOOM_CHECKPOINT_FILE'])\n"
    "with pathlib.Path(os.environ['CALLS']).open('a') as f: f.write(crate + '\\n')\n"
    "case, target = os.environ['CASE'], os.environ['TARGET']\n"
    "if '--list' in sys.argv:\n"
    "    if case == 'list-failed' and crate == target: sys.exit(43)\n"
    "    if not (case == 'missing' and crate == target):\n"
    "        print('an::unrelated::test: test')\n"
    "        for w in [w for c, _, _, ws in models if c == crate for w in ws]:\n"
    "            if not (case == 'dropped' and w == target): print(w + ': test')\n"
    "else:\n"
    "    assert sys.argv[7:] == ['--', '--include-ignored'], 'ignored models must execute'\n"
    "    if case == 'test-failed' and crate == target: sys.exit(7)\n"
)


class LoomGateTests(unittest.TestCase):
    def test_discovery_and_execution_failures_are_not_green(self):
        gate = Path(__file__).with_name("check-loom-cancel.sh").resolve()
        first, second = MODELS[0][0], MODELS[1][0]
        # Each model dropped from its crate's listing alone fails the gate before its crate runs.
        dropped = [("dropped", model, 1, [first] if crate == first else [first, first, second])
                   for crate, _, _, models in MODELS for model in models]
        for case, target, expected, calls in [
            ("missing", first, 1, [first]),
            ("list-failed", first, 43, [first]),
            ("test-failed", first, 7, [first, first]),
            ("missing", second, 1, [first, first, second]),
            ("list-failed", second, 43, [first, first, second]),
            ("test-failed", second, 7, [first, first, second, second]),
            ("success", "", 0, [first, first, second, second]),
        ] + dropped:
            with self.subTest(case=case, target=target), \
                    tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                cargo = root / "cargo"
                cargo.write_text(FAKE_CARGO)
                cargo.chmod(0o755)
                env = dict(os.environ, PATH=f"{root}:{os.environ['PATH']}",
                           CASE=case, TARGET=target, CALLS=str(root / "calls"),
                           MODELS=json.dumps(MODELS),
                           LOOM_MAX_PERMUTATIONS="1", LOOM_MAX_DURATION="0",
                           LOOM_MAX_PREEMPTIONS="0", LOOM_CHECKPOINT_FILE="missing")
                result = subprocess.run(["bash", str(gate)], env=env,
                                        text=True, capture_output=True, check=False)
                self.assertEqual(result.returncode, expected, result.stderr)
                self.assertEqual((root / "calls").read_text().splitlines(), calls)


if __name__ == "__main__":
    unittest.main()
