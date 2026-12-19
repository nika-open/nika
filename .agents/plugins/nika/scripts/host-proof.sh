#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# host-proof — ask each installed host what it loads from this kit.
#
# Parity between hosts is measured, never assumed. For each host named (all
# four when none is), the kit is installed into a home that exists only for
# this run, and the host's own listing command says what it loaded: no
# model is called and the person's own settings are never read or written.
#
#   claude       `claude plugin validate`: skills, commands, agents, hooks,
#                MCP and LSP servers as Claude Code reads the folder
#   codex        a local marketplace holding a copy of the kit, `codex plugin
#                add`, then the app server's skills/list and hooks/list,
#                `codex mcp list`, and the roles the spawn_agent tool offers
#                (`codex debug prompt-input`) once the kit's TOML roles are in
#                the run's Codex home
#   antigravity  `agy plugin validate --json`, `agy plugin install`, `agy
#                plugin list --json`
#   cursor       no listing command works without a signed-in session: said
#                so, never counted as a pass
#
# Each line is: host · what · expected · found. The expected numbers come
# from the kit's tree (skills, commands, roles, hook commands), so a count
# that moves with the kit moves here too. A host that is not installed is
# SKIP; a count below the expected one is FAIL. Exit 1 on any FAIL.
#
# Usage: host-proof.sh [--kit <dir>] [claude] [codex] [antigravity] [cursor]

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

set -uo pipefail

KIT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
hosts=()
while [ $# -gt 0 ]; do
  case "$1" in
    --kit)
      [ $# -ge 2 ] || {
        echo "host-proof: --kit needs a folder" >&2
        exit 64
      }
      KIT="$(cd "$2" && pwd)" || exit 64
      shift 2
      ;;
    claude | codex | antigravity | cursor)
      hosts+=("$1")
      shift
      ;;
    *)
      echo "usage: host-proof.sh [--kit <dir>] [claude] [codex] [antigravity] [cursor]" >&2
      exit 64
      ;;
  esac
done
[ "${#hosts[@]}" -gt 0 ] || hosts=(claude codex antigravity cursor)
command -v python3 >/dev/null 2>&1 || {
  echo "host-proof: python3 is needed to read the hosts' JSON" >&2
  exit 1
}

T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
fails=0
row() { # row <host> <what> <expected> <found>
  local verdict=ok
  case "$3" in
    skip) verdict=SKIP ;;
    '') ;;
    *) [ "${4:-0}" -ge "$3" ] 2>/dev/null || verdict=FAIL ;;
  esac
  [ "$verdict" = FAIL ] && fails=$((fails + 1))
  printf '%-5s %-12s %-34s expected %-4s found %s\n' "$verdict" "$1" "$2" "${3:--}" "${4:--}"
}

core=0
for f in "$KIT"/skills/*/SKILL.md; do
  [ -f "$f" ] && ! grep -q 'rendered-from:' <<<"$(head -c 600 "$f")" && core=$((core + 1))
done
cmds=0
for f in "$KIT"/commands/*.md; do [ -f "$f" ] && cmds=$((cmds + 1)); done
roles=0
for f in "$KIT"/agents/*.md; do [ -f "$f" ] && roles=$((roles + 1)); done
codex_hooks="$(python3 -I -c 'import json,sys
d=json.load(open(sys.argv[1]))["hooks"]
print(sum(len(g["hooks"]) for groups in d.values() for g in groups))' "$KIT/.codex-plugin/hooks.json" 2>/dev/null || echo 0)"
skills=$((core + cmds))

prove_claude() {
  command -v claude >/dev/null 2>&1 || {
    row claude "installed" skip
    return
  }
  claude plugin validate "$KIT" >"$T/claude.txt" 2>&1
  local n
  for what in skills commands agents hooks mcpServers lspServers; do
    n="$(grep -c "❯ $what: " "$T/claude.txt")"
    case "$what" in
      skills) row claude "skills (commands win a shared name)" "$skills" "$n" ;;
      commands) row claude "commands" "$cmds" "$n" ;;
      agents) row claude "roles" "$roles" "$n" ;;
      hooks) row claude "hook commands" 1 "$n" ;;
      *) row claude "$what" 1 "$n" ;;
    esac
  done
}

prove_codex() {
  command -v codex >/dev/null 2>&1 || {
    row codex "installed" skip
    return
  }
  local home="$T/codex-home" market="$T/codex-market" work="$T/codex-work"
  mkdir -p "$home/agents" "$market/.agents/plugins" "$work"
  cp -R "$KIT" "$market/.agents/plugins/nika"
  printf '{"name":"kit-proof","plugins":[{"name":"nika","source":{"source":"local","path":"./.agents/plugins/nika"},"policy":{"installation":"AVAILABLE","authentication":"ON_INSTALL"},"category":"Developer Tools"}]}\n' \
    >"$market/.agents/plugins/marketplace.json"
  export CODEX_HOME="$home"
  if ! (cd "$work" && codex plugin marketplace add "$market" && codex plugin add nika@kit-proof) >"$T/codex-install.txt" 2>&1; then
    row codex "plugin add" 1 0
    sed 's/^/      /' "$T/codex-install.txt" | tail -5
    unset CODEX_HOME
    return
  fi
  cp "$KIT"/.codex-plugin/agents/*.toml "$home/agents/" 2>/dev/null
  python3 -I - "$work" >"$T/codex.json" 2>/dev/null <<'PY'
import json, select, subprocess, sys, time
cwd = sys.argv[1]
p = subprocess.Popen(["codex", "app-server"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, cwd=cwd)
def send(obj):
    p.stdin.write(json.dumps(obj) + "\n"); p.stdin.flush()
def recv(want, timeout=60):
    end = time.time() + timeout
    while time.time() < end:
        if not select.select([p.stdout], [], [], 1)[0]:
            continue
        line = p.stdout.readline()
        if not line:
            break
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        if msg.get("id") == want:
            return msg.get("result") or {}
    return {}
send({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"clientInfo": {"name": "host-proof", "version": "0"}}})
recv(0)
send({"jsonrpc": "2.0", "method": "initialized"})
send({"jsonrpc": "2.0", "id": 1, "method": "skills/list", "params": {"cwds": [cwd]}})
skills = recv(1)
send({"jsonrpc": "2.0", "id": 2, "method": "hooks/list", "params": {"cwds": [cwd]}})
hooks = recv(2)
p.terminate()
data_s = (skills.get("data") or [{}])[0]
data_h = (hooks.get("data") or [{}])[0]
print(json.dumps({
    "skills": sum(1 for s in data_s.get("skills", []) if s.get("name", "").startswith("nika:")),
    "hooks": sum(1 for h in data_h.get("hooks", []) if "nika" in json.dumps(h)),
    "errors": data_s.get("errors", []) + data_h.get("errors", []) + data_h.get("warnings", []),
}))
PY
  local n
  n="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["skills"])' "$T/codex.json" 2>/dev/null || echo 0)"
  row codex "skills (commands as skills)" "$skills" "$n"
  n="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["hooks"])' "$T/codex.json" 2>/dev/null || echo 0)"
  row codex "hook commands (trusted once)" "$codex_hooks" "$n"
  n="$( (cd "$work" && codex mcp list) 2>/dev/null | grep -c '^nika ')"
  row codex "MCP oracle" 1 "$n"
  (cd "$work" && codex debug prompt-input "proof") >"$T/codex-prompt.json" 2>/dev/null
  n=0
  for f in "$KIT"/agents/*.md; do
    grep -q "$(basename "$f" .md): {" "$T/codex-prompt.json" && n=$((n + 1))
  done
  row codex "roles offered to spawn_agent" "$roles" "$n"
  unset CODEX_HOME
}

prove_antigravity() {
  command -v agy >/dev/null 2>&1 || {
    row antigravity "installed" skip
    return
  }
  local home="$T/agy-home"
  mkdir -p "$home"
  HOME="$home" agy plugin validate "$KIT" --json >"$T/agy-validate.json" 2>/dev/null
  if ! HOME="$home" agy plugin install "$KIT" >"$T/agy-install.txt" 2>&1; then
    row antigravity "plugin install" 1 0
    tail -5 "$T/agy-install.txt" | sed 's/^/      /'
    return
  fi
  HOME="$home" agy plugin list --json >"$T/agy-list.json" 2>/dev/null
  local counts
  counts="$(python3 -I -c 'import json,sys
listed = [p for p in json.load(open(sys.argv[1])) if p.get("name") == "nika"]
p = listed[0] if listed else {}
v = json.load(open(sys.argv[2])).get("components", {})
print(len(p.get("skills", [])), len(p.get("mcpServers", [])), len(p.get("hooks", [])), v.get("agents", 0), len(p.get("rules", [])))' "$T/agy-list.json" "$T/agy-validate.json" 2>/dev/null || echo "0 0 0 0 0")"
  local n_skills n_mcp n_hooks n_agents n_rules
  read -r n_skills n_mcp n_hooks n_agents n_rules <<<"$counts"
  row antigravity "skills (commands as skills)" "$skills" "$n_skills"
  row antigravity "MCP oracle" 1 "$n_mcp"
  row antigravity "hook group" 1 "$n_hooks"
  row antigravity "roles (agents/ is Claude's form)" "" "$n_agents"
  row antigravity "rules (Cursor .mdc files)" "" "$n_rules"
}

prove_cursor() {
  row cursor "listing without a session" skip
}

for host in "${hosts[@]}"; do
  "prove_$host"
done
[ "$fails" -eq 0 ] || {
  echo "$fails count(s) below what the kit carries"
  exit 1
}
