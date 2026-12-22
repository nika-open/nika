// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `on_error.recover` await (spec 05 §recover resolution steps 2-4).
//!
//! A `recover: ${{ tasks.X.output }}` reference is NOT an execution-order
//! edge: resolution happens at RECOVERY time, and a referent that is not
//! yet terminal is AWAITED — deterministic, never a race. The await rides
//! the EXISTING ordered settle spine (never a new scheduler) ·
//!
//! 1. **Classify** ([`classify_await`]) — a recover render failure whose
//!    every failing island names a not-yet-terminal `tasks.X` root
//!    becomes a [`PendingRecovery`]; any other unresolved root keeps the
//!    immediate fail (the recovery fails as if `on_error:` were absent).
//! 2. **Park** ([`settle_or_park`]) — the settle spine holds the finish
//!    in a task-id-ordered side table; NO frame is emitted yet (the whole
//!    story defers, so the stream keeps per-task contiguity).
//! 3. **Retry on the spine** — after every settlement the covered parks
//!    resolve (transitively: a resolution can cover another park) and
//!    settle through the ONE emit site (`task_recovered` + terminal).
//! 4. **Hold** ([`hold`]) — a task with a parked producer (or a held
//!    one) is not dispatched with its wave: it waits, and a later wave or
//!    a pass after the last wave dispatches it once that producer settled
//!    (spec 03 · admitted once every edge producer settled). The gate then
//!    judges the producer's final state, never a missing record.
//! 5. **Forced rounds** ([`break_stall`] · [`resolve_at_end`]) — when,
//!    after the last wave, every held task waits on a park (a stall), and
//!    again at the end of the run, the fewest parks of every SINK loop of
//!    the wait graph (recoveries awaiting one another, directly or
//!    through a held task, and nothing outside the loop that could still
//!    settle) resolve together against the records where their loop's
//!    members read as their PRE-recovery FAILED record (recovery never
//!    rewrites the referent's history): first those that await only
//!    parks, all of them only when each awaits a held task (a recover
//!    target that never ran stays unresolved). Then the covered parks
//!    drain, a freed held task runs, and the next round goes on: a loop
//!    that awaits a task outside it waits until that task settled, and a
//!    park on no loop reads its target's real record, hold or no hold.
//!    At the budget or operator boundary ([`resolve_at_abort`]) every
//!    park is forced at once. Bounded by task count — nothing hangs.
//!
//! Determinism: parks and holds mutate only on the sequential settle
//! spine, the side table is a `BTreeMap` (task-id order), and resolution
//! consults nothing but the records — no clocks, signals or timeouts, so
//! the event stream stays byte-identical for any wave-parallelism cap. On
//! the streamed wave (#412) settles land in a SIDE map the caller
//! merges after the wave, so the spine's terminal truth during the wave
//! is `frozen-prior ∪ side-map` — both evolve only on that same spine.
//!
//! Boundaries (pinned by tests) · a `for_each` ITERATION never parks
//! (the fan-out settles as one task — its collector downgrades a pending
//! classification to the immediate render failure) · a run that PAUSES
//! (ADR-099) journals each park at the pause ([`pause`]): what the task
//! ran, before `workflow_paused`, and a row of that frame's `parked` array
//! with its error, attempts, hashes and spend; it has no terminal frame in
//! that leg, and the leg that resumes evaluates its `recover:` again and
//! never runs its action (spec 17 §a recovered task on resume). The tasks
//! held behind a park have not happened yet: they get no frame and run on
//! `--resume`, like the blocked prompt itself · at the budget or operator
//! boundary the parks resolve against what ran, then every held task
//! settles cancelled with the other unstarted ones, one frame each. A
//! recovery evaluated again on resume parks and resolves like a live one
//! ([`replayed`]).

use std::collections::{BTreeMap, BTreeSet};

use nika_schema::raw::RawWorkflow;
use nika_schema::types::OnErrorAction;
use nika_tmpl::expression::{NamespaceRef, expr_refs, scan_templates};
use serde_json::Value;

use crate::errors::RuntimeError;

use crate::expr::{self, Scope};
use crate::record::{TaskErrorRecord, TaskRecord, TaskStatus};
use crate::resume::ResumeContext;
use crate::stamp::{EventSink, Stamper};
use crate::task::{
    FailedOutcome, FanItems, Finish, RanTask, RetryStamp, RunResult, SettleAs, bind_outputs,
    runtime_error_record,
};

/// A recovery whose render awaits not-yet-terminal referents (spec 05
/// §recover step 3) — everything the deferred render needs, owned (the
/// pipeline scope is gone by resolution time).
pub(crate) struct PendingRecovery {
    /// The attempt-loop failure `recover:` fired on — the pre-recovery
    /// truth: its code marks `task_recovered`, its spend rides the
    /// terminal frame, and its record is what a still-parked task reads
    /// as in the workflow-end view.
    pub failed: FailedOutcome,
    /// The classification-time render failure — what a non-parking
    /// surface (a `for_each` iteration · an undeclared awaited root)
    /// reports instead of awaiting.
    pub render_error: TaskErrorRecord,
    /// The not-yet-terminal `tasks.<id>` roots the render awaits.
    pub awaiting: BTreeSet<String>,
    /// The task's rendered `with:` namespace.
    pub with_ns: BTreeMap<String, Value>,
}

/// The run-scoped READ surfaces a deferred resolution needs (the records
/// stay a separate `&mut` — they are the spine's write surface).
#[derive(Clone, Copy)]
pub(crate) struct ResolveScope<'a> {
    pub wf: &'a RawWorkflow,
    pub bags: crate::bags::ValueBags<'a>,
    pub resume_ctx: &'a ResumeContext,
    pub jq_clock: nika_cap::JqClock,
    pub run_start: nika_kernel::tool_executor::ToolRunStart,
}

/// The settle spine's park table — task-id ordered (`BTreeMap`), so
/// every drain and the workflow-end pass are deterministic — and the
/// tasks held behind it ([`hold`]), in the order they were held.
pub(crate) struct ParkedRecoveries {
    entries: BTreeMap<String, Parked>,
    /// Task indices (into `wf.tasks`) whose producer is parked or held.
    held: Vec<usize>,
}

/// One parked finish, fully deconstructed (total — no placeholder
/// results, no unreachable arms at resolution time).
struct Parked {
    /// The task's index in `wf.tasks` — re-borrows the `RawTask` at
    /// resolution (the recover template + the `output:` bindings).
    task_index: usize,
    resume: Option<crate::resume::ResumeStamp>,
    /// Where the waiting recovery comes from.
    origin: Origin,
}

/// Where a parked recovery comes from.
enum Origin {
    /// The task ran in this leg and its `on_error.recover` waits.
    Live {
        note: String,
        retries: Vec<RetryStamp>,
        agent_events: Vec<crate::agent_events::StampedAgentEvent>,
        duration_ms: u64,
        /// The fan-out's item table + repair count (#1276), carried to
        /// resolution.
        items: Option<FanItems>,
        /// The dispatch boundary's permit decisions recorded before the
        /// park (NEP-0007) — they ride to resolution like the declassify
        /// events.
        decisions: Vec<crate::witness::PermitDecision>,
        /// The `declassify:` receipt evidence computed when the task ran —
        /// the door opened BEFORE the park; the events ride to resolution.
        declassified: Vec<crate::task::DeclassifyEvidence>,
        pending: Box<PendingRecovery>,
    },
    /// The journal records the task recovered, and its `recover:`,
    /// evaluated again on resume, waits (spec 17 §a recovered task on
    /// resume): nothing ran in this leg.
    Replayed(Box<crate::task::Recorded>),
}

impl Parked {
    /// The `tasks.<id>` roots the recovery waits for.
    fn awaiting(&self) -> &BTreeSet<String> {
        match &self.origin {
            Origin::Live { pending, .. } => &pending.awaiting,
            Origin::Replayed(recorded) => &recorded.awaiting,
        }
    }

    /// The attempts the recovery repairs, the settling one included: those
    /// this leg made, or those the journal recorded.
    fn attempts(&self) -> u32 {
        match &self.origin {
            Origin::Live { retries, .. } => (u32::try_from(retries.len()))
                .unwrap_or(u32::MAX)
                .saturating_add(1),
            Origin::Replayed(recorded) => recorded.mark.attempts,
        }
    }

    /// The error the recovery repairs.
    fn failure(&self) -> &TaskErrorRecord {
        match &self.origin {
            Origin::Live { pending, .. } => &pending.failed.record,
            Origin::Replayed(recorded) => &recorded.mark.recovered_from,
        }
    }
}

impl ParkedRecoveries {
    pub(crate) fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            held: Vec::new(),
        }
    }
}

/// Classify a recover render failure (spec 05 §recover step 3): `Some`
/// with the awaited task ids when EVERY failing island of `template`
/// names at least one not-yet-terminal `tasks.X` root — the render can
/// still succeed once those referents settle. `None` keeps the immediate
/// fail: a structural fault, or a failing island a terminal state cannot
/// repair (an unknown namespace · a broken path INTO a terminal record).
///
/// Islands are probed through the render's own resolver seam
/// ([`Scope::resolve_expr`]) so this classification cannot drift from
/// what the render accepts.
pub(crate) fn classify_await(template: &Value, scope: &Scope<'_>) -> Option<BTreeSet<String>> {
    let mut leaves = Vec::new();
    string_leaves(template, &mut leaves);
    let mut awaiting = BTreeSet::new();
    for leaf in leaves {
        let Ok(islands) = scan_templates(leaf) else {
            return None; // structural fault — no terminal state repairs it
        };
        for island in islands {
            if scope.resolve_expr(&island.src).is_ok() {
                continue;
            }
            let pending: Vec<String> = expr_refs(&island.expr)
                .into_iter()
                .filter_map(|r| match r {
                    NamespaceRef::Tasks { id, .. } if !scope.records().contains_key(&id) => {
                        Some(id)
                    }
                    _ => None,
                })
                .collect();
            if pending.is_empty() {
                return None; // not explained by a pending referent — fail now
            }
            awaiting.extend(pending);
        }
    }
    (!awaiting.is_empty()).then_some(awaiting)
}

/// String leaves of a recover template, in the order the render visits
/// them (values only — object keys are never rendered).
pub(crate) fn string_leaves<'v>(value: &'v Value, out: &mut Vec<&'v str>) {
    match value {
        Value::String(s) => out.push(s),
        Value::Array(items) => items.iter().for_each(|v| string_leaves(v, out)),
        Value::Object(map) => map.values().for_each(|v| string_leaves(v, out)),
        _ => {}
    }
}

/// The spine's settle step: park a pending recovery, settle everything
/// else into `live` (the wave's side map on the streamed spine), then
/// drain every park the spine's terminal truth covers. That truth is
/// `prior ∪ live` — the frozen prior-wave records the pipelines read
/// PLUS this wave's settles so far (disjoint by construction: a task
/// settles once). One call per finish — the only integration point the
/// settle loop needs.
// REASON: the settle surface (pens + run accumulators) + the park table —
// mirrors `settle` itself.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settle_or_park(
    mut finish: Finish,
    scope: &ResolveScope<'_>,
    parked: &mut ParkedRecoveries,
    prior: &BTreeMap<String, TaskRecord>,
    live: &mut BTreeMap<String, TaskRecord>,
    ok: &mut bool,
    cache_hits: &mut Vec<String>,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) {
    // While it is parked, another recovery may read its error.
    finish.settle.mask_errors_with(|| scope.bags.guarded());
    if let Some(finish) = try_park(finish, scope, parked) {
        crate::settle::settle(finish, scope.bags, live, ok, cache_hits, stamper, sink);
    }
    drain_ready(scope, parked, prior, live, ok, cache_hits, stamper, sink);
}

/// Reassemble a `Finish` around a settle — the shared tail of every
/// park path (declined · not-parkable · resolved).
#[allow(clippy::too_many_arguments)] // the Finish parts, one slot each
fn finish_with(
    id: String,
    settle: SettleAs,
    named: BTreeMap<String, Value>,
    resume: Option<crate::resume::ResumeStamp>,
    integrity: nika_cap::Integrity,
    declassified: Vec<crate::task::DeclassifyEvidence>,
    approval: Option<crate::approval::ApprovalAttestation>,
) -> Finish {
    Finish {
        id,
        settle,
        named,
        resume,
        integrity,
        declassified,
        approval,
    }
}

/// Park a pending-recovery finish — `None` when parked (nothing settles
/// yet). `Some(finish)` settles normally: either the finish untouched
/// (not a pending recovery), or its immediate failure when an awaited
/// root is NOT a declared task (such a root can never reach a terminal
/// state — the recovery fails exactly as if nothing had parked · spec 05).
/// A recovery evaluated again on resume parks the same way
/// ([`replayed::try_park`]).
fn try_park(
    finish: Finish,
    scope: &ResolveScope<'_>,
    parked: &mut ParkedRecoveries,
) -> Option<Finish> {
    let finish = replayed::try_park(finish, scope, parked)?;
    let Finish {
        id,
        settle: settled_as,
        named,
        resume,
        integrity,
        declassified,
        approval,
    } = finish;
    let mut ran = match settled_as {
        SettleAs::Ran(ran) => ran,
        other => {
            let done = finish_with(id, other, named, resume, integrity, declassified, approval);
            return Some(done);
        }
    };
    let pending = match ran.result {
        RunResult::PendingRecovery(pending) => pending,
        other => {
            ran.result = other;
            let settle = SettleAs::Ran(ran);
            let done = finish_with(id, settle, named, resume, integrity, declassified, approval);
            return Some(done);
        }
    };
    let RanTask {
        note,
        retries,
        agent_events,
        decisions,
        duration_ms,
        items,
        ..
    } = *ran;
    let declared = |t: &String| scope.wf.tasks.iter().any(|s| s.value.id.value == *t);
    if let Some(task_index) =
        task_index(scope.wf, &id).filter(|_| pending.awaiting.iter().all(declared))
    {
        let origin = Origin::Live {
            note,
            retries,
            agent_events,
            duration_ms,
            items,
            decisions,
            declassified,
            pending,
        };
        let park = Parked {
            task_index,
            resume,
            origin,
        };
        parked.entries.insert(id, park);
        return None;
    }
    // An awaited root that is NOT a declared task can never reach a terminal
    // state — the recovery fails NOW, as if nothing had parked (spec 05).
    let PendingRecovery {
        failed,
        render_error,
        ..
    } = *pending;
    let ran = RanTask {
        note,
        retries,
        agent_events,
        decisions,
        cleanup_declassified: Vec::new(),
        // F-P6 · its evidence and the usage receipt ride back out.
        evidence: failed.evidence,
        duration_ms,
        began_at_ns: None,
        items,
        usage: failed.usage,
        result: RunResult::Failed {
            error: render_error,
            cost_usd: failed.cost_usd,
            cost_unpriced: failed.cost_unpriced,
            access: failed.access,
            access_refused: failed.access_refused,
            child: failed.child,
        },
    };
    let settle = SettleAs::Ran(Box::new(ran));
    let done = finish_with(id, settle, named, resume, integrity, declassified, approval);
    Some(done)
}

/// Resolve + settle every park the spine's terminal truth covers, to a
/// fixpoint (a resolution settles a record into `live`, which can cover
/// another park — chains drain transitively). The truth is `prior ∪
/// live`: the wave-frozen prior records plus the settles so far, checked
/// clone-free; a resolution renders against `live` directly when `prior`
/// is empty (the workflow-end shape) and against a per-resolution merged
/// view otherwise (the rare path — the same clone-for-a-scope trade as
/// the cleanup overlay). Resolutions settle into `live` (the wave's one
/// write surface). Task-id order · bounded (each pass removes one entry).
// REASON: the settle surface + the park table — same shape as settle_or_park.
#[allow(clippy::too_many_arguments)]
fn drain_ready(
    scope: &ResolveScope<'_>,
    parked: &mut ParkedRecoveries,
    prior: &BTreeMap<String, TaskRecord>,
    live: &mut BTreeMap<String, TaskRecord>,
    ok: &mut bool,
    cache_hits: &mut Vec<String>,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) {
    loop {
        let ready = parked
            .entries
            .iter()
            .find(|(_, p)| {
                p.awaiting()
                    .iter()
                    .all(|t| prior.contains_key(t) || live.contains_key(t))
            })
            .map(|(id, _)| id.clone());
        let Some(id) = ready else { return };
        let Some(park) = parked.entries.remove(&id) else {
            return;
        };
        let finish = if prior.is_empty() {
            resolve_parked(id, park, scope, live)
        } else {
            let mut view = prior.clone();
            view.extend(live.iter().map(|(k, v)| (k.clone(), v.clone())));
            resolve_parked(id, park, scope, &view)
        };
        crate::settle::settle(finish, scope.bags, live, ok, cache_hits, stamper, sink);
    }
}

/// The workflow-end pass (spec 05 §recover step 3 tail): the forced
/// rounds ([`force_rounds`]) until no park is left.
// REASON: the settle surface + the park table — same shape as settle_or_park.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_at_end(
    scope: &ResolveScope<'_>,
    parked: &mut ParkedRecoveries,
    records: &mut BTreeMap<String, TaskRecord>,
    ok: &mut bool,
    cache_hits: &mut Vec<String>,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) {
    let left = |parked: &ParkedRecoveries, _: &RawWorkflow| !parked.entries.is_empty();
    force_rounds(
        scope,
        parked,
        (records, ok, cache_hits),
        stamper,
        sink,
        left,
    );
}

/// The budget or operator boundary: drain what ran, then force EVERY park
/// at once ([`force_resolve`]) — the tasks that did not run never will —
/// so no parked task is left frameless before the abort cancels the rest.
// REASON: the settle surface + the park table — same shape as settle_or_park.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_at_abort(
    scope: &ResolveScope<'_>,
    parked: &mut ParkedRecoveries,
    records: &mut BTreeMap<String, TaskRecord>,
    ok: &mut bool,
    cache_hits: &mut Vec<String>,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) {
    // Post-merge, the run-wide records ARE the whole truth (prior empty).
    let no_prior = BTreeMap::new();
    drain_ready(
        scope, parked, &no_prior, records, ok, cache_hits, stamper, sink,
    );
    let ids: Vec<String> = parked.entries.keys().cloned().collect();
    force_resolve(
        scope,
        parked,
        &ids,
        (records, ok, cache_hits),
        stamper,
        sink,
    );
}

/// A stall (after the last wave, every held task waits on a park): the
/// forced rounds ([`force_rounds`]) until a held task can run again. Runs
/// only on a pass (a run with a hold).
// REASON: the settle surface + the park table — same shape as settle_or_park.
#[allow(clippy::too_many_arguments)]
pub(crate) fn break_stall(
    scope: &ResolveScope<'_>,
    parked: &mut ParkedRecoveries,
    records: &mut BTreeMap<String, TaskRecord>,
    ok: &mut bool,
    cache_hits: &mut Vec<String>,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) {
    force_rounds(
        scope,
        parked,
        (records, ok, cache_hits),
        stamper,
        sink,
        ParkedRecoveries::stalled,
    );
}

/// The one rule of the stall and of the end of a run: drain what the
/// records cover, and while `blocked` holds, force the fewest parks of
/// every sink loop together ([`ParkedRecoveries::sink_parks`] ·
/// [`force_resolve`]), then drain again. A loop that awaits a task outside
/// it waits until that task settled, and a park on no loop is never
/// forced: it drains with its target's real record, hold or no hold.
/// Each round forces at least one park, so the loop ends. The run-wide
/// records are the whole truth here (merged after the wave · prior
/// empty), and the rounds read nothing else: task-id order within a
/// round, whatever the wave-parallelism cap.
fn force_rounds(
    scope: &ResolveScope<'_>,
    parked: &mut ParkedRecoveries,
    (records, ok, cache_hits): (
        &mut BTreeMap<String, TaskRecord>,
        &mut bool,
        &mut Vec<String>,
    ),
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
    blocked: fn(&ParkedRecoveries, &RawWorkflow) -> bool,
) {
    let no_prior = BTreeMap::new();
    loop {
        drain_ready(
            scope, parked, &no_prior, records, ok, cache_hits, stamper, sink,
        );
        if !blocked(parked, scope.wf) {
            return;
        }
        let ids = parked.sink_parks(scope.wf);
        force_resolve(
            scope,
            parked,
            &ids,
            (records, ok, cache_hits),
            stamper,
            sink,
        );
    }
}

/// Resolve the parks `ids` against a FROZEN view where EVERY task still
/// parked reads as its PRE-recovery FAILED record (recovery never rewrites
/// the referent's history; the members of a loop see one another's
/// failure, whatever they themselves resolve to · a sink loop awaits no
/// other pending park, so only at the abort boundary does a forced park
/// read one outside its loop), then settle them in that order (task-id
/// order).
fn force_resolve(
    scope: &ResolveScope<'_>,
    parked: &mut ParkedRecoveries,
    ids: &[String],
    (records, ok, cache_hits): (
        &mut BTreeMap<String, TaskRecord>,
        &mut bool,
        &mut Vec<String>,
    ),
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) {
    if ids.is_empty() {
        return;
    }
    let mut view = records.clone();
    for (id, park) in &parked.entries {
        view.insert(
            id.clone(),
            failed_view_record(park.failure(), park.attempts()),
        );
    }
    let mut resolved = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(park) = parked.entries.remove(id) {
            resolved.push(resolve_parked(id.clone(), park, scope, &view));
        }
    }
    for finish in resolved {
        crate::settle::settle(finish, scope.bags, records, ok, cache_hits, stamper, sink);
    }
}

/// A still-parked task as the workflow-end view reads it: its
/// pre-recovery failure (status + the original typed error + the
/// outcome axis — a recover template may read `tasks.<parked>.cause`,
/// so the view triages exactly like a live settle · spec 13).
fn failed_view_record(error: &TaskErrorRecord, attempts: u32) -> TaskRecord {
    let mut record = TaskRecord::unran(
        TaskStatus::Failure,
        crate::record::failure_cause(error, attempts),
    );
    record.attempts = Some(attempts);
    record.error = Some(error.clone());
    record
}

/// Resolve one park against `view`: re-render the recover template —
/// success takes the normal recovered path (`recovered_from` marks the
/// original code · the failed attempts' spend rides), a render error
/// takes the normal recovery-failed path. `output:` bindings re-evaluate
/// over the FINAL value (the recovery substitutes the raw output BEFORE
/// binding extraction · spec 05), and the ADR-099 resume stamp passes
/// the same secret-leak filter the live pipeline applies. A recovery
/// evaluated again on resume resolves the same way ([`replayed::resolve`]).
fn resolve_parked(
    id: String,
    park: Parked,
    scope: &ResolveScope<'_>,
    view: &BTreeMap<String, TaskRecord>,
) -> Finish {
    let Parked {
        task_index,
        resume,
        origin,
    } = park;
    let (note, retries, agent_events, duration_ms, items, decisions, declassified, pending) =
        match origin {
            Origin::Live {
                note,
                retries,
                agent_events,
                duration_ms,
                items,
                decisions,
                declassified,
                pending,
            } => (
                note,
                retries,
                agent_events,
                duration_ms,
                items,
                decisions,
                declassified,
                pending,
            ),
            Origin::Replayed(recorded) => {
                return replayed::resolve((id, task_index), *recorded, resume, scope, view);
            }
        };
    let PendingRecovery {
        mut failed,
        render_error,
        awaiting: _,
        with_ns,
    } = *pending;
    let (evidence, usage) = (failed.evidence.take(), failed.usage.take());
    let result = parked_result(scope, view, (task_index, &with_ns), failed, render_error);
    let mut settled_as = SettleAs::Ran(Box::new(RanTask {
        note,
        retries,
        agent_events,
        decisions,
        cleanup_declassified: Vec::new(),
        // F-P6 · the parked failure's evidence rides back out.
        evidence,
        duration_ms,
        began_at_ns: None,
        items,
        // the receipt of what the parked attempts burned.
        usage,
        result,
    }));
    let named = match scope.wf.tasks.get(task_index) {
        Some(task) => bind_outputs(&task.value, &mut settled_as, scope.jq_clock),
        None => BTreeMap::new(),
    };
    let resume = crate::task::filter_leaky_resume(resume, &settled_as, scope.resume_ctx);
    let integrity = parked_integrity(scope, task_index, view);
    finish_with(
        id,
        settled_as,
        named,
        resume,
        integrity,
        declassified,
        // A recovered prompt's answer came from the recovery, never the
        // prompter — there is no approval decision to attest (NEP-0013).
        None,
    )
}

/// The result a park settles with: its `recover:` rendered against `view`
/// with the task's rendered `with:` (the recovered path: `recovered_from`
/// marks the original error, the failed attempts' spend rides), or the
/// failure of that render. Split out of [`resolve_parked`] for the 100-line
/// fn ratchet; the parked failure's evidence and usage stay with the caller.
fn parked_result(
    scope: &ResolveScope<'_>,
    view: &BTreeMap<String, TaskRecord>,
    (task_index, with_ns): (usize, &BTreeMap<String, Value>),
    failed: FailedOutcome,
    render_error: TaskErrorRecord,
) -> RunResult {
    let FailedOutcome {
        operator_cancelled: _,
        record,
        cost_usd,
        cost_unpriced,
        evidence: _,
        access,
        usage: _,
        access_refused,
        child,
    } = failed;
    match recover_template(scope.wf, task_index) {
        Some(template) => {
            let render_scope = parked_render_scope(scope, view, with_ns);
            match expr::render_json(template, &render_scope) {
                Ok(value) => {
                    let tasks = &scope.wf.tasks;
                    let identity = crate::resume::recover_identity(template, &render_scope, tasks);
                    RunResult::recovered(value, record, (cost_usd, cost_unpriced), child, identity)
                }
                Err(err) => RunResult::Failed {
                    error: runtime_error_record(&RuntimeError::from(err)),
                    cost_usd,
                    cost_unpriced,
                    access,
                    access_refused,
                    child,
                },
            }
        }
        // Total-function backstop (a park is only ever built FROM the
        // recover arm): no template ⇒ the classification-time failure.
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

/// The F-O1 label over the FINAL view (the recover template's own reads
/// propagate — the recovered output embeds what it saw). Split out of
/// [`resolve_parked`] for the 100-line fn ratchet · semantics unchanged.
fn parked_integrity(
    scope: &ResolveScope<'_>,
    task_index: usize,
    view: &BTreeMap<String, TaskRecord>,
) -> nika_cap::Integrity {
    scope
        .wf
        .tasks
        .get(task_index)
        .map_or_else(nika_cap::Integrity::trusted, |task| {
            let groups = crate::task::folded_groups(&task.value, &scope.wf.tasks);
            crate::integrity::task_integrity(&task.value, view, &groups)
        })
}

/// The declared recover template of `wf.tasks[index]`, when it is one.
fn recover_template(wf: &RawWorkflow, index: usize) -> Option<&Value> {
    let on_error = wf.tasks.get(index)?.value.on_error.as_ref()?;
    match &on_error.value.action {
        OnErrorAction::Recover(v) => Some(&v.value),
        _ => None,
    }
}

/// The index of `id` in the workflow's task list.
fn task_index(wf: &RawWorkflow, id: &str) -> Option<usize> {
    wf.tasks.iter().position(|t| t.value.id.value == id)
}

mod hold;
mod pause;
mod replayed;

#[cfg(test)]
mod tests;

/// Rendering a parked recovery has value authorities but no effect authority.
fn parked_render_scope<'a>(
    scope: &'a ResolveScope<'_>,
    view: &'a BTreeMap<String, TaskRecord>,
    with_ns: &'a BTreeMap<String, Value>,
) -> Scope<'a> {
    (scope.bags.scope(view)).with_task_context(Some(with_ns), None, None, None)
}
