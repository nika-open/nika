#!/usr/bin/env bash
# Fake-CLI proofs of the attestation verifiers and the post-publication
# immutability receipt. No network: `gh` and `git` are local fixtures.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
SCRIPTS="$ROOT/scripts/release"
TEST_ROOT="$(mktemp -d)"
trap 'rm -r "$TEST_ROOT"' EXIT

fail() {
  echo "immutable-release.test: $1" >&2
  exit 1
}

BIN="$TEST_ROOT/bin"
ASSETS="$TEST_ROOT/assets"
CALLS="$TEST_ROOT/calls"
TAG=v9.9.9
VERSION=9.9.9
SHA=2222222222222222222222222222222222222222
REPO=nika-open/nika
DIGEST="sha256:$(printf '%064d' 7)"
POLICY="--repo ${REPO} --source-ref refs/tags/${TAG} --source-digest ${SHA} --signer-workflow ${REPO}/.github/workflows/release.yml --deny-self-hosted-runners"
mkdir -p "$BIN" "$ASSETS"

if ! command -v sha256sum >/dev/null 2>&1; then
  printf '#!/usr/bin/env bash\nexec shasum -a 256 "$@"\n' >"$BIN/sha256sum"
fi

cat >"$BIN/git" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[ "$1" = ls-remote ] || exit 90
tag="${4#refs/tags/}"
printf '%s\trefs/tags/%s\n' 1111111111111111111111111111111111111111 "$tag"
printf '%s\trefs/tags/%s^{}\n' 2222222222222222222222222222222222222222 "$tag"
EOF

# FIXTURE_* variables choose each answer; every call is logged on one line.
cat >"$BIN/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$CALLS"
case "$1 $2" in
  'api repos/nika-open/nika/releases/123')
    if printf '%s\n' "$*" | grep -Fq '.immutable'; then
      printf '%s\n' "${FIXTURE_IMMUTABLE:-true}"
    else
      printf '123\tv9.9.9\t%s\tfalse\n' "${FIXTURE_DRAFT:-false}"
    fi
    ;;
  'release verify')
    case "${FIXTURE_RELEASE_VERIFY:-ok}" in
      ok) ;;
      third) [ "$(grep -c '^release verify v' "$CALLS")" -ge 3 ] || exit 1 ;;
      *) exit 1 ;;
    esac
    ;;
  'release verify-asset')
    [ "$(basename "$4")" != "${FIXTURE_UNCOVERED:-}" ] || exit 1
    ;;
  'attestation verify')
    case "$3" in
      oci://*) [ "${FIXTURE_IMAGE:-ok}" = ok ] || exit 1 ;;
      *) [ "$(basename "$3")" != "${FIXTURE_UNATTESTED:-}" ] || exit 1 ;;
    esac
    ;;
  *)
    echo "unexpected gh: $*" >&2
    exit 90
    ;;
esac
EOF
# The receipt's wait between two reads: logged, never slept.
cat >"$BIN/sleep" <<'EOF'
#!/usr/bin/env bash
printf 'sleep %s\n' "$*" >>"$CALLS"
EOF
chmod +x "$BIN"/*

export CALLS
export PATH="$BIN:$PATH"

# Release-shaped archives (`nika` at the root, then `completions/`), both
# checksum manifests, the npm tarball and the SLSA statement.
stage="$TEST_ROOT/stage"
for platform in macos-arm64 macos-x64 linux-arm64 linux-x64; do
  mkdir -p "$stage/$platform/completions"
  printf 'executable for %s\n' "$platform" >"$stage/$platform/nika"
  printf 'complete -F _nika nika\n' >"$stage/$platform/completions/nika.bash"
  tar -czf "$ASSETS/nika-${platform}-${VERSION}.tar.gz" -C "$stage/$platform" nika completions
done
(cd "$ASSETS" && sha256sum nika-*.tar.gz | LC_ALL=C sort >SHA256SUMS)
python3 "$SCRIPTS/release-payload.py" binary-manifest "$TAG" "$ASSETS" \
  >"$ASSETS/BINARY-SHA256SUMS"
printf 'npm bytes\n' >"$ASSETS/nika-open-nika-check-wasm-${VERSION}.tgz"
(cd "$ASSETS" && sha256sum "nika-open-nika-check-wasm-${VERSION}.tgz" \
  >"nika-open-nika-check-wasm-${VERSION}.tgz.sha256")
printf 'statement\n' >"$ASSETS/multiple.intoto.jsonl"

expect_rc() {
  local want="$1" label="$2" rc=0
  shift 2
  : >"$CALLS"
  "$@" >"$TEST_ROOT/out" 2>&1 || rc=$?
  [ "$rc" = "$want" ] || {
    cat "$TEST_ROOT/out" >&2
    fail "${label}: exit ${rc}, expected ${want}"
  }
}

# ── verify-release-attestations.sh: seven files, then the four executables.
expect_rc 0 'attested release' \
  bash "$SCRIPTS/verify-release-attestations.sh" "$TAG" "$SHA" "$REPO" "$ASSETS"
[ "$(grep -c '^attestation verify ' "$CALLS")" = 11 ] \
  || fail 'not every archive, manifest and executable was verified'
[ "$(grep -c -- " ${POLICY}\$" "$CALLS")" = 11 ] \
  || fail 'an attestation was verified without the full tag, commit and signer policy'
for name in SHA256SUMS BINARY-SHA256SUMS "nika-open-nika-check-wasm-${VERSION}.tgz"; do
  grep -q "^attestation verify ${ASSETS}/${name} " "$CALLS" \
    || fail "${name} was not verified"
done
[ "$(grep -c '^attestation verify .*/nika --repo' "$CALLS")" = 4 ] \
  || fail 'the extracted executables were not verified on their own'

for name in SHA256SUMS BINARY-SHA256SUMS nika; do
  FIXTURE_UNATTESTED="$name" expect_rc 1 "unattested ${name}" \
    bash "$SCRIPTS/verify-release-attestations.sh" "$TAG" "$SHA" "$REPO" "$ASSETS"
done

cp "$ASSETS/BINARY-SHA256SUMS" "$TEST_ROOT/binary-good"
sed '1s/^./f/' "$TEST_ROOT/binary-good" >"$ASSETS/BINARY-SHA256SUMS"
expect_rc 73 'executable manifest drift' \
  bash "$SCRIPTS/verify-release-attestations.sh" "$TAG" "$SHA" "$REPO" "$ASSETS"
grep -q 'differs from the archives' "$TEST_ROOT/out" \
  || fail 'manifest drift refused for another reason'
if grep -q '/nika --repo' "$CALLS"; then
  fail 'an executable was extracted and verified after the manifest drifted'
fi
cp "$TEST_ROOT/binary-good" "$ASSETS/BINARY-SHA256SUMS"

# ── verify-image-attestation.sh: one digest, the same policy, read only.
expect_rc 0 'attested image' \
  bash "$SCRIPTS/verify-image-attestation.sh" "$TAG" "$SHA" "$REPO" "ghcr.io/$REPO" "$DIGEST"
grep -qx -- "attestation verify oci://ghcr.io/${REPO}@${DIGEST} ${POLICY}" "$CALLS" \
  || fail 'the image was not verified by digest under the full policy'
FIXTURE_IMAGE=missing expect_rc 73 'unattested image' \
  bash "$SCRIPTS/verify-image-attestation.sh" "$TAG" "$SHA" "$REPO" "ghcr.io/$REPO" "$DIGEST"
for bad in 'ghcr.io/nika-open/nika:latest' "$DIGEST "; do
  expect_rc 64 "invalid digest ${bad}" \
    bash "$SCRIPTS/verify-image-attestation.sh" "$TAG" "$SHA" "$REPO" "ghcr.io/$REPO" "$bad"
  [ ! -s "$CALLS" ] || fail 'an invalid digest reached gh'
done
expect_rc 64 'tag without v' \
  bash "$SCRIPTS/verify-image-attestation.sh" "$VERSION" "$SHA" "$REPO" "ghcr.io/$REPO" "$DIGEST"

# ── verify-immutable-release.sh: the receipt after publication.
names="$(python3 "$SCRIPTS/release-payload.py" names "$TAG")"
release_assets=()
while IFS= read -r name; do
  release_assets+=("$ASSETS/$name")
done <<<"$names"
receipt() {
  bash "$SCRIPTS/verify-immutable-release.sh" "$REPO" 123 "$TAG" "$SHA" "${release_assets[@]}"
}
NIKA_RELEASE_ATTESTATION_SECONDS=1 expect_rc 0 'immutable release' receipt
[ "$(grep -c '^release verify-asset v9.9.9 ' "$CALLS")" = "${#release_assets[@]}" ] \
  || fail 'not every asset was checked against the release attestation'
FIXTURE_IMMUTABLE=false expect_rc 73 'release without immutability' receipt
grep -q 'is not immutable' "$TEST_ROOT/out" || fail 'a release without immutability refused for another reason'
if grep -q '^release ' "$CALLS"; then
  fail 'a release without immutability still reached the attestation checks'
fi
FIXTURE_DRAFT=true expect_rc 73 'draft release' receipt
FIXTURE_UNCOVERED=BINARY-SHA256SUMS expect_rc 73 'uncovered asset' receipt
NIKA_RELEASE_ATTESTATION_SECONDS=1 FIXTURE_RELEASE_VERIFY=missing \
  expect_rc 69 'no release attestation' receipt
[ "$(grep -c '^release verify v9.9.9' "$CALLS")" = 1 ] \
  || fail 'a one-cadence budget did not stop after one read'
if grep -q '^sleep ' "$CALLS"; then
  fail 'a one-cadence budget waited after its only read'
fi
# An attestation served late is read once per cadence, inside the budget.
NIKA_RELEASE_ATTESTATION_SECONDS=90 FIXTURE_RELEASE_VERIFY=third \
  expect_rc 0 'release attestation served on the third read' receipt
[ "$(grep -c '^release verify v9.9.9' "$CALLS")" = 3 ] \
  || fail 'a three-cadence budget did not read three times'
[ "$(grep -c '^sleep 30$' "$CALLS")" = 2 ] \
  || fail 'the receipt did not wait one cadence between two reads'
[ "$(grep -c '^release verify-asset v9.9.9 ' "$CALLS")" = "${#release_assets[@]}" ] \
  || fail 'a late release attestation skipped the asset checks'
NIKA_RELEASE_ATTESTATION_SECONDS=89 FIXTURE_RELEASE_VERIFY=third \
  expect_rc 69 'release attestation served after the budget' receipt
[ "$(grep -c '^release verify v9.9.9' "$CALLS")" = 2 ] \
  || fail 'a two-cadence budget did not stop after two reads'
grep -q 'after 89s' "$TEST_ROOT/out" || fail 'the refusal does not name the budget it was given'
for budget in 0 010 abc 100000; do
  NIKA_RELEASE_ATTESTATION_SECONDS="$budget" expect_rc 64 "budget ${budget}" receipt
  [ ! -s "$CALLS" ] || fail "an invalid budget ${budget} reached gh"
done
rm "$ASSETS/SHA256SUMS"
expect_rc 66 'missing asset' receipt
[ ! -s "$CALLS" ] || fail 'a missing asset file reached gh'

echo 'immutable-release.test: PASS'
