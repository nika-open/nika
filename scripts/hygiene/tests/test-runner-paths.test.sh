#!/usr/bin/env bash
# COVERS: scripts/hygiene/check-kit-script-tests.sh scripts/hygiene/check-hygiene-self-tests.sh
# A checkout path is one argument, including whitespace and glob characters.
set -euo pipefail
# The last case builds repositories of its own: no inherited GIT_DIR or
# index, no user or system settings, a fixed identity.
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR GIT_NAMESPACE \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_PREFIX
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=kit GIT_AUTHOR_EMAIL=kit@example.invalid
export GIT_COMMITTER_NAME=kit GIT_COMMITTER_EMAIL=kit@example.invalid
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
# Git hooks export GIT_DIR and friends, and both vectors run from the
# pre-push gate. Inherited, those variables win over `git -C <dir>` and
# over the folder `git init <dir>` names: a test that builds a throwaway
# repository and clears nothing writes into the repository being pushed.
# Each vector clears them for every test it runs. The witness below clears
# nothing, and the caller's repository is a linked work tree, whose git
# folder is the one a hook exports from there.
if command -v git >/dev/null 2>&1; then
  sentinel="$TEMP_ROOT/sentinel"
  git init -q "$sentinel"
  printf 'kept\n' >"$sentinel/kept"
  git -C "$sentinel" add kept
  git -C "$sentinel" commit -q -m 'the repository being pushed'
  git -C "$sentinel" worktree add -q -b linked "$TEMP_ROOT/linked"
  hook_git_dir="$sentinel/.git/worktrees/linked"
  state() { # what a stray git command changes there: settings, refs, both indexes
    cat "$sentinel/.git/config" "$sentinel/.git/HEAD" "$hook_git_dir/HEAD"
    git --git-dir="$sentinel/.git" for-each-ref
    cksum <"$sentinel/.git/index"
    cksum <"$hook_git_dir/index"
  }
  cat >"$TEMP_ROOT/witness" <<'CHILD'
#!/usr/bin/env bash
# COVERS: scripts/hygiene/check-kit-script-tests.sh scripts/hygiene/check-hygiene-self-tests.sh
set -euo pipefail
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
git init -q "$dir/own"
printf 'own\n' >"$dir/own/file"
git -C "$dir/own" add file
git -C "$dir/own" commit -q -m 'a commit of its own'
[ "$(git -C "$dir/own" rev-list --count HEAD)" = 1 ]
for name in GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR GIT_NAMESPACE \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_PREFIX; do
  if printenv "$name" >/dev/null 2>&1; then
    echo "inherited from the caller: $name"
    exit 1
  fi
done
CHILD
  hooked="$TEMP_ROOT/hooked checkout"
  mkdir -p "$hooked/scripts/hygiene/tests" "$hooked/.agents/plugins/nika/scripts/tests"
  for name in check-kit-script-tests.sh check-hygiene-self-tests.sh; do
    cp "$ROOT/scripts/hygiene/$name" "$hooked/scripts/hygiene/$name"
  done
  printf '%s\n' 'check-kit-script-tests.sh' 'check-hygiene-self-tests.sh' >"$hooked/scripts/hygiene/check-all.sh"
  cp "$TEMP_ROOT/witness" "$hooked/scripts/hygiene/tests/witness.test.sh"
  cp "$TEMP_ROOT/witness" "$hooked/.agents/plugins/nika/scripts/tests/witness.test.sh"
  before="$(state)"
  for name in check-kit-script-tests.sh check-hygiene-self-tests.sh; do
    status=0
    env GIT_DIR="$hook_git_dir" GIT_INDEX_FILE="$hook_git_dir/index" \
      GIT_WORK_TREE="$TEMP_ROOT/linked" GIT_COMMON_DIR="$sentinel/.git" \
      GIT_NAMESPACE=kit GIT_OBJECT_DIRECTORY="$sentinel/.git/objects" \
      GIT_ALTERNATE_OBJECT_DIRECTORIES="$sentinel/.git/objects" GIT_PREFIX=sub/ \
      bash "$hooked/scripts/hygiene/$name" >"$TEMP_ROOT/hooked" 2>&1 || status=$?
    if ! { [ "$status" -eq 0 ] && grep -q 'OK:' "$TEMP_ROOT/hooked" && [ "$(state)" = "$before" ]; }; then
      echo "FAIL: $name must run its tests without the git variables of the hook that started it (exit $status)"
      cat "$TEMP_ROOT/hooked"
      exit 1
    fi
  done
  # The witness can fail: started the way a hook starts a script, with no
  # vector in between, it does change that repository.
  GIT_DIR="$hook_git_dir" bash "$TEMP_ROOT/witness" >/dev/null 2>&1 || true
  if [ "$(state)" = "$before" ]; then
    echo "FAIL: the witness no longer reaches the repository of its caller, so the case above proves nothing"
    exit 1
  fi
else
  echo "skip the git variables of a hook: no git on this machine"
fi
printf 'OK: both discovery paths preserve filenames and propagate a failing child; a skipped kit test is YELLOW and named, one that never ends is RED and named; no test inherits the git variables of a hook\n'
