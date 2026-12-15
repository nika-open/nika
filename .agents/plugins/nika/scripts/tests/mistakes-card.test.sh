#!/usr/bin/env bash
# mistakes-card.test · the « Common mistakes » card is one card in two places.
#
# The language rule loads on every *.nika file in an editor that reads rules;
# the authoring skill reaches the same card through references/language.md,
# where a link from the skill resolves in the plugin and in the copy
# `nika init` writes. Two copies of a card drift unless something compares
# them, so this test does: both copies hold the same lines, in the same
# order, each one a code and its fix (« → »), and the skill links the card.
#
# Usage: mistakes-card.test.sh  (exit 0 = all green)
set -uo pipefail

KIT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FAILS=0
bad() {
  echo "FAIL $1"
  FAILS=$((FAILS + 1))
}

# card <file>: the bullet lines of the section that opens with « ## Common
# mistakes », up to the next heading.
card() {
  awk '/^## Common mistakes/ { on = 1; next } /^#/ { on = 0 } on && /^- / { print }' "$1"
}

rule="$(card "$KIT/rules/nika-workflow-language.mdc")"
reference="$(card "$KIT/skills/nika-authoring/references/language.md")"

[ -n "$rule" ] || bad "the language rule has no « Common mistakes » card"
[ -n "$reference" ] || bad "references/language.md has no « Common mistakes » card"
if [ "$rule" = "$reference" ]; then
  echo "ok   the rule and the reference hold the same card"
else
  bad "the two cards differ:"
  diff <(printf '%s\n' "$rule") <(printf '%s\n' "$reference")
fi

lines=0
while IFS= read -r line; do
  [ -n "$line" ] || continue
  lines=$((lines + 1))
  case "$line" in
    '- `NIKA-'*'→'*) ;;
    *) bad "a card line is not « code → fix »: $line" ;;
  esac
done <<<"$rule"
if [ "$lines" -ge 8 ]; then echo "ok   the card holds $lines lines, each a code and its fix"; else
  bad "the card holds $lines lines, fewer than the eight it was written with"
fi

if grep -qF '](references/language.md#common-mistakes)' "$KIT/skills/nika-authoring/SKILL.md"; then
  echo "ok   the authoring skill links the card"
else
  bad "the authoring skill does not link references/language.md#common-mistakes"
fi

if [ "$FAILS" -eq 0 ]; then echo "all green"; else
  echo "$FAILS failure(s)"
  exit 1
fi
