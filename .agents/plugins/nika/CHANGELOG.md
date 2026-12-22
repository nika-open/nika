# Changelog · the nika plugin

The bundle every marketplace installs (Claude Code · Codex · Cursor).
Versions move together across all manifests (the mirror gate pins it).

## Unreleased

The plan card names what the check could not pin. An address, a path or a
program computed at run and the effects of a workflow the file calls each
stand on their row, with the grants that bound them, instead of « no »;
paid media is listed as spend, as leaving the machine and as called for
real on a mock run. « Reads only » and « Review optional » are now said only
of a file the check pinned whole, and `--since-plan` names such an effect
when it was added after the plan.

The plan card counts the model that receives the task data. « Leaves the
machine » names each provider in the cloud with the retention and training
terms `nika check` states for it, names a local engine whose address the
environment sets to another machine (`OLLAMA_HOST`) with that address, and
says « depends on the model » while none is chosen or while the launch names
it. It says « no » of a model only when that model runs on this machine or
is the mock.

The plugin carries one loop around a job. A new job goes from a plan the
person approves once (phases, an effect card read off `nika check` and
`nika inspect`, the cost per run) to a file built phase by phase, reviewed
cold above eight tasks or when an effect leaves the machine, repaired at
most twice and handed over with the check's verdict, quoted. Five roles do
the work: `nika-author`, `nika-debugger` and `nika-migrator` gain a model
they inherit from the session, an effort level, a turn cap and, for the
first two, a small project memory; `nika-reviewer` judges a finished file
from the person's sentence and the path alone; `nika-scout` gathers facts
on a small model. Every page that can stop for the person names what needs
their yes and what never waits for them. `scripts/nika-card.py` remembers
the card the person approved and names every effect added after it.
`bin/nika-kit` decides once which binary the helpers use and detects a
feature by asking the binary; `nika-authoring` and `nika-running` print the
binary's own builtins and routes when they load. `/nika:run` starts a long
run in the background, shows a gate's question word for word and reads a
stopped run before any second run; `/nika:report` builds one
self-contained page from a run's record; `/nika:improve` proposes only
what the recorded runs prove and never changes an effect; `/nika:connect`
offers an MCP server before writing its declaration. A routing guide gives
a method for choosing which model does which step, with no model name in
it. `nika-operating` lays out four ways to run without the person. Two
workflow scripts, `nika-forge` and `nika-audit`, are written and not yet
run in a session, as are six new evaluation cases. In Claude Code three
hooks and a second monitor repeat the loop's rules (the author's hand-over
is checked, a run that ended red brings back a reminder, runs that wait
survive a compaction, a run reports its failures and its spend); each rule
is also the stated step of a skill, so it holds on hosts without them.

The helpers hold on a project they have no reason to trust. A project
never chooses the binary they run: a build found inside a repository is
never picked, engine tree included. Names, paths and a gate's question read
from a project or from a run's record reach the agent filtered, bounded and
marked as data, and a path printed inside a suggested command is
shell-quoted. `/nika:report` writes under the project's `out/` only and
follows no link there. The stop gate keeps what it has checked across a
second start of the same session and names a check that could not run as
such; the author gate checks every changed file within a time budget and
says which ones it did not reach. A trace line that is JSON without being
an event is skipped by every reader, and the plain verdict, the list of
waiting runs and the facts read at skill load give the binary a time
limit. The script tests run under a temporary home
folder, and the one that needs the real binary says SKIP when the `nika` it
finds does not answer there.

What the pages state was played on the 0.125.0 release, claim by claim. A
rehearsal on the mock model is offered only for a job that sends nothing,
reaches no host and pins no model on a task: a model pinned on a task is
called for real under `--model mock/echo`, and the plan card names such
models in a row of its own. A run refused before it started (exit 2 or 3)
is told apart from a run that stopped (exit 1 or 130): nothing ran, no
trace was written, and the latest trace is never read for it. A resume
repeats the first run's model flag, and the list of waiting runs prints it.
`/nika:connect` states the sandbox a declared server starts in and the two
routes a key has today, with what each exposes. The evaluation graders read
the shell command itself, know the bare `nika <file>.nika` form and both
spellings of `--answer`, and every pattern is played on samples by the
script tests.

The plugin is ambitious about what one workflow can do, and careful
about what it touches: ambition in craft, fidelity in effects. The
authoring skill opens with a design step and three new references: a
capability map (sources, data, decisions, models and seats, media, state,
composition, time, MCP servers and hubs, serving), a job anatomy (the five
phases, a depth bar, measured patterns for state between runs,
idempotency keys, validation, budget assertions, a report that survives a
failed run, fan-out, a dead source that fails or degrades the run instead
of feeding it invented data), an engine-behaviors guide (secret taint,
expression limits, field limits, binary downloads, stale files, mock
answers, resume, two hints that cannot both clear) and a seats-and-images
guide (`run.access`, `agent.images`, what mock can rehearse). Every workflow these references print was checked on 0.125.0.
`/nika:make` adds an ambition pass and the subagent a design pass and a
self-audit. The kit teaches « approve once, then let it run », stated once
in the job anatomy and linked from every other page: a gate only where
`nika check` requires one, before a send or before an effect that cannot
be undone, cost bounded by an assertion and the ceiling, and a scheduled
workflow that keeps a gate is said to pause at every fire unless the person
kept their yes. A craft addition
that would bring a gate (a new read grant or a new program in a job that
fetches or calls an MCP tool) is offered, not added. `/nika:ideas` reads the project and proposes
five workflows; `/nika:capture` turns the conversation's recent work into
a checked workflow; both are served as MCP prompts. The delegation rule
and the intent hint reach for a workflow on wide jobs too (fan-outs,
media, model comparisons, agent seats, crawls, watchers, exact
reconciliations), in English and French. The edit hook judges with
NIKA_BIN, else, inside the engine tree, the session's CARGO_TARGET_DIR
build when that folder is absolute and outside the tree, else the PATH; a
build under a tree's own `target/` is never picked. A seventh evaluation
case, written and not yet run, covers a new job designed deep by default.

The run guard no longer bricks the editor when the `nika` binary is
missing from its PATH. Inside a Nika project (a `nika.yaml` or a `.nika/`
store in the host's project directory, the hook's working directory or
above) it still refuses every shell command. Elsewhere it lets commands
through and warns once, `guard_off` with exit 1, until the binary has
been found again; meanwhile no run is judged there. The shim still never
reads the payload. Each refusal now names its own cause: a command the
judge could not see no longer tells the person to restore a binary that
is present, and a broken judge points at `nika doctor`.

The schedule teaching links the `nika arm` reference
(https://docs.nika.sh/reference/arm) and, for the project file, the
nika.yaml reference: the « Projects and schedules » guide the operating
skill, the migration row, the language rule, the session map, the README
and the check-on-edit message named was never published and answered 404.
The operating skill and the project reference say what 0.123.0 fires:
`sauter` and `rattraper-une-fois`, with `rattraper` and the bounded
`{ rattraper: N }` read UNREADY (0.122.0 refused the bounded form). The
Cursor manifest lists `/compile` where it still named the retired `/new`,
and the README shows how to add the plugin and links the builtin
reference directly.

The operating skill's audit checklist separates signing the workflow from
sealing the run: `nika sign` binds the file to its author, and only the run
key `nika key init` mints seals a journal (the checklist asked for a run
« signed (`nika sign`) »). The portable manifest's description opens with
the README's « Say it once. Keep it as a file. » in place of the retired
intent-as-code pitch.

The operating skill no longer calls a `mock/echo` rehearsal offline: the
mock replaces the model only, so tools, writes and subprocesses stay real
and a fetch still reaches its host, which `nika try` now names before the
run. The language reference calls the `mock/text` refusal probe keyless
for the same reason.

For Claude Code only: the plugin plugs in the Nika language server
(`.lsp.json`), adds `/nika:make` (a sentence becomes a checked file),
`/nika:run` (a run under the spending cap asked once at install) and
`/nika:pending` (the runs waiting for a person), a `nika-running` skill,
session hooks that say what is waiting, a monitor for paused runs and six
evaluations (`evals/`). A paused run is never answered for the person: the
question is shown as written. The skills name each helper script by its
full plugin path, teach one `nika` command per call (a chained line can be
refused as a whole and a pipe hides exit 4), and the hook commands quote
the plugin root so a path with a space still resolves.

The kit follows two engine changes around a run that waits. A resume gives
again every `--var` the first run was given, and the engine refuses one
that leaves an input out (exit 3) and names it: the pending list repeats,
by name, only the inputs the run was given by its caller and no longer the
ones that ran on the workflow's default, `/nika:pending`, `/nika:run`,
`/nika:trace`, the session map, the debugging, operating and authoring
pages say it, and the hint after a refused `--resume` says to run the same
resume line with what its refusal names, never to start over. A pause a
later run answered is no longer a run that waits: the pending list takes
the binary's own word (`awaits_answer` in `nika trace ls --json`) and
holds no rule of its own, so with a binary that does not give it every
paused run is listed as waiting. The debugging and operating pages say
that an answered pause shows as `answered` and is removed with the run
that answered it, that a resume which failed before the gate answered
nothing and passes the pause on to the run resumed from it, and that
`nika trace rm` refuses without `--force` to remove that failed run once
the pause is answered through it.

An image from the Antigravity seat now has a recipe that was run live. The
seats-and-images page says what nine renders measured: the session sends no
image bytes, the file is a JPEG in the session's brain folder, the image
subagent never retries a capacity error and its quota is not in `agy usage`,
a seat turn that did not run needs `retry.on_codes`, and permits take no `~`.
Its workflow returns the path or the generator's error under a `schema:`,
refuses a file older than the run and copies the bytes with `nika:read` and
`nika:write`. A table now says which seat draws fastest. Codex sends the
image bytes, so `images.save` keeps them, and four of four images took 23 s
to 34 s with `openai/gpt-6-luna` at effort `low`. Antigravity's agent turn is
fastest on `gemini-4-hydrogen`. Claude Code draws no raster image.

The Antigravity recipe is now `agent.images.save` with a `.jpg` path: on a
build after 0.126.1, Nika reads the image from the session's own folder once
the turn has ended, so the path schema, the read grant on the brain folder,
the freshness check and the copy through `nika:read` and `nika:write` are
gone. Nika accepts a PNG, JPEG or WebP there, and the nine live renders were
JPEGs, prompts that asked for a PNG included. The recipe's
`max_tokens_total` is 200,000, because the seat reports the cached context
it reads as input. A fifth image delivered to a save fails `NIKA-AGENT-007`
on every seat.

The plain verdict and the effect card now read the seat a file declares,
from a binary whose `nika check --json` names it in `data_journey.seats`.
The verdict says which seat the task data leaves this machine through, or
that a launch chooses it, quotes the seat's dated terms for a model it
lists and says the rest are unknown, and names a seated model as going
through its seat, never as in the cloud with its API's terms. A file with
no host of its own no longer reads as reaching nothing when it declares a
seat. The card counts a seat among what leaves the machine, a seat whose
model runs on this machine included, so a seated job asks for a review,
and says the check cannot know whether the seat sends the data on. The
routing reference documents both fields. A report from an older binary
reads as before.

The plain verdict says « ready to run » only when the check also finds the
run admissible (`verdicts.run_ready: true`, or a binary that writes no such
verdict). When `nika check --json` reports `clean` with `run_ready: false`,
it says the run would refuse the file and gives the check's reasons; with
`run_ready: null`, a model known only at launch, it says the run decides
then. Its `--json` answer agrees. Its cost line says only what the check
states. An open cost names its reason: a step with no token cap, a step that
runs once per item of a list known only at run, a workflow it calls (open
itself, or called over such a list), or a model with no catalog price, which
no longer reads as a missing cap. A workflow that only calls other workflows
gets their bound instead of « no model call », a proven zero reads as $0, a
bound is rounded up, and where a step of the file itself bills its thinking
beyond its cap the bound covers only the visible output. A step a seat
serves (one the journey routes through a seat, or a model the access plan
admits through one) draws on the seat's subscription quota, which Nika does
not meter in dollars: the check's API price for it reads as a
counterfactual, never as a dollar maximum, and the steps outside a seat keep
their own bound. A paid media or
tool call is said to add its price only when the check prices it, and one
with no price is said to have none. « Can reach » names the declared and
inferred hosts, a model off this machine or named at launch, the provider of
a paid media call, the connected tools, the tools its patterns admit, the
seat, and what only the run knows (a computed host or program, or a workflow
it calls); with nothing named it says the check names no host, never that
nothing leaves the machine. « Reads » and « Writes » name the computed paths
the same way, and « Reads » says the check names no file when it names none.
A model whose place the check does not know is never called « in the cloud
», and a retention the catalog states in words is quoted, never read as
days. A model a template names (anything but a plain `const.` value) is one
the launch or the run names, and a model any template names is said to be
one the check does not price. A tool pattern is named, never read as any
tool or none, and with one in the list « Asks you first » is not stated. The
tools the file grants are named when they differ from the ones its steps
name (a pattern, or a grant a workflow it calls needs); only the steps' own
tools ask or call. With nobody there, a question takes its default, or waits
when it has none. For a file that does not parse, or a report that leaves a
fact out, it says the fact is not stated. A seated model reads « on this
machine » only where its seat says every model runs there, and a seated
mock, which can only be an input's default, reads as the default a launch
replaces. A report with a value of an odd shape, in any field the verdict
reads, no longer stops it.

The authoring skill opens on the language itself: one parallel example that
keeps its state in its own state folder with no gate, how an edge is made,
then one table from a need to the builtin, the option that does it and the
value it returns, which a test holds equal to the binary's own table. It asks
for the smallest graph that does the job before any YAML, chooses names,
folders, formats and the model and says which (a model the person named
wins), and asks the person only before an effect outside the machine or one
nobody asked for, a write outside the project, spending past the ceiling or a
paid model when none is set, what cannot be undone, or publishing. The
session-start map is a quarter shorter and says whether a newer kit is on
this disk; a folder without Nika gets one line. The intent hint still offers
once and writes no file before a yes.

Three recipes are new: `folder-digest` reads a folder every week and writes one
dated summary, an empty week included, `csv-rejects` keeps the good rows of a
CSV table and writes each refused one with its line and reason, and
`group-documents` writes one document per group of rows with no model, in a
new folder at each run. When the engine cannot read a sentence, the kit writes
from the nearest recipe and never rephrases it. Before a first real run on
private files, the assistant says who receives them.
`monitor-new` knows an entry by the id its feed gives, else by its link, and
says when a person must answer at every run. Four recipes no longer end green
over a hole: `repurpose` fails when a channel has no usable draft, and
`pr-review`, `research-brief` and `ensemble-judge` name what never came back.
`/nika:make` and the authoring skill name two failures check does
not refuse: an empty folder or feed reads as `null`, and a value the prompt
never names is not sent. The authoring guide says when one question that holds
every text is enough and when each item needs its own call. The migration skill says when a script should stay a
script and gives the Nika word for each n8n or Zapier idea. The
engine-behaviors guide says that a task waiting for a skipped one is recorded
`cancelled`, and the seat guide no longer presents the `antigravity` seat as
unreleased.

## 0.129.0 — 2026-12-21

Lockstep on the engine wave.

## 0.128.1 — 2026-12-17

Lockstep on the engine wave.

## 0.128.0 — 2026-12-14

Lockstep on the engine wave.

## 0.127.0 — 2026-12-09

Lockstep on the engine wave.

## 0.126.1 — 2026-12-03

Lockstep on the engine wave.

## 0.126.0 — 2026-12-02

Lockstep on the engine wave.

## 0.125.2 — 2026-11-26

Lockstep on the engine wave.

## 0.125.1 — 2026-11-25

Lockstep on the engine wave.

## 0.125.0 — 2026-11-24

Lockstep on the engine wave.

## 0.124.5 — 2026-11-20

Lockstep on the engine wave.

## 0.124.4 — 2026-11-12

Lockstep on the engine wave.

## 0.124.3 — 2026-11-10

Lockstep on the engine wave.

## 0.124.2 — 2026-11-10

Lockstep on the engine wave.

## 0.124.1 — 2026-10-28

Lockstep on the engine wave.

## 0.124.0 — 2026-10-27

Lockstep on the engine wave.

## 0.123.2 — 2026-10-26

Lockstep on the engine wave.

## 0.123.1 — 2026-10-25

Lockstep on the engine wave.

## 0.123.0 — 2026-10-23

Lockstep on the engine wave. From 0.109.0 to this release the kit's notes
accumulated under « Unreleased » instead of under each release; they follow
here, as this bundle shipped them.

The arm teaching follows the engine. `nika arm --emit` refuses an
UNREADY beat; an unknown alone leaves a beat READY, so a beat whose
workflow calls a child is armed and names that unknown; a unit written
for an earlier revision of the schedule refuses to fire until it is
emitted again; a suspension ends at midnight after its `jusqu_au`; and
`--emit --write` retires the unit of a beat removed from `nika.yaml`,
printing its unload command. The operating and debugging skills, the
project reference and the check-on-edit hook's comment said an UNREADY
beat still got a unit and a beat calling a child read UNREADY.

The consent teaching follows the product. One scoped instruction covers
each effect it names, once: saving, running and, when it says so,
activating a beat; the author carries it out without asking again.
Facts the person gave, the project keeps or the person delegated are
used, never asked again; a question asks, once, only for a material
fact still missing. Before, the operating skill and the project
reference made saving, running and activating three separate consents
and had the author ask the person for every open beat value. The
operating skill's local-model line no longer calls itself the
sovereignty path, and every authority, permit and gate law is unchanged.

The schedule teaching links the « Projects and schedules » guide
(https://docs.nika.sh/guides/projects-and-schedules) from the
operating skill, the migration row, the language rule, the session
map, the README and the check-on-edit message on a `nika.yaml`
finding.

The authoring skill takes the project as its unit of work. A new
`references/project.md` covers the project file, supporting files, child
workflows and their two path bases, and beats with their zone, ceiling
and missed-slot rule as each targeted binary reads them, with a checked
three-file project. A new `references/decisions-and-effects.md`
separates a question, a default and a human gate, and teaches exact
identifiers, readback after an effect, refused writes and keeping the
model steps a request needs; each example is checked, and run where it
runs offline, on 0.122.0 and the 0.123 previews. The operating skill
documents Stop and resume and how one instruction covers saving,
running and activating a beat; the
debugging skill adds an observed failure → remedy table. The
check-on-edit hook reports an UNREADY beat only when `nika arm --json`
names a blocker: a beat calling a child stays silent.

Schedules are taught where the engine keeps them. The operating skill
said to schedule with cron, CI or a systemd timer, a path that skips
the firer (`nika arm fire`) and with it the missed-slot rule, the
overlap lock, the ceiling of one firing and the firing record. It now
teaches the `arm:` beat in the project's `nika.yaml`: the zone inside
the cadence (`TZ=Europe/Paris 30 7 * * 1-5`), `plafond:` and `manqué:`
chosen by the author, `nika arm --json` reading READY before the beat
is activated. The migration table gains the crontab row, and the
language rule and the session map name the beat. The check-on-edit hook
now audits an edited `nika.yaml` too: `nika check` on its keys and
`nika arm` on every beat, both read-only, so a refused or UNREADY beat
reaches the agent the way a workflow finding does
(`scripts/tests/check-on-edit.test.sh` plays the hook's real bytes).
Each claim holds on 0.122.0.

The `check` command and the authoring/operating skills no longer teach
two verdict keys. `nika check --native-strict --json` answers
`clean: false` whenever it exits 2, with one `findings[]` row per exec a
builtin covers (`kind: native_strict` · the hint's `native-first/00N`
code · the task · the fix); `native_strict_clean` repeats `clean`. The
previous teaching (« `clean` covers the conformance findings ONLY … green
means BOTH are true ») described a payload that contradicted its own
exit code, and offered the exec ledger as a repair the gate never
accepted.

Authoring now reads the workspace before creating another file:
`nika list` discovers local candidates, then `explain` · `inspect` · `check`
establish what each one does and whether it is clean. The skill states the
boundary explicitly: listing is discovery, never certification.

The `when:` map now names the full closed CEL callable set instead of
incorrectly teaching `size()` as the only function.

The authoring skill teaches the door the engine has: `lift:` (one
construct, two laws · `law: taint` with `from:` · `law: data-as-code`).
Its live yaml fences are complete nine-key files (`nika: <id>` ·
`inputs` · `permits` · `tasks`). Extracted and fed to the 0.109 oracle
they check rc=0 (the composition parent needs its child beside it —
that is the COMP-001 law the same section teaches).
The 0.109.0 and 0.109.1 bundles still printed a `declassify:` fence with
`to: trusted` and listed `fail_workflow:` among the live `on_error:`
actions · three forms the 0.109 engine refuses at parse
(`NIKA-PARSE-005`), so a file written from the skill died before a token
was spent. `on_error:` is `recover:` or `skip:`; the default IS failure
and has no keyword. The engine-side kit gate
(`the_kit_never_teaches_a_form_the_engine_refuses`) now holds those
spellings, proven by mutation.

## 0.123.0-preview.1 — 2026-10-09

Lockstep on the engine wave.

## 0.122.0 — 2026-10-02

Lockstep on the engine wave.

## 0.121.0 — 2026-09-25

Lockstep on the engine wave.

## 0.120.3 — 2026-09-19

Lockstep on the engine wave.

## 0.120.2 — 2026-09-19

Lockstep on the engine wave.

## 0.120.1 — 2026-09-18

Lockstep on the engine wave.

## 0.120.0 — 2026-09-18

Lockstep on the engine wave.

## 0.119.0 — 2026-09-12

Lockstep on the engine wave.

## 0.118.7 — 2026-09-05

Lockstep on the engine wave.

The four skills distinguish existing execution authorization from missing
decisions, check readiness and resume eligibility. Examples address unfamiliar
structures without a fixed reading quota. Debugging documents the dependencies
included by `--task`; operating preserves secret host boundaries and qualifies
definition pins. Public descriptions reflect metered budget and trace limits.

## 0.118.6 — 2026-09-05

Lockstep on the engine wave. Authoring distinguishes draft checking from
child execution, limits unwind to started producers and links predicate
spellings to the existing table and checker.

## 0.118.5 — 2026-09-05

Lockstep on the engine wave.

## 0.118.4 — 2026-09-05

Lockstep on the engine wave.

## 0.118.3 — 2026-09-05

Lockstep on the engine wave.

## 0.118.2 — 2026-09-05

Lockstep on the engine wave.

## 0.118.1 — 2026-09-04

Lockstep on the engine wave.

## 0.118.0 — 2026-09-04

Lockstep on the engine wave.

## 0.117.1 — 2026-09-02

Lockstep on the engine wave.

## 0.117.0 — 2026-09-02

Lockstep on the engine wave.

## 0.116.2 — 2026-08-31

Lockstep on the engine wave.

## 0.116.1 — 2026-08-31

Lockstep on the engine wave.

## 0.116.0 — 2026-08-31

Lockstep on the engine wave.

## 0.115.0 — 2026-08-26

Lockstep on the engine wave.

## 0.111.0 — 2026-08-19

Lockstep on the engine wave.

## 0.110.0 — 2026-08-19

Lockstep on the engine wave.

## 0.109.2 — 2026-08-19

Lockstep on the engine wave.

## 0.109.1 — 2026-08-19

Lockstep on the engine wave.

## 0.109.0 — 2026-08-18

Lockstep on the engine wave.

## 0.108.0 — 2026-08-07

The bundle becomes portable. [Agent Plugins 1.0.0](https://agent-plugins.org)
published 2026-08-06 — the package format Cursor, GitHub Copilot, Kiro,
VS Code and ChatGPT/Codex read — and the kit now carries its manifest at
the plugin root beside the three client-native ones: `plugin.json` and
`mcp.json`.

Purely additive, and that is the format's own doing. v1 standardises
exactly two component types, skills and MCP servers, and says why in its
own text: commands, hooks, agents, rules and LSP are « too
client-specific for a stable portable contract ». So `.claude-plugin/`
and `.cursor-plugin/` keep every reason they had — a conformant client
never looks there, and the client that reads the richer layout still
gets all of it.

`mcp.json` is not a copy of `.mcp.json`. The portable form carries its
own `$schema` and a `type` discriminant per server that the Claude Code
shape has no field for, and the two schema versions must agree or the
MCP half is refused on its own.

What this deliberately did NOT do: rename anything to a reverse-domain
namespace (that namespace belongs to the client owning the domain, and
we own none of them), and claim GitHub Copilot — it reads a root
`plugin.json` too, but in its own format. Same filename, different
contract. VS Code and Cursor were verified from their own documentation
before a single matrix cell moved.

Guarded, not hoped: the portable manifest fails CLOSED — one wrong
character in `name` and a conformant client drops the whole kit in
silence — so hygiene vector 48 checks the manifest, the MCP config and
every skill's frontmatter against the encoded 1.0.0 rules, and vector 49
runs the mutation proof that keeps 48 honest.

Same wave, the repo this kit ships from was renamed
`supernovae-st/nika-agents` → `supernovae-st/nika-plugins`. The old name
said what the kit is made of, not what it is, and « agent » already meant
three other things here: the frozen `agent:` verb, other vendors'
products, and the repo. Every install line, marketplace card and teaching
page follows; GitHub redirects the rest.

## 0.107.0 — 2026-08-01

The agent-run contract lands (the friction was WRITTEN, not
technical). The old law — « running is the human's move » — predates
`nika guard`: prose said the agent never launches while the structure
already judged every launch at the hook. Three laws replace it, in
the injected session context and the delegation rule alike: (1) the
agent MAY run, capped, when the human asks — ceiling announced first,
its own terminal, `nika guard` judging; (2) the human gate is theirs
alone — a paused run's question goes back to the conversation
verbatim, never a pre-filled `--answer`; (3) cost honesty before the
gesture. The authoring/porting/debugging subagents keep their
read-only nature FOR THE STATED REASON (their craft is writing and
diagnosis; launching belongs to the conversation), the doctor's fixes
stay the human's (credentials · env that dies with the process), and
the MCP oracle gains NO run tool — the agent launches in its own
tool-use, visible and interruptible, never through a hidden channel.
Installed kits keep the old prose until the next release train picks
this up. The law beneath: an agent may SPEND under a ceiling; it may
never CONSENT in the human's place.

The kit learns to keep itself honest about its substrate. The
session-context hook grows two probes: a missing nika binary teaches
the install line in every workspace (every surface of this kit invokes
it — silence would cost more than noise), and a kit/binary divergence
at major.minor names both versions with the direction-aware align
command. A sixth slash command lands: `/nika:doctor` — the agent-side
"is my suite coherent?" gesture, riding the binary's kit↔binary
handshake (`nika doctor` now probes the three kit landings and prints
the per-client refresh, both rungs named for Claude Code).

## 0.106.0 — 2026-07-27

Lockstep on the engine wave.

## 0.105.0 — 2026-07-20

Lockstep on the engine wave.

## 0.103.0 — 2026-07-13

Lockstep on the engine wave.

## 0.102.0 — 2026-07-13

Lockstep on the engine wave.

## 0.101.0 — 2026-07-13

Lockstep on the engine wave (the sovereign lane ships whole — every
release binary serves local models). Kit content = the 0.100.1
readonly patch, renumbered onto the wave.

## 0.100.1 — 2026-07-12

- The three subagents declare `readonly: true` — Cursor ENFORCES what the
  prose always promised (« read-only oracle · it never runs the workflow »);
  Claude Code tolerates the unknown key, live-probed first (a probe agent
  carrying the key loads and is offered next to a control). Kit-only patch
  on the 0.100 wave.

## 0.100.0 — 2026-07-12

The galaxy shares one wave number: engine · extension · client-sdk ·
kit ship the same version per wave from 0.100 on (0.5.3 → 0.100.0 —
alignment only, no functional change).

## 0.5.3 — 2026-07-12

The seatbelts reach Codex (issue #505 closed by a live probe, not a doc):

- `.codex-plugin/plugin.json` now declares `"hooks"` — Codex prefers that
  manifest over `.claude-plugin/plugin.json` when both exist, so the field's
  absence silently shadowed the three hooks on the one surface that needed
  its own manifest. One line, three seatbelts.
- The probe that earned it (headless `codex exec`, payloads dumped verbatim):
  Codex emits the **Claude Code dialect exactly** — `hook_event_name`,
  `tool_name: "Bash"`, `tool_input.command`, `tool_response` — and honors the
  same output envelopes (`permissionDecision: deny` blocks with the reason
  relayed to the model; SessionStart `additionalContext` is injected as
  context). The kit's scripts run UNCHANGED; behavioral proof: guard-run
  denied a red `nika run` and the model quoted NIKA-VAR-001 verbatim.
- Codex notes: hooks ride the `[features] hooks = true` flag (or
  `--enable hooks`), and a first interactive run asks to trust new hooks —
  both are Codex-side gates, not kit config.

## 0.5.2 — 2026-07-12

Two teachings earned by the night's deep-e2e (each caught live before
it was written down):

- authoring: the `outputs:` binding law — bind `${{ tasks.<id>.output }}`,
  never the bare task (the ENVELOPE: status + timestamps → `nika test`
  goldens drift red on every run · the engine now teaches it at check
  time as `[envelope-output]`, the skill says it at write time).
- authoring: the sovereign lane joined the run step — `nika model pull`
  → `nika model serve` (qwen3-family GGUFs; the banner prints the exact
  wiring), beside the ollama route.

## 0.5.1 — 2026-07-12

- session-context: a session opened in a SUBDIR of the workspace now
  gets the map — the script resolves the git toplevel before probing
  the workspace markers (proven lost from `src/deep/`; non-git dirs
  keep the old behavior, silence stays silent).

## 0.5.0 — 2026-07-12

Hooks parity: the three seatbelts reach Claude Code (they were
Cursor-only — `claude plugin details` inventoried Hooks (0), found by
the completeness audit).

- ONE script per concern, TWO dialects, sniffed from stdin
  (`hook_event_name` is Claude Code's): session-context serves
  `hookSpecificOutput.additionalContext` on SessionStart · guard-run
  answers PreToolUse (matcher Bash) with `permissionDecision: deny` +
  the findings as the reason — and `{}` (no opinion) on pass, never
  "allow", which would skip the user's own permission prompt ·
  check-on-edit answers PostToolUse (Edit|Write|MultiEdit) with
  findings on stderr + exit 2, the documented feedback channel.
- `hooks/claude-hooks.json` (`${CLAUDE_PLUGIN_ROOT}` paths) wired via an
  explicit `hooks` field in the Claude Code manifest — symmetric with
  Cursor's explicit `cursor-hooks.json`, no auto-discovery ambiguity
  in either direction.
- Battery: 12 two-dialect cases (deny shapes · no-opinion pass ·
  context envelopes · edit feedback rc contracts · non-nika silence).

## 0.4.2 — 2026-07-12

Deep-verify patch — each fix is a gap found by checking the kit
against the RELEASED binary and its own manifests:

- nika-debugging: traces are addressed by store path
  (`.nika/traces/<name>`) — `trace ls` prints bare names but the
  released readers take paths (bare names join the next release); a
  failed run's card already carries the full path (`autopsy:` line),
  taught as step 0.
- nika-migration: the mapping table learns `retry:`
  (max_attempts · backoff_strategy · jitter — confirmed live) for the
  script-side retry/backoff loop.
- session-context hook: commands named without a slash scheme
  ("check, explain, new, trace, permits — slash-prefixed per your
  client") — the map said /nika:* while the Cursor manifest says
  /check; naming the scheme was the one claim the kit could not prove.

## 0.4.1 — 2026-07-12

Everything in this patch was earned by a fresh-user gauntlet run
against the released binary (real API workflows · real failures ·
real tokens): each teaching below is a friction that actually fired.

- session-context hook: an equipped repo (`nika init` wrote
  `.cursor/rules/nika.mdc`) now gets the map at session start even
  before its first workflow exists — that first session is exactly
  when the map matters.
- nika-debugging: prompts headless FAIL with
  `NIKA-BUILTIN-PROMPT-001` (a terminal blocks, an agent's world does
  not) — same `--resume --answer` line either way; the failed-run
  card's own `autopsy:` line is the entry point.
- nika-operating: the secrets taint FLOWS — every downstream sink of
  secret-derived data needs its own `egress:` entry (worked example);
  `host:`-scoped egress cannot be proven against an interpolated URL;
  mock mocks the MODEL, not the tools (goldens are for hermetic
  workflows — network truth is proven by traces).
- nika-migration: `curl … | jq` collapses into ONE fetch task
  (`mode: jq` + `jq:`); an API fetch needs `mode: raw`/`jq` — the
  default `markdown` mode is for pages and escapes JSON; `nika:jq`'s
  arg is `expression`.

## 0.4.0 — 2026-07-12

The suite release: one component per use case becomes a full crew —
an agent with this bundle authors, debugs, operates and migrates
workflows on its own.

- Three new skills: `nika-debugging` (trace forensics · resume lines ·
  surgical reruns), `nika-operating` (spend caps · permits · secrets ·
  model swaps · CI goldens · OTLP export), `nika-migration` (scripts
  and prompt chains → workflows, mapping table + parity protocol).
- Two new subagents: `nika-debugger` (evidence-first run forensics
  from the hash-chained trace) and `nika-migrator` (inventory →
  native-first mapping → check loop → golden pin).
- Two new commands: `/nika:trace` (verdict · root cause · tamper
  check · the exact resume line) and `/nika:permits` (infer and paste
  the tightest boundary).
- The delegation rule: teaches the agent WHEN to propose a workflow
  (repeatable · multi-step · spend-bound AI work) and which bundled
  surface to reach for.
- Two new Cursor hooks, both fail-open: `sessionStart` injects the
  nika map when the workspace has workflows (surfaces · laws · where
  traces live); `beforeShellExecution` denies a `nika run` on a file
  with live check findings — the denial carries the findings, so the
  agent repairs and reruns (audit-before-run, structurally
  unskippable).

## 0.3.0 — 2026-07-12

- Cursor first-class: the `.cursor-plugin/plugin.json` manifest (logo ·
  explicit component paths) joins the Claude Code and Codex ones.
- `nika-author` subagent: route the intent to a template, fill the
  `# SLOT:` markers, loop `nika check` until rc=0 — read-only, never
  runs the workflow.
- check-on-edit hook (Cursor): every agent edit to a `*.nika` is
  audited immediately; findings in the hook log, never a block.
- The language rule ships as a bundled file (byte-identical to the
  `nika init` template) and the brand logo replaces the generic tile.

## 0.2.0 — 2026-07-10

- The MCP oracle grows to 8 read-only tools (`nika_check` ·
  `nika_explain` · `nika_schema` · `nika_examples` · `nika_template` ·
  `nika_canon` · `nika_catalog` · `nika_tools`).
- Three slash commands: `/nika:check` · `/nika:explain` · `/nika:new`.

## 0.1.0 — 2026-07-03

- First release: the `nika-authoring` skill (author → check → repair)
  + the read-only MCP oracle (check · explain).
