#!/usr/bin/env bash
# Regression proof for the release-wave composition and carrier contract.
set -euo pipefail

# A test that runs git must not let the CALLER'S git environment redirect it.
# `git -C` scopes the directory, never the index: an inherited GIT_INDEX_FILE
# (or GIT_DIR / GIT_WORK_TREE) points this test's own fixture commits at the
# repository it was invoked from — measured as a `fixture` commit riding a
# real branch while the test printed PASS (issue 1237). Hooks export these.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX GIT_COMMON_DIR \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_NAMESPACE \
  GIT_QUARANTINE_PATH

# The same holds for cargo: the CALLER'S `cargo` must not decide where this
# test may run it. Every cargo below (and in the release scripts it drives)
# works inside this test's own temporary fixtures, and a session hook puts a
# `cargo` shim first on PATH that refuses any directory without a claimed
# lane — measured as a FAIL under the pre-push hook while the very same test
# passed when run alone. Resolve the toolchain's real cargo once and put its
# directory first, so the fixtures see the toolchain itself, never a shim.
if command -v rustup >/dev/null 2>&1; then
  TOOLCHAIN_CARGO="$(rustup which cargo)"
else
  TOOLCHAIN_CARGO="$(command -v cargo)"
fi
PATH="$(dirname "$TOOLCHAIN_CARGO"):$PATH"
export PATH

# Snapshot the repository the test was invoked from, if any, so the exit trap
# can prove the run never touched it. The tree may legitimately be dirty
# before the run; the contract is equality, not emptiness.
CALLER_ROOT="$(git rev-parse --show-toplevel 2>/dev/null || true)"
CALLER_HEAD=""
CALLER_STATUS=""
if [ -n "$CALLER_ROOT" ]; then
  CALLER_HEAD="$(git -C "$CALLER_ROOT" rev-parse HEAD)"
  CALLER_STATUS="$(git -C "$CALLER_ROOT" status --porcelain)"
fi

verify_caller_untouched() {
  [ -n "$CALLER_ROOT" ] || return 0
  if [ "$(git -C "$CALLER_ROOT" rev-parse HEAD)" != "$CALLER_HEAD" ]; then
    printf 'release-tooling.test: FAIL · the test moved HEAD in %s\n' \
      "$CALLER_ROOT" >&2
    exit 1
  fi
  if [ "$(git -C "$CALLER_ROOT" status --porcelain)" != "$CALLER_STATUS" ]; then
    printf 'release-tooling.test: FAIL · the test wrote into %s\n' \
      "$CALLER_ROOT" >&2
    exit 1
  fi
}

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
TEST_ROOT="$(mktemp -d)"
FIXTURE="$TEST_ROOT/clean"
DIRTY_FIXTURE="$TEST_ROOT/dirty"
ROLLBACK_FIXTURE="$TEST_ROOT/rollback"
PREVIEW_FIXTURE="$TEST_ROOT/preview"
trap 'rm -rf "$TEST_ROOT"; verify_caller_untouched' EXIT

fail() {
  printf 'release-tooling.test: %s\n' "$1" >&2
  exit 1
}

mkdir -p \
  "$FIXTURE/.agents/plugins/nika/.antigravity-plugin" \
  "$FIXTURE/.agents/plugins/nika/.claude-plugin" \
  "$FIXTURE/.agents/plugins/nika/.codex-plugin" \
  "$FIXTURE/.agents/plugins/nika/.cursor-plugin" \
  "$FIXTURE/.claude" \
  "$FIXTURE/changelog.d" \
  "$FIXTURE/crates/nika-acp/src" \
  "$FIXTURE/crates/nika-core/src" \
  "$FIXTURE/fuzz/src"

cat >"$FIXTURE/Cargo.toml" <<'EOF'
[workspace]
members = ["crates/nika-core"]
exclude = ["crates/nika-acp", "fuzz"]
resolver = "2"

[workspace.package]
version = "0.114.0"
EOF
cat >"$FIXTURE/crates/nika-core/Cargo.toml" <<'EOF'
[package]
name = "nika-core"
version.workspace = true
edition = "2021"
EOF
printf '' >"$FIXTURE/crates/nika-core/src/lib.rs"
cat >"$FIXTURE/crates/nika-acp/Cargo.toml" <<'EOF'
[package]
name = "nika-acp"
version = "0.114.0"
edition = "2021"

[dependencies]
nika-core = { path = "../nika-core", version = "0.114.0" }

# Numbers that are not the engine's: the sweep moves internal pins only,
# and a line-start `version` only in `[package]`.
[package.metadata.fixture]
external = { version = "0.11.1" }

[package.metadata.fixture.dotted]
version = "0.11.1"
EOF
printf '' >"$FIXTURE/crates/nika-acp/src/lib.rs"
cat >"$FIXTURE/fuzz/Cargo.toml" <<'EOF'
[package]
name = "nika-fuzz"
version = "0.0.0"
edition = "2021"

[dependencies]
nika-core = { path = "../crates/nika-core" }
EOF
printf '' >"$FIXTURE/fuzz/src/lib.rs"

cargo generate-lockfile -q --manifest-path "$FIXTURE/Cargo.toml"
cargo generate-lockfile -q --manifest-path "$FIXTURE/fuzz/Cargo.toml"
cargo generate-lockfile -q --manifest-path "$FIXTURE/crates/nika-acp/Cargo.toml"

cat >"$FIXTURE/CHANGELOG.md" <<'EOF'
# Changelog

## [Unreleased]

One file per change under [`changelog.d/`](changelog.d/).

## [0.114.0](https://github.com/nika-open/nika/compare/v0.113.0..v0.114.0) - 2026-08-23
EOF
printf '%s\n' '- **Release composition.** One fragment becomes one release bullet.' \
  >"$FIXTURE/changelog.d/1.changed.md"
printf '%s\n' '# Changelog fragments' >"$FIXTURE/changelog.d/README.md"
cat >"$FIXTURE/.agents/plugins/nika/CHANGELOG.md" <<'EOF'
# Nika kit changelog

## 0.114.0 — 2026-08-23
EOF
for manifest in \
  "$FIXTURE/.agents/plugins/nika/plugin.json" \
  "$FIXTURE/.agents/plugins/nika/.antigravity-plugin/plugin.json" \
  "$FIXTURE/.agents/plugins/nika/.claude-plugin/plugin.json" \
  "$FIXTURE/.agents/plugins/nika/.codex-plugin/plugin.json" \
  "$FIXTURE/.agents/plugins/nika/.cursor-plugin/plugin.json"; do
  printf '%s\n' '{"version": "0.114.0"}' >"$manifest"
done
printf '%s\n' 'RUN curl https://example.invalid/install.sh | sh -s -- v=0.114.0' \
  >"$FIXTURE/Dockerfile"
# Backticks are the literal Markdown carrier.
# shellcheck disable=SC2016
printf '%s\n' '| workspace | v0.114.0 |' '| branch | `chore/release-0.114.0` |' \
  >"$FIXTURE/ROADMAP.md"
cp "$FIXTURE/ROADMAP.md" "$FIXTURE/.claude/CLAUDE.md"

git -C "$FIXTURE" init -q
git -C "$FIXTURE" add changelog.d/1.changed.md changelog.d/README.md
git -C "$FIXTURE" -c user.name=fixture -c user.email=fixture@example.invalid \
  commit -q -m fixture

cp -R "$FIXTURE" "$DIRTY_FIXTURE"
cp -R "$FIXTURE" "$ROLLBACK_FIXTURE"
cp -R "$FIXTURE" "$PREVIEW_FIXTURE"

tree_digest() {
  local repo="$1"
  find "$repo" -path "$repo/.git" -prune -o -type f -print \
    | LC_ALL=C sort \
    | while IFS= read -r path; do shasum -a 256 "$path"; done \
    | shasum -a 256 | awk '{print $1}'
}

engine_headings() {
  grep -c '^## \[0\.115\.0\]' "$1/CHANGELOG.md" || true
}

kit_headings() {
  grep -c '^## 0\.115\.0 — ' "$1/.agents/plugins/nika/CHANGELOG.md" || true
}

# Dry -> apply -> immediate retry is one idempotent operation. The dry pass
# must be byte-inert, and neither apply nor retry may duplicate either heading.
before_dry="$(tree_digest "$FIXTURE")"
CARGO_NET_OFFLINE=true SPN_WAVE_REPO="$FIXTURE" \
  bash "$ROOT/scripts/release/wave-sweep.sh" 0.115.0 --dry >/dev/null
[ "$(tree_digest "$FIXTURE")" = "$before_dry" ] \
  || fail 'a dry sweep changed the fixture tree'
[ "$(engine_headings "$FIXTURE")" -eq 0 ] \
  || fail 'a dry sweep created an engine heading'
[ "$(kit_headings "$FIXTURE")" -eq 0 ] \
  || fail 'a dry sweep created a kit heading'

CARGO_NET_OFFLINE=true SPN_WAVE_REPO="$FIXTURE" \
  bash "$ROOT/scripts/release/wave-sweep.sh" 0.115.0 >/dev/null

[ "$(engine_headings "$FIXTURE")" -eq 1 ] \
  || fail 'a release sweep must create exactly one engine release heading'
[ "$(kit_headings "$FIXTURE")" -eq 1 ] \
  || fail 'a release sweep must create exactly one kit release heading'
[ ! -e "$FIXTURE/changelog.d/1.changed.md" ] \
  || fail 'a release sweep must consume the folded fragments'
grep -q '^D' < <(git -C "$FIXTURE" diff --cached --name-status -- changelog.d/1.changed.md) \
  || fail 'a release sweep must stage each consumed fragment deletion'
grep -qF 'nika-core = { path = "../nika-core", version = "0.115.0" }' \
  "$FIXTURE/crates/nika-acp/Cargo.toml" \
  || fail 'a release sweep did not move an internal pin'
grep -qF 'external = { version = "0.11.1" }' "$FIXTURE/crates/nika-acp/Cargo.toml" \
  || fail 'a release sweep rewrote a version that is not the engine'"'"'s'
grep -qxF 'version = "0.11.1"' \
  <<<"$(grep -A1 -F '[package.metadata.fixture.dotted]' "$FIXTURE/crates/nika-acp/Cargo.toml")" \
  || fail 'a release sweep rewrote the version of a dotted table'

CARGO_NET_OFFLINE=true SPN_WAVE_REPO="$FIXTURE" \
  bash "$ROOT/scripts/release/wave-sweep.sh" 0.115.0 >/dev/null
[ "$(engine_headings "$FIXTURE")" -eq 1 ] \
  || fail 'an immediate retry duplicated the engine heading'
[ "$(kit_headings "$FIXTURE")" -eq 1 ] \
  || fail 'an immediate retry duplicated the kit heading'
if SPN_CHANGELOG_REPO="$FIXTURE" \
  bash "$ROOT/scripts/release/changelog-assemble.sh" --fold 0.115.0 \
  >"$FIXTURE/direct-retry.out" 2>&1; then
  fail 'the fragment assembler accepted an existing exact release heading'
fi
grep -q 'already exists' "$FIXTURE/direct-retry.out" \
  || fail 'the fragment assembler did not name the duplicate-heading refusal'
[ "$(engine_headings "$FIXTURE")" -eq 1 ] \
  || fail 'a refused direct fold changed the engine heading count'

# A valid local edit belongs to the bullet that is folded. Consuming that
# tracked fragment must stage its deletion without refusing after the heading
# has already been written.
printf '%s\n' '  locally refined before the release fold.' \
  >>"$DIRTY_FIXTURE/changelog.d/1.changed.md"
CARGO_NET_OFFLINE=true SPN_WAVE_REPO="$DIRTY_FIXTURE" \
  bash "$ROOT/scripts/release/wave-sweep.sh" 0.115.0 >/dev/null
[ "$(engine_headings "$DIRTY_FIXTURE")" -eq 1 ] \
  || fail 'a locally refined fragment did not produce exactly one engine heading'
[ "$(kit_headings "$DIRTY_FIXTURE")" -eq 1 ] \
  || fail 'a locally refined fragment did not produce exactly one kit heading'
grep -q 'locally refined before the release fold' "$DIRTY_FIXTURE/CHANGELOG.md" \
  || fail 'the fold lost the valid local fragment refinement'
grep -q '^D' < <(git -C "$DIRTY_FIXTURE" diff --cached --name-status -- changelog.d/1.changed.md) \
  || fail 'the locally refined fragment deletion was not staged'

# An injected failure immediately after the changelog rewrite must restore the
# changelog, every fragment byte, and the index. A normal retry then completes
# once, without a self-compare link or a duplicate engine/kit heading.
printf '%s\n' '  locally refined before the injected failure.' \
  >>"$ROLLBACK_FIXTURE/changelog.d/1.changed.md"
rollback_changelog="$(shasum -a 256 "$ROLLBACK_FIXTURE/CHANGELOG.md" | awk '{print $1}')"
rollback_index="$(git -C "$ROLLBACK_FIXTURE" rev-parse --git-path index)"
case "$rollback_index" in
  /*) ;;
  *) rollback_index="$ROLLBACK_FIXTURE/$rollback_index" ;;
esac
rollback_index_digest="$(shasum -a 256 "$rollback_index" | awk '{print $1}')"
if CARGO_NET_OFFLINE=true SPN_CHANGELOG_FAIL_AFTER_WRITE=1 \
  SPN_WAVE_REPO="$ROLLBACK_FIXTURE" \
  bash "$ROOT/scripts/release/wave-sweep.sh" 0.115.0 >/dev/null 2>&1; then
  fail 'the injected post-rewrite failure unexpectedly succeeded'
fi
[ "$(shasum -a 256 "$ROLLBACK_FIXTURE/CHANGELOG.md" | awk '{print $1}')" = \
  "$rollback_changelog" ] || fail 'a failed fold did not restore CHANGELOG.md'
[ "$(shasum -a 256 "$rollback_index" | awk '{print $1}')" = \
  "$rollback_index_digest" ] || fail 'a failed fold did not restore the git index'
[ "$(engine_headings "$ROLLBACK_FIXTURE")" -eq 0 ] \
  || fail 'a failed fold left an engine heading behind'
[ "$(kit_headings "$ROLLBACK_FIXTURE")" -eq 0 ] \
  || fail 'a failed fold left a kit heading behind'
grep -q 'locally refined before the injected failure' \
  "$ROLLBACK_FIXTURE/changelog.d/1.changed.md" \
  || fail 'a failed fold did not restore the locally modified fragment'
if grep -q '^D' < <(git -C "$ROLLBACK_FIXTURE" diff --cached --name-status -- changelog.d/1.changed.md); then
  fail 'a failed fold left the fragment deletion staged'
fi

CARGO_NET_OFFLINE=true SPN_WAVE_REPO="$ROLLBACK_FIXTURE" \
  bash "$ROOT/scripts/release/wave-sweep.sh" 0.115.0 >/dev/null
[ "$(engine_headings "$ROLLBACK_FIXTURE")" -eq 1 ] \
  || fail 'retry after rollback did not create exactly one engine heading'
[ "$(kit_headings "$ROLLBACK_FIXTURE")" -eq 1 ] \
  || fail 'retry after rollback did not create exactly one kit heading'
if grep -q 'compare/v0\.115\.0\.\.v0\.115\.0' "$ROLLBACK_FIXTURE/CHANGELOG.md"; then
  fail 'retry after rollback created a self-compare release link'
fi

for lock in Cargo.lock fuzz/Cargo.lock crates/nika-acp/Cargo.lock; do
  awk '
    /^name = "nika-core"$/ { found=1; next }
    found && /^version = / { gsub(/"/, "", $3); exit($3 == "0.115.0" ? 0 : 1) }
    END { if (!found) exit 1 }
  ' "$FIXTURE/$lock" || fail "$lock did not move nika-core to 0.115.0"
done

uniform="$(SPN_VERSION_REPO="$FIXTURE" bash "$ROOT/scripts/ci/check-version-uniform.sh")"
grep -q 'locks 3/3' <<<"$uniform" \
  || fail 'the uniformity verdict must disclose all three checked lock families'

perl -0pi -e 's/(name = "nika-core"\nversion = ")0\.115\.0/${1}0.114.0/' \
  "$FIXTURE/crates/nika-acp/Cargo.lock"
if SPN_VERSION_REPO="$FIXTURE" bash "$ROOT/scripts/ci/check-version-uniform.sh" \
  >"$FIXTURE/uniform.out" 2>&1; then
  fail 'the uniformity gate accepted a stale excluded-crate lock'
fi
grep -q 'crates/nika-acp/Cargo.lock disagrees' "$FIXTURE/uniform.out" \
  || fail 'the uniformity failure did not name the stale excluded-crate lock'

# A 0.x preview (`-preview.N`) is a semver prerelease every release gate takes:
# the sweep folds it into its own heading, and the uniformity gate and the
# version surfaces (run on the fixture through a copy) agree on it.
CARGO_NET_OFFLINE=true SPN_WAVE_REPO="$PREVIEW_FIXTURE" \
  bash "$ROOT/scripts/release/wave-sweep.sh" 0.115.0-preview.1 >/dev/null \
  || fail 'the release sweep refused a preview version'
grep -q '^## \[0\.115\.0-preview\.1\]' "$PREVIEW_FIXTURE/CHANGELOG.md" \
  || fail 'a preview sweep did not fold into its own heading'
SPN_VERSION_REPO="$PREVIEW_FIXTURE" bash "$ROOT/scripts/ci/check-version-uniform.sh" \
  >/dev/null || fail 'the uniformity gate refused a preview version'
mkdir -p "$PREVIEW_FIXTURE/scripts/hygiene"
cp "$ROOT/scripts/hygiene/check-version-surfaces.sh" "$PREVIEW_FIXTURE/scripts/hygiene/"
bash "$PREVIEW_FIXTURE/scripts/hygiene/check-version-surfaces.sh" >/dev/null \
  || fail 'the version surfaces refused a preview version'

grep -q 'crates/nika-acp/Cargo.lock' "$ROOT/RELEASING.md" \
  || fail 'the canonical carrier list omits crates/nika-acp/Cargo.lock'
grep -q 'before declaring the release complete' "$ROOT/RELEASING.md" \
  || fail 'the ceremony does not say when the timeline record closes the release'
concurrency_block="$(sed -n '/^concurrency:/,/^env:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -Fqx '  group: nika-release-train' <<<"$concurrency_block" \
  || fail 'live and replay release trains do not share one publication lane'
if grep -Eq 'github\.event\.inputs\.tag|github\.ref_name' <<<"$concurrency_block"; then
  fail 'release concurrency is still partitioned by tag'
fi
grep -Fqx '  cancel-in-progress: false' <<<"$concurrency_block" \
  || fail 'the release workflow may cancel a train after an irreversible write'
coordinate_job="$(sed -n '/^  coordinate:/,/^  build:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'WORKFLOW_REF:.*github.ref' <<<"$coordinate_job" \
  || fail 'manual replay does not inspect the selected workflow ref'
grep -q 'refs/heads/main' <<<"$coordinate_job" \
  || fail 'manual replay does not require the current main workflow guards'
grep -q 'TAG:.*github.event.inputs.tag.*github.ref_name' <<<"$coordinate_job" \
  || fail 'the first release gate does not select the publication tag'
grep -q 'scripts/release/check-release-tag.sh' <<<"$coordinate_job" \
  || fail 'the first release gate bypasses the canonical coordinate validator'
grep -q 'refs/tags/.*\^{}' <<<"$coordinate_job" \
  || fail 'the first release gate does not peel the selected tag'
grep -q 'github.sha' <<<"$coordinate_job" \
  || fail 'tag push does not bind the peeled commit to github.sha'
# The GitHub context is matched literally.
# shellcheck disable=SC2016
grep -q 'ref: \${{ github.workflow_sha }}' <<<"$coordinate_job" \
  || fail 'the first release gate does not use the workflow commit validator'
grep -q 'persist-credentials: false' <<<"$coordinate_job" \
  || fail 'the read-only release-coordinate checkout persists credentials'
build_job="$(sed -n '/^  build:/,/^  release-draft:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q '^    needs: coordinate' <<<"$build_job" \
  || fail 'release builds can bypass the replay workflow-ref guard'
# The GitHub context is matched literally.
# shellcheck disable=SC2016
grep -q 'ref: \${{ needs.coordinate.outputs.sha }}' <<<"$build_job" \
  || fail 'release builders do not consume the frozen commit sha'
for tag in v1.0.0 v1.0.0-rc.1 v0.123.0-preview.1 v0.80.0-alpha.1; do
  bash "$ROOT/scripts/release/check-release-tag.sh" "$tag" \
    || fail "canonical publication coordinate $tag was refused"
done
for tag in latest v1.0.0-rc.01 v1.0.0+build v01.0.0; do
  if bash "$ROOT/scripts/release/check-release-tag.sh" "$tag" \
    >"$TEST_ROOT/tag-check.out" 2>&1; then
    fail "non-canonical publication coordinate $tag passed the first gate"
  fi
  grep -Fq "invalid canonical semver tag: $tag" "$TEST_ROOT/tag-check.out" \
    || fail "the first gate did not explain the rejected coordinate $tag"
done
grep -q -- '--ref main' "$ROOT/RELEASING.md" \
  || fail 'the canonical replay ceremony does not select current guards'
grep -q -- '--ref main' "$ROOT/docs/RELEASING.md" \
  || fail 'the public replay guide does not select current guards'
grep -Fq '[RELEASING.md at the repository root](../RELEASING.md)' "$ROOT/docs/RELEASING.md" \
  || fail 'the secondary release page must point to the canonical ceremony'
grep -Fq 'not a second executable release recipe' "$ROOT/docs/RELEASING.md" \
  || fail 'the secondary release page must identify its index-only authority'
if grep -Eq 'git tag --sort|release renames the seed|git subtree split|npm publish --access' \
  "$ROOT/docs/RELEASING.md"; then
  fail 'the release index revives a retired identity or publication recipe'
fi
for label in \
  org.opencontainers.image.revision \
  org.opencontainers.image.version \
  org.opencontainers.image.source; do
  grep -q "$label" "$ROOT/.github/workflows/release.yml" \
    || fail "the release image omits OCI label $label"
done
if grep -q -- '--clobber' "$ROOT/.github/workflows/release.yml"; then
  fail 'the release workflow can overwrite bytes under an occupied asset name'
fi
release_job="$(sed -n '/^  release-draft:/,/^  native-attest:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'prepare-draft-release.sh' <<<"$release_job" \
  || fail 'the GitHub release is not prepared through the immutable-id draft guard'
if grep -q 'target_commitish' "$ROOT/scripts/release/read-release-state.sh" \
  "$ROOT/scripts/release/resolve-release-tag.sh"; then
  fail 'existing release identity still trusts target_commitish'
fi
native_attest_job="$(sed -n '/^  native-attest:/,/^  provenance:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q "if: github.event_name == 'push'" <<<"$native_attest_job" \
  || fail 'native attestations can be regenerated by manual replay'
grep -q 'actions/attest-build-provenance@' <<<"$native_attest_job" \
  || fail 'native archive attestations are not generated'
if grep -q '^      contents: write' <<<"$native_attest_job"; then
  fail 'native attestation generation receives release-write authority'
fi
if grep -q 'discussion-category' <<<"$release_job"; then
  fail 'the draft preparer starts a discussion before finalization'
fi
npm_publish_job="$(sed -n '/^  npm-wasm-publish:/,/^  docker:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'actions/checkout@' <<<"$npm_publish_job" \
  || fail 'the isolated npm publish job cannot access the immutable asset helper'
# The GitHub context is matched literally.
# shellcheck disable=SC2016
grep -q 'ref: \${{ github.workflow_sha }}' <<<"$npm_publish_job" \
  || fail 'a historical replay reads its helper from the old release tree'
grep -q 'npm-publish-immutable.sh' <<<"$npm_publish_job" \
  || fail 'the npm publish job bypasses exact SRI convergence'
grep -q 'persist-credentials: false' <<<"$npm_publish_job" \
  || fail 'the elevated npm publish checkout persists its write credential'
grep -q "if: github.event_name == 'push'" <<<"$npm_publish_job" \
  || fail 'the npm tarball attestation can run on manual replay'
provenance_job="$(sed -n '/^  provenance:/,/^  provenance-publish:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'upload-assets: false' <<<"$provenance_job" \
  || fail 'the upstream SLSA uploader can delete and replace occupied provenance'
# GitHub validates a reusable workflow's nested job permissions when the
# workflow is CALLED, before `upload-assets: false` skips the uploader: the
# generator declares `contents: write` on that job, so the caller must grant
# it — v0.117.0 died at startup on `contents: read` (#1419). The authority
# stays idle by construction (the uploader never runs) and the isolated
# converge job owns every release upload.
grep -q '^      contents: write' <<<"$provenance_job" \
  || fail 'the SLSA generator call grants less than its nested upload-assets job declares (startup_failure · #1419)'
if grep -q '^      contents: read' <<<"$provenance_job"; then
  fail 'a read-only grant on the SLSA generator call fails at startup (#1419)'
fi
grep -q "if: github.event_name == 'push'" <<<"$provenance_job" \
  || fail 'manual replay can generate branch-context provenance for an old tag'
provenance_publish_job="$(sed -n '/^  provenance-publish:/,/^  provenance-replay-check:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'verify-slsa-provenance.sh' <<<"$provenance_publish_job" \
  || fail 'push provenance is not cryptographically source/subject verified'
grep -q '^      contents: read' <<<"$provenance_publish_job" \
  || fail 'push provenance verification lacks read-only contents authority'
if grep -q '^      contents: write\|upload-assets-immutable.sh' <<<"$provenance_publish_job"; then
  fail 'push provenance verification retains release-asset write authority'
fi
provenance_replay_job="$(sed -n '/^  provenance-replay-check:/,/^  provenance-result:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'verify-slsa-provenance.sh' <<<"$provenance_replay_job" \
  || fail 'prior-run provenance verification trusts non-empty bytes only'
[ "$(grep -c 'slsa-framework/slsa-verifier/actions/installer@ea584f4502babc6f60d9bc799dbbb13c1caa9ee6' \
  "$ROOT/.github/workflows/release.yml")" -eq 3 ] \
  || fail 'the official SLSA verifier installer SHA is not pinned in all three judges'
provenance_result_job="$(sed -n '/^  provenance-result:/,/^  bump-formula:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'if: always()' <<<"$provenance_result_job" \
  || fail 'event-specific provenance results can be hidden by skipped needs'
grep -q 'PUSH_RESULT' <<<"$provenance_result_job" \
  || fail 'push provenance result is not selected explicitly'
grep -q 'REPLAY_RESULT' <<<"$provenance_result_job" \
  || fail 'replay provenance result is not selected explicitly'
assets_job="$(sed -n '/^  release-assets-converge:/,/^  release-final-proof:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q '^      contents: write' <<<"$assets_job" \
  || fail 'asset convergence lacks release write authority'
# The GitHub context is matched literally.
# shellcheck disable=SC2016
grep -q 'ref: \${{ github.workflow_sha }}' <<<"$assets_job" \
  || fail 'asset convergence does not use workflow-SHA first-party tooling'
grep -q 'release-assets-barrier.sh' <<<"$assets_job" \
  || fail 'asset convergence does not go through the exact named-asset helper'
grep -q 'release-payload.py names' <<<"$assets_job" \
  || fail 'asset convergence does not read the one source of asset names'
grep -q 'RELEASE_ID:.*needs.release-draft.outputs.release-id' <<<"$assets_job" \
  || fail 'asset convergence does not receive the immutable release ID'
grep -q 'RELEASE_SHA:.*needs.release-draft.outputs.sha' <<<"$assets_job" \
  || fail 'asset convergence does not receive the resolved release SHA'
# Shell variables are matched literally in the workflow source.
# shellcheck disable=SC2016
grep -q 'stage "\$REPO" "\$RELEASE_ID" "\$TAG" "\$RELEASE_SHA"' <<<"$assets_job" \
  || fail 'asset convergence does not stage against the immutable release identity'
# shellcheck disable=SC2016
grep -q 'verify "\$REPO" "\$RELEASE_ID" "\$TAG" "\$RELEASE_SHA"' <<<"$assets_job" \
  || fail 'asset convergence does not reverify the immutable release identity'
for artifact in release-payload release-provenance; do
  grep -q "$artifact" <<<"$assets_job" \
    || fail "asset convergence does not download ${artifact}"
done
if grep -q \
  'slsa-framework/\|verify-slsa-provenance.sh\|npm-publish-immutable.sh\|uses: docker/\|docker login\|^      packages:\|GHCR_TOKEN\|TAP_DEPLOY_KEY' <<<"$assets_job"; then
  fail 'asset convergence mixes release write authority with an external verifier or secret'
fi

final_proof_job="$(sed -n '/^  release-final-proof:/,/^  finalize:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q '^      - release-assets-converge' <<<"$final_proof_job" \
  || fail 'final proof does not depend on exact asset convergence'
grep -q '^      - native-attest' <<<"$final_proof_job" \
  || fail 'final proof does not account for tag-context native attestations'
grep -q '^      - oci-attest' <<<"$final_proof_job" \
  || fail 'final proof does not account for the tag-context image attestation'
grep -q '^      - provenance-result' <<<"$final_proof_job" \
  || fail 'final proof does not depend on provenance completion'
grep -q '^      - npm-wasm-publish' <<<"$final_proof_job" \
  || fail 'final proof does not depend on npm convergence'
grep -q '^      - oci-version' <<<"$final_proof_job" \
  || fail 'final proof can run before post-marker OCI convergence'
for permission in attestations contents packages; do
  grep -q "^      ${permission}: read" <<<"$final_proof_job" \
    || fail "final proof lacks read-only ${permission} authority"
done
if grep -q '^      [a-z-]*: write' <<<"$final_proof_job"; then
  fail 'final proof retains write authority'
fi
for proof in \
  verify-release-attestations.sh \
  verify-slsa-provenance.sh \
  npm-publish-immutable.sh \
  oci-coordinate-immutable.sh \
  verify-oci-payload.sh \
  verify-image-attestation.sh; do
  grep -q "$proof" <<<"$final_proof_job" \
    || fail "read-only final proof omits ${proof}"
done
grep -q 'sha256sum -c SHA256SUMS' <<<"$final_proof_job" \
  || fail 'read-only final proof omits checksum verification'
for artifact in release-payload release-provenance; do
  grep -q "$artifact" <<<"$final_proof_job" \
    || fail "read-only final proof does not download ${artifact}"
done

finalizer="$(sed -n '/^  finalize:/,/^  release-immutable-proof:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'if: always()' <<<"$finalizer" \
  || fail 'finalizer can be skipped by a failed prerequisite'
grep -q '^    needs: \[release-draft, release-final-proof, release-payload\]' <<<"$finalizer" \
  || fail 'finalizer does not depend on draft identity, selected payload and read-only proof'
grep -q '^      contents: write' <<<"$finalizer" \
  || fail 'finalizer lacks release write authority'
grep -q '^      discussions: write' <<<"$finalizer" \
  || fail 'finalizer lacks announcement authority'
if grep -q '^      attestations:\|^      packages:' <<<"$finalizer"; then
  fail 'finalizer retains attestation or package authority'
fi
grep -q 'finalize-release.sh' <<<"$finalizer" \
  || fail 'finalizer bypasses the idempotent release-ID transition helper'
grep -q 'transitioned:' <<<"$finalizer" \
  || fail 'finalizer does not expose whether this run published the draft'
for artifact in release-payload release-provenance; do
  grep -q "$artifact" <<<"$finalizer" \
    || fail "finalizer does not download ${artifact}"
done
if grep -q \
  'slsa-framework/\|verify-slsa-provenance.sh\|npm-publish-immutable.sh\|uses: docker/\|docker login\|GHCR_TOKEN' <<<"$finalizer"; then
  fail 'finalizer mixes release write authority with an external verifier or package token'
fi
grep -q 'unset TAP_DEPLOY_KEY' <<<"$finalizer" \
  || fail 'finalizer does not erase the deploy key after reducing it to readiness'
publish_step="$(printf '%s\n' "$finalizer" \
  | sed -n '/- name: Recheck GitHub state and publish once/,/- name: Record already-public replay/p')"
grep -q 'GH_TOKEN:.*github.token' <<<"$publish_step" \
  || fail 'finalizer helper lacks a step-local GitHub token'
grep -q 'TAP_READY:.*steps.tap.outputs.ready' <<<"$publish_step" \
  || fail 'finalizer helper does not receive boolean tap readiness'
for binding in ARTIFACTS PROVEN_DIGEST RELEASE_ID RELEASE_SHA REPO TAG; do
  grep -q "^          ${binding}:" <<<"$publish_step" \
    || fail "finalizer does not pass ${binding} through env"
done
publish_run="$(printf '%s\n' "$publish_step" | sed -n '/^        run: |/,/^      - name: Record/p')"
# The GitHub expression syntax is matched literally.
# shellcheck disable=SC2016
if grep -Fq '${{' <<<"$publish_run"; then
  fail 'finalizer interpolates a GitHub context directly into run'
fi
# Shell variables are matched literally in the workflow source.
# shellcheck disable=SC2016
grep -q '"\$REPO" "\$RELEASE_ID" "\$TAG" "\$RELEASE_SHA" "\$PROVEN_DIGEST"' <<<"$publish_run" \
  || fail 'finalizer does not pass quoted env bindings into the helper'
if grep -q 'TAP_DEPLOY_KEY\|GHCR_TOKEN\|IMAGE:\|npm\|docker\|slsa-verifier' <<<"$publish_step"; then
  fail 'finalizer helper receives a raw secret or external verifier surface'
fi
finalizer_helper="$(cat "$ROOT/scripts/release/finalize-release.sh")"
for proof in release-assets-barrier.sh read-release-state.sh release-digest-marker.sh; do
  grep -q "$proof" <<<"$finalizer_helper" \
    || fail "finalizer helper does not independently recheck ${proof}"
done
# Shell variables are matched literally in the helper source.
# shellcheck disable=SC2016
grep -q 'verify "\$repo" "\$release_id" "\$tag" "\$sha"' <<<"$finalizer_helper" \
  || fail 'finalizer does not bind asset verification to release ID and SHA'
grep -q 'sha256sum -c SHA256SUMS' <<<"$finalizer_helper" \
  || fail 'finalizer helper does not independently recheck the checksum manifest'
if grep -q \
  'verify-release-attestations.sh\|verify-slsa-provenance.sh\|npm-publish-immutable.sh\|oci-coordinate-immutable.sh\|verify-oci-payload.sh\|TAP_DEPLOY_KEY' <<<"$finalizer_helper"; then
  fail 'write-authority finalizer helper still executes an external verifier or receives the deploy key'
fi
asset_helper="$(cat "$ROOT/scripts/release/release-assets-barrier.sh")"
grep -q 'read-release-state.sh' <<<"$asset_helper" \
  || fail 'asset barrier does not revalidate immutable release identity'
# Shell variables are matched literally in the helper source.
# shellcheck disable=SC2016
grep -q 'releases/${release_id}/assets' <<<"$asset_helper" \
  || fail 'asset barrier census/upload is not release-ID scoped'
# shellcheck disable=SC2016
grep -q 'releases/assets/${asset_id}' <<<"$asset_helper" \
  || fail 'asset barrier download is not asset-ID scoped'
if grep -q 'gh release upload\|gh release download\|releases/tags/' <<<"$asset_helper"; then
  fail 'asset barrier still resolves a mutable tag for asset I/O'
fi
bump_job="$(sed -n '/^  bump-formula:/,/^  npm-wasm-pack:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q '^    needs: \[finalize, release-immutable-proof\]' <<<"$bump_job" \
  || fail 'Homebrew does not wait for the immutable publication receipt'
if grep -q 'needs.finalize.outputs.transitioned' <<<"$bump_job"; then
  fail 'post-public Homebrew recovery is still gated on this run finalizing'
fi
grep -q "!contains(needs.finalize.outputs.version, '-')" <<<"$bump_job" \
  || fail 'stable public replay cannot converge Homebrew'
grep -q 'assert-newest-public-stable.sh' <<<"$bump_job" \
  || fail 'Homebrew pointer can downgrade to an old public stable'
latest_job="$(sed -n '/^  move-latest:/,$p' "$ROOT/.github/workflows/release.yml")"
grep -q '^    needs: \[finalize, release-immutable-proof\]' <<<"$latest_job" \
  || fail 'GHCR latest does not wait for the immutable publication receipt'
if grep -q 'needs.finalize.outputs.transitioned' <<<"$latest_job"; then
  fail 'post-public latest recovery is still gated on this run finalizing'
fi
grep -q "!contains(needs.finalize.outputs.version, '-')" <<<"$latest_job" \
  || fail 'stable public replay cannot converge GHCR latest'
if grep -q "github.event_name == 'push'" <<<"$latest_job"; then
  fail 'GHCR latest still rejects a manual run that actually finalized'
fi
grep -q 'assert-newest-public-stable.sh' <<<"$latest_job" \
  || fail 'GHCR latest can downgrade to an old public stable'
grep -q 'converge-oci-pointer.sh' <<<"$latest_job" \
  || fail 'GHCR latest replay is not idempotent by digest'
grep -q 'GH_TOKEN:.*github.token' <<<"$latest_job" \
  || fail 'GHCR latest first-party gh calls lack GH_TOKEN'
docker_job="$(sed -n '/^  docker:/,/^  oci-proof:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'needs.release-draft.outputs.oci-digest' <<<"$docker_job" \
  || fail 'the digest builder does not consume the draft owner marker input'
grep -q '^      contents: read' <<<"$docker_job" \
  || fail 'the digest builder lacks contents read authority'
grep -q '^      packages: write' <<<"$docker_job" \
  || fail 'the digest builder lacks package write authority'
if grep -q '^      contents: write' <<<"$docker_job"; then
  fail 'the digest builder retains release-body write authority'
fi
if grep -q 'discover ' <<<"$docker_job"; then
  fail 'marker absence still adopts a pre-existing version coordinate'
fi
grep -q 'verify-oci-payload.sh' <<<"$docker_job" \
  || fail 'the candidate digest is not payload-bound before persistence'
proof_job="$(sed -n '/^  oci-proof:/,/^  oci-attest:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q '^    needs: \[release-draft, docker, release-payload\]' <<<"$proof_job" \
  || fail 'pre-marker OCI proof does not depend on digest construction'
grep -q '^      contents: read' <<<"$proof_job" \
  || fail 'pre-marker OCI proof lacks read-only contents authority'
grep -q '^      packages: read' <<<"$proof_job" \
  || fail 'pre-marker OCI proof lacks read-only package authority'
if grep -q '^      contents: write\|^      packages: write' <<<"$proof_job"; then
  fail 'pre-marker OCI proof retains write authority'
fi
grep -q 'verify-oci-payload.sh' <<<"$proof_job" \
  || fail 'pre-marker OCI proof does not compare stopped-container bytes'
oci_attest_job="$(sed -n '/^  oci-attest:/,/^  oci-marker:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q "^    if: github.event_name == 'push'" <<<"$oci_attest_job" \
  || fail 'the image attestation job is not limited to tag context'
# The GitHub context is matched literally.
# shellcheck disable=SC2016
grep -q 'subject-digest: \${{ needs.oci-proof.outputs.digest }}' <<<"$oci_attest_job" \
  || fail 'the image attestation does not name the read-only proven digest'
grep -q 'push-to-registry: false' <<<"$oci_attest_job" \
  || fail 'the image attestation writes to the image repository'
if grep -q '^      contents: write\|^      packages:\|uses: docker/' <<<"$oci_attest_job"; then
  fail 'the image attestation job holds release, package or Docker authority'
fi
receipt_job="$(sed -n '/^  release-immutable-proof:/,/^  move-latest:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q 'verify-immutable-release.sh' <<<"$receipt_job" \
  || fail 'no post-publication receipt proves the release immutable'
if grep -q '^      [a-z-]*: write' <<<"$receipt_job"; then
  fail 'the post-publication receipt holds write authority'
fi
grep -q 'gh release verify-asset' "$ROOT/scripts/release/verify-immutable-release.sh" \
  || fail 'the receipt does not check each asset against the release attestation'
grep -q 'draft=true' "$ROOT/scripts/release/release-digest-marker.sh" \
  || fail 'the digest marker does not require a draft release'
marker_job="$(sed -n '/^  oci-marker:/,/^  oci-version:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q '^    needs: \[release-draft, oci-proof\]' <<<"$marker_job" \
  || fail 'digest marker persistence does not depend on read-only payload proof'
grep -q '^      contents: write' <<<"$marker_job" \
  || fail 'digest marker job lacks release-body write authority'
if grep -q '^      packages:' <<<"$marker_job"; then
  fail 'digest marker job retains package authority'
fi
if grep -q 'uses: docker/' <<<"$marker_job"; then
  fail 'digest marker job exposes release-write authority to a Docker action'
fi
if grep -q 'verify-oci-payload.sh\|oci-coordinate-immutable.sh' <<<"$marker_job"; then
  fail 'digest marker job performs registry or payload operations'
fi
grep -q 'read-release-state.sh' <<<"$marker_job" \
  || fail 'digest marker job does not re-read release identity before staging'
contents_write_jobs="$(awk '
  /^  [a-zA-Z0-9_-]+:$/ {
    job = $1
    sub(/:$/, "", job)
  }
  /^      contents: write/ { print job }
' "$ROOT/.github/workflows/release.yml")"
# `provenance` holds the write the SLSA generator's nested uploader
# declares (#1419 · validated by GitHub when the reusable workflow is
# called); `upload-assets: false` keeps that authority idle by construction.
[ "$contents_write_jobs" = $'release-draft\nprovenance\noci-marker\nrelease-assets-converge\nfinalize' ] \
  || fail 'the contents-write job allowlist changed without authority review'
for write_job in "$release_job" "$marker_job" "$assets_job" "$finalizer"; do
  if grep -q \
    'slsa-verifier/actions\|verify-slsa-provenance.sh\|npm-publish-immutable.sh\|uses: docker/\|docker login\|verify-oci-payload.sh\|oci-coordinate-immutable.sh' <<<"$write_job"; then
    fail 'a contents-write job executes SLSA, npm, or Docker proof tooling'
  fi
done
version_job="$(sed -n '/^  oci-version:/,/^  release-assets-converge:/p' \
  "$ROOT/.github/workflows/release.yml")"
grep -q '^    needs: \[release-draft, oci-marker\]' <<<"$version_job" \
  || fail 'immutable OCI version convergence can run before marker durability'
grep -q 'oci-coordinate-immutable.sh' <<<"$version_job" \
  || fail 'post-marker OCI version does not converge by exact digest'
grep -q 'needs.release-final-proof.outputs.digest' <<<"$finalizer" \
  || fail 'finalizer does not consume the read-only proof digest'
grep -q 'docker pull' "$ROOT/scripts/release/verify-oci-payload.sh" \
  || fail 'payload proof does not pull the exact digest'
grep -q 'docker create' "$ROOT/scripts/release/verify-oci-payload.sh" \
  || fail 'payload proof does not create stopped containers'
grep -q 'docker cp' "$ROOT/scripts/release/verify-oci-payload.sh" \
  || fail 'payload proof does not copy bytes from stopped containers'
if grep -q 'docker run' "$ROOT/scripts/release/verify-oci-payload.sh"; then
  fail 'payload proof executes image content'
fi
grep -q 'make_latest=legacy' "$ROOT/scripts/release/finalize-release.sh" \
  || fail 'stable publication does not select GitHub legacy Latest policy'
grep -q 'make_latest=false' "$ROOT/scripts/release/finalize-release.sh" \
  || fail 'prerelease publication does not explicitly refuse Latest'
grep -q 'original tag-push run' "$ROOT/RELEASING.md" \
  || fail 'canonical replay docs do not explain missing-provenance recovery'
grep -q 'original tag-push run' "$ROOT/docs/RELEASING.md" \
  || fail 'public replay docs do not explain missing-provenance recovery'
bash "$ROOT/scripts/release/tests/immutable-assets.test.sh" >/dev/null \
  || fail 'the immutable asset replay regression failed'
bash "$ROOT/scripts/release/tests/immutable-release.test.sh" >/dev/null \
  || fail 'the attestation verifiers or the immutability receipt regression failed'
bash "$ROOT/scripts/release/tests/publication-barrier.test.sh" >/dev/null \
  || fail 'the cross-registry publication barrier regression failed'
bash "$ROOT/scripts/release/tests/npm-oidc-diagnostic.test.sh" >/dev/null \
  || fail 'the npm OIDC diagnostic regression failed'
bash "$ROOT/scripts/release/tests/npm-dist-tag.test.sh" >/dev/null \
  || fail 'a prerelease npm publish was not confined to the next dist-tag'
bash "$ROOT/scripts/release/tests/finalize-release.test.sh" >/dev/null \
  || fail 'the write-only finalizer barrier regression failed'
python3 "$ROOT/scripts/release/tests/test-draft-authority.py" \
  || fail 'draft access escaped its owner or replay input admission failed'
python3 "$ROOT/scripts/release/tests/test-release-payload.py" \
  || fail 'replay payload selection or immutable asset admission failed'
python3 "$ROOT/scripts/release/tests/test-render-notes.py" \
  || fail 'release notes exceeded the publication allowance or lost their source link'
python3 "$ROOT/scripts/release/tests/test-oci-index.py" \
  || fail 'OCI runnable platforms or attestation bindings were not judged'
bash "$ROOT/scripts/release/tests/next-tag-estate.test.sh" >/dev/null \
  || fail 'the pre-tag estate question regression failed'
bash "$ROOT/scripts/release/tests/next-tag-folded.test.sh" >/dev/null \
  || fail 'the pre-tag projection judged no claim after the changelog fold'
grep -q 'TAP_DEPLOY_KEY' "$ROOT/docs/RELEASING.md" \
  || fail 'the operator guide does not name the release workflow deploy key'
if grep -q 'HOMEBREW_TAP_TOKEN' "$ROOT/docs/RELEASING.md"; then
  fail 'the operator guide still names the retired Homebrew PAT secret'
fi

# The Homebrew leg reads the payload artifact, which carries the published
# SHA256SUMS manifest and never the per-build `.tar.gz.sha256` sidecars:
# v0.119.0 published, then died on `missing checksum` (2026-09-13). The
# formula pins the digest the manifest records and refuses bytes that
# disagree with it. The sidecar stays the hand-run fallback.
digest_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{ print $1 }'
  else
    shasum -a 256 "$1" | awk '{ print $1 }'
  fi
}
formula_sha_for() {
  awk -v plat="$2" '
    index($0, "nika-" plat "-") { hit = 1; next }
    hit && /sha256 "/ { gsub(/.*sha256 "|".*/, ""); print; exit }
  ' "$1"
}
write_formula() {
  cat >"$1" <<'RUBY'
class Nika < Formula
  version "0.118.7"
  on_macos do
    on_arm do
      url "https://example.invalid/v#{version}/nika-macos-arm64-#{version}.tar.gz"
      sha256 "1111111111111111111111111111111111111111111111111111111111111111"
    end
    on_intel do
      url "https://example.invalid/v#{version}/nika-macos-x64-#{version}.tar.gz"
      sha256 "2222222222222222222222222222222222222222222222222222222222222222"
    end
  end
  on_linux do
    on_arm do
      url "https://example.invalid/v#{version}/nika-linux-arm64-#{version}.tar.gz"
      sha256 "3333333333333333333333333333333333333333333333333333333333333333"
    end
    on_intel do
      url "https://example.invalid/v#{version}/nika-linux-x64-#{version}.tar.gz"
      sha256 "4444444444444444444444444444444444444444444444444444444444444444"
    end
  end
end
RUBY
}
TAP="$TEST_ROOT/tap"
PAYLOAD="$TEST_ROOT/payload"
SIDECARS="$TEST_ROOT/sidecars"
mkdir -p "$TAP" "$PAYLOAD" "$SIDECARS" "$TEST_ROOT/empty"
: >"$PAYLOAD/SHA256SUMS"
for platform in macos-arm64 macos-x64 linux-arm64 linux-x64; do
  tarball="nika-${platform}-0.119.0.tar.gz"
  printf 'bytes for %s\n' "$platform" >"$PAYLOAD/$tarball"
  printf '%s  %s\n' "$(digest_of "$PAYLOAD/$tarball")" "$tarball" \
    | tee -a "$PAYLOAD/SHA256SUMS" >"$SIDECARS/$tarball.sha256"
done
write_formula "$TAP/nika.rb"
bash "$ROOT/scripts/release/update-formula.sh" "$TAP/nika.rb" 0.119.0 "$PAYLOAD" >/dev/null \
  || fail 'the formula bump refuses the payload artifact (SHA256SUMS, no sidecars)'
grep -q '^  version "0.119.0"$' "$TAP/nika.rb" \
  || fail 'the formula bump did not move the version line'
for platform in macos-arm64 macos-x64 linux-arm64 linux-x64; do
  [ "$(formula_sha_for "$TAP/nika.rb" "$platform")" = \
    "$(digest_of "$PAYLOAD/nika-${platform}-0.119.0.tar.gz")" ] \
    || fail "the formula does not pin the manifest digest for $platform"
done
write_formula "$TAP/nika.rb"
bash "$ROOT/scripts/release/update-formula.sh" "$TAP/nika.rb" 0.119.0 "$SIDECARS" >/dev/null \
  || fail 'the hand-run formula bump refuses the sidecar layout'
[ "$(formula_sha_for "$TAP/nika.rb" linux-x64)" = \
  "$(digest_of "$PAYLOAD/nika-linux-x64-0.119.0.tar.gz")" ] \
  || fail 'the sidecar layout did not pin its digest'
write_formula "$TAP/nika.rb"
cp -R "$PAYLOAD" "$TEST_ROOT/short"
grep -v 'nika-linux-arm64-' "$PAYLOAD/SHA256SUMS" >"$TEST_ROOT/short/SHA256SUMS"
if bash "$ROOT/scripts/release/update-formula.sh" "$TAP/nika.rb" 0.119.0 "$TEST_ROOT/short" \
  >/dev/null 2>&1; then
  fail 'a manifest missing one platform still bumped the formula'
fi
grep -q '^  version "0.118.7"$' "$TAP/nika.rb" \
  || fail 'a refused bump left a partially rewritten formula'
cp -R "$PAYLOAD" "$TEST_ROOT/drift"
printf 'other bytes\n' >"$TEST_ROOT/drift/nika-macos-x64-0.119.0.tar.gz"
if bash "$ROOT/scripts/release/update-formula.sh" "$TAP/nika.rb" 0.119.0 "$TEST_ROOT/drift" \
  >/dev/null 2>&1; then
  fail 'a tarball that disagrees with its manifest digest still bumped the formula'
fi
if bash "$ROOT/scripts/release/update-formula.sh" "$TAP/nika.rb" 0.119.0 "$TEST_ROOT/empty" \
  >/dev/null 2>&1; then
  fail 'an artifacts directory with no checksum source still bumped the formula'
fi

echo 'release-tooling.test: PASS'
