#!/usr/bin/env bash
# Verify the GitHub build attestations of the native archives, the npm
# tarball, both checksum manifests and the `nika` executable each archive
# installs, against the exact tag, commit, repository and workflow identity.
# This is used on both first publication and replay.
set -euo pipefail

if [ "$#" -ne 4 ]; then
  echo "usage: $0 <tag> <sha> <owner/repo> <asset-dir>" >&2
  exit 64
fi
tag="$1"
sha="$2"
repo="$3"
asset_dir="$4"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
policy=(
  --repo "$repo"
  --source-ref "refs/tags/${tag}"
  --source-digest "$sha"
  --signer-workflow "${repo}/.github/workflows/release.yml"
  --deny-self-hosted-runners
)
names="$(python3 "$here/release-payload.py" attested-names "$tag")"
assets=()
while IFS= read -r name; do
  assets+=("$name")
done <<<"$names"
for name in "${assets[@]}"; do
  test -f "$asset_dir/$name"
  gh attestation verify "$asset_dir/$name" "${policy[@]}" >/dev/null
done

# The executable each archive installs: equal to its manifest line, and
# attested on its own, so an installed `nika` verifies without its archive.
python3 "$here/release-payload.py" check-binaries "$tag" "$asset_dir"
scratch="$(mktemp -d)"
trap 'rm -r "$scratch"' EXIT
for name in "${assets[@]}"; do
  case "$name" in *.tar.gz) ;; *) continue ;; esac
  unpacked="$scratch/${name%.tar.gz}"
  mkdir "$unpacked"
  tar -xzf "$asset_dir/$name" -C "$unpacked" nika
  gh attestation verify "$unpacked/nika" "${policy[@]}" >/dev/null
done
