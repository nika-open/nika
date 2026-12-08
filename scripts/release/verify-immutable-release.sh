#!/usr/bin/env bash
# Prove, with read authority only, that a published release is immutable and
# that GitHub's release attestation covers every named asset file. Runs after
# publication; the stable pointers (Homebrew, GHCR latest) wait for it.
set -euo pipefail

if [ "$#" -lt 5 ]; then
  echo "usage: $0 <owner/repo> <release-id> <tag> <sha> <asset-file>..." >&2
  exit 64
fi

repo="$1"
release_id="$2"
tag="$3"
sha="$4"
shift 4
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# GitHub writes the release attestation at publication and can serve it a
# little later. A bounded budget, never a fixed retry count; it validates
# before any read (the npm barrier's convention).
budget="${NIKA_RELEASE_ATTESTATION_SECONDS:-300}"
case "$budget" in
  '' | *[!0-9]* | 0* | ??????*)
    echo "immutable release: NIKA_RELEASE_ATTESTATION_SECONDS must be a positive integer of seconds (1-99999, no leading zeros)" >&2
    exit 64
    ;;
esac
cadence=30
[ "$budget" -ge "$cadence" ] || budget="$cadence"
attempts=$((budget / cadence))

for asset in "$@"; do
  [ -f "$asset" ] && [ ! -L "$asset" ] && [ -s "$asset" ] || {
    echo "immutable release: missing, empty or non-regular asset: ${asset}" >&2
    exit 66
  }
done

state="$(bash "$here/read-release-state.sh" "$repo" "$release_id" "$tag" "$sha")"
grep -qx 'draft=false' <<<"$state" || {
  echo "immutable release: REFUSED ${tag} is still a draft" >&2
  exit 73
}
immutable="$(gh api "repos/${repo}/releases/${release_id}" --jq '.immutable')"
[ "$immutable" = true ] || {
  echo "immutable release: REFUSED ${tag} is not immutable (immutable=${immutable})" >&2
  exit 73
}

attempt=1
until gh release verify "$tag" --repo "$repo" >/dev/null; do
  [ "$attempt" -lt "$attempts" ] || {
    echo "immutable release: no release attestation for ${tag} after ${budget}s" >&2
    exit 69
  }
  sleep "$cadence"
  attempt=$((attempt + 1))
done
for asset in "$@"; do
  gh release verify-asset "$tag" "$asset" --repo "$repo" >/dev/null || {
    echo "immutable release: REFUSED $(basename "$asset") is not covered by the release attestation" >&2
    exit 73
  }
done

bash "$here/read-release-state.sh" "$repo" "$release_id" "$tag" "$sha" >/dev/null
echo "immutable release: ${tag} is published immutable; $# assets match its release attestation"
