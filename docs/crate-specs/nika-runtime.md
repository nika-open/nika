# nika-runtime — crate spec (L3 · orchestration)

> Gate 1 artifact · v2 · 2026-06-12 · the first L3 crate. v1 (admission
> `2e0386d3a`) shipped the conformance-floor executor the nika-cli
> rehearsal pinned. v2 is the **v0.1 spec-parity engine**: the full task
> pipeline of `nika-spec` 03/04/05 (gates · records · `with:` · retry ·
> timeout · `on_error:` · `for_each:` · the unwind cleanup lane) + bounded
> intra-wave concurrency with ordered settlement. Research-grounded —
> every mechanism cites its paper or its spec section (citation law).
>
> **Language note (teaches 0.109 · amended 2026-08-19).** This spec was
> written against the fourteen-key envelope. Two surfaces it names have
> since left the language and this text follows: the task-level
> `on_finally:` list is dead (2026-08-11) — cleanup is an ORDINARY task
> joined by `after: { <parent>: unwind }` (a `finally` node in
> `graph_format: 3`), and `on_error.fail_workflow` is dead — the default
> IS failure, `on_error:` is `recover:` or `skip:`. The mechanisms below
> (sequential best-effort cleanup · swallowed cleanup errors · the
> parent's record visible to the cleanup gate) are unchanged; only the
> spelling an author writes moved.


## Paged fan-out evidence

`emit_items` owns both successful and failed fan-out item emission. Small
arrays retain their inline bytes. Larger tables emit ordered `task_items`
frames before the task terminal, which closes the set with page, row and
status counts. The internal 64 KiB target measures the doubly encoded JSON
text and leaves space for the event envelope. An unpageable individual row
falls back to the full inline representation; the writer still refuses an
oversized record. No item is silently truncated, and journal bounds are not
raised. The wire contract is spec 17's paged item evidence section.


## Opaque bytes in the journal

A success value can carry opaque bytes: an object whose `bytes_base64` is a
string (`nika:read` with `binary: true` returns `{bytes_base64, len}`, and
`nika:write` writes such an object back as bytes). The journal records that
bytes moved and which. `emit_task::journaled`, public as `resume::journaled`,
is the one projection: every such object, at any depth of the value and
whatever produced it, is journaled as the same object with `bytes_base64: null`
and `bytes_withheld: {"len", "sha256"}`, the length and the sha256 (hex) of the
bytes `nika:write` would write from that text; a text the write would refuse
gets `bytes_withheld: {}`. The measure decodes as the write does (the standard
alphabet, `=` padding to a multiple of four, a last symbol read for its used
bits only), and the crate's tests hold it against the write itself, text by
text. A value that holds no such object is journaled as the text it always was,
and a journaled value projects to itself.

The projection feeds every journaled copy of a value: `output` and the
outcome's `payload.value` on `task_completed` and on `task_cache_hit`, the
resolved `outputs` map on the run's terminal frame (projected before its 64 KiB
bound is measured), and the name a fan-out gives each item
(`task::fan_out::item_identity`: the journaled text of the item, cut at 80
characters, on the `items` rows, in the notes and in the error of an item that
failed). The frames of the `--json` stream are the journal's, so they carry the
same text. No reader keys on an item's name: a resume matches a fan-out by the
hash of its resolved collection, and the trace readers only display the name.

What is not projected. The run's own values: `tasks.<id>.output`,
`RunOutcome.records` and `RunOutcome.outputs` keep the bytes, so a later task
of the same run reads them, and the run's result returns them (`--output json`,
the `run_settled` line that closes a `--json` stream, and the result
`nika serve` stores for a job in `state.json` under `.nika/serve/jobs/`). The
files the settled writes of a failed run created, which it moves under
`.nika/quarantine/`. The values a gate shows with its question (`values` on the
paused frame, each of at most 1,024 bytes of compact JSON), journaled as shown.
And an error message, which is text: the invoke verb keeps the last 1,024 bytes
of a tool's error content, and a jq runtime error, which quotes the value it
failed on, is bounded at both places a run evaluates jq, the `nika:jq` tool and
a task's `extract:` bindings (`nika_cap::jq_error_within_bound`).

A record that withholds bytes cannot stand for its task's value, so a resume
never serves it. `resume::withholds_bytes` reads a journaled `output` (an
object carrying `bytes_withheld`, at any depth), and `nika-dap`'s fold leaves
such a record out of the plan and counts it (`PlanFold.withheld`). A task that
only reads or computes runs again with its cost, and the judgment counts those
in a notice of its own (`ResumeNotice::BytesWithheld`), also when the plan ends
empty. Any other refuses the resume where a task left to run reads those bytes.
Where none does, the task is done: the plan holds
`PriorSuccess::finished` (`value_kept: false`), which settles right after its
gate as a `task_cache_hit` with no key, before its `with:` renders
(`task/unkept.rs`, ADR-099 §7). A finished task that read a value nobody kept
is served there too, on its definition alone; one that runs instead fails
before it starts (`NIKA-VAR-001`, naming the task `--from` takes), never over an
empty value. `Runtime::with_resume_plan` drops a record that withholds bytes
where another fold let it through. A task that reads those bytes is still served from the journal while its input hash is
unchanged, which the same bytes give. A resume therefore fails at the read when
the source file was deleted or moved since the first run, where an engine that
journaled the bytes served the recorded copy. A journal that holds bytes inline
(an earlier engine) has no such record: it is served as before, and the cache
hit that serves it journals the projection, so the resumed run's own journal
withholds them. The reading is by key: a task whose own value carries a
`bytes_withheld` key is run again too, which costs that run and nothing else.

Two readers count what a journaled value withholds. `nika trace reproduce`
compares both sides through `resume::journaled`, so the same bytes recorded
inline by one engine and by digest by another are one value; a marker that
states no digest (`bytes_withheld: {}`) proves nothing, so a value holding one
is never shown equal to another, two such markers included. `nika trace flow`
sizes an edge by the recorded text plus `resume::withheld_len`, the sum of the
lengths that text states.

`trace_format` is unchanged: the frame grammar and the payload keys are the
same, and the value names what it withholds.


## Pending approval rendering

A direct `nika:prompt` pause renders its message and choices using the same
secret-marker scope and task `with:` bindings as the approval content hash.
Thus headless CLI consumers can review the resolved question before answering;
the resumed decision attests the same question. Secret references remain
markers, not resolved values. An unresolved binding retains the existing raw
argument fallback and does not relax execution errors. That rendering changed
neither the wire fields nor the approval content recipe, which the next
section specifies. This does not add a remote approval payload to Serve's
conservative service projection.


## Approval content recipe

The ticket of a `nika:prompt` gate is content-bound (NEP-0013 law 1): its
`content_hash`, journaled as `approval_shown_hash` on the pause frame and as
`shown_hash` on `approval_decided`, is the BLAKE3 hash of the JCS form
(RFC 8785) of this value. This is recipe 3.

```json
{ "v": 3,
  "approval": {
    "action":     { "tool": "nika:prompt", "verb": "invoke" },
    "choices":    [],
    "definition": { "def_hash": "<hex>", "group": null, "lift": [], "returns": null },
    "effects":    ["tools"],
    "gated": [
      { "classes":    ["tools", "write"],
        "definition": { "def_hash": "<hex>", "group": null, "lift": [], "returns": null },
        "task":       "<task id>" }
    ],
    "message": "<the question as rendered>",
    "mode":    "confirm",
    "step":    "<gate id>" } }
```

- `message`, `mode` and `choices` are the question as rendered over the
  secret-marker scope (the section above); `effects` are the gate's own effect
  classes.
- `definition` is the gate as written.
- `gated` holds the gate's closure, sorted by task id: every task that reads
  the gate or runs after it, directly or through other tasks, whether or not it
  carries an effect class. A task enters through a `with:` reference, an
  `after:` edge, a `tasks.<id>` read, or the fold of a group a closure task
  belongs to. The closure stops at the next `nika:prompt` gate, which is
  included and not crossed: that gate's own answer owns what follows it.
  `classes` are the task's sorted effect classes (empty for an `infer`, an
  `agent` or a child workflow call).
- A `definition` names a task by `def_hash`, the definition hash its settled
  success journals on `task_completed` (ADR-099), beside the three authored
  fields that hash leaves out: `group`, `lift` (each door as `because`, `from`,
  `law`) and `returns`. `def_hash` covers the behavior-bearing fields as
  written (the verb body but for the three fields named in `tasks.<id>` below,
  `with:`, `when:`, `after:`, `for_each:` and its knobs, `retry:`,
  `on_error:`, `timeout:`, `extract:`); for an `infer` or
  `agent` task the effective default model, the access pin and the access
  lane; for an agent the texts of its skills; for an `invoke: workflow:` call
  the composer's closure digest of the child (the source text of the child and
  of every workflow below it). It reads no span and no value the run
  produces: a comment, a layout change or a key reordering keeps it, while any
  byte of a child workflow file changes it.
- A `definition` is `null` when the engine holds no identity for the task: a
  form this recipe does not know, an agent skill whose text the composer did
  not hand over, or a child call without a closure digest (an embedder that
  never called `with_child_closures`, a `registry:` target, a child that does
  not resolve or parse).

The ticket also binds what the answer releases, beside this value: the pause
frame journals it as `approval_released`, one compact JSON text
`{"v":1,"covers":{"<name>":"<blake3 hex>"},"not_covered":["<name>"],"lets_run":["<task>"],"already_done":["<task>"]}`.

- `covers` holds one digest a name:
  - `question`: the gate as written and as shown.
  - `tasks.<id>`: the definition of each gated task the answer may let run,
    and of each task those still wait for or read, whether it lies behind the
    gate or beside it (a `for_each:` list computed beside the gate included).
    It holds every field the language gives a task, an `exec:`'s `decode:` and
    an `agent:`'s `vision:` and `images.draw` included. A `prompt:`, a
    `system:` or a `schema:` kept in a file is held by its text.
    Beside it, each part of a task's identity its text does not hold:
    `tasks.<id>.model`, `.access`, `.skills` and `.workflow`.
  - `tasks.<id>.permits`: the entries of the file's `permits:` that task can
    use, as sets. A relative path is named from the run's folder, so an absolute
    entry counts where it holds that path, as written or through a link. A
    path, a program or a host known only once the task runs counts every entry
    of its kind; an agent and a child call count them all. The order of a list
    and an entry no such task can use are no change.
  - `const.<name>` and `inputs.<name>` (the resolved value) for each one those
    tasks read, `tasks.<id>.output` for each output they read that was settled
    when the gate asked (with the `extract:` programs of that task), and
    `secrets.<name>` for each secret read (its declaration: store, key and
    egress, never its value).
- `not_covered` names what the answer does not bind: the value of a secret, a
  constant or an input whose value carries a secret, an output that was not
  settled when the gate asked, an output a resume would not serve again
  (another identity, bytes the journal withheld, a value that carries a
  secret), and a task beside the gate the engine holds no identity for
  (`tasks.<id>`, a `null` `definition` above: `covers` then holds its text
  alone). The card says them in words; what
  the tasks it lets run return is one phrase there, and of the other outputs it
  names three and counts the rest.
- `lets_run` holds the gated tasks this answer may start, and `already_done`
  the ones the resumed trace finished, which no answer starts again.
- `ran_before` holds those of `lets_run` that ran to their end in an earlier leg
  and run a second time: the task was edited, what it reads or the way it runs
  changed, `--from` asked for it, or its record did not come back. The card
  says « already ran once » beside each.
- No value and no digest of a secret's value is ever written there.
- It stays outside `approval_shown_hash`: a standing consent record binds that
  hash alone, and no output of a run enters it.

A resumed run recomputes both from the files it executes. A paused answer is
admitted in this order: the ticket's run scope (`approval.scope_mismatch`), its
content hash (`approval.content_mismatch`), what it releases
(`approval.content_mismatch` again), its expiry (an expired ticket asks again
and binds nothing), the identity of the closure (`approval.content_unhashable`
when a `definition` is `null`: the gate may ask, a paused answer may not bind),
then single use (`approval.replayed`, `approval.claim_unavailable`). Each
refusal fails the gate under `NIKA-SEC-010` and journals one engine
`approval_decided` deny whose `digest` is the paused ticket's; no task that
waits on the gate's success starts. A content refusal names what changed (« task
`<id>` was edited », « `const.<name>` has changed ») and the next command: the
same one without `--answer`. It says that the file and the values it renders must
stay the same from the question to the answer: a program that renders the file
again at each launch, with a folder of its own in it, renders the same one for
the resume.

The ticket digest has its own recipe: `"v": 3` over the mint fields and
`released`, and `"v": 2` over the mint fields alone for a ticket journaled
without `approval_released`, so the `approval_digest` a pause frame journaled
stays the digest its refusal signs.

A pause journaled without `approval_released` (an engine up to 0.129.0) is
asked again after an upgrade: its answer binds nothing, the gate asks once
more, and the new pause frame says why in `asked_again`. The same field says
that an expired answer was not used. An `--answer` for a gate such an engine had
decided is left out, and the command says so: the gate asks again where a task
is left. For a gate this engine decided it is refused before anything runs
(`answer_settled_gate`), and the refusal says to leave that answer out.

Recipe 2 bound the question and, for each effectful closure task, `classes`
and `task` only. A pause frame records no recipe version, so a ticket minted
under recipe 2 cannot be told from an answer over edited content: its answer
halts with `approval.content_mismatch`. Resuming that run without an answer
asks again under a recipe 3 ticket.

### A decided gate on resume

A task the resumed trace settled stays settled: no gate, permit, version or
bound runs its action again. A decided gate's checkpoint record
(`task_completed`, and `task_cache_hit` when a resume served it) carries
`approval_shown_hash`, the `shown_hash` its decision signed, and
`approval_released`, what it released; both are additive beside `def_hash`,
`input_hash` and `output`, so older readers and the hash chain are unchanged.

Before a resume judges a decided gate it replays the journal over the files it
executes: each task goes through the stages before its action, and one whose
journaled identity still holds is finished. Then:

1. No gated task is left to run: the decision stands, whatever changed since.
   The gate is served from the journal.
2. Some are left, and everything the decision named for them is as it was: the
   decision stands.
3. Some are left, and what they may do is not known (a record without
   `approval_released`, a decision a standing consent took, a trace whose chain
   verification was waived) or is no longer what it was: the gate asks again,
   for those tasks alone. The finished ones are named in `already_done`,
   `asked_again` says why, and the new answer starts none of them.
4. A task left has no identity (`null` definition): no answer could name it,
   and the gate is refused with `approval.content_unhashable`. A gate the trace
   records as recovered by its `on_error:` holds no approval and is refused
   too.

A leg that ends while finished tasks have not been served yet (it waits at the
gate asked again) journals their records on its terminal frame as
`carried_records`, so the next resume still finds them. The gate it waits at
is among them with its earlier decision `withdrawn`: that decision lets
nothing more run, and what it already let run stays known. `carried_tasks`
beside it names those tasks, as a JSON array of ids. Large records are kept
beside the journal and that list stays on the line, so a journal that lost them
(or a record left out because a value it holds carries a secret) still says
which tasks ran. The first frame of a resumed leg names every task finished
before it, without their records, so a leg killed at any later frame says so
too. On read a name on either frame counts, until the leg settles that task: a
task that ran again and failed is finished no more.

`nika run --resume <trace> --from <task>` drops that task and every task after
it from the plan: it is the one way to run a finished task again, and the
command names the ones that will.

What neither a paused ticket nor a journaled decision binds:

- What `not_covered` names, and the run's facts (a resume takes them back from
  the trace).
- Workflow-level fields beside the default model and `permits:`: `types:`,
  `outputs:`.
- Below a child call, anything but workflow sources: the closure digest folds
  the text of the child workflows, not the skill texts their agents carry.
- Whatever a task reads when it runs: a server's state, or what a file holds.
  The answer names a file by its path, as the task does: an image of a
  `vision:`, a script a command opens.
- An answer given to a `nika:prompt` gate that holds no paused ticket
  (`--answer` on a fresh run, or for a gate the resumed trace never asked): it
  binds to the workflow it is supplied with.

### An agent's ask

An `agent:` task pauses when its host asks a person and no answer was given.
The pause frame carries the same ticket fields: `approval_shown_hash` is the
BLAKE3 hash of the JCS form of
`{"v":1,"ask":{"question":"<the question>","step":"<task id>","verb":"agent"}}`,
with the run's nonce and the mint time. The ticket has no window, so the frame
carries no `approval_ttl_seconds`.

`approval_released` names what the question was asked over, as a gate names one
task behind it: the definition of the agent task and its parts, its `permits`,
and each constant, input, output and secret it reads. In a `for_each:` it also
holds `tasks.<id>.items`, one digest over the list as it resolved, since the
question names one item of it: an item that carries a secret has no digest
(the list says one is there, and `not_covered` names the items). `lets_run`,
`ran_before` and `already_done` are empty. The question says how many items a
yes covers.

A question about a tool of the harness's own MCP server names the server and
the tool, and says that Nika does not know its arguments when the adapter sends
none: the answer is then one call to that tool.

`--answer <task>=…` on the resumed run is held for that ask alone; it reads
`yes`, `no`, `true` and `false`. The host puts its ask again while the session
replays; the answer goes to it once, in each item of the list it was asked
over, when the ask hashes the same, everything `approval_released` names is what
it was, the ticket is this run's and no earlier resume used it. An edited task,
another list or a longer one, any other ask, a second one, an answer that does
not read, an answer on a run
that paused on no ask of that task, and a pause an engine up to 0.129.0 opened
let nothing through: the task pauses again and `asked_again` says why. The
session starts over on each resume, so an agent that makes two such calls in
one session is told how to split the work.

A used answer leaves a claim in the claim store, as a gate's does. A gate's claim
(`.nika-approval-<digest>.claimed`) is removed once its ticket expired longer ago
than traces are kept. An ask's (`.nika-ask-<digest>.claimed`) is never removed:
its ticket never expires, and the trace it was given to may still be resumed.

### The file changed since the pause

A paused run journals the digests of its workflow file, and the resumed run
compares its own. When they differ, `workflow_changed: true` goes on the
opening frame beside `resumed_from`, on the `run_settled` line, in the JSON
result of a run that pauses again, and in the message of a refused answer. It
is a fact and refuses nothing by itself: a comment changes the file and no
answer.


## 1 · Role

Execute one **checked** workflow wave-by-wave through the four verb
crates, emitting the canonical event stream. The runtime is the ONE
emission site per verb path (INV-024 · the verbs stay event-free) and
the ONE place run state (task records · dataflow) lives.

```text
RawWorkflow + CheckReport (clean)        nika-schema   (audit BEFORE run)
        │
        ▼
nika_runtime::Runtime::run()             THIS CRATE
        │  waves (CheckReport order) · per-wave bounded concurrency
        │  ordered settlement (deterministic event stream)
        │  task pipeline · gate → with → for_each → retry/timeout →
        │                  on_error → unwind cleanup → settle
        ├──▶ infer  → nika-verb-infer
        ├──▶ exec   → nika-verb-exec
        ├──▶ invoke → nika-verb-invoke
        ├──▶ agent  → nika-verb-agent
        ▼
Vec<Event> via EventSink                 nika-event    (display folds it)
```

## 2 · Public API (v2)

```rust
pub struct Runtime<S, T, H, P, D, C> { /* 4 verbs + clock + config */ }

impl<…> Runtime<S, T, H, P, D, C>
where
    S: ShellRunDyn + Sync, T: ToolExecuteDyn,
    H: HttpPostDyn + Send + Sync + 'static,
    P: ProviderInferDyn, D: ToolDefinitionProviderDyn,
    C: ClockDyn + Sync,            // sleep = backoff + timeout (kernel seam)
{
    pub fn new(shell, invoke, infer, agent, clock: C, config: RuntimeConfig) -> Self;
    pub async fn run(&self, wf, report, stamper: &mut dyn Stamper,
                     sink: &mut dyn EventSink) -> Result<RunOutcome, RuntimeError>;
}

pub struct RuntimeConfig {
    /// Per-wave in-flight cap (for_each has its own `max_parallel`).
    /// None = wave-width (unbounded within the wave).
    pub wave_parallelism: Option<NonZeroUsize>,
    /// Seed for the retry full-jitter PRNG (splitmix64 over
    /// (seed, task, attempt) — pure · replay-stable · no RNG state).
    pub jitter_seed: u64,
}

pub struct RunOutcome {
    pub ok: bool,
    pub records: BTreeMap<String, TaskRecord>,   // the result records (04)
    pub outputs: BTreeMap<String, Value>,        // workflow outputs:
}

pub struct TaskRecord {                          // spec 04 §task reference
    pub status: TaskStatus,                      // success|failure|skipped|cancelled
    pub output: Value,                           // Null on skipped/cancelled
    pub error: Option<TaskErrorRecord>,          // present iff failure (+ on_error.skip)
    pub started_at / ended_at: Option<Timestamp>,
    pub duration_ms: Option<u64>,
}

#[non_exhaustive]
pub struct EngineIdentity { /* private compile-bound fields */ }

pub const fn engine_identity() -> &'static EngineIdentity;
```

`EngineIdentity` is the one provenance authority shared by CLI, runtime and
future network adapters: engine version, build stamp, exact spec commit and
remote execution API generation. `spec_sha` names the language source;
`api_version` names the transport protocol and is deliberately a different
clock. The runtime build refuses unless root `SPEC_PIN` equals the generated
`nika-pack/pack/SPEC_SHA`, so conformance and embedded documentation cannot
describe different specs inside one binary.

**Why generic over 6 seams** · the agent tool-defs impl lives in
`nika-builtin` · the clock impl in `nika-clock`
(L1 effect). The runtime CORE (the DAG executor) never names a
concrete effect — the four verbs arrive PRE-CONSTRUCTED and async
rides the injected seams.

**Amended 2026-07-22 (the run-verb descent)** · the production
COMPOSITION descended from `nika-cli` at the 15k wall (compute
descends, render stays): `compose.rs` wires the real effects
(`TokioFs` · `ReqwestHttp` · `SystemClock` · `TokioShell` ·
`ProviderRegistry` with env-resolved keys · the sandbox pair) into
the generic `Runtime` for every embedder (cli today · daemon/serve/
sdk tomorrow), `SystemStamper` joined the stamper family, and the
launch gates grew the `--task` cone + the budget floor beside the
required-input refusal. The core stays seam-generic — the new Cargo
edges (the L1/L1.5 effect crates · all strictly downward, acyclic)
serve the composer module only, and the crate's own code keeps ZERO
tokio edge (the effect crates wrap their own; the executor stays the
embedder's). The `child_runner` production impl deliberately stayed
in `nika-cli`: it speaks the journal's concrete `TraceFileSink` +
`TRACE_DIR`, and the journal's home is L4 (`nika-dap`) — an L3 crate
cannot reach up for it.

**Amended 2026-10-14 (project files · spec 02 §Project files)** · no run
carries project files yet. The launch gates refuse a workflow naming a
project file no compose step read (`ReportMismatch`, before the prologue:
zero events, zero spend), and the `infer:`/`agent:` dispatch refuses an
unread `{ file }` field with `NIKA-FILE-002` before any render or send.
The digest binding, the trace record of each file and the consent preview
belong to the run side, which has not landed.

## 3 · Execution model (v0.1 · spec 03 §DAG execution model)

### 3.1 Waves + bounded concurrency + ordered settlement

**Emission timing (#1362)**: `task_started` and the task's terminal frame are
stamped together during ordered settlement. Their timestamps are emission time;
the terminal `duration_ms` carries measured task duration. The CLI/SDK event
stream therefore cannot serve as a live provider heartbeat. `trace ls --json`
observes the writer lease separately, which proves writer liveness only. Workflow
`infer:` uses the buffered provider door; the kernel provider streaming API is
separate. This preserves the deterministic event ordering described below. Because the
frame is written at settlement, `task_started` carries `began_at` (#2335): the
Unix nanoseconds the task began, computed as the opening frame's stamp plus the
run clock's time from the run's start (`RunLedger::began_at_ns`) to the task's
start. A timeline reads `began_at` → the terminal frame as the task's span. It
adds no stamp, so the stamp sequence and its determinism are unchanged.

- `CheckReport.waves` is the schedule (the checker owns topology · the
  runtime never re-sorts · a bad index is NIKA-1701). Wave-barrier
  (BSP) execution is a deliberate v0 trade: bounded makespan loss at
  workflow widths (≤50) vs static auditability — per Graham 1969
  (list-schedule 2−1/m bound) · Nelson & Tantawi 1988 (fork/join
  barrier cost ~H_k) · Buttari et al. 2009 (async DAG gains). Eager
  dispatch is a future seam the settlement contract already permits.
- Within a wave, tasks **dispatch concurrently** (cap =
  `wave_parallelism`) and **settle in wave order**: dispatch is pure
  (returns an `Outcome` · no emission), settlement owns the pens
  (stamper + sink) and runs sequentially in the checker's task order.
  This is the canonical deterministic-parallelism pattern — Blelloch
  et al. PPoPP 2012 (deterministic reservations · commit in fixed
  priority order) · Thomson et al. SIGMOD 2012 (Calvin · sequencer
  fixes order ahead of execution) · Kahn 1974 (the determinism floor).
  Consequence: **the event stream is byte-identical for any cap ≥ 1**
  (the cap-equivalence test pins this).
- Mechanism: `futures_util::StreamExt::buffered(k)` over the wave's
  dispatch futures — polls up to k concurrently, yields in submission
  order (source-verified semantics · futures-util 0.3.31). Send-free
  (single-task concurrency · no spawn). The settle body is sync
  (event emission) — no in-flight stall (the "Barbara" pitfall).
- **In-flight drain** (spec 05 §workflow-level) · a sibling failure
  never aborts a running task — all wave members settle.

### 3.2 The gate (spec 03 §task states · §when)

- **Default gate** (no `when:`) · run iff ALL deps ∈ {success,
  skipped} · else the task is **`cancelled`** (emits `TaskCancelled` ·
  note `upstream failed/cancelled` · propagates downstream — the
  Dead-Path-Elimination pattern · Ouyang et al. SCP 2007 · skipped
  nodes still fire an observable token).
- **Explicit `when:` REPLACES the default gate** · evaluated once deps
  are terminal whatever their status · `true` → run (the
  always-pattern — a notify task runs even in a failing workflow) ·
  `false` → `skipped` (emits `TaskSkipped` · note `when: gate
  closed`). Evaluation error → the task FAILS (NIKA-1702/1703 in the
  detail · cascade · never a run abort).
- v1's `TaskSkipped(upstream failed)` cascade emission is SUPERSEDED
  by `TaskCancelled` per spec 03's closed status enum (the event
  taxonomy's `TaskSkipped` doc comment is amended in lockstep).

### 3.3 Expressions (v0 subset · the CEL seam)

Value-model scope (spec 04): namespaces `vars.*` (envelope defaults ·
typed or untyped · JSON values) · `with.*` (task-local · rendered
per task / per iteration) · `item` / `index` (`for_each` locals) ·
`tasks.<id>.{output,status,error,started_at,ended_at,duration_ms}`
(the result record · closed field set · named jq bindings DEFER with
`output:` below). **Defined-null reads** (04 §branch-join unlock):
record fields of a terminal task never error — absent = `Value::Null`
(skipped/cancelled output → null · error of a non-failure → null).
Unknown reference = NIKA-1702 loud · out-of-subset form = NIKA-1703
loud. Rendering into string positions (04 §value rendering): scalars
natural (`null` → `null`) · objects/arrays compact JSON with **sorted
keys** (deterministic). Single-pass island scan — injected values are
DATA, never re-scanned. `when:` v0 subset: `<ref> == '<lit>'` ·
`<ref> != '<lit>'` · bare `<ref>` truthy (null/false/0/empty/
`"no"`/`"false"` → false · CEL replaces truthiness with bool-typing
at the 03-dag milestone, deliberately).

The facts of the run (spec 04 §`run`): `${{ run.scheduled_for }}` and
`${{ run.missed }}` read one object that every scope of the run binds.
`Runtime::with_run_facts` tells the run the instant it serves
(`RunFacts::slot` for a firer, `RunFacts::at` for `nika test --at`, a calling
run's own facts for a child); a run told nothing serves its own start, as the
run clock gives it. The facts are fixed at the opening stamp, and the opening
frame journals them (spec 17 §the prologue): `scheduled_for` and
`scheduled_for_source` (`slot` · `at` · `start`) on every run, `missed`
(compact JSON `{ count, first, last }`) only when the run covers a silence. A
task that reads them renders them into its resume input identity, and an
approval gate renders its question over them.
A CLI resume or answered TTY continuation folds these facts from the continued
trace after the existing trust, project, source and access judgments; both paths
carry the original instant, source and silence into the fresh leg. The leg still
gets its own opening identity, clock and admission. Legacy traces with no recorded
facts keep the caller/default behavior; partial or malformed facts refuse rather
than silently changing the question or input identity. Approval content and resume
hash comparisons remain unchanged.

### 3.4 Retry (spec 05 §retry · schema `RetryConfig`)

- Transient-only (`error.transient` — the verbs' `NikaErrorCode::
  is_transient()` feeds it) unless `on_codes:` whitelists the final
  error's wire code. `max_attempts` strict · last error surfaces.
- Direct `invoke` calls to `nika:fetch` also apply
  `nika_types::net::retry_is_effect_safe` to the resolved method and
  header names at dispatch. A mutating request without a declared
  idempotency key cannot retry a failure, including response extraction
  failures matched by `on_codes`. The failed attempt is debited before
  this veto; its error and commit evidence remain intact. A declared key
  permits retry under the existing contract; it does not prove receiver
  deduplication. This guard does not cover whole-agent or child-workflow
  replay.
- Backoff per the spec's three strategies (`fixed` · `linear` ·
  `exponential`, capped at `backoff_max_ms`) + **full jitter** when
  `jitter: true` (default) — Brooker (AWS Architecture Blog 2015) ·
  cap per Bender et al. JACM 2019 (uncapped backoff loses throughput).
  Delay arithmetic mirrors `nika_types::retry::delay_for_ms`'s
  blend/clamp discipline (the shared semantics) extended with the two
  spec ramps — the adapter graduates into nika-types on a second
  consumer (stress-to-ratchet).
- Jitter randomness: splitmix64 over `(jitter_seed, task-id hash,
  attempt)` — pure · Sync · replay-stable by construction (no RNG
  state · no logged-sleep requirement). The chosen `delay_ms` lands ON
  the `TaskRetrying` event (attempt · max_attempts · delay_ms fields ·
  the display contract's `↻`).
- Sleeps via the injected kernel clock (`ClockDyn::sleep` ·
  cancel-safe · MockClock = instant in tests).

### 3.5 Timeout (spec 03 §timeout)

ONE per-task wall-clock budget covering the whole attempt loop
(retries + backoff sleeps included) — the spec deliberately rejects
Temporal's per-attempt/per-schedule split at v0.1 ("the timeout
already covered the retries by definition"). Implemented as a
`select` race: the task pipeline vs `clock.sleep(timeout)` ·
loser-dropped (drop-cancellation is the futures contract · exec
subprocesses die via the runner's kill_on_drop). On expiry: the task
fails with the spec wire code `NIKA-TIMEOUT-001` (catchable by
`on_error:` · NEVER retryable · `transient: false`) — emitted as
`TaskFailed` (the timeout is an error class, not an operator
cancellation; `TaskCancelled` stays the decision class per the event
taxonomy). On a `for_each` task the budget applies **per iteration**.

### 3.6 `on_error:` (spec 05 · schema `OnError`)

After retries exhaust: `on_codes:` filter (empty = all) → action:
`recover: <value>` (render the value — a `${{ }}` ref or literal —
task becomes **success** with the recovered output) · `skip: true`
(task becomes **skipped** · the original error STAYS readable at
`tasks.X.error` — the one status where both coexist). The default IS
failure and has no keyword (`fail_workflow: true` died 2026-08-11 · an
author who wants the default omits `on_error:`). Unlisted code falls
through to fail. v0 recover-ref resolution: against the records at recovery
time — a ref to a not-yet-terminal task fails the recovery (the task
fails as if `on_error:` were absent) · the spec's step-3 await
arrives with eager dispatch (documented divergence · LOUD over
silent).

### 3.7 `for_each:` (spec 03 §for_each · closed at v1)

- Collection = the rendered single-island expression or literal list ·
  MUST be an array (else the task fails · `NIKA-VAR-006` class) ·
  empty → `skipped`.
- Per-iteration scope: `item` + `index` bound · **every body
  expression re-evaluates per iteration** (`with:` · verb fields) ·
  the only once-evaluated expression is the collection itself.
  (Spec-drift note · 03 §for_each lists `when:` BOTH among the
  per-iteration re-evaluations AND as "evaluated once before the
  fan-out" — the engine implements the second, more specific bullet:
  ONE gate evaluation before the fan-out · `item`/`index` are not in
  scope in a gate. Flagged for a spec erratum.)
- Per-iteration retry jitter rides a DISTINCT stream
  (`task[index]` coordinates) — anti-thundering-herd applies WITHIN
  a fan-out (Brooker 2015) · replay-stable (the index is part of the
  deterministic coordinates).
- Iterations dispatch concurrently capped by `max_parallel` (default
  unbounded) · are collected in COMPLETION order and folded in input
  order (rows · outputs · spend) · `retry:`/`timeout:`/`on_error:`
  apply per iteration.
- `fail_fast: true` (default) · the first error to COMPLETE, whatever
  its index, drops the remaining stream at once (in-flight cancelled ·
  unspawned never start) · `false` · all iterations run · failed slots
  contribute `null` at their index (positional alignment survives ·
  spec §null-at-index).
- B10 · 2026-09-28 · the collector used to read iterations in input
  order (`buffered`), so an error that completed early waited behind a
  slower earlier-index sibling: the fan ran on until that sibling's
  timeout or answer, and the finished error then read `cancelled` (the
  D6 measurement). `run_fan_out` now drives the batch with
  `buffer_unordered`, and each iteration carries its index
  (`started_on_first_poll`). `collect_fan_out` keeps every iteration
  that completed before the stop, and `items_json` fills each index
  that has no row. A completed failure or success is therefore never
  relabelled by a slower sibling. Two iterations completing in the same
  instant as the stop may still leave one unread (`cancelled`): which
  one the collector meets first is not a contract.
- A dropped in-flight iteration, like an attempt its `timeout:` drops,
  has usually sent its provider request already (B7 · 2026-09-28). The
  attempt loop runs each dispatch under
  `nika_providers::dispatch_journal`. A dispatch that returns folds its
  own evidence as before. One dropped first hands the ledger every
  request it sent, once: unanswered ones unpriced (never a known zero),
  answered ones by their own evidence. The drop itself is unchanged
  (spec 03 aborts the remaining iterations immediately).
- An `mcp:` call spends what the plane reads it costs (spec 02 §The cost
  of an MCP call · 2026-12-04), never what its output says: a priced call
  its price under the tool id, a declared free one a proven zero, a local
  one `cost_unpriced: local_tool` and any other `missing_catalog_price`,
  each counted unpriced; a failed call counts the same way unless it
  carries a typed billed spend, or certainly never left, which counts
  nothing whatever the reading (2026-12-07). A priced or declared free
  figure rides the task's terminal frame with `cost_basis:
  catalog_price_x_calls`, `cost_as_of` and `mcp_catalog`, carried on the
  task's receipt (`usage::McpSpendMarkers`) and written beside a figure
  only; an `agent:` frame carries none of them. The call is read once, at
  dispatch, and its commit counts that
  reading; a leaf with several unpriced reasons names the first a USD cap
  meters (`UnpricedReason::named`). Under a cap
  a call no price is known for is admitted and counted outside the total
  (0.127.0, until MCP prices ship), and a call whose price its reading
  cannot hold is refused three times over: a literal
  `invoke:` at the run door before any task
  (`admit::unpriced_mcp_cap_refusal` · NIKA-1709), any call before its
  request (`Runtime::cost_hold` · NIKA-1704), and an `agent:` turn that
  asks for one before any of its calls is sent (`NIKA-AGENT-008`). Each
  refusal names why the call reads unpriced and its own remedy. Once the
  cap is crossed, a cleanup that calls a server not read local does not
  start.
- Its tool receipts follow the same law (2026-10-14). Each dispatch on
  the attempt loop records the finite reported `cost_usd` of every success
  of a media builtin the engine bills (`nika:image_generate`,
  `nika:tts_generate`) under its own child of the attempt's stopped-call
  slot, and the typed spend of every failed call that had already billed,
  whether the result was read or a ready `mcp:` reply was dropped unread.
  A tool's own figure is spend only for the media builtins the engine
  bills (`nika_verb_invoke::reported_spend`, 2026-12-03): what an `mcp:`
  tool reports about its own cost, or what a data builtin such as
  `nika:jq` passes on, stays data in the task output, and neither the
  ledger nor a cost cap counts it. A dispatch that returns carries that
  spend in its outcome, and the leaf debits it as before. One dropped
  first debits the receipts' total once (`ledger::UnreturnedSpend`),
  under the tool id for a direct invoke and unattributed for an agent,
  whose returned tool spend rides its resolved model. The task keeps its
  failed or cancelled state with no output, row or checkpoint; as for the
  requests above, its own frame carries no cost.
- Item rows tell `cancelled` from `never_started` (B8 · 2026-09-28 ·
  spec 03/17, a closed-vocabulary extension for the next MINOR after
  0.121). `run_fan_out` wraps each iteration future in
  `fan_out::started_on_first_poll`, which raises that item's flag on its
  first poll (building a future is not execution). After the collector
  stops, an unconsumed item whose flag rose reads `cancelled` (began,
  abandoned without a recorded terminal, including, since B10, only an
  outcome that finished in the same instant as the stop and was never
  read), and one whose flag never rose
  reads `never_started` (a queued item, or one the budget never
  admitted). Recorded rows, outputs and the immediate abort are
  unchanged; nothing is drained, and neither word is a billing or
  physical-request verdict (the ledger owns spend, above). Paged
  terminals always carry `items_cancelled`, including 0.
- Item rows name their child trace (NIK-385 · spec 14 law 8 · spec 17).
  A row whose iteration ran `invoke: workflow:` carries `child`, the
  trace file name, whatever its status: the settled result's summary for
  a kept row (a skip or a recovery included, beside the child's code),
  else the trace the child named once it opened. `started_on_first_poll`
  listens for that through `child::ChildAnnounce`, a thread slot set for
  each poll of the iteration (the core keeps no tokio edge); a child
  runner calls `child::announce_trace` at its call's depth, so a
  grandchild is never taken for the item's child. A `task_skipped`
  frame keeps the `child` row as the completed and failed ones do. A
  retried child call cites every attempt: `RetryStamp` keeps the failed
  attempt's child summary and its `task_retrying` frame carries it as
  `child`; the slot keeps every trace told, and a row names the earlier
  attempts' traces, oldest first, as `child_attempts` beside `child`.
- Task output = the array of per-iteration outputs in input order ·
  task status = failure if ANY iteration failed unrecovered.
- Events: ONE task-level Started/Completed/Failed pair (iterations are
  internal · the note carries `for_each · N items`) — the event
  grammar has no per-iteration id space at v0.1.
- Call evidence (E33 · 2026-09-28): that one parent frame carries the call
  records of every iteration the collector read, each record once, in input
  order, whatever order they completed in.
  - They ride as `inference_calls` and `cost_unknown_calls`, through the same
    durable projection as any task's.
  - The parent's split holds calls only: no meters, `attempts` or single-route
    `pricing_route` of its own, as for an authored retry's joined attempts.
    Each call element keeps its own pricing.
  - A request dropped in flight (a cancelled sibling, or an attempt its
    `timeout:` cut) returns no transport report, so it has no call record
    here, and none is invented. The ledger and the observed account keep it
    (B7).
  - This is presentation only: the ledger debits at each iteration's dispatch,
    so no call is charged twice.
  - Before E33, the parent wrote `usage: None`, and a fan-out's calls reached no
    frame.

### 3.8 the unwind cleanup lane (spec 03 §`unwind` · ALWAYS runs · was `on_finally:` until 2026-08-11)

For a task that **started**: after its terminal status, run its
cleanup tasks (ordinary tasks declaring `after: { <parent>: unwind }`)
**sequentially in declaration order** · each with its
own `when:` (the scope sees the parent's fresh record — status/error
routing) + `timeout:` (default 30s). Cleanup outcomes are best-effort:
errors are swallowed (the parent's status reflects ONLY the main
verb) — consistent with the cross-engine canon (cleanup never masks
the original error · Sagas '87 lineage · Temporal detached scopes).
Never-started tasks (skipped gate · cancelled) run NO cleanup. Since
`graph_format: 3` every cleanup task is a projected node (`kind:
"finally"` · the author's own task id) — v0's anonymous mini-tasks
(no id grammar · no engine events) are the shape this lane replaced.

Best-effort is never money authority (B11). A cleanup dispatches on the
run's own ledger with the main lane's attempt seams: a seat only the run
decides meets the same pre-send guard (NIKA-1704 before any byte,
journaled on the cleanup lane), every request it sends is debited once
(a served answer at its price; a request that failed, or that the
cleanup's own timer dropped, as an unknown charge through the dispatch
journal), and a cleanup `invoke: workflow:` child runs under the run's
remaining budget (law 6). The remaining budget is a snapshot at call
time, never a reservation. Once the run's budget is crossed, a cleanup
that can spend (a model call, an agent, a child workflow, image or
speech generation, or a verb this runtime does not know) is refused
before dispatch (NIKA-1704, journaled), as the main lane starts no task
after a trip; `exec` and the other builtins are housekeeping and still
run. An unknown-cost route stays refused before
any byte in this lane: the Host's unknown-cost review refuses a workflow
with an `unwind` task, and the Run observer refuses a route rendered at
run time.

### 3.9 Settlement + records + terminal

Settle order = wave order (3.1). Per task: `TaskStarted` (note =
dispatch note) · `TaskRetrying`× (attempt history) · terminal event
(`TaskCompleted` + `duration_ms` + tokens? · `TaskFailed` + detail +
`duration_ms` · `TaskSkipped` · `TaskCancelled`) — `started_at` /
`ended_at` = the two stamps (event identity · settle-time) ·
`duration_ms` = **clock-derived** (the injected `ClockDyn` measures
the actual attempt-loop wall time · 0 under MockClock · the stamps
are NOT the duration source — a settle-time stamp pair would lie
about a task that ran long before its settle slot). Record inserted at settle. Terminal: `WorkflowCompleted`
iff zero unrecovered failures else `WorkflowFailed` (always-pattern
tasks may have run after a failure · the verdict stands · spec 05).
`outputs:` resolve from the records before the normal terminal frame
(an unresolvable output is omitted). A typed-output mismatch can make that
terminal fail under NIKA-VAR-009. The resolved map is recorded beside its
settlement through `nika-runtime-laws::secret::output_fields`: at most 64 KiB
of whole JSON, otherwise an exact byte count or a whole-map withheld marker.
The secret sink withholds any map whose keys or values need scrubbing; the
projection does not promote a failed run or change its ledger.

## 4 · Errors (NIKA-1700 range · Category::Runtime)

| code | when |
|---|---|
| NIKA-1700 | dirty CheckReport handed to run (audit-before-run violated) |
| NIKA-1701 | wave index out of bounds (checker/runtime contract breach) |
| NIKA-1702 | unresolved `${{ }}` reference (silent-literal guard) |
| NIKA-1703 | expression outside the v0 subset (when/render forms) |
| NIKA-1707 | report's boundary lanes ≠ workflow bytes (run-start re-derivation of the pure permits-fit + trifecta subset, the trifecta over the child calls the report resolved (`CheckReport::composed_calls`; an `invoke: workflow:` call the report does not list for its task and target counts as unresolved, so a plain `check()` report never vouches for a child · fail-closed) · the fail-closed backstop for library embedders — a clean report over different bytes is not clean) |
| NIKA-1708 | a `required: true` input reached `run` with neither `default:` nor `--var` (the admission preflight · issue #603 — refuses BEFORE the prologue, zero events zero spend; the CLI gauntlet speaks the same constructor) |
| NIKA-1712 | a value the run builds crossed the bound a rehearsal room put on it (`Runtime::with_value_bound` · dataflow's `ValueBound`): the room's bound, never the language's |
| NIKA-1713 | a project file (`nika.yaml`) or an MCP state file (`.nika/mcp_servers.json`, `.nika/mcp_pins.json`) that `Runtime::with_guarded_roots` guards was created, removed, rewritten, replaced, given another hard link or, read at the start, could no longer be read while the run ran (content read neither time, such as a link that names nothing, changes only with its node: identity, kind, size, status change time): up from each root, beside each project file found, and at the top of each folder a `permits.fs.write` grant binds. Read at run start and again at the run's terminal, once the MCP sessions have ended. A seal hashes up to 16 MiB of a file: within that, a new modification time alone is no change, nor the same bytes saved again; a larger file is also judged by its size and its status change time. Every terminal frame (close · pause · budget stop · operator's stop) settles `failed` · `refused` with the code instead of its own verdict; the outcome holds no pause, and `nika_dap::continuation::continue_from` refuses to continue such a journal once its recording is judged its own (the CLI exits 3 before any file comes back from quarantine; `nika explain` offers a new run, never `--resume`). A launch refusal keeps its own error; only a schedule breach after the run opened, which writes no terminal frame, returns this error, naming the breach's code |

NIKA-1700/1701/1707/1708 abort the RUN. NIKA-1702/1703/1712 inside a task pipeline
fail THE TASK (cascade · the detail carries the code) — a
**system** surface (a corrupt schedule · a report that does not match
the bytes) or a LAUNCH refusal (the unsatisfied `required: true` input)
aborts the run. NIKA-1713 judges the run at its terminal, never a task. Verb failures
are `TaskFailed` events carrying the verb's own `nika_code()` wire
form; the timeout class surfaces the SPEC code `NIKA-TIMEOUT-001`.

## 5 · Tests (the floor + the v2 battery)

1. **Conformance floor** (v1 · kept) · diamond fixture byte-stable
   storyboard · cascade (now `TaskCancelled` per 3.2 · the cli e2e
   updates in lockstep) · gates · agent lane · 24-deep / 12-wide.
2. **Cap-equivalence** · same workflow · `wave_parallelism` 1 vs 8 →
   byte-identical event streams (the determinism theorem made a test).
3. **True-concurrency proof** · two same-wave tasks that each await
   the other's start signal (mock handshake) — completes under cap ≥ 2
   · would deadlock sequentially (timeout-guarded).
4. **Drain** · sibling failure mid-wave never cancels an in-flight
   task (spec 05).
5. **Gate matrix** · default-gate cancel cascade · always-pattern
   (`when: true` over a failed dep RUNS) · `when:` false → skipped ·
   eval-error → task failure.
6. **Records** · status/error/duration refs in `when:` + render ·
   defined-null diamond join · skipped→null output.
7. **Retry** · transient×N→success (attempt counts · `TaskRetrying`
   delay fields) · non-transient requires `on_codes` admission ·
   resolved fetch effect veto (including Unicode method normalization) ·
   `max_attempts` strict · backoff table (fixed/linear/exponential ·
   jitter bounds · property: delay ≤ cap forever).
8. **Timeout** · hanging verb killed at budget (`NIKA-TIMEOUT-001` ·
   catchable by `on_error:` · never retried) · fast verb unaffected.
9. **`on_error`** · recover (downstream sees success + value) · skip
   (status skipped + error readable) · filter fall-through.
10. **`for_each`** · literal + upstream-array collections ·
    `max_parallel: 1` ordering · `fail_fast` both ways ·
    null-at-index · empty→skipped · `item`/`index`/`with` per
    iteration · non-array loud.
11. **unwind cleanup** (`after: {x: unwind}`) · runs on success AND
    failure · errors swallowed · parent status visible to cleanup
    `when:` · never-started runs none.
12. **Properties** (proptest) · random DAG schedules: replay
    determinism (run twice ≡) · settle-exactly-once · event
    arithmetic · cap-equivalence over random caps.
13. **Mutation** · `cargo mutants -p nika-runtime` · 0 missed.
14. **Agent telemetry** (`tests/agent_telemetry.rs` · ADR-096) · an
    `agent:` task through the REAL runtime puts its decisions on the
    canonical stream: per-turn `agent_tools_selected` (offered ·
    universe · per-source counts) · `tool_invoked` per dispatched tool
    (the agent path's ONE emission site · INV-024) ·
    `agent_budget_checkpoint` per turn — each task-stamped, ordered
    inside the task's lifecycle bracket; a stalled agent puts
    `agent_nudge` (reason) + `agent_stalled` (period · repeats) on the
    stream and `NIKA-467` on the `TaskFailed` frame. Topology: the
    dispatch pass stays pen-free — decisions are BUFFERED per dispatch
    (`agent_events::BufferingObserver` → `AgentVerb::run_observed` ·
    per-dispatch because a wave dispatches concurrently and a verb-wide
    observer would interleave tasks' streams), ride `Dispatched` →
    `RanTask` across attempts, and the settle pass emits them between
    the retry frames and the terminal frame. Review fold (2-lens audit
    on the wiring): the buffer is OWNED BY `attempt_loop`, OUTSIDE the
    timeout-cancellable region — a timed-out attempt's pre-timeout
    decisions (routing · budget) SURVIVE the drop and reach the stream
    with the `NIKA-TIMEOUT-001` frame (F1 · the timed-out-agent test
    pins it); every emitted event carries `attempt` (and `iteration` on
    fan-out lanes) so a retried agent and a 2-iteration fan-out are
    distinguishable in the flat stream (F3 · joins the `TaskRetrying`
    frames' counter); cleanup mini-tasks dispatch with a throwaway
    buffer (best-effort lane · collecting it is a trigger-gated
    ratchet).

## 6 · Non-goals (v0.1 · tracked)

Full CEL (the 03-dag milestone · replaces `expr` behind the same
seam) · `output:` jq bindings (ONE jq engine law — jaq lives in
nika-builtin · WIP · the record model already reserves the field
space) · `env.*` / `secrets.*` namespaces (envelope features ·
checker-validated · loud 1702 here) · eager (non-wave) dispatch ·
operator cancellation (Ctrl+C · daemon milestone · `TaskCancelled`
/ `WorkflowCancelled` reserved) · checkpoints/resume · streaming
frames (`InferChunk`) · `CostIncurred` (consumer-signal gated) ·
recover-await (3.6) · USL-fitted auto caps (Gunther arXiv:0808.1431).

## 7 · Dependencies

`nika-types` · `nika-error` · `nika-event` · `nika-schema` ·
`nika-kernel` (hub · ClockDyn) · the four `nika-verb-*` ·
`futures-util` (default-features off · std). Dev · `nika-kernel-mock`
(MockClock · seams) · `nika-providers` (mock/echo) · insta · proptest
· tokio (test rt).

## 8 · Research base (the citation law)

Graham 1969 (SIAM J. Appl. Math 17(2)) · Topcuoglu et al. 2002 (HEFT ·
TPDS 13(3) · explicitly NOT implemented · needs duration estimates) ·
Nelson & Tantawi 1988 (IEEE TC 37(6) · barrier cost) · Buttari et al.
2009 (arXiv:0709.1272) · Blelloch et al. 2012 (PPoPP · deterministic
reservations) · Thomson et al. 2012 (Calvin · SIGMOD) · Kahn 1974
(IFIP) · Ouyang et al. 2007 (SCP 67 · BPEL DPE) · Russell et al. 2006
(CAiSE · exception patterns) · Brooker 2015 (AWS · full jitter) ·
Bender et al. 2019 (JACM · saturating backoff) · Bronson et al. 2021
(HotOS · metastable retries — why attempts stay finite + certified) ·
Garcia-Molina & Salem 1987 (Sagas · cleanup canon) · Gunther
arXiv:0808.1431 (USL · future cap fitting) · Schroeder et al. 2006
(NSDI · closed-loop caps) · Temporal/Restate/Azure-DF/SFN/Flyte docs
(determinism + retry + timeout layering cross-engine canon).

## Configured production composition

`RuntimeConfig` remains the shared execution configuration owner. The existing
`production_runtime` and `service_runtime` doors retain their defaults; the
shared `compose::production_runtime_with_emitter` seam also accepts a live,
host-bound config for the admitted service-execution driver. Its service
projection uses `StderrEmitter::metadata_only`; all paths share the same
HTTP, registry, sandbox, and execution composition. The two duplicate configured
wrappers proposed during S81 are replaced by this existing seam before release.

The provider, image and TTS key readers all reuse `ladder_key` at the same
Runtime environment boundary. Existing variable names, precedence, empty-value
handling, cloud endpoint overrides and local URL normalization are unchanged.
The pending cost review contract lives in provider admission; Runtime preserves
the narrow `cost_choice` compatibility path and the configuration binding test.

`RuntimeConfig::provider_gate` (`with_provider_gate`) carries a host's
`nika_providers::ProviderCallGate` into the composed registry: every
round-trip the run's providers send takes one slot on its provider first.
The Runtime only carries it. It reads no slot count and changes no fan-out:
a `for_each` starts its items as before and each item's call waits its turn,
so the calls in flight are the smaller of `max_parallel` and the free slots.
Child runs compose with the same gate (`nika-service-execution`). Absent,
only the run's own fan-out bounds its calls, as under `nika run`.

A host account that observes declared-free routes only
(`observes_declared_free_only`) keeps the normal provider client for the
registry and gets a separate single-attempt client through
`with_inference_admission_http`; any other account keeps the all-bounded
client. Whenever a host account is attached, `run` stamps its receipt's durable
`nika/inference-cost-observation@2` projection as the JSON text field
`inference_admission` on the terminal frame
(`cost_choice::ObservedSink`, inside the secret scrub). A scoped receipt says
`scoped_to_declared_free`: its subtotal is never the whole Run's. A run killed
before its terminal frame leaves no receipt; that lifecycle stays open. An
unreadable account or an observation the provider-owned projection cannot read
is recorded as unreadable, never omitted or passed through with its endpoint.

Task terminal frames write their per-dispatch evidence through the provider
route-identity owner (E32). `inference_calls` is the JSON text of
`nika_providers::durable_calls` over the task's call records. `pricing_route`,
present when every call shares one pricing text, is
`nika_providers::durable_pricing` of it; the field is omitted when that pricing
is withheld whole, and the call elements say why. Neither holds an endpoint
path, query or userinfo. The run ledger's attribution key for an inference call
is `nika_providers::route_label`, `{provider}/{model} @ {origin}`, so the
terminal `cost_by_source`, the settlement's `spend.by_source` and the
`nika:inspect` cost view name origins. Routes of one origin sum under one key:
the key is presentation, each call is still debited by its own known estimate,
and the totals and counters are unchanged. The exact endpoints stay in memory
for pricing and identity. The terminal `inference_admission` projection does
not change that account, its counters or its authority. `workflow_started`
carries no route-identity declaration; legacy journals and the Session entries
recorded before its projection are separate migrations.

`resolve_model_expr` (C4 · 2026-09-28; its body descended to
`nika-check-analyzer`'s `rendered` module in B9, re-exported here at the same
path) exports the run-start cap gate's own
resolved-id walk: a literal, a concatenation, an operator `--var` over the
declared default, const, or a task's `with:` alias. A host judges a `model:`
expression before any effect at the value this resolver gives it; `None` means
only the run decides it (an upstream output, CEL beyond the walk). Dispatch
still renders every `model:` through the `${{ }}` seam, and the provider
registry judges that rendered route under a host-bound Run observer.

B9 (2026-09-28) closes the rendered-route bypass at the launch gates, in the
order trust · required inputs · budget floor · MODELS rung · access plan. The
floor and the MODELS gate judge one effective workflow: the operator's
`--model` in the envelope (a task's own `model:` keeps winning), then every
`model:` the bindings (`--var`, `--inputs-json`), a declared default, a const
or a `with:` alias decide, rendered to its literal by the analyzer's
`rendered_models`. A rendered paid route therefore prices exactly as its
literal twin (NIKA-1709 before the prologue). Since B11 the same effective
workflow also binds fan-out collections (the analyzer's
`rendered_collections`): a `for_each` over an input the invocation binds is
counted from the bound value, as the run binds it (a bound value replaces the
declared default and never falls back to it; a bound non-array is an unknown
count). The floor asks `seated_on_harness` whether the run is seated on a
harness, and the host's preflight asks the same function: a run is seated
when it names at least one model the launch can resolve and the frozen
plan's `seat_for` names a seat for each of them, which is the test dispatch
applies to route a call. A model no seat serves rides the provider path and
unseats the run; a run with no plan is not seated. Seated,
an unpriced cloud model is the subscription's to bound and does not refuse
under a cap; an id this binary cannot resolve, an unpriced paid media call
and a priced floor above the cap still refuse. The MODELS gate applies the
checker's own laws (the resolver's refusal, `thinking_findings`,
`capacity_findings`) to every such seat, literal or rendered, and refuses with
`ReportMismatch` (NIKA-1707) naming the findings. This also closes the
embedder door: `CheckReport::is_clean` leaves the MODELS rung to the CLI, so
a library host used to run a literal reasoning seat under its 256-token floor.
A refusal emits no event and runs no task. A `model:` only the run decides is
not priced at launch; `unbounded_breakdown` names it « decided at run time »,
never « unpriced ». The static reads these gates price with, the priced
builtin floor and the unpriced-cloud class (`priced_builtin_floor`,
`unpriced_cloud_seat`), descended verbatim to the analyzer's `builtin_floor`
module in B9 phase C; the refusals and their wording stay here.

B9 phase C adds a pre-send guard at dispatch for the seats launch cannot
judge: an infer/agent task whose own `model:` the pre-effect resolver leaves
unresolved (a task output, an answer, an item). After the seat renders and
before any provider or harness request, `admit::run_decided_refusal` judges
the task as ONE call in the effective workflow (the envelope and the
operator's `--model` kept, the rendered seat, its `for_each` cleared and its
gate open, every other field kept) with the launch gates' own laws. The
MODELS rung refuses with the code of the failure it prevents (NIKA-INFER-004
for the reasoning seat's cap floor, else NIKA-INFER-001). Under a cap, an
unpriced cloud seat off a harness, or a one-call floor above the ledger's
remaining USD, refuses NIKA-1704. The refusal is a task failure: non-
transient, never replayed (even under `on_codes:`), no ledger debit, no
provider attempt; the effects of tasks that ran before it stand. The remaining
USD is a snapshot at call time, the cap minus KNOWN spend and the floors
the paid media calls in flight hold (or billed without a figure): unknown
charges make it an upper bound, so a refusal is certain and a pass proves no
fit.
Siblings started together each read the same snapshot and may cross together
(the ledger's wave-boundary NIKA-1704 and the provider admission keep their
roles); nothing here is a reservation or a hard cap. A child run inherits the
parent's remaining (law 6) and meets the same gates and guard against its own
ledger. Internal retries (schema re-asks, provider re-sends) are judged once
and counted on the ledger as they happen. The `unwind` cleanup lane meets the
same guard, ledger and child budget (§3.8 · B11).

Paid media (C-D3) follows the same two steps. `nika_check`'s
`CostCeiling.media` lists each `nika:image_generate` / `nika:tts_generate`
call that may bill, its own or a composed child's under the calling task:
priced (`priced`, with its floor, the dated rate and unit that set it and the
table's date: xAI's per-image price, or a model the dated media table lists,
`nika_catalog::builtin_media_price`), unpriced, or decided at run
(`run_decided`: a templated provider or model, or a paid media builtin an
`agent:` whitelist and `permits.tools` let the model call). Under a cap, the
budget floor adds each literal priced call's floor (per image × `n:` at its
size class and quality, or per character × its text; a templated price
argument floors at the least it can render to) and refuses an unpriced
literal one before the prologue (`BudgetFloor`, NIKA-1709), seated on a
harness or not: the call bills its own provider key. A priced call billed
from its usage only (GPT Image 2.5) or per character of a text only the run
renders has no floor at launch and refuses there only under a zero cap.
Every paid media call is judged again on its rendered arguments before its
request (`admit::media_dispatch_hold`, NIKA-1704), a `${{` in a rendered
value being text the provider receives, never a template: unpriced, a floor
above what is left, or a call billed from its usage when nothing is left (or
once an earlier paid call billed without a figure), refuses. All of them read
one verdict, `nika_check::analyzer::media_cap_hold`. What is left is read
from the ledger at call time, less the floors the paid media calls still in
flight hold: the admitted call holds its own floor on the ledger
(`ledger::MediaHold`) until it returns, the judgment and the hold under one
lock, so the items of a capped `for_each` fan-out (no `max_parallel`
included) cannot launch past the cap together. A returned call releases its
floor; one that billed without a figure leaves it counted consumed (never as
spend); one dropped in flight (a `fail_fast` sibling, a `timeout:`, a Stop)
may have rendered and billed: its floor stays consumed and the ledger counts
one unpriced call. The builtin bills each returned priced call from the same
table (`cost_usd` with its `cost_basis`), the commit path meters it as a
billed media builtin's own figure (`nika_verb_invoke::reported_spend`; no
other tool's own figure is spend), and the ledger debits it, so a capped
run trips its cap mid-run, a `for_each` over an expression included (its
launch floor is zero). A failed call keeps what it had already billed: the
builtin attaches it to its error (`ToolErrorDetails::spent`, a Gemini `n:`
batch's rendered images, a render that failed after its answer, an unpriced
request that broke after it left), the commit path puts it on the failed
dispatch (`cost_usd` under the tool's key, `cost_unpriced` for an unknown
part), and the attempt loop debits it per attempt, so a retry is judged
against what is left. An
`agent:` receives the ledger's remaining USD at dispatch
(`AgentInput::cost_remaining_usd`, a snapshot net of the floors in flight),
and its loop judges each media tool call with the same verdict before the
request, against that snapshot less its own model turns, its returned tools
and the floors its concurrent calls hold, feeding a refusal back to the
model; a priced call it makes is charged through the loop's tool spend.
Concurrent agent tasks each judge against their own snapshot, as text
siblings in flight do. A returned paid media call with no `cost_usd` carries
`cost_unpriced` (`missing_catalog_price` for a model the table does not
price, or `provider_did_not_report_usage` for a priced call that reported
nothing the builtin could bill), from an `invoke:` task directly and from an
agent's tools through `AgentOutput::tools_unpriced`
(`SpendOnFailure::tools_unpriced` on failure); the ledger counts each one
(`unpriced_inner_calls`), and a child run's `unpriced_calls` reach its
parent's ledger the same way (`ChildOutcome::unpriced_calls`), so a
settlement never reads `priced` while it holds unknown spend. A composed
child's paid media, a grandchild's included, is listed under the root's
calling task, so an unpriced one refuses at the root's launch. The prologue
records the dated media table (`media_pricing`, beside `pricing` and
`admission_pricing`) for the cost-replay leg. `admission_pricing` holds the
dated text prices of the models the run can call: every `infer:` and `agent:`
task's own, `--model` or the file's, and the ones a `fallback:` list names. It
holds every row when one of them is not known as the run opens: an expression
in a `model:`, a task that names none, a nickname a seat may read its own way,
a provider this binary does not know, or a child workflow, whose own opening
frame carries its own rows. `table` says which prices were in force either way:
`rows`, how many the binary holds, and `sha256`, the digest of the same record
with every row and without `table`, in canonical JSON (RFC 8785).

Local and mock media stay unmetered. The keyless `system` voice bills no provider, so no cap refuses
it (it is how a capped run, a beat included, keeps speech); an `invoke:` call
of it still carries the builtin's own reason (`cost_unpriced: local_model`),
so it settles as unpriced local work, never free.

Known limits: a composed child's priced media floor is not added to its
parent's launch floor (the child's own launch gate refuses a floor above
what the parent leaves it, after the parent's earlier tasks ran); a `local`
media endpoint is operator configuration, which may point at a paid host,
yet it stays unmetered like a local text model; and a floor is the least a
call costs, so a capped call that bills above its floor can cross the cap by
the difference, as a text call can.

## Harness media receipt side channel

`TaskRecord.harness_media` records image observations with their existing agent
attempt/iteration provenance. It is separate from `output`, the Outcome IR and
the closed `tasks.<id>` expression field set. The existing agent-event owner
emits each observation as its own bounded `agent_image_observed` frame;
successful, failed and skipped terminals close the sequence with
`harness_media_count` and carry no aggregate, so a large fan-out keeps every
row without approaching the 1 MiB journal line. `RunOutcome.records` makes the
observations available to embedders. A cached text output does not invent or
reopen a media receipt. An image-activity observer beat blocks automatic retry,
including explicit retry codes, without manufacturing permission evidence or
overwriting spend facts.

Both harness seating paths — the env-declared seat at composition and
`Runtime::with_harness_backend` for the One Door plan's seat — attach the same
store: `nika_runtime_laws::image_room::ImageRoom` over the admitted
`sandbox_root`, held by descriptor (`OwnedDir`, no symlinked component). A
refused anchor refuses the seat; there is no ambient fallback. Seating writes
nothing. Each store operation takes a fresh finite room (`RootedFs` + its own
`EffectLedger`, 6 MiB per image) below `.nika/blobs` and drains it before it
answers, so the same `Runtime` runs again. An operation a timed-out task dropped
is sealed at the drop; every wave joins such operations before the run can
reach a terminal (pause, budget or operator abort, close), and `run` joins once
more before returning on refusals and errors. No received-image write happens
after the run terminal. Task terminals settled earlier in the same wave are not
held for that join. Without a root no store is attached and a
received image fails its task. Check, dry-run and the simulated composition do
not persist images. The peer's savedPath never selects a read or write
destination; the blob holds the bytes actually received, not proof of the
peer's file.

The agent-event buffer folds a `HarnessImageStored` answer into its observation,
so each image keeps one frame whose `storage` is `stored`, `failed` or — when a
timeout cancelled the put — `unconfirmed`. `model_served` keeps its
response-attested meaning (`gen_ai.response.model`); a harness's session model
rides the terminal as `model_reported` plus `model_reported_source`
(`session_config` · `confirmed_selection` · `accepted_request` ·
`adapter_usage_update` · `unspecified`). It is never served, never a pricing key,
and a subscription seat stays unpriced. An agent task on a seat adds its seat
facts to the terminal: `seat_stop_reason`, `usage_source`
(`adapter_prompt_result`, or `unreported` when the seat gave no counts, and then
`tokens` is absent, never 0), `token_ceiling: unjudged` when a declared
`max_tokens_total` met no counts, `context_used` and `context_size`,
`cost_estimate` (the adapter's unbilled estimate as JSON, never `cost_usd`),
`seat_notice_count` (at least the notices the seat sent apart from its answer
over the task's attempts: a turn surfaces its first 16, and only the report of
the attempt that settled the task counts those past them, so the count is a
lower bound for an earlier attempt, a failure whose seat reported nothing, a
`for_each` item and a recovery that waited on another task) and `seat_notices`
(the latest 32 surfaced, as a
JSON array of `{attempt, iteration, severity, title, description}` in arrival
order, `iteration`, the item's index, only under `for_each`: a payload field the
sink folds, masks and cuts into lines, see nika-runtime-laws), both absent when
no notice arrived and both carried on a failed, cancelled or `on_error: skip`
task's frame too, and on the `workflow_paused` frame of a task paused at its
harness's gate (a cache hit and an `on_finally` cleanup step record none), and
`seat_transcript` (the turn's whole text, each message on a line of its own,
when the value is the last of several messages, with or without a `schema:`,
absent for a turn of one message: a payload field, so every resolved
secret in it is masked whatever its length, also where the line break between
two messages stands inside it, then cut to its first 64 KiB like a failure's
received text). The value of a task without `schema:` is the last message: the
end of a secret begun in an earlier message is masked where the run records or
returns it, and stays in what a later task of the workflow receives.

A seat task that fails after a prompt went out was asked, and its cost is
unknown (its adapter may have failed before its model answered): its failed
frame carries `cost_unpriced: subscription_quota`, with `access: harness` and
`billing: unknown` when the run declares no access plan, and the ledger counts
one unpriced call per such attempt, so a run whose only call failed settles
`unpriced`, never `unmetered`. The frame keeps what the adapter reported of
the task's prompts, read from the attempt's buffered
`AgentEvent::HarnessTurnFailed`: `tokens_in`, `tokens_out` and the cache and
reasoning counts when reported (absent, never 0, when not; a failed frame has
no `tokens`), `usage_source` (`unreported` without counts), `seat_stop_reason`
when the turn named one, `token_ceiling`, the context, `cost_estimate`,
`model_reported` with its source, and the notice count. A schema repair's two
prompts count as one call whose counts add up as a repaired output's do. A
task refused before any prompt (the verb's or the run's pre-send refusals, a
session refused by the adapter) has no such event and counts no call. For a
lost sign-in (the harness unavailable) the rule is: a lost sign-in counts no
call unless the seat reported output with it; then it keeps its counts and
counts one call. Counts with no output, such as 3 tokens in and 0 out beside a
typed failure, show none. So a task whose only prompt met one without output
keeps a failure's frame without a call, and a schema repair whose second
prompt met one keeps the answered first prompt's counts, adds the second's as
a repaired output's when they show output, and counts one call. A seat task
cut by its `timeout:` whose stopped turn came back within the stop's grace
counts it the same way: its timeout record carries the usage, cost and
unpriced reason of the failure handed back (`seat_stop::counted`). A turn
paused at the permission gate (`NIKA-1806`) leaves the same event, with no
counts, so its attempt is debited as any failed attempt is: one unpriced
call. The paused task never settles and has no frame; the run reads the
ledger after the wave that paused, so the `workflow_paused` frame and the
paused `RunOutcome` carry the call (`unpriced_calls`), and a gate that fails
its task instead (no pause rider) names it on the failure frame
(`cost_unpriced: subscription_quota`, `usage_source: unreported`). The run
that resumes has its own ledger and counts its own attempt. A dispatch cut by
`fail_fast` or an operator stop, and an attempt the timeout dropped (no seat
served a turn, or the grace passed) leave no event, so their call is not
counted yet, a known limit.

## Seat tool-call rows

`agent_events::BufferingObserver` buffers each `AgentEvent::HarnessToolCallObserved`
of a seat task with its attempt and item, and `emit_agent_events`, the one
emission site, writes it as an `agent_tool_call_observed` frame whose
`harness_tool_call` field is the kernel row (`HarnessToolCall::observation`).
A task records at most `TOOL_CALLS_RECORDED` (256) rows across its attempts and
items, in arrival order, and the emission writes one last frame carrying
`harness_tool_calls_not_recorded`, the number of rows left out, stamped with the
first left-out call's attempt and item. The bound in memory is per buffer, not
per task: each `attempt_loop` has its own `BufferingObserver`, one for a task and
one for each item of a `for_each` task, and a buffer keeps at most 256 rows
across its attempts and only counts the calls past them, so a seat that reports
without end grows no buffer past 256 rows (each at most an id of 256 bytes, a
title of 16 KiB and 8 paths of 4 KiB as received, about 12 MiB of text for a
full buffer). The items' buffers join at the fan-out (`task/fan_out.rs`) when
the batch ends, every item finished (or the first failure under `fail_fast`),
so until then a `for_each` task of n items holds up to n × 256 rows, while its
trace keeps 256: the join is in item order and `emit_agent_events` trims it, so
which rows are kept never depends on the order the items finished in.
Dropping earlier the rows that trim drops would need every earlier item to have
finished, and would not lower the bound while the items run at once; the
buffers stay whole until the join. The run's redacting sink masks and cuts the
row on every run (`nika-runtime-laws`). An
ask's `permit_checked` frame carries the call's `tool_call_id` when the ask
named one, and, like every decision the agent buffer writes, the attempt and
item the row carries, so the two join by task, attempt, item and id. A run
paused at an ask writes the decision, which names the call, before
`workflow_paused`, but the asked call and every call still open then have no
row: the gate ends the verb's read of the turn, so the client's end-of-turn
send never reaches the buffer; calls that ended earlier have their rows before
the pause frame. The rows do not reach `TaskRecord`, the outcome or the expression
fields, and they do not change whether a failed attempt is retried.

A call's image request (`AgentEvent::HarnessImageRequestObserved`) follows its
row and is written as an `agent_image_request_observed` frame whose
`harness_image_request` field is the kernel record
(`HarnessImageRequest::record`). It shares its row's fate under both bounds: a
buffer keeps it only right after the row of the same call, and the emission
writes it only after that call's recorded row, so a call whose row was left out
has no request, and the count of rows left out counts rows only. Like the rows,
requests never reach `TaskRecord`, the outcome or the expression fields. Unlike
them, a request is an effect: its image tool may have billed or drawn. Once the
buffer saw one, recorded or left out with its row, `block_connection_replay`
vetoes the replay of the task's failure as it does after a reported image
operation, `on_codes:` included, and the failure keeps its own code and words
(`tests/harness_retry.rs`: one request, no image, a lost session, one attempt).

## Operator Stop and stopped-call provenance

A genuine caller cancellation and a typed stopped dispatch settle a started task as
`cancelled/operator`, before retry or `on_error:`. Its outcome has a reason, no error
or recovered value, and no successful checkpoint trio. Already incurred spend,
usage, access and binding evidence remain recorded. A mere error code or sentence
never supplies operator control. An ordinary tool failure or authored task timeout
continues through the existing recovery policy; a valid recovered success remains
resume-eligible. Genuinely completed in-flight work keeps its credit.

The run owns one typed stopped-call collection outside task/iteration/agent futures.
Every attempt receives a local child slot; returned and dropped MCP calls forward
their actual call identity and `unknown` or `not_sent` outcome into that parent.
Settlement includes every collected call once and keeps the legacy error-detail
projection when no physical witness was collected. A task timeout and fail-fast
keep their existing drop semantics, including never-started queued items. A started
operator-cancelled task is cancelled, not counted as never-started.

This does not propagate a new cancellation policy to a started child workflow,
force-kill processes, change authored deadlines or grant any execution authority.

## The engine's image tool on a seat

The composer serves every harness seat the engine's tool server
(`harness_seat.rs`: `HarnessSeat::serving_draw` with `nika_harness::DrawServer`
and the image channel the route registry names for the seat, and
`witnessing_reads` with `nika_builtin::witness::scope_attempt_witness` over a
witness of the read's own, so a reference read's fs decision is journaled
when the draw judges it, once), and dispatch
threads a task's `images.draw` into `AgentImages::with_draw` (its model a
literal, its `max` 1 when absent). The agent buffer keeps the engine's own
`nika.draw` request record wherever it falls, past the rows' bound too: it
follows no row (`agent_events.rs`, `served_by_the_engine`).
