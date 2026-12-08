#!/usr/bin/env bash
# Verify the GitHub build attestation of one digest-addressed image against the
# release workflow at the tag. Read authority only; the statement lives in
# GitHub's attestation store, so the image repository needs no extra tag.
set -euo pipefail

if [ "$#" -ne 5 ]; then
  echo "usage: $0 <tag> <sha> <owner/repo> <image> <digest>" >&2
  exit 64
fi

tag="$1"
sha="$2"
repo="$3"
image="$4"
digest="$5"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

bash "$here/check-release-tag.sh" "$tag"
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || {
  echo "image attestation: invalid sha: $sha" >&2
  exit 64
}
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || {
  echo "image attestation: invalid repository: $repo" >&2
  exit 64
}
[[ "$image" =~ ^[a-z0-9._/-]+$ ]] || {
  echo "image attestation: invalid image: $image" >&2
  exit 64
}
[[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || {
  echo "image attestation: invalid digest: $digest" >&2
  exit 64
}

gh attestation verify "oci://${image}@${digest}" \
  --repo "$repo" \
  --source-ref "refs/tags/${tag}" \
  --source-digest "$sha" \
  --signer-workflow "${repo}/.github/workflows/release.yml" \
  --deny-self-hosted-runners >/dev/null || {
  echo "image attestation: REFUSED ${image}@${digest} has no build attestation for ${tag}" >&2
  exit 73
}
echo "image attestation: ${image}@${digest} attested by ${repo} at ${tag}"
