#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""render-hosts — the files a host needs that the kit's sources do not carry.

The kit keeps one source per piece: a command in commands/<name>.md, a role
in agents/<name>.md. Claude Code and Cursor read both forms as they are.
Two hosts read neither form:

- Codex deprecates commands and reads a plugin's skills only from the
  direct children of skills/ when the plugin root holds an Agent Plugins
  manifest, which this kit's does. Its roles are TOML files, and a plugin
  cannot carry them: they are installed into the Codex home or a project's
  .codex/agents/.
- Antigravity loads no commands from a plugin folder it reads in place
  (a workspace's .agents/plugins/, a copied folder) and reads its skills
  from skills/.

So this script renders, from the sources and nothing else:

- skills/<command>/SKILL.md for each command: the command's description and
  text under a short note for a host that leaves the command's two
  placeholders as written. Claude Code loads the command first when a skill
  and a command share a name (measured on 2.1.349), so it keeps running the
  command itself.
- .codex-plugin/agents/<role>.toml for each role: its name, description,
  effort and text, plus the skills it starts from and, for a role that may
  not write, the sentence that says so first (a Codex role cannot change the
  session's sandbox, so the sentence is all a role can hold there).

The rendered files are committed. `--check` renders in memory and fails on
a stale, missing or extra file, so a change to a command or a role that was
not rendered is caught by the kit's tests, with the one line to run.

Usage:
  render-hosts.py           write the rendered files
  render-hosts.py --check   compare only; exit 1 with the differences
"""

# >>> nika-isolated: every kit Python script starts with this same block,
# before any other import (a test keeps the copies identical). The kit's
# manifests start a hook script through python-hook.sh, which runs it with
# -I from the start. Started by its shebang instead (an agent running a
# helper), the script runs without -I, so PYTHONPATH and the user's site
# folder would decide what its imports load: it starts itself again in
# isolated mode first. What that first interpreter loads before this line
# comes from the environment it was given (see the README).
import os, sys

if not sys.flags.isolated:
    os.execv(sys.executable, [sys.executable, "-I", os.path.abspath(__file__), *sys.argv[1:]])
# <<< nika-isolated

import json
import re
from pathlib import Path

# >>> nika-clean-path: every kit Python script opens with this same block,
# before it starts any program (a test keeps the copies identical). Hosts
# start hooks in the open project, and the PATH can name folders the
# repository holds, by a relative entry or by an absolute one that leads
# there. Only the absolute entries whose real folder lies outside the
# project are kept, as those real folders: the project is each of
# CLAUDE_PROJECT_DIR, CURSOR_PROJECT_DIR and the working folder, with the
# git work tree around each, never the home or a folder above it (the same
# rule as the bash block).
def _nika_clean_path(env):
    def real(path):
        return os.path.realpath(path) if os.path.isabs(path) and os.path.isdir(path) else ""

    def within(path, root):
        return path == root or path.startswith(root.rstrip(os.sep) + os.sep)

    try:
        here = os.getcwd()
    except OSError:
        here = ""
    home = real(env.get("HOME", "")) or os.sep
    roots = []
    for start in (env.get("CLAUDE_PROJECT_DIR", ""), env.get("CURSOR_PROJECT_DIR", ""), here):
        folder = real(start)
        top = folder
        while top and top != os.sep and not os.path.exists(os.path.join(top, ".git")):
            top = os.path.dirname(top)
        roots += [r for r in (folder, top) if r and r != os.sep and not within(home, r)]
    kept = []
    for entry in env.get("PATH", "").split(os.pathsep):
        folder = real(entry)
        if folder and not any(within(folder, root) for root in roots):
            kept.append(folder)
    return os.pathsep.join(kept) or os.pathsep.join(("/usr/bin", "/bin"))


os.environ["PATH"] = _nika_clean_path(os.environ)
# <<< nika-clean-path

KIT = Path(__file__).resolve().parent.parent
RENDERED_MARK = "rendered-from:"

# Codex reasoning effort accepts these words; a role's effort outside them
# is left to the session.
CODEX_EFFORTS = {"minimal", "low", "medium", "high", "xhigh"}
WRITE_TOOLS = {"Write", "Edit", "MultiEdit", "NotebookEdit"}


class RenderError(Exception):
    pass


def split_frontmatter(text: str, source: str) -> tuple[list[str], str]:
    if not text.startswith("---\n"):
        raise RenderError(f"{source}: no frontmatter")
    end = text.find("\n---\n", 4)
    if end < 0:
        raise RenderError(f"{source}: the frontmatter is not closed")
    return text[4:end].split("\n"), text[end + 5 :]


def scalar(lines: list[str], key: str, source: str) -> str | None:
    for line in lines:
        if line.startswith(f"{key}:"):
            value = line[len(key) + 1 :].strip()
            if len(value) >= 2 and value[0] == value[-1] == '"':
                try:
                    return json.loads(value)
                except ValueError as err:
                    raise RenderError(f"{source}: {key} is not a readable quoted value") from err
            if len(value) >= 2 and value[0] == value[-1] == "'":
                return value[1:-1].replace("''", "'")
            if value.startswith(("'", '"')):
                raise RenderError(f"{source}: {key} opens a quote it never closes")
            return value
    return None


def block_list(lines: list[str], key: str) -> list[str]:
    items: list[str] = []
    inside = False
    for line in lines:
        if line.startswith(f"{key}:"):
            inside = line.strip() == f"{key}:"
            continue
        if inside:
            if line.startswith("  - "):
                items.append(line[4:].strip())
            else:
                break
    return items


def yaml_plain(value: str, source: str) -> str:
    # The descriptions are plain scalars in the sources; a renderer that
    # re-quoted them could turn a colon or a hash into a different value.
    if "\n" in value or value.startswith(("'", '"', "[", "{", "&", "*", "!", "|", ">", "%", "@", "`")):
        raise RenderError(f"{source}: the description cannot be written as a plain YAML value")
    if ": " in value or " #" in value:
        return json.dumps(value, ensure_ascii=False)
    return value


def command_skill(path: Path) -> tuple[str, str]:
    name = path.stem
    source = f"commands/{path.name}"
    if not re.fullmatch(r"[a-z0-9](?:[a-z0-9-]*[a-z0-9])?", name) or "--" in name:
        raise RenderError(f"{source}: '{name}' is not a skill name (lowercase letters, digits, hyphens)")
    if (KIT / "skills" / name).exists() and not is_rendered(KIT / "skills" / name / "SKILL.md"):
        raise RenderError(f"{source}: skills/{name}/ already holds a skill of its own")
    lines, body = split_frontmatter(path.read_text(encoding="utf-8"), source)
    description = scalar(lines, "description", source)
    if not description:
        raise RenderError(f"{source}: no description")
    if len(description) > 1024:
        raise RenderError(f"{source}: the description is over 1024 characters")
    hint = scalar(lines, "argument-hint", source)
    asks = f" The person's request ({hint}) is" if hint else " The person's request is"
    text = (
        "---\n"
        f"name: {name}\n"
        f"description: {yaml_plain(description, source)}\n"
        "---\n"
        f"<!-- {RENDERED_MARK} commands/{name}.md by scripts/render-hosts.py; edit the command, then run the script. -->\n"
        "\n"
        f"> This skill is the kit's `/{name}` command, for a host that loads skills and not\n"
        f"> commands.{asks} their own message, unchanged:\n"
        "> where the text below names the arguments placeholder, read their message.\n"
        "> Where it names the plugin-root placeholder, use the folder two levels above\n"
        "> this SKILL.md (the one that holds `scripts/` and `bin/`). A step that names a\n"
        "> kit script also says how to do it with the `nika` binary alone.\n"
        "\n"
        f"{body.lstrip(chr(10))}"
    )
    return f"skills/{name}/SKILL.md", text


def toml_string(value: str) -> str:
    return json.dumps(value, ensure_ascii=False)


def toml_multiline(value: str, source: str) -> str:
    if "'''" in value:
        raise RenderError(f"{source}: the text holds ''' and cannot be a TOML literal string")
    return "'''\n" + value + "'''"


def codex_role(path: Path) -> tuple[str, str]:
    source = f"agents/{path.name}"
    lines, body = split_frontmatter(path.read_text(encoding="utf-8"), source)
    name = scalar(lines, "name", source)
    description = scalar(lines, "description", source)
    if not name or not description:
        raise RenderError(f"{source}: a role needs a name and a description")
    if name != path.stem:
        raise RenderError(f"{source}: the name '{name}' is not the file's")
    effort = scalar(lines, "effort", source) or ""
    tools = {t.strip() for t in (scalar(lines, "tools", source) or "").split(",") if t.strip()}
    skills = block_list(lines, "skills")
    preface: list[str] = []
    # A role with a memory folder writes there (the debugger does); Codex
    # gives a role none, and its text says what to do then.
    if tools and not tools & WRITE_TOOLS and not scalar(lines, "memory", source):
        preface.append(
            "This role edits no file and writes none, through any tool or the shell. "
            "Codex gives a role the session's own sandbox, so this sentence is the only "
            "thing that holds it to that: say so if a step would need a write."
        )
    if skills:
        named = ", ".join(f"`nika:{s}`" for s in skills)
        preface.append(f"Load the skill{'s' if len(skills) > 1 else ''} {named} before the first step.")
    instructions = "\n\n".join(preface + [body.strip()]) + "\n"
    rows = [
        f"# {RENDERED_MARK} agents/{path.name} by scripts/render-hosts.py; edit the role, then run the script.",
        f"name = {toml_string(name)}",
        f"description = {toml_string(description)}",
    ]
    if effort in CODEX_EFFORTS:
        rows.append(f"model_reasoning_effort = {toml_string(effort)}")
    rows.append(f"developer_instructions = {toml_multiline(instructions, source)}")
    return f".codex-plugin/agents/{name}.toml", "\n".join(rows) + "\n"


def is_rendered(path: Path) -> bool:
    try:
        head = path.read_text(encoding="utf-8")[:600]
    except OSError:
        return False
    return RENDERED_MARK in head


def render() -> dict[str, str]:
    out: dict[str, str] = {}
    for path in sorted((KIT / "commands").glob("*.md")):
        rel, text = command_skill(path)
        out[rel] = text
    for path in sorted((KIT / "agents").glob("*.md")):
        rel, text = codex_role(path)
        out[rel] = text
    return out


def on_disk() -> set[str]:
    found = set()
    for path in (KIT / "skills").glob("*/SKILL.md"):
        if is_rendered(path):
            found.add(path.relative_to(KIT).as_posix())
    for path in (KIT / ".codex-plugin" / "agents").glob("*.toml"):
        found.add(path.relative_to(KIT).as_posix())
    return found


def main(argv: list[str]) -> int:
    check = argv[1:] == ["--check"]
    if argv[1:] not in ([], ["--check"]):
        print(__doc__.split("Usage:")[1].strip(), file=sys.stderr)
        return 64
    try:
        wanted = render()
    except RenderError as err:
        print(f"render-hosts: {err}", file=sys.stderr)
        return 2
    present = on_disk()
    stale = [rel for rel, text in wanted.items() if (KIT / rel).is_file() and (KIT / rel).read_text(encoding="utf-8") != text]
    missing = [rel for rel in wanted if not (KIT / rel).is_file()]
    extra = sorted(present - set(wanted))
    if check:
        for rel in stale:
            print(f"stale   {rel}")
        for rel in missing:
            print(f"missing {rel}")
        for rel in extra:
            print(f"extra   {rel} (its source is gone)")
        if stale or missing or extra:
            print("run: python3 .agents/plugins/nika/scripts/render-hosts.py", file=sys.stderr)
            return 1
        print(f"render-hosts: {len(wanted)} rendered files match their sources")
        return 0
    for rel in extra:
        target = KIT / rel
        target.unlink()
        if target.parent.name != "agents" and not any(target.parent.iterdir()):
            target.parent.rmdir()
    for rel, text in wanted.items():
        target = KIT / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        if not target.is_file() or target.read_text(encoding="utf-8") != text:
            target.write_text(text, encoding="utf-8")
            print(f"wrote   {rel}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
