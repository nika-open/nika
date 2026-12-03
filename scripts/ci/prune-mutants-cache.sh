#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#
# prune-mutants-cache.sh — keep only dependency builds in the mutants cache.
#
# The nightly mutation job caches its `target` so that the next night does not
# rebuild the third-party dependencies. Everything the workspace builds itself
# changes every night and would only grow the cache: each crate's own
# artifacts (the unmutated baseline and every mutant overwrite the same
# files), their fingerprints, their build-script output, the incremental
# state, the examples and the binaries. This removes those and keeps the rest.
#
# Units are matched by their build hash, never by name. Cargo names a unit's
# fingerprint directory `<package>-<hash>` and its files in `deps/`
# `<crate>-<hash>…` or `lib<crate>-<hash>…`, with the same hash. So the script
# takes the hash of every fingerprint whose package is a workspace package
# (`cargo metadata --no-deps`) and deletes the files carrying it. A name match
# would not be safe: a workspace test target named `proptest` shares its file
# names with the `proptest` dependency.
#
# Usage: scripts/ci/prune-mutants-cache.sh [TARGET_DIR]   (default: target,
#        resolved from the engine root)
# Exit: 0 pruned, or nothing to prune · 3 the workspace could not be read.
set -uo pipefail

ENGINE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ENGINE_ROOT" || exit 3

target="${1:-target}"
profile="${target}/debug"
if [ ! -d "${profile}/.fingerprint" ]; then
  echo "nothing to prune: no ${profile}/.fingerprint"
  exit 0
fi

if ! meta="$(cargo metadata --no-deps --format-version 1)"; then
  echo "could not read the workspace packages: the cache is left as it is"
  exit 3
fi
declare -A workspace=()
while IFS= read -r name; do
  [ -n "$name" ] && workspace["$name"]=1
done < <(printf '%s\n' "$meta" | jq -r '.packages[].name')
if [ "${#workspace[@]}" -eq 0 ]; then
  echo "cargo metadata named no workspace package: the cache is left as it is"
  exit 3
fi

before="$(du -sk "$target" | cut -f1)"
declare -A unit=()
for dir in "${profile}/.fingerprint/"*-*; do
  [ -d "$dir" ] || continue
  base="${dir##*/}"
  [ -n "${base%-*}" ] || continue
  if [ -n "${workspace[${base%-*}]:-}" ]; then
    unit["${base##*-}"]=1
    rm -rf "$dir" "${profile}/build/${base}"
  fi
done
removed=0
for file in "${profile}/deps/"*; do
  [ -e "$file" ] || continue
  stem="${file##*/}"
  stem="${stem%%.*}"
  [ -n "${stem##*-}" ] || continue
  if [ -n "${unit[${stem##*-}]:-}" ]; then
    rm -rf "$file"
    removed=$((removed + 1))
  fi
done
# Only the workspace's own units are copied to the top of the profile, and
# only workspace units build incrementally or as examples.
find "$profile" -maxdepth 1 -type f ! -name .cargo-lock -delete
rm -rf "${profile}/incremental" "${profile}/examples"
after="$(du -sk "$target" | cut -f1)"

echo "pruned ${target} to its dependency builds: ${#unit[@]} workspace units, ${removed} files in deps,"
echo "  $((before / 1024)) MiB before, $((after / 1024)) MiB kept"
exit 0
