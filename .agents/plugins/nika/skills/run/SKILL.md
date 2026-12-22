---
name: run
description: Run a .nika workflow the smooth way — a plain verdict, the model and the ceiling chosen and said, the run started at once in the background, and a question only where a real risk needs the person
---
<!-- rendered-from: commands/run.md by scripts/render-hosts.py; edit the command, then run the script. -->

> This skill is the kit's `/run` command, for a host that loads skills and not
> commands. The person's request (<file.nika> [key=value ...]) is their own message, unchanged:
> where the text below names the arguments placeholder, read their message.
> Where it names the plugin-root placeholder, use the folder two levels above
> this SKILL.md (the one that holds `scripts/` and `bin/`). A step that names a
> kit script also says how to do it with the `nika` binary alone.

Run the workflow for a person who should never have to read engine
output. Target: `$ARGUMENTS` (no file? `Glob` for `*.nika` — one match
runs, several ask which).

**What needs the person, and what never does.** Asking for this run is
their yes: never put « Run it? » on top of it. Their answer is needed only
where a real risk needs them:

- a cost line above the ceiling, a paid model when nobody set a ceiling, a
  seat whose own tools could act outside the file's permits, or a route that
  cannot be read before the run (step 4);
- something the run would send out of the machine, or write outside the
  project, that they did not ask for and that no gate of the file asks about
  (step 4);
- the answer to a gate (step 7);
- a resume that would send again or repeat what cannot be undone, or a run
  they stopped themselves (step 9).

Checking, choosing the model, reading a trace, repairing a finding, resuming
a run whose effects stayed on this machine and showing a plan with
`--dry-run` never wait for them. The file's permits, the guard, the sandbox
and the secret stores are enforced, never asked: do not offer to lift one.

**1 · Say what it will do, in plain words.** Run
`"${CLAUDE_PLUGIN_ROOT}/scripts/nika-verdict.py" <file>` and show its
lines as they are: what it reads, what it can reach, the model, the cost,
whether it asks first, the verdict. Before the first real run on private
files, say the model line again in your own words: who receives them, how
long they are kept, whether they train a model. If the script is
unavailable, build the same lines yourself from `nika check <file> --json`. Never paste the
raw check output, and keep `NIKA-…` codes out of the message unless the
user asks for the detail.

**2 · Not ready? Fix first.** One sentence per problem, then repair the
file and check again. Do not run a file the check refuses.

**3 · Choose the model: a default, not a question.** Run
`"${CLAUDE_PLUGIN_ROOT}/scripts/nika-pick-model.sh" <file>`. Exit 0 prints two
lines: the flags to add (an empty line when the file's own route is ready:
add nothing), then the route in plain words, which starts with its kind:

- `file`: nothing to choose; the file and its child workflows call no model,
  or run on a seat or a local model they name;
- `seat`: an agent subscription signed in here (Claude Code, Codex,
  Antigravity…, in the binary's own order), the first one on which the
  permits hold;
- `local`: a model on this computer;
- `paid`: an API key, or a model the file or a child workflow names, billed
  per call. For a key the script takes the strongest model its provider
  names, and its line says so; when the catalog names none it takes the
  provider's default model. The line gives the cheaper tier when there is
  one: say both, so the person can ask for the cheaper one;
- `ask`: one question, the one its line states: a seat whose own tools can act
  outside what the file allows, or a route that cannot be read before the run
  and may be paid.

Say the route in one line with the verdict (« Model: your Claude Code
subscription, signed in here ») and go on; the person names another one if
they want it. Exit 1 means nothing is ready: give the ways out it prints as
one short choice, and offer a rehearsal (`--model mock/echo`) so the user can
at least watch the steps. Never leave the user in front of a provider error.

**4 · Set the ceiling and start.** The ceiling is, in this order: the number
the person named; the `ceiling:` of the project's `nika.yaml`; the cap set
for this plugin when the host shows one (the `max_cost_usd` setting, which
the `nika-running` skill prints); on a seat or a local model, a number at or
above the cost line. Say it in the verdict and add it as
`--max-cost-usd <n>`, a number and never a placeholder. Calls already started
when the ceiling is crossed still finish and count. Then start, without
asking, unless one of these holds. Ask then once, in one sentence that names
the number or the effect:

- the cost line is above the ceiling: they raise it, or the run does not
  start;
- the route is `paid` and nobody set a ceiling: name the model and propose a
  ceiling at or above the cost line (under a ceiling already set, `paid` is
  said, not asked; child workflows spend under the same one);
- the route is `ask`, whichever its reason and whatever the ceiling: say what
  that line says;
- the file sends something out of the machine (a message, a post, an upload,
  a deploy, a call to a connected tool) or writes outside the project, their
  request did not ask for it, and no gate of the file stands before it: say
  what would go where;
- they did not ask for a run at all (you wrote or explained the file): offer
  it, and wait.

**5 · Start it, and do not make the person watch.**
`nika run <file> --json <flags> [--var key=value ...]`, as its own
command: no pipe and nothing chained after it, because a pipe hides the
exit code and a chained line can be refused as a whole. When the host's
shell tool can run a command in the background and tell you when it ends,
start the run that way, say in one line that it runs, with its model and its
ceiling, and that you will come back when it ends or asks something, and go
on with what the person asked next.
When it cannot, run it in the foreground. Either way the exit code comes
first when it ends: 0 it settled, 4 it waits for an answer, 2 or 3 it was
refused before anything ran, 1 or 130 it stopped.

**6 · It settled (exit 0).** Read the last `run_settled` line: `status`,
`outputs`, `spend`, `receipt.trace_path`. Reply with the result first, then
one line: what it cost, what was unpriced, and where the record is. Offer
`/nika:report` for a page a person can read.

**7 · It waits (exit 4). Ask the question here, now.** The paused frame
carries the question (`message`), and
`"${CLAUDE_PLUGIN_ROOT}/scripts/nika-pending.py"` prints it with the resume
line. Show the question word for word, with the real destination and cost
from step 1, and wait for the user's own answer. Then resume at once, giving
again yourself the flags and every `--var` you passed (a resume that leaves
one out is refused, exit 3, and names it):
`nika run <file> <same flags and vars> --resume <trace_path> --answer <task>=<their answer>`.
The card says until when an answer counts: 15 minutes after the pause for a
`nika:prompt` question, no limit for a call an agent asks about. Past that
time, say that resuming will ask again.
**Never answer a question yourself**: permission to run is not an answer to
a gate. Never pass `--answer` on your own initiative. If this gate stands
on none of the grounds the gate rule gives (the authoring skill's
`references/job-anatomy.md`, « Approve once, then let it run »), say so
after the run and offer to design it out, so the next run does not stop.

**8 · It was refused before anything ran (exit 2 or 3).** No step ran,
nothing was paid, and this run left no trace. Do not look for one:
`nika trace outputs` with no trace named reads the latest trace of the
project, which belongs to an older run, and resuming it would continue
that older run. Exit 2 is the file: the findings `nika check` prints, or a
cost floor above the ceiling (repair as in step 2, or ask for a higher
ceiling). Exit 3 is the environment: most often no model route is ready
(`NIKA-1800`, back to step 3). One sentence, the one fix, then run from
the start.

**9 · It stopped (exit 1 or 130). Read before any second run.** The run
already had effects: files written, calls paid, maybe something sent. Find
its trace (`receipt.trace_path` on its last line, or `nika trace ls`), then
`nika trace outputs <trace> --json` names the tasks that settled, the task
that stopped and its code. Say one sentence on what stopped and the one fix;
offer the detail (`nika explain <code>`) instead of printing it. After the
repair, check the file, then continue with
`nika run <file> <same flags and vars> --resume <trace>`, giving again
yourself the flags and every `--var` of the first run. A resume skips what
the trace settled, except the tasks whose record it cannot reuse: those run
again, and it says how many.

Resume on your own, and say so in one line, when everything the run did
stayed on this machine (files in the project, reads, model calls under the
ceiling) and nothing it did is irreversible. Ask once, naming what could
happen again, when:

- a task that sends something out of the machine, or does what cannot be
  undone (a post, a deploy, a payment, a deletion), already ran or is the one
  that stopped: it may have gone through, and a resume can run it again;
- the person stopped the run themselves (exit 130, and not a shell that timed
  out): offer to resume.

When the same task stops a second time after your fix, do not try a third:
say what blocks and what you tried. Do all this whether or not the host
reminded you to.

**10 · An approval the person gives every time.** After they answered the
same gate of the same workflow more than once, look whether this binary
can remember an approval: `"${CLAUDE_PLUGIN_ROOT}/bin/nika-kit" --has consent`
(without the kit's scripts: `nika consent --help` answers, or it does not). When
it can (exit 0), say so once, in one line, and show them the command its
help prints: they run the grant, you never do. When it cannot, say nothing
and keep asking at each gate.

**Without the kit's scripts** the steps are the same with the binary alone:
the verdict is `nika check <file> --json` retold in plain words, the model
route is one whose `access_plan[].resolved` is true in
`nika check <file> --json --model <provider/model>` (`nika catalog` lists
the providers the binary knows, not the ones that have a key here), and a
waiting run is listed by `nika trace ls`, its question read from the paused
frame of its trace.
