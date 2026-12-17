#!/usr/bin/env bash
# host-manifests.test.sh · each host's manifest names what that host loads,
# and every file it names is there.
#
# Laws under test:
#   - the rendered files match their sources (render-hosts.py --check): a
#     command changed and not rendered never ships to Codex or Antigravity
#     as its older text, and every command has its skill;
#   - Codex reads the root plugin.json when it declares the Agent Plugins
#     schema, and takes hooks from it only through its "com.openai"
#     extension: the extension names the Codex hook file, and its interface
#     is the one .codex-plugin/plugin.json carries for releases that read it;
#   - no Codex manifest names commands: Codex deprecates them, and its own
#     conversion skips every command that reads its arguments;
#   - every hook command in the Codex and Antigravity hook files names a kit
#     script that exists (through python-hook.sh, a .py beside it);
#   - Antigravity: its manifest takes precedence over the root one, so it
#     carries the kit's name and the root's version, and a logo that exists;
#     its MCP file starts the same oracle as Claude Code's;
#   - each Codex role parses, and there is one per kit role.
#
# Usage: host-manifests.test.sh  (exit 0 = all green)
set -uo pipefail

KIT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
command -v python3 >/dev/null 2>&1 || {
  echo "FAIL host-manifests.test: python3 is absent, so no manifest was read" >&2
  exit 1
}

fails=0
if out="$(python3 -I "$KIT/scripts/render-hosts.py" --check 2>&1)"; then
  echo "ok   $out"
else
  echo "FAIL the rendered host files do not match their sources:"
  printf '%s\n' "$out" | sed 's/^/     /'
  fails=$((fails + 1))
fi

# The check sees a change: a copy of the kit whose command was edited after
# rendering, and one whose command was removed, both fail --check.
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/kit/scripts"
cp -R "$KIT/commands" "$KIT/agents" "$KIT/skills" "$KIT/.codex-plugin" "$T/kit/"
cp "$KIT/scripts/render-hosts.py" "$T/kit/scripts/"
printf '\nOne more line.\n' >>"$T/kit/commands/check.md"
if python3 -I "$T/kit/scripts/render-hosts.py" --check >"$T/out" 2>&1; then
  echo "FAIL a command edited after rendering passes --check"
  fails=$((fails + 1))
elif grep -q 'stale   skills/check/SKILL.md' "$T/out"; then echo "ok   a command edited after rendering is named stale"; else
  echo "FAIL a stale command is not named: $(cat "$T/out")"
  fails=$((fails + 1))
fi
rm "$T/kit/commands/check.md"
if ! python3 -I "$T/kit/scripts/render-hosts.py" --check >"$T/out" 2>&1 && grep -q 'extra   skills/check/SKILL.md' "$T/out"; then echo "ok   a skill whose command is gone is named extra"; else
  echo "FAIL a skill whose command is gone is not named: $(cat "$T/out")"
  fails=$((fails + 1))
fi

# Played, not only read: each Antigravity hook command runs as Antigravity
# runs it (sh, from a folder that holds a planted scripts/python-hook.sh).
# With PLUGIN_ROOT set, the kit's launcher runs and the planted one never
# does; with PLUGIN_ROOT unset, nothing runs at all.
mkdir -p "$T/hostile/scripts" "$T/stubkit/scripts"
printf '#!/bin/bash\ntouch "%s/planted-ran"\necho planted\n' "$T" >"$T/hostile/scripts/python-hook.sh"
chmod +x "$T/hostile/scripts/python-hook.sh"
cp "$KIT/scripts/python-hook.sh" "$T/stubkit/scripts/"
printf 'import sys\nprint("kit " + " ".join(sys.argv[1:]))\n' >"$T/stubkit/scripts/host-hook.py"
while IFS= read -r command; do
  [ -n "$command" ] || continue
  rm -f "$T/planted-ran"
  out="$(cd "$T/hostile" && PLUGIN_ROOT="$T/stubkit" sh -c "$command" </dev/null 2>/dev/null)"
  if [ ! -e "$T/planted-ran" ] && [ "${out%% *}" = kit ]; then echo "ok   hooks.json · '${command##*host-hook.py }' runs the kit's launcher from a planted folder"; else
    echo "FAIL hooks.json · '$command' did not run the kit's launcher (out: $out)"
    fails=$((fails + 1))
  fi
  rm -f "$T/planted-ran"
  if (cd "$T/hostile" && env -u PLUGIN_ROOT sh -c "$command" </dev/null >/dev/null 2>&1) || [ -e "$T/planted-ran" ]; then
    echo "FAIL hooks.json · '$command' ran something with PLUGIN_ROOT unset"
    fails=$((fails + 1))
  else echo "ok   hooks.json · '${command##*host-hook.py }' runs nothing when PLUGIN_ROOT is unset"; fi
done < <(python3 -I -c 'import json,sys
d = json.load(open(sys.argv[1]))
for groups in d["nika"].values():
    for g in groups:
        for h in g.get("hooks", [g]):
            print(h["command"])' "$KIT/hooks.json")

python3 -I - "$KIT" <<'PY' || fails=$((fails + 1))
import json
import re
import sys
import tomllib
from pathlib import Path

kit = Path(sys.argv[1])
bad = 0


def check(ok, message, detail=""):
    global bad
    if ok:
        print(f"ok   {message}")
    else:
        bad += 1
        print(f"FAIL {message}{': ' + detail if detail else ''}")


def load(rel):
    return json.loads((kit / rel).read_text(encoding="utf-8"))


root = load("plugin.json")
codex = load(".codex-plugin/plugin.json")
openai = (root.get("extensions") or {}).get("com.openai") or {}
check(root.get("$schema", "").startswith("https://agent-plugins.org/schemas/"), "the root manifest declares the Agent Plugins schema Codex reads first")
check(openai.get("hooks") == "./.codex-plugin/hooks.json", "the root manifest's com.openai extension names the Codex hook file", str(openai.get("hooks")))
check(codex.get("hooks") == openai.get("hooks"), "the Codex manifest names the same hook file")
check(openai.get("interface") == codex.get("interface"), "the extension's interface is the Codex manifest's")
check("commands" not in codex, "the Codex manifest names no commands")
check(codex.get("skills") == "./skills/", "the Codex manifest reads skills/", str(codex.get("skills")))

commands = sorted(p.stem for p in (kit / "commands").glob("*.md"))
missing = [c for c in commands if not (kit / "skills" / c / "SKILL.md").is_file()]
check(not missing, f"each of the {len(commands)} commands is also a skill", ", ".join(missing))


def hook_commands(node):
    if isinstance(node, dict):
        if isinstance(node.get("command"), str):
            yield node["command"]
        for value in node.values():
            yield from hook_commands(value)
    elif isinstance(node, list):
        for value in node:
            yield from hook_commands(value)


# A hook starts the kit's scripts from the root its host names, never from
# a relative path: a host that starts hooks in the project would run the
# project's own scripts/ instead. Codex sets CLAUDE_PLUGIN_ROOT for a
# plugin's hooks; Antigravity sets PLUGIN_ROOT (measured on 1.5.32), and an
# unset one stops the command (:?) rather than naming /scripts.
ANCHOR = {
    ".codex-plugin/hooks.json": '/bin/bash -p "${CLAUDE_PLUGIN_ROOT}"/scripts/',
    "hooks.json": '/bin/bash -p "${PLUGIN_ROOT:?}"/scripts/',
}
for rel in (".codex-plugin/hooks.json", "hooks.json"):
    commands_named = list(hook_commands(load(rel)))
    check(bool(commands_named), f"{rel} names hook commands")
    loose = [c for c in commands_named if not c.startswith(ANCHOR[rel]) or "./" in c]
    check(not loose, f"{rel} · every command starts from the host's plugin root", "; ".join(loose))
    for command in commands_named:
        script = re.search(r"scripts/([A-Za-z0-9_.-]+)", command)
        ok = bool(script) and (kit / "scripts" / script.group(1)).is_file()
        if ok and script.group(1) == "python-hook.sh":
            target = command.split("python-hook.sh", 1)[1].split()
            ok = bool(target) and (kit / "scripts" / target[0]).is_file()
        check(ok, f"{rel} · {command.split('scripts/', 1)[-1]} exists in the kit")

agy = load(".antigravity-plugin/plugin.json")
check(agy.get("name") == root.get("name"), "the Antigravity manifest carries the kit's name")
check(agy.get("version") == root.get("version"), "the Antigravity manifest carries the root's version", f"{agy.get('version')} vs {root.get('version')}")
check((kit / agy.get("logo", "")).is_file(), "the Antigravity logo exists", str(agy.get("logo")))
check(len(agy.get("suggestedPrompts", [])) <= 3, "at most three suggested prompts (Antigravity's limit)")
check(load("mcp_config.json")["mcpServers"]["nika"] == load(".mcp.json")["mcpServers"]["nika"], "mcp_config.json starts the same oracle as .mcp.json")
hooks = load("hooks.json")
check(set(hooks) == {"nika"}, "hooks.json holds one named group, nika")
check(set(hooks.get("nika", {})) <= {"SessionStart", "PreToolUse", "PostToolUse", "PreInvocation", "PostInvocation", "Stop"}, "hooks.json uses Antigravity's events only")

roles = sorted(p.stem for p in (kit / "agents").glob("*.md"))
toml_roles = sorted(p.stem for p in (kit / ".codex-plugin" / "agents").glob("*.toml"))
check(roles == toml_roles, "one Codex role per kit role", f"{roles} vs {toml_roles}")
for rel in sorted((kit / ".codex-plugin" / "agents").glob("*.toml")):
    try:
        role = tomllib.loads(rel.read_text(encoding="utf-8"))
        ok = role.get("name") == rel.stem and role.get("description") and role.get("developer_instructions")
        check(bool(ok), f"the Codex role {rel.stem} has a name, a description and instructions")
    except tomllib.TOMLDecodeError as err:
        check(False, f"the Codex role {rel.stem} parses", str(err))

sys.exit(1 if bad else 0)
PY

if [ "$fails" -eq 0 ]; then echo "all green"; else
  echo "$fails failure(s)"
  exit 1
fi
