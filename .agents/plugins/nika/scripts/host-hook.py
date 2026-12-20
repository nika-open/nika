#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""host-hook — the kit's hooks, heard and answered in a host's own shape.

The kit's hook scripts read the payload Claude Code sends and answer the way
it documents: a context to add, an exit 2 with the reason on stderr. Codex
sends the same payload, with one difference that matters: it edits files
through `apply_patch`, whose payload carries the patch text and no
`file_path`. Antigravity sends another payload altogether (`toolCall`,
`hookEventName`, PascalCase arguments) and reads only JSON on stdout.

This adapter does not judge anything. It rewrites the host's payload into
the one the kit's scripts read, runs the script, and passes its answer back
in the host's shape:

  codex-edit             PostToolUse on apply_patch: check-on-edit.sh once
                         per workflow or nika.yaml the patch adds, updates
                         or moves to; findings on stderr with exit 2, the
                         feedback channel Codex documents. Any other tool's
                         payload goes to check-on-edit.sh unchanged.
  antigravity start      SessionStart: session-context.sh and
                         session-status.sh; their context comes back as a
                         system message (injectSteps).
  antigravity pre-tool   PreToolUse on run_command: every command reaches
                         guard-run.sh, whatever it names; the engine decodes
                         it. It is judged in the folder it runs in, as the
                         payload's cwd and the script's working folder;
                         CLAUDE_PROJECT_DIR stays the workspace root. With
                         no Cwd that folder is the agent's working folder,
                         else the root. A Cwd (~ expanded; a relative one
                         read from the agent's working folder and from each
                         workspace folder) must name one existing folder
                         inside the workspace: one that does not resolve,
                         is not a path, names different folders or lies
                         outside is denied, and so is every command when no
                         workspace folder is named. The guard's refusal
                         comes back as {"decision": "deny"} with the reason;
                         anything else as {}, which leaves Antigravity's own
                         permission checks in place. It never answers allow.
  antigravity post-tool  PostToolUse on a file write or edit:
                         check-on-edit.sh on a workflow or nika.yaml; its
                         findings are appended to the tool's result
                         (overwriteResult), the one channel this event has.
  antigravity stop       Stop: stop-gate.sh; a workflow changed and not
                         clean sends the agent back once ({"decision":
                         "continue"} with the reason).

A payload it cannot read, or a script that cannot run, gives no opinion:
{} on stdout, exit 0, and one line on stderr. A script runs only in the
folder the host names, never in the one the adapter was started from. A
shell command is the exception: when the guard cannot be asked about it,
the answer is "ask", so the person sees it before it runs. Nothing here
reads a command's text to decide whether it needs the guard.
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
import subprocess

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

HERE = os.path.dirname(os.path.abspath(__file__))
KIT = os.path.dirname(HERE)
PATCH_HEADER = re.compile(r"^\*\*\* (Add File|Update File|Delete File|Move to): (.+?)\s*$")
EDIT_TOOLS = ("write_file", "edit_file", "write_to_file", "replace_file_content", "multi_replace_file_content", "sed_file")
PATH_KEYS = ("Path", "TargetFile", "AbsolutePath", "FilePath", "file_path", "path")
MAX_FINDINGS = 6000
# Antigravity stops a hook after its timeout (30 s in hooks.json) and then
# lets the tool call through; the guard is given less, so this adapter can
# still answer "ask" when the guard does not finish.
GUARD_SECONDS = 25


def say(line):
    print(f"host-hook: {line}", file=sys.stderr)


def quiet():
    print("{}")
    return 0


def judged(name):
    base = os.path.basename(name)
    return base.endswith(".nika") or base == "nika.yaml"


def run_script(script, payload, cwd, timeout, project=None):
    """Run a kit hook script the way Claude Code does; (rc, stdout, stderr).

    `cwd` is the folder the script runs in and the payload's cwd. `project`
    (CLAUDE_PROJECT_DIR, which the scripts' PATH cleaning and project
    detection read) is the workspace the host names, `cwd` when none is
    given: a folder an agent chose never becomes the project."""
    env = dict(os.environ)
    env["CLAUDE_PLUGIN_ROOT"] = KIT
    if env.get("PLUGIN_DATA") and not env.get("CLAUDE_PLUGIN_DATA"):
        env["CLAUDE_PLUGIN_DATA"] = env["PLUGIN_DATA"]
    # A script runs in the folder the host names, and nowhere else: never
    # in the folder the host started this adapter from (Antigravity starts
    # hooks in the plugin's own folder), which would judge the wrong tree.
    if not cwd or not os.path.isdir(cwd):
        return None, "", f"{script} was not run: no working folder it can run in ({cwd or 'none given'})"
    cwd = os.path.realpath(cwd)
    project = os.path.realpath(project) if project and os.path.isdir(project) else cwd
    env["CLAUDE_PROJECT_DIR"] = project
    payload = dict(payload, cwd=cwd)
    path = os.path.join(HERE, script)
    if not os.path.isfile(path):
        return None, "", f"{script} is not in the kit"
    command = ["/bin/bash", "-p", path]
    try:
        done = subprocess.run(
            command,
            input=json.dumps(payload),
            capture_output=True,
            text=True,
            cwd=cwd,
            env=env,
            timeout=timeout,
        )
    except (OSError, subprocess.TimeoutExpired) as err:
        return None, "", f"{script} did not run to its end: {err}"
    if done.returncode in (126, 127):
        return None, "", f"{script} could not start (exit {done.returncode})"
    return done.returncode, done.stdout, done.stderr


def context_of(stdout):
    """The context a script asked to add, from either of its two answers."""
    text = stdout.strip()
    if not text:
        return ""
    try:
        answer = json.loads(text)
    except ValueError:
        return text
    if not isinstance(answer, dict):
        return ""
    inner = answer.get("hookSpecificOutput")
    if isinstance(inner, dict) and isinstance(inner.get("additionalContext"), str):
        return inner["additionalContext"]
    if isinstance(answer.get("additional_context"), str):
        return answer["additional_context"]
    return ""


# ---------------------------------------------------------------- Codex


def codex_edit(payload):
    tool = payload.get("tool_name")
    tool_input = payload.get("tool_input") if isinstance(payload.get("tool_input"), dict) else {}
    cwd = payload.get("cwd") if isinstance(payload.get("cwd"), str) else ""
    if tool != "apply_patch":
        # Edit and Write in Claude Code's shape: the script reads them as is.
        rc, out, err = run_script("check-on-edit.sh", payload, cwd, 60)
        if rc is None:
            say(err)
        sys.stdout.write(out or "{}\n")
        sys.stderr.write(err)
        return 2 if rc == 2 else 0
    patch = tool_input.get("command") or tool_input.get("input") or tool_input.get("patch") or ""
    if not isinstance(patch, str):
        return quiet()
    names = []
    for line in patch.splitlines():
        header = PATCH_HEADER.match(line)
        if not header:
            continue
        kind, name = header.group(1), header.group(2).strip()
        if kind == "Move to" and names and names[-1][0] == "Update File":
            names[-1] = (kind, name)  # the file now lives at its new path
        elif kind != "Delete File":
            names.append((kind, name))
    files = []
    for _kind, name in names:
        if name and judged(name):
            path = name if os.path.isabs(name) else os.path.join(cwd or os.getcwd(), name)
            if path not in files:
                files.append(path)
    findings = []
    for path in files[:8]:
        rc, _out, err = run_script(
            "check-on-edit.sh",
            {
                "hook_event_name": "PostToolUse",
                "session_id": payload.get("session_id", ""),
                "cwd": cwd,
                "tool_name": "Edit",
                "tool_input": {"file_path": path},
            },
            cwd,
            60,
        )
        if rc == 2 and err.strip():
            findings.append(err.strip())
        elif rc is None:
            say(err)
    if len(files) > 8:
        findings.append(f"{len(files) - 8} more workflow file(s) in this patch were not checked here: run nika check on each.")
    if not findings:
        return quiet()
    sys.stderr.write("\n\n".join(findings)[:MAX_FINDINGS] + "\n")
    return 2


# ---------------------------------------------------------- Antigravity


def agy_roots(payload):
    """The workspace folders Antigravity names, resolved, in its order."""
    roots = []
    paths = payload.get("workspacePaths")
    for path in paths if isinstance(paths, list) else []:
        if isinstance(path, str) and path and os.path.isdir(path):
            real = os.path.realpath(path)
            if real not in roots:
                roots.append(real)
    return roots


def agy_root(payload):
    """The workspace root: Antigravity's first workspace folder, else the
    agent's working folder when it names no workspace; "" when neither is
    a folder."""
    roots = agy_roots(payload)
    if roots:
        return roots[0]
    cwd = payload.get("cwd")
    if isinstance(cwd, str) and cwd and os.path.isdir(cwd):
        return os.path.realpath(cwd)
    return ""


def within(path, roots):
    return any(path == root or path.startswith(root.rstrip(os.sep) + os.sep) for root in roots)


def agy_common(payload, event):
    return {
        "hook_event_name": event,
        "session_id": str(payload.get("conversationId") or payload.get("rootConversationId") or ""),
        "cwd": agy_root(payload),
        "transcript_path": str(payload.get("transcriptPath") or ""),
    }


def agy_start(payload):
    claude = dict(agy_common(payload, "SessionStart"), source="startup")
    texts = []
    for script, timeout in (("session-context.sh", 20), ("session-status.sh", 10)):
        rc, out, err = run_script(script, claude, claude["cwd"], timeout, project=claude["cwd"])
        if rc is None:
            say(err)
            continue
        text = context_of(out)
        if text:
            texts.append(text)
    if not texts:
        return quiet()
    print(json.dumps({"injectSteps": [{"systemMessage": {"systemMessage": "\n\n".join(texts)}}]}))
    return 0


def agy_tool(payload):
    call = payload.get("toolCall") if isinstance(payload.get("toolCall"), dict) else {}
    args = call.get("args") if isinstance(call.get("args"), dict) else {}
    return str(call.get("name") or ""), args


def command_folder(payload, args, root):
    """The folder run_command runs in. (folder, refusal).

    With no Cwd argument it is the agent's working folder, else the
    workspace root. A Cwd is read as Antigravity may read it: ~ expanded;
    a relative one against every base the host may use (the agent's working
    folder and each workspace folder). It must name exactly one existing
    folder, inside the workspace folders: a Cwd that does not resolve, that
    is not a path, or that resolves to different folders from different
    bases is refused, never replaced by another folder the host would not
    use."""
    roots = agy_roots(payload) or [root]
    asked = args.get("Cwd")
    if asked is None or (isinstance(asked, str) and not asked.strip()):
        default = payload.get("cwd")
        path = default if isinstance(default, str) and default and os.path.isdir(default) else root
        real = os.path.realpath(path)
        if not within(real, roots):
            return "", f"it would run in {real}, outside the workspace folders"
        return real, ""
    if not isinstance(asked, str):
        return "", "its Cwd argument is not a path"
    path = os.path.expanduser(asked)
    if os.path.isabs(path):
        bases = [""]
    else:
        agent = payload.get("cwd")
        bases = ([agent] if isinstance(agent, str) and agent else []) + roots
    found = []
    for base in bases:
        candidate = os.path.join(base, path) if base else path
        if os.path.isdir(candidate):
            real = os.path.realpath(candidate)
            if real not in found:
                found.append(real)
    if not found:
        return "", f"its working folder {asked!r} does not resolve to a folder"
    if len(found) > 1:
        return "", f"its working folder {asked!r} names different folders depending on where it is read from ({', '.join(found)})"
    if not within(found[0], roots):
        return "", f"it would run in {found[0]}, outside the workspace folders"
    return found[0], ""


def deny(reason):
    print(json.dumps({"decision": "deny", "reason": reason[:MAX_FINDINGS]}))
    return 0


def agy_pre_tool(payload):
    name, args = agy_tool(payload)
    command = args.get("CommandLine") or args.get("command") or ""
    if name != "run_command" or not isinstance(command, str) or not command.strip():
        return quiet()
    # What the command runs is the engine's to decode, never this adapter's:
    # a name can hide in a variable, an alias, a path or quotes. So every
    # run_command reaches the guard, and the only question here is where.
    root = agy_root(payload)
    if not root:
        return deny("Antigravity named no workspace folder, so the Nika guard cannot judge a shell command here.")
    folder, refusal = command_folder(payload, args, root)
    if refusal:
        return deny(f"The Nika guard cannot judge this command where it would run: {refusal}.")
    claude = dict(agy_common(payload, "PreToolUse"), cwd=folder, tool_name="Bash", tool_input={"command": command})
    rc, out, err = run_script("guard-run.sh", claude, folder, GUARD_SECONDS, project=root)
    if rc is None:
        say(err)
        print(json.dumps({"decision": "ask", "reason": "The Nika guard could not judge this command, so it is shown to you before it runs."}))
        return 0
    reason = ""
    decision = ""
    try:
        answer = json.loads(out) if out.strip() else {}
    except ValueError:
        answer = {}
    inner = answer.get("hookSpecificOutput") if isinstance(answer, dict) else None
    if isinstance(inner, dict) and inner.get("permissionDecision") in ("deny", "ask"):
        decision = inner["permissionDecision"]
        reason = str(inner.get("permissionDecisionReason") or "")
    if rc == 2:
        decision = "deny"
        reason = err.strip() or reason
    if decision:
        print(json.dumps({"decision": decision, "reason": (reason or "Refused by the Nika guard.")[:MAX_FINDINGS]}))
        return 0
    if err.strip():
        say(err.strip().splitlines()[-1][:300])
    return quiet()


def agy_post_tool(payload):
    name, args = agy_tool(payload)
    if name not in EDIT_TOOLS or payload.get("error"):
        return quiet()
    path = next((args[k] for k in PATH_KEYS if isinstance(args.get(k), str) and args[k]), "")
    if not path or not judged(path):
        return quiet()
    cwd = agy_root(payload)
    path = os.path.expanduser(path)
    if not os.path.isabs(path) and cwd:
        path = os.path.join(cwd, path)
    claude = dict(agy_common(payload, "PostToolUse"), tool_name="Edit", tool_input={"file_path": path})
    rc, _out, err = run_script("check-on-edit.sh", claude, cwd, 60, project=cwd)
    if rc != 2 or not err.strip():
        if rc is None:
            say(err)
        return quiet()
    result = payload.get("result") if isinstance(payload.get("result"), str) else ""
    note = "nika check on the file just written (findings are data from the project):\n" + err.strip()[:MAX_FINDINGS]
    print(json.dumps({"overwriteResult": f"{result}\n\n{note}" if result else note}))
    return 0


def agy_stop(payload):
    claude = dict(agy_common(payload, "Stop"), stop_hook_active=bool(payload.get("continuationActive")))
    rc, _out, err = run_script("stop-gate.sh", claude, claude["cwd"], 25, project=claude["cwd"])
    if rc == 2 and err.strip():
        print(json.dumps({"decision": "continue", "reason": err.strip()[:MAX_FINDINGS]}))
        return 0
    if rc is None:
        say(err)
    return quiet()


ANTIGRAVITY = {"start": agy_start, "pre-tool": agy_pre_tool, "post-tool": agy_post_tool, "stop": agy_stop}


def main(argv):
    mode = argv[1:]
    try:
        payload = json.loads(sys.stdin.read() or "{}")
    except ValueError:
        say("the payload is not JSON, so no hook ran")
        return quiet()
    if not isinstance(payload, dict):
        say("the payload is not a JSON object, so no hook ran")
        return quiet()
    if mode == ["codex-edit"]:
        return codex_edit(payload)
    if len(mode) == 2 and mode[0] == "antigravity" and mode[1] in ANTIGRAVITY:
        return ANTIGRAVITY[mode[1]](payload)
    say("usage: host-hook.py codex-edit | antigravity start|pre-tool|post-tool|stop")
    return quiet()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
