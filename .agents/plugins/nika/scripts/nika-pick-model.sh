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
#       the first one the check admits for this file;
#   3 · a local model that answers (Ollama, with a model pulled);
#   4 · an API key already exported, on the strongest model its provider
#       names (`strongest_model` in the binary's catalog, else the
#       provider's default one), with the cheaper tier said beside it;
#   5 · last, a route of 2 to 4 that was kept aside as `ask`.
# Without a file there is nothing to judge, and the caller usually needs a
# model id to write into one: a local model, then a key, then a seat
# (`--access harness`, where the engine takes the seat that fits each run).
#
# A route is judged on the file and on every child workflow under it, each
# from its own `nika check --json`: a child inherits `--access` and keeps its
# own model under `--model`. Nothing is guessed. A model billed per call
# anywhere makes the route `paid`. A seat whose application runs tools of its
# own outside the permits (an `agent:` task, a `harness` hint), or a route the
# check cannot name before the run, makes it `ask`.
#
# Exit 0 prints two lines. The first holds the flags to add to `nika run` and
# `nika check`; it is empty when the file's own route is ready. The second
# says the route in plain words for a one-line announcement and starts with
# its kind:
#   file   the file's own route: no model, a seat or a local model throughout
#   seat   an agent subscription signed in here
#   local  a model on this computer
#   paid   billed per call: a question only when no ceiling is set
#   ask    one question, the one the line states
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
read_json() { # read_json <tiers <provider> | providers | seats <keyed ids>>
  python3 -I -c 'import json, re, sys
fact = sys.argv[1]
arg = sys.argv[2] if len(sys.argv) > 2 else ""
try:
    doc = json.load(sys.stdin)
except Exception:
    sys.exit(0)
if fact == "tiers":
    # Prints the model, then the word strongest or default, then the cheaper
    # model or a dash. The model is the one the provider names as its
    # strongest when the catalog carries that claim, else its default one,
    # never the cheaper tier. A name goes into a flag, so only a plain
    # model name is kept.
    def name(value):
        return value if isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9@][A-Za-z0-9._:/@+-]{0,199}", value) else ""
    for row in doc.get("providers", []):
        if row.get("id") == arg:
            strongest, default, cheap = (name(row.get(k)) for k in ("strongest_model", "default_model", "cheap_model"))
            model = strongest or default
            if model:
                print(model, "strongest" if strongest else "default", cheap if cheap and cheap != model else "-")
            break
elif fact == "providers":
    print(" ".join(str(row.get("id", "")) for row in doc.get("providers", [])))
elif fact == "seats":
    # The census lists the ready seats before the keyed providers; a seat id
    # goes into a flag, so only a plain kebab-case id is kept.
    keyed = set(arg.split())
    for seat in (doc.get("machine") or {}).get("seats_ready") or []:
        if isinstance(seat, str) and seat not in keyed and re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", seat):
            print(seat)' "$@" 2>/dev/null
}

# The binary the kit uses, when there is one and python3 can read what it says.
here="$(cd "$(dirname "$0")" && pwd)"
nika=""
catalog=""
seats=""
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
file="${1:-}"
case "$file" in
  -*) file="./$file" ;;
esac

# What the checks say of this file and of every child workflow under it on one
# route, as `<verdict>|<models billed per call>|<files the verdict is about>`:
#   no       a file has no ready route this way
#   outside  a seat runs tools of its own outside a file's permits
#   unread   a route that the check cannot name (a model set at run time, a
#            child it cannot open, an answer it cannot give)
#   ok       every route is known, and is a seat, a local model or, when
#            models are listed, an API billed per call
# File and model names come from the workflows: any character outside a plain
# name is printed as `?`.
judge() { # judge [--access <seat> | --model <provider/model>]
  python3 -I -c 'import json, os, re, subprocess, sys
nika, root, route = sys.argv[1], sys.argv[2], sys.argv[3:]
pin = route[:1] == ["--access"]

def read(path, flags):
    try:
        out = subprocess.run([nika, "check", path, "--json", *flags],
                             stdin=subprocess.DEVNULL, capture_output=True, timeout=30).stdout
        doc = json.loads(out)
        return doc if isinstance(doc.get("verdicts"), dict) else None
    except Exception:
        return None

def own(doc):
    """(no | unread | ok, models billed per call) for one file."""
    ready = doc["verdicts"].get("access_ready")
    if ready is False:
        return "no", set()
    plan = doc.get("access_plan") or []
    models = {str(m.get("model")) for m in (doc.get("requirements") or {}).get("models") or []}
    steps = (doc.get("cost") or {}).get("tasks") or []
    if ready is not True:
        return ("unread" if models or steps else "ok"), set()
    metered = {str(p.get("model")) for p in plan if "metered" in str(p.get("billing"))}
    known = all(p.get("resolved") is True and
                ("metered" in str(p.get("billing")) or p.get("chosen") in ("local", "mock", "harness"))
                for p in plan)
    if not (pin or (doc.get("data_journey") or {}).get("seats")):
        planned = {str(p.get("model")) for p in plan}
        known = known and models <= planned and bool(plan or not steps)
    return ("ok" if known else "unread"), metered

found = {"no": [], "outside": [], "unread": []}
billed = set()
seen, todo = set(), [(root, route)]
while todo:
    path, flags = todo.pop(0)
    real = os.path.realpath(path)
    if real in seen:
        continue
    seen.add(real)
    doc = read(path, flags) if len(seen) <= 64 else None
    if doc is None:
        found["unread"].append(path)
        continue
    verdict, metered = own(doc)
    billed |= metered
    if verdict != "ok":
        found[verdict].append(path)
    if any(h.get("kind") == "harness" for h in doc.get("hints") or []):
        found["outside"].append(path)
    judged = doc.get("judged")
    children = judged.get("children") if isinstance(judged, dict) else None
    if not isinstance(children, list):
        found["unread"].append(path)
        continue
    for child in children:
        if isinstance(child, str) and not re.match(r"[a-z][a-z0-9+-]*:", child):
            todo.append((os.path.join(os.path.dirname(path), child), route if pin else []))
        else:
            found["unread"].append(str(child))

def plain(names):
    names = sorted({re.sub(r"[^A-Za-z0-9._:/@+-]", "?", os.path.normpath(n) if n.startswith(("./", "../")) else n)[:120]
                    for n in names})
    return ", ".join(names[:3]) + (" and %d more" % (len(names) - 3) if len(names) > 3 else "")

verdict = next((v for v in ("no", "outside", "unread") if found[v]), "ok")
print("|".join((verdict, plain(billed), plain(found.get(verdict, [])))))' \
    "$nika" "$file" "$@" 2>/dev/null
}

# Judge a route, then take it, keep it aside as a question, or pass over it.
kept_flags=""
kept=""
blocked=""
offer() { # offer <kind> <the route in plain words> [<flag> <value>]
  local kind="$1" words="$2" verdict="ok" billed="" files="" flags="" why=""
  shift 2
  [ $# -gt 0 ] && flags="$1 $2"
  if [ -n "$file" ]; then # no binary or no answer reads as `unread`
    IFS='|' read -r verdict billed files <<EOF_JUDGE
$(judge "$@")
EOF_JUDGE
  fi
  case "$verdict" in
    ok)
      case "$kind:$billed" in
        *: | "paid:${2:-}") pick "$flags" "$kind · $words" ;;
        paid:*) pick "$flags" "paid · $words · every model billed: $billed" ;;
        file:*) pick "" "paid · $billed, named by this workflow, on your API key · billed per call" ;;
        *) pick "$flags" "paid · $words · but a child workflow calls $billed on your API key, billed per call" ;;
      esac
      ;;
    no)
      blocked="${blocked:-$files}"
      return 0
      ;;
    outside) why="this seat's own tools can act outside what the file allows ($files)" ;;
    *) why="the route of ${files:-this file} cannot be read before the run, and may be billed per call" ;;
  esac
  [ -n "$kept" ] && return 0
  kept_flags="$flags"
  kept="ask · ${flags:+$words · }$why${billed:+ · $billed is billed per call}"
}

# 1 · the file's own route, children included. A question about it is asked at
# once: another route would not remove it, or would replace what the file names.
if [ -n "$file" ]; then
  offer file "nothing to add: this file's own route is ready here"
  [ -n "$kept" ] && pick "" "$kept"
fi

# 2 · a signed-in seat that fits this file
if [ -n "$nika" ]; then
  seats="$("$nika" welcome --json 2>/dev/null | read_json seats "$(printf '%s' "$catalog" | read_json providers)")"
fi
if [ -n "$file" ]; then
  for seat in $seats; do
    offer seat "your agent subscription $seat, signed in on this machine · no API key, on the plan you already pay for" --access "$seat"
  done
fi

# 3 · a local Ollama that answers, with at least one model pulled
if command -v curl >/dev/null 2>&1; then
  tags="$(curl -fsS --max-time 1 http://127.0.0.1:11434/api/tags 2>/dev/null || true)"
  first="$(printf '%s' "$tags" | grep -o '"name"[[:space:]]*:[[:space:]]*"[^"]*"' | head -n 1 | sed 's/.*"\([^"]*\)"$/\1/')"
  case "$first" in
    '' | *[!A-Za-z0-9._:/-]*) ;;
    *) offer local "ollama/$first, on this computer · no API key, unpriced" --model "ollama/$first" ;;
  esac
fi

# 4 · a key that is already in the environment (names only, never values).
# The model is the strongest one its provider names, read from the binary's
# own catalog (`strongest_model`, a sourced claim: the catalog's data keeps the
# provider's page, and `catalog --json` gives the day it was read), else the
# provider's default model. No model name is
# written here: a name kept in a script outlives the model, so a provider the
# catalog does not answer for is passed over. The cheaper tier is said beside
# the route, for the person who would rather pay less.
unnamed=""
key() { # key <provider id> <key variable>
  local model="" tier="" cheaper="" words
  read -r model tier cheaper <<EOF_TIERS
$(printf '%s' "$catalog" | read_json tiers "$1")
EOF_TIERS
  if [ -z "$model" ]; then
    unnamed="${unnamed:+$unnamed, }$2"
    return 0
  fi
  model="$1/$model"
  words="$model, on your $2"
  [ "$tier" = strongest ] && words="$words · the strongest model of this provider"
  words="$words · billed per call"
  case "$cheaper" in
    '' | -) ;;
    *) words="$words · $1/$cheaper costs less" ;;
  esac
  offer paid "$words" --model "$model"
}
[ -n "${ANTHROPIC_API_KEY:-}" ] && key anthropic ANTHROPIC_API_KEY
[ -n "${OPENAI_API_KEY:-}" ] && key openai OPENAI_API_KEY
[ -n "${GEMINI_API_KEY:-}" ] && key gemini GEMINI_API_KEY
[ -n "${MISTRAL_API_KEY:-}" ] && key mistral MISTRAL_API_KEY
[ -n "${GROQ_API_KEY:-}" ] && key groq GROQ_API_KEY
[ -n "${DEEPSEEK_API_KEY:-}" ] && key deepseek DEEPSEEK_API_KEY
[ -n "${XAI_API_KEY:-}" ] && key xai XAI_API_KEY

# 5 · the route kept aside; without a file, the engine takes the seat
[ -n "$kept" ] && pick "$kept_flags" "$kept"
if [ -z "$file" ] && [ -n "$seats" ]; then
  pick "--access harness" "seat · an agent subscription signed in on this machine ($(printf '%s' "$seats" | tr '\n' ' ' | sed 's/ $//; s/ /, /g')) · no API key, on the plan you already pay for"
fi

# nothing ready: say the shortest ways out, in plain words
echo "No model is ready on this machine. Pick one:"
[ -n "$blocked" ] && echo "  (waiting for a route: $blocked; a child workflow keeps the model it names, so a missing one is named in that file)"
echo "  - use an agent subscription you already have (Claude Code, Codex, Antigravity...): sign in to it; \`nika doctor\` prints the exact line for each"
echo "  - use a local model: install Ollama, then: ollama pull qwen3.5:4b"
if [ -n "$unnamed" ] && [ -z "$catalog" ]; then
  echo "  - $unnamed is set, but no catalog could be read to name a model for it (the pick reads \`nika catalog --json\`, which needs the nika binary and Python 3): \`nika doctor\` checks the installation; or name the model yourself: --model <provider>/<model>"
elif [ -n "$unnamed" ]; then
  echo "  - $unnamed is set, but this binary's catalog names no model for it: \`nika catalog\` lists the providers it knows and \`nika doctor\` checks the installation; or name the model yourself: --model <provider>/<model>"
else
  echo "  - use an API key, billed per call: export ANTHROPIC_API_KEY=... (or OPENAI_API_KEY, GEMINI_API_KEY)"
fi
echo "  - just rehearse the steps, with no real answer: --model mock/echo"
exit 1
