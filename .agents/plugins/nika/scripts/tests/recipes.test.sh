#!/usr/bin/env bash
# recipes.test.sh: the Praxis recipes and the Praxis pattern map cannot rot.
#
# The plugin serves checked Praxis recipes (recipes/<name>/) and the pattern map
# (skills/nika-authoring/references/patterns.md) with a short index
# (recipes/INDEX.md). An agent copies a recipe and trusts its numbers, so
# every one of them is judged here by the binary, never by this file:
#
#   1. every workflow of every recipe, children included, passes
#      `nika check --json --native-strict` (exit 0, clean, native-strict
#      clean), checked from its recipe folder, as a person runs it;
#   2. each recipe.yaml says the truth: its name is its folder, its `waves`
#      is the number of waves check prints, its `builtins` are exactly the
#      builtins its files invoke, its `children` exist, and its README.md
#      exists;
#   3. every recipe is named in INDEX.md and in patterns.md;
#   4. every builtin `nika catalog --tools --json` lists has a line in
#      INDEX.md and in patterns.md or capabilities.md;
#   5. INDEX.md stays at most 3 KB (it is loaded at session start) and
#      patterns.md at most 250 lines (one read).
#
# The judge is NIKA_BIN, else the session build under CARGO_TARGET_DIR,
# else this tree's own debug build, never the PATH's `nika` (as
# check-on-edit.test.sh resolves it). With none, the test says SKIP
# visibly: nothing was asserted.
#
# Usage: recipes.test.sh  (exit 0 = all green or SKIP)
set -uo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
KIT="$(cd "$HERE/../.." && pwd)"
REPO="$(cd "$KIT/../../.." && pwd)"
JUDGE=""
for candidate in \
  "${NIKA_BIN:-}" \
  "${CARGO_TARGET_DIR:-}/debug/nika" \
  "$REPO/target/debug/nika"; do
  if [ -n "$candidate" ] && [ -x "$candidate" ]; then
    JUDGE="$candidate"
    break
  fi
done
if [ -z "$JUDGE" ]; then
  printf 'SKIP recipes.test: no nika to judge with (set NIKA_BIN, or build target/debug/nika); nothing was asserted\n'
  exit 0
fi
command -v python3 >/dev/null 2>&1 || {
  echo "FAIL recipes.test: python3 is absent, so nothing was compared" >&2
  exit 1
}

HOME_DIR="$(mktemp -d)"
trap 'rm -rf "$HOME_DIR"' EXIT

NIKA_KEYCHAIN=off HOME="$HOME_DIR" python3 -I - "$KIT" "$JUDGE" <<'PY'
import json
import os
import re
import subprocess
import sys
from pathlib import Path

kit = Path(sys.argv[1])
judge = sys.argv[2]
recipes = kit / "recipes"
index = recipes / "INDEX.md"
patterns = kit / "skills/nika-authoring/references/patterns.md"
capabilities = kit / "skills/nika-authoring/references/capabilities.md"
fails = 0
checked = 0


def fail(message):
    global fails
    fails += 1
    print(f"FAIL {message}")


def nika(args, cwd):
    run = subprocess.run([judge, *args], cwd=cwd, capture_output=True, text=True, timeout=120)
    return run.returncode, run.stdout


def meta(path):
    """The flat recipe.yaml subset: `key: scalar` and `key: [a, b]`."""
    out = {}
    for line in path.read_text().splitlines():
        if not line or line.startswith("#") or line.startswith(" "):
            continue
        key, _, value = line.partition(":")
        value = value.strip()
        if value.startswith("[") and value.endswith("]"):
            out[key] = [v.strip() for v in value[1:-1].split(",") if v.strip()]
        else:
            out[key] = value
    return out


def mentions(text, name):
    return re.search(re.escape(name) + r"(?![a-z_])", text) is not None


for doc in (index, patterns, capabilities):
    if not doc.is_file():
        fail(f"{doc.relative_to(kit)} is missing")
        sys.exit(1)
index_text = index.read_text()
patterns_text = patterns.read_text()
capabilities_text = capabilities.read_text()

folders = sorted(p for p in recipes.iterdir() if p.is_dir() and not p.name.startswith("."))
if not folders:
    fail("recipes/ holds no recipe")
for folder in folders:
    name = folder.name
    workflow = folder / "workflow.nika"
    if not workflow.is_file():
        fail(f"{name}: no workflow.nika")
        continue
    files = [workflow, *sorted((folder / "lib").glob("*.nika"))]
    waves = None
    for f in files:
        rel = f.relative_to(folder)
        rc, out = nika(["check", str(rel), "--json", "--native-strict"], folder)
        checked += 1
        try:
            report = json.loads(out)
        except ValueError:
            fail(f"{name}/{rel}: check printed no JSON (exit {rc})")
            continue
        if rc != 0 or report.get("clean") is not True or report.get("native_strict_clean") is not True:
            codes = [x.get("code") for x in report.get("findings") or []]
            fail(f"{name}/{rel}: check exit {rc}, clean {report.get('clean')}, "
                 f"native_strict_clean {report.get('native_strict_clean')}, findings {codes}")
        if f == workflow:
            waves = len(report.get("waves") or [])
    card = folder / "recipe.yaml"
    if not card.is_file():
        fail(f"{name}: no recipe.yaml")
        continue
    m = meta(card)
    if m.get("recipe") != name:
        fail(f"{name}/recipe.yaml names recipe {m.get('recipe')!r}")
    if waves is not None and m.get("waves") != str(waves):
        fail(f"{name}/recipe.yaml says {m.get('waves')} waves, check prints {waves}")
    used = sorted({b for f in files for b in re.findall(r'tool:\s*"?(nika:[a-z_]+)', f.read_text())})
    if sorted(m.get("builtins") or []) != used:
        fail(f"{name}/recipe.yaml lists builtins {m.get('builtins')}, its files invoke {used}")
    for child in m.get("children") or []:
        if not (folder / child).is_file():
            fail(f"{name}/recipe.yaml names child {child}, which does not exist")
    if not (folder / "README.md").is_file():
        fail(f"{name}: no README.md")
    if not mentions(index_text, name):
        fail(f"recipes/INDEX.md does not name the recipe {name}")
    if not mentions(patterns_text, f"recipes/{name}"):
        fail(f"patterns.md does not name recipes/{name}")

rc, out = nika(["catalog", "--tools", "--json"], kit)
try:
    builtins = [t["name"] for t in json.loads(out)["tools"]]
except (ValueError, KeyError, TypeError):
    builtins = []
    fail(f"`nika catalog --tools --json` gave no tool list (exit {rc})")
for b in builtins:
    if not mentions(index_text, b):
        fail(f"recipes/INDEX.md has no line for {b}")
    if not (mentions(patterns_text, b) or mentions(capabilities_text, b)):
        fail(f"neither patterns.md nor capabilities.md names {b}")

size = len(index_text.encode())
if size > 3072:
    fail(f"recipes/INDEX.md is {size} bytes, over the 3 KB loaded at session start")
lines = len(patterns_text.splitlines())
if lines > 250:
    fail(f"patterns.md is {lines} lines, over 250")

if fails:
    print(f"{fails} failure(s)")
    sys.exit(1)
print(f"ok   {len(folders)} recipes, {checked} workflows clean, {len(builtins)} builtins covered, "
      f"INDEX.md {size} bytes, patterns.md {lines} lines")
PY
