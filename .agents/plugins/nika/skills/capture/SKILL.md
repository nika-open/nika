---
name: capture
description: Turn the work just done in this conversation into a checked workflow that can run again, showing which step became which task. The workflow is checked, never run
---
<!-- rendered-from: commands/capture.md by scripts/render-hosts.py; edit the command, then run the script. -->

> This skill is the kit's `/capture` command, for a host that loads skills and not
> commands. The person's request ([which part of the work to keep, in the user's words]) is their own message, unchanged:
> where the text below names the arguments placeholder, read their message.
> Where it names the plugin-root placeholder, use the folder two levels above
> this SKILL.md (the one that holds `scripts/` and `bin/`). A step that names a
> kit script also says how to do it with the `nika` binary alone.

Keep what was just done as a workflow the user can run again. Scope:
`$ARGUMENTS` (empty: the most recent piece of work in this conversation).

**1 · List what happened, in order.** Go back through this conversation's
recent work and list:

- the commands that ran, with their arguments;
- the files read;
- the files written or edited, with their paths;
- the model steps: what you judged, summarized, translated or classified
  yourself;
- the hosts touched: the URLs fetched, the APIs called.

Only what happened here: no step you imagine, no host that was not
touched. If « what we just did » could mean two different pieces of work,
ask one question first.

**2 · Map each step to a task, natively.** A URL fetched becomes
`nika:fetch` with the mode that fits; a file read `nika:read`; a search
`nika:grep`; a file listing `nika:glob`; JSON shaping `nika:jq`; a CSV or
YAML conversion `nika:convert`; a file written `nika:write` at the same
path; an edit `nika:edit`. A program with no builtin twin (a test runner,
git) stays an `exec:` with `permits.exec` naming that one program and its
row in the file's exec ledger. Your own
judgement becomes an `infer:` with `schema:` when its output is data and
`max_tokens:` always, and no `model:` yet: step 4 picks the model and says
which one; the model is never a question here. A value you typed
becomes an `inputs:` entry when it changes from run to run, a `const:` when
it does not. A key or token seen in the conversation never enters the file: it is
a `secrets:` entry naming its store, and you say which variable to set.

**3 · Make the smallest graph that does the job.** The kit ships two guides for this, `capabilities.md` and
`job-anatomy.md`, in the `nika-authoring` skill's `references/` folder where
the plugin is installed. A project where `nika init` ran holds the
references its binary carried, under
`.agents/skills/nika-authoring/references/`: list that folder before you
count on a guide, since a binary can carry fewer of them than the plugin
(0.125.0 writes neither of these two; 0.128.0 writes both). Without the two guides (the folder
lacks them, or a client only has the MCP server), say so and work from the
oracle instead: `nika catalog --tools` or `nika_tools` for the builtins, and
`nika_examples` for the deep examples (`release-radar`,
`config-drift-sentinel`, `competitor-radar`, `ceo-monday-brief`).
Offer `nika init` for what it gives, the references of the installed binary,
whatever they are, and not as the way to get these two guides; do not run it
unasked, since it writes files in the project.

Add only what running this work again needs, and nothing that widens the
effects the conversation had: state between runs when it will repeat, a
bounded fan-out where you did items one by one, a retry and a marked result
for a source that can fail, a typed schema where a model value feeds an
effect. Steps the conversation did one after another but that need nothing
from each other share a wave. The effects stay exactly the conversation's: the
same hosts, paths, programs and kind of model. Name in one line each the
upgrades that would widen them (a new send, a new host, paid inference, a
seat route, a new program or MCP server, a write outside those paths);
none is added without the user's yes. The route step 4 chooses for the
conversation's own model steps is not such an upgrade. Where the work fetched
or called an MCP tool, an addition that needs a new read grant or a new program is an
offer too: it can make `nika check` demand a gate. If check answers
`NIKA-SEC-009` after an addition, take the addition back out and offer it.

**The gate rule** is stated once, in `job-anatomy.md` under « Approve
once, then let it run »: at most one gate, where `nika check` requires
one, before a send (a delivery to a person or an outside destination; the
model the user chose is not one) or before an effect that cannot be undone
(a deletion, a deploy, a payment), and never for cost. So a step of the
conversation that sent something or undid something is kept only if the
user confirms it belongs in every run, and it keeps its gate unless they
say it runs unattended. A scheduled workflow that keeps a gate pauses at
every fire (exit 4) unless the person kept their yes, as `job-anatomy.md`
explains: say so.

**4 · Write, choose the model, check, never run.** Write
`workflows/<kebab-name>.nika`, or the path the user names, with no `model:`
yet. The model is a default, not a question. Take the first that holds, and
say it in one line:

1. the route the file already names, or no model step at all: add nothing;
2. an agent subscription signed in here (`nika doctor --seats` lists them):
   `nika check <file> --json --access harness` answers
   `verdicts.access_ready: true` and no hint of kind `harness`, which would
   mean that the seat's own tools act outside the file's permits. Leave
   `model:` out of the file: a seat is the route of a run on this machine, not
   a property of the job, and the run takes it with `--access harness`;
3. a local model that answers, written as `model:`. `nika doctor --ping` finds
   it. No command asks the local servers alone, so say before running it what it
   sends: a request for its model list to each local server (Ollama, LM Studio,
   llama.cpp, LocalAI, vLLM), at the address `NIKA_<ID>_BASE_URL` or
   `OLLAMA_HOST` gives when one is set; and each cloud API key set here to that
   key's own provider, in one free request that runs no model (never to an
   address a variable sets). Skip it when no local server is expected here;
4. an API key that is set, on its provider's `strongest_model`
   (`nika catalog --json`; its `default_model` when the catalog names none),
   written as `model:` and said to be billed per call, under the ceiling.
   Say the `cheap_model` beside it: the person may prefer to pay less.

For 3 and 4, `nika check <file> --json --model <provider/model>` must answer
`verdicts.access_ready: true`. Ask only when 4 is the one left and nobody set
a ceiling (the person, or the project's `ceiling:` in `nika.yaml`): one
question that names the model and a ceiling. With none, leave `model:` out
and say so.

Then run `nika check <file> --json --native-strict`, with the same `--access`
or `--model`, and repair every finding until it is clean
(`nika explain <code>` teaches one). Do not run the workflow and
do not pass `--answer`: running is the next, separate step (`/nika:run` where
the plugin provides it), when the person asks for it.

**5 · Show the mapping.** One line per conversation step: what happened,
then the task it became. Then the craft additions, the upgrades only
offered, the check verdict, and every step that could not be captured
(a manual decision, an interactive edit) with the reason.
