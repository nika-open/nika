# Crate spec — `nika-event`

| | |
|---|---|
| Status | **ADMITTED 2026-05-24** (`d009b1dd8`) · was **L0 admission target** (event chronicle surface · foundational) |
| Layer | L0 — pure · zero I/O · zero async · `Send + Sync` |
| Design | Caller-supplied id + timestamp (L0 never reads a clock) · `#[non_exhaustive]` taxonomy · object-safe `Emitter` trait |
| LOC budget | ≤800 src (actual ~462 · kind ~103 + event ~105 + emitter ~118 + error ~71 + lib ~65) |
| File cap | ≤2,500 LOC each (max 118 · well under) |
| Function cap | ≤100 lines each (all small) |
| Crate version | tracks workspace |
| License | `AGPL-3.0-or-later` |
| Edition | 2024 |
| Publish | `false` — foundation crate (ADR-017) |
| NIKA codes | NIKA-801..802 (`Category::Observability`) |

---


## Paged item event

`EventKind::TaskItems` is the additive `task_items` wire event. It belongs to
`EventClass::Task` and is neither terminal nor failure. Its fields carry a
task id, zero-based page index and whole item rows as JSON array text. The
terminal closes the page set with counts, as specified in spec 17. The event
itself changes neither execution state nor spend.


## 1. Purpose

`nika-event` is the **engine runtime chronicle surface**. It provides the
canonical event envelope ([`Event`]), the closed-but-extensible taxonomy
([`EventKind`]), and the object-safe sink trait ([`Emitter`]) with two L0
implementations (`NoOpEmitter`, `InMemoryEmitter`).

Every downstream verb path (`infer · exec · invoke · agent`) and the
workflow/task lifecycle emit events through this surface. Keeping it at L0
(pure values · caller supplies id + timestamp) makes the entire chronicle
deterministic and trivially testable — the clock is an **L1** effect
(`nika-clock`), never read here.

**Domain boundary** · this is the *engine* chronicle (runtime events). The
*studio* keeps a separate chronicle in its own private tree, disjoint per
`journal-storage-tiers.md` — they share the NDJSON serialization spirit but
have disjoint taxonomies. Do not conflate.

---

## 2. Public API

```rust
// kind.rs
#[non_exhaustive] pub enum EventKind {
    WorkflowStarted, WorkflowCompleted, WorkflowFailed,
    TaskScheduled, TaskStarted, TaskCompleted, TaskFailed, TaskSkipped,
    VerbInvoked, ToolInvoked, CheckpointWritten,
    // 2026-06-11 cohort (§4bis · additive)
    TaskRetrying, TaskCancelled, WorkflowCancelled,
    CostIncurred, InferChunk, PermitChecked,
}
#[non_exhaustive] pub enum EventClass {
    Workflow, Task, Dispatch, Durability, Cost, Stream, Security,
}
impl EventKind {
    pub const fn as_str(&self) -> &'static str;   // snake_case wire slug
    pub const fn is_terminal(&self) -> bool;       // completed | failed | cancelled
    pub const fn is_failure(&self) -> bool;        // failed only — cancelled is NOT
    pub const fn class(&self) -> EventClass;       // the 7-class coarse partition
}

// event.rs — consuming builder, all fields pub for downstream projection
#[non_exhaustive] pub struct Event {
    pub id: EventId, pub timestamp: Timestamp, pub kind: EventKind,
    pub run: Option<RunId>, pub correlation: Option<CorrelationId>,
    pub fields: Vec<KeyValue>,
}
impl Event {
    pub fn new(id, timestamp, kind) -> Self;
    pub fn with_run(self, RunId) -> Self;
    pub fn with_correlation(self, CorrelationId) -> Self;
    pub fn with_field(self, KeyValue) -> Self;
    pub fn with_fields(self, Vec<KeyValue>) -> Self;
}

// emitter.rs — object-safe (Vec<Box<dyn Emitter>> fan-out)
pub trait Emitter: Send + Sync {
    fn emit(&self, event: Event) -> Result<(), EventError>;
}
pub struct NoOpEmitter;                 // drops every event, never fails
pub struct InMemoryEmitter;             // unbounded() | bounded(cap) · len/is_empty/drain

// error.rs
#[non_exhaustive] pub enum EventError {
    SerializationFailed { detail: String },   // NIKA-801 (future I/O emitters)
    BufferFull { capacity: usize },            // NIKA-802 (bounded InMemory)
}
```

---

## 3. Forward-compat invariants (Gate 12)

- `EventKind` is `#[non_exhaustive]` — variants added on MINOR (downstream
  `match` carries `_`). Per `no-legacy-no-back-compat.md` Class 1.
- `Event` is `#[non_exhaustive]` with a `new()` constructor (Invariant #19).
- `EventError` is `#[non_exhaustive]` (Invariant #25 · error enums from day one).
- `EventKind::as_str()` slugs are **wire-stable** (snapshot-locked · `tests/`).
- `Emitter::emit` returns `Result` so I/O-backed emitters (higher layers)
  reuse the exact contract — additive, no break.

---

## 4. The 12 gates

| Gate | Status | Evidence |
|---|---|---|
| 1 SPEC | ✅ | this file |
| 2 TDD | ✅ | `tests/event_contract.rs` · 22 integration + 5 doctests |
| 3 IMPL | ✅ | ~462 LOC src · compiles · zero `.unwrap()`/`.expect()` in src |
| 4 CLIPPY 0 | ✅ | `cargo clippy --workspace --all-targets -- -D warnings` GREEN |
| 5 MUTATION ≥90% | ✅ | `cargo mutants -p nika-event` · 20/21 caught = **95.2%** (1 equivalent mutant: `unbounded()` ≡ `Default::default()`, documented in `emitter.rs`) |
| 6 PROPERTY | ✅ | 4 proptest properties (as_str non-empty · terminal-implies-workflow · bounded never exceeds cap · unbounded accepts N) |
| 7 BENCHMARKS | N/A | pure value types · no hot path (justified) |
| 8 DOCS | ✅ | `RUSTDOCFLAGS=-D warnings cargo doc --no-deps` 0 warnings · every pub item documented |
| 9 CANARY E2E | N/A | L0 types · no `.nika` runtime surface (justified) |
| 10 PARITY | N/A | no standalone brouillon `nika-event` crate · event types embedded in the brouillon engine monolith (`tools/nika-engine/src/event/`) · taxonomy is **post-brouillon canonical** (4-verb model D-2026-05-22-N18) · CRAFT-fresh per ADR-001 (justified exemption) |
| 11 REVIEW SWARM | ✅ | 3-agent parallel (spn-nika:code-reviewer + spn-rust:rust-pro + feature-dev:code-reviewer) |
| 12 ATOMIC | ✅ | 1 commit · Nika 🦋 trailer |

---

## 4bis. Vocabulary cohort 2026-06-11 — contract closure (additive)

Six kinds + the `EventClass` coarse classifier landed as a MINOR-additive
cohort, closing the vocabulary over the `nika-cli` display contract (the
contract NAMED `cost_incurred`/`infer_chunk` verbatim in §3.3 and required
`retrying`/`cancelled` states in §3.1 that no event could express — UI
states must be ⊆ event-expressible states):

| Kind | Slug | Why |
|---|---|---|
| `TaskRetrying` | `task_retrying` | §3.1 `↻` — attempt failed, retry scheduled (`attempt`/`max_attempts`/`delay_ms` fields · the runtime stamps the chosen backoff) |
| `TaskCancelled` | `task_cancelled` | §3.1 `◼` — a decision, not a defect (NOT `is_failure`) · the runtime emits it for an upstream-failure cascade (spec 03 default gate); a task `timeout:` is a FAILURE (`NIKA-TIMEOUT-001`), never a cancellation |
| `WorkflowCancelled` | `workflow_cancelled` | terminal-not-failure (joins `is_terminal`) |
| `CostIncurred` | `cost_incurred` | §3.3 verbatim — the live `~$` meter refold driver (`tokens`/`usd` deltas) |
| `InferChunk` | `infer_chunk` | §3.3 verbatim — streaming output delta (`delta` field) |
| `PermitChecked` | `permit_checked` | the `permits:` boundary observable at runtime (`gate`/`subject`/`decision`) — ADR-092's audit moat |

Cost shape law: `cost_incurred` carries SPEND (deltas a meter folds);
`task_completed` carries OUTCOME — consumers never double-count.

`EventKind::class()` → `EventClass` (Workflow · Task · Dispatch ·
Durability · Cost · Stream · Security · Agent · `#[non_exhaustive]`):
renderers and routers branch on the stable classes instead of every
variant. Tests pin: the full slug wire table (serde ↔ `as_str` FCI-003) ·
the classification partition · the contract-named slugs verbatim ·
cancellation ≠ failure. Mutation on `kind.rs`: 7 caught / 1 unviable
(100% viable-kill).

## 4ter. Agent-loop cohort 2026-06-12 — the loop's observable mind (additive)

Five kinds + the `EventClass::Agent` class (ADR-096): every internal
DECISION the `agent` verb takes is event-expressible. The L2 loop reports
through its `AgentObserver` seam; the L3 runtime maps payloads onto these
kinds 1:1 (INV-024 — the adapter is the ONE emission site). Per AgentOps
(arXiv:2411.05285), agent traces must expose decisions, not just I/O.

| Kind | Slug | Why |
|---|---|---|
| `AgentToolsSelected` | `agent_tools_selected` | the per-turn routing decision (`offered`/`universe`/per-source counts — the MCP-Zero-style active-discovery surface) |
| `AgentNudge` | `agent_nudge` | a bounded Reflexion corrective was injected (`reason` · `repeated_actions`/`error_streak`) |
| `AgentStalled` | `agent_stalled` | the no-progress stop's evidence (`period`/`repeats` — the TRAIL repetitive-action class) rides IN the trace; diagnostic, NOT `is_failure` (the task event carries the verdict) |
| `AgentComposeChecked` | `agent_compose_checked` | an `agent:compose` draft got its static verdict (`valid`/`violations` — generation is not permission) |
| `AgentBudgetCheckpoint` | `agent_budget_checkpoint` | per-turn spend snapshot — the curve is observable mid-run, not just at the end |
| `AgentImageObserved` | `agent_image_observed` | one received harness image as bounded metadata (`harness_image`) — never inline bytes, permission evidence or a verified peer file |
| `AgentImageFolderRead` | `agent_image_folder_read` | what the read of a harness seat's session folder found, once per attempt and before its images (`harness_image_folder`: state, counts, the first 16 skipped entries) — never a path, a session id or a home |
| `AgentImageRequestObserved` | `agent_image_request_observed` | one call a harness seat reported that its route's recognizer reads as an image request, right after that call's row (`harness_image_request`: the masked text the seat reported, its size, whether the bound cut it, whether it appears in a sent prompt) — the seat's own report, never the prompt its image model received, never in a task's value |
| `AgentToolCallObserved` | `agent_tool_call_observed` | one tool call a harness seat reported, asked or not (`harness_tool_call`), or the task's count of reported calls past its bound (`harness_tool_calls_not_recorded`) — the adapter's own report, never a decision or proof that every call was reported |
| `AgentSessionOpened` | `agent_session_opened` | the session an attempt of an `agent:` task opened with an agent application, written when the application answers the opening with its id and before the first prompt (`harness_session`: exactly `schema` and `session_id`) — never a decision or proof of what the session did |

## 5. Consumers (downstream)

- **L2 verb crates** (`nika-verb-*`) — emit `VerbInvoked` / `ToolInvoked` at
  exactly 1 site per verb path (Invariant #24).
- **L3 runtime** — emits the workflow + task lifecycle.
- **Future `nika-connectome`** — ingests events for the chronicle/recall split
  (the engine chronicle projects into the Connectome's RDF substrate; raw
  payloads stay hashed per sovereignty Rule 1).

## The stopped calls on the settlement

`settlement::RunSettlement::stopped_calls` lists every call the run stopped
waiting for (the operator's Stop, a task `timeout:`), in task order,
whatever its task settled as: failed, continued past it (`on_error: skip`)
or recovered. Each item is a closed `StoppedCall` (`task`, `tool`,
`call_id`, `outcome` = `StopOutcome::{Unknown, NotSent}`, serialized
`unknown` · `not_sent`), read from the task error's `details.stopped_call`.
The list rides the serialized settlement (the resident's terminal event and
job) and is omitted when empty. The terminal frame's flat fields do not
carry it: each task's own frame and error record do.

## Terminal outputs companion fields

`settlement::{OUTPUTS_FIELD, OUTPUTS_BYTES_FIELD, OUTPUTS_WITHHELD_FIELD,
OUTPUTS_KEPT}` name the bounded resolved-output projection beside the terminal
settlement. Exactly one companion is emitted by the normal close: `outputs`
is a complete compact JSON object up to 65,536 bytes; `outputs_bytes` records
the exact larger size without payload; `outputs_withheld: true` withholds the
whole map. An older terminal may have none. These fields do not alter
`RunSettlement`, the run state, ledger or authority.

## Harness image observation cohort

`AgentImageObserved` / `agent_image_observed` adds a diagnostic Agent-class kind
for bounded received-image metadata. It is neither terminal nor a failure and
never substitutes for permission evidence. The serde/slug mapping, ALL census
and class partition include it. The runtime's existing agent observer adapter
owns emission; spec 17 defines its attempt/iteration and terminal-count contract.

## Harness tool-call observation cohort

`AgentToolCallObserved` / `agent_tool_call_observed` adds a second diagnostic
Agent-class kind: one row per tool call a harness seat reported in its turn,
with no terminal count, since nothing in the journal can show that a seat
reported every call. It is neither terminal nor a failure and never stands for a
`permit_checked` decision. The serde/slug mapping, ALL census and class
partition include it. The runtime's agent observer adapter owns emission;
spec 17 defines the row, its bounds, its masking and the per-task cap row.

## Harness image folder read cohort

`AgentImageFolderRead` / `agent_image_folder_read` adds a third diagnostic
Agent-class kind: one frame per attempt of a task that declares `images:` on a
seat whose images are read from its session folder (Antigravity), written
before any image of that folder. It says whether the folder was read or why
not, with its counts and its first skipped entries, whose names the run's sink
masks by the tool-call id rule. It is neither terminal nor a failure. The
serde/slug mapping, ALL census and class partition include it. The runtime's
agent observer adapter owns emission; spec 17 defines the record and its
invariants.

## Harness session cohort

`AgentSessionOpened` / `agent_session_opened` adds a fourth diagnostic
Agent-class kind: one frame per session an attempt of an `agent:` task opens
with an agent application, on every seat, written when the application answers
the opening with the session's id and before the first prompt. Its
`harness_session` is a compact JSON object with exactly two keys, `schema`
(`nika/harness-session@1`) and `session_id`: the id under the receive bound of a
tool call's id, which the run's sink masks by the same id rule. An attempt
refused before its session opened writes none. It is neither terminal nor a
failure. The serde/slug mapping, ALL census and class partition include it. The
runtime's agent observer adapter owns emission; spec 17 §Harness sessions
defines the record.

## Harness image request cohort

`AgentImageRequestObserved` / `agent_image_request_observed` adds a fifth
diagnostic Agent-class kind: one frame per reported call that the recognizer of
the seat's route reads as an image request (`codex.image_generation`,
`antigravity.image_subagent`, `antigravity.generate_image`), written right
after that call's `agent_tool_call_observed` row and only when the row is
recorded. Its `harness_image_request`
(`nika/harness-image-request-observation@2`) holds the text the seat reported
for the call, bounded to 32 KiB as received (its `…` included, 256 KiB of
request text per attempt) and masked by the run's sink, its size as sent,
whether it appears in a prompt the engine sent, whether as whole lines of one
(`verbatim`) and how much of it one holds from a line's start
(`matched_prefix_bytes`). For the image tool's call it also holds the
reference images the call names in the session directory, as session paths
masked by the sink (`references`), and the count of the others
(`references_more`, `references_outside`); the three are `null` when the
recognizer reads no references. It is evidence, never the prompt an image model
received, and never part of a task's value. It is neither terminal nor a
failure. The serde/slug mapping, ALL census and class partition include it. The
runtime's agent observer adapter owns emission; spec 17 defines the record, its
bound, its masking and its join.
