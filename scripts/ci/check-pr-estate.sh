#!/usr/bin/env bash
# check-pr-estate.sh — an authored pull request does not carry estate.yaml.
#
# GitHub ignores the manifest's `merge=ours` driver, so two pull requests
# that both change estate.yaml conflict as soon as one merges. Release prep
# regenerates the manifest on a `release/X.Y.Z` branch of this repository
# (RELEASING.md step 3); every other pull request leaves it as its base has
# it. The heal bots open their pull requests with the workflow token, which
# starts no pull_request run, so they meet no check here; a person who pushes
# to one makes it an authored pull request. The pre-commit hook says the same
# earlier, as a convenience; this is the check that holds.
#
# Env: BASE_SHA (the base commit) · HEAD_REF (the head branch) · HEAD_REPO and
# BASE_REPO (`owner/name` of the head and the base). Exit 0 passes · 1 refuses
# · 2 an input is missing.
set -euo pipefail

for input in BASE_SHA HEAD_REF HEAD_REPO BASE_REPO; do
  if [ -z "${!input:-}" ]; then
    echo "estate: ${input} is not set" >&2
    exit 2
  fi
done

case "$HEAD_REF" in
  release/[0-9]*.[0-9]*.[0-9]*)
    if [ "$HEAD_REPO" = "$BASE_REPO" ]; then
      echo "estate: release prep (${HEAD_REF}) carries the manifest"
      exit 0
    fi
    ;;
esac

if ! git cat-file -e "${BASE_SHA}^{commit}" 2>/dev/null; then
  git fetch --no-tags --quiet --depth=1 origin "$BASE_SHA"
fi
changed="$(git diff --name-only "$BASE_SHA" HEAD -- estate.yaml)"
if [ -n "$changed" ]; then
  echo "::error file=estate.yaml::an authored pull request never carries estate.yaml (release prep regenerates it, RELEASING.md step 3)"
  echo "estate: this pull request changes estate.yaml, and an authored pull request never carries it."
  echo "  Restore it from the base in a new commit:"
  echo "  git checkout \"\$(git merge-base HEAD origin/main)\" -- estate.yaml && git commit"
  exit 1
fi
echo "estate: this pull request leaves estate.yaml as its base has it"
