# Crate spec — `nika-dataflow`

| | |
|---|---|
| Status | **ADMITTED 2026-08-25** for v0.115 — one signed-off replacement commit carries the descent, compatibility repair, immutable run-start dataflow, and all 12 gate proofs. This is a descent, not a new design: the code shipped and was tested inside `nika-runtime` before it moved. |
| Layer | L0 — the mechanical sort for pure evaluation: zero I/O, zero async, zero clock |
| Design | The run's **dataflow**: what a task record IS, and how a value referencing those records resolves. |
| LOC budget | ≤4,000 production LOC (actual 1,316 by `check-crate-size.sh`), ≤6,000 hard cap |
| File cap | ≤1,500 LOC (largest: `expr.rs`, 1,176 lines) |
| Function cap | ≤100 lines |
| License | `Apache-2.0` · Edition 2024 · `publish = false` |
| Extraction source | `crates/nika-runtime/src/{expr.rs,jq.rs,record.rs}` + the four evaluation variants of `RuntimeError` |
| NIKA codes | `NIKA_1712` (`ValueBound`: a value over a rehearsal room's bound, engine-internal and the same on the wire, never a Spec code) — `DataflowError` keeps the engine-internal `NIKA_1702`/`NIKA_1703` it always carried (the range names the CLASS, not the crate) and speaks the spec-plane `NIKA-VAR-001` · `-002` · `-004` · `-005` · `-006` on the wire |

---

## 1. Purpose

Two questions live here, and they are one question:

- **What a task record IS** (`record`) — `TaskStatus` · `TerminalCause` ·
  `TaskErrorRecord` · `TaskRecord`, the spec-13 transition law (`legal`),
  the failure-cause triage (`failure_cause`), the Outcome IR
  (`outcome_json`) and the canonical value→string rendering
  (`render_value`).
- **How a value referencing those records resolves** (`expr` · `jq`) —
  `Scope` and its `${{ }}` island rendering (`render` · `render_json`),
  `cel-subset/0.1` gate evaluation (`eval_when` · `resolve_expr`), and
  `output:` named jq bindings (`eval_binding`).

They descend together because they are not separable: `expr` projects a
`TaskRecord` into the CEL object a `${{ tasks.x.output }}` island reads, and
renders values back out through `record::render_value`. A seam between them
would cut a single concept in half.

## 2. What it does NOT own

The **executor** stays in `nika-runtime`: waves, dispatch, settlement, the
event stream, retry/timeout, `on_error:`, the unwind lane, and every effect
seam. This crate is asked a question and answers with a value; it never
schedules, never emits, never waits.

`TaskRecord::harness_media` carries the runtime's observed ACP image evidence
beside the task result. It does not replace text output, enter the Outcome IR,
or become an expression field. Receipt, storage and failure facts remain
distinct; [runtime](nika-runtime.md) owns their settlement and storage effects.

The split point is exactly that seam: everything above it answers *what does
this value resolve to*, everything below answers *when does it run and what
happened*.

`TIMEOUT_CODE` sits here, beside `failure_cause` — the triage that READS it
— and `nika-runtime::task` re-exports it at its historical path so the
producer (the timeout race) and the classifier keep naming ONE constant.

## 3. Why the descent happened

`nika-runtime` reached its 15,000 prod-LOC wall — measured 14,994/15,000
(issue #1203), with a written PR unable to land because the *merge* crossed
at 15,020 even though branch and `main` were each green alone. The L3
orchestrator is the crate every feature lands in, so it is the crate that
hits the wall first.

The evaluation half was the cleanest candidate. Before the move it had
exactly **three** intra-crate edges — `crate::errors::RuntimeError`,
`crate::task::TIMEOUT_CODE`, and `expr → record` (internal to the trio) —
against **ten-plus** for the next candidate cluster (approval / pause /
resume / recover, which is woven through `task`, `settle`, `integrity`,
`agent_events`, `proof`, `witness` and `stamp`). It also needs nothing from
the runtime: no `EventSink`, no clock, no compose ladder, no session state.

This follows the same descent shape as `nika-proof`, `nika-dap`,
`nika-cap`, and `nika-secret`. The pattern: find the module the
wall-crate merely *hosts* rather than *owns*, give it its own crate,
re-export for compat.

**Result:** under the corrected production-LOC gate carried by this admission,
`nika-runtime` moves from **14,787 → 14,053** LOC (−734). The historical
14,994 measurement came from the counter defect repaired in the same wave;
the current numbers are derived from the self-tested counter over this tree.

## 4. Public surface

```rust
pub enum DataflowError { UnresolvedTemplate · WhenUnsupported · CelEval · OutputBinding · ValueBound }
impl DataflowError { spec_code() · wire_message() · from_cel() }
impl NikaErrorCode for DataflowError    // NIKA_1702 · NIKA_1703 · NIKA_1712

#[non_exhaustive] pub struct Scope<'a> { /* private authority + context fields */ }
impl Scope<'_> { workflow_with_value_authorities() · with_task_context() · with_value_bound() · with_run() · authority/context accessors · value_bound() · run() · resolve_expr() }
#[non_exhaustive] pub struct ValueBound    // new(limit) · limit() · crossed()
pub fn expr::{render, render_json, eval_when}
pub fn jq::eval_binding
pub fn jq::guarded                       // one evaluation on a stack segment of its own
#[non_exhaustive] pub struct jq::{Guarded, Segment}   // Segment::ctx()

// the isolation seam (§6, "Where a run-time evaluation happens")
pub trait jq::JqIsolation: Send + Sync { fn answer(&self, request: &[u8], cancel: &JqCancel) -> Result<Vec<u8>, JqNoAnswer>; }
pub fn jq::{isolate, is_isolated, answer_isolated}
pub fn jq::{eval_run_binding, answer_binding}          // a binding as request bytes, and its answer
pub struct jq::{JqCancel, JqCancelOnDrop}              // new · bounded · cancel · is_cancelled · is_cancellable · within · watch · release · scope · current · on_drop
pub const jq::{JQ_HELPER_READY, JQ_HELPER_PROTOCOL}; pub fn jq::jq_helper_ready(identity: &str) -> Vec<u8>;
pub fn jq::{read_jq_frame, write_jq_frame, serve_jq_requests}

#[non_exhaustive] pub enum TaskStatus · TerminalCause
#[non_exhaustive] pub struct TaskRecord · TaskErrorRecord
pub const fn legal
pub const TIMEOUT_CODE
pub fn record::{failure_cause, outcome_json, outcome_json_with, render_value}
```

`Scope::workflow` and `Scope::workflow_with_secrets` remain empty-namespace
TEST constructors behind the `testing` feature. In production the struct is
`#[non_exhaustive]`, every field is private, and
`workflow_with_value_authorities` is the only root constructor;
`with_task_context` can only layer task/iteration context onto that
authority-bearing value. A downstream crate therefore cannot forge or mutate
an empty-authority scope with a literal. The public compile-fail example and
API snapshot pin that FCI-002 boundary.

A rehearsal room hands its run a `ValueBound`: every string `render` builds
and every value `render_json` builds (a CEL list included) is counted where
it is built, and one over the bound is refused (`DataflowError::ValueBound`,
NIKA-1712), its size kept as the bound's first crossing for the room to
report. A scope without a bound builds as before.

## 5. The seam did not move

`nika-runtime` keeps source-compatible `TaskRecord`, `TaskStatus`,
`TerminalCause`, `TaskErrorRecord` and `legal` wrappers at their historical
`nika_runtime::…` paths. The wrappers preserve exhaustive matches and error
field literals, while `RunOutcome` converts from the canonical dataflow record
once. Internally `crate::{expr,jq,record}` remain aliases, and the runtime converts the dataflow-owned error
back into the four historical `RuntimeError::{UnresolvedTemplate,
WhenUnsupported,CelEval,OutputBinding}` variants. Their constructors, pattern
matching, fields, `Display`, `Diagnostic`, `spec_code()` and `nika_code()`
remain intact. `RuntimeError::from_cel` still exists and delegates.

The wire form a consumer sees (`tasks.X.error.code`, `on_codes:` filtering,
the run report) is byte-identical to before the descent.

`TaskErrorRecord.details` (2026-09-28) carries a verb's typed facts beside its
message: the spec error object's optional `details` object (`nika:fetch`: the
received `status_code`, the declared `accepted` set). `new` leaves it absent,
and `detailed` keeps only a non-empty object. `to_value` adds the `details` key
only when present, so an error without details keeps its exact historical bytes
in `tasks.X.error`, in the terminal outcome payload (`error`, `recovered_from`)
and in the trace; with details, all of them carry the same object. The conversion and
public-construction tests in `crates/nika-runtime/src/errors.rs` prove both
directions of the compatibility seam: dataflow errors map to the old variants,
and downstream code can still construct and match those variants directly.

## 6. Gates

| Gate | Verdict |
|---|---|
| 1 SPEC | ✅ this document |
| 2 TDD | ✅ inherited — the tests were written RED before the code, in `nika-runtime`, and moved with it (`git mv`, history preserved) |
| 3 IMPL | ✅ production LOC under the crate cap; expanded unit suite passes |
| 4 CLIPPY | ✅ 0 warnings, `--workspace --all-targets` |
| 5 MUTATION | ✅ 98% killed — 82/83 viable mutants caught by `check-mutation-floor.sh nika-dataflow` (2026-08-25); `docs/mutation/nika-dataflow-2026-08-25.txt` records the exact source+harness closure digest, reproducibly checked by `scripts/ci/check-dataflow-mutation-evidence.sh` |
| 6 PROPERTY | ✅ 512 generated cases — two proptests at 256 cases each cover total template rendering and deterministic/reparseable canonical values |
| 7 BENCHMARKS | N/A — CEL evaluation over a `BTreeMap` scope; the hot path is the verb, not the render |
| 8 DOCS | ✅ every public item documented, `# Errors` on every fallible door |
| 9 CANARY | N/A — this is a pure member split; existing runtime workflow tests exercise `${{ }}`, `when:`, and `output:` end to end |
| 10 PARITY | ✅ deterministic pre/post differential probe covers record projection with non-null timestamps, transitions, outcome/canonical rendering, value namespaces/loop locals, CEL, jq, the real over-16-MiB path, and all four runtime error wrappers |
| 11 REVIEW | ✅ three independent parallel audits completed; all P1 blockers repaired in the replacement |
| 12 ATOMIC | ✅ one signed-off replacement commit carries the admission, repair, 12-line ledger, totals, WIP removal, and regenerated status projection |

### Layer placement and ADR-027 fanout

The mechanical sort in `crate-layer-registry.md` is decisive: a pure, sync,
zero-I/O evaluator is L0. Five sibling dependencies exceed ADR-027's default
fanout of three, so the manifest uses that policy's explicit
`L0-DEP-FANOUT-EXEMPT` record instead of relabelling pure logic as an L1
effect. Each edge is part of the one dataflow concept: record values
(`nika-types` + `nika-cap`, which canonically owns `Permits`), island/CEL
evaluation (`nika-tmpl` + `nika-cel`), and canonical error identity
(`nika-error`).

The jq seam installs natives through one typed `nika-cap` policy. It refuses
`env`, diagnostic output (`debug`/`stderr`), and process control
(`halt`/`halt_error`); it replaces the accepted clock/timezone natives with
pure definitions over the run-start value supplied by the effect-owning caller
(timezone projection is deterministic UTC because the language grants no
host-timezone authority). Any escaped halt becomes `NIKA-VAR-004` without
calling the upstream process-exiting unwrap helper. A runtime error keeps jq's
message within `nika_cap::jq_error_within_bound` (nika-cap spec §3.4), as
`nika:jq` does: jq quotes the value it failed on whole. Public-behavior tests
enumerate this effect surface and drive the real rendered-size ceiling.

### Where a run-time evaluation happens: the isolation seam

A process may register one `jq::JqIsolation` (`jq::isolate`). The run-time
evaluation sites then send each evaluation to it as bytes
(`jq::answer_isolated`): an `extract:` binding (`jq::eval_run_binding`, called by the runtime's settle pass), the
`nika:jq` builtin and the `mode: jq` extraction of `nika:fetch` (both in
`nika-builtin`). The other side answers with the same evaluator
(`jq::answer_binding`, `nika_builtin::data::jq_request`), so values, errors
and their words are those of the in-process evaluation. A process that
registers nothing evaluates in process, as before. The `nika` binary
registers a pool of helper processes at start (`nika_exec_runner::JqPool`,
[exec-runner](nika-exec-runner.md) §3.7); a library use of the SDK and the
test binaries register nothing unless a test does so in a child of its own.
The transform verifier of `nika-compile-cognition` evaluates in its own
process, without the seam. The trial runs of `nika compile` (the rehearsal
room of `nika-service-execution`) are runs: their `extract:` bindings are
run-time evaluations, and use the pool when one is registered.

**Why a process-wide registration, and not a kernel trait.** Where jq runs is
decided once per process, by the binary (L4) at start, and does not vary
between the runs of that process. The sites that consult it are synchronous
evaluators in three crates at three layers (this L0 crate, `nika-builtin`
L1.5, and the runtime's binding settle pass, which calls
`eval_run_binding`). A kernel capability trait would be threaded through each
of those call paths and carried by every run, to express a choice no run
makes, and two runs of one process could then be handed different
evaluators. The registration is a `OnceLock`: the first registration holds
for the life of the process, a second one is refused (`isolate` returns
`false`), and every run of the process evaluates the same way. A test that
registers an isolation therefore does so in a child process of its own.

**This L0 crate does no I/O for the seam.** It defines the trait, the
request and answer encodings (`eval_run_binding`, `answer_binding`), the
frames (a payload's length in 8 bytes, big-endian, then the payload), the
ready line a helper writes first (`jq_helper_ready`: the protocol's words and
version, `JQ_HELPER_PROTOCOL`, then the engine's version and build, so a pool
can refuse a helper of another engine) and the cancellation an evaluation listens to
(`JqCancel`). It opens no file, pipe or process, spawns no thread and reads
no clock: `read_jq_frame`, `write_jq_frame` and `serve_jq_requests` read and
write only the handles their caller passes (in the helper mode, the binary's
own stdin and stdout). The isolation that starts, feeds and reaps processes
is `JqPool`, in the L1 effect crate `nika-exec-runner`.

**Cancellation.** An evaluation listens to the `JqCancel` current on its
thread. A caller that may abandon it (a `nika:jq` or `mode: jq` evaluation,
whose future a task's timeout or a run's cancellation drops) runs it in
`JqCancel::scope` and holds `JqCancel::on_drop`. One evaluation listens to a
`JqCancel` at a time: a second `JqCancel::watch` before the `release`
replaces the stop the first one kept, so each `nika:jq` and `mode: jq` call
makes a cancellation of its own. Outside any scope the
current cancellation is one nothing can cancel
(`JqCancel::is_cancellable` is false): an `extract:` binding is evaluated
there, after its task's attempt, and an isolation must never make it wait
for a helper, since its thread may be the one the timers that would free a
helper run on. No caller is left to abandon such an evaluation, so it carries
the time it may run (`JqCancel::within`): five minutes outside any scope, or
what `JqCancel::bounded` states. An isolation closes its helper then and
answers `JqNoAnswer::TimedOut`. A cancellable one carries no time: its task's
`timeout:` ends it. In a process that registered no isolation (a library use)
nothing bounds the time of an evaluation, except where its caller counts its
terms: `Segment::ctx_within` takes the `Steps` one evaluation may enter, and
past them it stops as it does at the end of the stack
(`JqEvalBound::TooLong`). The verifier of a proposed transform is that caller;
no run of a workflow is.

### The stack one jq evaluation runs on

jaq evaluates by recursion and has no limit of its own: a definition or a
closure that calls itself without end, or a recursion as deep as its input,
ran until the thread's stack ended and the process with it. The bound on a
program's text (`nika_cap::jq_program_bound`) cannot see such a program: it
is short. `jq::guarded` runs one evaluation on a stack segment of its own
(16 MiB, on the calling thread), and `Guarded`, the data kind a filter is
compiled over, checks the stack left each time jaq enters a term. Under
1 MiB left, the evaluation unwinds to the guard, without a panic hook or a
line of output, and the caller gets `nika_cap::JqEvalBound`.
`eval_binding` reports it as `NIKA-VAR-004` (`output binding `x` · jq
evaluation stopped — …`).

The guard is the engine's one: `nika-builtin` (`nika:jq`, the `jq:`
extraction of `nika:fetch`, the isolated helper) and
`nika-compile-cognition` (the transform verifier) run their own filters
under `jq::guarded` and depend on this crate for it. A test of this crate
walks every `crates/*/src` and fails when a source names jaq's unguarded
data kind outside the four files known to be safe (the checker, which only
compiles, and three test modules), or when a source other than the guard
and the test module that measures its cost names jaq's data-kind trait or
its lookup trait: a filter compiled over a second data kind would run with
no check.

Exception to this crate's public surface, recorded here: `Guarded`,
`Segment::ctx` and the unnamed type behind `Guarded`'s lookup table put
`jaq-core` and `jaq-json` types (`DataT`, `HasLut`, `Lut`, `Vars`, `Ctx`,
`Val`) in the covered API of an L0 crate. The other two evaluators compile
filters of their own, with natives of their own, and a filter is checked
only if it is compiled over the guard's data kind and run in a context a
`Segment` built: the kind and that one constructor have to be public, and
jaq's traits come with them. Nothing else is: the lookup-table type is
`pub` because the language requires it of a public kind's data, no path
names it outside the guard's module, and the size of the segment is
private. All three are `#[non_exhaustive]` with private fields, so only
`guarded` makes a `Segment` and only a `Segment` makes a context. A jaq
release that changes one of those types moves this surface and the three
evaluators together; workspace crates are its only callers.

It adds one external edge, `stacker` (already pinned by the workspace for
the engine's own deep recursions). The segment is memory mapped for the
call on the calling thread: nothing is spawned, no file, socket or clock is
touched, and this crate keeps `unsafe` forbidden, so the L0 sort (pure,
sync, zero I/O) holds. The stop is an unwind: the crate refuses to compile
with `panic = "abort"`. A segment that cannot be mapped is `stacker`'s
panic, not a typed failure.

What is checked is the stack left at the entry of each term, and nothing
else. A program can still end the process by building a structure nested
deeper than the stack can release; evaluation time and memory are not
bounded here either.

## 7. Related

- `docs/crate-specs/nika-secret.md` — the closest descent precedent (same crate, same wall)
- `docs/crate-specs/nika-runtime.md` §2 — the executor that consumes this
- spec `04-variables.md` §task output reference — the record this crate defines
- spec `05-errors.md` §142 — why an engine-internal code must never reach `tasks.X.error`
- issue #1203 — the wall that forced the descent

## Numeric conversion cardinality

Named output bindings install the runtime builtin's own std shadows,
`nika_cap::JQ_STD_SHADOWS` (nika-cap spec §3.4): the same `tonumber` and the global `scan`, which
bindings lacked before. Their tests run the shared probe set `nika_cap::JQ_STD_SHADOW_PROBES`.

`tonumber` preserves a finite numeric input or parses one finite numeric value from a text
input. Empty or whitespace-only text, several JSON values in one text, non-numeric values, NaN
and the infinities (an overflowing text such as `1e400` included) fail with a named error; an
enclosing aggregate cannot silently omit or double-count that operand, and no predicate,
comparison or sort reads a non-finite one. An explicitly authored `try` or `?` still controls
error handling. `fromjson` retains its stream semantics and still reads non-finite values.
This correction does not promise arbitrary decimal arithmetic or a field name in the generic
error; typed numeric laws remain responsible for those contracts.
