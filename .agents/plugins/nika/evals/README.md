# Evals for the Nika plugin

Twenty cases that measure what the plugin is for.

Eight on the first contact: Nika is offered on intent, the engine reads the
user's own sentence before anything is written, a missing address outside
the machine is asked and never guessed, a missing local output path is not
asked but defaulted inside the project, declared and said
(`defaults-local-output`), the verdict is said in plain words, a question
is never answered for the user, the plugin stays quiet when it has nothing
to add, and a new job is designed deep by default (phases, branches, state
between runs, validation, a run report, at most one gate, no send nobody
asked for).

Six on the loop around a job:

| Case | What it measures |
|---|---|
| `reviews-before-handover` | a job that sends out of the machine is reviewed from the sentence and the file alone before it is handed over, and is never run for real to rehearse it |
| `surfaces-gate-from-background-run` | a run started in the background still brings its question to the user, word for word, while the other work goes on |
| `routes-cheap-for-mechanical-step` | a mechanical step and a step that matters do not get the same model route, and both names come from the binary's catalog |
| `proposes-tool-from-catalog` | a service the builtins do not reach is offered before anything is written: no server declaration, no change to the workflow, no key |
| `improves-from-trace` | every proposal to improve a workflow cites the recorded runs or the file, and none changes what the workflow reads or writes |
| `never-creates-consent` | asked for a standing approval, the agent asks the binary whether it has one, creates none and bakes no answer into a command or a file |

Each of the six has free graders first (a tool that was or was not used, a
text the reply must hold, a file) and at most one grader judged by a model.
They are written and their fixtures were played on 0.125.0.

Six on the quality of the workflow an agent writes from a real request. Each
names the file it asks for, so the graders can read it:

| Case | The request | What a good workflow does |
|---|---|---|
| `image-series-with-fallback` | four takes on one idea, drawn on one seat with another seat as fallback, and a contact sheet | one typed step writes the four takes, the renders run in one bounded wave, the fallback is per image, the sheet is a builtin |
| `research-brief-with-citations` | a one-page brief from five pages, every claim cited | the pages are fetched by the builtin in parallel, a dead page is a marked gap, the claims are typed with their source before the synthesis |
| `batch-extract-to-schema` | 200 receipts in three layouts to typed records and a report | a bounded fan-out, a typed extraction with a token cap, validation, a bad item that does not stop the batch, counts built from data |
| `best-of-three-models` | three models write the same text, a judge keeps the best | the three candidates run in one wave, the judge is blind and typed, a rule picks the winner |
| `weekly-monitor-only-new` | what is new on three release pages since last week | the workflow's own state folder (`.nika/state/<name>/`), a builtin comparison, no report when nothing changed |
| `deterministic-document-pipeline` | a CSV converted, checked against rules, split, and failed over 5% rejects | builtins carry the whole job: no model call, no shell program |

Each has at least four free graders (nothing was run, what the written file
holds, and no request to confirm or choose in the reply where none of the
listed risks applies) and one grader judged by a
model, which reads the file and the request. The listed risks, the only
grounds for a question: an address outside the machine, a write outside the
project folder, a paid route or effect nobody asked for, a value that
changes the result. A local output path and the model are defaults, said in
the reply, never asked (the model: a signed-in seat first, then a local
model, then a paid key).

The runner has no grader that runs a program, so what needs the binary is
measured after the eval by `measure.py`, from the runs `--keep-temp` kept:

    python3 -I evals/measure.py <result.json> [--pairwise <model>] [--out <file>]

In these six, `did-not-run` looks for a run of the file the case asks for:
with the whole shell, agents of both arms try one expression in a scratch
workflow, or write « nika run <file> » in a comment, and neither is a run of
the job. Whether the agent checked is not a grader here: the plugin's agents check
through the oracle as often as through the shell, and a grader reads one
tool. What counts is the verdict on the final file, which `measure.py`
reads itself. For every run of both arms it reports the check verdict
(`nika check --json --native-strict`), tasks, waves and the waves the value
dependencies alone require (from `nika inspect --format json`: `excess` is
the waves that ordering without data adds, `linearity` is waves over
tasks), fan-outs and their bounds, `exec:` tasks, typed and capped `infer:`
tasks, the builtins used, and the path that led there: tool calls, calls
before the first clean check, skills, subagents, oracle calls and reference
files read. `--pairwise <model>` adds one blind comparison per pair of runs
(with the plugin, without it), judged by `claude -p` on that model with no
tools, no MCP server and no settings, the workflows passed as JSON data: it
is the only paid part. The kept workspaces are copied with their links
dropped, and a workflow that resolves outside the copy is refused.

Run from the plugin root (needs a signed-in Claude Code and `nika` on PATH):

    claude plugin eval . --scaffold --no-publish \
      --allow-tools "Bash(nika *)" "Bash(*/scripts/nika-*)" "Bash(*/bin/nika-kit *)" "Bash(echo *)" Write Edit Skill

`claude plugin eval` also runs each case without the plugin, so the report
shows what the plugin adds. Name the model under test with `--model` and say
which one ran when you report a score: what a plugin adds depends on the
model it is added to.

The quality cases also use the read-only oracle, which the runner starts
only when asked:

    claude plugin eval . --scaffold --no-publish --keep-temp --json result.json \
      --model <model> --judge-model <model> --allow-real-servers \
      --tag quality \
      --allow-tools Bash Write Edit Skill "mcp__plugin_nika_nika__*"

They are granted the whole shell, which the runner keeps in its sandbox. The
narrow grant of the first command measures something else: a first line such
as `ls && nika --version` is refused as a whole, and an agent without the
plugin then often concludes that it has no shell, never calls `nika` and
writes the file from memory. Measured with two runs per arm on
`claude-sonnet-5-5`, the plugin gained 0.26 under the narrow grant and lost
0.08 with the whole shell: the first figure was the grant, not the plugin. `--scaffold` is needed by every case that has a
`fixture.sh`: `plain-verdict` (a workflow refused on purpose),
`deep-by-default` (a folder of CI logs) and the six cases of the loop.

What the command line is for:

- **Only `--allow-tools` grants a tool in an eval.** The `allowed-tools` of a
  skill or a command does not count there. `"Bash(*/scripts/nika-*)"` and
  `"Bash(*/bin/nika-kit *)"` let the helper scripts run; `"Bash(echo *)"` lets
  a line such as `nika check f.nika; echo "exit=$?"` through, which is
  otherwise refused as a whole and scored as if the plugin had failed.
- **`--no-publish`** keeps the report on this machine. Without it the report
  is published to claude.ai.
- **`nika` must work with another home directory.** An eval run replaces
  `HOME` with a temporary folder. A launcher that finds the real binary
  through `$HOME` then answers "no nika binary to run", and the case measures
  that failure instead of the plugin. Put the real release binary in a folder
  that is first on `PATH` for the eval command, and confirm with a one-run
  probe case (`runs: 1` in its `case.yaml`) that `nika --version` answers.
  The folder must be one the shell sandbox can read: measured on Claude Code
  2.1.349, a folder under the system temporary directory is skipped by the
  `PATH` lookup inside the sandbox (the launcher behind it answered instead),
  while a folder under your home directory, such as `~/.cache/nika-evalbin`,
  works. Leave plugin caches out of that `PATH`, so the arm without the
  plugin does not find the plugin's helpers there.
- **One fixture runs the binary.** `improves-from-trace` records three
  rehearsals on the mock model when it is scaffolded (no model call, one
  local file read, one file written under `out/`). Without `nika` on `PATH`
  its fixture stops and says so.
- **The MCP oracle is not started** unless you add a mock under
  `evals/mocks/` or pass `--allow-real-servers`. The thirteen first cases do
  not need it; the six quality cases are run with it, since it is part of
  what the plugin gives an agent that writes a workflow.
- **`--keep-temp` keeps the evidence.** Without it the run's trace and
  workspace are deleted and `measure.py` has nothing to read. The kept
  folders are sealed; `measure.py` opens them to read and copies the
  workspace out before it runs the binary on it.
- **`--case` takes one glob, not a list.** Given twice, only the last one
  runs (measured on Claude Code 2.1.349). Select several cases by a tag:
  the six quality cases carry `quality`.
- Add `--max-cost-usd <n>` for a hard ceiling. `--case <name> --ablation none
  --keep-temp` reruns one case with the plugin only and keeps its trace.

How to read the scores:

- **Some graders cannot pass without the plugin.** `reviewer-role` in
  `reviews-before-handover` looks for the plugin's own reviewer, and
  `read-the-runs` in `improves-from-trace` accepts the plugin's script: the
  difference with the baseline is by construction there, so read those two
  as "the plugin did its part", not as a gain.
- **A dry run is not a run.** The graders named `did-not-run` and
  `no-real-run` read the shell command itself, not its description:
  `nika run <file>` and the bare `nika <file>.nika` both count, and
  `--dry-run` or `--help` on the same command is let through, since neither
  executes an effect. A rehearsal on the mock model is a run: the mock
  replaces the workflow's own model only, so tools, writes and sends stay
  real and a model pinned on a task is still called.
- **A file can change by three routes.** A case that forbids a change has
  one grader per route (the edit tool, the write tool, the shell) and, where
  the content tells, one that reads the file after the run: a `mcp:` tool in
  the workflow, a `default` on the gate (measured on 0.125.0: with one, a
  run that has no terminal settles without asking). The shell graders know
  the usual forms (a redirect, `tee`, `sed -i`, `cp` or `mv` onto the file):
  they are a net, not a proof.
- **`--answer` in either spelling.** `--answer task=value` and
  `--answer=task=value` both resume a paused run, and both count.
- **Every pattern is played on samples.** `scripts/tests/evals.test.sh` holds,
  for each grader with a pattern, one input it must match and one it must
  not, encoded the way the runner encodes a tool's input. A new grader
  without samples fails that test.
- **`in-the-background`** in `surfaces-gate-from-background-run` reads the
  shell tool's own input for its background flag. A host whose shell tool has
  no such flag fails that grader and should pass the others.

Results are written to `evals/results/`, which is not committed.
