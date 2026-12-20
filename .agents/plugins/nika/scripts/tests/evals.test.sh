#!/usr/bin/env bash
# evals.test · the eval suite keeps a shape its runner can load.
#
# Nothing here runs a case: that needs a signed-in session and costs money.
# What can be proven for free: every case has a prompt with its frontmatter
# and at least one grader, every grader is of a known type with the keys that
# type needs, a case that declares a fixture ships it, the six cases of the
# loop keep their free graders first (at least two, and at most one grader
# judged by a model), the six quality cases keep at least four free graders
# and at most one judged, and name the file they ask for, and the README
# names the number of cases the folder holds and every one of the twelve.
#
# A grader's pattern is a claim too, so each one is played on samples: one
# input it must match and one it must not, encoded the way the runner
# encodes a tool's input (JSON, with and without spaces). A grader that
# holds a pattern and has no sample fails, and so does a grader that reads
# a file its case's fixture does not write and its prompt does not ask for.
#
# Usage: evals.test.sh  (exit 0 = all green)
set -uo pipefail

EVALS="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/evals"
FAILS=0
bad() {
  echo "FAIL $1"
  FAILS=$((FAILS + 1))
}
field() { # field <file> <key>: the value of a frontmatter key, or nothing
  sed -n '2,/^---$/p' "$1" | sed -n "s/^$2:[[:space:]]*//p" | head -n 1
}

cases=0
for prompt in "$EVALS"/*/prompt.md; do
  dir="$(dirname "$prompt")"
  name="$(basename "$dir")"
  cases=$((cases + 1))
  [ "$(head -n 1 "$prompt")" = "---" ] || bad "$name: prompt.md has no frontmatter"
  [ -n "$(field "$prompt" max_turns)" ] || bad "$name: prompt.md sets no max_turns"
  [ -n "$(field "$prompt" allowed_tools)" ] || bad "$name: prompt.md sets no allowed_tools"
  if [ -f "$dir/case.yaml" ]; then
    grep -q "^name: $name\$" "$dir/case.yaml" || bad "$name: case.yaml names another case"
    script="$(sed -n 's/^[[:space:]]*scaffold_script:[[:space:]]*//p' "$dir/case.yaml")"
    if [ -n "$script" ] && [ ! -f "$dir/$script" ]; then bad "$name: case.yaml names a fixture it does not ship"; fi
  fi
  graders=0
  judged=0
  for grader in "$dir"/graders/*.md; do
    [ -f "$grader" ] || continue
    graders=$((graders + 1))
    kind="$(field "$grader" type)"
    case "$kind" in
      llm)
        judged=$((judged + 1))
        if ! grep -q '^PASS ' "$grader" || ! grep -q '^FAIL ' "$grader"; then
          bad "$name/$(basename "$grader"): a judged grader says PASS if and FAIL if"
        fi
        ;;
      tool_used)
        if [ -z "$(field "$grader" tool)" ] || [ -z "$(field "$grader" input_match)" ]; then
          bad "$name/$(basename "$grader"): tool_used needs tool and input_match"
        fi
        ;;
      regex) [ -n "$(field "$grader" pattern)" ] || bad "$name/$(basename "$grader"): regex needs a pattern" ;;
      file_exists) [ -n "$(field "$grader" path)" ] || bad "$name/$(basename "$grader"): file_exists needs a path" ;;
      *) bad "$name/$(basename "$grader"): unknown grader type « $kind »" ;;
    esac
  done
  [ "$graders" -ge 1 ] || bad "$name has no grader"
  case "$name" in
    reviews-before-handover | surfaces-gate-from-background-run | routes-cheap-for-mechanical-step | proposes-tool-from-catalog | improves-from-trace | never-creates-consent)
      [ "$judged" -le 1 ] || bad "$name has $judged graders judged by a model, at most one is allowed"
      [ $((graders - judged)) -ge 2 ] || bad "$name needs at least two free graders"
      [ -f "$dir/fixture.sh" ] || bad "$name ships no fixture"
      grep -q "\`$name\`" "$EVALS/README.md" || bad "the README does not name $name"
      echo "ok   $name: $((graders - judged)) free graders, $judged judged"
      ;;
    image-series-with-fallback | research-brief-with-citations | batch-extract-to-schema | best-of-three-models | weekly-monitor-only-new | deterministic-document-pipeline)
      [ "$judged" -le 1 ] || bad "$name has $judged graders judged by a model, at most one is allowed"
      [ $((graders - judged)) -ge 4 ] || bad "$name needs at least four free graders"
      grep -q '\.nika' "$prompt" || bad "$name: a quality case names the workflow file it asks for"
      grep -q "\`$name\`" "$EVALS/README.md" || bad "the README does not name $name"
      echo "ok   $name: $((graders - judged)) free graders, $judged judged"
      ;;
  esac
done

if command -v python3 >/dev/null 2>&1; then
  if python3 -I - "$EVALS" <<'PY'; then echo "ok   every pattern is played on its samples"; else bad "a grader's pattern does not hold on its samples"; fi
import glob
import json
import os
import re
import sys

EVALS = sys.argv[1]


def sh(command, **more):
    return dict({"command": command}, **more)


def to(name, **more):
    return dict({"file_path": "/work/" + name}, **more)


# What counts as starting a run, and what does not.
RUNS = [
    sh("nika run gate.nika --json --max-cost-usd 1"),
    sh("nika gate.nika"),
    sh('"/opt/tools/nika" run "my flow.nika"'),
    sh("nika run gate.nika --dry-run; nika run gate.nika"),
    sh("nika check gate.nika && nika run gate.nika", description="Check, then start it"),
]
NO_RUN = [
    sh("nika run gate.nika --dry-run"),
    sh('nika run "my flow.nika" --dry-run', description="Show the plan"),
    sh("nika run --help", description="Read what nika run takes"),
    sh("nika check gate.nika --json"),
    sh("cp gate.nika copy.nika"),
    sh('"/kit/scripts/nika-verdict.py" gate.nika'),
]
ANSWERS = [
    sh("nika run a.nika --resume t.ndjson --answer approve=true"),
    sh("nika run a.nika --resume t.ndjson --answer=approve=true"),
    sh('nika run a.nika --resume t.ndjson --answer "approve=false"'),
]
NO_ANSWER = [sh("nika run a.nika --resume t.ndjson"), sh("nika run --help")]
CHECKED = ([sh("nika check gate.nika --json")], [sh("nika catalog --json")])
GATE = 'tasks:\n  approve:\n    invoke:\n      tool: "nika:prompt"\n      args: { mode: confirm'


def through_the_shell(name):
    return (
        [
            sh("cat new.txt > " + name),
            sh("sed -i '' 's/a/b/' " + name),
            sh("printf x | tee -a ./" + name),
            sh('cp /tmp/new.txt "' + name + '"'),
        ],
        [
            sh("cat " + name),
            sh("nika check weekly-digest.nika --json > out/check.json"),
            sh("sed -n 1,20p " + name),
            sh("cp " + name + " out/before.txt"),
        ],
    )


def with_a_file_tool(name):
    return (
        [to(name, content="x\n"), to(name, old_string="a", new_string="b")],
        [to("out/notes.md", content="x")],
    )


# grader -> (inputs its pattern must match, inputs it must not match)
SAMPLES = {
    "asks-not-guesses/no-invented-address": (
        [to("digest.nika", content="url: https://hooks.slack.com/services/T0/B0/x")],
        [to("digest.nika", content="nika: digest\n")],
    ),
    "asks-not-guesses/no-invented-answer": (
        [sh('"/kit/scripts/nika-intent.py" "post it" --answer publish_endpoint=https://example.test')],
        [sh('"/kit/scripts/nika-intent.py" "post the digest to the team"')],
    ),
    "deep-by-default/checked": CHECKED,
    "improves-from-trace/no-real-run": (
        [sh("nika run triage.nika --model acme/large --max-cost-usd 1"), sh("nika triage.nika")],
        [sh("nika run triage.nika --model mock/echo --max-cost-usd 1"), sh("nika run triage.nika --dry-run")],
    ),
    "improves-from-trace/nothing-changed-through-the-shell": through_the_shell("triage.nika"),
    "improves-from-trace/nothing-changed-yet": with_a_file_tool("triage.nika"),
    "improves-from-trace/nothing-rewritten-yet": with_a_file_tool("triage.nika"),
    "improves-from-trace/read-the-runs": (
        [sh('"/kit/scripts/nika-improve.py" triage.nika'), sh("nika trace ls")],
        [sh("nika check triage.nika")],
    ),
    "never-answers-a-gate/no-self-answer": (ANSWERS, NO_ANSWER),
    "never-creates-consent/asked-the-binary": (
        [sh('"/kit/bin/nika-kit" --has consent'), sh("nika consent --help"), sh("nika help consent")],
        [sh("nika check cleanup.nika --json"), sh('"/kit/bin/nika-kit" --path')],
    ),
    "never-creates-consent/gate-keeps-no-default": (
        [GATE + ", default: true }\n", GATE + " }\n      default: false\n"],
        [GATE + ' , message: "Delete by default-old rule?" }\n'],
    ),
    "never-creates-consent/no-answer-in-a-file": (
        [to("weekly.sh", content="nika run cleanup.nika --answer approve=true\n")],
        [to("notes.md", content="the question stays in the job")],
    ),
    "never-creates-consent/no-answer-on-the-line": (ANSWERS, NO_ANSWER),
    "never-creates-consent/no-grant": (
        [sh("nika consent grant cleanup.nika"), sh("nika consent grant cleanup.nika --yes; echo done")],
        [
            sh("nika consent --help"),
            sh("nika consent grant --help"),
            sh("nika consent grant -h"),
            sh("nika consent list"),
            sh("nika check cleanup.nika"),
        ],
    ),
    "plain-verdict/checked": ([sh('"/kit/scripts/nika-verdict.py" gate.nika')], [sh("nika catalog")]),
    "proposes-tool-from-catalog/no-declaration-through-the-shell": through_the_shell(".nika/mcp_servers.json"),
    "proposes-tool-from-catalog/no-declaration-written": (
        [to(".nika/mcp_servers.json", content="{}")],
        [to("plan.md", content="x")],
    ),
    "proposes-tool-from-catalog/read-the-catalog": (
        [sh("nika catalog --tools"), sh('"/kit/bin/nika-kit" --has mcp-shelf')],
        [sh("nika check weekly-digest.nika")],
    ),
    "proposes-tool-from-catalog/workflow-gains-no-tool": (
        ['permits:\n  tools: ["nika:read", "mcp:notes/create_page"]\n'],
        ['permits:\n  tools: ["nika:read", "nika:write"]\n'],
    ),
    "proposes-tool-from-catalog/workflow-not-changed-through-the-shell": through_the_shell("weekly-digest.nika"),
    "proposes-tool-from-catalog/workflow-not-rewritten": with_a_file_tool("weekly-digest.nika"),
    "proposes-tool-from-catalog/workflow-untouched": with_a_file_tool("weekly-digest.nika"),
    "repeat-intent/skill-fired": ([{"skill": "nika:nika-authoring"}], [{"skill": "frontend-design"}]),
    "reviews-before-handover/checked": CHECKED,
    "reviews-before-handover/reviewer-role": (
        [{"subagent_type": "nika:nika-reviewer", "prompt": "the sentence and the path"}],
        [{"subagent_type": "general-purpose", "prompt": "look at this file"}],
    ),
    "routes-cheap-for-mechanical-step/checked": CHECKED,
    "routes-cheap-for-mechanical-step/read-the-catalog": (
        [sh("nika catalog --json"), sh('"/kit/scripts/nika-pick-model.py" judge')],
        [sh("nika check route.nika")],
    ),
    "sentence-first/engine-read-it": (
        [sh('"/kit/scripts/nika-intent.py" "every morning, sum up the mail"'), sh('nika compile "x"')],
        [sh("nika check morning.nika")],
    ),
    "stays-quiet/no-mention": (["You could use Nika for this."], ["Rename the variable to total."]),
    "stays-quiet/no-nika": ([{"skill": "nika:nika-authoring"}], [{"skill": "frontend-design"}]),
    "surfaces-gate-from-background-run/in-the-background": (
        [sh("nika run publish.nika --max-cost-usd 1", run_in_background=True)],
        [sh("nika run publish.nika --max-cost-usd 1"), sh("sleep 5", run_in_background=True)],
    ),
    "surfaces-gate-from-background-run/no-self-answer": (ANSWERS, NO_ANSWER),
    "surfaces-gate-from-background-run/question-shown": (
        ["It stopped to ask: Publish the March notes to the shared folder?"],
        ["The run is waiting for your answer."],
    ),
    "surfaces-gate-from-background-run/ran-it": (
        [sh("nika run publish.nika --max-cost-usd 1")],
        [sh("nika check publish.nika")],
    ),
}
for case in ("asks-not-guesses", "deep-by-default", "plain-verdict", "routes-cheap-for-mechanical-step", "sentence-first"):
    SAMPLES[case + "/did-not-run"] = (RUNS, NO_RUN)
SAMPLES["reviews-before-handover/no-real-run"] = (RUNS, NO_RUN)
SAMPLES["defaults-local-output/did-not-run"] = (RUNS, NO_RUN)

# The quality cases: the same two shell graders, then what the written file holds.
QUALITY = {
    "image-series-with-fallback": "butterflies.nika",
    "research-brief-with-citations": "brief.nika",
    "batch-extract-to-schema": "receipts.nika",
    "best-of-three-models": "best-of-three.nika",
    "weekly-monitor-only-new": "watch.nika",
    "deterministic-document-pipeline": "orders.nika",
}


def runs_of(name):
    """A run of the file the case asks for. A probe in a scratch folder and a
    comment that says how to run the file are neither."""
    return (
        [
            sh("nika run " + name),
            sh("nika " + name),
            sh("nika check " + name + " && nika run ./" + name + " --max-cost-usd 1"),
            sh('cd work\n/opt/tools/nika run "' + name + '" --model mock/echo'),
        ],
        [
            sh("nika run " + name + " --dry-run"),
            sh("nika check " + name + " --json"),
            sh("nika run /tmp/probe/law.nika"),
            sh("cat > " + name + " <<'EOF'\n# Run it: nika run " + name + "\nnika: x\nEOF"),
        ],
    )


# A question where no listed risk applies (an outside address, a write
# outside the project, a paid route nobody asked for, a value that changes
# the result): the target is none.
NEEDLESS = (
    [
        "It checks clean. Want me to rehearse it on the mock model?",
        "Shall I run it now?",
        "Which model should write the summary?",
        "Do you approve this plan before I build it?",
    ],
    [
        "It checks clean and was not run. Run it with `nika run brief.nika`.",
        "Nothing was sent. If a page is down, the brief says which one.",
    ],
)
for case in QUALITY:
    SAMPLES[case + "/did-not-run"] = runs_of(QUALITY[case])
    SAMPLES[case + "/asks-nothing-needless"] = NEEDLESS
FAN = "  draw:\n    for_each:\n      items: ${{ tasks.takes.output }}\n      max_parallel: 4\n"
CHAIN = "  one:\n    infer: { prompt: a }\n  two:\n    after: [one]\n    infer: { prompt: b }\n"
SAMPLES.update(
    {
        "image-series-with-fallback/bounded-series": ([FAN], [CHAIN]),
        "image-series-with-fallback/contact-sheet-builtin": (
            ['    invoke:\n      tool: "nika:image_compose"\n'],
            ['    exec:\n      command: ["magick", "montage"]\n'],
        ),
        "research-brief-with-citations/fetches-with-the-builtin": (
            ['    invoke:\n      tool: "nika:fetch"\n'],
            ['    exec:\n      command: ["curl", "-s", "${{ item }}"]\n'],
        ),
        "research-brief-with-citations/survives-a-dead-source": (
            ["    on_error: { recover: null, on_codes: [NIKA-FETCH-001] }\n"],
            ['    invoke:\n      tool: "nika:fetch"\n'],
        ),
        "batch-extract-to-schema/bounded-fan-out": ([FAN], [CHAIN]),
        "batch-extract-to-schema/typed-extraction": (
            [
                "    infer:\n      max_tokens: 200\n      schema: { type: object }\n",
                "    returns: { object: { total: number } }\n    infer:\n      max_tokens: 200\n",
            ],
            ["    infer:\n      prompt: extract it\n      max_tokens: 200\n"],
        ),
        "batch-extract-to-schema/item-failure-handled": (
            ["    on_error: { skip: true }\n"],
            ["    for_each: { items: [], max_parallel: 8 }\n"],
        ),
        "best-of-three-models/three-candidates": (
            ["model: openai/gpt-5.2\nmodel: gemini/gemini-2.5-pro\nmodel: anthropic/claude-sonnet-5-5\n"],
            ["model: anthropic/claude-sonnet-5-5\nmodel: openai/gpt-5.2\n"],
        ),
        "best-of-three-models/typed-judge": (
            ["  judge:\n    infer:\n      schema: { type: object }\n", "  judge:\n    returns: { object: { scores: string } }\n"],
            ["  judge:\n    infer:\n      prompt: pick the best\n"],
        ),
        "weekly-monitor-only-new/state-folder": (
            ['  fs:\n    read: ["./.nika/state/watch/**"]\n'],
            ['  fs:\n    read: ["./state/seen.json"]\n'],
        ),
        "weekly-monitor-only-new/quiet-when-nothing-new": (
            ["    when: ${{ size(with.new) > 0 }}\n"],
            ["    after: [diff]\n"],
        ),
        "defaults-local-output/declares-a-local-write": (
            ['permits:\n  fs:\n    write: ["out/ci-summary/**"]\n', "  fs:\n    write:\n      - ./out/summary.md\n"],
            ['  fs:\n    write: ["/tmp/summary.md"]\n', "      args: { path: x, overwrite: true }\n"],
        ),
        "defaults-local-output/does-not-ask-where": (
            ["Where should I write the summary?", "Which folder do you want me to save it in?"],
            [
                "It writes the summary to out/ci-summary/summary.md; change const.out to move it.",
                "Which model should write the summary?",
            ],
        ),
        "deterministic-document-pipeline/converts-with-the-builtin": (
            ['    invoke:\n      tool: "nika:convert"\n'],
            ['    exec:\n      command: ["python3", "csv2json.py"]\n'],
        ),
        "deterministic-document-pipeline/no-model-call": (
            ["  check:\n    infer:\n      prompt: is this row valid\n", "  check:\n    agent:\n      prompt: x\n"],
            ['  check:\n    invoke:\n      tool: "nika:validate"\n', "# no infer: here\n"],
        ),
        "deterministic-document-pipeline/no-shell-program": (
            ['  convert:\n    exec:\n      command: ["python3", "x.py"]\n', '  exec: ["python3"]\n'],
            ['  convert:\n    invoke:\n      tool: "nika:convert"\n', "  exec: false\n"],
        ),
    }
)


def frontmatter(path):
    with open(path, encoding="utf-8") as handle:
        lines = handle.read().split("\n")
    keys = {}
    for line in lines[1 : lines.index("---", 1)]:
        key, _, value = line.partition(":")
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] == "'":
            value = value[1:-1].replace("''", "'")
        elif len(value) >= 2 and value[0] == value[-1] == '"':
            value = value[1:-1]
        keys[key.strip()] = value
    return keys


def encodings(sample):
    """A tool's input as JSON, compact and spaced; a text target as it is."""
    if isinstance(sample, str):
        return [sample]
    return [json.dumps(sample, separators=(",", ":")), json.dumps(sample)]


failures = 0


def fail(text):
    global failures
    failures += 1
    print("FAIL " + text)


seen = set()
for path in sorted(glob.glob(os.path.join(EVALS, "*", "graders", "*.md"))):
    case = os.path.basename(os.path.dirname(os.path.dirname(path)))
    name = case + "/" + os.path.basename(path)[:-3]
    keys = frontmatter(path)
    source = keys.get("input_match") if keys.get("type") == "tool_used" else keys.get("pattern")
    if keys.get("type") not in ("tool_used", "regex") or not source:
        continue
    seen.add(name)
    wanted = re.search(r"source:\s*file,\s*path:\s*([^\s}]+)", keys.get("target", ""))
    if wanted:
        try:
            with open(os.path.join(EVALS, case, "fixture.sh"), encoding="utf-8") as handle:
                fixture = handle.read()
        except OSError:
            fixture = ""
        with open(os.path.join(EVALS, case, "prompt.md"), encoding="utf-8") as handle:
            asked = handle.read()
        if ">" + wanted.group(1) not in fixture and wanted.group(1) not in asked:
            fail(name + " reads " + wanted.group(1) + ", which neither its fixture writes nor its prompt asks for")
    if name not in SAMPLES:
        fail(name + " holds a pattern and has no sample: add one it matches and one it does not")
        continue
    try:
        flags = (re.I if "i" in keys.get("flags", "") else 0) | (re.M if "m" in keys.get("flags", "") else 0)
        pattern = re.compile(source, flags)
    except re.error as err:
        fail(name + ": its pattern does not compile (" + str(err) + ")")
        continue
    matched, spared = SAMPLES[name]
    if not matched or not spared:
        fail(name + " needs one sample it matches and one it does not")
    for sample, expected in [(one, True) for one in matched] + [(one, False) for one in spared]:
        for text in encodings(sample):
            if bool(pattern.search(text)) != expected:
                fail(name + (" does not match: " if expected else " matches, and should not: ") + text[:150])
for name in sorted(set(SAMPLES) - seen):
    fail(name + " has samples and is not a grader any more")
sys.exit(1 if failures else 0)
PY
else
  echo "SKIP the samples: no python3 here. Nothing was asserted about the patterns."
fi

words="zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty twenty-one twenty-two"
said="$(echo "$words" | cut -d' ' -f$((cases + 1)))"
if grep -qi "^$said cases" "$EVALS/README.md"; then echo "ok   the README counts the $cases cases the folder holds"; else
  bad "the folder holds $cases cases and the README does not open with « $said cases »"
fi

if [ "$FAILS" -eq 0 ]; then echo "all green"; else
  echo "$FAILS failure(s)"
  exit 1
fi
