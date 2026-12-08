#!/usr/bin/env bash
# render-notes.sh: the curated release body: What · Install · Verify · Provenance.
#
# The generated PR list (`gh release create --generate-notes`) is a good index
# and a bad front page: a reader landing on a release should see what shipped,
# how to install it, and how to PROVE the artifact they hold is the artifact
# CI built: before the merge log. This script renders that front page; the
# workflow passes it via `--notes-file` and keeps `--generate-notes`, so the
# full PR list still rides at the bottom (gh prepends provided notes to the
# generated ones: the index survives, the story leads).
#
# The What section reads CHANGELOG.md: the same section git-cliff maintains ·
# so the release body and the changelog can never tell two stories. An empty
# or missing section degrades to the compare link, never to silence.
#
# Usage: render-notes.sh vX.Y.Z            (from the repo root)
# Stdout is the markdown body. No network, no mutation: pure projection.
set -euo pipefail

tag="${1:?usage: render-notes.sh vX.Y.Z}"
version="${tag#v}"
repo="${GITHUB_REPOSITORY:-nika-open/nika}"

# ── What: the CHANGELOG section between this version's header and the next `## [`
what="$(awk -v ver="$version" '
  index($0, "## [" ver "]") == 1 { grab = 1; next }
  grab && /^## \[/ { exit }
  grab { print }
' CHANGELOG.md)"
# strip leading blank lines; trailing ones are harmless in markdown
what="$(printf '%s\n' "$what" | sed -e '/[^[:space:]]/,$!d')"
# The preceding trim already makes an all-whitespace section empty. Avoid
# repeatedly removing characters from a large release in Bash itself.
if [ -z "$what" ]; then
  what="Curated notes pending for this tag: the full diff: https://github.com/${repo}/compare/$(git describe --tags --abbrev=0 "${tag}^" 2>/dev/null || echo "v0.90.0")..${tag}"
fi
# GitHub rejects release bodies above 125,000 characters. Keep the complete
# changelog in the tagged tree and leave room for the generated PR index.
# Count bytes conservatively, and link the whole section rather than cutting
# through a Markdown fence or silently dropping the end of a change.
if [ "$(printf '%s' "$what" | wc -c | tr -d ' ')" -gt 64000 ]; then
  intro="$(printf '%s\n' "$what" | awk '/^### / { stop = 1 } !stop { print }')"
  if [ "$(printf '%s' "$intro" | wc -c | tr -d ' ')" -gt 16000 ]; then
    intro=""
  fi
  what="${intro}

Read the [complete changes for ${tag}](https://github.com/${repo}/blob/${tag}/CHANGELOG.md). The full changelog is preserved in this release's source tree; the pull request index follows below."
fi

# The image is named by its digest. The digest is proven only late in the
# release run, so the notes carry this slot and finalize-release.sh fills it
# while the release is still a draft.
image="ghcr.io/${repo}"
image_digest='NIKA_IMAGE_DIGEST'

# A prerelease is installed by its version only: Homebrew and the default
# install script deliver the latest stable release, never this one.
case "$version" in
  *-*)
    install="This is a pre-release. Homebrew and the default install script install the latest
stable release, not this one; pin this version instead:

\`\`\`sh
curl -LsSf https://nika.sh/install.sh | sh -s -- --version ${version}
docker run --rm ${image}:${version}@${image_digest} --version
\`\`\`"
    ;;
  *)
    install="\`\`\`sh
brew install nika-open/tap/nika              # macOS · Linux
curl -LsSf https://nika.sh/install.sh | sh   # script install
docker run --rm ${image}:${version}@${image_digest} --version
\`\`\`"
    ;;
esac

cat <<EOF
## What

${what}

## Install

${install}

Tarballs below: macOS arm64 / x64 · Linux x64 / arm64, with \`SHA256SUMS\` for
the archives and \`BINARY-SHA256SUMS\` for the \`nika\` executable each one installs.

## Verify: four independent proofs

\`\`\`sh
# 1 · release: published immutable, every asset covered by GitHub's release attestation
gh release verify ${tag} --repo ${repo}
gh release verify-asset ${tag} nika-<platform>-${version}.tar.gz --repo ${repo}

# 2 · build provenance: the archive, the checksum manifests and the installed executable
gh attestation verify nika-<platform>-${version}.tar.gz --repo ${repo}
gh attestation verify SHA256SUMS --repo ${repo}
sha256sum -c SHA256SUMS --ignore-missing     # macOS: shasum -a 256 -c
gh attestation verify "\$(command -v nika)" --repo ${repo}

# 3 · SLSA provenance: the intoto asset, verifiable offline
slsa-verifier verify-artifact nika-<platform>-${version}.tar.gz \\
  --provenance-path multiple.intoto.jsonl \\
  --source-uri github.com/${repo} --source-tag ${tag}

# 4 · container image, named by digest
gh attestation verify oci://${image}@${image_digest} --repo ${repo}
\`\`\`

## Provenance

Built from tag \`${tag}\` by [\`release.yml\`](https://github.com/${repo}/blob/${tag}/.github/workflows/release.yml)
on GitHub-hosted runners. This release is immutable: its tag and assets cannot
change after publication. Provenance is published three ways: GitHub's release
attestation (proof 1), GitHub's build attestation of the archives, both checksum
manifests, each executable and the image (proofs 2 and 4), and the SLSA
generator's \`multiple.intoto.jsonl\` release asset (proof 3). The release itself
is a claim on the machine-verified timeline: https://nika.sh/timeline
EOF
