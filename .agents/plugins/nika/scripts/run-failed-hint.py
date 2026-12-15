#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""run-failed-hint — PostToolUseFailure: read the trace before a second run.

A `nika run` that stopped (exit 1, or 130 when it was cancelled) already
had effects: files written, calls paid, maybe a message sent. The reflex
after a red exit is to run again; that repeats them. This hook hands the
agent the trace to read first: the newest one of the folder the run
started in, which is the session's folder moved by each plain `cd` the
command line holds before the run. A trace last written long before the
hook ran belongs to an older run and is not named, and a folder the
command line does not let it read names none. It tells two other exits apart: a pause
(exit 4) is answered by the person and not retried, and a refusal before
anything ran (exit 2, the file; exit 3, the environment) left no trace, so
the newest trace in the project is an older run's and is not named. A
refused `--resume` is its own case: the trace it names is unchanged, and
the next step is the same resume line, never a run from the start. On
exit 3 the binary names what the resume left out (an input, a model or an
access the first run was given); on exit 2 the file is fixed first.

The exit code in the payload is the whole line's. It is read as the
run's only when `nika run` is the last command of the line: after it come
only its own arguments, redirections, and at most a final `| tee`,
`| tail`, `| head` or `| cat`. On any other line (a command chained
after the run, a pipe into another program, a second run) the code may
belong to another command: the hint says so, states no exit meaning, and
names the newest trace written within the last few minutes, if any.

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
import shlex
import time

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


# A failed run wrote its last event when it stopped, moments before this
# hook; the rest leaves room for what the same command line did after it.
FRESH_SECONDS = 600
FOLDER = re.compile(r"^/[A-Za-z0-9_./:-]*$")
# What a `cd` target must not hold for its folder to be read from the text.
UNREAD = frozenset("$`*?[]{}~\\")
# Words that move the shell's folder, or run text this hook does not read.
MOVERS = frozenset(("pushd", "popd", "eval", "source", ".", "exec", "builtin", "command"))
# What may follow the run's own words without taking its exit code: a
# redirection (its target is the next word), and one final pipe into a
# program that only passes the text on. Each of these fails with 1 at
# most, which the hint reads as a run to read, never as a refusal (2, 3)
# or a pause (4).
REDIRECTIONS = frozenset((">", ">>", "<", ">&", "<&", "&>", "&>>", ">|", "<>", "<<<"))
SINKS = frozenset(("tee", "tail", "head", "cat"))
OPERATORS = frozenset(";&|()<>")


def run_is_last(command):
    """Whether the line's exit code is the code of its one `nika run`.

    True when the line holds one `nika run` and nothing after it but its
    own arguments, redirections, a final `;`, and at most one last pipe
    into one of `SINKS`. A second run, a `;`, `&&`, `||` or `&` followed by
    another command, a pipe into any other program, a here-document, a
    group or a quote this hook cannot close all make it False: the code
    may then belong to another command.
    """
    runs = list(RUN.finditer(command))
    if len(runs) != 1:
        return False
    tail = command[runs[0].end() :]
    if "<<" in tail.replace("<<<", ""):
        return False
    lexer = shlex.shlex(tail.replace("\n", " ; "), posix=True, punctuation_chars=OPERATORS)
    lexer.whitespace_split = True
    # A `#` inside a word is not a comment for the shell; read every word.
    lexer.commenters = ""
    try:
        tokens = list(lexer)
    except ValueError:
        return False
    index, ended, piped = 0, False, False
    while index < len(tokens):
        token = tokens[index]
        if not set(token) <= OPERATORS:
            if ended:
                return False
            index += 1
        elif token in REDIRECTIONS:
            index += 2
        elif token == ";":
            ended, index = True, index + 1
        elif token in ("|", "|&") and not ended and not piped:
            following = tokens[index + 1] if index + 1 < len(tokens) else ""
            if os.path.basename(following) not in SINKS:
                return False
            piped, index = True, index + 2
        else:
            return False
    return True


def run_folder(command, cwd):
    """The folder the `nika run` of `command` started in, or None.

    It is `cwd` moved by each `cd <folder>` that stands alone between `&&`,
    `;` or a line end before the run. None when the line may have moved the
    folder in a way the text does not give: a variable, `cd -`, a bare `cd`,
    a subshell, a pipe, a job in the background, `pushd`, a `cd` that only
    runs when another command failed, a here-document, or a quoted text
    that holds one of `; & | ( )` (a command line passed to another shell).
    """
    found = RUN.search(command)
    head = command[: found.start()] if found else ""
    if found and command[found.start()] in ";&|(\n":
        head += command[found.start()]
    if "<<" in head or quotes_an_operator(head):
        return None
    tokens = None
    # The run's own program may open a quote the head does not close.
    for closing in ("", '"', "'"):
        lexer = shlex.shlex((head + closing).replace("\n", " ; "), posix=True, punctuation_chars=";&|()")
        lexer.whitespace_split = True
        try:
            tokens = list(lexer)
            break
        except ValueError:
            continue
    if tokens is None:
        return None
    folder, words, after_or = cwd, [], False
    for token in tokens:
        if not set(token) <= set(";&|()"):
            words.append(token)
            continue
        if token not in ("&&", ";", "||"):
            return None
        folder = moved(folder, words, after_or)
        if folder is None:
            return None
        words, after_or = [], token == "||"
    # What is left is the start of the run's own command: it moves nothing.
    return None if words and words[0] in MOVERS | {"cd"} else folder


def quotes_an_operator(text):
    """Whether a quoted stretch of `text` holds one of `; & | ( )`."""
    quote, escaped = None, False
    for char in text:
        if escaped:
            escaped = False
        elif char == "\\" and quote != "'":
            escaped = True
        elif quote is None:
            quote = char if char in "\"'" else None
        elif char == quote:
            quote = None
        elif char in ";&|()":
            return True
    return False


def moved(folder, words, after_or):
    """`folder` after the command `words`, or None when it cannot be read."""
    if not words or words[0] not in MOVERS | {"cd"}:
        return folder
    target = words[2:] if words[1:2] == ["--"] else words[1:]
    if words[0] != "cd" or after_or or len(target) != 1:
        return None
    if target[0] == "-" or UNREAD & set(target[0]):
        return None
    return os.path.normpath(os.path.join(folder, target[0]))


def newest_trace(cwd):
    """The newest trace of `cwd` by modification time, and whether it is this run's.

    Returns `(path, fresh)`: the path relative to `cwd`, or None when the
    folder holds no trace; `fresh` is false when that trace was last written
    more than `FRESH_SECONDS` ago, so it belongs to an older run. A link
    that leads nowhere is not a trace.
    """
    newest, when = None, -1.0
    for path in glob.glob(os.path.join(glob.escape(cwd), ".nika", "traces", "*.ndjson")):
        try:
            stamp = os.path.getmtime(path)
        except OSError:
            continue
        if stamp > when:
            newest, when = path, stamp
    if newest is None:
        return None, False
    path = os.path.relpath(newest, cwd)
    return (path if TRACE.match(path) else None), time.time() - when <= FRESH_SECONDS


def trace_to_read(command, cwd):
    """How the hint names the trace of the run that just stopped."""
    folder = run_folder(command, cwd)
    if folder is None:
        return (
            "the trace of this run (the command line changed folder in a way this hint does "
            "not read: `nika trace ls`, in the folder the run started in, names it)"
        )
    trace, fresh = newest_trace(folder)
    if trace is None:
        return "the newest trace (`nika trace ls` names it)"
    if not fresh:
        return (
            "the trace of this run (`nika trace ls` names it: the newest one in the folder was "
            "last written well before this run, so it belongs to an older run)"
        )
    if os.path.normpath(folder) == os.path.normpath(cwd):
        return f"`{trace}`"
    if FOLDER.match(folder):
        return f"`{trace}` in `{folder}`, the folder the run started in"
    return "the newest trace of the folder the run started in (`nika trace ls` there names it)"


def recent_trace(command, cwd):
    """What the hint says about the trace when the exit code may be another command's."""
    minutes = FRESH_SECONDS // 60
    folder = run_folder(command, cwd)
    if folder is None:
        return (
            "the command line changed folder in a way this hint does not read, so run "
            "`nika trace ls` in the folder the run started in: it lists each trace with its age"
        )
    trace, fresh = newest_trace(folder)
    if trace is None or not fresh:
        return (
            f"no trace of the folder the run started in was written in the last {minutes} "
            "minutes, and a run refused before it started writes none: `nika check <file>` "
            "names what refused it"
        )
    if os.path.normpath(folder) == os.path.normpath(cwd):
        named = f"`{trace}`"
    elif FOLDER.match(folder):
        named = f"`{trace}` in `{folder}`"
    else:
        named = "in the folder the run started in"
    return (
        f"the newest trace written in the last {minutes} minutes is {named}; `nika trace ls` "
        "shows its age, to be sure it is this line's run"
    )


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
    if not run_is_last(command):
        said = f"exit {code}" if code is not None else "its red exit"
        text = (
            "On this line `nika run` is not the last command, or this hint cannot tell, so "
            f"{said} is the whole line's and may belong to another command: it says nothing "
            f"sure about the run. Read what the run did first: {recent_trace(command, cwd)}. "
            "`nika trace outputs <trace> --json` names the task that failed and its code, and a "
            "trace that ends paused waits for the person's answer: show them its question word "
            "for word and never answer it yourself. Running again needs the person's yes, since "
            "a run from the start repeats every effect the first one already had. Next time, "
            "give `nika run` a line of its own."
        )
        print(json.dumps({"hookSpecificOutput": {"hookEventName": "PostToolUseFailure", "additionalContext": text}}))
        return 0
    where = trace_to_read(command, cwd)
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
