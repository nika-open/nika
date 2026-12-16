#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# nika-pick-model — choose the model route for a run, so that the model is a
# default the person hears about, never a question they have to answer, and
# never a provider error on their first run.
#
# With a file (`nika-pick-model.sh <file.nika>`), in this order:
#   1 · the file's own route, when `nika check` finds it ready here: the
#       author already chose, nothing is added;
#   2 · a signed-in agent seat (Claude Code, Codex, Antigravity and the
#       others), in the order the binary ranks them (`nika welcome --json`),
#       the first one the check admits for this file AND on which the file's
#       permits hold. Check marks a seat whose application runs tools of its
#       own outside the permits (an `agent:` task, a `harness` hint): such a
#       seat is never taken silently, see `ask` below;
#   3 · a local model that answers (Ollama, with a model pulled);
#   4 · an API key already exported, on the provider's cheaper tier;
#   5 · last, a seat kept aside in 2, as `ask`.
# Without a file there is nothing to judge, and the caller usually needs a
# model id to write into one: a local model, then a key, then a seat
# (`--access harness`, where the engine takes the seat that fits each run).
#
# Exit 0 prints two lines. The first holds the flags to add to `nika run` and
# `nika check`; it is empty when the file's own route is ready. The second
# says the route in plain words for a one-line announcement and starts with
# its kind:
#   file   the file's own route, nothing billed per call
#   seat   an agent subscription signed in here
#   local  a model on this computer
#   paid   an API key, billed per call: a question only when no ceiling is set
#   ask    a seat whose own tools run outside the file's permits: ask once
# Exit 1 prints the shortest ways to get a route.
#
# It installs nothing, starts no agent session and prints no key value: a key
# is named by its variable only.

# >>> nika-clean-path: every kit hook and helper opens with this same block,
# before it starts any other program (a test keeps the copies identical).
# Hosts start hooks in the open project, and the PATH can name folders the
# repository holds: a relative entry (".", "bin", "node_modules/.bin", the
# empty one) resolves there, and an absolute one can lead there too. Only
# the absolute entries whose real folder (cd -P) lies outside the project
# are kept, as those real folders. The project is each of
# CLAUDE_PROJECT_DIR, CURSOR_PROJECT_DIR and the working folder, with the
# git work tree around each (the nearest folder above holding .git), but
# never the home or a folder above it. A function of builtins, run once in
# a subshell (bash 3.2 cannot parse a case inside $(...)): nothing runs
# before the PATH is set. The kit's manifests start this script with
# /bin/bash -p (see the README for what that does and does not cover).
nika_clean_path() {
  local here dir top root home kept rest
  here="${PWD:-}"
  set --
  home=/
  case "${HOME:-}" in
    /*) cd -P -- "$HOME" 2>/dev/null && home="$PWD" ;;
  esac
  for dir in "${CLAUDE_PROJECT_DIR:-}" "${CURSOR_PROJECT_DIR:-}" "$here"; do
    case "$dir" in
      /*) cd -P -- "$dir" 2>/dev/null || continue ;;
      *) continue ;;
    esac
    top="$PWD"
    while [ -n "$top" ] && [ ! -e "$top/.git" ]; do
      top="${top%/*}"
    done
    for root in "$PWD" "$top"; do
      case "$root" in
        '' | /) continue ;;
      esac
      case "$home/" in
        "$root"/*) continue ;;
      esac
      set -- "$@" "$root"
    done
  done
  kept=""
  rest="${PATH:-}"
  while [ -n "$rest" ]; do
    dir="${rest%%:*}"
    case "$rest" in
      *:*) rest="${rest#*:}" ;;
      *) rest="" ;;
    esac
    case "$dir" in
      /*) cd -P -- "$dir" 2>/dev/null || continue ;;
      *) continue ;;
    esac
    for root; do
      case "$PWD/" in
        "$root"/*) continue 2 ;;
      esac
    done
    kept="${kept:+$kept:}$PWD"
  done
  printf '%s' "$kept"
}
nika_path="$(nika_clean_path)"
unset -f nika_clean_path
PATH="${nika_path:-/usr/bin:/bin}"
export PATH
unset nika_path
# nika_on_path: the nika this PATH names, as an absolute path, when there is
# one. `type -P` searches the PATH alone: a function or an alias named nika
# never answers.
# shellcheck disable=SC2329 # not every script asks for nika
nika_on_path() {
  local bin
  bin="$(type -P nika)" || return 1
  case "$bin" in
    /*) printf '%s\n' "$bin" ;;
    *) return 1 ;;
  esac
}
# <<< nika-clean-path
set -u

pick() { # pick <flags, or nothing> <the route in plain words>
  printf '%s\n%s\n' "$1" "$2"
  exit 0
}

# One fact out of a nika JSON document on stdin; nothing when it cannot be read.
read_json() { # read_json <fact> [<argument>]
  python3 -I -c 'import json, re, sys
fact = sys.argv[1]
arg = sys.argv[2] if len(sys.argv) > 2 else ""
try:
    doc = json.load(sys.stdin)
except Exception:
    sys.exit(0)
ready = (doc.get("verdicts") or {}).get("access_ready")
if fact == "cheap":
    for row in doc.get("providers", []):
        if row.get("id") == arg:
            print(row.get("cheap_model") or row.get("default_model") or "")
elif fact == "providers":
    print(" ".join(str(row.get("id", "")) for row in doc.get("providers", [])))
elif fact == "seats":
    # The census lists the ready seats before the keyed providers; a seat id
    # goes into a flag, so only a plain kebab-case id is kept.
    keyed = set(arg.split())
    for seat in (doc.get("machine") or {}).get("seats_ready") or []:
        if isinstance(seat, str) and seat not in keyed and re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", seat):
            print(seat)
elif fact == "own" and isinstance(doc.get("verdicts"), dict):
    if ready is True:
        metered = sorted({str(p.get("model")) for p in doc.get("access_plan") or []
                          if p.get("resolved") and "metered" in str(p.get("billing"))})
        print("paid " + ", ".join(metered) if metered else "file")
    elif ready is False:
        print("none")
    else:
        # No model step in this file. A child workflow keeps the model it
        # names: a flag here does not reach it, and this check does not judge it.
        print("children" if (doc.get("judged") or {}).get("children") else "file")
elif fact == "fits":
    outside = any(h.get("kind") == "harness" for h in doc.get("hints") or [])
    print("no" if ready is not True else "open" if outside else "yes")' "$@" 2>/dev/null
}

# The binary the kit uses, when there is one and python3 can read what it says.
here="$(cd "$(dirname "$0")" && pwd)"
nika=""
catalog=""
if command -v python3 >/dev/null 2>&1; then
  if [ -x "$here/../bin/nika-kit" ]; then
    nika="$(bash -p "$here/../bin/nika-kit" --path "$PWD" 2>/dev/null || true)"
  else
    case "${NIKA_BIN:-}" in
      /*) nika="$NIKA_BIN" ;;
      *) nika="$(nika_on_path 2>/dev/null || true)" ;;
    esac
  fi
  [ -n "$nika" ] && catalog="$("$nika" catalog --json 2>/dev/null || true)"
fi

# What the check says of this file on a route: `yes` admitted with the permits
# in force, `open` admitted while the application runs tools of its own outside
# them, `no` refused, nothing when the file was not judged.
file="${1:-}"
case "$file" in
  -*) file="./$file" ;;
esac
fits() { # fits <flag> <value>
  [ -n "$file" ] && [ -n "$nika" ] || return 0
  "$nika" check "$file" --json "$1" "$2" 2>/dev/null | read_json fits
}

# 1 · the file's own route
own=""
if [ -n "$file" ] && [ -n "$nika" ]; then
  own="$("$nika" check "$file" --json 2>/dev/null | read_json own)"
  case "$own" in
    file) pick "" "file · nothing to add: this file's own route is ready here" ;;
    children) pick "" "file · nothing to add here: its child workflows keep the models they name" ;;
    paid\ *) pick "" "paid · ${own#paid }, named by this file, on your API key · billed per call" ;;
  esac
fi

# 2 · a signed-in seat that keeps this file's permits (a judged file only)
kept=""
seats=""
if [ -n "$nika" ]; then
  providers="$(printf '%s' "$catalog" | read_json providers)"
  seats="$("$nika" welcome --json 2>/dev/null | read_json seats "$providers")"
fi
if [ "$own" = none ]; then
  for seat in $seats; do
    case "$(fits --access "$seat")" in
      yes) pick "--access $seat" "seat · your agent subscription $seat, signed in on this machine · no API key, on the plan you already pay for" ;;
      open) kept="${kept:-$seat}" ;;
    esac
  done
fi

# 3 · a local Ollama that answers, with at least one model pulled
if command -v curl >/dev/null 2>&1; then
  tags="$(curl -fsS --max-time 1 http://127.0.0.1:11434/api/tags 2>/dev/null || true)"
  first="$(printf '%s' "$tags" | grep -o '"name"[[:space:]]*:[[:space:]]*"[^"]*"' | head -n 1 | sed 's/.*"\([^"]*\)"$/\1/')"
  case "$first" in
    '' | *[!A-Za-z0-9._:/-]*) ;;
    *)
      [ "$(fits --model "ollama/$first")" = no ] \
        || pick "--model ollama/$first" "local · ollama/$first, on this computer · no API key, unpriced"
      ;;
  esac
fi

# 4 · a key that is already in the environment (names only, never values).
# The model name comes from the binary's own catalog (the provider's cheaper
# tier), so a release that renames a model does not leave a dead name here;
# the second argument is used only when the catalog does not answer.
route() { # route <provider id> <known model name> <key variable>
  local model
  model="$(printf '%s' "$catalog" | read_json cheap "$1")"
  model="$1/${model:-$2}"
  [ "$(fits --model "$model")" = no ] && return 0
  pick "--model $model" "paid · $model, on your $3 · billed per call"
}
[ -n "${ANTHROPIC_API_KEY:-}" ] && route anthropic claude-haiku-5-5 ANTHROPIC_API_KEY
[ -n "${OPENAI_API_KEY:-}" ] && route openai gpt-5-mini OPENAI_API_KEY
[ -n "${GEMINI_API_KEY:-}" ] && route gemini gemini-2.5-flash GEMINI_API_KEY
[ -n "${MISTRAL_API_KEY:-}" ] && route mistral mistral-small-latest MISTRAL_API_KEY
[ -n "${GROQ_API_KEY:-}" ] && route groq llama-3.1-8b-instant GROQ_API_KEY
[ -n "${DEEPSEEK_API_KEY:-}" ] && route deepseek deepseek-flash DEEPSEEK_API_KEY

# 5 · a seat is the last way: for this file its own tools run outside the
# permits; without a judged file the engine takes the one that fits each run
if [ -n "$kept" ]; then
  pick "--access $kept" "ask · your agent subscription $kept, signed in on this machine · its own tools can read, run and fetch outside this file's permits"
fi
if [ -z "$own" ] && [ -n "$seats" ]; then
  pick "--access harness" "seat · an agent subscription signed in on this machine ($(printf '%s' "$seats" | tr '\n' ' ' | sed 's/ $//; s/ /, /g')) · no API key, on the plan you already pay for"
fi

# nothing ready: say the shortest ways out, in plain words
echo "No model is ready on this machine. Pick one:"
echo "  - use an agent subscription you already have (Claude Code, Codex, Antigravity...): sign in to it; \`nika doctor\` prints the exact line for each"
echo "  - use a local model: install Ollama, then: ollama pull qwen3.5:4b"
echo "  - use an API key, billed per call: export ANTHROPIC_API_KEY=... (or OPENAI_API_KEY, GEMINI_API_KEY)"
echo "  - just rehearse the steps, with no real answer: --model mock/echo"
exit 1
