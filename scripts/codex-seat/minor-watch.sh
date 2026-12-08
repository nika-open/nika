#!/usr/bin/env bash
# minor-watch.sh — is the latest codex-cli release a minor the Codex seat was measured on?
#
# The seat's native `infer:` route admits only the codex-cli minors its empty-tools profile
# was measured on (crates/nika-harness/src/infer/tool_free.rs). A new minor is refused until
# the probe is re-run on it, so a user who upgrades codex-cli meets that refusal the day the
# release lands. This watch reads the release the npm registry tags `latest` and the measured
# minors in crates/nika-harness/data/codex-tool-free-profile.json (a test pins that file to
# the Rust profile), and says whether the release is measured.
#
# Output: `key=value` lines, ready for $GITHUB_OUTPUT:
#   version=<the latest release>  minor=<major.minor>  measured=yes|no  list=<measured minors>
# Exit 0 whatever the verdict (it rides `measured`); exit 2 when the registry, the release
# number or the profile file cannot be read, which is itself a finding.
#
# Usage:
#   bash scripts/codex-seat/minor-watch.sh                 # ask the registry
#   bash scripts/codex-seat/minor-watch.sh 0.175.0         # judge a given release number
#
# The procedure that follows an unmeasured minor is in scripts/codex-seat/README.md.
#
# Co-Authored-By: Nika 🦋 <nika@supernovae.studio>

set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)"
PROFILE="$ROOT/crates/nika-harness/data/codex-tool-free-profile.json"
REGISTRY='https://registry.npmjs.org/@openai%2fcodex/latest'

finding() {
  printf 'minor-watch: %s\n' "$1" >&2
  exit 2
}

if [ "$#" -gt 0 ]; then
  version="$1"
else
  version="$(curl -fsS --max-time 30 "$REGISTRY" | jq -er '.version')" \
    || finding "the registry did not answer a release number ($REGISTRY)"
fi
[[ $version =~ ^([0-9]+)\.([0-9]+)\.[0-9]+$ ]] \
  || finding "\`$version\` is not a release number of the form major.minor.patch"
minor="${BASH_REMATCH[1]}.${BASH_REMATCH[2]}"

measured_minors="$(jq -er '.measured[].minor' "$PROFILE")" \
  || finding "$PROFILE lists no measured minor"
list="$(paste -sd, - <<<"$measured_minors")"

if grep -qxF -- "$minor" <<<"$measured_minors"; then
  measured=yes
else
  measured=no
fi
printf 'version=%s\nminor=%s\nmeasured=%s\nlist=%s\n' "$version" "$minor" "$measured" "$list"
