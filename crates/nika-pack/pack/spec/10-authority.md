# 10 · Authority

> A workflow's authority is **declared in the file and judged before a
> token is spent** — three blocks, three questions, never conflated:
> [`permits:`](./01-envelope.md#permits--optional--the-declared-capability-boundary)
> says what the workflow **may touch** (capability) · the **unconditional
> laws** say in what **order and shape** it may act (this chapter) ·
> [`secrets:` + `egress:`](./01-envelope.md#egress--optional--sanctioned-destinations-declassification)
> say where a sensitive value **may go** (flow). The three compose
> without overlap; none is negotiation material for a model.
>
> One law binds them: **required ⊆ permitted**. What a task's body
> requires (computed statically, never declared by hand) must fit inside
> what the file grants. A violation is a check refusal with a **witness**
> — the task, the effect, and (for flows) the exact taint path.

---

## The effect vocabulary (normative · closed)

An **effect** is a class of interaction with the world outside the run.
The v1 vocabulary is exactly the capability surface of
[01 §permits](./01-envelope.md#permits--optional--the-declared-capability-boundary)
— **five categories** (this table is the one vocabulary the checker, the
inference, the certificate, and the unconditional laws all speak — one voice,
never a parallel list):

| Effect category | Carried by | Granted by |
|---|---|---|
| `fs` (read · write) | `nika:read` · `nika:grep` · `nika:write` · `nika:edit` · `nika:remove_file` (write · no read) · file-writing media builtins · the files whose content reaches a model provider or an agent application (an `infer:` or `agent:` `vision:` file · a `skills:` entry · a `{ file: }` project file · read) · an `agent:` `images.save` (write) | `permits.fs.read` / `permits.fs.write` (path globs) |
| `net` | `nika:fetch` · `nika:notify` (webhook) · any URL-reaching builtin · an `mcp:` call to a remote MCP server ([02 §Remote MCP servers](./02-verbs.md#remote-mcp-servers-normative)) | `permits.net.http` (host allowlist · SSRF floor beneath) |
| `exec` | the `exec:` verb | `permits.exec` (`false` · `true` · program allowlist) |
| `tools` | the `invoke:` verb surface · an `agent:` `images.draw` (`nika:image_generate`) | `permits.tools` (id globs) |
| `env` | the names a child process inherits — composed, never inherited (see [01 §permits](./01-envelope.md#permits--optional--the-declared-capability-boundary)) | `permits.env` (exact names · **never inferred**: a subprocess's environment reads are opaque) |

> **Why this table said `four` until 2026-08-11 (D-2026-08-11-N22).** `permits.env`
> has shipped in the envelope since the block existed, `NIKA-AUTH-007` counts its
> entries among the bounds (NEP-0005), and [02 §exec](./02-verbs.md) reaches a
> child's environment *only through a declared `permits.env:` name*. The table
> that calls itself **one voice, never a parallel list** did not know the key —
> so the spec carried exactly the parallel list it forbids. Admitting `env` is
> **not adding a category, it is documenting one that ships**: a category with no
> key would change the language; a key with no category made four downstream
> surfaces (inference · certificate · the `<effect-class>` vocabulary · `NIKA-SEC-004`)
> unable to name it.

Two derived facts the engine computes and no author writes:

- **A task's required effects** — from its verb and its arguments (the
  builtin classification table is normative for the stdlib: each
  catalog entry declares which category it carries, and
  [§The values check can judge](#the-values-check-can-judge-normative)
  names the argument that holds the file target of each builtin that has
  one). An `infer:`
  requires exactly the files it reads: each
  `vision:` file and each `{ file: }` project file is an `fs` read
  ([02 §Vision inputs](./02-verbs.md#vision-inputs--vision-normative) ·
  [02 §Project files](./02-verbs.md#project-files---file--normative)). With
  neither it is **pure compute**: zero required effects (provider egress,
  a `vision:` URL the provider fetches included, is governed by the secrets
  flow rules, not by a capability category: a secret in any `vision:` entry
  is the `infer` sink's, `NIKA-SEC-006` unless sanctioned). An `agent:`
  task's `vision:` files are `fs` reads the same way
  ([02 §Reference images](./02-verbs.md#reference-images--vision-normative)):
  each is judged by `permits.fs.read` before it is opened, and at run each
  read's decision writes one `permit_checked` frame
  ([17](./17-trace.md#the-permit-witness-normative--required--nep-0007)); a
  secret in one of its entries is the `agent` sink's. The images an
  `agent:` task's `images:` takes from its seat's session folder
  ([02 §Harness images](./02-verbs.md#harness-images--images-normative))
  are the session's output, not a read of the task: no `fs.read` grant
  admits or refuses them, the read writes no `permit_checked` frame, and
  only their `save:` is an effect, an `fs` write. The read's confinement is
  its boundary: a session id of one plain path component, no symbolic link
  followed, no subfolder entered, no file whose link count is not 1, and
  only the files new to the turn. An image the engine draws for an
  `agent:` task's session (`images.draw` ·
  [02 §Harness images](./02-verbs.md#harness-images--images-normative)) is
  a call of `nika:image_generate`, a `tools` effect that `permits.tools`
  admits by that id; each reference a call names is an `fs` read, judged
  by `permits.fs.read` before it is opened, with one `permit_checked`
  frame per judged read, and a drawn image is written only by a `save:`,
  an `fs` write. An `mcp:` call to a remote MCP server
  ([02 §Remote MCP servers](./02-verbs.md#remote-mcp-servers-normative))
  requires a `net` effect on the host of the URL the engine's MCP server
  registry names for it, as a `nika:fetch` to that host does: an
  `invoke:` of one of its tools requires it, and so does an `agent:`
  whose whitelist may admit one, read with the
  [02](./02-verbs.md#tool-whitelist--glob-semantics) matcher.
  `nika check --infer-permits` prints it.
- **The workflow's needed boundary** — the union of its tasks' required
  effects, as a `permits:` block (`nika check --infer-permits` prints
  it; the round-trip law holds: the inferred block re-checks clean).

**Required ⊆ permitted is judged twice** (per 01 §permits): statically
at `nika check` (an escape = refusal before any token) and at run time
(`NIKA-SEC-004` — the dynamic cases a static check cannot see).

**Removal is a write.** `nika:remove_file` carries the `fs` write effect on
its exact `path:` and nothing else: it needs `permits.fs.write` for that
path and the tool grant, never `permits.fs.read`, and it rides every law
a write rides — the taint re-gate, the affirmative-consent law, the
composition containment, the lethal-trifecta egress leg. Its path is judged
against `permits.fs.write` at check or at run as
[§The values check can judge](#the-values-check-can-judge-normative) states.

**Same-path mutations.** `nika:write`, `nika:edit` and `nika:remove_file`
mutate their path, and an `agent:` task's `images: { save: }` mutates every
path the save names: the path and its `-2`, `-3` and `-4` siblings
([02 §Harness images](./02-verbs.md#harness-images--images-normative)). Two
such tasks on one known target MUST be ordered by a precedence path
(`with:` · a `group` fold · `after:` other than `unwind`), and a `for_each`
task MUST NOT fan onto one known target; otherwise the check refuses
`NIKA-SEC-012`. A target is known in two forms. A literal path is keyed by
its lexical normal form. A whole bare `const`/`inputs` reference whose
declaration gives a string — a constant's string value or an input's string
default — is keyed by that string's lexical normal form too, so it collides
with an equal literal or with a different binding that resolves to it. A
reference with no resolvable string keeps the identity of its own immutable
binding, distinct from every file name and equal only to another reference
to that binding (resolution and declaration rules still judge the reference
itself). Every other expression form is unknown and never compared. A save
whose path is known keys that path and its three siblings, so it collides
with a mutation of any of the four; a save through a reference with no
resolvable string keys that binding once. This key is not the write fit,
which [§The values check can judge](#the-values-check-can-judge-normative)
defines. Ordered mutations of one path are permitted — there is no
one-writer rule — and graph order is a scheduling fact, never a proof of
the filesystem state that results.

### The values check can judge (normative)

`nika check` judges an fs path against the declared boundary before any
token in exactly these three forms, and in no other: outside a declared
`permits:` block's grant such a path is `NIKA-SEC-004`, and under an absent
block its effect is `NIKA-AUTH-006`.

- **a literal** string, with no `${{` in it;
- **a whole bare `${{ const.<name> }}`** whose declared value is a string: a
  constant is never caller-supplied
  ([01 §const](./01-envelope.md#const--optional--named-constants)), so its
  value at check is its value at run. One argument is the exception:
  `nika:decide`'s `bundle` is judged at check only as a literal, and a
  `bundle` of any other form, a whole const included, is judged at run;
- **the whole bare `${{ item }}`**, as a target argument the table below
  names, in a `for_each` task whose collection is known before the run. The
  string holds the island and nothing else. The collection is known when its
  `items:` is a literal list each of whose elements is a value of the first
  two forms, or a whole bare `${{ const.<name> }}` whose declared value is an
  array of strings, none of them containing `${{`. Each element is judged as
  a literal in that argument is. A `when:` cannot read `item`
  ([03 §when](./03-dag.md#when--optional--local-business-condition--evaluated-post-gate)),
  so no condition chooses among the elements: whenever the task runs, its
  paths are those elements, the premise a literal path is judged on.

Each builtin whose effect is a file names that file, its target, in one
argument. The third form applies to every row below but `nika:decide`, and
to no other argument:

| Builtin | Target argument | Judged as |
|---|---|---|
| `nika:read` · `nika:grep` | `path` | a read |
| `nika:glob` | the folder its `pattern` walks: the pattern cut at the last `/` before its first `*`, `?` or `[` (`./src/**/*.rs` walks `./src`). When no `/` comes before that first wildcard, the folder is `.` (`*.md` walks `.`); when only the leading `/` of an absolute pattern does, it is `/` | a read |
| `nika:write` · `nika:remove_file` | `path` | a write |
| `nika:edit` | `path` | a read and a write |
| `nika:chart` · `nika:image_fx` · `nika:image_compose` | `out` | a write |
| `nika:image_generate` · `nika:tts_generate` | `output_dir` | a write |
| `nika:decide` | `bundle`, when it is a literal string | a read |

`nika:chart` with the literal `compile_to: vega_lite` writes a second file:
the `.vl.json` beside its `out`, which is the `out` path with every trailing
`.svg` removed and `.vl.json` added. That file rides `permits.fs.write`
exactly as `out` does. Check judges it in the forms this section names:
beside a literal `out`, beside an `out` that is one whole bare const, and
beside each element of a known collection. The run judges it on its
resolved path before the file is written, whatever form `out` takes.

The verdict on a known element is the verdict on a literal, whatever the run
would make of it. A task that recovers a failed iteration (`on_error:`) or
runs behind a `when:` is refused at check when one element lies outside the
grant, as the same task naming that file as a literal is.

Check leaves `${{ item }}` to the run in these other places a file is named:
a file a media tool reads (`nika:image_fx`'s `input`, an element of
`nika:image_compose`'s `inputs`, `nika:chart`'s `data.path`,
`nika:image_generate`'s `image`, `images` and `mask`), the `path` of a
`nika:fetch` `multipart` part, `nika:decide`'s `bundle`, a `vision:` file and
an `images.save` path.

An `inputs.*` reference is none of the three forms, even with a default: a
caller can replace the value, so it is the taint re-gate's ground
([§The permit-parameterization taint](#the-permit-parameterization-taint-normative)),
and a collection read from one is not known. A collection longer than the
task's `for_each.max_items:` is left to the run, which refuses it before its
first item
([03 §for_each.max_items](./03-dag.md#for_eachmax_items--optional--refuse-a-longer-collection);
a literal one is refused at parse). Every other form is judged at run on its
resolved value, in the lexical canonical form every fs effect is matched in
(`.` and `..` resolved, separators collapsed), before the file is opened: an
escape fails the task `NIKA-SEC-004`. That includes a collection with one
element of another form, `${{ item.<field> }}`, text around `${{ item }}` (a
line break after it, as a YAML `|` block leaves, included), and a `with:`
binding that carries the item. `nika check --infer-permits` treats each
judged element as it treats a literal path, the chart's second file beside
each `out` included, so the round-trip law holds.

The key of the same-path law above keeps its two forms, and `${{ item }}`
stays a form it never compares: the fit asks of each path alone whether the
grant holds it, which a known element answers as a literal does, while the
key compares paths in pairs across tasks and iterations, a comparison this
section does not extend.

## The unconditional laws · *normative · the `policy:` block is dead*

`permits:` bounds capability; nothing bounded **order and shape** — «
no shell after an untrusted fetch », « a human signs before anything
irreversible ». A `policy:` block used to name those laws next to the
workflow. **It is dead (2026-08-12), and the reason is the shape of the
enforcement, not the shape of the syntax.**

### Why a declared law was not a law

Measured on the corpus before the ruling ·

- **Zero usage in real work.** The 12 `policy:` blocks in the corpus were
  all exactly `policy:` + `endorsement: solo`. Six of the seven families
  had fan-out **zero**.
- **The soft families were never recorded.** `prefer:` and `optimize:`
  claimed to be « parsed and recorded »; `check --json` came back
  **byte-identical at the sha256** with opposite values in them. Nothing
  read them.
- **`limits.max_tasks` asserted a bound on a literal in the same file.**
  A number checking a number it can see.
- **And the whole block was FAIL-OPEN.** A human gate with **no**
  `policy:` block passed. The **same** gate carrying an unrelated clause
  refused. Corpus tally: **26 gates spared, 8 punished** — and the 8 were
  the ones that had declared something else entirely. A law that binds
  only the file that opts into it binds nothing.

The two codes that served the block are **retired**, and the whole
`NIKA-POLICY` namespace with them. No retired code is ever reused.

### What survived, and where it went

Two of the families read the **transitive graph** — they say something a
reader cannot see by looking at one task — so they did not die with the
key. They moved to the shelf where the lethal-trifecta law and the
affirmative-consent law already live: **laws that fire with no
declaration at all.**

**`forbid.exec_after` became the order law, unconditional.** No `exec:`
task may sit transitively downstream of a net-effecting task
(`nika:fetch` · `nika:notify`) over the derived graph (`with:` data edges
∪ `after:` control edges). Content the workflow did not author must not
reach a shell. Fixed at `[net]`, the one parameterization it was ever
declared with. The diagnostic names the **path**, which is the witness
(`fetch_page → act`). Its code is in [05](./05-errors.md).

`nika:notify` is net-effecting on the webhook channel: with no `channel:`
(the default), with the literal `channel: webhook`, and with a `channel:`
that is not a literal (a string that holds `${{ }}` anywhere, or a value
that is not a string). The run picks such a channel and may pick the
webhook, so the law counts it as the webhook (fail-closed). A literal
other channel is no source for this law. Conformance:
`core/order/005-templated-notify-channel-before-exec-violation` (refused).

**Agents, MCP tools and child calls take part as the tasks they stand
for.** An invoked `mcp:` tool is a net-effecting task: its effects are its
server's, so it is read fail-closed, as everywhere else. An `agent:` whose
whitelist admits `nika:fetch` or `nika:notify`, or may admit an `mcp:`
tool, is a net-effecting task: its loop may reach the network, and its
answer carries what it read. The whitelist is read with the matcher of
[02 §Tool whitelist](./02-verbs.md#tool-whitelist--glob-semantics), the
one the agent's calls are admitted through at run: a `*` anywhere in a
name, `**` across separators, the last matching rule deciding, so
`["nika:*", "!nika:fetch", "!nika:notify"]` reaches no network. A child
`workflow:` call stands for its closure, whose contract is derived from
its body ([14](./14-composition.md)): the call is a net-effecting task
when its derived effect boundary holds network (a net-effecting task
anywhere in the closure), and it is a shell when the closure holds an
`exec:`. A call whose closure breaks the law by itself is refused at the
call, which is then both ends of the route. A check that reads no child
file judges the call by its own bytes and sees neither.

A child the check **cannot resolve** may do anything, so it counts as both
ends (fail-closed). That is exactly one of:

1. its target is not a static path to a program file: a `${{ }}`
   template, a `registry:` reference, an absolute path or one holding `\`,
   or a name that is not a `*.nika` program ([01 §File
   naming](./01-envelope.md#file-naming-normative));
2. the file cannot be read, or does not load as YAML;
3. its own check refuses it at the Core layers, the schema and the
   cross-reference rules: a duplicate key, a key or value the schema does
   not admit, a reference to no task, or a dependency cycle (a task
   `after:` itself included, `NIKA-DAG-001`);
4. it closes a cycle in the call graph ([14](./14-composition.md) law 7);
5. it would be the 65th distinct child file the walk reads (an acyclicity
   the check cannot verify is refused, law 7).

Conformance: `core/order/003-agent-fetch-before-exec-violation`,
`core/order/004-mcp-tool-before-exec-violation`,
`deep/composition/018-net-before-child-exec-refused`,
`deep/composition/019-mcp-child-before-exec-refused` and
`deep/composition/020-child-whose-graph-does-not-analyse-refused`
(refused).

Whether an `agent:` that a harness seat serves, which can run commands,
is a shell for this law is **owed** a ruling and is not guessed here.

> **The trifecta does NOT subsume it, and this was measured.** The
> trifecta needs leg ① — a non-empty `permits.fs.read`. A file that
> fetches and then shells, with no private read declared, reads **GREEN**
> under the trifecta and **RED** under this law. That file is the
> conformance fixture `core/order/001-net-before-exec-violation`.
>
> **Cost, measured BEFORE the ruling** · 194 `exec:` tasks across the
> shipped corpus, **1** refused — and that one
> (`conformance/envelope/secrets-two-sinks-one-sanctioned`) is already a
> declared `check-reject`. Zero green files paid for it.

**`require.human_gate_before` did NOT make the same move, and the residue
is owed rather than guessed.** Its unconditional substance — *a human
gate must dominate every route by which untrusted content reaches an
egress* — is what the trifecta law and the affirmative-consent law
already carry, with no declaration. What is **not** covered is the
narrower claim *a human gate before `exec:`, absent any private read*.
Turning that into an unconditional law at its one declared
parameterization `[exec]` would refuse **187 of the 194** `exec:` tasks in
the corpus: that is not a law, it is a ban on `exec:`. The
parameterization a real unconditional gate rule would need has **no
empirical signal** — no corpus file ever declared the family — so it is
named here as **OWED**, and left undecided rather than invented.

**`allow.providers` and `limits.max_tasks` are simply gone.** Neither
reads the graph; both were a declared preference the file could have
enforced by being written differently. A provider allowlist is a
deployment concern, not a property of the workflow text.

### The two judges that remain

`permits:` and the unconditional laws are orthogonal judges over one
body: permits answers *may this task touch X at all*, the unconditional
laws answer *may it do so here, in this order, unattended*. A body must
satisfy **both**, and **neither is opt-in**.

**The approval is a bounded ticket (normative · NEP-0013)** · the
consent a pause collects is not a bare answer: it is a **ticket**
· (1) **content-bound** — the ticket binds the hash of the canonical
rendering of what is shown (the message · the gated action's identity ·
the effect classes in play · never an LLM summary); an answer whose
resolved content hash differs halts (`approval.content_mismatch` at the
receipt) · (2) **scoped and TTL'd** — this run × this step × this
content hash, with a bounded TTL; an expired ticket re-prompts, a
cross-run replay is refused, and a decided ticket is **single-use for
the run**: a change of the operator's home directory or of the
project's location creates no new authority to reuse a consumed
decision. Before a gated effect the engine MUST establish the ticket's
binding to the resumed run and that its decision was not already
consumed; where it cannot, it MUST refuse the reuse, and proceeding
needs a fresh ticket and a new affirmative decision. A
chain-verification waiver and an unexpired TTL are never substitutes
for fresh consent; the one exception to fresh consent is **standing
consent**, below · (3) **rate-limited** — at most N=5
approvals per run; identical prompts dedup (the same content hash rides
one ticket, attested `dedup`); a heterogeneous batch is refused at
check (one prompt gates one action of one class); the N+1th prompt is a
typed HALT (`security_error`), never a queue · (4) **attested** — every
decision emits a hash-chained `approval_decided` event (ticket digest ·
shown hash · decision · source · remaining TTL · scope), and the digests rise to
the receipt · (5) **revocable before execution only** — never after:
the receipt shows what executed under which authority.

**Standing consent · the one exception to (2) (normative)** · a person
MAY let an affirmative decision **stand** for later runs of the
unchanged workflow: a **standing consent record**. An engine MAY offer
it; one that does MUST hold every clause below. Where a record applies
to a gate, the later run mints its own ticket, takes that ticket's
affirmative decision from the record, and does not re-prompt. A record
is not a ticket and replays none: every refusal of (2) stands, a
record never supplies the new decision such a refusal demands, and
where no record applies (2) reads as if this paragraph were absent.
A record applies only to a confirm-mode gate (its answer is yes or no),
and only in the runs (k) names. Where the engine cannot establish a
clause for the run at hand, the record does not apply. A gate passed on
a record counts as one of the N approvals of (3)
· (a) **a separate act of a person** — a record is created only by an
explicit act of a person, distinct from answering the gate: after an
affirmative answer the person is offered to keep it and says yes to
that as well, or the person grants it through a command dedicated to
it. An engine MUST NOT create a record by default, from a policy, from
a `default:` on the gate, or at the request of an agent. The decision a
record keeps MUST be an affirmative decision a person took at that
gate: never one taken from a record (source `standing`), from a
`default:`, nor from an answer an agent supplied. The yes to the record
itself MUST be typed after the offer appeared, never taken from input
typed before it. Before the person says yes to the record,
the engine MUST show a **card**: the step and what it showed, the
effect level (e), the expiry (d), the cost ceiling (f) and the list
(c) of what the record does not cover; where the level is *sends out*
or *launches programs*, a plain sentence that later runs will act
without anyone looking. Where (l) allows agents, the offer names two
ways to keep beside declining: for the runs the operator starts, or for
those and the runs an agent starts; otherwise it names the first alone.
Declining is the default: any input other than a choice the offer names
keeps nothing. The card MUST say that only a person
answers it. Text the workflow supplies (what the step showed, a message
it wrote, content it fetched) is shown on the card as data: its control
and invisible characters escaped, each of its lines set apart from the
card's own, terminal attributes reset before the card, and the card's
sentence about agents after all of it. The record names how the
person's yes was proved, a terminal being the one proof this chapter
defines, and a record that names no proof was proved at a terminal. An
engine that does not know the proof a record names does not apply that
record, and still reads the others, each under its own clauses. An
explicit refusal always wins over any record: the gate settles `false`
· (b) **one step, two hashes** — the record binds the step it was
granted at, the content hash that step's ticket binds (1), and a
**world hash** over the run's world: the workflow and every child
workflow it calls, at any depth, each by at least its semantic hash
([15](./15-proof.md)) — an engine MAY bind more (the source bytes),
never less · the skills it loads · its `permits:` block · the
resolved value of each input, a default included · the pin of each
MCP server it calls · the resolved model of each task, with the
endpoint it reaches (an overridden base address included) · an
inventory of every file its `permits.fs.read` can reach, its children's
included, with a checksum each, where a file added or removed is a
difference. The inventory holds nothing outside the project root, never
a symbolic link, a special file or a file reached through a linked folder,
never what a hidden folder holds (a folder below the project root whose
name starts with `.`) unless the read reach starts inside that folder (the
parts of the read entry before its first wildcard name that folder or a
path inside it),
and never the engine's own folders, the
project's `.nika/` and the operator's `~/.nika`, where the journal, its
sidecars and the records live, whatever the reach. A read the run makes
of a file the inventory does not hold never passes on the record: before
the gate the record does not apply, and after it the read is refused as
below. A child workflow resolved only while the run runs cannot
be bound: the record does not apply. Any difference in the step or in
either hash means the record does not apply and the gate re-prompts.
Once a gate has passed on a record, a file the run reads that the
inventory does not hold, or whose bytes differ from it, or that the
inventory holds and the run can no longer read, other than a path (c)
names, is refused and the run stops there, its unstarted tasks
`cancelled` · `world_changed` ([13](./13-outcomes.md)): a difference
found after the gate never re-prompts. A record that admits agents (l)
also binds a keyed digest of each environment value the run can read
or pass on: a secret read from the environment, a connection's
credential, a model provider's key, each name `permits.env` grants,
and the operator's home folder. The digests are taken in the granting person's
own process. A difference means the record does not apply. The program
search path is not bound, and the card says so
· (c) **what it cannot bind, said in the record** — content fetched
from the network · what an MCP tool returns · the programs an `exec:`
task launches · environment values · secret values, wherever the
engine reads them from, other than those whose digest (b) binds for a
record that admits agents. The files the granting run itself wrote (the
workflow's own state), named in the record by path, are left out of the
inventory, with each folder that holds one, and join that list; no other
file does. What (b) never inventories is left out too, but never joins
that list: a read of it ends the record's hold, as (b) says. The record
MUST
carry the list as **not covered**, and a reader of the record MUST be
able to see it
· (d) **expiring** — every record carries an expiry, 31 days by
default. At *writes outside the project* and above (e), the expiry
MUST NOT be removed and MUST NOT lie more than 31 days after the
grant, because neither what a later run sends, nor what a launched
program does, nor what it writes outside the project is bound by the
record. Below that level the person MAY remove it. An expired record
does not apply and the gate re-prompts
· (e) **`permits:` required** — a workflow with no `permits:` block
MUST NOT receive a record. The record names the **effect level** it
lets through, one of five in ascending order: *reads only* · *writes
inside the project* · *writes outside the project* · *sends out* ·
*launches programs*. The level is computed from the `permits:` block
and the tasks it governs, and the record MUST state the highest one
they reach, never a lower one: *launches programs* for any `exec:`
grant and any `agent:` task on a seat (an application that brings tools of its own);
*sends out* for any network grant, any `mcp:` tool grant (a glob
included, because the record cannot bound what a tool server does with
what it receives), a `tools:` entry `*`, and any built-in tool that
sends (a fetch, a notification, a model or media call that leaves the
machine); *writes outside the project* for a `permits.fs.write` glob
that can match a path outside the project root, read lexically against
the project root the workflow resolves against, as the path laws do
([02](./02-verbs.md) · an absolute or `~` form, or a leading `..` once
`.` and `..` are resolved); *writes inside the project* for any other
write grant; *reads only* otherwise. The record states its cost
ceiling (f) beside the level. A record never widens `permits:`
· (f) **a cost ceiling per run** — the record carries a cost ceiling,
and every run it lets through is capped at it (the run's cost cap ·
[13](./13-outcomes.md) · cause `budget`); it never raises a cap the
run was given. The ceiling is finite: a grant with none is refused.
Where records apply to several gates of one run, the lowest of their
ceilings caps the run, from its start. The ceiling is per run, never
cumulative across runs
· (g) **this operator, this project** — the record binds the operator
who granted it and the project it was granted in. It is kept twice,
one copy with the project and one by the operator, and it applies only
where the two agree in every field. The count of (l), which only the
operator's copy holds, is not such a field. A copy of the project
carries no authority
· (h) **trifecta gates** — a gate the lethal-trifecta law requires
([§The credited gate](#the-credited-gate-normative)) MAY receive a
record under (a) to (g). The expiry stays wherever (d) keeps it, and
the card of (a) carries its plain sentence
· (i) **attested** — two event kinds are the attestation of a gate
passed on a record: the `approval_decided` of the ticket the run
minted (4), its decision's source named `standing`, and beside it a
hash-chained `consent_reused` event of its own (the record's digest ·
the shown hash · the world hash · the record's remaining time · the
effect level · who started the run (k) · for a record that admits
agents, the runs counted and its number N (l)). No attestation shows
the reuse as a fresh decision.
The receipt says that nobody was asked at that gate and names the
record's digest and its remaining time, and, where an agent started the
run, says so, so a reader tells a reused decision from a fresh one
· (j) **revocable** — at any time; never retroactive: a revocation
rewrites no receipt. It holds from the next gate that would read the
record, in a run already started included; a decision already taken
in that run stands, and the effects it already let through are not
undone. The operator's copy carries the revocation and the count of
(l): restoring the project's copy restores neither
· (k) **where it applies** — only in a fresh run started directly on
the operator's machine: a command run the operator starts, a beat the
operator armed, fired by its schedule, or, where the record admits
agents (l), a command run an agent starts. Never in a resumed run or
any leg of one, whose earlier legs read what the record's world no
longer holds, nor in a beat fired on request at a slot the requester
chose, nor in a run started on someone else's request: a service
request, a tool call over MCP, a session or agent loop the engine runs,
an application on a seat a run drives, a try-out run. The engine reads
who started a run from the declarations agent hosts make in the run's
environment, the seat's declaration first, and publishes the names of
the declarations it reads: *a beat* where a beat the operator armed
fires by its schedule and no host declares itself; *the operator* for
any other run where no host declares itself; *an agent* where an agent
host does; *neither* for an application on a seat a run drives,
whatever host it also declares, and for a run that declares continuous
integration unless the host that declares itself is known to declare
that in every command it runs. A record never applies to a run read as
neither. The engine never takes a host's declaration from values it
loads itself into a run's environment: a run whose environment file
sets or clears one is refused before it starts, whether or not a record
could apply
· (l) **agents** — a record admits agents only where the person chose
it at the offer (a), never by default. It then carries a number N of
runs, from 1 to 100, 20 by default, and lets through at most N counted
runs in any 24 hours. Every run that passes on it counts, whoever
started it, except a beat (k), which its own schedule and ceiling
bound. A run counts once per record, at the first gate that would pass
on it, and the count is written in the operator's copy (g) before the
gate passes: a run that fails or stops afterwards stays counted. A
later gate of a run already counted on that record passes on it without
a new count, even where the count has since reached N. A gate that
re-prompts counts nothing, whatever the answer, and a resumed leg never
reaches the count (k). A run leaves the count 24 hours after it entered
it, and nothing else resets the count but a new record. Where the count
is at N, a gate of a run not yet counted, other than a beat's,
re-prompts and says so. Two runs judged at once never
both take the last place: the engine reads, judges and writes the count
under one lock, and where the lock or the write fails the gate
re-prompts. The card of (a) says that agents may start the workflow
without anyone looking, the number N, the cost ceiling of each run,
that past N every run the operator or an agent starts asks again, and
that the engine cannot check whether a person or the agent answers that
question. Agents are offered only where every secret the workflow, or a
child it calls, declares and every connection credential the run binds
comes from the
environment, whose values the digest of (b) binds, and never for a
workflow with any task that runs on a seat, its children's included. A
record that admits agents does not apply to a run that fails either
condition, judged on the run at hand: on the route each task takes and on
the store the project file names for each connection the run binds. Nor
are agents offered for one that launches programs unless the engine
confines every program it launches to the folders the workflow declares,
which it checks again at
each run (where it cannot, the record does not apply to a run an agent
starts), nor where a file the granting run wrote lies inside the read
reach or, for a workflow that launches programs, wherever that run
wrote. For a workflow that launches programs or calls an MCP server
running on the operator's machine, the card says that what those
programs and servers do, like the content the run fetches, may change
between runs. A record that does not admit agents never lets through a
run an agent starts. Adding agents or changing N is a new record.

**What standing consent does not claim** · it does not prove that the
party who granted a record was a person rather than a process acting
as the same operating-system user. It does not judge the content (c)
names: a later run acts on what it fetches, on what a tool returns, on
what a program does, on what the environment holds and on the state
it rewrote, with nobody looking. Its two copies (g) protect against a
copied or restored project only: a process running as the same user
can write both, raise an expiry or a ceiling, erase a revocation, or
reset the count of (l). Who started a run (k) is read from what an
agent host declares; the engine does not prove it. An agent that drives
a terminal and declares nothing is read as the operator, and at the
offer (a) as a person. Past N runs (l), the gate asks again, and an
answer supplied when a run is started or resumed is taken as given: the
engine does not prove that a person gave it.

**Reference-engine storage note (nonnormative)** · the reference engine
records approval claims in an operator store and in a store bound to the
run's project (`<project>/.nika/approval-claims`); those locations are
implementation details, not the law above. Historical traces and resumes
that waive chain verification (`--resume-unverified`) need separate
qualification of their lineage and replay protection: their TTL alone
does not establish single-use authority. Standing consent is specified
ahead of the reference engine; where an engine keeps the two copies of
a record is an implementation detail in the same way.

## The affirmative-consent law · *normative · NEP-0020*

A REFUSED confirm-mode `nika:prompt` settles the task **success with
value `false`** — the Deny lives in the approval attestation
(NEP-0013), never in the task status. So a gate that nothing consumes
is a rubber stamp: a bare `after: { ask: success }` edge admits the
refusal, a `when:` that never reads the answer lets it through, and a
`when:` provably true on `false`
(`with.go == true || with.go == false`) blocks nothing. The law: for
every confirm-mode gate (`mode:` absent or the literal `confirm`) and
every egress-capable task (`exec:` · a net or fs-**write** builtin ·
`mcp:*` · an `agent:` whose whitelist admits an egress tool), judged on
the derived graph, **every route from the gate to the task must be
closed** — by an affirmative gate, by `when: false`, or by a closer
confirm gate (the nearest gate owns its closure). **`false` triggers
exactly zero effects.**

**The affirmative gate (normative · the decidable fragment).** A `when:`
is affirmative when it evaluates to FALSE under the **refusal
substitution**: `tasks.<gate>.output` → `false` · `tasks.<gate>.status`
→ `"success"` (a refusal settles success — a status read is NOT
consent, and it is decidable exactly), the exact single-island `with:`
binding carrying its target's value, Kleene-3 over the fragment
(boolean literals · `==`/`!=`/`in` on resolved literals · `!`/`&&`/`||`
/ternary). Three verdicts, three fates —

- **FALSE** — the route is closed (the human-gated-ship pattern:
  `with: { go: "${{ tasks.ask.output }}" }` + `when: ${{ with.go == true }}`).
- **TRUE** — the gate is PROVEN open under the refusal; the route stands.
- **Unknown** — the gate cannot be decided statically (a nested template
  binding · an expression beyond the fragment): the defect is unproven,
  and an unproven defect is the advisory hint's ground, **never** a
  refusal (sound — no false red).

A violation is **`NIKA-SEC-014`** (`security_error` · check-time ·
before any token) — the diagnostic names the gate AND the sink and
teaches the affirmative pattern. The law binds with **no declaration at
all** — it always did, which is why it survived the death of the declared
block untouched — and `mode: choice` is out of scope — its
answer is a string and the lane claims nothing there (silence, never
wrong).

## The credited gate (normative)

The lethal-trifecta law (`NIKA-SEC-009`, [05](./05-errors.md)) is cleared
only by a human gate that dominates every route from the untrusted content
to an egress-capable task. A gate is a blocking `invoke: { tool:
"nika:prompt" }` with no `default:`. Whether it counts in front of a given
egress task depends on what its answer can be:

- **A `confirm` gate** (`mode:` absent or the literal `confirm`) counts by
  its position: it answers a typed yes or no, and the affirmative-consent
  law above makes the task behind it test the yes.
- **A `choice` or `input` gate** answers with text, not a yes. It counts in
  front of an egress task only where that task tests the answer: its own
  `when:` reads an exact `with:` binding of the gate's output, or of a
  field of it, and some listed choice substituted as the answer does not
  prove the guard true (with no literal `choices:` list, the read counts
  unless the guard holds whatever is bound or only compares the binding to
  `null`); or its `when:` reads the output of a `nika:jq` task whose own
  `with:` binds the gate's output, directly or through further such tasks,
  under the same exclusions.
  For an `input` gate it also counts in front of a `nika:` tool call that
  sends only the typed answer, every value it reads being that answer, a
  constant or a secret. A `mode:` that names no literal mode is read as a
  `choice`.
- **A gate of any mode with `on_error:` or `for_each:`** counts in front of
  no egress task: its value can come from a recovery or a list of answers,
  not from one person's answer.

An egress task that only waits on an uncredited gate (`after:` alone, or a
`when:` that never reads the answer) runs whatever the answer, the
declining one included, so the trifecta is refused as if no gate stood
there. The diagnostic names the gate and the task and gives both repairs:
test the answer in `when:`, or make the gate `mode: confirm`. Credit is per
egress task. What a `nika:jq` program computes from the answer is not
judged; the check reads the program as text and never runs it. Conformance:
`envelope/trifecta-choice-gate-untested` (refused) and
`envelope/trifecta-choice-gate-tested` (clean).

An `agent:` whose own whitelist admits ingress, a private read and egress
is its own source and its own sink ([05](./05-errors.md) `NIKA-SEC-009`),
so no task upstream needs to feed it: the gate that clears it stands
upstream of the agent, and the agent tests its answer (`with: { go:
"${{ tasks.ask.output }}" }` + `when: ${{ with.go == true }}`). Conformance:
`core/authority/057-agent-holding-the-three-legs-refused` (refused),
`core/authority/058-agent-holding-the-three-legs-gated-passes` (clean) and
`core/authority/059-agent-holding-the-three-legs-choice-gate-untested-refused`
(refused: a `choice` gate the agent only waits on is credited nowhere).
Its whitelist is read with the [02](./02-verbs.md#tool-whitelist--glob-semantics)
matcher, as the order law reads it. A `source: file` entry of its `vision:`
([02 §Reference images](./02-verbs.md#reference-images--vision-normative)),
whatever its path form, is a private read of the agent's own, as a read tool
in that whitelist is, because the engine puts the file's bytes in the
agent's context before its first prompt: an agent whose whitelist admits
ingress and egress and that holds one holds the three legs by itself, and
the same credited gate clears it
(`core/authority/065-agent-vision-file-with-fetch-refused` and
`core/authority/067-agent-vision-rendered-path-with-fetch-refused` refused,
`core/authority/066-agent-vision-file-with-fetch-gated-passes` clean). The
tools an application on a seat brings of its own (a shell, a web search)
are outside this reading of `tools:`: the ruling on them is still owed, as
it is for the order law above.

Credit is judged on the file, at check time. A standing consent record
([§The two judges that remain](#the-two-judges-that-remain)) changes
none of it: the record decides only whether a credited gate re-prompts
in a later run.

## Secret flow refusals carry their codes (normative)

The flow rules themselves live in
[01 §egress](./01-envelope.md#egress--optional--sanctioned-destinations-declassification)
and are unchanged. This chapter names their wire codes — the two
refusal classes were report-only until W4:

| Code | Class | Witness (in the diagnostic) |
|---|---|---|
| `NIKA-SEC-006` | a `secrets.<name>` value reaches an **unsanctioned sink** (an `exec:` argument · an `invoke:` payload · an `infer:`/`agent:` prompt · an `infer:` `vision:` entry) · or a **route field**, which no `egress:` rule clears (a task's `model:` · an `exec:` `cwd:` · an `agent:` `images.save:` · a media builtin's `args.model` · a builtin's file-path argument · [01 §egress](./01-envelope.md#egress--optional--sanctioned-destinations-declassification)) | the **taint path**, source-first (`secrets.api_key → with.tok → tasks.call.output → exec`) + the exact `egress: [{ to: "<sink>" }]` clause that would sanction a send, or the route field it reached · when the secret rode a `nika:fetch` header and a project [connection](./01-envelope.md#the-projects-connections--connections-normative)'s origin matches the fetch's literal host, the fix names `connection:` with `path:` first (and the `permits.net.http` entry equal to its host when the workflow lacks one), the `egress:` clause second; when none matches, it names declaring a connection for that host first |
| `NIKA-SEC-007` | a tainted value reaches the **workflow boundary** (`outputs:` — where a result leaves the run) | the taint path into the `outputs:` entry |

Both are `security_error`, check-time, blocking. The taint path is not
decoration: it is the **minimal witness** that lets an author decide
sanction-or-fix without re-deriving the flow by eye. The secret's
*value* never appears in any diagnostic.

## Connections carry private data (normative)

A `nika:fetch` that names a project
[connection](./01-envelope.md#the-projects-connections--connections-normative) sends a credential
the workflow never holds. The rules below bind it, all judged by `nika check` and again by the run.

**The binding is declared in the workflow.** A connection fetch or a call to a remote MCP
server bound to a connection
([02 §Remote MCP servers](./02-verbs.md#remote-mcp-servers-normative)) requires a declared
`permits.net.http` with an entry **equal** to the connection's base host, both read by the WHATWG
host parser the transport connects with (lowercase, IDNA to punycode, no trailing dot), or check
refuses with `NIKA-AUTH-012`. The bare `*` entry does not count, since it would let any base host
through, and a subdomain glob is already refused by `NIKA-AUTH-010`; with no `permits:` block at
all, `NIKA-AUTH-006` refuses first. The workflow itself names where the key goes. Check reports each binding
the workflow uses, with the credential's store and the project file that declares it, for
example `secret api (env API_TOKEN, ./nika.yaml) → https://api.example.com (X-Api-Token)`.

**A child binds no connection.** Only the root workflow binds one. A child workflow
([14](./14-composition.md#the-form-normative)) that makes a connection fetch, or calls a remote
MCP server bound to a connection, is refused at check with `NIKA-AUTH-012` whatever its own
`permits:`, and the run refuses it at admission, before any task runs. The finding sits at the
child and names the connection, and the server for an MCP call. A child that needs what an
account returns receives it from its parent as an argument: the parent passes a task's output
in the call's `args:`, which fill the child's `inputs:`
([14 law 2](./14-composition.md#the-ten-laws-normative--g22--constitution-103)).

**What the key unlocks is private.** A connection fetch arms the lethal trifecta's
private-data leg, beside `permits.fs.read`: the data an account, a mailbox or a tracker returns
is private even though the key never enters the flow. It is also untrusted ingress, like every
`nika:fetch`, and a connection forces a non-empty `permits.net.http`, which is external egress.
So a task able to send out that the response reaches needs a human gate (`NIKA-SEC-009`), a
second fetch on the same connection included: one API can move private data into a public
place. The project's operator disarms the private leg, and only that leg, with
`reads_private: false` on a connection whose API serves public data.

**A remote MCP server's call holds the same legs.** A call to a remote MCP server
([02 §Remote MCP servers](./02-verbs.md#remote-mcp-servers-normative)) is untrusted ingress and
external egress, whatever role the operator declared for the tool when approving it: its result
comes from the network, and its arguments leave the machine. On a server bound to a connection,
a tool whose approval declares no role also counts on the private-data leg, as a connection
fetch does, unless the connection says `reads_private: false`. This default fails safe: a role
the operator declares for the tool
([02 §MCP approval and pins](./02-verbs.md#mcp-approval-and-pins-normative)) decides that leg
instead, so declaring it is how the operator narrows the leg.

**The workflow never reaches the store.** The credential is the operator's: no workflow of the
project reaches it through its own authority, whether it binds the connection or not, and a
child workflow is judged against its root project's connections. Check refuses with
`NIKA-AUTH-012`:

- a `secrets:` entry whose `source` and `key` name the store of any of the project's
  connections;
- a `permits.env` name equal to a connection's `env` key, in the root workflow and in its
  children: the passthrough would hand the credential to a child process;
- a `permits.fs.read` or `permits.fs.write` grant that covers a connection's `file` credential
  (a write would swap the operator's credential for the author's);
- a task that starts a stdio MCP server (an `invoke:` of `mcp:<server>/<tool>`, or an `agent:`
  whose tool whitelist, read with the [02](./02-verbs.md#tool-whitelist--glob-semantics)
  matcher, may admit an `mcp:` tool, `**` included) while the project declares a `file`
  credential, bound by the workflow or not: a stdio MCP server runs in a jail that binds the
  whole project folder, read and write, and a `file` credential always sits in that folder. The
  finding sits at the task, and its fix names `source: env`;
- while a connection reads its credential from the environment, an `exec:` whose jail prefix
  is `/proc`, an ancestor of `/proc` or a folder under it: the jail would bind the process
  environments.

Check judges a relative path from the project file's directory and a `~/` or `$HOME/` grant
with the operator's home directory. It judges the credential file by its canonical path and by
that path's macOS alias without the `/private` prefix (`/private/tmp/…` is also `/tmp/…`). It
compares paths without regard to case, so on a case-sensitive filesystem it may refuse a grant
that names another file: the rule fails closed. A file read at compose time (a prompt, system
or schema `{ file: }`, a skill) is judged by **file identity**
(the canonical path and, where the system has one, the device and inode): a hard link or
another letter case that reaches a credential file is refused (`NIKA-AUTH-012`), and a
committed symbolic link is already refused by the path law (`NIKA-FILE-001`).

The run judges again by file identity, on every surface that runs or rehearses a workflow. It
withholds the **union** of the connection stores of every `nika.yaml` found walking up to the
filesystem root from each root the run uses: the workflow file's folder, and the folder its
builtins and `exec:` jail resolve paths against (the working directory, or the root a server
holds). Each root is walked at its absolute place and at its resolved (canonical) place. A
nested project file does not hide its parent's stores. Binding still follows the governing
project file only; withholding takes the union, so it fails closed. A project file met on the
way that exists but is not a regular file, holds more than 1 MiB, cannot be read or does not
parse refuses the run with `NIKA-AUTH-012`, naming the file. Two cases declare nothing instead:
an absent file, and a file this process may not read (an `exec:` sandbox over a nested run),
since the workflow's builtins cannot reach it either. With no `nika.yaml` on any of those
paths, nothing is withheld. A surface that rehearses a workflow in a
copy of its inputs never copies in a credential store, judged by path and by file identity, so
the store's text is never held in a receipt.

- A declared `file` secret that is a connection's credential file, whatever its spelling or
  working directory, refuses the run before any secret resolves. A declared `file` secret
  whose open still lands on a credential file refuses the run as well (`NIKA-AUTH-012`).
- Every read or write of a builtin that reaches that file fails with `NIKA-AUTH-012`, whatever
  `permits.fs` grants; a `vision:` file is read through `nika:read`, so the rule covers it.
  Once a builtin has opened a file, under a declared `permits.fs` boundary or under none, and
  once the secret resolver has opened a declared `file` secret, the identity read from the open
  handle is compared again, so a parent directory swapped between the judgment and the open
  reaches no credential file. A volume that reports inode 0 is compared by canonical path
  only.
- While a connection reads its credential from the environment, a process environment is
  refused the same way, as a `file` secret and as a read, at every path Linux serves it: any
  canonical path under `/proc/` whose last component is `environ` (`/proc/<pid>/environ`,
  `/proc/<pid>/task/<tid>/environ`, `/proc/thread-self/environ`). The open is judged too: any
  file a builtin read opens on procfs is refused, judged on the open handle's device against
  that of `/proc`, whatever name led there, and a declared `file` secret whose open lands on
  procfs refuses the run the same way. So a parent directory swapped between the judgment and
  the open reaches no process environment either.
- The run drops every withheld `env` key from an `exec:` command's passthrough. A stdio MCP
  server gets the runner's floor only, and a harness seat gets a fixed floor and its own
  passthrough list, with credential-shaped names refused; neither receives a `permits.env`
  name.
- An `exec:` whose OS jail would bind a credential file is refused before any spawn
  (`NIKA-AUTH-012`). The jail binds each fs grant's literal prefix; the run expands `~/`,
  resolves the prefix to its canonical path and compares it with the credential file in any
  letter case. While a connection reads the environment, an `exec:` whose jail prefix is
  `/proc`, an ancestor of it or a folder under it is refused the same way. This is a refusal
  before the spawn, not a deny of one path inside the sandbox.
- A run that would start a stdio MCP server while the project declares a `file` credential is
  refused at run start, before any server starts (`NIKA-AUTH-012`), for the reason check gives
  above. A remote MCP server
  ([02 §Remote MCP servers](./02-verbs.md#remote-mcp-servers-normative)) runs in no local jail
  with the project bound, so neither this rule nor the check rule above counts it. Check and run
  tell the two kinds apart from the engine's MCP server registry and fail closed: a named server
  counts unless the registry names it as a remote server, so an absent or unreadable registry
  counts it, and an `agent:` whose whitelist may admit an `mcp:` tool through a glob over the
  server name (`**`, `mcp:**`, `mcp:*/<tool>`) counts whatever the registry holds, since
  the glob names no server.
- A harness seat reads files on its own and the engine confines nothing there: a run that binds
  a connection whose credential is a `file` and seats an `agent:` on a harness is refused
  (`NIKA-AUTH-012`), even when the seat and that credential are unrelated. An `env` credential
  is not affected, since a seat starts with a cleared environment.

**What the store rule costs, and what it does not close.**

- A project with a `file` credential makes every broad grant that covers the credential's folder
  fail check with `NIKA-AUTH-012`, since a grant cannot exclude a path. The remedies are a
  narrower grant that leaves the credential's folder out, or a credential with `source: env`.
- One token cannot be both a connection's credential and an `env` passthrough or a declared
  secret: an operator who needs both uses two variables.
- A project with a `file` credential runs no stdio MCP server, bound connection or not. The
  remedy is a credential with `source: env`. An `agent:` whitelist with a glob over the server
  name (`**`, `mcp:*/<tool>`) is refused there whatever the registry holds; naming each remote
  server it needs (`mcp:<server>/*`) clears that refusal without changing the credential.
- While a connection reads the environment, every read of an `environ` path under `/proc/` is
  refused, whatever process it names, and no `exec:` jail may bind `/proc`, an ancestor of it
  (`/` included) or a folder under it.
- A nested project's workflow also withholds the stores of every project file above it, so a
  parent's credential stays out of reach even where the nested file binds nothing.
- A harness seat runs as the user, unconfined: it can read any file the user can, the
  credential file of a connection the run does not bind included, and the engine's environment
  through `/proc/<ppid>/environ` or `ps eww`. The seat rule narrows that exposure; it does not
  close it.

**The capture is not secret-tainted.** The credential has no flow edge, so a connection fetch
raises neither `NIKA-SEC-006` nor `NIKA-SEC-007` for it; the private-data leg carries what a
taint would have protected. A `secrets.<name>` an author writes into the same fetch's
`headers:` keeps every rule of
[01 §egress](./01-envelope.md#egress--optional--sanctioned-destinations-declassification).

## The engine's own folder (normative)

The engine keeps its own records in a folder in the operator's home, `~/.nika`, the approval
record of [02 §MCP approval and pins](./02-verbs.md#mcp-approval-and-pins-normative) among them.
No write grant reaches it.

- A `permits.fs.write` grant whose folder is `~/.nika`, holds it, or lies inside it, compared in
  any letter case, is refused with `NIKA-AUTH-012`, at check as written and again at run. At run,
  the grant's folder is read at its canonical place, and the folder that a symbolic link at
  `~/.nika` names counts as `~/.nika` too. At run, while that link names its folder through a
  further link, every write grant is refused. The remedy is a narrower grant.
- A stdio MCP server whose project folder is `~/.nika` or the folder a symbolic link at
  `~/.nika` names, holds either, or lies inside either, compared in any letter case, is not
  started (`NIKA-MCP-005`). While that link names its folder through a further link, no stdio
  MCP server is started.

## The state folder (normative)

A workflow MAY keep what it fetched for its next run in a folder of its own, its **state
folder**: `.nika/state/<name>/` under the project root it resolves against, where `<name>` is
its `nika:` name. Only a **closed** workflow names it, and a closed run that is not resumed
holds nothing private to write there. So, in a closed workflow only, a read of its own state
folder is not a private read for the lethal-trifecta law ([05](./05-errors.md)
`NIKA-SEC-009`). Everywhere else the laws read as if this section were absent.

**The folder is reserved.** A `.nika/state` folder is reserved at any depth of the project.
No grant reaches one, or anything in it, except a literal `permits.fs.read` or
`permits.fs.write` entry naming the workflow's own folder: `./.nika/state/<name>/` or
`.nika/state/<name>/`, or a path or glob under it, each with or without a last `/`, matched
byte for byte, with no other empty part, no `.` or `..` part, no expression and no symbolic link
on the way. An entry that is the folder itself (`./.nika/state/<name>/` or
`.nika/state/<name>/`, with or without its last `/`) names that folder alone, as any entry with
no wildcard names one path: a file in it is granted by a path or a glob under it. A wide glob
(`./**`, `.nika/**`)
never reaches into one. Case folding decides what is reserved, not the workflow's own entry: a
path whose parts match `.nika/state` in any letter case, under full Unicode case folding, is a
state folder, and an entry that spells one other than byte for byte as above is refused. At
run, the engine judges a path by file identity: a path that reaches a file in a state folder by
another name, a link included, is that folder. That judgment takes the whole path, from the root
of the file system: at run, in a project whose root is or lies in a state folder, every path under
that root, the workflow's own folder included, is in that folder, which is never its own. The
confinement the engine applies to a program it launches and the folder it gives a
stdio MCP server leave every state folder out, for reading and for writing. A parent never
holds a grant to a child's state folder
([14](./14-composition.md)), so a workflow that names its state folder is never called as a
child workflow. A grant that reaches a state folder in any other way, another workflow's
included, and such a call are refused with `NIKA-AUTH-013`: at check where the child resolves
statically, and otherwise by the run, which refuses such a call at admission, before any task
runs.

**Only a closed workflow names its folder.** A workflow whose `permits:` names its state folder
is refused with `NIKA-AUTH-013` unless it is closed. A workflow is closed when all of these
hold:

- every `permits.fs.read` entry names its own state folder. Its write grants MAY reach
  elsewhere: a closed run that is not resumed holds nothing private to write there either;
- it has no `inputs:` key, not even an empty one, so a value it watches, such as a URL, is a
  `const:`;
- it uses no project connection, holds no `exec:` grant, calls no `mcp:` tool, has no `agent:`
  task and calls no child workflow, and reads no file into a prompt (a `source: file` entry of
  `vision:`, a skill, a `{ file: }` prompt);
- its tasks invoke only `nika:fetch`, `nika:read`, `nika:write`, `nika:jq`, `nika:json_diff`,
  `nika:json_merge_patch`, `nika:date`, `nika:uuid`, `nika:assert`, `nika:wait`,
  `nika:notify`, `nika:log` and `nika:emit`, `nika:edit` only on a path in its own state
  folder, since an edit reads the file it changes, a `nika:write` whose `overwrite:` is set to
  anything but a literal `true` only in its own state folder, since its refusal tells whether a
  file exists, or `infer:` through a
  model provider's API or on a seat the engine has established loads no instructions of the
  operator's own. Which route an `infer:` takes is known at run: in such a workflow, the run
  refuses an `infer:` on any other seat with `NIKA-AUTH-013` before the seat starts. No `nika:prompt`: an answer is a
  person's value;
- only a `nika:notify` task receives a secret, and such a task is a leaf: no task reads its
  output, its status or its error, waits on it or recovers from it. The workflow's `outputs:`
  MAY read it: they go to the run's record, never to a send or a write. A fetch and a write
  never receive a secret;
- no `net.http` entry names a host the exact-loopback declassification of
  [01](./01-envelope.md) clears (`localhost`, a `127.x.y.z` literal, `::1`), nor a
  `*.localhost` name;
- no expression, `outputs:` included, reads a task's error other than its `.error.code`.

**What the engine keeps at run.** The engine keeps, in its own folder
([§The engine's own folder](#the-engines-own-folder-normative)), the digest of every file a
closed run wrote into a state folder. Only a closed run's write adds to that record. Every read
of a state folder, the one inside `nika:edit` included, refuses bytes whose digest the record
does not hold, with `NIKA-AUTH-013`: a file a person, a program or an older engine put there is
never read as state. A resumed run never writes a state folder; such a write is refused with
`NIKA-AUTH-013`.

**What it does not claim.** Content kept in a state folder is content the run fetched: it stays
untrusted, and a later run that acts on it acts on untrusted text. A granted host's answer is
fetched content, whoever can reach that host. Whether a run keeps a state file can follow how
its tasks settle, and whether a write outside the state folder succeeds can follow what
already exists at its path. A workflow's own text, its `const:` included, is the author's. The record and
the folders are kept from workflows, not from a process running as the same operating-system
user. An `agent:` task on a seat is a program nothing confines, which is one reason a closed
workflow has none.

## The permit-parameterization taint (normative)

The fit above proves `Required ⊆ Declared` on **categories**; it says
nothing about the resolved VALUES flowing under a present block. Every
value carries an integrity label — **Integ ∈ {trusted, untrusted}** —
orthogonal to Conf (the secrets axis): literals, `const.*`, and
`secrets.*` are trusted; `inputs.*` (caller-supplied at launch),
fetch/tool results,
and anything derived from them are untrusted, with monotone propagation
(one untrusted operand taints the whole interpolation).

> **⚰️ `config.*` is not on this lattice (2026-08-12).** The `config:`
> authority died with the envelope nuke. A `${{ config.X }}` read refuses
> `NIKA-VALUES-003` — it never reaches a taint judgment. A deployment knob
> is an `inputs:` entry with `required: false` and a `default:`, untrusted
> as `inputs.*` ([04 §namespaces](./04-variables.md#the-5-namespaces) ·
> [01 §inputs](./01-envelope.md#inputs--optional--typed-workflow-inputs)).

Two rules bind
untrusted values under a `permits:` block (NEP-0004 · LAW-AUTH-0325):

| Code | Class | Witness (in the diagnostic) |
|---|---|---|
| `NIKA-AUTH-007` | an interpolation reaches a **permit bound** (a host, glob, program, or env-name literal inside `permits:` · NEP-0005 counts `env:` entries among the bounds) | the bound's own path (`net.http[0]`) — a bound MUST be a literal: the boundary would be self-serve, there is nothing left to canonicalize against |
| `NIKA-AUTH-008` | an untrusted value reaches a permitted verb's **argument** and its canonical resolved form escapes the step's permit | the **taint path**, source-first (`inputs.p → args.path`) + the resolved value, its canonical form, and the bound it escaped |

Both are `security_error`, check-time, blocking. The **re-gate** never
matches raw strings: the engine canonicalizes the RESOLVED value first,
per plane — fs paths are lexically normalized (`.`/`..` resolved,
separators collapsed) before the glob match, net hosts are lowercased
(IDNA→punycode, trailing dot and default port stripped), and for exec
argv the program is argv[0] while re-entry-class tokens (`--exec`, `-c`,
`eval`…) are never covered unless the permit lists them explicitly.
`datasets/../datasets/q3.csv` is INSIDE `datasets/**`;
`../../etc/passwd` is not — a prefix matcher cannot tell them apart,
the canonical form can.

An untrusted value not resolvable at check (no default) **defers**: the
file stays valid, the run-time re-gate is mandatory (an escape fails the
task `NIKA-SEC-004` — the defense-in-depth twin of NEP-0003 law 3), and
the check report SHOULD list the deferred re-gates informationally so CI
sees the attack surface before launch. A value that reaches the argument
through `item` or a `with:` binding defers too, even when the `inputs.*`
value it carries has a default: the re-gate resolves only an `inputs.*`
reference written in the argument itself, and `item` and `with.*` are roots
local to the task.

The only door is the authored one — a `lift:` entry naming the **taint**
law (see [§the authored doors](#the-authored-doors-normative) for the
construct):

```yaml
inputs:
  p: { type: string, required: true }   # a deployment-supplied path

permits:
  tools: ["nika:read"]
  fs:
    read: ["./vendor/**"]            # the lifted value must still sit inside it

tasks:
  load:
    invoke:
      tool: nika:read
      args: { path: "${{ inputs.p }}" }
    lift:
      - law: taint
        from: inputs.p            # one binding
        because: "vendor inventory path, deployment-controlled, reviewed at release time"
```

A `law: taint` entry MUST name `from:` (one binding) and a non-empty
`because:`; the receipt records it (taint path · because · value
digest). It lifts the TAINT law only — the value is then matched like a
literal and must still sit inside the declared boundary. It is never a
permit bypass, and there is no implicit declassification in v1.

## The data-as-code sink (normative · NEP-0006 · LAW-AUTH-0327)

The contract distinguishes an INERT read from a CODE-BEARING read.
Some artifact classes execute at load: the serialized-executable
family (the deserializer runs code · `.pkl` `.pickle` `.dill`
`.joblib` `.pt` `.pth` `.ckpt`), scripts and notebooks (`.py` `.sh`
`.bash` `.zsh` `.ps1` `.bat` `.cmd` `.rb` `.pl` `.php` `.js` `.mjs`
`.ipynb`), and executable binaries/modules (`.exe` `.dll` `.so`
`.dylib` `.wasm` `.jar`). The three classes are CLOSED and normative
(only a NEP amends them · the deliberate exclusions and their reasons
live in NEP-0006). A `nika:fetch` whose RESOLVED URL path names one ·
matched case-insensitively on the path's final extension, the query
carries no verdict · is refused at check (`NIKA-SEC-008` ·
security_error · the diagnostic names the class and both repairs) when
the URL is literal or resolvable through the taint rules above; the
unresolvable DEFERS to the run-time twin (`NIKA-SEC-004` · the same
class refused on the resolved URL · defense in depth). The honest door
is a `lift:` entry naming the **data-as-code** law (non-empty `because:`
· greppable): it lifts THIS law only · never the `net.http` boundary,
never the SSRF floor, never the taint re-gate. The repair in the other
direction is to model the acquisition as the `exec` it feeds, under a
program permit review can see.

```yaml
    lift:
      - law: data-as-code
        because: "vendor checkpoint archived to cold storage, never loaded"
```

## The authored doors (normative)

`lift:` is the **single** construct through which an author opens a
named law. There is no second spelling, and there will not be one when a
third law earns a door.

```yaml
lift:
  - law: taint                    # REQUIRES from:
    from: inputs.p
    because: "<why this is safe, in words a reviewer can judge>"
  - law: data-as-code             # from: is FORBIDDEN here
    because: "<why this artifact is never loaded>"
```

The contract, for every entry ·

1. **`law:` is a closed enum.** v1 knows `taint` and `data-as-code`. A
   law that has no door cannot be lifted at all — that is the default,
   and it is the common case: **24 error-bearing laws exist; 2 have a
   door.**
2. **`because:` is mandatory and non-empty.** A lift with no reason is a
   parse error, not a warning. The reason is what review reads.
3. **A lift moves exactly ONE law.** It never widens `permits:`, never
   touches the `net.http` boundary, never lowers the SSRF floor.
4. **Every lift is recorded** in the run receipt and projected in the
   check certificate. A lift that review cannot see would defeat its own
   purpose.
5. **`from:` is law-specific** — required by `taint`, forbidden
   elsewhere. The schema enforces the discrimination; a `from:` on the
   wrong law is a parse error.
6. **A lift that lifts nothing is an ERROR** (`NIKA-AUTH-011` ·
   `validation_error`), never a silent no-op. If the named law would not
   have fired on this task, the entry is refused and the diagnostic says
   so.

> **Rule 6 is borrowed from a regression, and the regression is the
> argument.** Terraform's `nonsensitive()` is the same shape: an authored
> trapdoor that lowers one label, with the responsibility transfer stated
> in its own docs (*« you are declaring to Terraform that you have done
> all that is necessary … that's a bug in your module and not a bug in
> Terraform itself »*). In `v1.5.0` a redundant call was an **error**
> — `if args[0].IsKnown() && !args[0].HasMark(marks.Sensitive) { return …
> "this call is redundant" }`. On `main` that guard is **gone**: the mark
> is deleted unconditionally, so a redundant declassification is a silent
> no-op. Their own documentation page has not caught up — its prose says
> no-op, its example still shows the error.
>
> **The cost is not the wasted line. It is that the trapdoor stops being
> greppable.** A reviewer auditing « every declassification in this repo
> carries its weight » can do that under the strict rule and cannot under
> the lax one, because dead lifts accumulate indistinguishably from live
> ones. A trapdoor whose whole value is being **countable and reviewable**
> must refuse to be written when it does nothing.

**Why one construct and not one field per law.** A door per law grows
the language linearly in laws, and each language feature an author uses
carries a measured **+18.9% odds of workflow failure** (regressed over
13,915 workflows · see [08 §antivalues](./08-out-of-scope.md) for the
population and its limits). The provider is
a parameter of `infer:`, not a verb; the law is a parameter of `lift:`,
not a field. The predecessors — a task-level `declassify:` list and a
task-level `inert: "<because>"` string — are **dead**: same job, two
spellings, and the third law would have made three.

## The certificate names its effects (normative)

`nika check --json` already emits a resource certificate
([05](./05-errors.md) · attempts · llm calls · effect calls · spend).
W4 adds the **authority projection** — `certificate.effects`:

```json
{
  "effects": {
    "boundary_declared": true,
    "needed": { "fs": { "read": ["./data/**"] }, "exec": ["git"] },
    "escapes": 0
  }
}
```

`needed` is the inferred boundary (the same object `--infer-permits`
prints) · `boundary_declared` says whether the file carries a
`permits:` block · `escapes` is the count of required-outside-permitted
violations (0 in any clean report — the field exists so a certificate
consumer never has to re-derive it). The certificate stays a
## Errors (the order law · new in this chapter)

The order law's code, its category and its meaning live in the one error
catalogue ([05-errors](./05-errors.md)) — this chapter names the law, never
its wire spelling.

The secret-flow and permit-taint codes join the existing `NIKA-SEC` and
`NIKA-AUTH` namespaces, as does the affirmative-consent law. The
`NIKA-POLICY` namespace is **retired** with the block it served.

## One obvious way (normative for linters)

- A capability boundary is spelled `permits:` — nothing else re-spells a
  permits grant.
- A human gate is `invoke: { tool: "nika:prompt", args: { message: "…" } }` — the pause IS the
  consent mechanism; a `when:` on an input flag is not a gate.
- A law that reads the graph is UNCONDITIONAL — there is no block to
  declare it in, and none to disable it from. A rule an author can opt
  out of by saying nothing is not a rule (measured: 26 gates spared, 8
  punished, and the 8 were the ones that had declared something else).

## What `permits:` is, formally — *and what it is not*

`permits:` is **not a capability system**, and this chapter says so
plainly rather than borrowing a word it has not earned.

In the capability model as Dennis and Van Horn defined it (CACM 9(3),
1966), a reference is a pair `[i, a]` where `i` is an index **into the
holder's own C-list**, and each C-list entry *"locates by means of a
pointer some computing object"*. A computation cannot name an object it
was not handed. **Authority comes from the indirection.**

`permits.fs.write: ["./out/**"]` is a **name**, resolved at use against
an ambient filesystem the engine process can already reach in full. Two
paths therefore exist through the system: the designation, which travels
in `args`, and the authority, which travels in `permits`. They are
recombined at the moment of access by a reference monitor. Miller, Yee
and Shapiro (SRL2003-02, 2003) call the absence of that split *Property
A · No Designation Without Authority*, and state that **no ACL system
can have it**. `permits:` does not have it.

The shape is closer than the label suggests — `permits:` is per-subject
and lists objects, which is a C-list's shape rather than an access
list's. But a C-list of **strings** is not a C-list. The accurate name
is **a per-subject permission manifest over a shared namespace**: the
family of Android manifests and Deno flags, not the family of seL4
capabilities.

The known cost is stated with it. A manifest is declared once, before
the work exists, so it must be written wide enough for every call the
file could ever make — *"you often do not know in advance what
authorities the program actually needs"* (Miller, 2006, §3.1). That is
authority granted **just-in-case**, where the principle of least
authority asks for **just-in-time**.

What v1 buys instead is the thing none of those systems attempts: **the
bound is judged before the program runs.** A capability is checked when
it is invoked — which is to say after the tokens are spent and the
request is already out. `nika check` reads the whole declared boundary
against the whole graph and refuses ahead of the first effect, and
`--infer-permits` lets the machine derive the boundary so the author is
not the one who has to be exhaustive. That is a different guarantee, not
a weaker version of the same one, and it is the one this file is built
to give.

> **Citation note.** The law usually quoted as *"No Ambient Authority"*
> is Property D of SRL2003-02, **not** of Miller's 2006 dissertation:
> the word `ambient` does not occur in the dissertation text.

## What v1 deliberately does not do

- **No solver, and no soft constraints at all.** `prefer:`/`optimize:`
  died with the block that held them: measured, nothing read them (the
  `check --json` sha256 was identical with opposite values). A
  constraint that cannot be judged must never look judged, and the
  honest way to not judge one is to not accept it.
- **No runtime law in the check.** Every v1 rule `nika check` judges is
  decidable on the graph; a rule whose truth needs runtime data is the
  engine's, at run, and this chapter names it as such, for example
  standing consent, a connection's credential judged by file identity,
  the engine's own folder, and the state folder's run-time rules (the
  digest record, a resumed run, a child resolved only at run, the seat of
  an `infer:`). The check never judges one: it stays the pre-token audit.
- **No new verbs, no `approve:`.** The human gate rides the existing
  `nika:prompt` pause; a dedicated approval surface (delegation ·
  quorum · `via:`) is future work with its own chapter.
- **No standing consent in the file.** A standing consent is an
  operator's record about a workflow, never part of one: no envelope
  key, no `nika:prompt` argument and no `default:` grants or requires
  it, and `nika check` neither reads nor judges a record. It is not the
  delegation the line above defers: it lets through the runs the
  operator who granted it starts and, where the person chose it, the
  runs an agent starts on that operator's machine, in the project where
  it was granted, and nobody else.
- **No trace kind minted here.** This chapter names `approval_decided`
  and `consent_reused` as attestations; the closed kind vocabulary of
  [17](./17-trace.md) holds both, with their fields.
- **No law inheritance.** A file's law is the file's — composition
  across `invoke: { workflow: <path> }` calls judges the callee by the same
  unconditional laws (the ceiling algebra is reserved, unwired).
- **No memory category.** Recall is a **tool**, reached through `invoke:`
  like every other callable ([08 §H9](./08-out-of-scope.md) · today
  `mcp:memory-server/recall`, tomorrow the reserved `nika:connectome/*`
  group — same verb, zero workflow-shape change). It is therefore
  governed by `permits.tools`, and **never by an ambient implicit
  memory**: a recall a reader cannot see in the file does not exist.
  Whether a store-scoped grant deserves its own effect category — the
  `net` precedent, where `nika:fetch` is a tool and yet hosts need
  bounding — is an open question for a future proposal, not a v1 gap.

## Related

- [01 · Envelope](./01-envelope.md) — `permits:` (capability) ·
  `secrets:`/`egress:` (flow) — the two blocks this chapter composes with
- [03 · DAG](./03-dag.md) — the derived graph every order rule reads
- [05 · Errors](./05-errors.md) — the error registry (POLICY + SEC rows)
- [09 · Types](./09-types.md) — `returns:`/`types:` (the value contract;
  orthogonal to authority)
