#!/usr/bin/env bash
# next-tag-project still judges the claims after the changelog fold.
#
# RELEASING step 1 folds `changelog.d/` into `## [<version>]`, and step 4
# then asks what the tag would claim. Read only from `[Unreleased]` and the
# fragments, the 0.126.0 rehearsal judged 0 claims instead of 58. This proves
# the projection reads the section of the workspace version once the fold
# emptied the others, and still prefers `[Unreleased]` while it holds claims.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
ENGINE="$(mktemp -d)"
trap 'rm -rf "$ENGINE"' EXIT

fail() {
  printf 'next-tag-folded.test: %s\n' "$1" >&2
  exit 1
}

mkdir -p "$ENGINE/.github/workflows"
cat >"$ENGINE/Cargo.toml" <<'EOF'
[workspace]
members = []

[workspace.package]
version = "0.200.0"
EOF
cat >"$ENGINE/.github/workflows/release.yml" <<'EOF'
jobs:
  build:
    steps:
      - run: cargo build --release --features metal
EOF
write_changelog() {
  cat >"$ENGINE/CHANGELOG.md" <<EOF
# Changelog

## [Unreleased]
$1
## [0.200.0](https://example.invalid/compare/v0.199.0..v0.200.0) - 2026-12-11

### Added

- **Seats.** Agents run on the access-harness lane.
- **A second claim.** Nothing about the build line.

## [0.199.0](https://example.invalid/compare/v0.198.0..v0.199.0) - 2026-12-01

- **An older claim.** The harness access class, already shipped.
EOF
}

project() {
  bash "$ROOT/scripts/ci/next-tag-project.sh" --repo "$ENGINE" --check
}

# Folded: the claims of 0.200.0 are judged, and the harness one is unproven.
write_changelog ""
if out="$(project)"; then
  fail "a folded harness claim passed --check: $out"
fi
grep -qF 'CHANGELOG claims  2 bullet(s) in [0.200.0]' <<<"$out" \
  || fail "the folded section was not the one judged: $out"
grep -qF 'CHANGELOG [0.200.0] names the harness' <<<"$out" \
  || fail "the unproven row does not name the folded section: $out"

# Before the fold, `[Unreleased]` is judged and the released sections are not.
write_changelog $'\n- **Unreleased.** A plain claim.\n'
out="$(project)" || fail "an unreleased plain claim failed --check: $out"
grep -qF 'CHANGELOG claims  1 bullet(s) in [Unreleased]' <<<"$out" \
  || fail "[Unreleased] was not the section judged: $out"

echo 'next-tag-folded.test: PASS'
