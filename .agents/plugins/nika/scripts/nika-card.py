#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""nika-card — what a workflow touches, how deep it is, what a run costs.

One page for the plan gate, the reviewer and the hand-over. Every line is
read off `nika check --json --native-strict` and `nika inspect --format
json`; nothing is judged by reading the YAML. Where the binary does not say
(it names a host, not whether a call there reads or sends), the card says
so instead of guessing. What the check could not pin (an address, a path or
a program computed at run, a workflow the file calls) is named as such: an
effect is « no » only when the check pinned the whole file. A model in the
cloud receives the task data, so it stands on « leaves the machine » with the
terms the check states for its provider; while no model is chosen, or while
the launch names it, the card says the answer depends on the model. A local
engine whose address the environment sets to another machine (`OLLAMA_HOST`)
receives it there: the check calls it local, `nika catalog` names the address.

One more `nika check`, asked with `--model mock/echo`, names the models a
run on the mock model would still call. The mock replaces the workflow's
own model and nothing else: a model a task pins is called for real, and
billed, under a mock run. The card says so in words, since a job like that
is read with `--dry-run` and never rehearsed on the mock model.

Usage:
  nika-card.py <file.nika> [--json]
  nika-card.py <file.nika> --plan         also remember these effects as the
                                          plan the person approved
  nika-card.py <file.nika> --since-plan   also list every effect the file
                                          has now and the plan did not

The remembered plan lives outside the project (the plugin's data folder,
else the temporary folder), keyed by the file's path. Recording a plan
again replaces it, and the card then says so and lists the effects the
earlier plan did not have. `--since-plan` catches an effect added by
mistake between the plan and the hand-over. It cannot hold an agent that
records a new plan: the approval itself is the person's, given in the
conversation, and no file stands in for it.

Exit code: 0 card printed and the check is clean · 2 card printed, the
check refuses the file · 3 no card (no file, unreadable output) · 4 clean,
and an effect was added since the plan · 127 no nika binary.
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

import hashlib
import json
import re
import subprocess
import urllib.parse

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

REVIEW_ABOVE_TASKS = 8
TIERS = (
    ("reads", "reads"),
    ("writes_in_project", "writes in the project"),
    ("leaves_the_machine", "leaves the machine"),
    ("spends", "spends"),
    ("unpriced_models", "unpriced model"),
    ("called_on_mock", "called even on a mock run"),
    ("runs_programs", "runs a program"),
)
CALLED_SENDS = "what a workflow it calls reaches or sends"
RUN_MEDIA = "a media provider the run names"
TO_A_MODEL = "task data to "
DEPENDS = "depends on the model"
# A local engine's row of `nika catalog`: its name, then the address it answers at when the
# environment gives it one that is not this machine's, with the place the binary gives it.
LOCAL_ROW = re.compile(r"^\W*([\w-]+)\s.*?(?: → (\S+) \(([\w-]+)\))?\s*$")
EVERY_INTERFACE = ("0.0.0.0", "::")  # this machine's own, whatever the binary calls it
# A model a template names, unless it is a plain `const.` reference (the file's own value): the
# reading of nika-verdict.py.
CONST_MODEL = re.compile(
    r"^\s*\$\{\{\s*const\s*"  # ${{ const
    r"(\.[\w-]+|\[\s*(?:'[^']*'|\"[^\"]*\")\s*\])+"  # .name or ['name'], one or more
    r"\s*\}\}\s*$"  # }}
)


def nika_bin(location):
    """The absolute nika the kit resolver (bin/nika-kit) names for `location`.

    The resolver takes NIKA_BIN only as an absolute path and searches the
    PATH's absolute folders only, so the open project never supplies the
    binary. When it names none, or cannot run, there is no binary.
    """
    kit = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "bin", "nika-kit")
    try:
        out = subprocess.run(
            ["bash", "-p", kit, "--path", location], capture_output=True, text=True, check=False, timeout=15
        )
    except (OSError, subprocess.SubprocessError):
        out = None
    found = out.stdout.strip() if out is not None and out.returncode == 0 else ""
    if not os.path.isabs(found):
        raise FileNotFoundError("the kit resolver named no nika binary")
    return found


def call(cmd):
    try:
        return subprocess.run(cmd, capture_output=True, text=True, check=False, timeout=120)
    except FileNotFoundError:
        print("nika is not installed: curl -LsSf https://nika.sh/install.sh | sh")
        sys.exit(127)
    except subprocess.SubprocessError as err:
        print(f"nika did not answer: {err}")
        sys.exit(3)


def as_json(proc, what):
    try:
        data = json.loads(proc.stdout)
    except json.JSONDecodeError:
        tail = (proc.stderr or proc.stdout).strip().splitlines()[-1:] or ["no output"]
        print(f"No card: {what} printed no JSON ({tail[0][:200]})")
        sys.exit(3)
    if not isinstance(data, dict):
        print(f"No card: {what} printed JSON of an unknown shape")
        sys.exit(3)
    return data


def in_project(path):
    path = str(path)
    if path.startswith(("/", "~")):
        return False
    return not os.path.normpath(path).startswith("..")


def under(what, grants, word="under"):
    """`what`, with the grants that bound it: the run admits nothing past them."""
    return f"{what}, {word} {', '.join(grants)}" if grants else what


def not_pinned(permits):
    """The effects the check could not pin, by row, read off `permits.partial`.

    `needed` is then a floor, never the whole answer. A program may read, write and reach
    anything; a workflow the file calls has effects the check states on that file's own check.
    """
    partial = permits.get("partial") or {}
    declared = permits.get("declared") or {}
    fs = declared.get("fs") or {}
    reads = [str(r) for r in fs.get("read") or []]
    grants = [str(w) for w in fs.get("write") or []]
    writes = [w for w in grants if in_project(w)]
    outside = [w for w in grants if not in_project(w)]
    hosts = [str(h) for h in (declared.get("net") or {}).get("http") or []]
    rows = {"reads": [], "writes_in_project": [], "leaves_the_machine": [], "runs_programs": []}

    def touches(read, written):
        rows["reads"].append(under(read, reads))
        rows["writes_in_project"].append(under(written, writes))
        if outside:
            rows["leaves_the_machine"].append(under(written, outside, "outside the project under"))

    if partial.get("fs") is True or partial.get("exec") is True:
        touches("paths only the run knows", "paths only the run knows")
    if partial.get("net") is True or partial.get("exec") is True:
        rows["leaves_the_machine"].append(under("hosts only the run knows", hosts, "among"))
    if partial.get("exec") is True:
        rows["runs_programs"].append("programs only the run names")
    if partial.get("composed") is True:
        touches("what a workflow it calls reads", "what a workflow it calls writes")
        rows["leaves_the_machine"].append(CALLED_SENDS)
        if declared.get("exec"):
            rows["runs_programs"].append("what a workflow it calls runs")
    return rows


def paid_media(report):
    """The paid media calls as (name, provider, task, priced), the name None when the run decides it."""
    calls = []
    for call_row in (report.get("cost") or {}).get("media") or []:
        if not isinstance(call_row, dict):
            continue
        provider, model, task = (call_row.get(key) for key in ("provider", "model", "task"))
        if call_row.get("run_decided") is True:
            calls.append((None, None, task, False))
        else:
            name = f"{provider}/{model}" if model else str(provider)
            calls.append((name, provider, task, call_row.get("priced") is True))
    return calls


def elsewhere(provider, listing):
    """The item of a local engine that does not answer on this machine, or None.

    `listing` is what `nika catalog` printed: the binary resolves the environment as a run does,
    so its row is the answer. An engine with no row runs inside the binary.
    """
    if not listing:
        return f"{TO_A_MODEL}{provider} · the address it answers at was not read"
    names = (provider, provider.replace("-", ""))  # `lm-studio` is listed as `lmstudio`
    for line in listing.splitlines():
        found = LOCAL_ROW.match(line)
        if not found or found.group(1) not in names or not found.group(2):
            continue
        address = urllib.parse.urlsplit(found.group(2))
        if address.hostname in EVERY_INTERFACE:
            return None
        at = address.netloc.rpartition("@")[2]
        return f"{TO_A_MODEL}{provider} · it answers at {at} ({found.group(3)})"
    return None


def model_data(report, catalog):
    """Where the model calls hand the task data, one item per provider, as the check states it.

    A model on this machine keeps it, the mock included. `catalog` prints `nika catalog`, read
    only when the check calls a model local: that word names a protocol, not a place. A call
    through a seat is the seat's own item, never its API's terms. The check gives a task with no
    model no endpoint, and lists only the default of a model an input names: the launch settles
    both, so neither is « no ».
    """
    listing = None
    journey = report.get("data_journey") or {}
    seats = [seat for seat in journey.get("seats") or [] if isinstance(seat, dict)]
    seated = {str(task) for seat in seats for task in seat.get("tasks") or []}
    items = []
    for end in journey.get("model_endpoints") or []:
        provider = str(end.get("provider") or str(end.get("model")).split("/")[0])
        if end.get("seat") or provider == "mock":
            continue
        if end.get("locus") == "local":
            listing = catalog() if listing is None else listing
            item = elsewhere(provider, listing)
            items += [item] if item else []
            continue
        if end.get("locus") == "cloud":
            kept = str(end.get("retention") or "unknown")
            # The catalog states a number of days, or a word: a word is quoted as it is.
            kept = f"{kept} days" if kept.isdigit() else kept
            terms = f"retention {kept} · training {end.get('trains') or 'unknown'}"
        else:
            terms = "where it runs is not known to the check"
        items.append(f"{TO_A_MODEL}{provider} · {terms}")
    for task in (report.get("cost") or {}).get("tasks") or []:
        if "model" not in task or str(task.get("task")) in seated:
            continue
        model = str(task["model"] or "")
        if not model:
            items.append(f"{DEPENDS}: none is chosen yet")
        elif "${{" in model and not CONST_MODEL.match(model):
            items.append(f"{DEPENDS} the launch names")
    return list(dict.fromkeys(items))


def effects(report, catalog):
    """The five effect rows, each a list of evidence strings (empty = no).

    `catalog` prints what `nika catalog` answers (:func:`model_data`).
    """
    permits = report.get("permits") or {}
    needed = permits.get("needed") or {}
    fs = needed.get("fs") or {}
    journey = report.get("data_journey") or {}
    writes = [str(w) for w in fs.get("write") or []]
    hosts = [str(h) for h in (needed.get("net") or {}).get("http") or []]
    tools = [str(t) for t in needed.get("tools") or []]
    programs = needed.get("exec") or []
    programs = [str(p) for p in programs] if isinstance(programs, list) else []
    out = [f"host {h}" for h in hosts]
    out += [f"write outside the project {w}" for w in writes if not in_project(w)]
    out += [f"tool {t}" for t in tools if t.startswith("mcp:") or t == "nika:notify"]
    # A declared seat receives the task data whatever model it runs: the data leaves through it.
    for seat in journey.get("seats") or []:
        if not isinstance(seat, dict):
            continue
        ref = seat.get("seat")
        seat_id = ref.get("id") if isinstance(ref, dict) else None
        name = f"seat {seat_id}" if seat_id else "a seat chosen at launch"
        tasks = ", ".join(str(t) for t in seat.get("tasks") or [])
        out.append(f"{name} ({tasks})" if tasks else name)
    media = paid_media(report)
    # A paid media call hands its prompt to its provider, a host the permits do not name.
    out += [f"media provider {p} ({t})" if p else f"{RUN_MEDIA} ({t})" for _, p, t, _ in media]
    paid = []
    unpriced = []
    for end in journey.get("model_endpoints") or []:
        label = f"{end.get('model')} ({end.get('task')})"
        (paid if end.get("priced") else unpriced).append(label)
    for name, _, task, priced in media:
        (paid if priced else unpriced).append(f"{name or RUN_MEDIA} ({task})")
    unknown = not_pinned(permits)
    return {
        "reads": [str(r) for r in fs.get("read") or []] + unknown["reads"],
        "writes_in_project": [w for w in writes if in_project(w)] + unknown["writes_in_project"],
        "leaves_the_machine": out + model_data(report, catalog) + unknown["leaves_the_machine"],
        "spends": paid,
        "unpriced_models": unpriced,
        "runs_programs": programs + unknown["runs_programs"],
    }


def partial_faces(report):
    """Whether an effect of the file itself is known only at run, and whether it calls a workflow."""
    partial = (report.get("permits") or {}).get("partial") or {}
    return {
        "run_decided": any(partial.get(face) is True for face in ("exec", "net", "fs")),
        "composed": partial.get("composed") is True,
    }


def called_on_mock(proc):
    """Models a run on the mock model would still call, or None when the binary did not say.

    The mock replaces the workflow's own model: a paid media call keeps its provider, and a
    workflow the file calls keeps the models it pins.
    """
    try:
        report = json.loads(proc.stdout)
        ends = (report.get("data_journey") or {}).get("model_endpoints")
    except (ValueError, AttributeError):
        return None
    if not isinstance(ends, list):
        return None
    called = [
        f"{end.get('model')} ({end.get('task')})"
        for end in ends
        if isinstance(end, dict) and not str(end.get("model") or "").startswith("mock/")
    ]
    called += [f"{name or RUN_MEDIA} ({task})" for name, _, task, _ in paid_media(report)]
    if partial_faces(report)["composed"]:
        called.append("the models a workflow it calls pins")
    return called


def depth(graph, report):
    nodes = [n for n in graph.get("nodes") or [] if isinstance(n, dict)]
    edges = [e for e in graph.get("edges") or [] if isinstance(e, dict)]
    tasks = [n for n in nodes if n.get("kind", "task") == "task"]
    builtins = sorted({n["tool"] for n in tasks if str(n.get("tool") or "").startswith("nika:")})
    incoming = {}
    for edge in edges:
        incoming.setdefault(edge.get("to"), set()).add(edge.get("from"))
    routes = [e for e in edges if e.get("predicate") in ("failure", "terminal", "unwind")]
    journey = report.get("data_journey") or {}
    read = {s.get("target") for s in journey.get("sources") or [] if s.get("kind") == "fs.read"}
    state = sorted(str(p) for p in read & set(journey.get("writes") or []))
    return {
        "tasks": len(tasks),
        "builtins": builtins,
        "when": [n.get("id") for n in tasks if n.get("when")],
        "failure_routes": sorted({str(e.get("to")) for e in routes}),
        "joins": sorted(str(k) for k, v in incoming.items() if len(v) > 1),
        "fan_outs": [n.get("id") for n in tasks if n.get("fan_out")],
        "gates": [n.get("id") for n in tasks if n.get("tool") == "nika:prompt"],
        "state_paths": state,
    }


def verdict(report):
    rows = []
    findings = [f for f in report.get("findings") or [] if isinstance(f, dict)]
    for finding in findings:
        label = finding.get("code") or finding.get("kind") or "finding"
        rows.append(f"{label}: {str(finding.get('message') or '')[:160]}")
    # A capacity limit is already a MODELS row: its blocker would say it twice.
    model_rows = any(f.get("kind") == "model" for f in findings)
    for blocker in (report.get("verdicts") or {}).get("blockers") or []:
        if model_rows and str(blocker).startswith("capacity:"):
            continue
        rows.append(f"blocker: {str(blocker)[:200]}")
    return {
        "clean": bool(report.get("clean")),
        "native_strict_clean": bool(report.get("native_strict_clean")),
        "paid_ready": bool(report.get("paid_ready")),
        "problems": rows,
        "hints": [f"{h.get('kind')} ({h.get('task')})" for h in report.get("hints") or []],
    }


def cost(report, text):
    data = report.get("cost") or {}
    printed = [ln.strip() for ln in text.splitlines() if " COST " in f" {ln} "]
    open_ended = [
        f"{t.get('task')} ({t.get('unbounded_reason')})"
        for t in data.get("tasks") or []
        if t.get("unbounded_reason")
    ]
    return {
        "printed": printed[0] if printed else None,
        "bounded_total_usd": data.get("bounded_total_usd"),
        "unbounded": open_ended,
    }


def to_a_model(item):
    """Whether what leaves the machine is the task data a model reads, not an effect of a task."""
    return item.startswith((TO_A_MODEL, DEPENDS))


def review(card):
    reasons = []
    if card["depth"]["tasks"] > REVIEW_ABOVE_TASKS:
        reasons.append(f"{card['depth']['tasks']} tasks")
    leaves = card["effects"]["leaves_the_machine"]
    if any(item != CALLED_SENDS and not to_a_model(item) for item in leaves):
        reasons.append("an effect leaves the machine")
    if card["effects"]["runs_programs"]:
        reasons.append("it runs a program")
    if card["not_pinned"]["run_decided"]:
        reasons.append("an effect only the run knows")
    if card["not_pinned"]["composed"]:
        reasons.append("it calls a workflow with effects of its own")
    return reasons


def plan_path(path):
    store = os.environ.get("CLAUDE_PLUGIN_DATA") or os.environ.get("TMPDIR") or "/tmp"
    key = hashlib.sha256(os.path.abspath(path).encode()).hexdigest()[:16]
    return os.path.join(store, f"nika-plan-{key}.json")


def added_since_plan(path, now):
    """Effects in `now` that the remembered plan lacks, or None with no plan."""
    try:
        with open(plan_path(path), encoding="utf-8") as handle:
            plan = json.load(handle)
    except (OSError, ValueError):
        return None
    added = []
    for tier, label in TIERS:
        before = set(plan.get(tier) or [])
        added += [f"{label}: {item}" for item in now.get(tier) or [] if item not in before]
    return added


def row(label, items, empty="no"):
    return f"  {label:<22}{', '.join(str(i) for i in items) if items else empty}"


def render(card):
    eff, dep, ver = card["effects"], card["depth"], card["verdict"]
    state = "clean" if ver["clean"] else "NOT clean"
    lines = [f"nika-card · {card['file']} · {card['workflow']}"]
    lines.append(f"Verdict   {state} · paid ready: {'yes' if ver['paid_ready'] else 'no'}")
    lines += [f"  {p}" for p in ver["problems"]]
    if ver["hints"]:
        lines.append("  hints: " + ", ".join(ver["hints"]))
    lines.append("Effects   (permits needed and data journey, from nika check)")
    only_reads = not (eff["writes_in_project"] or eff["leaves_the_machine"] or eff["runs_programs"])
    lines.append(row("reads only", ["yes"] if only_reads and not eff["spends"] else []))
    lines.append(row("reads", eff["reads"], "nothing on disk"))
    lines.append(row("writes in the project", eff["writes_in_project"]))
    lines.append(row("leaves the machine", eff["leaves_the_machine"]))
    if any(item.startswith("host ") for item in eff["leaves_the_machine"]):
        lines.append("    check names the host, not whether a call there reads or sends")
    if any(item.startswith(("seat ", "a seat ")) for item in eff["leaves_the_machine"]):
        lines.append("    a seat receives the task data; check cannot know whether it sends it on")
    lines.append(row("spends", eff["spends"]))
    if eff["unpriced_models"]:
        lines.append(row("unpriced, never free", eff["unpriced_models"]))
    pinned = eff.get("called_on_mock")
    lines.append(row("called even on mock", pinned if pinned is not None else ["this binary did not say"]))
    if pinned:
        lines.append("    a model a task pins and paid media are called for real, and billed, under --model mock/echo:")
        lines.append("    read this job's plan with --dry-run, never rehearse it on the mock model")
    lines.append(row("runs programs", eff["runs_programs"]))
    if card["not_pinned"]["composed"]:
        lines.append("    a workflow it calls has effects of its own: draw its card too")
    lines.append("Depth     (from nika inspect)")
    lines.append(
        f"  tasks {dep['tasks']} · builtins {len(dep['builtins'])} · when: {len(dep['when'])}"
        f" · failure routes {len(dep['failure_routes'])} · joins {len(dep['joins'])}"
        f" · fan-outs {len(dep['fan_outs'])} · gates {len(dep['gates'])}"
    )
    lines.append(row("builtins", dep["builtins"], "none"))
    lines.append(row("state between runs", dep["state_paths"], "no path is both read and written"))
    lines.append(row("gates", dep["gates"], "none: a run never waits for a person"))
    lines.append("Cost      (per run, as nika check prints it)")
    lines.append(f"  {card['cost']['printed'] or 'check printed no COST line'}")
    if card["cost"]["unbounded"]:
        lines.append(row("no static ceiling", card["cost"]["unbounded"]))
    reasons = card["review"]
    local = not any(to_a_model(item) for item in eff["leaves_the_machine"])
    small = "small and local" if local else "small, and only a model may receive the task data"
    lines.append("Review    " + ("needed: " + ", ".join(reasons) if reasons else f"optional: {small}"))
    return "\n".join(lines)


def main(argv):
    args = [a for a in argv if not a.startswith("--")]
    if len(args) != 1:
        print(__doc__.strip())
        return 3
    path = args[0]
    if not os.path.isfile(path):
        print(f"No card: {path} is not a file")
        return 3
    try:
        nika = nika_bin(os.path.dirname(os.path.abspath(path)) or ".")
    except FileNotFoundError:
        print("nika is not installed: curl -LsSf https://nika.sh/install.sh | sh")
        return 127
    checked = call([nika, "check", path, "--json", "--native-strict"])
    report = as_json(checked, "nika check")
    graph = as_json(call([nika, "inspect", path, "--format", "json"]), "nika inspect")
    text = call([nika, "check", path, "--native-strict", "--color", "never"]).stdout

    def catalog():
        listed = call([nika, "catalog", "--color", "never"])
        return listed.stdout if listed.returncode == 0 else ""

    card = {
        "file": path,
        "workflow": graph.get("workflow") or "?",
        "verdict": verdict(report),
        "effects": effects(report, catalog),
        "not_pinned": partial_faces(report),
        "depth": depth(graph, report),
        "cost": cost(report, text),
    }
    card["effects"]["called_on_mock"] = called_on_mock(
        call([nika, "check", path, "--json", "--native-strict", "--model", "mock/echo"])
    )
    card["review"] = review(card)
    added = None
    replaced = None
    if "--plan" in argv:
        replaced = added_since_plan(path, card["effects"])
        if replaced is not None:
            card["plan_replaced_added"] = replaced
        try:
            with open(plan_path(path), "w", encoding="utf-8") as handle:
                json.dump(card["effects"], handle)
        except OSError as err:
            print(f"The plan could not be remembered ({err}); --since-plan will have nothing to compare.")
    elif "--since-plan" in argv:
        added = added_since_plan(path, card["effects"])
        card["added_since_plan"] = added
    print(json.dumps(card, indent=2) if "--json" in argv else render(card))
    if "--since-plan" in argv and "--json" not in argv:
        if added is None:
            print("Since the plan   no plan was remembered for this file (run with --plan at the plan gate)")
        elif added:
            print("Since the plan   ADDED, not in the card the person approved:")
            print("\n".join(f"  {item}" for item in added))
        else:
            print("Since the plan   no effect was added")
    if replaced is not None and "--json" not in argv:
        if replaced:
            print("Plan             REPLACED the plan remembered for this file. Not in the earlier one, so the person approves them again:")
            print("\n".join(f"  {item}" for item in replaced))
        else:
            print("Plan             replaced the plan remembered for this file; no effect was added")
    if not card["verdict"]["clean"]:
        return 2
    return 4 if added else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
