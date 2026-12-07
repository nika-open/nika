#!/usr/bin/env bash
# The estate gate, split by what each verdict MEANS.
#
# WHY THIS SPLIT EXISTS · `estate.yaml` is a WHOLE-TREE projection. Any
# commit that touches any tracked file rewrites it, so two branches that
# share no source file still collide there. Measured 2026-08-20: four
# pull requests, four conflicts, every one of them on this file and only
# this file — `git merge-tree` reported nine source files with zero
# collisions and one "changed in both", the projection. The pre-commit
# hook REQUIRED the delta that guaranteed the collision, while the CI job
# that would have caught real drift ran `continue-on-error: true`. The
# refusal and the enforcement had swapped places.
#
# Freshness (exit 5) is therefore no longer a commit-time refusal. It is
# enforced where it is the actual guarantee: at TAG time, in
# `.github/workflows/release.yml`, beside the version-match guard. A
# released artifact carries a true manifest; an intermediate commit
# never needed to.
#
# Coverage (exit 3 · a path no rule classifies, or a rule matching
# nothing) STAYS blocking, here and in CI. It is the half a stale
# manifest cannot hide, it is author-fixable at the moment it appears,
# and it is the reason the manifest exists at all.
#
# AN AUTHORED PULL REQUEST NEVER CARRIES THE MANIFEST (2026-12-06). GitHub
# ignores the `merge=ours` driver below, so two pull requests that both stage
# estate.yaml conflict the moment one of them merges, and each repair costs a
# full gate. Release prep stages it as RELEASING.md step 3 says; the
# spec-pin-heal and clients-resync bots write it in their own heal pull
# requests, in Actions, where this hook does not run. A staged copy also
# passes during a merge that brings main's copy, or when it equals the fork
# point's: that is the repair taking the manifest back out of a pull request.
# This hook is a convenience: the estate workflow refuses an authored pull
# request whose diff touches the manifest. A `git diff` that fails refuses.
#
# Exit: 0 the commit may proceed · 1 a coverage hole the author must fix, or
# a staged manifest outside release prep.
set -uo pipefail

# Self-installing. `.gitattributes` marks estate.yaml `merge=ours`, and
# that attribute is inert unless a driver by that name exists in git
# config. Registering it HERE — on a hook that already runs on every
# commit — means no clone, and no new contributor, has to remember a
# setup step. A fix that needs a gesture each time is not a fix.
if [ "$(git config --get merge.ours.driver 2>/dev/null)" != "true" ]; then
  git config merge.ours.driver true 2>/dev/null || true
fi

staged_manifest_allowed() {
  local staged
  staged="$(git diff --cached --name-only -- estate.yaml)" || return 1
  [ -z "$staged" ] && return 0
  [ "${NIKA_ESTATE_WRITE:-}" = "1" ] && return 0
  if git rev-parse -q --verify MERGE_HEAD >/dev/null 2>&1 \
    && git diff --cached --quiet MERGE_HEAD -- estate.yaml \
    && git diff --quiet MERGE_HEAD origin/main -- estate.yaml; then
    return 0
  fi
  local fork
  fork="$(git merge-base HEAD origin/main 2>/dev/null)" || fork=""
  [ -n "$fork" ] && git diff --cached --quiet "$fork" -- estate.yaml
}
if ! staged_manifest_allowed; then
  printf 'estate: estate.yaml is staged, and an authored pull request never carries it.\n' >&2
  printf '  Unstage it: git restore --staged estate.yaml && git restore estate.yaml\n' >&2
  printf '  In an open pull request, restore it from the merge base in a new commit:\n' >&2
  # shellcheck disable=SC2016 # the command is shown, never run here
  printf '    git checkout "$(git merge-base HEAD origin/main)" -- estate.yaml\n' >&2
  printf '  Release prep stages it as RELEASING.md step 3 says.\n' >&2
  exit 1
fi
out="$(python3 scripts/estate.py --check 2>&1)"
rc=$?

case "$rc" in
  0)
    exit 0
    ;;
  5)
    # Freshness only. Say so, do not refuse: the tag gate owns this.
    printf 'estate: the manifest is behind the tree (freshness only).\n' >&2
    printf '  Nothing to do — it is regenerated and PROVEN at tag time\n' >&2
    printf '  (RELEASING.md step 2 · release.yml refuses a tag whose\n' >&2
    printf '  manifest does not match). An authored commit does not carry\n' >&2
    printf '  it: release prep regenerates it (RELEASING.md step 3).\n' >&2
    exit 0
    ;;
  3)
    printf 'estate: COVERAGE HOLE — a path no rule classifies, or a rule\n' >&2
    printf 'that now matches nothing. This is not freshness; the manifest\n' >&2
    printf 'cannot describe the tree until a rule covers it.\n\n' >&2
    printf '%s\n\n' "$out" >&2
    printf 'Fix: add or repair the glob in scripts/estate_rules.py.\n' >&2
    exit 1
    ;;
  *)
    printf 'estate: the tool exited %s — an unrecognised verdict is not a\n' "$rc" >&2
    printf 'pass. Refusing rather than guessing which half failed.\n\n' >&2
    printf '%s\n' "$out" >&2
    exit 1
    ;;
esac
