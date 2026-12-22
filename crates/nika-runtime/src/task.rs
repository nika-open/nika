// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The per-task pipeline (spec 03/05) — gate → `with:` → `for_each:` →
//! attempt loop (`retry:` × `timeout:`) → `on_error:` → unwind.
//!
//! The pipeline is PURE with respect to the pens: it returns a
//! [`Finish`] describing everything that happened (retries · result ·
//! duration) and the settle pass in `lib.rs` emits the events in wave
//! order — concurrency never touches emission (the ordered-settlement
//! contract · deterministic reservations · Blelloch et al. `PPoPP` 2012).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use nika_error::traits::NikaErrorCode;
use nika_kernel::ai::harness::HarnessStop;
use nika_kernel::ai::provider::{ProviderInferDyn, ProviderMeta};
use nika_kernel::ai::tool_defs::ToolDefinitionProviderDyn;
use nika_kernel::clock::ClockDyn;
use nika_kernel::http::HttpPostDyn;
use nika_kernel::process::ShellRunDyn;
use nika_kernel::tool_executor::ToolExecuteDyn;
use nika_schema::raw::{ForEachValue, RawAction, RawTask, RawWorkflow};
use nika_schema::types::{OnErrorAction, Permits, WhenGate};
use nika_types::cost::InferenceCall;
use serde_json::Value;

use crate::Runtime;
use crate::agent_events::stamp_attempts;
use crate::bags::ValueBags;
use crate::dispatch::DispatchCtx;
use crate::dispatch::DispatchOk;
use crate::errors::RuntimeError;
use crate::expr::{self, Scope};
use crate::record::{TaskErrorRecord, TaskRecord, TaskStatus};
use crate::retry::jitter_key;
pub(crate) use crate::retry::on_error_applies;
use crate::secret::HeldSecrets;
use crate::usage::UsageSplit;
use crate::witness::PermitWitness;
pub(crate) use with_map::{folded_groups, references_loop_locals};
use with_map::{render_boundary_with, render_with};

pub(crate) mod fan_out;
mod with_map;

use nika_providers::{RouteWalk, served_nothing::unless_stopped};

/// The spec wire code for a task-level timeout (spec 03 §timeout ·
/// catchable by `on_error:` · never retryable).
///
/// SPEC-PLANE code (the canon is the spec 05 table · resolvable via
/// `nika_pack::error_codes()` · NOT a `nika_error::codes` registry
/// entry — that registry carries the engine-internal NIKA-1700 range).
/// Pinned against the embedded canon by `emitted_spec_codes_resolve_in_the_embedded_canon`.
///
/// It descended to `nika-dataflow` beside `failure_cause` — the triage that
/// READS it — and is re-exported here at its historical path so the
/// producer (this crate's timeout race) and the classifier keep naming ONE
/// constant. Two copies of a wire code is how the two ends stop agreeing.
pub(crate) use crate::record::TIMEOUT_CODE;

/// The spec wire code for an expression type error at evaluation —
/// the runtime's emission site is the non-array `for_each` collection
/// (spec 03 · same spec-plane discipline as [`TIMEOUT_CODE`]).
pub(crate) const VAR_TYPE_CODE: &str = "NIKA-VAR-006";

/// One task's complete, pen-free outcome — the settle pass turns this
/// into events + a record.
mod declassify;
mod failed;
mod finally;
mod finish;
#[cfg(test)]
mod future_size_tests;
mod masked;
mod reevaluate;
mod replay;
mod seat_stop;
mod secret_route;
mod served;
mod unkept;

pub(crate) use finally::unwind_tasks_of;
use finish::assemble_ran_finish;
pub(crate) use reevaluate::{Recorded, Reevaluated, failed as reevaluated_failed, settled_value};
pub(crate) use secret_route::SecretRoutes;

pub(crate) use declassify::{DeclassifyEvidence, declassify_evidence};
pub(crate) use failed::FailedOutcome;
pub(crate) use masked::mask_error;

pub(crate) struct Finish {
    pub id: String,
    pub settle: SettleAs,
    /// `output:` named bindings (spec 04 §Output binding) — `<name>` →
    /// the jq result over the raw output (or `Null` for a non-success
    /// task · defined-null). Empty when the task declares no `output:`.
    pub named: BTreeMap<String, Value>,
    /// ADR-099 resume identity — stamped onto a SUCCESS `task_completed`
    /// record (additive trace fields). `None` = not resume-eligible this
    /// run (future form · render miss · secret leak) — the task records
    /// no key and simply never skips (honest degradation).
    pub resume: Option<crate::resume::ResumeStamp>,
    /// The coarse runtime integrity label (F-O1 PR-1 · additive) —
    /// computed from the task's static reference surface + the settled
    /// upstream records ([`crate::integrity::task_integrity`]) for a task
    /// that RAN or cache-hit; [`nika_cap::Integrity::Trusted`] for a
    /// task that never started (its output is `Null` — no content
    /// flowed). The settle spine stamps it on the record; no gate
    /// consumes it yet (PR-2).
    pub integrity: nika_cap::Integrity,
    /// The `declassify:` receipt evidence (F-O1 PR-3 · NEP-0004 law 5) —
    /// one entry per declared door, emitted as `declassify` events between
    /// `task_started` and the terminal frame when the task RAN (the door
    /// was used). Empty everywhere else (a skipped/cancelled/cache-hit
    /// task never opened it).
    pub declassified: Vec<DeclassifyEvidence>,
    /// The F-P4 approval attestation (NEP-0013 law 4) — `Some` when a
    /// prompt's ticket DECIDED (allow · deny · dedup · an engine
    /// refusal), emitted as `approval_decided` beside the terminal
    /// frame. `None` everywhere else (a blocked prompt carries its mint
    /// on `workflow_paused`; a recovered prompt's answer came from the
    /// recovery, never the prompter — nothing to attest).
    pub approval: Option<crate::approval::ApprovalAttestation>,
}

/// How the task settles (spec 03 §task states).
pub(crate) enum SettleAs {
    /// The default gate became unsatisfiable (upstream failure /
    /// cancellation) — a decision, not a defect. `blocked_by` names the
    /// first unsatisfied dependency (the WHY the journal can teach).
    Cancelled {
        note: &'static str,
        blocked_by: Option<String>,
    },
    /// The `when:` gate evaluated false · or an empty `for_each`
    /// collection (pure skip · no cascade).
    SkippedGate {
        note: &'static str,
        /// The CEL text that evaluated false (`when:` closes only) —
        /// the journal answers « why did this not run » verbatim.
        expr: Option<String>,
    },
    /// A pre-dispatch failure (gate eval · `with:` render · `for_each`
    /// collection) — never started · no `on_finally:` (spec 03).
    FailedBeforeStart {
        stage: &'static str,
        error: TaskErrorRecord,
    },
    /// ADR-099 `--resume` cache hit — the task's identity matched a
    /// journaled success: its output is REHYDRATED (never re-executed ·
    /// no `TaskStarted` · no `on_finally:` — the original run already
    /// ran its cleanup). Settles as a plain success downstream.
    CacheHit { output: Value },
    /// ADR-099 `--resume` of a task the journal records as recovered by
    /// its `recover:` (spec 17 §a recovered task on resume): its action
    /// never runs again, its `recover:` was evaluated again, and it settles
    /// with that evaluation (no `TaskStarted` · no spend · no
    /// `on_finally:`). Boxed: cold.
    Reevaluated(Box<Reevaluated>),
    /// The task ran (dispatched at least once). Boxed: the attempt
    /// history is intrinsically the big variant (and grows with every
    /// attestation lane — the F-P6 binding evidence pushed the enum past
    /// clippy's `large_enum_variant` wall) — the settle channel moves
    /// `Finish` by value, so the big story stays off it.
    Ran(Box<RanTask>),
}

/// A task that started — attempt history + terminal result.
pub(crate) struct RanTask {
    /// The dispatch note (`invoke · <tool>` · …) — `TaskStarted`.
    pub note: String,
    /// One entry per retry that was scheduled (`TaskRetrying`).
    pub retries: Vec<RetryStamp>,
    /// The agent loop's decisions across ALL attempts, in order,
    /// attempt-stamped (+ iteration on fan-out lanes) — ADR-096 · empty
    /// for non-agent verbs · the settle pass emits them between the
    /// retry frames and the terminal frame. Includes the prefix of an
    /// attempt a timeout cut short (the buffer lives OUTSIDE the
    /// cancellable region — review F1).
    pub agent_events: Vec<crate::agent_events::StampedAgentEvent>,
    /// The dispatch boundary's permit decisions across attempts (NEP-0007
    /// law 2 · spec 17) — one `permit_checked` frame each at settle.
    pub decisions: Vec<crate::witness::PermitDecision>,
    /// Exercised cleanup lifts retain their own task identity and value
    /// receipts even though their outcomes settle with the producer.
    pub cleanup_declassified: Vec<DeclassifyEvidence>,
    /// F-P6 · the settling dispatch's binding evidence — `Fired` (the
    /// terminal frame carries both digests) or `Refused` (the finding
    /// rides even under an `on_error:` recovery — never a warn). `None`
    /// for the un-gated verbs (infer · agent) · a never-fired task · the
    /// fan-out aggregate's pair (the `child: None` precedent — but a
    /// diverged iteration's finding DOES ride).
    pub evidence: Option<crate::dispatch::commit::CommitEvidence>,
    /// Clock-measured wall time across attempts + cleanup (0 under a
    /// mock clock · real under the production clock — the event-stream
    /// determinism contract is "deterministic seams in · deterministic
    /// stream out", and the clock is a seam).
    pub duration_ms: u64,
    /// The instant the task began, in the Unix nanoseconds of the run's own stamps (#2335):
    /// the run's opening frame plus the injected clock's time from the run's start to the
    /// task's. `None` for a task that never began (a cache hit, a skip, a replay).
    pub began_at_ns: Option<i64>,
    /// A `for_each` fan-out's per-item terminals (#1276 · #1397) plus
    /// how many of them were repairs. `None` for every other lane.
    pub items: Option<FanItems>,
    /// the metered call's usage SPLIT (input · cached input ·
    /// cache writes · output · reasoning + the responder's identity) —
    /// lifted beside `evidence`/`items` so EVERY terminal shape carries
    /// it: a success frame explains its `cost_usd`, a billed-then-failed
    /// frame explains its own. `None` on the verbs that meter nothing.
    pub usage: Option<Box<crate::usage::UsageSplit>>,
    /// The terminal result after `retry:` + `on_error:`.
    pub result: RunResult,
}

/// A fan-out's item table and its repair count, carried TOGETHER so the
/// two never disagree: the table rides the terminal frame as `items`
/// (what a human reads), the count rides the task record (what the
/// settlement tally sums). Deriving the second from the first a second
/// time is exactly the drift this pairs away — the banner counted ROWS
/// while the task line counted ITEMS (wave 3 · persona 10 · 2026-09-06).
pub(crate) struct FanItems {
    /// One compact JSON array text · index · item · status · code ·
    /// message (spec 17 §`items`).
    pub json: String,
    /// How many items settled `recovered` — an `on_error` repair per
    /// item, never a row count.
    pub recovered: u32,
}

impl FanItems {
    /// The table and its repair count, the saturating conversion done
    /// once at the ONE site that knows both.
    pub(crate) fn new(json: String, recovered: usize) -> Self {
        Self {
            json,
            recovered: u32::try_from(recovered).unwrap_or(u32::MAX),
        }
    }
}

impl RanTask {
    /// Attempts made, counting every attempt including the settling one
    /// (spec 13 §payload): one per SCHEDULED retry plus the first — for
    /// a budget-cut task the in-flight attempt the race dropped IS the
    /// settling one, so the count stays honest there too.
    pub(crate) fn attempts(&self) -> u32 {
        u32::try_from(self.retries.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1)
    }
}

/// One scheduled retry (the `TaskRetrying` event payload).
pub(crate) struct RetryStamp {
    pub attempt: u32,
    pub max_attempts: u32,
    pub delay_ms: u64,
    /// The child run the failed attempt ran (spec 14 law 8): its trace is cited on the
    /// retry's frame, so a retried `invoke: workflow:` call cites every attempt (NIK-385).
    pub child: Option<Box<crate::child::ChildRunSummary>>,
}

/// The task's terminal result.
pub(crate) enum RunResult {
    /// Success — the verb's value (or the `on_error: recover` value) +
    /// token spend when the verb reports it + an optional non-fatal
    /// diagnostic (rides `TaskCompleted` as a `warning` field · the OBS-E
    /// blank-answer class left this channel when it was promoted to the
    /// typed NIKA-INFER-004 failure · #651).
    Success {
        value: Value,
        tokens: Option<i64>,
        /// `Some(original error)` when `on_error.recover` repaired this
        /// success — the settle path emits `task_recovered` (one site ·
        /// INV#24) before the terminal `task_completed`, and the record
        /// keeps the WHOLE original error as `recovered_from`
        /// (spec 13 §payload · success(recovered)).
        recovered_from: Option<TaskErrorRecord>,
        /// The identity of the value `on_error.recover` gave
        /// ([`crate::resume::recover_identity`]), journaled beside
        /// `recovered_from`. `None` off a recovery, and where that value
        /// carries a secret. A boxed text: the variant rides every task's
        /// future, the identity only a recovery's.
        recover_identity: Option<Box<str>>,
        warning: Option<String>,
        /// The child-run summary when the task was an `invoke: workflow:`
        /// call (spec 14 law 8 · rides the terminal frame as `child`).
        /// Boxed — the row is cold (see `DispatchOk::child`).
        child: Option<Box<crate::child::ChildRunSummary>>,
        /// Real spend (catalog × usage split + tool-reported) · None =
        /// unpriced · honest. (The by-source attribution key lives on
        /// `DispatchOk` — the ledger debits at that leaf, before the
        /// result folds to this settle shape.)
        cost_usd: Option<f64>,
        /// Why (part of) the spend is NOT in `cost_usd` — rides the
        /// terminal frame as `cost_unpriced`.
        cost_unpriced: Option<nika_types::cost::UnpricedReason>,
        /// The resolved `provider/name` an infer/agent success ran on
        /// (D-2026-08-04-N1) — rides the terminal frame as structured
        /// `model` · `provider` · `access` · `billing` fields, retiring
        /// the note-string parse. `None` on verbs that name no model
        /// (exec · invoke) and on recovered author-supplied values.
        model: Option<String>,
        /// The admitted lane the dispatch rode (One Door · wave 1) —
        /// rides the terminal frame as `access` · `billing` ·
        /// `access_id`, the truth at the point of use. Boxed: cold.
        access: Option<Box<nika_types::access::AccessPlan>>,
    },
    /// `on_error: skip` — skipped with the original error readable
    /// (spec 05 · the one coexist state). The billed-then-skipped spend
    /// rides so the frame says what the attempt cost.
    SkippedWithError {
        error: TaskErrorRecord,
        cost_usd: Option<f64>,
        cost_unpriced: Option<nika_types::cost::UnpricedReason>,
        /// The failed child run an `invoke: workflow:` call skipped (spec 14 law 8): the
        /// frame and the fan-out row cite its trace, so it lives as long as its root
        /// (NIK-385). `None` off a child call.
        child: Option<Box<crate::child::ChildRunSummary>>,
    },
    /// Failed after retries with no recovery — with the spend the
    /// billed attempts incurred (already ledger-debited per attempt).
    Failed {
        error: TaskErrorRecord,
        cost_usd: Option<f64>,
        cost_unpriced: Option<nika_types::cost::UnpricedReason>,
        /// The admitted lane the failed dispatch rode (wave 2b) — the
        /// terminal frame stamps the path that failed. Boxed: cold.
        access: Option<Box<nika_types::access::AccessPlan>>,
        /// The typed refusal of a chosen seat that failed at the call —
        /// `access_refused` on the terminal frame. Boxed: cold.
        access_refused: Option<Box<nika_types::access::AccessRefused>>,
        /// The child-run summary when the failed task was an
        /// `invoke: workflow:` call (spec 14 law 8 · the same typed `child`
        /// row the success path rides, `outcome: "failure"`). `None` on a
        /// plain task failure. Boxed — cold, like the success twin.
        child: Option<Box<crate::child::ChildRunSummary>>,
    },
    /// An authentic operator interruption is control, outside authored error
    /// armor. The stopped-call/spend evidence survives to the terminal frame.
    OperatorCancelled(Box<FailedOutcome>),
    /// `on_error: recover` whose reference awaits not-yet-terminal
    /// referents (spec 05 §recover step 3 · a recover ref is NOT an
    /// edge): the outcome is DECIDED on the ordered settle spine once
    /// every awaited task is terminal — parked there, never settled
    /// here. A `for_each` iteration never parks: its collector
    /// downgrades this to the immediate render failure.
    PendingRecovery(Box<crate::recover::PendingRecovery>),
}

struct IterationLocals<'a> {
    item: &'a Value,
    index: usize,
    /// The run's secrets, which no name of an item shows.
    held: &'a HeldSecrets,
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
    /// The full per-task pipeline (pen-free · see module docs).
    ///
    /// `records` is the wave-frozen view — same-wave tasks never
    /// reference each other (checker law), so freezing at wave entry
    /// is sound and keeps the read side shareable across the wave's
    /// concurrent pipelines.
    // REASON: the pipeline threads the run's shared read surfaces + the
    // spend ledger — 9 params, each one a distinct run-scoped seam.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn run_task_pipeline(
        &self,
        task: &RawTask,
        wf: &RawWorkflow,
        records: &BTreeMap<String, TaskRecord>,
        bags: ValueBags<'_>,
        permits: Option<&Permits>,
        types: &BTreeMap<String, nika_types::types::NikaType>,
        resume_ctx: &crate::resume::ResumeContext,
        ledger: &crate::ledger::RunLedger,
        jq_clock: nika_cap::JqClock,
        run_start: nika_kernel::tool_executor::ToolRunStart,
    ) -> Finish {
        let id = task.id.value.clone();
        let plan = (&self.resume_plan, jq_clock);
        let (boundary_with, integrity) =
            match replay::boundary((task, wf), records, bags, resume_ctx, plan) {
                Ok(boundary) => boundary,
                Err(finish) => return *finish,
            };

        // ── ADR-099 resume identity + the skip verdict — extracted
        //    (the 100-line fn ratchet · semantics unchanged) ──
        let reads = (records, bags, &boundary_with);
        let (resume, skip) =
            self.resume_skip_finish((task, wf), &id, reads, resume_ctx, &integrity, jq_clock);
        if let Some(finish) = skip {
            self.say_served((task, wf), reads);
            return finish;
        }

        // ── F-P4 · the approval ticket (NEP-0013) — mint BEFORE the
        //    ask · dedup + rate-limit · the resumed `--answer` validated
        //    against the shown hash BEFORE it binds. ──
        let (gated, standing) =
            match self.approval_gated_task((task, wf), records, bags, (resume_ctx, jq_clock)) {
                Ok(gated) => gated,
                Err(refusal) => return *refusal,
            };
        let task = &*gated;

        // ── `for_each:` fan-out or the single lane; a gate a standing
        //    consent record decided settles without asking anyone ──────
        let mut settle = if standing {
            standing_settle()
        } else {
            self.run_lanes(
                task,
                wf,
                boundary_with,
                records,
                bags,
                permits,
                types,
                ledger,
                &integrity,
                run_start,
            )
            .await
        };
        // A run a changed world stopped: a started task the stop refused or stopped fails.
        if let Some(why) = self.world_changed() {
            crate::world_stop::settle_under_the_stop(&mut settle, &why);
        }
        // F-P4 · the ask RESOLVED (or not) — the attestation assembles
        // here and the settle spine journals it (`approval_decided`).
        let approval = self
            .approvals
            .attest_outcome(&id, &mut settle, self.now_unix_ms());
        let inputs = bags.inputs;
        assemble_ran_finish(
            task, id, settle, resume, resume_ctx, inputs, records, integrity, approval, jq_clock,
        )
    }

    /// The ADR-099 resume gate: the stamp (computed from the task AS
    /// AUTHORED — an `--answer` never re-keys: a prompt's answer is
    /// output non-determinism, like an infer's — §4 replays it) plus the
    /// skip verdict when BOTH hashes match a journaled success (an
    /// edited task or a changed input re-runs · §1 · a freshly-supplied
    /// `--answer` FORCES the ask — operator intent is explicit, never
    /// replay an old answer over a new one). The stamp returns for the
    /// leak filter downstream. A cache hit keeps the pipeline's computed
    /// `integrity` (the rehydrated output carries the task's provenance).
    /// A task the journal records as recovered by its `recover:` is
    /// evaluated again over `records`, the boundary `with:` and the run's
    /// value authorities (`bags`), never run (spec 17), and keeps the same
    /// label. A gate the journal decided is judged by what it still lets run
    /// ([`replay`]), and a task finished behind a gate this leg decides again
    /// is served by the hashes it was journaled with: the new answer re-runs
    /// none of them.
    fn resume_skip_finish(
        &self,
        (task, wf): (&RawTask, &RawWorkflow),
        id: &String,
        (records, bags, boundary_with): (
            &BTreeMap<String, TaskRecord>,
            ValueBags<'_>,
            &BTreeMap<String, Value>,
        ),
        resume_ctx: &crate::resume::ResumeContext,
        integrity: &nika_cap::Integrity,
        jq_clock: nika_cap::JqClock,
    ) -> (Option<crate::resume::ResumeStamp>, Option<Finish>) {
        let ValueBags { inputs, consts, .. } = bags;
        let resume = crate::resume::stamp(task, records, inputs, consts, resume_ctx);
        let skip = if self.prompt_answers.contains_key(id) {
            None
        } else if let Some(prior) = self.decision_of(task) {
            let reads = (records, bags);
            self.decided_finish((task, wf), prior, reads, (resume_ctx, jq_clock))
        } else {
            let reads = (records, bags, boundary_with);
            let plan = (&self.resume_plan, self.resume_compat.is_some());
            let ctx = (resume_ctx, jq_clock);
            let done = self.done_stamp(id);
            let stamp = done.as_ref().or(resume.as_ref());
            reevaluate::recovered_finish((task, wf), plan, stamp, reads, ctx)
                .or_else(|| self.cache_hit_finish(task, id, stamp, jq_clock))
                .map(|hit| {
                    if crate::approval::is_prompt_task(task) {
                        approval_refusal_finish(id.clone(), task, self.approvals.recovered(id))
                    } else {
                        hit
                    }
                })
        }
        .map(|mut hit| {
            hit.integrity = integrity.clone();
            // The next leg reads this one's trace, and this leg's inputs.
            if let (Some(stamp), Some(now)) = (hit.resume.as_mut(), resume.as_ref())
                && self.approvals.is_done(id)
            {
                stamp.input_hash.clone_from(&now.input_hash);
            }
            hit
        });
        (resume, skip)
    }

    /// The F-P4 gate segment (NEP-0013) — split out of the pipeline for
    /// the 100-line fn ratchet: `Ok` is the task to run (borrowed unless
    /// an answer/dedup bound a clone — the binding rides the answered
    /// branch, dispatch-only, never the resume identity), `Err` is the
    /// typed refusal's Finish (boxed — the happy path stays slim).
    /// Semantics unchanged.
    fn approval_gated_task<'a>(
        &self,
        (task, wf): (&'a RawTask, &RawWorkflow),
        records: &BTreeMap<String, TaskRecord>,
        bags: ValueBags<'_>,
        ctx: (&crate::resume::ResumeContext, nika_cap::JqClock),
    ) -> Result<(std::borrow::Cow<'a, RawTask>, bool), Box<Finish>> {
        if !crate::approval::is_prompt_task(task) && !self.approvals.holds_ask(&task.id.value) {
            return Ok((std::borrow::Cow::Borrowed(task), false));
        }
        let replay = self.replay(wf, records, bags, ctx);
        let leg = replay.leg(wf, records, bags, ctx.0);
        match self.approval_gate(task, self.decision_of(task), leg) {
            crate::approval::Gate::NotPrompt => Ok((std::borrow::Cow::Borrowed(task), false)),
            crate::approval::Gate::Run(bound) => Ok((std::borrow::Cow::Owned(*bound), false)),
            crate::approval::Gate::Standing => Ok((std::borrow::Cow::Borrowed(task), true)),
            crate::approval::Gate::Refused(refusal) => Err(Box::new(approval_refusal_finish(
                task.id.value.clone(),
                task,
                *refusal,
            ))),
        }
    }

    /// The execution lane split: `for_each:` fan-out when declared ·
    /// the single lane otherwise (spec 03 §dispatch pipeline).
    // REASON: the same run-scoped seams as the pipeline.
    #[allow(clippy::too_many_arguments)]
    async fn run_lanes(
        &self,
        task: &RawTask,
        wf: &RawWorkflow,
        boundary_with: BTreeMap<String, Value>,
        records: &BTreeMap<String, TaskRecord>,
        bags: ValueBags<'_>,
        permits: Option<&Permits>,
        types: &BTreeMap<String, nika_types::types::NikaType>,
        ledger: &crate::ledger::RunLedger,
        integrity: &nika_cap::Integrity,
        run_start: nika_kernel::tool_executor::ToolRunStart,
    ) -> SettleAs {
        match task.for_each.as_ref() {
            None => {
                self.run_single(
                    task,
                    wf,
                    boundary_with,
                    records,
                    bags,
                    permits,
                    types,
                    ledger,
                    integrity,
                    run_start,
                )
                .await
            }
            Some(spanned) => {
                self.run_fan_out(
                    task,
                    wf,
                    &spanned.value,
                    &boundary_with,
                    records,
                    bags,
                    permits,
                    types,
                    ledger,
                    integrity,
                    run_start,
                )
                .await
            }
        }
    }

    /// The ADR-099 skip check — `Some(finish)` iff a resume plan is
    /// present AND this task's recomputed identity matches its journaled
    /// success (both hashes · §1). The hit settles as a rehydrated
    /// success (`task_cache_hit` at the pens — VISIBLE, never silent);
    /// its `output:` bindings re-evaluate over the rehydrated value
    /// (pure jq · same programs, same input · spec 04). A recovered record
    /// whose value the journal withholds is never a hit (spec 17).
    fn cache_hit_finish(
        &self,
        task: &RawTask,
        id: &str,
        resume: Option<&crate::resume::ResumeStamp>,
        jq_clock: nika_cap::JqClock,
    ) -> Option<Finish> {
        let stamp = resume?;
        let prior = self.resume_plan.get(id)?;
        if prior.def_hash != stamp.def_hash || prior.input_hash != stamp.input_hash {
            return None;
        }
        // A recovered value the journal holds only by its length and digest is never served,
        // nor is a record recovered by the `recover:` the task still holds: it is evaluated
        // again ([`reevaluate`]) or it runs.
        let withheld = crate::resume::withholds_bytes(&prior.output);
        let recovered = (prior.recovery.as_ref())
            .is_some_and(|mark| !mark.output_held || reevaluate::recover_of(task).is_some());
        if withheld || recovered {
            return None;
        }
        let mut settle = SettleAs::CacheHit {
            output: Value::clone(&prior.output),
        };
        let named = bind_outputs(task, &mut settle, jq_clock);
        Some(Finish {
            id: id.to_owned(),
            settle,
            named,
            resume: Some(stamp.clone()),
            // Stamped by the caller (`resume_skip_finish`) with the
            // pipeline's computed label — the rehydrated output carries
            // the task's provenance.
            integrity: nika_cap::Integrity::trusted(),
            // A cache hit never ran HERE — the original run recorded the
            // door (no new `declassify` event).
            declassified: Vec::new(),
            // Nor was any approval decided HERE — the original run's
            // `approval_decided` rides its own chain (ADR-099 §4).
            approval: None,
        })
    }

    /// The single-execution lane (no `for_each:`).
    // REASON: the run-scoped seams plus the boundary render + the F-O1 label.
    #[allow(clippy::too_many_arguments)]
    async fn run_single(
        &self,
        task: &RawTask,
        wf: &RawWorkflow,
        with_ns: BTreeMap<String, Value>,
        records: &BTreeMap<String, TaskRecord>,
        bags: ValueBags<'_>,
        permits: Option<&Permits>,
        types: &BTreeMap<String, nika_types::types::NikaType>,
        ledger: &crate::ledger::RunLedger,
        integrity: &nika_cap::Integrity,
        run_start: nika_kernel::tool_executor::ToolRunStart,
    ) -> SettleAs {
        // `with:` materialized at the boundary (spec 03 §dispatch
        // pipeline) — the single lane consumes it as rendered.
        let scope = (bags.scope(records)).with_task_context(Some(&with_ns), None, None, permits);
        let started = self.clock.now();
        let witness = std::sync::Arc::new(PermitWitness::new());
        let attempt = self.attempt_loop((task, wf), &scope, types, ledger, &witness, run_start);
        let ran = nika_builtin::witness::scope_attempt_witness(witness.clone(), attempt).await;
        let seams = (ledger, run_start);
        self.settle_after_finally((task, wf, &scope), ran, integrity, seams, started)
            .await
    }

    /// The `for_each:` fan-out lane (spec 03 · closed at v1).
    // REASON: same run-scoped seams as the pipeline + the F-O1 label.
    #[allow(clippy::too_many_arguments)]
    async fn run_fan_out(
        &self,
        task: &RawTask,
        wf: &RawWorkflow,
        collection: &ForEachValue,
        boundary_with: &BTreeMap<String, Value>,
        records: &BTreeMap<String, TaskRecord>,
        bags: ValueBags<'_>,
        permits: Option<&Permits>,
        types: &BTreeMap<String, nika_types::types::NikaType>,
        ledger: &crate::ledger::RunLedger,
        integrity: &nika_cap::Integrity,
        run_start: nika_kernel::tool_executor::ToolRunStart,
    ) -> SettleAs {
        let items = match fan_out::resolve_fan_out_items(
            collection,
            task.max_items.as_ref().map(|m| m.value),
            boundary_with,
            bags,
        ) {
            Ok(items) => items,
            Err(settle) => return *settle,
        };

        let started = self.clock.now();
        let held = HeldSecrets::new(&bags.guarded());
        let (cap, fail_fast) = Self::fan_out_limits(task, items.len());
        let total = items.len();
        let began = fan_out::unstarted(total, self.run_depth);
        let mut usages = BTreeMap::new(); // each yielded iteration's receipt, by index
        let queued_stop = std::sync::atomic::AtomicBool::new(false);
        let pace = fan_out::Pace::new(task.min_interval.as_ref().map(|m| m.value));
        let mut stream = futures_util::stream::iter(
            items
                .iter()
                .enumerate()
                .take_while(|_| self.fan_out_may_start(ledger, &queued_stop))
                .map(|(index, item)| {
                    let held = &held;
                    let locals = IterationLocals { item, index, held };
                    let iteration = self.run_iteration(
                        task, wf, records, bags, locals, permits, types, ledger, run_start,
                    );
                    let item_run =
                        fan_out::started_on_first_poll(index, began.get(index), iteration);
                    self.paced_item(&pace, (ledger, &queued_stop), item_run)
                }),
        )
        .buffer_unordered(cap)
        .filter_map(std::future::ready)
        .inspect(|(i, ran)| drop(usages.insert(*i, ran.usage.clone())));

        let deadline = task.deadline.as_ref().map(|d| d.value);
        let expiry = async {
            match deadline {
                Some(limit) => self.clock.sleep(limit).await,
                None => std::future::pending().await,
            }
        };
        let (mut acc, timed_out) =
            fan_out::collect_fan_out(&mut stream, total, fail_fast, expiry).await;
        drop(stream);
        if let (true, Some(limit)) = (timed_out, deadline) {
            acc.first_error = Some(fan_out::deadline_record(limit, acc.outputs.len(), total));
        }
        let rows = std::mem::take(&mut acc.items);
        let item_terminals = fan_out::items_json(rows, &items, &began, &held);
        let withheld = acc.outputs.len() < total;
        if withheld && ledger.tripped() && acc.first_error.is_none() {
            acc.first_error = Some(fan_out::budget_stop_record(total - acc.outputs.len()));
        }
        let stopped = withheld && queued_stop.load(std::sync::atomic::Ordering::Relaxed);
        let usage = fan_out::fan_usage(usages);
        let ran = self.fan_out_ran(acc, (total, stopped), item_terminals, usage);
        let scope = Self::fan_out_finally_scope(records, bags, permits);
        let seams = (ledger, run_start);
        self.settle_after_finally((task, wf, &scope), ran, integrity, seams, started)
            .await
    }

    /// The settled fan-out as one task record. A root Stop that actually withheld an item
    /// (`stopped`) is operator control; a token set after every item completed never erases
    /// those successes.
    fn fan_out_ran(
        &self,
        acc: fan_out::FanOutAccum,
        (total, stopped): (usize, bool),
        item_terminals: String,
        usage: Option<Box<UsageSplit>>,
    ) -> RanTask {
        let cancelled = acc
            .operator_cancelled
            .or_else(|| stopped.then(|| Box::new(Self::fan_out_withheld_stop())));
        let result = if let Some(mut stopped) = cancelled {
            stopped.cost_usd = acc.cost_sum;
            stopped.cost_unpriced = acc.unpriced;
            RunResult::OperatorCancelled(stopped)
        } else {
            fan_out::fan_out_result(
                acc.outputs,
                acc.tokens_sum,
                (acc.first_error, acc.first_recovered_from),
                &acc.recovered_rows,
                (acc.cost_sum, acc.unpriced),
            )
        };
        RanTask {
            note: if matches!(&result, RunResult::OperatorCancelled(_)) {
                crate::world_stop::fan_out_stop_note(self.world_stopped())
            } else {
                fan_out::fan_note(
                    total,
                    acc.recovered,
                    &acc.failed_items,
                    &acc.recovered_reasons,
                )
            },
            retries: acc.retries,
            agent_events: acc.agent_events,
            decisions: acc.decisions,
            cleanup_declassified: Vec::new(),
            evidence: None,
            duration_ms: 0,
            began_at_ns: None,
            items: Some(FanItems::new(item_terminals, acc.recovered)),
            usage,
            result,
        }
    }

    /// Whether the next fan-out item may start: the budget holds and no root Stop arrived. A Stop
    /// that withholds an item is remembered in `queued_stop`.
    fn fan_out_may_start(
        &self,
        ledger: &crate::ledger::RunLedger,
        queued_stop: &std::sync::atomic::AtomicBool,
    ) -> bool {
        if ledger.tripped() {
            return false;
        }
        let stopped = self.stop_asked();
        if stopped {
            queued_stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        !stopped
    }

    /// One fan-out item once its start comes (`for_each.min_interval`), or `None` when the batch
    /// stopped meanwhile: an item that waits for its start has not started (spec 03), and the
    /// run's Stop ends its wait at once.
    async fn paced_item<F: std::future::Future>(
        &self,
        pace: &fan_out::Pace,
        (ledger, queued_stop): (&crate::ledger::RunLedger, &std::sync::atomic::AtomicBool),
        item: F,
    ) -> Option<F::Output> {
        let wait = pace.reserve(self.clock.now());
        if !wait.is_zero() {
            self.backoff(wait).await;
            if !self.fan_out_may_start(ledger, queued_stop) {
                return None;
            }
        }
        Some(item.await)
    }

    /// The outcome of a fan-out whose root Stop withheld an item before it could start:
    /// operator control, never an authored error.
    fn fan_out_withheld_stop() -> FailedOutcome {
        FailedOutcome::new(
            TaskErrorRecord::new(
                "NIKA-CANCEL-001",
                "cancelled by the operator before another fan-out item could start",
                false,
            ),
            None,
            None,
            None,
        )
        .with_operator_cancelled(true)
    }

    fn fan_out_limits(task: &RawTask, item_count: usize) -> (usize, bool) {
        let cap = task
            .max_parallel
            .as_ref()
            .map_or(item_count, |m| (m.value as usize).max(1));
        (cap, task.fail_fast.as_ref().is_none_or(|f| f.value))
    }

    /// The `on_finally:` scope for a fan-out — `item`/`index` out of
    /// scope by law, and `permits` MUST flow so a fan-out `on_finally`
    /// exec is enforced like every other (NIKA-SEC-004) —
    /// `Scope::workflow` would drop it to None (the cleanup-bypass gap).
    fn fan_out_finally_scope<'a>(
        records: &'a BTreeMap<String, TaskRecord>,
        bags: ValueBags<'a>,
        permits: Option<&'a Permits>,
    ) -> Scope<'a> {
        (bags.scope(records)).with_task_context(None, None, None, permits)
    }

    /// One `for_each` iteration · per-iteration `with:` + locals +
    /// attempt loop (`retry:`/`timeout:`/`on_error:` per iteration).
    // REASON: the per-iteration seams (item · index) on top of the
    // pipeline's run-scoped ones — each param is distinct state.
    #[allow(clippy::too_many_arguments)]
    async fn run_iteration(
        &self,
        task: &RawTask,
        wf: &RawWorkflow,
        records: &BTreeMap<String, TaskRecord>,
        bags: ValueBags<'_>,
        locals: IterationLocals<'_>,
        permits: Option<&Permits>,
        types: &BTreeMap<String, nika_types::types::NikaType>,
        ledger: &crate::ledger::RunLedger,
        run_start: nika_kernel::tool_executor::ToolRunStart,
    ) -> RanTask {
        let with_ns = match render_with(
            task,
            &wf.tasks,
            records,
            bags,
            Some(locals.item),
            Some(locals.index),
        ) {
            Ok(ns) => ns,
            Err(err) => {
                let mut ran = RanTask {
                    note: String::new(),
                    retries: Vec::new(),
                    agent_events: Vec::new(),
                    decisions: Vec::new(),
                    cleanup_declassified: Vec::new(),
                    evidence: None,
                    duration_ms: 0,
                    began_at_ns: None,
                    items: None,
                    usage: None,
                    result: RunResult::Failed {
                        error: runtime_error_record(&err),
                        cost_usd: None,
                        cost_unpriced: None,
                        access: None,
                        access_refused: None,
                        child: None,
                    },
                };
                fan_out::stamp_iteration(&mut ran, &locals);
                return ran;
            }
        };
        let scope = (bags.scope(records)).with_task_context(
            Some(&with_ns),
            Some(locals.item),
            Some(locals.index),
            permits,
        );
        let witness = std::sync::Arc::new(PermitWitness::new());
        let attempt = self.attempt_loop((task, wf), &scope, types, ledger, &witness, run_start);
        let mut ran = nika_builtin::witness::scope_attempt_witness(witness.clone(), attempt).await;
        // Stamp the lane: without it a 2-iteration fan-out and a retried
        // single lane produce indistinguishable flat streams (review F3).
        #[allow(clippy::cast_possible_truncation)] // fan-out ≪ u32::MAX
        for stamped in &mut ran.agent_events {
            stamped.iteration = Some(locals.index as u32);
        }
        fan_out::stamp_iteration(&mut ran, &locals);
        ran
    }

    /// The per-attempt dispatch context (the fn-length law's
    /// extraction) — the bound `--answer` for THIS task rides it (B5,
    /// until an attempt spends it: the attempt loop then withholds it), the
    /// child budget reads the ledger AT CALL TIME (law 6), the ledger
    /// takes a dropped attempt's provider requests (B7), and the workflow
    /// is where a seat only the run decides is judged (B9).
    fn task_ctx<'a>(
        &'a self,
        (task, wf): (&'a RawTask, &'a RawWorkflow),
        deadline: Option<std::time::Duration>,
        ledger: &'a crate::ledger::RunLedger,
        witness: &'a PermitWitness,
        run_start: nika_kernel::tool_executor::ToolRunStart,
    ) -> DispatchCtx<'a> {
        let mut ctx = DispatchCtx::of_task(task, deadline, ledger.remaining_usd(), witness);
        // The harness gate's answer counts for the ask it was given to alone.
        ctx.gate_answer = (self.prompt_answers.get(&task.id.value))
            .filter(|_| matches!(task.action, RawAction::Agent(_)))
            .and_then(|answer| self.approvals.answer_to_ask(&task.id.value, answer));
        ctx.run_start = run_start;
        ctx.attempt = Some((ledger, wf, task));
        ctx
    }

    async fn attempt_loop(
        &self,
        (task, wf): (&RawTask, &RawWorkflow),
        scope: &Scope<'_>,
        types: &BTreeMap<String, nika_types::types::NikaType>,
        ledger: &crate::ledger::RunLedger,
        witness: &PermitWitness,
        run_start: nika_kernel::tool_executor::ToolRunStart,
    ) -> RanTask {
        let started = self.clock.now();
        let (max_attempts, jitter_key) = retry_parameters(task, scope);
        let mut note = String::new();
        let mut retries: Vec<RetryStamp> = Vec::new();
        // Outside the timeout-cancellable region — survives the attempt's drop (review F1).
        let agent_buffer = crate::agent_events::BufferingObserver::new();
        // The `mcp:` call a dropped attempt stopped leaves its name here, for the timeout to read.
        let stopped = ledger.stopped_slot(&task.id.value).child();
        let seat_stop = HarnessStop::new(); // a seat turn's stop at the timeout (`seat_stop.rs`)
        let mut attempt_marks: Vec<usize> = Vec::new();
        // The routes of a `fallback:` list ([`RouteWalk`]), read outside the cancellable region.
        let walk = self.route_walk(task, wf);
        let mut outcome = {
            // `budget` = the task's ONE `timeout:` — enforced below AND at dispatch (F1).
            let budget = task.timeout.as_ref().map(|t| t.value);
            // The `returns:` contract, resolved ONCE (spec 09 · W3) — `None` = gradual.
            let contract = crate::contract::TaskContract::of(task, types);
            // F-O1 PR-2 · the re-gate's per-template oracle — computed ONCE, used per attempt.
            let groups = folded_groups(task, &wf.tasks);
            let value_taint = crate::integrity::ValueTaint::of_task(task, scope.records(), &groups);
            // law 6 · the child budget reads the ledger AT CALL TIME (per attempt).
            let ctx = || {
                let mut ctx = self.task_ctx((task, wf), budget, ledger, witness, run_start);
                ctx.stopped = Some(stopped.clone());
                ctx.seat_stop = Some(seat_stop.clone());
                ctx.item = scope.index(); // the fan-out's item (`run_iteration`)
                ctx.route = walked(&walk, |walk| walk.route());
                // B5 · one answer, one ask: a replay never re-arms an answer already spent.
                ctx.gate_answer
                    .take_if(|_| agent_buffer.gate_answer_spent());
                ctx
            };
            let attempts = Box::pin(async {
                let mut attempt = 1_u32;
                // Spend of FAILED attempts — folded onto the terminal frame.
                let mut failed_calls = Vec::new();
                let mut failed_cost: Option<f64> = None;
                let mut failed_unpriced: Option<nika_types::cost::UnpricedReason> = None;
                loop {
                    let spent = (failed_cost, failed_unpriced); // a stopped run: no attempt
                    if let Some(stopped) = self.stopped_before(attempt, &mut retries, spent) {
                        return Err(retain_failed_calls(stopped, &failed_calls));
                    }
                    let dispatched = self
                        .dispatch(
                            &task.action,
                            scope,
                            &value_taint,
                            &agent_buffer,
                            ctx(),
                            contract.as_ref(),
                        )
                        .await;
                    note.clone_from(&dispatched.note);
                    attempt_marks.push(agent_buffer.len());
                    match dispatched.result {
                        Ok(mut ok) => {
                            walked(&walk, |walk| walk.served_on(ok.access.as_deref()));
                            // THE leaf debit site (its OWN spend — failed
                            // attempts debited theirs; frame reports all).
                            ledger.debit_ok(&ok);
                            ok.fold_failed_spend(failed_cost, failed_unpriced);
                            UsageSplit::join_calls(&mut ok.usage, &failed_calls, true);
                            return Ok(ok);
                        }
                        Err(failed) => {
                            let failed = seat_stop::spent(failed, &seat_stop);
                            let kept = (&mut failed_cost, &mut failed_unpriced, &mut failed_calls);
                            let asked = (task, &walk, max_attempts, jitter_key.as_str());
                            if let Some(retry) = self
                                .after_failed_attempt(asked, failed, ledger, kept)
                                .map_err(|f| *f)?
                            {
                                let delay = Duration::from_millis(retry.delay_ms);
                                retries.push(retry);
                                self.backoff(delay).await;
                            }
                            attempt += 1;
                        }
                    }
                }
            });
            self.race_budget(attempts, budget, (&stopped, &seat_stop))
                .await
        };
        with_routes_tried(&mut outcome, walk);
        let parts = (note, retries, agent_buffer, attempt_marks);
        self.attempts_settled((task, wf, scope), outcome, parts, started, witness)
    }

    /// The walk of `task`'s routes over the frozen plan ([`RouteWalk`]), on the model the run
    /// resolves for it (its own `model:`, `--model`, the envelope's, inputs and defaults
    /// applied), `None` when only a render decides it.
    fn route_walk(&self, task: &RawTask, wf: &RawWorkflow) -> Mutex<RouteWalk> {
        let (model_override, overrides) = (self.model_override.as_deref(), &self.var_overrides);
        let effective = (nika_check::analyzer::resolved_task_models(wf, model_override, overrides))
            .into_iter()
            .find_map(|(id, model)| (id == task.id.value).then_some(model));
        let (plan, id) = (self.access_plan.as_ref(), &task.id.value);
        Mutex::new(RouteWalk::of(plan, id, effective.as_deref()))
    }

    /// One failed attempt settled against `retry:` and the routes of the task's list (spec 05 ·
    /// 01 §run, Declared alternatives): `retry:` counts the attempts on the route in force.
    /// `Ok(Some)` waits and retries on it, `Ok(None)` hands the task to the next route once
    /// `retry:` allows no further attempt on this one and every attempt on it served nothing,
    /// `Err` is the task's failure, with every failed call kept. Split out of `attempt_loop` at
    /// the 100-line ratchet.
    pub(crate) fn after_failed_attempt(
        &self,
        (task, walk, max_attempts, jitter_key): (&RawTask, &Mutex<RouteWalk>, u32, &str),
        failed: crate::dispatch::FailedDispatch,
        ledger: &crate::ledger::RunLedger,
        (failed_cost, failed_unpriced, failed_calls): (
            &mut Option<f64>,
            &mut Option<nika_types::cost::UnpricedReason>,
            &mut Vec<InferenceCall>,
        ),
    ) -> Result<Option<RetryStamp>, Box<FailedOutcome>> {
        if let Some(u) = &failed.usage {
            failed_calls.extend_from_slice(&u.inference_calls);
        }
        // The model the attempt rendered decides a rehearsal where only a render could.
        let rendered = failed.access.as_ref().map(|lane| lane.model.clone());
        walked(walk, |walk| walk.rendered(rendered.as_deref()));
        // A route changes as a retry starts: never once the run stopped (01 « When none does »).
        let stopped = failed.operator_cancelled || self.stop_asked() || self.world_stopped();
        let stopped = stopped || ledger.tripped();
        let served = unless_stopped(failed.served_nothing, (stopped, failed.retry_forbidden));
        let route_attempt = walked(walk, |walk| walk.attempt_failed(served));
        let retry = self.failed_attempt_retry(
            task,
            failed,
            ledger,
            failed_cost,
            failed_unpriced,
            route_attempt,
            max_attempts,
            jitter_key,
        );
        let mut failed = match retry {
            Ok(retry) => return Ok(Some(retry)),
            Err(failed) => failed,
        };
        // The next route runs only if its floor fits what the cap leaves (spec 13): else the task
        // fails on the route in force, with that route's code (01 « When none does »: a cost cap).
        let next = walked(walk, |walk| walk.next_model().map(|m| m.map(str::to_owned)));
        let left = (failed.access.as_deref(), failed.access_refused.as_deref());
        if let Some(why) = next.and_then(|m| cap_refusal(task, m.as_deref(), ledger)) {
            failed.record.message.push_str(&why);
            walked(walk, RouteWalk::stays);
        } else if walked(walk, |walk| walk.hand_over_with(left)) {
            return Ok(None);
        }
        walked(walk, RouteWalk::failed);
        Err(Box::new(retain_failed_calls(*failed, failed_calls)))
    }

    /// The task's record once its attempts settled (split out of `attempt_loop` at the 100-line
    /// ratchet): its note, retries, agent events and time, read once the attempts settled, so a
    /// stop during them keeps the failure from `on_error`.
    fn attempts_settled(
        &self,
        (task, wf, scope): (&RawTask, &RawWorkflow, &Scope<'_>),
        mut outcome: Result<DispatchOk, FailedOutcome>,
        (note, retries, agent_buffer, attempt_marks): (
            String,
            Vec<RetryStamp>,
            crate::agent_events::BufferingObserver,
            Vec<usize>,
        ),
        started: std::time::Instant,
        witness: &PermitWitness,
    ) -> RanTask {
        let duration_ms = self.since_ms(started);
        let note = attempt_note(note, &task.action);
        let agent_events = stamp_attempts(agent_buffer.into_events(), &attempt_marks);
        seat_stop::name_kept_images(&mut outcome, &task.action, &agent_events);
        let attempts = (note, retries, agent_events, duration_ms);
        settled_task(
            (task, wf, scope, self.world_stopped()),
            outcome,
            attempts,
            witness.take(),
        )
    }

    /// Race the attempt future against the task's ONE `timeout:` budget
    /// (spec 03 · the total across retries and their backoff sleeps).
    ///
    /// `attempt_loop` boxes the attempts where it creates them, so this future holds a pointer
    /// to them. It keeps its argument three times: the capture, the unbudgeted branch's await,
    /// and the pinned attempts, which live across two awaits (the select, then a seat's grace)
    /// and so share no memory with that branch. Inline, the futures of the task above it, up to
    /// the fan-out item a resident polls on a 2 MiB thread, would hold those three copies.
    async fn race_budget<F>(
        &self,
        attempts: F,
        budget: Option<Duration>,
        (stopped, seat_stop): (&nika_verb_invoke::StoppedCallSlot, &HarnessStop),
    ) -> Result<DispatchOk, FailedOutcome>
    where
        F: Future<Output = Result<DispatchOk, FailedOutcome>>,
    {
        match budget {
            None => attempts.await,
            Some(limit) => {
                let (finished, handed_back) = {
                    let mut attempts = std::pin::pin!(attempts);
                    let timer = std::pin::pin!(self.clock.sleep(limit));
                    match futures_util::future::select(attempts.as_mut(), timer).await {
                        futures_util::future::Either::Left((result, _)) => (Some(result), None),
                        futures_util::future::Either::Right(((), _)) => {
                            // A seat's turn is stopped, not dropped (`seat_stop.rs`).
                            let grace = seat_stop::seat_grace(&self.clock, attempts, seat_stop);
                            (None, grace.await)
                        }
                    }
                    // The attempt loop is dropped HERE — futures
                    // cancellation at the await point · exec subprocesses
                    // die via the runner's kill-on-drop contract · an
                    // `mcp:` call's guard names the call it stopped.
                };
                if let Some(result) = finished {
                    result
                } else {
                    let message = format!("task exceeded its timeout of {} ms", limit.as_millis());
                    let stopped_call = stopped.take().map(|call| call.to_value());
                    let details = seat_stop::timeout_details(stopped_call, handed_back.as_ref());
                    let timeout = FailedOutcome {
                        operator_cancelled: false,
                        access: None,
                        usage: None,
                        access_refused: None,
                        child: None,
                        // never retryable (spec 03)
                        record: TaskErrorRecord::detailed(TIMEOUT_CODE, message, false, details),
                        // A dropped attempt reported no spend of its own:
                        // every provider request it sent reached the ledger
                        // through the dispatch journal, its charge unknown
                        // unless it returned evidence (B7), and every tool
                        // success it received, at its known cost, through
                        // its receipts. A stopped seat turn that was handed
                        // back reported its own: `seat_stop::counted` puts
                        // it here.
                        cost_usd: None,
                        cost_unpriced: None,
                        // The dropped attempt's binding evidence dies
                        // with it (futures-cancellation — the gate
                        // verdict was never journaled either).
                        evidence: None,
                    };
                    Err(seat_stop::counted(timeout, handed_back))
                }
            }
        }
    }

    /// Milliseconds since `started` per the injected clock.
    fn since_ms(&self, started: std::time::Instant) -> u64 {
        // checked_duration_since: the ClockDyn contract does not forbid
        // a non-monotonic now() (an injected seam) — `duration_since`
        // would PANIC there (std contract) · a backwards clock reads as
        // 0 elapsed, honestly (review P1 · rust-pro angles).
        self.clock
            .now()
            .checked_duration_since(started)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    }
}

fn retry_parameters(task: &RawTask, scope: &Scope<'_>) -> (u32, String) {
    let max_attempts = task
        .retry
        .as_ref()
        .map_or(1, |r| r.value.max_attempts.max(1));
    (max_attempts, jitter_key(task, scope))
}

/// Why a handover is not made when the next route's floor per call, at the task's token bound,
/// does not fit what the run's cap leaves (spec 13): never a call the cap cannot pay. `None`
/// without a cap, or when the route has no known price (the launch judged that).
fn cap_refusal(
    task: &RawTask,
    model: Option<&str>,
    ledger: &crate::ledger::RunLedger,
) -> Option<String> {
    let left = ledger.remaining_usd()?;
    let max_tokens = match &task.action {
        RawAction::Infer(infer) => infer.max_tokens.as_ref().map(|t| u64::from(t.value)),
        RawAction::Agent(agent) => agent.max_tokens_total.as_ref().map(|t| t.value),
        _ => None,
    };
    let floor = nika_check::route_call_usd(model?, max_tokens)?;
    (floor > left).then(|| {
        format!(
            " · the next route of the task's `fallback:` list costs at least ${floor:.6} a call \
             and the run's --max-cost-usd leaves ${left:.6}, so it was not tried"
        )
    })
}

/// `act` on the walk of a task's routes, read through a lock no panic can leave poisoned for
/// good: the walk holds plain data.
fn walked<R>(walk: &Mutex<RouteWalk>, act: impl FnOnce(&mut RouteWalk) -> R) -> R {
    act(&mut walk.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The record of the routes a `fallback:` list reached (spec 17 §Routes tried) on the outcome's
/// usage split, which every terminal shape carries; nothing for a task without a list.
fn with_routes_tried(outcome: &mut Result<DispatchOk, FailedOutcome>, walk: Mutex<RouteWalk>) {
    let mut walk = walk.into_inner().unwrap_or_else(PoisonError::into_inner);
    walk.unsettled();
    let Some(record) = walk.record() else {
        return;
    };
    let usage = match outcome {
        Ok(ok) => &mut ok.usage,
        Err(failed) => &mut failed.usage,
    };
    let usage = usage.get_or_insert_with(Box::default);
    (usage.routes_tried, usage.route_receipts) = (Some(record), walk.receipts());
}

fn retain_failed_calls(mut failed: FailedOutcome, calls: &[InferenceCall]) -> FailedOutcome {
    UsageSplit::join_calls(&mut failed.usage, calls, false);
    failed
}

fn attempt_note(mut note: String, action: &RawAction) -> String {
    if note.is_empty() {
        verb_note_prefix(action).clone_into(&mut note); // timed out pre-dispatch
    }
    note
}

/// The task's record once its attempts settle (split out of `attempt_loop` at the 100-line
/// ratchet): the outcome folded into its result, evidence and usage, beside the attempts' note,
/// retries, agent events and time, and the permit decisions they took.
fn settled_task(
    (task, wf, scope, stopped): (&RawTask, &RawWorkflow, &Scope<'_>, bool),
    outcome: Result<DispatchOk, FailedOutcome>,
    (note, retries, agent_events, duration_ms): (
        String,
        Vec<RetryStamp>,
        Vec<crate::agent_events::StampedAgentEvent>,
        u64,
    ),
    decisions: Vec<crate::witness::PermitDecision>,
) -> RanTask {
    let (result, evidence, usage) = dispatch_result((task, wf, scope), outcome, stopped);
    RanTask {
        note,
        retries,
        agent_events,
        decisions,
        cleanup_declassified: Vec::new(),
        evidence,
        duration_ms,
        began_at_ns: None,
        items: None,
        usage,
        result,
    }
}

/// Evaluate the task's `output:` named bindings (spec 04 §Output binding)
/// over its FINAL raw output, returning `<name>` → value.
///
/// - **Success** · each binding's jq runs over the success raw output. The
///   FIRST binding that errors (NIKA-VAR-002 cardinality · NIKA-VAR-004
///   runtime) REPLACES the success in `settle` with a failure (the
///   binding is part of producing the output · its failure fails the task
///   · spec 04 §binding rules + 05) and the returned map is all-`Null`.
/// - **Non-success** (skipped · cancelled · failed · failed-before-start)
///   · every declared binding reads defined-`Null` (spec 04 · so a
///   downstream `tasks.X.<name>` of a skipped branch resolves to null,
///   not a 1702). The success VALUE is never recomputed.
///
/// Returns an empty map when the task declares no `output:` (the common
/// lane pays nothing). `pub(crate)`: the recover-await resolution binds
/// over the deferred value through THIS one site (spec 05 · the recovery
/// substitutes the raw output BEFORE binding extraction).
pub(crate) fn bind_outputs(
    task: &RawTask,
    settle: &mut SettleAs,
    jq_clock: nika_cap::JqClock,
) -> BTreeMap<String, Value> {
    if task.extract.is_empty() {
        return BTreeMap::new();
    }
    // The success raw output, if this task succeeded — bindings extract
    // from it. Borrow it read-only first; the failure-replacement below
    // only runs on the error path (no borrow conflict).
    if let Some(output) = success_output(settle) {
        match eval_all_bindings(task, output, jq_clock) {
            Ok(named) => return named,
            // A binding failed → the task fails (NIKA-VAR-002/004). The
            // terminal frame becomes TaskFailed · bindings read null.
            Err(error) => {
                replace_success_with_failure(settle, error);
            }
        }
    }
    // Non-success (or just-failed-by-binding): every declared binding is
    // defined-null (spec 04).
    null_bindings(task)
}

/// Every declared `output:` binding mapped to defined-`Null` (spec 04 ·
/// the read of a binding on a non-success task). Names are unique (the
/// checker · §rules) · empty when the task declares no `output:`.
fn null_bindings(task: &RawTask) -> BTreeMap<String, Value> {
    task.extract
        .iter()
        .map(|(name, _)| (name.value.clone(), Value::Null))
        .collect()
}

/// The boundary `with:` render's failure Finish (spec 03 · a boundary
/// error settles failure OUTSIDE `on_error` scope — the armor covers
/// the verb, not the boundary) — split out of `run_task_pipeline` for
/// the 100-line fn ratchet · semantics unchanged.
fn with_error_finish(id: String, task: &RawTask, err: &crate::errors::RuntimeError) -> Finish {
    Finish {
        id,
        settle: SettleAs::FailedBeforeStart {
            stage: "with",
            error: runtime_error_record(err),
        },
        named: null_bindings(task),
        resume: None,
        // Never started — no content flowed (the F-O1 label is trusted
        // by default · the door never opened either).
        integrity: nika_cap::Integrity::trusted(),
        declassified: Vec::new(),
        approval: None,
    }
}

/// The F-P4 refusal's Finish (NEP-0013 · the gate's `Refused` arm) —
/// split out of `run_task_pipeline` for the 100-line fn ratchet: the
/// task never starts (the capability was refused before dispatch), the
/// typed `NIKA-SEC-010` cascades, and the deny attestation rides to the
/// settle spine. Semantics unchanged.
/// The settle of a gate a standing consent record decided: `true`, with no
/// dispatch, so no prompter is asked and no tool is invoked.
fn standing_settle() -> SettleAs {
    SettleAs::Ran(Box::new(RanTask {
        note: "invoke · nika:prompt · standing consent".to_owned(),
        retries: Vec::new(),
        agent_events: Vec::new(),
        decisions: Vec::new(),
        cleanup_declassified: Vec::new(),
        evidence: None,
        duration_ms: 0,
        began_at_ns: None,
        items: None,
        usage: None,
        result: RunResult::Success {
            value: Value::Bool(true),
            tokens: None,
            recovered_from: None,
            recover_identity: None,
            warning: None,
            child: None,
            cost_usd: None,
            cost_unpriced: None,
            model: None,
            access: None,
        },
    }))
}

fn approval_refusal_finish(
    id: String,
    task: &RawTask,
    refusal: crate::approval::Refusal,
) -> Finish {
    Finish {
        id,
        settle: SettleAs::FailedBeforeStart {
            stage: "approval",
            error: TaskErrorRecord::new(crate::approval::APPROVAL_CODE, refusal.detail, false),
        },
        named: null_bindings(task),
        resume: None,
        // Never started — no content flowed.
        integrity: nika_cap::Integrity::trusted(),
        declassified: Vec::new(),
        approval: Some(refusal.attestation),
    }
}

/// The success raw output of a settled task (the value bindings extract
/// from), or `None` when the task did not settle as a plain success.
/// `pub(crate)`: the recover-await resolution re-applies the pipeline's
/// binding + leak-filter steps over the deferred value.
pub(crate) fn success_output(settle: &SettleAs) -> Option<&Value> {
    match settle {
        SettleAs::Ran(ran) => match &ran.result {
            RunResult::Success { value, .. } => Some(value),
            RunResult::SkippedWithError { .. }
            | RunResult::Failed { .. }
            | RunResult::OperatorCancelled(_)
            | RunResult::PendingRecovery(_) => None,
        },
        // A cache hit IS a success — bindings extract from the
        // rehydrated output (ADR-099 · downstream parity with live).
        SettleAs::CacheHit { output } => Some(output),
        // So is a recovery evaluated again, unless its render failed.
        SettleAs::Reevaluated(again) => again.settled.as_ref().ok(),
        SettleAs::Cancelled { .. }
        | SettleAs::SkippedGate { .. }
        | SettleAs::FailedBeforeStart { .. } => None,
    }
}

/// Drop the resume stamp when the success output carries a resolved
/// secret VALUE — it must not reach the trace (ADR-099 §1: no
/// secret-derived material); the task then records no key and re-runs
/// live on resume. A recovered value that carries one keeps the stamp
/// without its output ([`crate::resume::ResumeStamp::without_output`]):
/// the frame journals the hashes and the recovered mark, never the value or
/// its identity, so a resume evaluates that `recover:` again and never runs
/// the action (spec 17).
pub(crate) fn filter_leaky_resume(
    resume: Option<crate::resume::ResumeStamp>,
    settle: &SettleAs,
    resume_ctx: &crate::resume::ResumeContext,
) -> Option<crate::resume::ResumeStamp> {
    let leaks = success_output(settle)
        .and_then(|v| serde_json::to_string(v).ok())
        .is_some_and(|text| resume_ctx.leaks_secret(&text));
    if !leaks && !splits_secret(settle, resume_ctx) {
        return resume;
    }
    resume
        .filter(|_| recovered_alone(settle))
        .map(crate::resume::ResumeStamp::without_output)
}

/// Whether the value of a delegated turn begins with the end of a secret the
/// turn began in an earlier message: the journal masks it there, so no
/// resume may serve it.
fn splits_secret(settle: &SettleAs, resume_ctx: &crate::resume::ResumeContext) -> bool {
    let SettleAs::Ran(ran) = settle else {
        return false;
    };
    let seat = ran.usage.as_ref().and_then(|usage| usage.seat.as_ref());
    match (seat.and_then(|seat| seat.transcript.as_ref()), &ran.result) {
        (
            Some(whole),
            RunResult::Success {
                value: Value::String(said),
                ..
            },
        ) => resume_ctx.splits_secret(whole, said),
        _ => false,
    }
}

/// Whether `settle` is a success whose whole value a recovery gave,
/// evaluated live or again: a recovered task, or a fan-out whose every row
/// was recovered.
fn recovered_alone(settle: &SettleAs) -> bool {
    let (value, items) = match settle {
        SettleAs::Ran(ran) => match &ran.result {
            RunResult::Success {
                value,
                recovered_from: Some(_),
                ..
            } => (value, ran.items.as_ref()),
            _ => return false,
        },
        SettleAs::Reevaluated(again) => match &again.settled {
            Ok(value) => (value, again.items.as_ref()),
            Err(_) => return false,
        },
        _ => return false,
    };
    items.is_none_or(|fan| {
        let rows = value.as_array().map_or(0, Vec::len);
        usize::try_from(fan.recovered).is_ok_and(|recovered| recovered == rows)
    })
}

/// Evaluate every `output:` binding over `output` (the raw success value)
/// — returns the full map, or the FIRST binding error (spec 04 ordering:
/// bindings are evaluated in declaration order · the first failure wins).
///
/// The error record carries the SPEC-PLANE wire code (`NIKA-VAR-002` /
/// `NIKA-VAR-004` · `spec_code()`), the user-facing form a downstream
/// `on_error.on_codes:` filters on — same convention as the `for_each`
/// NIKA-VAR-006 site (NOT the engine-internal `nika_code()` 1703).
fn eval_all_bindings(
    task: &RawTask,
    output: &Value,
    jq_clock: nika_cap::JqClock,
) -> Result<BTreeMap<String, Value>, TaskErrorRecord> {
    let mut named = BTreeMap::new();
    for (name, program) in &task.extract {
        let value = crate::jq::eval_run_binding(&name.value, &program.value, output, jq_clock)
            .map_err(|err| {
                TaskErrorRecord::new(
                    err.spec_code(),
                    // wire_message (not to_string) — OutputBinding's Display is
                    // code-first (`{code} · {msg}`); the code rides its own
                    // field, so the record message stays code-less (no double
                    // render in tasks.X.error.message / the TaskFailed detail).
                    err.wire_message(),
                    err.is_transient(),
                )
            })?;
        named.insert(name.value.clone(), value);
    }
    Ok(named)
}

/// Turn a settled SUCCESS into a FAILURE in place (an `output:` binding
/// errored · the success it would have reported is discarded). Only ever
/// called on a success-shaped settle (see [`bind_outputs`]).
fn replace_success_with_failure(settle: &mut SettleAs, error: TaskErrorRecord) {
    match settle {
        SettleAs::Ran(ran) if matches!(ran.result, RunResult::Success { .. }) => {
            // The dispatch DID run and may have billed — its spend stays
            // on the failed frame (the binding failure is downstream).
            let (cost_usd, cost_unpriced, access, child) = match &ran.result {
                RunResult::Success {
                    cost_usd,
                    cost_unpriced,
                    access,
                    child,
                    ..
                } => (*cost_usd, *cost_unpriced, access.clone(), child.clone()),
                _ => (None, None, None, None),
            };
            ran.result = RunResult::Failed {
                error,
                cost_usd,
                cost_unpriced,
                access,
                access_refused: None,
                // A succeeded child whose `output:` binding then errors keeps
                // its typed child row on the now-failed frame (spec 14 law 8).
                child,
            };
        }
        // A binding that fails over a REHYDRATED output fails the task
        // the same way (it never started — the pre-start failure shape).
        SettleAs::CacheHit { .. } => {
            *settle = SettleAs::FailedBeforeStart {
                stage: "output",
                error,
            };
        }
        // Over a value a recovery evaluated again: that evaluation fails.
        SettleAs::Reevaluated(again) if again.settled.is_ok() => {
            again.settled = Err(error);
        }
        _ => {}
    }
}

/// GATE-v2 (spec 03 §gate algebra) — `Some(finish)` when an incoming
/// edge's producer settled OUTSIDE that edge's pass-set (the task
/// settles `cancelled` · dead-path elimination · the cascade). The
/// gate is STRUCTURAL: pass-sets are context-free, no user expression
/// evaluates here — it cannot error. A gate-cancelled task never
/// produced an output: every declared binding reads defined-null.
fn gate_finish(
    task: &RawTask,
    id: String,
    records: &BTreeMap<String, TaskRecord>,
) -> Option<Finish> {
    use nika_check::analyzer::edges::SettledState;
    for (producer, kind) in nika_check::analyzer::edges::incoming_of(task)
        .into_iter()
        // The `unwind` edge is E_f: it does not gate. Cleanup is
        // DISPATCHED off its producer's settle, never admitted through
        // the precedence gate — reading it here cancelled every cleanup
        // task (the producer has no record while the wave runs).
        .filter(|(_, kind)| kind.is_scheduling())
    {
        // Missing record: unreachable (every target resolves · waves
        // order producers first · a producer parked on a recovery, or
        // held behind one, holds this task until it settles — the
        // admission in `recover::hold`) — defensively treated as
        // not-admitting, loudly NOT silently-open.
        let settled = records.get(&producer).map(|r| {
            // The alternative considered was deleting the explicit
            // `Cancelled` arm because the FCI-002 wildcard currently has the
            // same fail-closed result. That would hide the present spec row
            // inside future-version handling; keeping both makes the current
            // mapping reviewable while ensuring an unknown class inherits no
            // existing edge pass-set.
            #[allow(clippy::match_same_arms)]
            match r.status {
                TaskStatus::Success => SettledState::Success,
                TaskStatus::Failure => SettledState::Failure,
                TaskStatus::Skipped => SettledState::Skipped,
                TaskStatus::Cancelled => SettledState::Cancelled,
                _ => SettledState::Cancelled,
            }
        });
        if !settled.is_some_and(|s| kind.admits(s)) {
            return Some(Finish {
                id,
                settle: SettleAs::Cancelled {
                    note: "gate: an edge did not admit",
                    blocked_by: Some(producer),
                },
                named: null_bindings(task),
                resume: None,
                // Never ran — the output is `Null`, no content flowed.
                integrity: nika_cap::Integrity::trusted(),
                declassified: Vec::new(),
                approval: None,
            });
        }
    }
    None
}

/// The `when:` stage (spec 03 §when · POST-gate) — a LOCAL business
/// condition over `{vars · env · secrets · with}` (the boundary
/// bindings) — never the global tasks namespace (empty records =
/// defense-in-depth; the checker refused any `tasks.*` here). `false`
/// settles `skipped` (a decision, never a dead path); an evaluation
/// error settles failure OUTSIDE `on_error` scope.
fn when_finish(
    task: &RawTask,
    id: String,
    boundary_with: &BTreeMap<String, Value>,
    bags: ValueBags<'_>,
) -> Option<Finish> {
    let gate = task.when.as_ref()?;
    let empty_records = BTreeMap::new();
    let scope =
        (bags.scope(&empty_records)).with_task_context(Some(boundary_with), None, None, None);
    let settle = match eval_gate(&gate.value, &scope) {
        Ok(true) => return None,
        Ok(false) => SettleAs::SkippedGate {
            note: "when: closed (post-gate)",
            expr: match &gate.value {
                nika_schema::types::WhenGate::Expr(cel) => Some(cel.clone()),
                // `when: false` — the literal IS the story; the
                // note already says the condition closed.
                nika_schema::types::WhenGate::Literal(_) => None,
            },
        },
        Err(err) => SettleAs::FailedBeforeStart {
            stage: "when",
            error: runtime_error_record(&err),
        },
    };
    Some(Finish {
        id,
        settle,
        named: null_bindings(task),
        resume: None,
        // Never started (the gate closed · the boundary refused) — the
        // output is `Null`, no content flowed.
        integrity: nika_cap::Integrity::trusted(),
        declassified: Vec::new(),
        approval: None,
    })
}

/// Evaluate a `when:` gate value (shared by tasks + cleanup mini-tasks).
fn eval_gate(gate: &WhenGate, scope: &Scope<'_>) -> Result<bool, RuntimeError> {
    match gate {
        // CLOSED vocabulary (nika-vocab) — a future gate form is a spec
        // change that must land HERE explicitly, never silently closed.
        WhenGate::Literal(b) => Ok(*b),
        WhenGate::Expr(body) => expr::eval_when(body, scope).map_err(RuntimeError::from),
    }
}

/// Map an attempt-loop outcome to the terminal [`RunResult`] PLUS the
/// F-P6 binding evidence: a success carries the value + token spend +
/// the optional success-riding diagnostic straight through · a failure
/// runs the `on_error:` policy (spec 05). The evidence is lifted BEFORE
/// the fold so it rides OUTSIDE it — a recovered divergence keeps its
/// finding (never a warn), and a post-gate verb failure keeps the passed
/// gate's attestation.
fn dispatch_result(
    (task, wf, scope): (&RawTask, &RawWorkflow, &Scope<'_>),
    outcome: Result<DispatchOk, FailedOutcome>,
    stopped: bool,
) -> (
    RunResult,
    Option<crate::dispatch::commit::CommitEvidence>,
    Option<Box<crate::usage::UsageSplit>>,
) {
    let evidence = match &outcome {
        Ok(ok) => ok
            .commit
            .clone()
            .map(crate::dispatch::commit::CommitEvidence::Fired),
        Err(failed) => failed.evidence.clone(),
    };
    // the split rides OUTSIDE the result, like the evidence: a
    // recovered failure keeps the receipt of what it burned.
    let usage = match &outcome {
        Ok(ok) => ok.usage.clone(),
        Err(failed) => failed.usage.clone(),
    };
    let result = match outcome {
        Ok(DispatchOk {
            value,
            tokens,
            warning,
            child,
            cost_usd,
            cost_source,
            cost_unpriced,
            unpriced_inner_calls: _,
            commit: _,
            access,
            usage: _,
        }) => RunResult::Success {
            value,
            tokens,
            recovered_from: None,
            recover_identity: None,
            warning,
            child,
            cost_usd,
            cost_unpriced,
            // The by-source key IS the resolved model (`provider/name`)
            // — the same fact, now a structured frame field too.
            model: cost_source,
            access,
        },
        // A run a changed world stopped: neither `on_error` nor `retry:` applies to a verb the
        // stop stopped, or the read or the stop refused (spec 13 `world_changed`). Any other
        // failure of a task in flight keeps its own armor.
        Err(failed) if stopped && failed.operator_cancelled => {
            RunResult::OperatorCancelled(Box::new(failed))
        }
        Err(failed) if stopped && crate::world_stop::is_world_refusal(&failed.record) => {
            crate::world_stop::failed_without_armor(failed)
        }
        Err(failed) => apply_on_error((task, wf), scope, failed),
    };
    (result, evidence, usage)
}

/// `on_error:` (spec 05) — filter (`on_codes`) → ONE action.
fn apply_on_error(
    (task, wf): (&RawTask, &RawWorkflow),
    scope: &Scope<'_>,
    failed: FailedOutcome,
) -> RunResult {
    if failed.operator_cancelled {
        return RunResult::OperatorCancelled(Box::new(failed));
    }
    let FailedOutcome {
        operator_cancelled: _,
        record: error,
        cost_usd,
        cost_unpriced,
        evidence,
        access,
        usage: _,
        access_refused,
        child,
    } = failed;
    let Some(on_error) = task
        .on_error
        .as_ref()
        .filter(|on_error| on_error_applies(&on_error.value, &error))
    else {
        // No `on_error:`, or an unlisted code: falls through to the
        // default fail (spec 05).
        return RunResult::Failed {
            error,
            cost_usd,
            cost_unpriced,
            access,
            access_refused,
            child,
        };
    };
    match &on_error.value.action {
        OnErrorAction::Recover(value) => match expr::render_json(&value.value, scope) {
            Ok(recovered) => {
                // Its identity, over the records as a resume rebuilds them, rides the frame.
                let identity = crate::resume::recover_identity(&value.value, scope, &wf.tasks);
                let spend = (cost_usd, cost_unpriced);
                RunResult::recovered(recovered, error, spend, child, identity)
            }
            // A render failure explained ONLY by not-yet-terminal task
            // referents AWAITS them (spec 05 §recover step 3 · a recover
            // ref is not an edge): the settle spine decides the outcome
            // once they settle. Any other unresolved root → the task
            // fails as if `on_error:` were absent (§recover step 4).
            Err(err) => {
                let render_error = runtime_error_record(&RuntimeError::from(err));
                match crate::recover::classify_await(&value.value, scope) {
                    Some(awaiting) => {
                        RunResult::PendingRecovery(Box::new(crate::recover::PendingRecovery {
                            // F-P6 · the evidence parks WITH the failure —
                            // a recovered divergence keeps its finding.
                            failed: FailedOutcome::new(error, cost_usd, cost_unpriced, evidence)
                                .with_access(access.clone())
                                .with_access_refused(access_refused.clone())
                                .with_child(child),
                            render_error,
                            awaiting,
                            with_ns: scope.with_namespace().cloned().unwrap_or_default(),
                        }))
                    }
                    None => RunResult::Failed {
                        error: render_error,
                        cost_usd,
                        cost_unpriced,
                        access,
                        access_refused,
                        child,
                    },
                }
            }
        },
        OnErrorAction::Skip => RunResult::SkippedWithError {
            error,
            cost_usd,
            cost_unpriced,
            child,
        },
        // #[non_exhaustive] · refuse loudly.
        other => RunResult::Failed {
            error: TaskErrorRecord::new(
                nika_error::codes::NIKA_1703.to_string(),
                format!("on_error action not wired in the runtime yet: {other:?}"),
                false,
            ),
            cost_usd,
            cost_unpriced,
            access: None,
            access_refused: None,
            child: None,
        },
    }
}

/// A `RuntimeError` as a task error record. The wire code is the SPEC-PLANE
/// `spec_code()` (`NIKA-VAR-001` for an unresolved ref · `NIKA-VAR-005` for an
/// out-of-subset form · …) — the identifier `tasks.X.error.code` exposes and
/// `on_codes:` filters on — NEVER the engine-internal `nika_code()` (spec 05
/// §142 · internal codes MUST NOT leak into workflow-visible errors).
/// `pub(crate)`: the recover-await resolution maps its deferred render
/// failure through the SAME site.
pub(crate) fn runtime_error_record(err: &RuntimeError) -> TaskErrorRecord {
    TaskErrorRecord::new(err.spec_code(), err.wire_message(), err.is_transient())
}

/// The verb's note prefix when the dispatch never produced one.
fn verb_note_prefix(action: &RawAction) -> &'static str {
    match action {
        RawAction::Invoke(_) => "invoke · ?",
        RawAction::Exec(_) => "exec · ?",
        RawAction::Infer(_) => "infer · ?",
        RawAction::Agent(_) => "agent · ?",
        _ => "verb · ?",
    }
}
