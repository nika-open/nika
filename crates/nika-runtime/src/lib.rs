// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika-runtime` — the L3 orchestrator (the first L3 crate).
//!
//! Executes one **checked** workflow wave-by-wave through the four verb
//! crates, emitting the canonical event stream. v2 implements the v0.1
//! task pipeline of `nika-spec` 03/04/05 — gates · result records ·
//! `with:` · `retry:` · `timeout:` · `on_error:` · `for_each:` ·
//! `on_finally:` — with bounded intra-wave concurrency. Spec:
//! `docs/crate-specs/nika-runtime.md`.
//!
//! ## Invariants
//!
//! - **Audit-before-run** · a dirty [`CheckReport`] is `NIKA-1700` ·
//!   never executes (spec §3). Under a declared `permits:` block the
//!   report must also MATCH the workflow bytes — the run-start boundary
//!   re-derivation (permits-fit · trifecta) refuses a hand-built clean
//!   report with `NIKA-1707` (the fail-closed backstop for library
//!   embedders · the CLI re-checks right before run and never needs it).
//! - **INV-024** · the runtime is the ONE emission site per verb path ·
//!   the verbs stay event-free.
//! - **Schedule is the checker's** · [`CheckReport::waves`] is executed
//!   as given · the runtime never re-sorts (a bad index is `NIKA-1701`).
//! - **Ordered settlement** · tasks within a wave dispatch CONCURRENTLY
//!   (cap = [`RuntimeConfig::wave_parallelism`]) and settle — events ·
//!   records — sequentially in wave order. The event stream is
//!   byte-identical for any cap ≥ 1 under deterministic seams (the
//!   deterministic-reservations pattern · Blelloch et al. `PPoPP` 2012 ·
//!   Calvin SIGMOD 2012 · Kahn 1974).
//! - **Loud expressions** · unresolved `${{ }}` is `NIKA-1702` · a form
//!   outside the v0 subset is `NIKA-1703` (see the private `expr`
//!   module · never a silent literal · never a silently-closed gate).
//!
//! ## Seams (why 6 generics)
//!
//! The agent's tool-definition impl lives in `nika-builtin` and the
//! production clock in `nika-clock` (L1) — the runtime CORE stays
//! seam-generic (zero concrete-effect edge in the DAG executor: the
//! four verbs arrive PRE-CONSTRUCTED, their defaults — model · seams —
//! are envelope concerns the composer resolves before the run). The
//! production composition itself descended here 2026-07-22 (the
//! run-verb 15k wall · compute descends, render stays): [`compose`]
//! wires the real effects into the generic runtime for every embedder,
//! keeping the executor injected (the L4 shim owns it).

#![forbid(unsafe_code)]

mod abort;
mod admit;
#[cfg(test)]
mod admit_resolved_tests;
mod agent_events;
pub mod approval;
mod bags;
pub mod child;
pub mod compose;
pub mod config;
/// The one discovery of a workflow's project connections (ADR-157) and the credential stores a
/// run withholds, re-exported from the `nika-runtime-guard` member (ADR-160) so every
/// `nika_runtime::connections::…` path holds. The seams only the run calls stay crate-private.
pub mod connections {
    pub use nika_runtime_guard::connections::{
        ConnectionMap, WithheldStores, approve_connection, discover_for, discover_for_workflow,
    };
    pub(crate) use nika_runtime_guard::connections::{
        call_connection, encoded_path, fetch_connections, mcp_connections,
        refuse_engine_folder_write, refuse_jail_reach, refuse_mcp_beside_file,
        refuse_store_secrets, refuse_unread_projects, resolve_credentials,
        resolve_secrets_withholding,
    };
}
pub mod cost_choice;
mod dispatch;
mod emit_items;
mod emit_task;
/// What a project's guarded files are approved or held as, kept outside the project, re-exported
/// from the `nika-runtime-guard` member (ADR-160) so every `nika_runtime::guard_ledger::…` path
/// holds. The run's hold and the check against it stay crate-private.
pub mod guard_ledger {
    pub use nika_runtime_guard::guard_ledger::{
        GuardFolder, GuardHome, GuardLock, LedgerError, SealKind, SealRecord,
    };
    pub(crate) use nika_runtime_guard::guard_ledger::{held_refusal, hold};
}
/// The engine's record of closed runs' writes into a project's state folders, kept in its guard
/// folder, re-exported from the `nika-runtime-guard` member (ADR-160).
pub mod state_writes {
    pub use nika_runtime_guard::state_writes::state_record;
}
pub(crate) mod harness_seat;
mod ledger;
#[cfg(test)]
mod media_cost_tests;
#[cfg(test)]
mod media_hold_tests;
mod pause;
/// The proof layer (spec 15) — re-exported whole from the standalone
/// `nika-proof` crate (L0 · the 15k crate-size split), so every
/// `nika_runtime::proof::…` path holds. `ir` stays (the resume projection).
pub mod proof {
    pub use nika_proof::receipt;
    pub use nika_proof::{
        FORMAT_VERSION, HashDomain, SemanticHash, UnknownDomain, canonical, hash_in_domain,
        preimage, semantic_hash,
    };
    pub mod ir;
}
#[cfg(test)]
mod hash_projection_tests;
mod recover;
pub mod resume;
mod retry;
#[cfg(test)]
mod retry_safety_tests;
#[cfg(test)]
mod run_clock_tests;
/// The ONE OS-sandbox selection (ADR-095 Layer 6 · #888) — `pub` because
/// `nika-mcp`'s spawn confinement rides the same decision (L4→L3).
mod settle;
mod settlement;
/// The effects-simulated seams (the `nika test` plane · P0-16) — `pub`
/// because [`SimRuntime`](compose::SimRuntime) names them in its spelling
/// (the `compose::StderrEmitter` precedent).
pub mod simulated;
mod task;
mod trust;
mod unresolved_outputs;
mod usage;
mod workflow_call;
mod world_stop;

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::sync::Arc;

use futures_util::StreamExt;
use nika_check::CheckReport;
use nika_event::settlement::{RunCause, RunSettlement, RunState};
use nika_event::{Event, EventKind};
use nika_kernel::ai::provider::{ProviderInferDyn, ProviderMeta};
use nika_kernel::ai::tool_defs::ToolDefinitionProviderDyn;
use nika_kernel::clock::ClockDyn;
use nika_kernel::http::HttpPostDyn;
use nika_kernel::process::ShellRunDyn;
use nika_kernel::tool_executor::ToolExecuteDyn;
use nika_schema::raw::RawWorkflow;
use nika_schema::types::OutputDecl;
use nika_types::cancel::CancelCtx;
use nika_types::resource::{KeyValue, Value as FieldValue};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::Value;

// ADR-127 · the run's laws live in the member crate; every historical
// path holds through these re-exports.
pub(crate) use nika_runtime_laws::{
    contract, errors, integrity, known_values, origins, run_facts, secret, stamp, unused_answers,
    witness,
};
pub use nika_runtime_laws::{identity, sandbox_select};
// ADR-160 · the run's tool connections and their guard ledger live in the unit's third member;
// the guard has no public path, and the `connections` and `guard_ledger` modules above keep theirs.
pub(crate) use nika_runtime_guard::guard;

use bags::ValueBags;
use known_values::{EnvelopeValues, envelope_values};

pub use admit::{
    TaskSeat, access_pin_refusal, budget_floor_refusal, budget_floor_refusal_bound,
    budget_floor_refusal_bound_over, budget_floor_refusal_remaining, budget_floor_refusal_seated,
    effective_workflow, first_modelless_task, first_unseated_modelless_task, floor_refusal,
    foreign_plan_refusal, harness_agents, modelless_refusal, models_refusal, plan_refusal,
    remaining_cost, required_inputs_refusal, resolve_model_expr, scope_to_task,
    seated_file_credential, seated_on_harness, task_seats, unbounded_breakdown,
};
pub use compose::{
    ProdRuntime, RunSeams, RuntimeCapabilities, SimRuntime, capabilities_of, production_runtime,
    simulated_runtime,
};
pub use config::{RuntimeConfig, project_root_fingerprint};
pub use errors::RuntimeError;
pub use identity::{
    EngineIdentity, MACHINE_PROTOCOL_VERSION, MACHINE_SNAPSHOT_FORMAT_VERSION, engine_identity,
};
pub use nika_builtin::{CreatedFile, WriteOrigin, WriteOrigins};
pub use nika_runtime_laws::samples::{ModelSteps, SampleBook, SampleRefusal, UnusedSample};
pub use nika_verb_invoke::{
    McpConnection, McpPlane, McpPrice, McpReading, McpRunScope, McpTransport, McpUnread,
};
pub use origins::{InputOrigin, input_origins};
pub use pause::WorkflowPause;
pub use run_facts::{MissedSlots, RunFacts, ScheduledForSource};
pub use unused_answers::{AnswerUnused, UNUSED_ANSWERS_FIELD};
// Descended to `nika-dataflow` at the 15k wall — paths preserved. The three
// modules keep their historical `crate::{expr,jq,record}` names so every
// call site inside this crate reads exactly as it did before the move; the
// public types keep their `nika_runtime::…` paths below.
// ADR-130 · the task vocabulary has ONE owner (nika-dataflow); the historical
// `nika_runtime::…` paths are re-exports of it, never a twin.
pub use known_values::{KnownValues, MAX_KNOWN_BYTES};
use nika_dataflow::TaskRecord as DataflowTaskRecord;
pub use nika_dataflow::{DataflowError, ValueBound};
pub use nika_dataflow::{TaskErrorRecord, TaskRecord, TaskStatus, TerminalCause, legal};
pub(crate) use nika_dataflow::{expr, jq, record};
// The shared execution driver (`ServiceExecutionDriver` + `AuthorizedRuntime`
// + the `ChildTrace*`/`Service*` family) descended to `nika-service-execution`
// at the 15k wall; `compose::service_runtime` is the one seam it reads back.
// Descended to `nika-secret` at the 15k wall — paths preserved.
pub use nika_secret::{
    NoSecrets, SecretResolveError, WorkflowSecretResolver, source_is_runtime_resolvable,
};
pub use stamp::{DeterministicStamper, EventSink, Stamper, SystemStamper, VecSink};

/// Composer-owned execution knobs (spec §2).
/// The run's verdict + the result records (spec §2).
#[derive(Debug)]
#[non_exhaustive]
pub struct RunOutcome {
    /// Terminal `WorkflowCompleted` (true) vs `WorkflowFailed`.
    pub ok: bool,
    /// `tasks.<id>` result records for every settled task (spec 04).
    pub records: BTreeMap<String, TaskRecord>,
    /// Workflow `outputs:` resolved from the final records (an output
    /// whose reference no longer resolves is omitted · the verdict is
    /// unchanged · spec §3).
    pub outputs: BTreeMap<String, Value>,
    /// The declared outputs a run that SUCCEEDED could not resolve (#2557), each with why: the
    /// code, the reference and the keys the value does have (`details`). Empty when every output
    /// resolved and when the run did not succeed. No frame carries it, and the verdict never
    /// reads it.
    pub unresolved_outputs: BTreeMap<String, TaskErrorRecord>,
    /// The task ids that settled as ADR-099 cache hits, in settle order
    /// (empty on a fresh run — feeds the `--resume` summary line).
    pub cache_hits: Vec<String>,
    /// `Some` iff the run PAUSED on a blocking `nika:prompt` (ADR-099
    /// rider · run state `paused` · `ok` stays true — a pause is a
    /// decision point, never a failure). The payload the CLI surfaces.
    pub paused: Option<WorkflowPause>,
    /// The `--answer` bindings this run was given and did not use, by task
    /// id, each with why: a `when:` that closed, a task the run did not
    /// reach. Empty when every answer was used and on a run given none. The
    /// verdict never reads it.
    pub unused_answers: BTreeMap<String, AnswerUnused>,
    /// The run's model steps by what answered them, a sample or the run's model, and the
    /// samples it did not serve ([`Runtime::with_samples`]). Counted where each step
    /// answered; no frame carries it.
    pub model_steps: ModelSteps,
    /// Σ of METERED spend across the run (the same fold the terminal
    /// frame carries) · `None` when nothing was priced — absent is
    /// honest, a `0.0` nobody metered is not.
    pub total_cost_usd: Option<f64>,
    /// Leaf executions whose spend is in `total_cost_usd`.
    pub priced_calls: u32,
    /// Leaf executions that carried an unpriced reason (local · mock ·
    /// uncataloged · provider silent) — spend NOT in the total.
    pub unpriced_calls: u32,
    /// Whether the run stopped on `--max-cost-usd` (NIKA-1704).
    pub budget_exceeded: bool,
    /// Whether the operator cancelled the run at a wave boundary (#1353).
    pub cancelled: bool,
    /// The run's settlement — built ONCE at the boundary that ended the
    /// run (ADR-128); `ok` · `cancelled` · `budget_exceeded` and the cost
    /// fields above are its projections, set together by
    /// [`Self::with_settlement`]. Every door reads THIS.
    pub settlement: RunSettlement,
}

impl RunOutcome {
    /// Construct (INV-019 · `new()` on every `#[non_exhaustive]` struct).
    #[must_use]
    pub fn new(
        ok: bool,
        records: BTreeMap<String, TaskRecord>,
        outputs: BTreeMap<String, Value>,
    ) -> Self {
        Self {
            ok,
            records,
            outputs,
            unresolved_outputs: BTreeMap::new(),
            cache_hits: Vec::new(),
            paused: None,
            unused_answers: BTreeMap::new(),
            model_steps: ModelSteps::default(),
            total_cost_usd: None,
            priced_calls: 0,
            unpriced_calls: 0,
            budget_exceeded: false,
            cancelled: false,
            settlement: if ok {
                RunSettlement::new(RunState::Succeeded, RunCause::Normal)
            } else {
                RunSettlement::new(RunState::Failed, RunCause::TaskFailed)
            },
        }
    }

    /// Carry the run's settlement (ADR-128 · ONE site — normal · paused ·
    /// cancelled · budget all flow through) and set its projections: the
    /// verdict (a pause keeps `ok`: a decision point, never a failure), the
    /// cancellation, the budget stop, the metered spend.
    #[must_use]
    pub fn with_settlement(mut self, settlement: RunSettlement) -> Self {
        self.ok = matches!(settlement.state, RunState::Succeeded | RunState::Paused);
        self.cancelled = settlement.state == RunState::Cancelled;
        self.budget_exceeded = settlement.cause == RunCause::Budget;
        self.total_cost_usd = settlement.spend.total_cost_usd;
        self.priced_calls = settlement.spend.priced_calls;
        self.unpriced_calls = settlement.spend.unpriced_calls;
        self.settlement = settlement;
        self
    }
}

/// The L3 executor over the four pre-constructed verbs + the clock seam.
pub struct Runtime<S, T, H, P, D, C> {
    shell: ExecVerb<S>,
    invoke: Arc<InvokeVerb<T>>,
    infer: InferVerb<H>,
    agent: AgentVerb<P, T, D>,
    clock: C,
    config: RuntimeConfig,
    /// Resolves the `secrets:` namespace at run start (MINOR-B). Defaults to
    /// [`NoSecrets`] (every `secrets.X` unbound → NIKA-1702 · fail-closed ·
    /// the prior behavior); the composer injects an env/file resolver via
    /// [`Self::with_secret_resolver`].
    secrets: Arc<dyn WorkflowSecretResolver>,
    /// The project's connections (ADR-157), as [`connections::discover_for`] found them for the
    /// workflow's directory: the run's admission re-judges the report's connection lane under
    /// them. Empty by default, which refuses a report that judged any connection.
    connections: connections::ConnectionMap,
    /// The credential stores no workflow of this run reaches (ADR-157): the project's, set with
    /// the connections, or the root's for a child ([`Self::with_withheld`]).
    withheld: connections::WithheldStores,
    /// The caller's effective boundary, on a child run ([`Self::with_parent_permits`]): the
    /// child's own block is intersected with it before any dispatch, for every effect (spec 14
    /// law 4). `None` on a root run, where the file's own block is the whole boundary.
    parent_permits: Option<nika_schema::types::Permits>,
    /// Which file grants what on a child run ([`Self::with_lineage`]): its own, and each one above
    /// it. `None` on a root run, and on a child whose caller handed its boundary alone.
    lineage: Option<nika_cap::Lineage>,
    /// The project and MCP files no run may change ([`Self::with_guarded_roots`]): set on a
    /// door's root run only. `None` guards nothing.
    guard: Option<guard::GuardedFiles>,
    /// Where a refused run holds a changed project file, and where a run finds one held
    /// ([`Self::with_guard_home`]): set by a door on its runs. `None` keeps no hold.
    guard_home: Option<guard_ledger::GuardHome>,
    /// Operator-supplied `vars:` values (`nika run --var key=value` · F4)
    /// — merged OVER the envelope defaults at run start, so an override
    /// wins and a `required: true` var without a default becomes
    /// runnable. Empty by default (envelope defaults only).
    var_overrides: BTreeMap<String, Value>,
    /// F-P13 (NEP-0014 law 2) — the ORIGIN of every input the run binds
    /// (cli-operator · ci-context · env · file), computed by the composer
    /// (it owns the caller context: CI detection · the declared `@env:`
    /// reads) and journaled on `workflow_started`. Empty = no claim (a
    /// run without inputs never speaks).
    input_origins: BTreeMap<String, InputOrigin>,
    /// ADR-099 `--resume` skip plan — task id → the journaled success it
    /// may match (BOTH hashes · §1). Empty by default (a fresh run
    /// executes every task — `task.cache_hit` fires only under resume).
    resume_plan: resume::ResumePlan,
    /// Whether a resume plan was handed to this run, even an empty one: the
    /// run continues a recorded one (a standing consent record never applies).
    resumed_by_plan: bool,
    /// ADR-099 rider — pause (instead of failing) on a blocking
    /// `nika:prompt` with no usable `default:`. The composer enables it
    /// for non-interactive machine surfaces (`--json` · `--output json`
    /// · serve); default OFF (the stdlib PROMPT-001 contract unchanged).
    pause_on_prompt: bool,
    /// ADR-099 rider — operator-supplied prompt answers (`--answer
    /// task=value`): bound as the prompt's `default:` at dispatch (the
    /// answered branch), never part of the task's resume identity.
    prompt_answers: BTreeMap<String, Value>,
    /// The sample answers `nika test` admitted from a case file, served where a step would
    /// send its request, and the tally of the run's model steps ([`Self::with_samples`]).
    /// Empty by default: every step asks its model.
    samples: SampleBook,
    /// The standing consent this run may use, handed over by the door that
    /// starts it; `None` (the default) asks every gate as before.
    standing: Option<approval::standing::StandingConsent>,
    /// The composer's `--model` override (#409 · ADR-099): the EFFECTIVE
    /// default a model-less infer/agent task runs on is `override ||
    /// envelope model:` — resume identity must cover it, or a model swap
    /// cache-hits the OLD model's output. `None` = envelope only.
    model_override: Option<String>,
    /// The operator's `--access` pin (D-2026-08-04-N1): unsatisfied
    /// refuses before the prologue, never substitutes (A-4).
    access_pin: Option<String>,
    /// The composer-collected access-probe rows (env presence only —
    /// the runtime stays env-free here). Empty by default.
    access_probes: Vec<nika_providers::probe::ProviderProbe>,
    /// R-2 (P3 B5) · the composer-COMPUTED access stamps (`access_pin` ·
    /// `access_plan`), merged into the boot manifest verbatim (the
    /// F-P13 `input_origins` posture: the composer derives, the runtime
    /// journals — the runtime never re-resolves). Empty = no claim.
    boot_access_fields: Vec<(&'static str, FieldValue)>,
    /// The seated harness adapter's id (B6) — journaled as
    /// `harness_seat` so the trace names the execution override beside
    /// the resolver's plan. `None` without a declaration.
    harness_seat_id: Option<String>,
    /// The held project received harness images land in (one finite room per
    /// operation); `run` joins any operation a dropped task left in flight.
    image_room: Option<Arc<nika_runtime_laws::image_room::ImageRoom>>,
    /// The unwind tasks a changed world kept from starting (spec 03 §unwind, guarantee 1's
    /// exception): the only unwind tasks a stop settles, `cancelled` · `world_changed`.
    unwinds_kept: std::sync::Mutex<std::collections::BTreeSet<String>>,
    cancel: Option<CancelCtx>,
    /// The FROZEN execution-access plan (One Door · wave 1): resolved
    /// once by the composer, consumed here — the admission belt, the
    /// per-lane seat routing, the task terminal's access stamp. `None`
    /// = a bare embedder (the env-declared seat + the pin gate stand).
    access_plan: Option<nika_providers::ExecutionAccessPlan>,
    /// Live `nika:inspect` cell (ADR-088). Shared with the dispatcher.
    inspect: Option<Arc<nika_builtin::LiveInspect>>,
    /// An MCP plane is installed: the run can start MCP servers (the waiver attests it).
    mcp_plane: bool,
    /// What the run lends its MCP plane for the servers it reaches over the network: the
    /// declared `permits.net.http` the composition judged the fetch client by. Empty (no
    /// host) until a composition records it.
    mcp_scope: McpRunScope,
    /// The run's SOURCE identity — sha256 hex over the exact bytes the
    /// operator ran (computed by the composer that read the file; the
    /// runtime never re-reads). Stamped on `workflow_started` so every
    /// journal names the definition it recorded: replay, diff and
    /// fork surfaces can prove « the file changed since this run »
    /// instead of guessing. `None` (embedded/test callers) = no claim.
    source_sha256: Option<String>,
    /// The LF normal form's sha256 — present only when the source bytes
    /// were CRLF/BOM-encoded (the two hashes differ). Lets drift checks
    /// tell a re-encode from an edit.
    source_sha256_lf: Option<String>,
    /// Agent Skills resolved by the COMPOSER (spec 02 §agent skills):
    /// path-as-written in `skills:` → the SKILL.md file's raw text. The
    /// runtime stays fs-free — it composes from THESE texts (dispatch)
    /// and keys resume identity on them (a changed skill re-runs · the
    /// same law as an edited prompt · ADR-099). Empty by default: a
    /// workflow without `skills:` never looks here.
    skills: BTreeMap<String, String>,
    /// Child-workflow closure digests resolved by the COMPOSER (spec 14
    /// law 10 at the `def_hash` tier): `workflow:` target-as-written →
    /// the transitive source-closure digest. The runtime stays fs-free —
    /// it keys the calling task's resume identity on THESE digests (an
    /// edited child or grandchild re-runs the call · ADR-099 trap 6
    /// across the file boundary). Empty by default: a workflow without
    /// `workflow:` calls never looks here, and a bare embedder's calls
    /// are simply not resume-eligible (never a wrong skip).
    child_closures: BTreeMap<String, String>,
    /// The child-workflow execution seam (spec 14 · composition). `None`
    /// (the default) = no nested-run surface: an `invoke: workflow:`
    /// task fails loudly (`NIKA-COMP-001` · the run-side voice) instead
    /// of silently no-oping. The CLI composer injects its recursive
    /// production runner via [`Self::with_child_runner`].
    child_runner: Option<Arc<dyn child::ChildRunner>>,
    /// THIS run's nesting depth (root = 0). The composer sets `parent
    /// depth + 1` on every child runtime; the dispatch gate refuses a
    /// call that would exceed [`child::MAX_RUN_DEPTH`] fail-closed
    /// (`NIKA-SEC-003` · spec 14 §errors — the runtime backstop behind
    /// the static acyclicity proof).
    run_depth: u32,
    /// What the caller told this run about the instant it serves (spec 04
    /// §`run`): a firer's slot, the instant `nika test --at` names, a
    /// calling run's own facts. The default tells nothing: the run serves
    /// its own start.
    run_facts: RunFacts,
    /// F-P4 · the approval book (NEP-0013): the per-run ticket state the
    /// `nika:prompt` gate mints/dedups/rate-limits against, plus the
    /// folded resume authority the composer injects. Per-runtime = per
    /// run (a child run keeps its own journal — and its own book).
    approvals: approval::ApprovalBook,
    /// F-P21 (NEP-0014 law 4) — the DECLARED cross-version compat: the
    /// recorded engine version the operator allowed this resume to
    /// cross from (`--resume-compat`), attested on the boot manifest.
    /// `None` = no crossing declared (an exact resume · a fresh run).
    resume_compat: Option<String>,
    /// ADR-099 trust amendment (2026-08-08) — the resume's trust posture
    /// when the chain precondition did NOT hold, attested on the boot
    /// manifest (`resume_unverified: <posture>` + the finding). `None` =
    /// the resume's chain verified (or no resume at all).
    resume_unverified: Option<resume::ResumeUnverified>,
    /// #1462 — the trace this leg CONTINUES: the recorded journal's trace
    /// id (the composer folds it from `--resume <trace>`), attested on the
    /// boot manifest as `resumed_from` and projected on `run_settled`, so
    /// a continuation renders as one — never inferred from a nonce.
    /// `None` = a fresh run.
    resumed_from: Option<String>,
    /// The bound a rehearsal room puts on every value the run builds; `None` outside a room.
    value_bound: Option<Arc<ValueBound>>,
}

/// One wave's read-only value scope — (the value bags · `permits` ·
/// `types`), a single loan the pipeline fan-out threads whole (the
/// named-type map is the `returns:` contract environment · spec 09 · W3).
type WaveScope<'a> = (
    ValueBags<'a>,
    Option<&'a nika_schema::types::Permits>,
    &'a BTreeMap<String, nika_types::types::NikaType>,
);

impl<S, T, H, P, D, C> Runtime<S, T, H, P, D, C> {
    /// Assemble the runtime from its four verbs + the kernel clock
    /// (the composer wires seams + envelope defaults · spec §2). Secrets are
    /// unresolved by default ([`NoSecrets`]) — inject a resolver with
    /// [`Self::with_secret_resolver`].
    #[must_use]
    pub fn new(
        shell: ExecVerb<S>,
        invoke: Arc<InvokeVerb<T>>,
        infer: InferVerb<H>,
        agent: AgentVerb<P, T, D>,
        clock: C,
        config: RuntimeConfig,
    ) -> Self {
        // Under a standing consent record the run stops on its own token, which the record's
        // latch cancels (handed to it when the run starts); an operator's token, handed later,
        // becomes its parent.
        let run_stop = (config.standing_world.as_ref()).map(|_| CancelCtx::new());
        Self {
            shell,
            invoke,
            infer,
            agent,
            clock,
            approvals: approval::ApprovalBook::new()
                .with_operator(config.approval_operator.clone()),
            config,
            secrets: Arc::new(nika_secret::NoSecrets),
            connections: connections::ConnectionMap::not_read(),
            withheld: connections::WithheldStores::default(),
            parent_permits: None,
            lineage: None,
            guard: None,
            guard_home: None,
            var_overrides: BTreeMap::new(),
            input_origins: BTreeMap::new(),
            resume_plan: resume::ResumePlan::new(),
            resumed_by_plan: false,
            pause_on_prompt: false,
            prompt_answers: BTreeMap::new(),
            samples: SampleBook::default(),
            standing: None,
            model_override: None,
            source_sha256: None,
            source_sha256_lf: None,
            skills: BTreeMap::new(),
            child_closures: BTreeMap::new(),
            child_runner: None,
            run_depth: 0,
            run_facts: RunFacts::default(),

            resume_compat: None,
            resume_unverified: None,
            resumed_from: None,
            value_bound: None,
            access_pin: None,
            access_probes: Vec::new(),
            boot_access_fields: Vec::new(),
            harness_seat_id: None,
            image_room: None,
            unwinds_kept: std::sync::Mutex::default(),
            cancel: run_stop,
            access_plan: None,
            inspect: None,
            mcp_plane: false,
            mcp_scope: McpRunScope::default(),
        }
    }

    /// Inject the live inspect cell (same `Arc` the dispatcher holds).
    #[must_use]
    pub fn with_inspect(mut self, cell: Arc<nika_builtin::LiveInspect>) -> Self {
        self.inspect = Some(cell);
        self
    }

    /// Install the MCP plane on the invoke seam (#1575): an `mcp:<server>/<tool>` task now
    /// resolves against the project registry + the approved pins, not the builtin dispatcher.
    /// Installed once (a second plane is ignored): either way the verb holds a plane. Each run
    /// lends it its scope when it starts (ADR-158 §6: a remote server is reached under the
    /// `permits.net.http` the composition judged the fetch client by) and ends the sessions it
    /// opened ([`Self::run`]).
    #[must_use]
    pub fn with_mcp_plane(mut self, plane: McpPlane) -> Self {
        let _installed = self.invoke.install_mcp_plane(plane);
        self.mcp_plane = true;
        self
    }

    /// Record what the run lends its MCP plane (the composition does, from the boundary it
    /// gave the fetch client).
    #[must_use]
    pub(crate) fn with_mcp_scope(mut self, scope: McpRunScope) -> Self {
        self.mcp_scope = scope;
        self
    }

    /// Seed the static DAG before any task runs.
    fn seed_inspect(&self, wf: &nika_schema::raw::RawWorkflow, report: &nika_check::CheckReport) {
        let Some(cell) = &self.inspect else {
            return;
        };
        let nodes: Vec<String> = wf.tasks.iter().map(|t| t.value.id.value.clone()).collect();
        let edges: Vec<(String, String)> = wf
            .tasks
            .iter()
            .flat_map(|t| {
                let to = t.value.id.value.clone();
                t.value
                    .after
                    .iter()
                    .map(move |(from, _)| (from.value.clone(), to.clone()))
            })
            .collect();
        let waves: Vec<Vec<String>> = report
            .waves
            .iter()
            .map(|w| {
                w.iter()
                    .filter_map(|&i| wf.tasks.get(i).map(|t| t.value.id.value.clone()))
                    .collect()
            })
            .collect();
        cell.seed_dag(nodes, edges, waves);
    }

    /// Mirror settled records + spend after each wave merge.
    fn publish_inspect(
        &self,
        records: &BTreeMap<String, DataflowTaskRecord>,
        ledger: &ledger::RunLedger,
    ) {
        let Some(cell) = &self.inspect else {
            return;
        };
        cell.replace_records(
            records
                .iter()
                .map(|(id, r)| (id.clone(), r.status.as_str().to_owned(), r.duration_ms)),
        );
        let snap = ledger.snapshot();
        cell.set_spend(snap.spent_usd, snap.any_priced, snap.by_source);
    }

    /// Declare the composer's `--model` override (#409): it joins the
    /// resume identity of every model-less infer/agent task (the model
    /// those tasks actually run on), so `--resume` under a different
    /// override re-runs instead of serving the old model's output.
    /// Builder form — `None` (the default) keys against the envelope
    /// `model:` alone.
    #[must_use]
    pub fn with_model_override(mut self, model: Option<String>) -> Self {
        self.model_override = model;
        self
    }

    /// Declare the operator's `--access` pin (D-2026-08-04-N1) — the
    /// admission gate judges it; unsatisfied refuses, never substitutes.
    #[must_use]
    pub fn with_access_pin(mut self, pin: Option<String>) -> Self {
        self.access_pin = pin;
        self
    }

    /// Inject the composer-collected access probes the `--access`
    /// admission gate judges against (env presence only).
    #[must_use]
    pub fn with_access_probes(mut self, probes: Vec<nika_providers::probe::ProviderProbe>) -> Self {
        self.access_probes = probes;
        self
    }

    /// Access probes already attached by the composition layer.
    #[must_use]
    pub fn access_probes(&self) -> &[nika_providers::probe::ProviderProbe] {
        &self.access_probes
    }

    /// Inject the composer-COMPUTED access stamps (R-2 · B5) — journaled
    /// verbatim (the composer derives, the runtime journals).
    #[must_use]
    pub fn with_boot_access_fields(mut self, fields: Vec<(&'static str, FieldValue)>) -> Self {
        self.boot_access_fields = fields;
        self
    }

    /// Set the seated harness adapter's id (B6) — journaled as
    /// `harness_seat` on the boot manifest (the execution override
    /// named beside the resolver's plan).
    #[must_use]
    pub fn with_harness_seat_id(mut self, id: Option<String>) -> Self {
        self.harness_seat_id = id;
        self
    }

    /// The operator's cancellation (#1353), read at every wave boundary and
    /// installed on the invoke seam: it also stops every `mcp:` call in
    /// flight, which fails `NIKA-CANCEL-001`, while other in-flight work
    /// completes and is counted.
    #[must_use]
    ///
    /// Under a standing consent record the run stops on a child of `cancel`: the operator's
    /// Stop reaches it, and the record's latch cancels the child, never the embedder's token.
    pub fn with_cancel(mut self, cancel: CancelCtx) -> Self {
        let run = match &self.config.standing_world {
            Some(_) => cancel.child(),
            None => cancel,
        };
        let _installed = self.invoke.install_run_stop(run.clone());
        self.cancel = Some(run);
        self
    }

    /// Tell the run the instant it serves (spec 04 §`run`): the slot a firer
    /// fires, the instant `nika test --at` names, or a calling run's facts.
    /// Without it the run serves its own start.
    #[must_use]
    pub fn with_run_facts(mut self, facts: RunFacts) -> Self {
        self.run_facts = facts;
        self
    }

    /// The bound a rehearsal room puts on the values this run builds: every scope the run reads
    /// a value in counts against it, a value over it fails its task
    /// ([`DataflowError::ValueBound`]) and the bound keeps the first crossing, which the room
    /// reads to end the run.
    #[must_use]
    pub fn with_value_bound(mut self, bound: Arc<ValueBound>) -> Self {
        self.value_bound = Some(bound);
        self
    }

    /// Attach the FROZEN execution-access plan (One Door · wave 1) —
    /// the runtime executes exactly this plan or refuses at admission;
    /// nothing downstream re-resolves.
    #[must_use]
    pub fn with_access_plan(mut self, plan: nika_providers::ExecutionAccessPlan) -> Self {
        self.access_plan = Some(plan);
        self
    }

    /// The attached plan, when the composer froze one.
    #[must_use]
    pub fn access_plan(&self) -> Option<&nika_providers::ExecutionAccessPlan> {
        self.access_plan.as_ref()
    }

    /// The seat that serves `task`'s call of `model` on the route at `route` of its list (spec 01
    /// §run · Declared alternatives: `0` its selection, `i` the alternative `i - 1` of its
    /// `fallback:` list) — the plan's route when a plan is attached (a pinned seat serves every
    /// model · a resolved seat only its own lanes), else the env-declared seat (the bare
    /// embedder). Always asked of the task: two tasks on one model may ride two routes.
    pub(crate) fn seat_at(&self, task: &str, route: usize, model: &str) -> Option<&str> {
        match &self.access_plan {
            Some(_) => self.route_at(task, route)?.seat_for(model),
            None => self.harness_seat_id.as_deref(),
        }
    }

    /// The route at `route` of `task`'s list, the one a run takes past the last; `None` without
    /// a plan.
    pub(crate) fn route_at(&self, task: &str, route: usize) -> Option<&nika_providers::RoutePlan> {
        let plan = self.access_plan.as_ref()?;
        Some(
            plan.task_route_at(task, route)
                .unwrap_or_else(|| plan.task(task)),
        )
    }

    /// The authored access selection the route at `route` of `task`'s list asks, as the frozen
    /// plan carries it: the selection, or the alternative's own route.
    pub(crate) fn requirement_at(
        &self,
        task: &str,
        route: usize,
    ) -> Option<&nika_types::access::AccessRequirement> {
        self.route_at(task, route)?.requirement()
    }

    /// The model the alternative at `route` of `task`'s list names, when it names one; `None`
    /// for the selection and for an alternative that runs the task's own model.
    pub(crate) fn route_model(&self, task: &str, route: usize) -> Option<&str> {
        let index = route.checked_sub(1)?;
        let listed = &self.requirement_at(task, 0)?.alternatives;
        listed.get(index)?.model.as_deref()
    }

    /// Inject the workflow `secrets:` resolver (MINOR-B · the composer's
    /// env/file boundary). Builder form — the run binds the resolved values
    /// into the `secrets.X` namespace.
    #[must_use]
    pub fn with_secret_resolver(mut self, resolver: Arc<dyn WorkflowSecretResolver>) -> Self {
        self.secrets = resolver;
        self
    }

    /// Bind the project's connections (ADR-157): the map [`connections::discover_for`] found
    /// for the workflow's directory, the same one its check judged. Builder form.
    #[must_use]
    pub fn with_connections(mut self, connections: connections::ConnectionMap) -> Self {
        self.withheld = connections::WithheldStores::of(&connections);
        self.connections = connections;
        self
    }

    /// The credential stores this run withholds, when they are not its own map's: a child keeps
    /// its root project's (a child binds no connection, and reaches no store either). Call after
    /// [`Self::with_connections`].
    #[must_use]
    pub fn with_withheld(mut self, stores: connections::WithheldStores) -> Self {
        self.withheld = stores;
        self
    }

    /// The caller's effective boundary, on a child run: what [`Self::run`] intersects the
    /// child's own block with before any task dispatches. A child that declares nothing inherits
    /// nothing but the intersection, which is the empty authority (F-O8). Set by the composed
    /// call at every depth, so a run meets the boundary of every workflow above it.
    #[must_use]
    pub fn with_parent_permits(mut self, permits: Option<nika_schema::types::Permits>) -> Self {
        self.parent_permits = permits;
        self
    }

    /// Which file grants what on a child run: its own block, and the one of each file above it.
    /// A file grant is judged by the place it leads to, a link on the way followed, against every
    /// one of them, and a refusal names the file that lacks it. The files above stand for the
    /// `permits.fs` of the boundary [`Self::with_parent_permits`] hands, which bounds every other
    /// axis; a run handed that boundary alone judges its files against it whole.
    #[must_use]
    pub fn with_lineage(mut self, lineage: nika_cap::Lineage) -> Self {
        self.lineage = Some(lineage);
        self
    }

    /// Which file grants what, for a child whose own block is `own` ([`Self::with_lineage`]).
    /// `None` on a run nothing called.
    pub(crate) fn called(
        &self,
        own: &nika_schema::types::Permits,
    ) -> Option<std::borrow::Cow<'_, nika_cap::Lineage>> {
        use nika_cap::{FileGrants, Lineage};
        if let Some(lineage) = &self.lineage {
            return Some(std::borrow::Cow::Borrowed(lineage));
        }
        let parent = self.parent_permits.as_ref()?;
        Some(std::borrow::Cow::Owned(Lineage::new(
            FileGrants::new("the called workflow", own.clone()),
            vec![FileGrants::new("the calling workflow", parent.clone())],
        )))
    }

    /// This run's effective boundary: its own `permits:` met with the caller's. A run with no
    /// caller keeps the file's own block, or none. On a child run an absent block on either side
    /// is the empty authority (F-O8). A file grant is kept when each file above holds it, whatever
    /// the spelling of either ([`boundary_under`](nika_exec_runner::sandbox_spec::boundary_under)).
    fn effective_permits(&self, wf: &RawWorkflow) -> Option<nika_schema::types::Permits> {
        let block = wf.permits.as_ref().map(|spanned| &spanned.value);
        let own = block.cloned().unwrap_or_default();
        let Some(lineage) = self.called(&own) else {
            return block.cloned();
        };
        let (root, home) = (self.exec_root(), self.operator_home());
        let mut met = nika_exec_runner::sandbox_spec::boundary_under(
            &own,
            &lineage.callers,
            &root,
            home.as_deref(),
        );
        if let Some(parent) = &self.parent_permits {
            let fs = met.fs.take();
            met = met.intersect(parent);
            met.fs = fs;
        }
        Some(met)
    }

    /// The roots whose project and MCP files no run may change: the project file (`nika.yaml`)
    /// in every folder up from each root, the two MCP state files (`.nika/mcp_servers.json`,
    /// `.nika/mcp_pins.json`) at each root and beside each project file found, and the project
    /// file and the MCP state files at the top of each folder a `permits.fs.write` grant binds.
    /// The run reads them as it starts and again at its terminal (its close, a pause, the
    /// budget, the operator), once its MCP sessions have ended: a file created, removed,
    /// rewritten, replaced or given another hard link fails it (`NIKA-1713`), its one terminal
    /// frame settling `failed` · `refused`. A door sets them on its root run; a child run, inside
    /// that run, is given none: a child's change to a file the root run guards fails the root run.
    #[must_use]
    pub fn with_guarded_roots(mut self, roots: &[&std::path::Path]) -> Self {
        self.guard = Some(guard::GuardedFiles::around(roots));
        self
    }

    /// The operator's home, where each project keeps its guard folder (`~/.nika/guard`): a run
    /// refused because a project file (`nika.yaml`) it guards changed (`NIKA-1713`) holds that
    /// file as its terminal found it, when it holds content, and a later run with guarded roots
    /// does not start while the file still holds that content (`NIKA-1713` before any event).
    /// Other content in a plain file of its own lifts the hold. Only a runtime that also guards
    /// roots ([`Self::with_guarded_roots`], a door's root run) keeps and reads holds. The exec
    /// jail binds `~/` from this home, and write grants are judged against its `~/.nika`
    /// (`NIKA-AUTH-012`); a runtime given none (a library embedding) reads `HOME` for both.
    #[must_use]
    pub fn with_guard_home(mut self, home: Option<guard_ledger::GuardHome>) -> Self {
        self.guard_home = home;
        self
    }

    /// The run root an exec jail binds from and the folders of its write grants are made
    /// under: the configured sandbox root, else the launch folder.
    pub(crate) fn exec_root(&self) -> std::path::PathBuf {
        self.config
            .sandbox_root
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default()
    }

    /// The operator's home: the one the door passed ([`Self::with_guard_home`]), so the exec
    /// jail, the write grants' refusal (`NIKA-AUTH-012`) and the holds read one home; a runtime
    /// given none reads an absolute `HOME`.
    pub(crate) fn operator_home(&self) -> Option<String> {
        if let Some(home) = &self.guard_home {
            return Some(home.path().display().to_string());
        }
        #[allow(clippy::disallowed_methods)] // the operator's home, as the exec jail reads it
        std::env::var("HOME").ok().filter(|h| h.starts_with('/'))
    }

    /// Inject operator-supplied `vars:` values (`nika run --var key=value`
    /// · F4). Builder form — merged OVER the envelope defaults at run
    /// start: an override wins against a declared `default:`, and a
    /// `required: true` var without one becomes runnable from the CLI.
    /// Keys are the composer's concern (the CLI validates them against
    /// the workflow's declared `vars:` before composing).
    #[must_use]
    pub fn with_var_overrides(mut self, overrides: BTreeMap<String, Value>) -> Self {
        self.var_overrides = overrides;
        self
    }

    /// Stamp the input ORIGINS (F-P13 · NEP-0014 law 2): the composer
    /// computed each bound input's channel (cli-operator · ci-context ·
    /// env · file — [`input_origins`]); the boot manifest journals them
    /// so the run's attested record names where every value came from.
    /// Builder form — empty (the default) journals no claim.
    #[must_use]
    pub fn with_input_origins(mut self, origins: BTreeMap<String, InputOrigin>) -> Self {
        self.input_origins = origins;
        self
    }

    /// Attach the operator run budget (`--max-cost-usd` · builder):
    /// once METERED spend crosses it the run stops admitting new work —
    /// the crossing call completes and counts, unstarted tasks cancel,
    /// the run fails NIKA-1704 with spent-vs-budget.
    #[must_use]
    pub fn with_max_cost_usd(mut self, budget: Option<f64>) -> Self {
        self.config.max_cost_usd = budget;
        self
    }

    /// Inject the ADR-099 `--resume` skip plan (the composer folds a
    /// prior NDJSON trace into task id → [`resume::PriorSuccess`]).
    /// Builder form — a task skips iff BOTH its recomputed hashes match
    /// its journaled success; everything else runs live (§1). An entry
    /// the composer removed (`--from` + transitive downstream) simply
    /// re-runs, and so does one whose output withholds opaque bytes.
    #[must_use]
    pub fn with_resume_plan(mut self, plan: resume::ResumePlan) -> Self {
        // What stands where it writes may be newer than what the earlier leg left there.
        if let Some(origins) = &self.config.write_origins {
            origins.resumes();
        }
        self.resumed_by_plan = true;
        // A resumed run never writes a state folder (spec 10 §The state folder).
        if let Some(record) = &self.config.state_record {
            record.refuse_writes();
        }
        self.approvals.set_ran(resume::ran_once(&plan));
        self.resume_plan = resume::servable(plan);
        self
    }

    /// Stamp the DECLARED cross-version compat (F-P21 · NEP-0014 law 4):
    /// the recorded engine version the operator allowed this resume to
    /// cross from (`--resume-compat` — judged by the composer BEFORE the
    /// fold; this stamps the attestation). The boot manifest journals
    /// `resumed_from_engine` + `resume_compat: declared`. Builder form —
    /// `None` (the default) journals no claim.
    #[must_use]
    pub fn with_resume_compat(mut self, compat: Option<String>) -> Self {
        self.resume_compat = compat;
        self
    }

    /// Stamp the resume's unverified-trust attestation (ADR-099 trust
    /// amendment · 2026-08-08): the run proceeded WITHOUT a verified
    /// chain — the declared opt-out past a finding, or the chainless
    /// compat — and the boot manifest journals the posture and the
    /// finding, so no unverified ancestor launders silently. `None` (the
    /// chain verified · no resume) journals no claim.
    #[must_use]
    pub fn with_resume_unverified(mut self, unverified: Option<resume::ResumeUnverified>) -> Self {
        self.resume_unverified = unverified;
        self
    }

    /// Stamp the trace this leg continues (#1462): the recorded journal's
    /// trace id the composer folded from `--resume <trace>`. Journaled on
    /// the boot manifest (`resumed_from`) — `None` (a fresh run) journals
    /// no claim.
    #[must_use]
    pub fn with_resumed_from(mut self, resumed_from: Option<String>) -> Self {
        self.resumed_from = resumed_from;
        self
    }

    /// The trace this leg continues (#1462), when the composer stamped one.
    #[must_use]
    pub fn resumed_from(&self) -> Option<&str> {
        self.resumed_from.as_deref()
    }

    /// Whether the workflow file changed since the run this one resumes
    /// paused, once this run opened (`workflow_changed` on its opening frame).
    #[must_use]
    pub fn workflow_changed(&self) -> bool {
        self.approvals.file_changed()
    }

    /// Enable the ADR-099 pause rider: a blocking `nika:prompt` with no
    /// usable `default:` PAUSES the run (journals `workflow_paused` ·
    /// exits cleanly with run state `paused`) instead of failing
    /// PROMPT-001. The composer turns this on for non-interactive
    /// machine surfaces only — everything else keeps today's contract.
    #[must_use]
    pub fn with_prompt_pause(mut self, pause: bool) -> Self {
        self.pause_on_prompt = pause;
        self
    }

    /// Stamp the run's source identity (sha256 hex of the exact bytes
    /// the operator ran) on `workflow_started` — the journal then names
    /// the definition it recorded (drift detection for replay/diff/fork
    /// surfaces). Absent by default: no source, no claim.
    #[must_use]
    pub fn with_source_sha256(mut self, hex: String) -> Self {
        self.source_sha256 = Some(hex);
        self
    }

    /// Stamp the LF-normal-form sibling (`workflow_sha256_lf`) — only
    /// meaningful when it differs from the raw sha (CRLF/BOM sources);
    /// the composer owns that comparison, the runtime never re-reads.
    #[must_use]
    pub fn with_source_sha256_lf(mut self, hex: String) -> Self {
        self.source_sha256_lf = Some(hex);
        self
    }

    /// Supply prompt answers (`--answer task=value` · ADR-099 rider):
    /// bound as the named task's prompt `default:` at dispatch — the
    /// answered branch of the stdlib contract, type-validated per mode
    /// by the builtin itself. An answered task never cache-hits (a fresh
    /// answer always re-asks).
    #[must_use]
    pub fn with_prompt_answers(mut self, answers: BTreeMap<String, Value>) -> Self {
        self.prompt_answers = answers;
        self
    }

    /// Supply the sample answers `nika test` read from a case file, each admitted against this
    /// workflow's tasks before any task runs ([`SampleBook::admit`]): a step a sample answers
    /// is served after every check that precedes its send, with no provider call and no usage.
    /// An `agent:` sample is the loop's final result alone, with no turn played and no tool
    /// run. A run handed none (the default) asks its model at every step.
    #[must_use]
    pub fn with_samples(mut self, samples: SampleBook) -> Self {
        self.samples = samples;
        self
    }

    /// Hand this run the standing consent it may use (spec 10 §standing
    /// consent): a confirm gate with no supplied answer and no `default:`, in
    /// a run that is not resumed, asks it before pausing, and a record that
    /// applies decides the gate, attested as such. One value per run, never
    /// process-wide: only the door that starts the run hands it over.
    #[must_use]
    pub fn with_standing(mut self, standing: Option<approval::standing::StandingConsent>) -> Self {
        self.standing = standing;
        self
    }

    /// Inject the F-P4 resume authority (NEP-0013): the approval ticket
    /// folded from the paused trace (its `workflow_paused` frame) plus
    /// the trace's own run identity. At the answered task's dispatch the
    /// ticket validates BEFORE the answer binds — nonce (cross-run) ·
    /// TTL (re-prompt) · shown hash (`approval.content_mismatch`).
    /// `None` on a fresh run: every `--answer` then mints a fresh
    /// ticket and attests against the content computed now.
    #[must_use]
    pub fn with_paused_approval(self, paused: Option<approval::PausedApproval>) -> Self {
        self.approvals.set_paused(paused);
        self
    }

    /// Say that the answer bound to the paused ticket was typed at the terminal ask, after the
    /// question showed (spec 10, standing consent (a)): its `approval_decided` says
    /// `answered: terminal`. Only the terminal ask sets it.
    #[must_use]
    pub fn with_terminal_answer(self, terminal: bool) -> Self {
        self.approvals.set_terminal_answer(terminal);
        self
    }

    /// Inject the COMPOSER-resolved Agent Skills (spec 02 §agent skills):
    /// each `skills:` path, exactly as written, mapped to its SKILL.md
    /// raw text. The composer (CLI) owns the file reads — `nika check`
    /// has already refused a missing/malformed skill (NIKA-AGENT-003/
    /// 004), so at dispatch the map is complete; an entry a bare
    /// embedder forgot fails the TASK with the same codes (check≡run).
    /// The texts also join the referencing tasks' resume identity
    /// (ADR-099 · an edited skill re-runs the task).
    #[must_use]
    pub fn with_skills(mut self, skills: BTreeMap<String, String>) -> Self {
        self.skills = skills;
        self
    }

    /// Inject the COMPOSER-resolved child-workflow closure digests
    /// (spec 14 law 10 · the `def_hash` tier): each static `workflow:`
    /// target, exactly as written, mapped to its transitive source-
    /// closure digest. The digests join the calling tasks' resume
    /// identity (ADR-099 · an edited child re-runs the call — the same
    /// trap-6 law as an edited task, carried across the file boundary).
    /// A target with no entry makes its task non-eligible: it re-runs,
    /// never wrong-skips.
    #[must_use]
    pub fn with_child_closures(mut self, closures: BTreeMap<String, String>) -> Self {
        self.child_closures = closures;
        self
    }
}

/// Emit one stamped event with the given fields.
pub(crate) fn emit(
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
    kind: EventKind,
    fields: &[(&str, FieldValue)],
) -> nika_types::timestamp::Timestamp {
    let (id, ts) = stamper.next();
    let mut event = Event::new(id, ts, kind);
    for (key, value) in fields {
        event = event.with_field(KeyValue::new(*key, value.clone()));
    }
    sink.emit(event);
    ts
}

/// Emit a terminal frame (ADR-128): the site's own fields, then the
/// settlement's — its kind IS the settlement's state.
pub(crate) fn emit_terminal(
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
    fields: &[(&str, FieldValue)],
    settlement: &RunSettlement,
) {
    let (id, ts) = stamper.next();
    let mut event = Event::new(id, ts, settlement.terminal_kind());
    for (key, value) in fields {
        event = event.with_field(KeyValue::new(*key, value.clone()));
    }
    for field in settlement.fields() {
        event = event.with_field(field);
    }
    sink.emit(event);
}

pub(crate) fn s(v: &str) -> FieldValue {
    FieldValue::String(v.to_owned())
}

pub(crate) fn i(v: i64) -> FieldValue {
    FieldValue::Int(v)
}

/// The parked-recovery state for a run — the await table, the tasks
/// held behind it, plus the read-only scope every park/drain resolves
/// against (spec 05 §recover step 3 · parked on the settle spine, task-id
/// ordered · a pause exit drops parks and holds UNEMITTED, they re-run on
/// `--resume`).
fn parked_scope<'a>(
    wf: &'a RawWorkflow,
    bags: ValueBags<'a>,
    resume_ctx: &'a resume::ResumeContext,
    jq_clock: nika_cap::JqClock,
    run_start: nika_kernel::tool_executor::ToolRunStart,
) -> (recover::ParkedRecoveries, recover::ResolveScope<'a>) {
    let parked = recover::ParkedRecoveries::new();
    let resolve_scope = recover::ResolveScope {
        wf,
        bags,
        resume_ctx,
        jq_clock,
        run_start,
    };
    (parked, resolve_scope)
}

impl<S, T, H, P, D, C> Runtime<S, T, H, P, D, C>
where
    S: ShellRunDyn + Sync,
    T: ToolExecuteDyn,
    H: HttpPostDyn + Send + Sync + 'static,
    P: ProviderInferDyn + ProviderMeta,
    D: ToolDefinitionProviderDyn,
    C: ClockDyn + Sync,
{
    /// This run's resume identity context (ADR-099 · spec 14 law 10 at the
    /// `def_hash` tier) — the secret markers + leak-guard set + the
    /// composer-injected skill texts and child-closure digests, folded once
    /// per run.
    fn resume_context(
        &self,
        wf: &RawWorkflow,
        secrets: &BTreeMap<String, Value>,
    ) -> resume::ResumeContext {
        // The route of each task folds the selection that serves it: a changed route,
        // protocol, service tier or effort re-runs that task, never reuses its output.
        resume::ResumeContext::of(
            wf,
            secrets,
            self.model_override.as_deref(),
            &self.skills,
            &self.child_closures,
            self.access_pin.as_deref(),
            &BTreeMap::new(),
        )
        .with_plan(wf, self.access_plan.as_ref())
    }

    /// The ledger's snapshot at the run's end, with what its standing world says then (spec 10,
    /// standing consent (b)): whether every judged read agreed, and the writes that landed; and
    /// with the settled tasks of the trace it resumed that it neither served nor ran again, a gate
    /// it ends by asking (`asked`) included, its decision withdrawn. Each is named, and its record
    /// goes with it unless it holds a secret of this run, as a settled output that does is dropped.
    fn closing_snapshot(
        &self,
        run_ledger: &ledger::RunLedger,
        (records, asked): (&BTreeMap<String, DataflowTaskRecord>, Option<&str>),
        resume_ctx: &resume::ResumeContext,
    ) -> ledger::LedgerSnapshot {
        let mut snapshot = run_ledger.snapshot_at(self.clock.now());
        let mut plan = self.approvals.handed_on(&self.resume_plan, asked);
        let settled = |task: &String| {
            (records.get(task)).is_some_and(|record| {
                record.status == TaskStatus::Success || record.started_at.is_some()
            })
        };
        if plan.keys().any(settled) {
            plan.to_mut().retain(|task, _| !settled(task));
        }
        snapshot.carried = resume::carried(&plan, &|text| resume_ctx.leaks_secret(text));
        // Only a witnessed run says how its reads and writes met its world: a run held to a
        // record is never the run another one is granted from.
        snapshot.standing = (self.config.standing_world.as_ref())
            .filter(|world| !world.holds_a_record())
            .map(|world| ledger::StandingEnd {
                reads_matched: world.reads_matched(),
                written: world.written(),
            });
        snapshot
    }

    /// The seats the run may spawn, as the boot manifest names them: the declared one, or the one
    /// its attached plan seats. A plan whose tasks ride several names each, comma-joined (a route
    /// id holds no comma).
    fn spawnable_seats(&self) -> Option<String> {
        let planned = self
            .access_plan
            .as_ref()
            .map(nika_providers::ExecutionAccessPlan::seats)
            .unwrap_or_default();
        match planned.as_slice() {
            [] | [_] => (self.harness_seat_id.as_deref())
                .or(planned.first().copied())
                .map(str::to_owned),
            several => Some(several.join(",")),
        }
    }

    /// `wf` with the route its run's `via:` leaves to an input written in, as the caller's value
    /// or the default picks it: what the boot manifest records is the rendered word (spec 01
    /// §run). `None` when the file writes the route itself.
    fn with_picked_route(&self, wf: &RawWorkflow) -> Option<RawWorkflow> {
        let selection = nika_schema::selection::Selection::of_run(wf);
        selection.input()?;
        let picked = selection.requirement(&self.var_overrides).ok()??.via?;
        let mut rendered = wf.clone();
        let access = rendered.run.as_mut()?.value.access.as_mut()?;
        access.via = Some(nika_schema::types::AccessVia::Route(picked));
        Some(rendered)
    }

    /// The prologue emission (extracted under the fn-length law — the
    /// boot section's arg marshalling, one line at the call site).
    fn emit_run_prologue(
        &self,
        wf: &RawWorkflow,
        workflow_name: &str,
        opening_stamp: (nika_types::id::EventId, nika_types::timestamp::Timestamp),
        run_facts: Option<&run_facts::ResolvedRunFacts>,
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) {
        let rendered = self.with_picked_route(wf);
        prologue::emit_prologue(
            rendered.as_ref().unwrap_or(wf),
            workflow_name,
            self.source_sha256.as_deref(),
            self.source_sha256_lf.as_deref(),
            self.config.sandbox_backend.as_deref(),
            self.config.sandbox_policy.as_deref(),
            prologue::witnessed_waiver(&self.config, self.mcp_plane),
            self.config.project_root_fingerprint.as_deref(),
            &self.input_origins,
            self.resume_compat.as_deref(),
            (self.resumed_from.as_deref(), self.workflow_changed()),
            resume::carried_tasks(&self.resume_plan),
            self.resume_unverified.as_ref(),
            self.config.max_cost_usd,
            self.model_override.as_deref(),
            self.boot_access_fields.clone(),
            self.spawnable_seats().as_deref(),
            (self.config.standing_admission.as_ref())
                .map(crate::approval::standing::admission_fields)
                .unwrap_or_default(),
            opening_stamp,
            run_facts,
            stamper,
            sink,
        );
    }

    /// Execute the workflow per the report's wave schedule (spec §3).
    ///
    /// Tasks within a wave dispatch concurrently (capped) and settle in
    /// wave order — the event stream is deterministic for any cap. A task
    /// whose producer awaits a later task to recover waits for that
    /// recovery and dispatches with a later wave (or a pass after the
    /// last one), so its gate judges the producer's final state.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::DirtyReport`] (NIKA-1700) · audit-before-run ·
    /// [`RuntimeError::ReportMismatch`] (NIKA-1707) · the report's
    /// boundary lanes do not match the workflow bytes (re-derived at run
    /// start under a declared `permits:` block — a clean report over
    /// different bytes is not clean) ·
    /// [`RuntimeError::WaveOutOfBounds`] (NIKA-1701) · schedule breach ·
    /// [`RuntimeError::MissingRequiredInputs`] (NIKA-1708) · the admission
    /// preflight (issue #603): a `required: true` input with neither a
    /// declared `default:` nor a `--var` override refuses BEFORE the
    /// prologue — zero events, zero spend.
    /// Expression failures (NIKA-1702/1703) fail the TASK (cascade) ·
    /// they never abort the run.
    /// [`RuntimeError::GuardedFileChanged`] (NIKA-1713) · a file
    /// [`Self::with_guarded_roots`] guards changed while a run ran that a
    /// schedule breach ended (no terminal frame), its detail naming the
    /// breach's code. Every terminal frame (the close · a pause · a budget
    /// stop · an operator's stop) settles the same code instead when a
    /// guarded file changed: the outcome is `Ok`, its settlement refused.
    /// The same error before any event when a project file is still as a
    /// refused run held it ([`Self::with_guard_home`]).
    pub async fn run(
        &self,
        wf: &RawWorkflow,
        report: &CheckReport,
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) -> Result<RunOutcome, RuntimeError> {
        // The project and MCP files the run starts with, read before anything of it runs.
        let sealed = self.seal_guarded(wf);
        // A project file still as a refused run held it: no event, nothing bound.
        if let Some(refused) =
            (self.guard_home.as_ref()).and_then(|home| guard_ledger::held_refusal(home, &sealed))
        {
            return Err(refused);
        }
        // A run held to a standing consent record stops on its own token: the root run hands it
        // to the record's latch (a child run's token descends from it, so the latch reaches the
        // child too), and its `mcp:` calls stop on it (kept when installed already).
        if let (Some(world), Some(run)) = (&self.config.standing_world, &self.cancel) {
            if self.run_depth == 0 {
                world.stop_with(run.clone());
            }
            let _installed = self.invoke.install_run_stop(run.clone());
        }
        // The MCP plane reaches remote servers under this run's own boundary, lent afresh by
        // every run, and withdrawn when it ends.
        self.invoke.bind_mcp_run(self.mcp_scope.clone());
        let ended = self.run_admitted(wf, report, &sealed, stamper, sink).await;
        // The run owns the sessions its MCP plane opened: each ends here, after a stop, a
        // failure or a refusal too, on a worker thread (a remote session ends with one
        // bounded request). A run whose future is dropped leaves them to the plane's drop.
        self.invoke.end_mcp_run().await;
        // The waves joined dropped image writes before any run terminal; this
        // covers refusals and errors too. No room outlives its operation.
        if let Some(room) = &self.image_room {
            room.drain_dropped().await;
        }
        ended
    }

    /// The guarded files as this run starts: those [`Self::with_guarded_roots`] named, and the
    /// project and MCP state files at the top of each folder the workflow's write grants bind.
    /// Nothing without roots.
    fn seal_guarded(&self, wf: &RawWorkflow) -> guard::SealedFiles {
        let Some(files) = &self.guard else {
            return guard::SealedFiles::default();
        };
        let (root, home) = self.jail_root();
        let mounts = guard::write_mounts(wf, &root, home.as_deref());
        files.clone().with_files(mounts).seal(&root)
    }

    /// The refusal of a run whose guarded files changed since it started (NIKA-1713), read at
    /// the boundary that ends it, once the sessions its MCP plane opened have ended, so a server
    /// it started has stopped writing; `ended_with` names the error the run ended with first.
    /// `None` when none changed or the run guards none.
    async fn guarded_change(
        &self,
        sealed: &guard::SealedFiles,
        ended_with: Option<&str>,
    ) -> Option<RuntimeError> {
        if sealed.is_empty() {
            return None;
        }
        // `run` ends the sessions once more, which finds none.
        self.invoke.end_mcp_run().await;
        let breaches = sealed.breaches();
        let refusal = sealed.refusal_of(&breaches, ended_with)?;
        // Each changed project file that holds content is held for the runs after this one.
        let home = self.guard_home.as_ref();
        Some(guard_ledger::hold(home, sealed, &breaches, refusal))
    }

    /// The root and the operator home the exec jail binds from (`exec_sandbox_spec`).
    fn jail_root(&self) -> (std::path::PathBuf, Option<String>) {
        let root = (self.config.sandbox_root.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        (root, self.operator_home())
    }

    async fn run_admitted(
        &self,
        wf: &RawWorkflow,
        report: &CheckReport,
        sealed: &guard::SealedFiles,
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) -> Result<RunOutcome, RuntimeError> {
        // A launch refusal precedes the prologue: zero events, zero spend. A resumed run's
        // unedited journaled successes are cache hits: its floor prices the rest (NIK-245).
        let identity = self.resume_context(wf, &BTreeMap::new());
        let settled = resume::settled(&self.resume_plan, wf, &identity);
        admit::gates_with_transport(
            wf,
            (report, &self.connections),
            &self.var_overrides,
            (self.config.max_cost_usd, &settled),
            self.model_override.as_deref(),
            (
                self.access_pin.as_deref(),
                &self.access_probes,
                self.access_plan.as_ref(),
            ),
            self.access_plan.is_none() && self.harness_seat_id.is_some(),
        )?;
        // Spec 02 §The cost of an MCP call: under a cap, a literal `mcp:` call whose
        // price cannot hold refuses the run here too, before the prologue.
        if let Some(err) =
            admit::unpriced_mcp_cap_refusal(wf, self.config.max_cost_usd, &settled, &|tool| {
                self.invoke.mcp_reading(tool)
            })
        {
            return Err(err);
        }
        let EnvelopeValues {
            inputs,
            consts,
            workflow_name,
        } = envelope_values(wf, &self.var_overrides);
        let (secrets, credentials, credential_tasks) = self.held_values(wf, report)?;
        self.lend_mcp_credentials(report, &credentials);
        let guarded = nika_dataflow::expr::guarded(&secrets, &credentials);
        let mut scrub = secret::RedactingSink::new(sink, &guarded);
        let admission = self.config.inference_admission.as_ref();
        let sink: &mut dyn EventSink = &mut cost_choice::ObservedSink(&mut scrub, admission);
        // Resume identities and leak guards are derived once per run.
        let resume_ctx = self.resume_context(wf, &guarded);
        // The effective boundary flows to every dispatch scope and to every child: the file's own
        // block met with the caller's. A root with no block has none, and every gate denies.
        let effective_permits = self.effective_permits(wf);
        let permits = effective_permits.as_ref();
        // Type expressions are self-contained; the name environment is empty.
        let types = std::collections::BTreeMap::new();
        // The run opens: one stamp, the run's facts, the prologue, the inspect seed.
        let (resume_ctx, jq_clock, run_start) =
            self.open_run((wf, report, &workflow_name), resume_ctx, stamper, sink);

        let mut records: BTreeMap<String, DataflowTaskRecord> = BTreeMap::new();
        let mut ok = true;
        let mut cache_hits: Vec<String> = Vec::new();
        // The spend ledger carries leaf debits and the run cost gate.
        let run_ledger =
            ledger::RunLedger::new(self.config.max_cost_usd).started_at(self.clock.now());
        let bags = ValueBags {
            inputs: &inputs,
            consts: &consts,
            secrets: &secrets,
            credentials: &credentials,
            credential_tasks: &credential_tasks,
            run: resume_ctx.run_value(),
            bound: self.value_bound.as_deref(),
        };
        let (mut parked, resolve_scope) = parked_scope(wf, bags, &resume_ctx, jq_clock, run_start);

        let early = self
            .run_waves(
                &report.waves,
                (&workflow_name, permits, &types),
                &resolve_scope,
                (&run_ledger, sealed),
                &mut parked,
                (&mut records, &mut ok, &mut cache_hits),
                stamper,
                sink,
            )
            .await?;
        if let Some(outcome) = early {
            return Ok(self.with_model_steps(wf, outcome));
        }
        let parts = (records, ok, cache_hits);
        let (reads, closing) = ((bags, &resume_ctx), (&run_ledger, sealed));
        let mut outcome = self
            .close_run(wf, parts, reads, &workflow_name, closing, stamper, sink)
            .await;
        scrub.mask_tails(&mut outcome.outputs);
        Ok(self.with_model_steps(wf, outcome))
    }

    /// The outcome with the run's model steps by what answered them, and the samples it did
    /// not serve (`samples.rs`), read once every task settled.
    fn with_model_steps(&self, wf: &RawWorkflow, mut outcome: RunOutcome) -> RunOutcome {
        outcome.model_steps = self.samples.steps(wf, &outcome.records);
        outcome
    }

    /// ADR-158 §4 · a remote MCP server bound to a connection sends its credential on every
    /// request: once the credentials resolved, the run lends its MCP plane the call of each server
    /// the check bound, by server, before any task. A run that binds none keeps the scope it lent
    /// at its start.
    fn lend_mcp_credentials(&self, report: &CheckReport, credentials: &BTreeMap<String, Value>) {
        let bound = connections::mcp_connections(
            &self.connections,
            credentials,
            &report.connections.connection_bindings,
        );
        if !bound.is_empty() {
            (self.invoke).bind_mcp_run(self.mcp_scope.clone().with_connections(bound));
        }
    }

    /// The run's held values (split out of `run_admitted` at the 100-line ratchet): the
    /// workflow's secrets, the connections' credentials, and the task each connection is bound
    /// for. Before any of them resolves, a reach to a connection's credential store is refused
    /// (ADR-157): a declared secret that is a store, an `exec:` jail that binds a credential
    /// file, a write grant that reaches the engine's own folder in the home, a stdio MCP server
    /// beside a credential file; then each opened `file` secret is judged again on its handle. A
    /// secret that does not resolve stays unbound and fails closed.
    #[allow(clippy::type_complexity)] // three named maps, each consumed by name at the call site
    fn held_values(
        &self,
        wf: &RawWorkflow,
        report: &CheckReport,
    ) -> Result<
        (
            BTreeMap<String, Value>,
            BTreeMap<String, Value>,
            BTreeMap<String, String>,
        ),
        RuntimeError,
    > {
        connections::refuse_unread_projects(&self.withheld)?;
        connections::refuse_store_secrets(&wf.secrets, &self.withheld)?;
        // The root and the home the exec jail itself binds from (`exec_sandbox_spec`).
        let (jail_root, home) = self.jail_root();
        connections::refuse_jail_reach(wf, &self.withheld, &jail_root, home.as_deref())?;
        // No grant reaches the engine's own folder in the home, at any of its places, whatever
        // task would write.
        let engine_home = (self.guard_home.clone()).or_else(|| {
            (home.as_deref())
                .and_then(|home| guard_ledger::GuardHome::at(std::path::Path::new(home)))
        });
        connections::refuse_engine_folder_write(wf, &jail_root, engine_home.as_ref())?;
        // A remote MCP server runs in no local jail. The plane tells one apart by its registry
        // entry's transport (`url`), as the check does; a server it cannot read counts, failing
        // closed.
        let remote = |server: &str| self.invoke.mcp_transport(server) == Some(McpTransport::Remote);
        connections::refuse_mcp_beside_file(wf, &self.withheld, &remote)?;
        let secrets = connections::resolve_secrets_withholding(
            self.secrets.as_ref(),
            &wf.secrets,
            &self.withheld,
        )?;
        // The connections' credentials ride their own map: no expression can name them.
        let credentials =
            connections::resolve_credentials(&*self.secrets, &self.connections, report);
        // A connection is bound only for the tasks the check listed (task id → connection).
        let credential_tasks =
            connections::fetch_connections(&report.connections.connection_bindings);
        Ok((secrets, credentials, credential_tasks))
    }

    /// The run's close (split out of `run` at the 100-line ratchet): end the
    /// MCP sessions and read the guarded files again (a change fails the run,
    /// before any other verdict), resolve `outputs:` before the terminal frame
    /// so a type failure fails the run, scrub the map (it never passes through
    /// the event sink), stamp the terminal with the ledger's snapshot on the
    /// kernel clock (#1247).
    #[allow(clippy::too_many_arguments)] // the run's close carries the run's parts
    async fn close_run(
        &self,
        wf: &RawWorkflow,
        (records, ok, cache_hits): (BTreeMap<String, DataflowTaskRecord>, bool, Vec<String>),
        (bags, resume_ctx): (ValueBags<'_>, &resume::ResumeContext),
        workflow_name: &str,
        (run_ledger, sealed): (&ledger::RunLedger, &guard::SealedFiles),
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) -> RunOutcome {
        let changed = self.guarded_change(sealed, None).await;
        let mut outputs = resolve_outputs(wf, &records, bags);
        crate::secret::scrub_outputs(&mut outputs, &bags.guarded());
        let snapshot = self.closing_snapshot(run_ledger, (&records, None), resume_ctx);
        let unused = unused_answers::of(&self.prompt_answers, wf, &records);
        let (ok, settlement) = settlement::finalize_outputs(
            wf,
            &outputs,
            (&records, &unused),
            workflow_name,
            (ok, changed.as_ref()),
            &snapshot,
            stamper,
            sink,
        );
        let unresolved = if ok {
            unresolved_outputs::of(wf, &outputs, bags, &records)
        } else {
            BTreeMap::new()
        };
        let mut outcome = RunOutcome::new(ok, records, outputs).with_settlement(settlement);
        outcome.unresolved_outputs = unresolved;
        outcome.cache_hits = cache_hits;
        outcome.unused_answers = unused;
        outcome
    }

    /// Every wave of the schedule, then the passes that dispatch the tasks
    /// still held behind a pending recovery, then the workflow-end
    /// resolution of what is still parked (mutual recovery cycles) —
    /// `Some(outcome)` when a pause or the budget/operator boundary ended
    /// the run first.
    ///
    /// A pass is a wave with no task of its own: it dispatches the held
    /// tasks that no longer wait. When every held task waits on a park
    /// (a stall), the forced rounds first resolve only the parks of the
    /// sink loops ([`recover::break_stall`]); the other parks drain as
    /// the tasks they await run. Each pass dispatches at least one held
    /// task and none adds a hold, so the passes end within the task
    /// count. A run with no park holds nothing and runs no pass.
    // The scope struct + accumulator trio ARE the settle surface —
    // mirrors `run_one_wave` itself.
    #[allow(clippy::too_many_arguments)]
    async fn run_waves(
        &self,
        waves: &[Vec<usize>],
        names: (
            &str,
            Option<&nika_schema::types::Permits>,
            &BTreeMap<String, nika_types::types::NikaType>,
        ),
        resolve_scope: &recover::ResolveScope<'_>,
        (run_ledger, sealed): (&ledger::RunLedger, &guard::SealedFiles),
        parked: &mut recover::ParkedRecoveries,
        (records, ok, cache_hits): (
            &mut BTreeMap<String, DataflowTaskRecord>,
            &mut bool,
            &mut Vec<String>,
        ),
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) -> Result<Option<RunOutcome>, RuntimeError> {
        let schedule = waves.iter().map(|wave| (wave.as_slice(), false));
        let passes = std::iter::repeat((&[] as &[usize], true));
        for (wave, pass) in schedule.chain(passes) {
            if pass && !parked.holds() {
                break;
            }
            if pass {
                recover::break_stall(
                    resolve_scope,
                    parked,
                    records,
                    ok,
                    cache_hits,
                    stamper,
                    sink,
                );
            }
            let accumulators = (&mut *records, &mut *ok, &mut *cache_hits);
            let ended = self
                .run_one_wave(
                    wave,
                    names,
                    resolve_scope,
                    (run_ledger, sealed),
                    parked,
                    accumulators,
                    stamper,
                    sink,
                )
                .await;
            // A schedule breach ends the run without a terminal frame: a guarded file that
            // changed meanwhile is the error, naming the breach's own code.
            let early = match ended {
                Ok(early) => early,
                Err(err) => {
                    let code = err.spec_code();
                    let changed = self.guarded_change(sealed, Some(code.as_str())).await;
                    return Err(changed.unwrap_or(err));
                }
            };
            if early.is_some() {
                return Ok(early);
            }
        }
        // What is still parked (recovery cycles) resolves by the same rounds.
        recover::resolve_at_end(
            resolve_scope,
            parked,
            records,
            ok,
            cache_hits,
            stamper,
            sink,
        );
        Ok(None)
    }

    /// One wave through the spine: admission (a task whose producer is
    /// parked on a recovery or held waits · [`recover`]'s hold), the
    /// dispatch and its streamed settle, then the two early-exit
    /// boundaries — `Some(outcome)` returns the run NOW (a pause · the
    /// budget boundary, each refused instead when a guarded file
    /// changed), `None` continues to the next wave. The
    /// wave-frozen view moves OUT for the wave (same-wave tasks never
    /// reference each other — checker law — and admission never releases
    /// a task beside one it waits on, so the pipelines read upstream
    /// records only) and back in after: the settles stream into a side
    /// map while the frozen view stays borrowed.
    // The scope struct + accumulator trio ARE the settle surface —
    // mirrors `dispatch_settle_wave` itself.
    #[allow(clippy::too_many_arguments)]
    async fn run_one_wave(
        &self,
        wave: &[usize],
        (workflow_name, permits, types): (
            &str,
            Option<&nika_schema::types::Permits>,
            &BTreeMap<String, nika_types::types::NikaType>,
        ),
        resolve_scope: &recover::ResolveScope<'_>,
        (run_ledger, sealed): (&ledger::RunLedger, &guard::SealedFiles),
        parked: &mut recover::ParkedRecoveries,
        (records, ok, cache_hits): (
            &mut BTreeMap<String, DataflowTaskRecord>,
            &mut bool,
            &mut Vec<String>,
        ),
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) -> Result<Option<RunOutcome>, RuntimeError> {
        let (wf, bags) = (resolve_scope.wf, resolve_scope.bags);
        let members = parked.admit(wave, wf);
        // A finished effect this run cannot serve stops the leg before any task of its wave.
        let refused = self.unserved_effect(&members, resolve_scope, records, cache_hits);
        if let Some((refused, why)) = refused {
            settle::settle(refused, bags, records, ok, cache_hits, stamper, sink);
            let stop = abort::Stop::Unserved(why);
            let (closing, held) = ((run_ledger, sealed), (records, ok, cache_hits));
            let named = (workflow_name, resolve_scope);
            let ended = self.end_at_stop(stop, named, closing, parked, held, (stamper, sink));
            return Ok(Some(ended.await));
        }
        let frozen = std::mem::take(records);
        let streamed = self
            .dispatch_settle_wave(
                &members,
                wf,
                &frozen,
                (bags, permits, types),
                resolve_scope.resume_ctx,
                (resolve_scope.jq_clock, resolve_scope.run_start),
                run_ledger,
                (ok, cache_hits),
                parked,
                stamper,
                sink,
            )
            .await;
        // Every run terminal (pause, abort, close) follows a wave: a received
        // image write a timed-out task dropped is joined before it.
        if let Some(room) = &self.image_room {
            room.drain_dropped().await;
        }
        *records = frozen;
        let (wave_records, paused) = streamed?;
        // What the gate's answer releases, as the whole wave left it.
        let waves = (&*records, &wave_records);
        let paused = paused.map(|pause| self.pause_released(pause, waves, resolve_scope));
        records.extend(wave_records);
        self.publish_inspect(records, run_ledger);

        // A changed world outranks a pause (as a guarded file's change does): a run that paused
        // at a second gate after the read that found the change stops instead, so a resume can
        // never carry a decision onto the changed world.
        if let Some(p) = paused.filter(|_| !self.world_stopped()) {
            let named = (wf, workflow_name);
            let closing = (run_ledger, sealed);
            let held = (&mut *records, &mut *cache_hits, &mut *parked);
            let ctx = resolve_scope.resume_ctx;
            let outcome = self
                .end_at_pause(p, named, held, (closing, ctx), stamper, sink)
                .await;
            return Ok(Some(outcome));
        }

        // A changed world's boundary, the budget's and the operator's (#1353): the run's
        // terminal. The world ranks first: its latch cancels the run's token too.
        let cancelled = self.cancel.as_ref().is_some_and(CancelCtx::is_cancelled);
        let world = self.world_changed();
        if world.is_some() || run_ledger.tripped() || cancelled {
            let stop = abort::Stop::of(world, cancelled);
            let (closing, held) = ((run_ledger, sealed), (records, ok, cache_hits));
            let named = (workflow_name, resolve_scope);
            let ended = self.end_at_stop(stop, named, closing, parked, held, (stamper, sink));
            return Ok(Some(ended.await));
        }
        Ok(None)
    }

    /// The run's end at a wave boundary that stops it ([`abort::Stop`]). Parked recoveries resolve
    /// against what RAN before the abort cancels the rest: no task is left frameless.
    async fn end_at_stop(
        &self,
        stop: abort::Stop,
        (workflow_name, resolve_scope): (&str, &recover::ResolveScope<'_>),
        (run_ledger, sealed): (&ledger::RunLedger, &guard::SealedFiles),
        parked: &mut recover::ParkedRecoveries,
        (records, ok, cache_hits): (
            &mut BTreeMap<String, DataflowTaskRecord>,
            &mut bool,
            &mut Vec<String>,
        ),
        (stamper, sink): (&mut dyn Stamper, &mut dyn EventSink),
    ) -> RunOutcome {
        recover::resolve_at_abort(
            resolve_scope,
            parked,
            records,
            ok,
            cache_hits,
            stamper,
            sink,
        );
        let changed = self.guarded_change(sealed, None).await;
        let snapshot = self.closing_snapshot(run_ledger, (records, None), resolve_scope.resume_ctx);
        abort::abort_unran(
            (resolve_scope.wf, &self.kept_unwinds()),
            workflow_name,
            std::mem::take(records),
            std::mem::take(cache_hits),
            &self.prompt_answers,
            &snapshot,
            (stop, changed.as_ref()),
            stamper,
            sink,
        )
    }

    /// The run's end at a human gate: its pause frame, or, when a guarded file changed, its one
    /// terminal frame settled `failed` · `refused` with NIKA-1713 instead. That outcome carries no
    /// pause, and a resume of its journal is refused before any task runs or any file comes back
    /// from quarantine. Before the pause frame, each recovery still waiting journals what it ran,
    /// and the pause frame names it in its `parked` rows (spec 17 §a recovered task on resume).
    async fn end_at_pause(
        &self,
        p: WorkflowPause,
        (wf, workflow_name): (&RawWorkflow, &str),
        (records, cache_hits, parked): (
            &mut BTreeMap<String, DataflowTaskRecord>,
            &mut Vec<String>,
            &mut recover::ParkedRecoveries,
        ),
        ((run_ledger, sealed), resume_ctx): (
            (&ledger::RunLedger, &guard::SealedFiles),
            &resume::ResumeContext,
        ),
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) -> RunOutcome {
        let changed = self.guarded_change(sealed, None).await;
        let asked = Some(p.task.as_str());
        let snapshot = self.closing_snapshot(run_ledger, (records, asked), resume_ctx);
        // The task the run paused at asks by pausing: its answer is not an unused one.
        let mut unused = unused_answers::of(&self.prompt_answers, wf, records);
        unused.remove(&p.task);
        let told = (&*records, &unused);
        let settlement = if let Some(changed) = &changed {
            settlement::emit_changed(workflow_name, changed, told, &snapshot, stamper, sink)
        } else {
            let parked = parked.journal_at_pause(stamper, sink);
            let pause = (&p, parked.as_deref());
            emit_paused(workflow_name, pause, told, &snapshot, stamper, sink)
        };
        let mut outcome = RunOutcome::new(true, std::mem::take(records), BTreeMap::new());
        outcome.cache_hits = std::mem::take(cache_hits);
        outcome.paused = changed.is_none().then_some(p);
        outcome.unused_answers = unused;
        outcome.with_settlement(settlement)
    }

    /// Resolve one wave's members, dispatch concurrently over the
    /// wave-frozen records (checker law), and settle each finish AS THE
    /// ORDERED STREAM YIELDS IT (#412): `buffered` yields in submission
    /// order as each front future completes, so a settled task's frames
    /// reach the sink — and the trace file — at ITS settle, not the wave
    /// join. A `kill -9` mid-wave now keeps the resume credit of every
    /// sibling that already settled. The total event order is unchanged
    /// (the same sequential wave-order spine); only the timing moves
    /// earlier — a slow EARLIER member still holds later settles (the
    /// ordered spine's head-of-line, the price of determinism).
    ///
    /// Settles land in a SIDE map (the caller merges after the wave) —
    /// the frozen view stays borrowed by the in-flight pipelines, and
    /// same-wave tasks never reference each other, so neither the
    /// pipelines nor the pause payload can miss a same-wave record.
    ///
    /// Returns the wave's settled records + `Some(pause)` iff the wave
    /// PAUSED on a blocked `nika:prompt` (ADR-099 rider): siblings that
    /// finished still settle (their work is journaled · they cache-hit
    /// on resume); the blocked prompt itself never settles; the caller
    /// emits the pause frame and stops dispatching later waves.
    ///
    /// Budget gate: `take_while` runs when `buffered` PULLS — a tripped
    /// ledger stops NEW tasks; in-flight complete and count. The default
    /// cap (= wave width) pulls the whole wave before any debit lands:
    /// the gate stops later waves + capped fan-outs, never already-
    /// admitted same-wave siblings. Errors: NIKA-1701 schedule breach.
    // The accumulator pair + the two pens ARE the settle surface —
    // mirrors `settle` itself.
    #[allow(clippy::too_many_arguments)]
    async fn dispatch_settle_wave(
        &self,
        wave: &[usize],
        wf: &RawWorkflow,
        frozen: &BTreeMap<String, DataflowTaskRecord>,
        scope: WaveScope<'_>,
        resume_ctx: &resume::ResumeContext,
        execution: (nika_cap::JqClock, nika_kernel::tool_executor::ToolRunStart),
        ledger: &ledger::RunLedger,
        (ok, cache_hits): (&mut bool, &mut Vec<String>),
        parked: &mut recover::ParkedRecoveries,
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) -> Result<(BTreeMap<String, DataflowTaskRecord>, Option<WorkflowPause>), RuntimeError> {
        let (bags, permits, types) = scope;
        let (jq_clock, run_start) = execution;
        let resolve_scope = recover::ResolveScope {
            wf,
            bags,
            resume_ctx,
            jq_clock,
            run_start,
        };
        // Resolve indices up front — a bad index is a schedule breach
        // (NIKA-1701 · run abort · the one system error).
        let mut members = Vec::with_capacity(wave.len());
        for &index in wave {
            let task = wf.tasks.get(index).ok_or(RuntimeError::WaveOutOfBounds {
                index,
                task_count: wf.tasks.len(),
            })?;
            members.push(&task.value);
        }
        let cap = self
            .config
            .wave_parallelism
            .map_or_else(|| members.len().max(1), NonZeroUsize::get);
        let mut wave_records: BTreeMap<String, DataflowTaskRecord> = BTreeMap::new();
        let mut paused: Option<WorkflowPause> = None;
        let mut finishes = std::pin::pin!(
            // A changed world stops pulling too: a task queued behind the cap never starts.
            futures_util::stream::iter(
                members
                    .iter()
                    .take_while(|_| !ledger.tripped() && !self.world_stopped())
                    .map(|&task| {
                        // Keep the pipeline out of the stream's by-value item slots.
                        // Buffered retains its polling frame while a workflow task
                        // polls a child runtime on this same thread.
                        Box::pin(self.run_task_pipeline(
                            task, wf, frozen, bags, permits, types, resume_ctx, ledger, jq_clock,
                            run_start,
                        ))
                    })
            )
            .buffered(cap)
        );
        while let Some(finish) = finishes.next().await {
            if self.pause_on_prompt
                && paused.is_none()
                && let Some(mut p) = pause::prompt_block(
                    &finish,
                    wf,
                    frozen,
                    bags.inputs,
                    bags.consts,
                    resume_ctx.markers(),
                    bags.run,
                    &|text: &str| resume_ctx.leaks_secret(text),
                    &self.approvals,
                )
                .or_else(|| {
                    pause::harness_gate_block(&finish, wf, &self.approvals, self.now_unix_ms())
                })
            {
                p.seat_notices =
                    agent_events::emit_paused_decisions(&finish, stamper, sink).map(Box::new);
                paused = Some(p);
                continue;
            }
            // A finish whose recovery AWAITS a not-yet-terminal referent
            // parks instead of settling (spec 05 §recover); everything
            // else settles into the side map, then covered parks drain —
            // the wave's terminal truth is `frozen ∪ wave_records`.
            recover::settle_or_park(
                finish,
                &resolve_scope,
                parked,
                frozen,
                &mut wave_records,
                ok,
                cache_hits,
                stamper,
                sink,
            );
        }
        Ok((wave_records, paused))
    }
}

/// Emit the `workflow_paused` terminal frame (ADR-099 rider) — the
/// prompt payload rides as fields (`task` · `mode` · `message` ·
/// `choices`, `values` and `withheld` as compact JSON text),
/// secret-masked by construction (the payload renders over the marker
/// scope, never resolved values; a shown value derived from a secret is
/// only named in `withheld`). The
/// F-P4 approval ticket rides additively (`approval_*` · NEP-0013): the
/// pause serializes the capability the resumed run validates the
/// `--answer` against — shown-hash · digest · nonce · mint · TTL · what the
/// answer releases; `asked_again` says why a question already answered is put
/// once more. The
/// answers this leg was given and did not use ride it too, and so do the
/// recoveries the pause left waiting (`parked`, one compact JSON text).
fn emit_paused(
    workflow_name: &str,
    (pause, parked): (&WorkflowPause, Option<&str>),
    (records, unused): (
        &BTreeMap<String, DataflowTaskRecord>,
        &BTreeMap<String, AnswerUnused>,
    ),
    snapshot: &ledger::LedgerSnapshot,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) -> RunSettlement {
    let mut fields = vec![
        ("workflow", s(workflow_name)),
        ("task", s(&pause.task)),
        ("mode", s(&pause.mode)),
        (
            "note",
            s(
                "awaiting a `nika:prompt` answer — resume with `--resume <trace> --answer <task>=<value>`",
            ),
        ),
    ];
    if let Some(message) = pause.message.as_deref() {
        fields.push(("message", s(message)));
    }
    let choices_text = (!pause.choices.is_empty())
        .then(|| serde_json::to_string(&pause.choices).unwrap_or_else(|_| "[]".to_owned()));
    if let Some(text) = choices_text.as_deref() {
        fields.push(("choices", s(text)));
    }
    let shown = &pause.shown;
    let values =
        (!shown.values.is_empty()).then(|| Value::Object(shown.values.clone()).to_string());
    let withheld = (!shown.withheld.is_empty())
        .then(|| serde_json::to_string(&shown.withheld).unwrap_or_default());
    for (key, text) in [("values", &values), ("withheld", &withheld)] {
        if let Some(text) = text.as_deref() {
            fields.push((key, s(text)));
        }
    }
    if let Some(ticket) = pause.approval.as_ref() {
        fields.push(("approval_shown_hash", s(&ticket.content_hash)));
        if let Some(digest) = ticket.digest() {
            fields.push(("approval_digest", s(&digest)));
        }
        fields.push(("approval_nonce", s(&ticket.run_nonce)));
        fields.push(("approval_minted_at_ms", i(ticket.minted_at_ms)));
        // An ask of an agent has no window.
        if ticket.ttl_seconds > 0 {
            fields.push(("approval_ttl_seconds", i(i64::from(ticket.ttl_seconds))));
        }
        if let Some(released) = &ticket.released {
            let text = released.to_json();
            fields.push((resume::fields::APPROVAL_RELEASED, s(&text)));
        }
    }
    if let Some(why) = pause.asked_again.as_deref() {
        fields.push(("asked_again", s(why)));
    }
    // The paused task never settles: the notices its seat sent ride the pause.
    if let Some(notices) = pause.seat_notices.as_ref() {
        notices.push(&mut fields);
    }
    // So does every recovery the pause left waiting, one row each.
    if let Some(rows) = parked {
        fields.push((resume::fields::PARKED, s(rows)));
    }
    fields.extend(unused_answers::field(unused));
    fields.extend(snapshot.closing_fields());
    // The settlement so far rides the pause too (ADR-128): the tally and
    // the spend of what ran before the gate, the state `paused`.
    let settlement = settlement::settle_run(
        records,
        snapshot,
        RunState::Paused,
        RunCause::HumanGate,
        None,
    );
    emit_terminal(stamper, sink, &fields, &settlement);
    settlement
}

/// Resolve workflow `outputs:` from the final records · an output whose
/// reference no longer resolves is omitted (spec §3) · single-island
/// templates preserve the referenced value's type.
fn resolve_outputs(
    wf: &RawWorkflow,
    records: &BTreeMap<String, DataflowTaskRecord>,
    bags: ValueBags<'_>,
) -> BTreeMap<String, Value> {
    let scope = bags.scope(records);
    wf.outputs
        .iter()
        .filter_map(|(key, decl)| {
            // CLOSED vocabulary (nika-vocab) — both forms named.
            let template = match decl {
                OutputDecl::Untyped(v) => &v.value,
                OutputDecl::Typed { value, .. } => &value.value,
            };
            let rendered = expr::render_json(&Value::String(template.clone()), &scope).ok()?;
            Some((key.value.clone(), rendered))
        })
        .collect()
}

/// The JSON type name for a NIKA-VAR-009 diagnostic.
fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

mod prologue;
#[cfg(test)]
mod tests;

/// The deterministic adversarial suite (B8) — attack fixtures F1..F5 with a
/// scripted mock-model hijack, asserted against the real static + runtime
/// boundaries. Test-only: no public surface, no production code.
#[cfg(test)]
mod adversarial;
