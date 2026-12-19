#!/usr/bin/env bash
# COVERS: scripts/hygiene/check-kit-script-tests.sh scripts/hygiene/check-hygiene-self-tests.sh
# A checkout path is one argument, including whitespace and glob characters.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
TEMP_ROOT="$(mktemp -d)"
trap 'rm -rf "$TEMP_ROOT"' EXIT
fixture="$TEMP_ROOT/checkout with [spaces]"
mkdir -p "$fixture/scripts/hygiene/tests" "$fixture/.agents/plugins/nika/scripts/tests"
for name in check-kit-script-tests.sh check-hygiene-self-tests.sh; do
  cp "$ROOT/scripts/hygiene/$name" "$fixture/scripts/hygiene/$name"
done
printf '%s\n' 'check-kit-script-tests.sh' 'check-hygiene-self-tests.sh' >"$fixture/scripts/hygiene/check-all.sh"
for dir in "$fixture/scripts/hygiene/tests" "$fixture/.agents/plugins/nika/scripts/tests"; do
  mkdir -p "$dir/nested folder"
  cat >"$dir/nested folder/has space.test.sh" <<'CHILD'
#!/usr/bin/env bash
# COVERS: scripts/hygiene/check-kit-script-tests.sh scripts/hygiene/check-hygiene-self-tests.sh
exit 0
CHILD
done
for name in check-kit-script-tests.sh check-hygiene-self-tests.sh; do
  bash "$fixture/scripts/hygiene/$name" >"$TEMP_ROOT/green" 2>&1
  grep -q 'OK:' "$TEMP_ROOT/green"
done
# Negative control: a failing child must still be discovered and make RED.
for dir in "$fixture/scripts/hygiene/tests" "$fixture/.agents/plugins/nika/scripts/tests"; do
  printf '%s\n' '#!/usr/bin/env bash' 'exit 7' >"$dir/nested folder/has space.test.sh"
done
for name in check-kit-script-tests.sh check-hygiene-self-tests.sh; do
  status=0
  bash "$fixture/scripts/hygiene/$name" >"$TEMP_ROOT/red" 2>&1 || status=$?
  [ "$status" -eq 2 ] || {
    cat "$TEMP_ROOT/red"
    exit 1
  }
  grep -q 'FAIL has space.test.sh' "$TEMP_ROOT/red"
done
# A kit test that could not judge says `SKIP ` and exits 0: the vector
# names it and is YELLOW, never « N test(s) green ». A word in the middle
# of a line is not a skip.
kit="$fixture/scripts/hygiene/check-kit-script-tests.sh"
child="$fixture/.agents/plugins/nika/scripts/tests/nested folder/has space.test.sh"
printf '%s\n' '#!/usr/bin/env bash' 'echo "SKIP has space.test: no binary to judge with; nothing was asserted"' 'exit 0' >"$child"
printf '%s\n' '#!/usr/bin/env bash' 'echo "ok   the gate names a SKIP line"' 'exit 0' >"$fixture/.agents/plugins/nika/scripts/tests/judged.test.sh"
status=0
bash "$kit" >"$TEMP_ROOT/yellow" 2>&1 || status=$?
if ! { [ "$status" -eq 1 ] \
  && grep -q '^YELLOW: 1 of 2 kit script test(s) asserted nothing (has space.test.sh)' "$TEMP_ROOT/yellow" \
  && grep -q '^  skip has space.test.sh$' "$TEMP_ROOT/yellow" \
  && grep -q '^  ok   judged.test.sh$' "$TEMP_ROOT/yellow"; }; then
  echo "FAIL: a kit test that says SKIP must make the vector YELLOW and be named (exit $status)"
  cat "$TEMP_ROOT/yellow"
  exit 1
fi
# A failing test beside a skipped one is still RED.
printf '%s\n' '#!/usr/bin/env bash' 'exit 7' >"$fixture/.agents/plugins/nika/scripts/tests/judged.test.sh"
status=0
bash "$kit" >"$TEMP_ROOT/red" 2>&1 || status=$?
if ! { [ "$status" -eq 2 ] && grep -q 'FAIL judged.test.sh' "$TEMP_ROOT/red"; }; then
  echo "FAIL: a red test beside a skipped one must keep the vector RED (exit $status)"
  cat "$TEMP_ROOT/red"
  exit 1
fi
# A kit test that never ends is RED under its own name once the limit is
# passed, and what it started goes with it. Without a `timeout` command the
# vector has no limit to apply: said here, not asserted.
if command -v timeout >/dev/null 2>&1 || command -v gtimeout >/dev/null 2>&1; then
  printf '%s\n' '#!/usr/bin/env bash' 'echo "ok   judged"' 'exit 0' >"$fixture/.agents/plugins/nika/scripts/tests/judged.test.sh"
  printf '%s\n' '#!/usr/bin/env bash' 'sleep 60 &' 'wait' >"$child"
  status=0
  started="$(date +%s)"
  KIT_TEST_TIMEOUT_SECS=2 bash "$kit" >"$TEMP_ROOT/hung" 2>&1 || status=$?
  took="$(($(date +%s) - started))"
  if ! { [ "$status" -eq 2 ] && [ "$took" -lt 30 ] \
    && grep -q 'FAIL has space.test.sh: no end after 2s' "$TEMP_ROOT/hung"; }; then
    echo "FAIL: a kit test that never ends must be RED under its name within the limit (exit $status, ${took}s)"
    cat "$TEMP_ROOT/hung"
    exit 1
  fi
else
  echo "skip the time limit: no timeout command on this machine"
fi
printf 'OK: both discovery paths preserve filenames and propagate a failing child; a skipped kit test is YELLOW and named, one that never ends is RED and named\n'
