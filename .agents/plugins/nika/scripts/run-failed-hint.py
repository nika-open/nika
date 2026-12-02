#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""run-failed-hint — PostToolUseFailure: read the trace before a second run.

A `nika run` that stopped (exit 1, or 130 when it was cancelled) already
had effects: files written, calls paid, maybe a message sent. The reflex
after a red exit is to run again; that repeats them. This hook hands the
agent the trace to read first. It tells two other exits apart: a pause
(exit 4) is answered by the person and not retried, and a refusal before
anything ran (exit 2, the file; exit 3, the environment) left no trace, so
the newest trace in the project is an older run's and is not named. A
refused `--resume` is its own case: the trace it names is unchanged, and
the next step is the same resume line, never a run from the start. On
exit 3 the binary names what the resume left out (an input, a model or an
access the first run was given); on exit 2 the file is fixed first.

It reads the hook payload on stdin and the trace folder; it never calls
the binary. Any other failed command draws no output. It cannot block and
always exits 0; a payload it cannot read is said in one `systemMessage`.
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

import glob
import json
import re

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

RUN = re.compile(r"""(?:^|[\s;&|(/"'])nika(?:-[\w.]+)?["']?\s+run(?:\s|$)""")
TRACE = re.compile(r"^[A-Za-z0-9_./:-]+\.ndjson$")
RESUME = re.compile(r"(?:^|\s)--resume(?:[\s=]|$)")


def newest_trace(cwd):
    """The newest trace by modification time; a link that leads nowhere is not one."""
    newest, when = None, -1.0
    for path in glob.glob(os.path.join(cwd, ".nika", "traces", "*.ndjson")):
        try:
            stamp = os.path.getmtime(path)
        except OSError:
            continue
        if stamp > when:
            newest, when = path, stamp
    if newest is None:
        return None
    path = os.path.relpath(newest, cwd)
    return path if TRACE.match(path) else None


def main():
    try:
        payload = json.load(sys.stdin)
        command = str((payload.get("tool_input") or {}).get("command") or "")
    except (json.JSONDecodeError, UnicodeDecodeError, AttributeError):
        print(json.dumps({"systemMessage": "nika run-failed hint: the hook payload was not readable, so no hint was given"}))
        return 0
    if payload.get("tool_name") != "Bash" or not RUN.search(command):
        return 0
    found = re.match(r"\s*Exit code (\d+)", str(payload.get("error") or ""))
    code = int(found.group(1)) if found else None
    cwd = payload.get("cwd") if os.path.isdir(str(payload.get("cwd") or "")) else os.getcwd()
    trace = newest_trace(cwd)
    where = f"`{trace}`" if trace else "the newest trace (`nika trace ls` names it)"
    if code == 4:
        text = (
            "Exit 4 from `nika run` is a pause, not a failure: the run waits for the person. "
            "Show them its question exactly as the run recorded it (the paused frame carries it, "
            "and `/nika:pending` prints it with the resume line), wait for their own answer, then "
            f"resume with `--resume <trace> --answer <task>=<their answer>` on {where}. "
            "Never answer it yourself and do not start the run again."
        )
    elif code in (2, 3) and RESUME.search(command):
        cause = (
            "the file: the findings `nika check` prints, or a cost floor above the ceiling. Make "
            "the one fix"
            if code == 2
            else "the environment, and on a resume most often something the first run was given "
            "that this line leaves out: every `--var` the first run was given must be given again "
            "(the refusal names the one left out), and so must its `--model` and its `--access`. "
            "Add what the refusal names"
        )
        text = (
            f"Exit {code} from `nika run --resume` means the binary refused the resume before "
            "anything ran: no step ran, nothing was paid, the resume left no trace and the trace "
            f"it names is unchanged. Exit {code} is {cause}, then run the same resume line again, "
            "with the person's own answer unchanged. Do not start over: a fresh run repeats what "
            "the first run already did."
        )
    elif code in (2, 3):
        cause = (
            "the file: the findings `nika check` prints, or a cost floor above the ceiling"
            if code == 2
            else "the environment: most often no model route is ready (`NIKA-1800`)"
        )
        text = (
            f"Exit {code} from `nika run` is a refusal before anything ran: no step ran, nothing "
            "was paid, and this run left no trace. Do not read a trace for it: the newest one in "
            f"the project belongs to an older run. Exit {code} is {cause}. Say one sentence, make "
            "the one fix, then run from the start."
        )
    else:
        said = f"exit {code}" if code is not None else "a red exit"
        text = (
            f"This `nika run` failed ({said}). Read what happened before any second run: "
            f"`nika trace outputs <trace> --json` on {where} names the task that failed and its "
            "code, and `nika explain <code>` teaches the fix. A run from the start repeats every "
            "effect the first one already had (files written, calls paid, anything sent). After "
            "the repair, `nika check` the file. Running again needs the person's yes; with it, "
            "prefer `nika run <file> <same flags and vars> --resume <trace>`, which skips what "
            "settled, and read its first line: a trace that « carries no resume keys » runs "
            "everything again."
        )
    print(json.dumps({"hookSpecificOutput": {"hookEventName": "PostToolUseFailure", "additionalContext": text}}))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception:  # pylint: disable=broad-except
        # The header's promise: this hook cannot block, whatever it met.
        sys.exit(0)
