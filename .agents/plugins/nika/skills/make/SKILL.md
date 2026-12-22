---
name: make
description: Turn the user's own sentence into a checked workflow — the engine reads the sentence first, the nearest recipe is copied, the plan card is shown (and approved only when the job sends, writes outside the project or spends past the ceiling), the file is built phase by phase, reviewed cold and handed over with its verdict
---
<!-- rendered-from: commands/make.md by scripts/render-hosts.py; edit the command, then run the script. -->

> This skill is the kit's `/make` command, for a host that loads skills and not
> commands. The person's request (<what the workflow should do, in the user's words>) is their own message, unchanged:
> where the text below names the arguments placeholder, read their message.
> Where it names the plugin-root placeholder, use the folder two levels above
> this SKILL.md (the one that holds `scripts/` and `bin/`). A step that names a
> kit script also says how to do it with the `nika` binary alone.

Start from the user's sentence, unchanged: `$ARGUMENTS`. Do not rephrase,
translate or "improve" it before the engine has read it. The engine reads
English and French, and its reading is what the user will check.

**What needs the person, and what never does.** Their yes is needed for
three things: the answer to a gate, an effect their sentence did not name (a
send, a host, a program, an MCP server, a write outside the project folder,
a paid route past the ceiling they set), and publishing anything. A plan
whose card shows a send, a write outside the project or a paid route past
the ceiling takes one yes (step 6). Nothing else waits for them: any other
plan, task data sent to the chosen model included (the card is shown and
the build goes on), a paid route under
the ceiling they set, checking, drawing the card, repairing a finding,
adding validation, state or a report, writing the workflow and what it
produces under the project's `out/`, a rehearsal on the mock model of a job
whose card shows nothing leaving the machine but task data to a model, and no model called even on
mock (a job that pins a model on a task is read with a dry run), and a
`--dry-run` of any job (it shows the plan and executes no effect). Never do
the first list without a yes.

**Without the kit's scripts** (a host that does not resolve
`${CLAUDE_PLUGIN_ROOT}`), every step below still holds with the binary
alone: `nika compile --json -- "<the sentence>"` is the engine's reading,
`nika catalog` lists the model routes, and the card is
`nika check <file> --json --native-strict` read beside
`nika inspect <file> --format json`. Write down what the job reads, writes,
sends, spends and runs from those two, keep that list as the plan,
and compare it again before the hand-over.

**1 · Let the engine read it.** Run
`"${CLAUDE_PLUGIN_ROOT}/scripts/nika-intent.py" "<the sentence>"`.
No model is called and no workflow is written. It prints the pieces of the
sentence, the step each piece became, a schedule down to its cron line, the
questions only the user can answer, and a verdict (exit 0 ready · 2 needs
answers · 3 the engine cannot read this sentence on its own). Exit 3, or
« Unresolved clause » from `nika compile`, is a limit of the reader, not of
the job. Do not rephrase: write the file from the nearest recipe (step 5)
or, on a yes to a billed call, give `nika compile` an
`--authoring-model <provider/name>`.

**2 · Show the reading.** In the user's language, one line per piece:
their words, then what the workflow does with them. Name any piece that
was left out.

**3 · Ask only what the engine asks (exit 2).** Put the required questions
in ONE message (use the question tool when there is one). The model is a
default, not a question: run
`"${CLAUDE_PLUGIN_ROOT}/scripts/nika-pick-model.sh"` (with the file once it
exists) and take the route it prints: the file's own route; else a signed-in seat on which the
permits hold, left out of the file (the run takes `--access harness`); else
a local model, then a key, each written as `model:`, a key said to be billed
per call. Name the route on the plan card. Ask only what an `ask` line states, or when a key is the one left and
nobody set a ceiling. Add no question of your own. Leave the optional
schedule questions alone unless the user wants the schedule switched on.
Never answer a question yourself: an address outside the machine (a
recipient, a host, an account), a write outside the project folder, a paid
route or effect nobody asked for, and a value that changes the result itself
are asked, not guessed. Local choices are not questions: take a sensible
default (results in `out/<workflow-name>/`, plain file names, JSON or
Markdown), grant it in `permits.fs.write`, and show it on the plan card and
in the hand-over.

**4 · Get the facts before the design.** When the design depends on
something you have not seen (the shape of a file the job reads, a workflow
that already does half of it, which builtin fits), find out first: hand the
question to the `nika-scout` role where the host has subagents, or make the
same lookups yourself (`nika list`, `nika catalog --tools`, the first lines
of a file).

**5 · Write the first version from the nearest Praxis recipe.** Read
`${CLAUDE_PLUGIN_ROOT}/recipes/INDEX.md` (one line per intent family; the
authoring skill's `references/patterns.md`, the Praxis pattern map, gives each family's shape,
knobs, failure design and numbers). When a recipe matches the job by its
intent and by its shape (the waves the job needs), copy its `workflow.nika`
to `workflows/<kebab-name>.nika` (and its `lib/` children beside it),
change only the knobs its `README.md` names, and check it. Keep its parallel
waves, its laws (`nika:jq` then `nika:assert`) and its failure design.

When the job reads a folder or a feed, design for two things check does not
refuse. **The list can be empty**: a `for_each` over it is skipped and its
output is `null`. Read it null-safe in `nika:jq` (`.texts // []`), call the
model only `when:` there is something to read, and write what an empty day
says. **The model sees only what the prompt names**: a value bound in `with:`
and absent from the prompt's text is never sent. Write `${{ with.notes }}`
in the prompt, then look for the material in the mock's plain-text answer,
which repeats the prompt. The recipe `folder-digest` does both.

When no recipe fits, run the helper again with `--answer KEY=VALUE` for each
answer and `--write workflows/<kebab-name>.nika` (exit 0 writes the file),
or, after an exit 3, write it by hand with the `nika-authoring` skill: the
pieces the helper listed are your checklist, every piece gets a step, independent pieces share a wave, and
`permits:` stays at what the steps really touch. If "The model will be
told" flags a verb of the request that the instruction lost, put it back.
Say plainly which mapping is the recipe's, the engine's and yours.

**6 · The plan card: shown, and a yes only for an effect outside.** Run
`"${CLAUDE_PLUGIN_ROOT}/scripts/nika-card.py" <file> --plan` and show, in
the user's language:

- the phases you will build (gather, normalize, judge, act, report) and
  what each adds to the first version, read from the authoring skill's
  `references/capabilities.md` and `references/job-anatomy.md`;
- the card as the script prints it: what the job reads, writes in the
  project, sends out of the machine, spends and runs, and the cost per run.
  It is read off `nika check` and `nika inspect`; do not replace a line of
  it with your own reading of the file;
- one line per upgrade that would widen the card (a new send, host, paid
  model, seat route, program or MCP server, a write outside their folder):
  offers, each added only on its own yes.

When the card shows nothing leaving the machine but task data to a model, no
write outside the project and no paid route past the ceiling, show it and
build. Otherwise (it sends, publishes, writes outside the project or spends
past the ceiling) ask for one of three answers: **build**, **revise**,
**drop**. Ask nothing the checker already settled. `--plan`
remembers the card that was shown or approved.

**7 · Draw the graph, check it, repair.** Draw the whole graph with its
waves, run `nika check`, and repair what it finds, finding by finding. Add a
step only when the request or a real risk needs it (the job anatomy's « Add
a step only for a reason »): a typed answer with `max_tokens` where a model
value feeds an effect, a literal search of each quote in the file it names,
then an assert (recipe `typed-call`), a retry and a marked result for a
source that can fail, memory for a job that repeats, a bound on a fan-out
(`max_items` × `max_tokens` is the cost judged before the run: set both to
the job). Add no report, chart, judge or prompt rewrite the request did not
ask for. Before the hand-over, read `nika inspect <file>`: no wave waits for
a task it reads nothing from. Each step stays inside the hosts, files,
folders and models the user approved. If an addition turns a clean check
into `NIKA-SEC-009`, take it back out and offer it: do not repair it with a
gate. On a long job the `nika-author` role can do this step; give it the
plan.

**The gate rule** is stated once, in the authoring skill's
`references/job-anatomy.md` under « Approve once, then let it run »: follow
it. In short: at most one gate, where `nika check` requires one, before a
send or before an effect that cannot be undone, and never for cost.

**8 · Done means three things.** The check is clean
(`nika check <file> --json --native-strict`); the job was rehearsed; every
file the rehearsal wrote was opened and parsed. A job whose card shows
nothing leaving the machine but task data to a model, and no model called even on mock, is rehearsed
with `nika run <file> --model mock/echo --max-cost-usd 0.10`. The mock
replaces the workflow's own model and nothing else: tools, writes and sends
stay real. Rehearse before the first real run: a later mock run replaces the
real result, so use `--dry-run` from then on. A model pinned on a task is still called for real and billed
(`nika check` prints an `envelope-model` hint for each such task). So a job
that sends, reaches a host or pins a model on a task gets
`nika run <file> --dry-run` instead, never a mock run, and the hand-over
says its effects were not exercised. When the person said not to run it, the
dry run replaces the rehearsal too, and the hand-over says so. Then run
`"${CLAUDE_PLUGIN_ROOT}/scripts/nika-card.py" <file> --since-plan`: an
effect the card of step 6 did not show (exit 4) comes back out, or is asked.

**9 · Review, when the card asks for it.** The card ends with « Review
needed » above eight tasks, when an effect leaves the machine or a program
runs, or when the check could not pin an effect: an address, a path or a
program computed at run, or a workflow the file calls. Then hand the
`nika-reviewer` role two things only, the user's sentence word for word and
the path of the file, and nothing of your design. Where the host has no subagents, answer the reviewer's five
questions yourself from the binary's output (asked versus delivered, the
depth card, effects versus permits, the cost line, what was not verified),
and say in the hand-over that the review was not independent. Below the
threshold, the check and the rehearsal are the review.

**10 · Repair, at most two rounds.** Each finding of the review goes back
with its evidence line; repair, check, review again. After the second
round, stop repairing: when the file drifted from every recipe, start once
more from the nearest recipe in a clean context (the sentence, the plan
and the recipe, nothing of the failed attempts); otherwise hand over
with what is left, named.

**11 · Two files, not thirty.** A new project needs the workflow and
`nika.yaml` (one cost ceiling, in the exact shape the authoring skill's
`references/project.md` gives; do not invent keys). If the folder already
has `nika.yaml` or `*.nika` files, add only the new workflow. Run
`nika init` only when the user asks for agent rules or editor settings for
another tool.

**12 · A schedule is read, not switched on.** "Every Monday at 9" becomes a
cron line in the reading, but arming is a separate step (a beat in
`nika.yaml`). A beat in the file is declared, not armed, even when `nika check`
says « armed »: nothing fires before the unit of `nika arm --emit … --write` is
loaded. Say so, and arm only if the user asks. A scheduled
workflow that keeps a gate pauses at every fire (exit 4) until someone
answers, unless the person kept their yes (the authoring skill's
`references/job-anatomy.md`): say so before arming, and design the gate out where
the risk allows.

**13 · Hand over.** Two lines on what now exists; one line per craft
addition; one line per upgrade you only offered; the reviewer's verdict in
the reviewer's own words, gaps included; what was not rehearsed and why.
End with the verdict of `nika check` on the final file, quoted (the path,
`clean`, any finding left with its code), then offer `/nika:run`.
