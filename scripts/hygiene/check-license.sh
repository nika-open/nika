#!/usr/bin/env bash
# Vector 10: LICENSE file present and is Apache-2.0.
#
# Renamed 2026-04-16 from check-citation.sh — the name was misleading.
# The script never checked CITATION.cff (which doesn't exist in this repo);
# it only checks LICENSE presence + content. Rename aligns name with
# behavior.
#
# If/when CITATION.cff lands, add a parity check between its `version:`
# field and the workspace version.
#
# Exit codes:
#   0 — GREEN
#   2 — RED (LICENSE missing or wrong license)

set -uo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR/../.." || exit 2

[ -f LICENSE ] || {
  echo "RED: LICENSE missing"
  exit 2
}
# The Apache text opens with a blank line, then its title and its version.
head_lines="$(head -3 LICENSE)"
if ! grep -q 'Apache License' <<<"$head_lines" || ! grep -q 'Version 2.0, January 2004' <<<"$head_lines"; then
  echo "RED: LICENSE is not Apache-2.0 (first lines: $(tr -s ' \n' ' ' <<<"$head_lines"))"
  exit 2
fi
echo "OK (Apache-2.0 confirmed)"
exit 0
