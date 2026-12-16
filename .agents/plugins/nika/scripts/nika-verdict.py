#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""nika-verdict — the audit in plain words.

`nika check --json` is the source of truth; this script only re-tells it
in sentences a person can approve in ten seconds: what the file reads,
where it sends, what it can cost, whether it asks first, and whether it
is ready. No engine code, no second opinion: every line is read off the
payload, and an unknown shape is reported as unknown, never guessed.

Usage:
  nika-verdict.py <file.nika> [--model <provider/model>] [--json]

Exit code: the one `nika check` returned (0 the check passes, though the
verdict can still say the run would refuse the file · 2 findings · other =
the check itself could not run; 124 = it did not answer within 60 s).

NIKA_KIT_TIMEOUT_SECONDS replaces the 60 s given to the binary (tests).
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
import math
import re
import subprocess
from decimal import ROUND_CEILING, Context, Decimal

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

KNOWN_KINDS = {
    "trifecta": (
        "It reads private files, takes in outside content and can send data "
        "out, with no question asked first. Add an approval step before the reads."
    ),
}


def nika_bin(location):
    """The absolute nika the kit resolver (bin/nika-kit) names for `location`.

    The resolver takes NIKA_BIN only as an absolute path and searches the
    PATH's absolute folders only, so the open project never supplies the
    binary. When it names none, or cannot run, there is no binary.
    """
    kit = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "bin", "nika-kit")
    try:
        out = subprocess.run(
            ["bash", "-p", kit, "--path", location],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=15,
        )
    except (OSError, subprocess.SubprocessError):
        out = None
    found = out.stdout.strip() if out is not None and out.returncode == 0 else ""
    if not os.path.isabs(found):
        raise FileNotFoundError("the kit resolver named no nika binary")
    return found


def seconds():
    try:
        value = float(os.environ.get("NIKA_KIT_TIMEOUT_SECONDS") or 60)
    except ValueError:
        return 60.0
    return value if math.isfinite(value) and value > 0 else 60.0


# Set by main: every way out speaks the format asked for.
AS_JSON = False


def stop(message, code):
    """End with `message` and the exit code `code`: never « ready », in plain words or JSON."""
    if AS_JSON:
        print(json.dumps({"exit": code, "ready": False, "lines": [message]}))
    else:
        print(message)
    sys.exit(code)


def run_check(path, model):
    try:
        cmd = [nika_bin(os.path.dirname(os.path.abspath(path))), "check", path, "--json"]
        if model:
            cmd += ["--model", model]
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=seconds(),
        )
    except FileNotFoundError:
        stop("nika is not installed: curl -LsSf https://nika.sh/install.sh | sh", 127)
    except subprocess.TimeoutExpired:
        stop(
            f"The check did not answer within {seconds():g} s, "
            "so there is no verdict on this file.",
            124,
        )
    try:
        report = json.loads(proc.stdout)
    except (ValueError, RecursionError):
        # Not JSON, a number past Python's digit limit, or nesting past its recursion limit.
        report = None
    if isinstance(report, dict):
        return proc.returncode, report
    tail = (proc.stderr or proc.stdout).strip().splitlines()[-1:] or ["no output"]
    stop(f"The check could not read this file: {tail[0][:200]}", proc.returncode or 1)


def listing(items, empty):
    items = [str(i) for i in items if i]
    if not items:
        return empty
    if len(items) > 4:
        return ", ".join(items[:4]) + f" and {len(items) - 4} more"
    return ", ".join(items)


def as_list(value):
    """`value` when the report gives a list there, else nothing: an odd shape never stops a line."""
    return value if isinstance(value, list) else []


def as_dict(value):
    """`value` when the report gives an object there, else an empty one."""
    return value if isinstance(value, dict) else {}


def seat_name(ref):
    """The seat a journey names: `{"id": "codex"}`, or `{"id": null}` when a launch chooses it."""
    seat_id = ref.get("id") if isinstance(ref, dict) else None
    return f"the seat {seat_id}" if seat_id else "a seat chosen at launch"


def seat_lines(journey):
    """One line per seat the file declares, then one per model whose terms a dated source states.

    A report from a binary that names no seat has no `seats`: nothing is added.
    """
    lines = []
    for seat in as_list(journey.get("seats")):
        if not isinstance(seat, dict):
            continue
        tasks = as_list(seat.get("tasks"))
        terms = [t for t in as_list(seat.get("terms")) if isinstance(t, dict)]
        if not terms:
            says = "its terms are unknown"
        elif seat.get("terms_unknown_for"):
            says = "its terms are unknown, except for the models below"
        else:
            says = "its terms are below"
        count = f"{len(tasks)} task" + ("" if len(tasks) == 1 else "s")
        if seat.get("local_models"):
            goes = "the task data goes to it"
        else:
            goes = "the task data leaves this machine through it"
        text = f"{seat_name(seat.get('seat'))}, for {count}: {goes}, and {says}"
        if seat.get("local_models"):
            text += "; its model runs on this machine, but the seat still receives the data"
        lines.append("Goes through: " + text)
        for t in terms:
            lines.append(
                f"  {t.get('model')}: {t.get('says')} ({t.get('source')}, read {t.get('read_on')})"
            )
    return lines


def number(value):
    """`value` as a float when the report gives a number there, else nothing."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        value = float(value)
    except OverflowError:
        return None
    return value if math.isfinite(value) else None


def side_costs(cost):
    """The spend beside the model output, as the check prices it: paid media and tool calls.

    A media row the catalog does not price (and the run does not decide) is spend the check
    cannot bound; a tool call of the `unpriced` class is spend it does not know.
    """
    lines = []
    media = [m for m in as_list(cost.get("media")) if isinstance(m, dict)]
    if any(m.get("priced") is not True and m.get("run_decided") is not True for m in media):
        lines.append(
            "  - a paid media call has no catalog price: its spend is unknown, "
            "and a cost cap refuses it"
        )
    elif any(m.get("run_decided") is True for m in media):
        lines.append("  - a paid media call's price is known only when the run resolves it")
    elif media:
        lines.append("  - paid media calls add their catalog price, beside this total")
    mcp = [c for c in as_list(cost.get("mcp")) if isinstance(c, dict)]
    classes = {c.get("class") for c in mcp if isinstance(c.get("class"), str)}
    # A local server's call is never called free: it keeps the price its data gives, if any.
    local_unpriced = any(
        c.get("class") == "local" and number(c.get("nano_usd_per_call")) is None for c in mcp
    )
    if "unpriced" in classes:
        lines.append("  - a connected tool call has no price: its spend is unknown")
    elif local_unpriced:
        lines.append("  - a local connected tool call has no stated price")
    elif "priced" in classes or "local" in classes:
        lines.append("  - priced connected tool calls add their price, beside this total")
    return lines


def joined(named, parts):
    """The named items (truncated past four), then every part, which is never truncated."""
    return ", ".join([text for text in [listing(named, "")] + parts if text])


# A model a template names, unless it is a plain `const.` reference (the file's own value):
# an input, a task's output or any other expression is named only at launch or at run.
CONST_MODEL = re.compile(
    r"^\s*\$\{\{\s*const\s*"  # ${{ const
    r"(\.[\w-]+|\[\s*(?:'[^']*'|\"[^\"]*\")\s*\])+"  # .name or ['name'], one or more
    r"\s*\}\}\s*$"  # }}
)


def run_named(model):
    """Whether `model` is a template the run resolves, not a plain `const.` reference."""
    text = str(model or "")
    return "${{" in text and not CONST_MODEL.match(text)


def is_mock(provider):
    """The mock provider, as the engine folds it: ASCII letters in any case, nothing else."""
    text = str(provider or "")
    return text.isascii() and text.lower() == "mock"


def off_machine_models(journey):
    """Whether a model the file calls directly, never through a seat, may run off this machine.

    A model in the cloud, or one whose place the check does not know.
    """
    return any(
        isinstance(e, dict)
        and not isinstance(e.get("seat"), dict)
        and e.get("locus") != "local"
        and not is_mock(e.get("provider"))
        for e in as_list(journey.get("model_endpoints"))
    )


def money(value):
    """An upper bound in dollars, rounded up: a bound never reads lower than it is."""
    if not value:
        return "$0"
    places = Decimal("0.01") if value >= 1 else Decimal("0.0001")
    # Room for every digit of the largest float and its cents: quantize never runs out.
    room = Context(prec=400)
    text = f"{Decimal(repr(value)).quantize(places, rounding=ROUND_CEILING, context=room):f}"
    return "$" + (text if value >= 1 else text.rstrip("0").rstrip("."))


def verdict(report):
    if report.get("parse_fatal"):
        # The check stopped at the parse: it states nothing of what the file reads or costs.
        lines = [
            "The check could not parse this file, so it says nothing yet of what it reads, "
            "sends or costs"
        ]
        return lines + closing(report)
    return facts(report) + closing(report)


def strings(*values):
    """Every non-empty string of the given lists, once, in order."""
    out = []
    for value in values:
        for item in as_list(value):
            if isinstance(item, str) and item and item not in out:
                out.append(item)
    return out


def facts(report):
    """What the file reads, reaches, runs on and costs, as the report states it.

    The check names what it can pin; it never states that nothing leaves the machine, so no
    line here does either: with nothing named, a line says the check names nothing.
    """
    permits = report.get("permits")
    stated = isinstance(permits, dict)
    needed = as_dict(as_dict(permits).get("needed"))
    # The boundary the run admits: a program, a seat or an agent may use any of it.
    declared = as_dict(as_dict(permits).get("declared"))
    # A face the check could not pin (a path, a host or a program computed at run, a workflow
    # it calls): `needed` is then a floor, never the whole answer.
    partial = as_dict(as_dict(permits).get("partial"))
    fs = as_dict(needed.get("fs"))
    # The tools the body uses: a grant no task uses asks nothing and calls nothing.
    tools = strings(needed.get("tools"))
    journey = as_dict(report.get("data_journey"))
    cost = as_dict(report.get("cost"))
    seats = bool(as_list(journey.get("seats")))

    # The parser admits only `nika` and `mcp` before a colon: a connected tool says `mcp:`.
    mcp_tools = [t for t in tools if t.startswith("mcp:")]
    # A pattern admits what the engine's matcher says, and a grant and an agent list read a bare
    # `*` differently: name the patterns, never guess « any » or « none ».
    patterns = [t for t in tools if not t.startswith("!") and any(c in t for c in "*?[")]
    lines = []
    unstated = "not stated by the check"
    run_paths = partial.get("fs") is True or partial.get("exec") is True
    run_hosts = partial.get("net") is True or partial.get("exec") is True
    called = partial.get("composed") is True
    touched = ["paths only the run knows"] * run_paths
    touched += ["what a workflow it calls touches"] * called
    reads = joined(strings(fs.get("read")), touched + ["what the seat reads on its own"] * seats)
    lines.append("Reads: " + (reads or ("no file the check names" if stated else unstated)))
    writes = joined(strings(fs.get("write")), touched)
    if writes:
        lines.append("Writes: " + writes)
    hosts = strings(
        as_dict(needed.get("net")).get("http"), as_dict(declared.get("net")).get("http")
    )
    tasks = [t for t in as_list(cost.get("tasks")) if isinstance(t, dict)]
    beyond = (
        ["the model below"] * off_machine_models(journey)
        + ["the model a launch or the run names"] * any(run_named(t.get("model")) for t in tasks)
        + ["the provider of a paid media call"] * bool(as_list(cost.get("media")))
        + ["the connected tools below"] * bool(mcp_tools)
        + ["the tools its patterns admit"] * bool(patterns)
        + ["the seat below, which receives the task data"] * seats
        + ["hosts only the run knows"] * run_hosts
        + ["what a workflow it calls reaches"] * called
    )
    reach = joined(hosts, beyond)
    lines.append("Can reach: " + (reach or ("no host the check names" if stated else unstated)))
    if mcp_tools:
        lines.append(
            "Uses connected tools: "
            + listing(mcp_tools, "")
            + " (the check does not know what these tools read or send)"
        )
    if partial.get("exec") is True:
        lines.append("Runs programs on this machine: yes, some only the run names")
    elif needed.get("exec"):
        lines.append("Runs programs on this machine: yes")
    if called:
        lines.append("A workflow it calls has effects of its own: the check judges it on its own")
    # The tools the file grants, when they are not exactly the ones its steps name: a pattern,
    # a grant a workflow it calls needs, or one an agent may pick. Named, never judged unused.
    granted = strings(declared.get("tools"))
    if granted and set(granted) != set(tools):
        lines.append("Granted tools: " + listing(granted, ""))

    seen = []
    # The tasks of a seat whose every model runs on this machine: only there does Nika know it.
    local_seated = {
        task
        for row in as_list(journey.get("seats"))
        if isinstance(row, dict) and row.get("local_models")
        for task in as_list(row.get("tasks"))
        if isinstance(task, str)
    }
    for endpoint in as_list(journey.get("model_endpoints")):
        if not isinstance(endpoint, dict) or not isinstance(endpoint.get("task", ""), str):
            continue
        seat = endpoint.get("seat")
        if isinstance(seat, dict):
            # A seated call goes through the seat, under its terms: never the API's.
            where = "through " + seat_name(seat)
            if is_mock(endpoint.get("provider")):
                # The run never seats the mock: a seated one is a default, and the model a
                # launch names may be any model.
                where = "a default: the model a launch names goes " + where
            elif endpoint.get("locus") == "local" and endpoint.get("task") in local_seated:
                # A local default an input gives is not known to run here: a launch may name
                # any model, and the seat then says the data leaves this machine.
                where = "on this machine, " + where
        elif is_mock(endpoint.get("provider")):
            where = "a stand-in that repeats the prompt, for rehearsals"
        elif endpoint.get("locus") == "local":
            where = "on this machine"
        elif endpoint.get("locus") == "cloud":
            where = "in the cloud"
        else:
            where = "where it runs is not known to the check"
        text = f"{endpoint.get('model', 'unknown model')} ({where}"
        if endpoint.get("locus") != "local" and not isinstance(seat, dict):
            keep = endpoint.get("retention")
            trains = endpoint.get("trains")
            if keep not in (None, "", "unknown"):
                # The catalog states a number of days, or a sentence: quote a sentence as is.
                text += (
                    f", keeps data {keep} days" if str(keep).isdigit() else f", retention: {keep}"
                )
            if trains == "no":
                text += ", does not train on it"
            elif trains == "yes":
                text += ", may train on it"
        text += ")"
        if text not in seen:
            seen.append(text)
    if seen:
        lines.append("Model: " + listing(seen, ""))
    lines.extend(seat_lines(journey))

    lines.extend(cost_lines(report.get("cost"), seat_routes(report, journey)))

    if "nika:prompt" in tools:
        gates = [
            m.get("gate")
            for m in as_list(report.get("trifecta_mitigations"))
            if isinstance(m, dict) and m.get("gate")
        ]
        which = f" (step `{gates[0]}`)" if gates else ""
        lines.append(
            f"Asks you first: yes{which}; with nobody there, it takes the question's default, "
            "or waits when it has none"
        )
    else:
        no = "no step of this file does" if called else "no"
        if patterns:
            # A pattern may admit `nika:prompt`: the check states no answer here.
            no = "not stated by the check (a tool pattern may admit a question)"
        lines.append("Asks you first: " + (no if stated else unstated))
    return lines


def seat_routes(report, journey):
    """The steps and the models a seat serves, as the check names them.

    A step the journey routes through a seat (named, or chosen at launch), and a model the
    access plan admits through a seat (`chosen: harness`). Their spend draws on the seat's
    subscription: Nika meters no dollar there, and the check's price is the API's.
    """
    steps = set()
    for row in as_list(journey.get("seats")):
        if isinstance(row, dict):
            steps.update(t for t in as_list(row.get("tasks")) if isinstance(t, str))
    steps.update(
        e["task"]
        for e in as_list(journey.get("model_endpoints"))
        if isinstance(e, dict)
        and isinstance(e.get("seat"), dict)
        and isinstance(e.get("task"), str)
    )
    models = {
        row.get("model")
        for row in as_list(report.get("access_plan"))
        if isinstance(row, dict)
        and row.get("chosen") == "harness"
        and row.get("resolved") is True
        and isinstance(row.get("model"), str)
    }
    return steps, models


def seated_rows(tasks, routes):
    """The cost rows of the steps a seat serves, in the check's order."""
    steps, models = routes
    return [
        t
        for t in tasks
        if isinstance(t.get("task"), str)
        and (t["task"] in steps or (isinstance(t.get("model"), str) and t["model"] in models))
    ]


def quota_lines(top, tasks, seated, calls, quota):
    """A bound whose seated share is the API counterfactual of a subscription quota.

    A seat's spend draws on its subscription, which Nika does not meter: the check prices its
    steps at API prices, so that share is a comparison, never a dollar maximum. The steps
    outside a seat keep their bound.
    """
    shares = [number(t.get("usd")) for t in seated]
    if any(share is None or share < 0 for share in shares):
        # A seated step's share is not a number: the dollars cannot be split, so none is stated.
        return ["Cost: not stated by the check (run `nika check` to read it)", "  - " + quota]
    share = min(sum(shares), top)
    rest = top - share
    # Below a billionth of the total, the rest is the float sum's own error, never spend.
    rest = 0.0 if rest <= 1e-9 * max(top, 1.0) else rest
    others = [t for t in tasks if not any(t is s for s in seated)]

    def thinks(rows):
        return any(t.get("reasoning_beyond") is True for t in rows)

    if not others and not calls:
        lines = ["Cost: " + quota]
        if share > 0:
            what = "visible output" if thinks(seated) else "model output"
            more = "; the thinking of a reasoning step counts beyond it" if thinks(seated) else ""
            lines.append(
                f"  - API counterfactual: up to {money(share)} of {what} per run at API prices"
                f"{more} (prompts not counted), never a cap on what the seat's plan bills"
            )
        return lines
    if rest == 0:
        first = "Cost: $0 of model output per run outside a seat"
    elif thinks(others):
        first = (
            f"Cost: at most {money(rest)} of visible output per run outside a seat; the "
            "thinking of a reasoning step is billed beyond it (prompts not counted)"
        )
    else:
        first = (
            f"Cost: at most {money(rest)} of model output per run outside a seat "
            "(prompts not counted)"
        )
    tail = f"; API counterfactual: up to {money(share)} more" if share > 0 else ""
    return [first, "  - " + quota + tail]


def cost_lines(value, routes=(frozenset(), frozenset())):
    """The cost, as the check states it: never a bound it does not give."""
    if not isinstance(value, dict):
        return ["Cost: not stated by the check (run `nika check` to read it)"]
    cost = value
    tasks = [t for t in as_list(cost.get("tasks")) if isinstance(t, dict)]
    # A workflow it calls spends through that child: the totals already hold the child's share.
    calls = [c for c in as_list(cost.get("composed")) if isinstance(c, dict)]
    # A route that bills a reasoning model's thinking beyond its cap: the bound is the visible
    # output's alone.
    beyond = any(t.get("reasoning_beyond") is True for t in tasks)
    side = side_costs(cost)
    seated = seated_rows(tasks, routes)
    names = listing([t["task"] for t in seated], "")
    quota = (
        f"through a seat ({names}), spend draws on its subscription quota, "
        "which Nika does not meter in dollars"
    )
    lines = []
    if not tasks and not calls:
        lines.append("Cost: no text model call" if side else "Cost: no model call")
    elif cost.get("has_unbounded"):
        lines.append("Cost: " + unbounded_reason(cost, tasks))
        if beyond:
            lines.append("  - a reasoning step also bills its thinking beyond what it shows")
        if seated:
            lines.append("  - " + quota)
    else:
        top = number(cost.get("bounded_total_usd"))
        if top is None or top < 0:
            lines.append("Cost: not stated by the check (run `nika check` to read it)")
            if seated:
                lines.append("  - " + quota)
        elif seated:
            lines.extend(quota_lines(top, tasks, seated, calls, quota))
        elif beyond:
            lines.append(
                f"Cost: at most {money(top)} of visible output per run; the thinking of a "
                "reasoning step is billed beyond it (prompts not counted)"
            )
        elif top == 0:
            lines.append("Cost: $0 of model output per run")
        else:
            lines.append(f"Cost: at most {money(top)} of model output per run (prompts not counted)")
    return lines + side


def closing(report):
    """The verdict line, and up to three reasons when the file is not ready."""
    lines = []
    findings = as_list(report.get("findings"))
    verdicts = as_dict(report.get("verdicts"))
    if ready(report):
        lines.append("Verdict: ready to run")
    elif report.get("clean") and not findings and verdicts.get("run_ready") is None:
        # The check cannot judge admission: a model arrives only when the run starts.
        lines.append(
            "Verdict: the check passes; the run decides at launch whether it admits the file"
        )
        lines.append("  - a model is known only when the run starts, so admission is judged then")
    elif report.get("clean") and not findings:
        # The check passes, but the run's own admission refuses: never « ready ».
        blockers = [b for b in as_list(verdicts.get("blockers")) if isinstance(b, str)]
        lines.append("Verdict: not ready, the run would refuse it")
        for blocker in blockers[:3]:
            lines.append(f"  - {blocker[:200]}")
        if not blockers:
            lines.append(
                "  - the check names no reason; run `nika check --json` to read its verdicts"
            )
    else:
        lines.append(f"Verdict: not ready, {len(findings)} thing(s) to fix")
        for item in findings[:3]:
            item = as_dict(item)
            kind = item.get("kind")
            plain = KNOWN_KINDS.get(kind) if isinstance(kind, str) else None
            if not plain:
                message = item.get("message")
                message = message if isinstance(message, str) else ""
                plain = message.split(" — ")[0].split(" -- ")[0][:160] or "a finding"
            ref = item.get("code") or "no code"
            lines.append(f"  - {plain} (ref {ref})")
        if len(findings) > 3:
            lines.append(f"  - and {len(findings) - 3} more")
    return lines


def ready(report):
    """Clean, no finding, and the run's own admission admits it.

    A report from a binary that writes no `verdicts.run_ready` reads as before: clean is ready.
    """
    if not report.get("clean") or as_list(report.get("findings")):
        return False
    verdicts = as_dict(report.get("verdicts"))
    return "run_ready" not in verdicts or verdicts.get("run_ready") is True


def unbounded_reason(cost, tasks):
    """Why a cost has no dollar limit, from the reasons the check gives its open steps."""
    reasons = {
        t.get("unbounded_reason")
        for t in tasks
        if isinstance(t, dict)
        and t.get("usd") is None
        and isinstance(t.get("unbounded_reason"), str)
    }
    if "NoTokenLimit" in reasons:
        return "no upper limit, because a step has no token cap"
    if "UnknownIterations" in reasons:
        return "no upper limit, because a step runs once per item of a list known only at run"
    if any(isinstance(c, dict) and c.get("has_unbounded") for c in as_list(cost.get("composed"))):
        # The row says « open », not why: the child, or a fan over a list known only at run.
        return (
            "no upper limit, because a workflow it calls has none, or is called once per item "
            "of a list known only at run"
        )
    if reasons == {"NoPrice"}:
        # Said from the row alone: no model named, one only a launch or the run names, or one
        # with no catalog price.
        priceless = [
            t for t in tasks if isinstance(t, dict) and t.get("unbounded_reason") == "NoPrice"
        ]
        if any(not t.get("model") for t in priceless):
            return "no dollar limit, because a step names no model"
        if any("${{" in str(t.get("model")) for t in priceless):
            # The cost lane prices the model text as written: a template, `const.` included.
            return (
                "no dollar limit, because a model is named by a template the check does not price"
            )
        return "no dollar limit, because a model has no catalog price"
    return "no upper limit"


def main(argv):
    global AS_JSON
    AS_JSON = "--json" in argv
    args = [a for a in argv if not a.startswith("--")]
    model = None
    if "--model" in argv:
        index = argv.index("--model")
        if index + 1 < len(argv):
            model = argv[index + 1]
            args = [a for a in args if a != model]
    if not args:
        usage = "usage: nika-verdict.py <file.nika> [--model <provider/model>] [--json]"
        if AS_JSON:
            stop(usage, 2)
        print(__doc__.strip().splitlines()[0])
        print(usage)
        return 2
    # A report may carry a lone surrogate in a string: print it escaped, never a traceback.
    sys.stdout.reconfigure(errors="backslashreplace")
    code, report = run_check(args[0], model)
    try:
        lines = verdict(report)
    except RecursionError:
        # A value nested past what Python can print, though it could parse it.
        stop("The check could not read this file: a value is nested too deep to print", code or 1)
    if "--json" in argv:
        print(json.dumps({"exit": code, "ready": ready(report), "lines": lines}))
    else:
        print("\n".join(lines))
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
