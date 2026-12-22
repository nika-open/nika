// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a resumed trace settles on its own, read before a gate is judged: a
//! task finished once is never run again because of a gate, so a decision is
//! judged, and a question asked, over what is left alone. Nothing here starts
//! a task: each one goes through the stages the pipeline runs before an
//! action ([`boundary`], then the skip verdict), over the records
//! known so far, and nothing it settles reaches the run or its trace.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use nika_event::settlement::SettlementError;
use nika_kernel::ai::provider::{ProviderInferDyn, ProviderMeta};
use nika_kernel::ai::tool_defs::ToolDefinitionProviderDyn;
use nika_kernel::clock::ClockDyn;
use nika_kernel::http::HttpPostDyn;
use nika_kernel::process::ShellRunDyn;
use nika_kernel::tool_executor::ToolExecuteDyn;
use nika_schema::raw::{RawAction, RawInvokeTarget, RawTask, RawWorkflow};
use nika_schema::types::AfterPredicate;
use serde_json::Value;

use super::{Finish, SettleAs, finish, folded_groups, gate_finish, success_output, when_finish};
use super::{TaskErrorRecord, with_error_finish};
use super::{approval_refusal_finish, null_bindings, render_boundary_with, secret_route, unkept};
use crate::Runtime;
use crate::approval::{Decided, Leg, is_prompt_task};
use crate::bags::ValueBags;
use crate::record::{TaskRecord, TaskStatus};
use crate::resume::{PriorSuccess, ResumeContext, ResumePlan, ResumeStamp};
use crate::stamp::{DeterministicStamper, VecSink};

/// The code of a run that stops before a finished effect it cannot serve, the one a resume
/// refused for the same reason before any task carries (`nika explain` teaches it).
const EFFECT_NOT_SERVED: &str = "resume_effect_not_served";

/// The records a leg holds, with those its journal settles on its own.
pub(super) struct Replay<'a> {
    records: Cow<'a, BTreeMap<String, TaskRecord>>,
    /// The tasks the journal finishes: served, or recovered and evaluated
    /// again. None runs its action again.
    done: BTreeSet<String>,
    /// The folder the run's relative paths start from.
    root: std::path::PathBuf,
}

impl Replay<'_> {
    /// What a gate is judged and asked over.
    pub(super) fn leg<'l>(
        &'l self,
        wf: &'l RawWorkflow,
        frozen: &'l BTreeMap<String, TaskRecord>,
        bags: ValueBags<'l>,
        ctx: &'l ResumeContext,
    ) -> Leg<'l> {
        Leg {
            wf,
            frozen,
            known: &self.records,
            done: &self.done,
            inputs: bags.inputs,
            consts: bags.consts,
            ctx,
            root: &self.root,
        }
    }
}

/// The stages a task goes through before its action: its rendered `with:`
/// and its integrity label, or how it settled without starting. One that
/// `plan` finishes on its record alone settles right after its gate.
pub(super) fn boundary(
    (task, wf): (&RawTask, &RawWorkflow),
    records: &BTreeMap<String, TaskRecord>,
    bags: ValueBags<'_>,
    resume_ctx: &ResumeContext,
    (plan, jq_clock): (&ResumePlan, nika_cap::JqClock),
) -> Result<(BTreeMap<String, Value>, nika_cap::Integrity), Box<Finish>> {
    let id = task.id.value.clone();
    // ── GATE-v2 (spec 03 §gate algebra) — structural per-edge
    //    admission over the derived edges · cannot error ──────────
    if let Some(finish) = gate_finish(task, id.clone(), records).or_else(|| {
        // ADR-099 §7 · a finished task the resumed journal settles on its record alone.
        unkept::recorded_finish((task, wf), plan, records, resume_ctx, jq_clock)
    }) {
        return Err(Box::new(finish));
    }
    // NIKA-SEC-006 · a secret in a route (`model:`, `cwd:`, `images.save:`, a
    // media builtin's `args.model`) refuses it before any render.
    if let Some(finish) = secret_route::refused_finish(&id, task, resume_ctx.secret_routes()) {
        return Err(Box::new(finish));
    }

    // ── The boundary (spec 03 §dispatch pipeline) — `with:`
    //    materializes, then `when:` judges over LOCAL names.
    //    Boundary errors settle failure OUTSIDE on_error scope
    //    (the armor covers the verb, not the boundary). ───────────
    let boundary_with = match render_boundary_with(task, &wf.tasks, records, bags) {
        Ok(ns) => ns,
        Err(err) => return Err(Box::new(with_error_finish(id, task, &err))),
    };
    if let Some(finish) = when_finish(task, id, &boundary_with, bags) {
        return Err(Box::new(finish));
    }

    // F-O1 · the coarse integrity label — computed from the task AS
    // AUTHORED (an `--answer` binding below is the operator's act,
    // never an ingress) over the wave-frozen records. Carried on the
    // Finish; the settle spine stamps it.
    let folds = folded_groups(task, &wf.tasks);
    let integrity = crate::integrity::task_integrity(task, records, &folds);
    Ok((boundary_with, integrity))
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
    /// The decision the resumed trace holds for the gate `task`. A recovered
    /// gate holds none: its value came from the recovery, not from an answer.
    pub(super) fn decision_of(&self, task: &RawTask) -> Option<&PriorSuccess> {
        let prior = self.resume_plan.get(&task.id.value)?;
        (is_prompt_task(task) && prior.recovery.is_none()).then_some(prior)
    }

    /// The finish of a gate the journal decided. `None` = it asks again.
    pub(super) fn decided_finish(
        &self,
        (task, wf): (&RawTask, &RawWorkflow),
        prior: &PriorSuccess,
        (records, bags): (&BTreeMap<String, TaskRecord>, ValueBags<'_>),
        ctx: (&ResumeContext, nika_cap::JqClock),
    ) -> Option<Finish> {
        let replay = self.replay(wf, records, bags, ctx);
        match self.judge_decided(task, prior, replay.leg(wf, records, bags, ctx.0)) {
            Decided::Stands => Some(finish::served_gate(task, prior, ctx.1)),
            Decided::AskAgain => None,
            Decided::Refused(refusal) => {
                let id = task.id.value.clone();
                Some(approval_refusal_finish(id, task, *refusal))
            }
        }
    }

    /// The hashes `id` was journaled with, when it finished behind a gate this
    /// leg decides again.
    pub(super) fn done_stamp(&self, id: &str) -> Option<ResumeStamp> {
        let prior = (self.resume_plan.get(id)).filter(|_| self.approvals.is_done(id))?;
        let core = (prior.recovery.as_ref()).and_then(|mark| mark.def_hash_core.clone());
        let (def_hash, input_hash) = (prior.def_hash.clone(), prior.input_hash.clone());
        Some(ResumeStamp::new(def_hash, input_hash, core))
    }

    /// `records`, and every task the journal settles over them, each gate it
    /// decided being served as it was.
    pub(super) fn replay<'a>(
        &self,
        wf: &RawWorkflow,
        records: &'a BTreeMap<String, TaskRecord>,
        bags: ValueBags<'_>,
        ctx: (&ResumeContext, nika_cap::JqClock),
    ) -> Replay<'a> {
        let mut replay = Replay {
            records: Cow::Borrowed(records),
            done: BTreeSet::new(),
            root: self.jail_root().0,
        };
        if self.resume_plan.is_empty() {
            return replay;
        }
        let (mut left, mut settled) = (BTreeSet::new(), true);
        while std::mem::take(&mut settled) {
            for task in wf.tasks.iter().map(|task| &task.value) {
                let id = task.id.value.as_str();
                // One whose value the journal did not keep is done on its record alone, whatever
                // became of the records of the tasks it waited for.
                let alone = (self.resume_plan.get(id)).is_some_and(|prior| !prior.value_kept);
                if replay.records.contains_key(id)
                    || left.contains(id)
                    || !awaited(task, wf).is_some_and(|all| {
                        alone || (all.iter()).all(|before| replay.records.contains_key(before))
                    })
                {
                    continue;
                }
                let finish = if alone {
                    let plan = &self.resume_plan;
                    unkept::recorded_finish((task, wf), plan, &replay.records, ctx.0, ctx.1)
                } else {
                    self.replayed((task, wf), &replay.records, bags, ctx)
                };
                let Some(finish) = finish else {
                    left.insert(id);
                    continue;
                };
                if success_output(&finish.settle).is_some() || awaits(&finish) {
                    replay.done.insert(id.to_owned());
                }
                // It is evaluated again once what it reads settled, on this leg.
                if awaits(&finish) {
                    left.insert(id);
                    continue;
                }
                settled = true;
                let (mut ok, mut hits) = (true, Vec::new());
                let (mut stamper, mut sink) = (DeterministicStamper::new(), VecSink::new());
                let known = replay.records.to_mut();
                let pens = (&mut stamper, &mut sink);
                crate::settle::settle(finish, bags, known, &mut ok, &mut hits, pens.0, pens.1);
            }
        }
        replay
    }

    /// `pause` with its ticket naming what the answer releases once the whole
    /// `wave` settled: what settled beside the gate is covered too.
    pub(crate) fn pause_released(
        &self,
        pause: crate::WorkflowPause,
        (frozen, wave): (&BTreeMap<String, TaskRecord>, &BTreeMap<String, TaskRecord>),
        scope: &crate::recover::ResolveScope<'_>,
    ) -> crate::WorkflowPause {
        let settled = (wave.iter().chain(frozen))
            .map(|(id, record)| (id.clone(), record.clone()))
            .collect();
        let ctx = (scope.resume_ctx, scope.jq_clock);
        let replay = self.replay(scope.wf, &settled, scope.bags, ctx);
        let leg = replay.leg(scope.wf, frozen, scope.bags, scope.resume_ctx);
        self.released_at_pause(pause, leg)
    }

    /// The refusal of the first of `members` that the resumed trace finished, that acts outside
    /// the engine, and that this run cannot match with its record ([`Self::unmatched`]). Running
    /// it would repeat its effect, so the leg stops before it: its finish, and the run's own error
    /// in the words of a resume refused before any task. `hits` are the tasks served on this leg.
    pub(crate) fn unserved_effect(
        &self,
        members: &[usize],
        scope: &crate::recover::ResolveScope<'_>,
        records: &BTreeMap<String, TaskRecord>,
        hits: &[String],
    ) -> Option<(Finish, SettlementError)> {
        let (wf, clock) = (scope.wf, (scope.resume_ctx, scope.jq_clock));
        let (task, why) = (members.iter())
            .filter_map(|at| wf.tasks.get(*at))
            .find_map(|task| {
                let why = self.unmatched(&task.value, scope, (records, hits))?;
                let served = self.replayed((&task.value, wf), records, scope.bags, clock);
                served.is_none().then_some((&task.value, why))
            })?;
        let id = task.id.value.clone();
        let message = format!(
            "task `{id}` finished and its result cannot be served: {why} · the resume does not do \
             finished work again for that · to do it again all the same: --from {id} (it runs \
             again, with every task after it) · or a new run, without --resume"
        );
        let refusal = SettlementError::new(EFFECT_NOT_SERVED, message, None);
        let once = "it finished in the run this one resumes, and does not run a second time";
        let finish = Finish {
            id,
            settle: SettleAs::FailedBeforeStart {
                stage: "resume",
                error: TaskErrorRecord::new(EFFECT_NOT_SERVED, once, false),
            },
            named: null_bindings(task),
            resume: None,
            // Never started: no content flowed.
            integrity: nika_cap::Integrity::trusted(),
            declassified: Vec::new(),
            approval: None,
        };
        Some((finish, refusal))
    }

    /// Why this run cannot match a finished effect with its record, where nothing the person did
    /// explains it. A secret it knows only now is in what `task` receives, so it has no key; or
    /// `task` is the one that finished, and what it receives changed because a task it reads ran
    /// again ([`Self::moved`]). `None` for a task the person edited or gave another input, for one
    /// `--from` names, which is not in the plan, for one given an `--answer`, for the cleanup of a
    /// task that ran on this leg, which has something new to clean, and for a write that only
    /// receives something else ([`replaces_its_file`]).
    fn unmatched(
        &self,
        task: &RawTask,
        scope: &crate::recover::ResolveScope<'_>,
        (records, hits): (&BTreeMap<String, TaskRecord>, &[String]),
    ) -> Option<String> {
        let id = &task.id.value;
        let prior = (self.resume_plan.get(id)).filter(|prior| prior.acts && prior.value_kept)?;
        let cleaned = |target: &String| !hits.contains(target) && records.contains_key(target);
        if self.prompt_answers.contains_key(id) || cleans(task).any(cleaned) {
            return None;
        }
        let (bags, ctx) = (scope.bags, scope.resume_ctx);
        let Some(now) = crate::resume::stamp(task, records, bags.inputs, bags.consts, ctx) else {
            return Some(
                "this run cannot match it with its record, as when what it receives holds a \
                 secret the run knows only now"
                    .to_owned(),
            );
        };
        let same = now.def_hash == prior.def_hash && now.input_hash != prior.input_hash;
        if !same || replaces_its_file(task) {
            return None;
        }
        let moved = self.moved(task, scope, (records, hits), &mut BTreeSet::new())?;
        Some(match records.get(&moved)?.status {
            TaskStatus::Skipped | TaskStatus::Cancelled => {
                format!("what it receives has changed, since task `{moved}` did not run this time")
            }
            _ => format!(
                "what it receives has changed, since this resume ran task `{moved}` instead of \
                 serving it"
            ),
        })
    }

    /// The first task `task` reads that this leg did not serve and that the person did not change:
    /// its result was lost or withheld, or it follows such a task. A task the person edited, one
    /// that only received another `--var`, and a question they answered are their own doing.
    /// `seen` holds the tasks already judged, so each is judged once.
    fn moved(
        &self,
        task: &RawTask,
        scope: &crate::recover::ResolveScope<'_>,
        (records, hits): (&BTreeMap<String, TaskRecord>, &[String]),
        seen: &mut BTreeSet<String>,
    ) -> Option<String> {
        let (wf, bags, ctx) = (scope.wf, scope.bags, scope.resume_ctx);
        reads(task, wf).into_iter().find(|read| {
            if hits.contains(read) || !records.contains_key(read) || !seen.insert(read.clone()) {
                return false;
            }
            let declared = wf.tasks.iter().find(|task| task.value.id.value == *read);
            let Some(before) = declared.map(|task| &task.value) else {
                return false;
            };
            if is_prompt_task(before) {
                return false;
            }
            let now = crate::resume::stamp(before, records, bags.inputs, bags.consts, ctx);
            match (self.resume_plan.get(read), now) {
                (Some(prior), Some(now)) if now.def_hash != prior.def_hash => false,
                (Some(prior), Some(now)) if now.input_hash != prior.input_hash => {
                    self.moved(before, scope, (records, hits), seen).is_some()
                }
                _ => true,
            }
        })
    }

    /// How the journal settles `task` over `records`; `None` = it is left.
    fn replayed(
        &self,
        (task, wf): (&RawTask, &RawWorkflow),
        records: &BTreeMap<String, TaskRecord>,
        bags: ValueBags<'_>,
        (resume_ctx, jq_clock): (&ResumeContext, nika_cap::JqClock),
    ) -> Option<Finish> {
        let id = &task.id.value;
        let plan = (&self.resume_plan, jq_clock);
        let (with, integrity) = match boundary((task, wf), records, bags, resume_ctx, plan) {
            Ok(boundary) => boundary,
            Err(finish) => return Some(*finish),
        };
        // The gate asked about, and any other, which is judged at its own turn.
        if let Some(prior) = self.decision_of(task) {
            return Some(finish::served_gate(task, prior, jq_clock));
        }
        let reads = (records, bags, &with);
        self.resume_skip_finish((task, wf), id, reads, resume_ctx, &integrity, jq_clock)
            .1
    }
}

/// Whether the finish of a recovered task waits for tasks not settled yet.
fn awaits(finish: &Finish) -> bool {
    matches!(&finish.settle, SettleAs::Reevaluated(again) if again.awaits.is_some())
}

/// Whether `task` is a `nika:write` that replaces the file it writes. Run again with another
/// content, it leaves the new one in the place of the old one: nothing adds up, nothing leaves
/// the machine. An `overwrite:` that is not plainly true is not read as one.
fn replaces_its_file(task: &RawTask) -> bool {
    let RawAction::Invoke(invoke) = &task.action else {
        return false;
    };
    let overwrite = (invoke.args.as_ref()).and_then(|args| args.value.get("overwrite"));
    matches!(&invoke.target, RawInvokeTarget::Tool(tool) if tool.value == "nika:write")
        && overwrite.is_none_or(|overwrite| *overwrite == Value::Bool(true))
}

/// The tasks `task` waits for before it starts, the members of a group it
/// folds included. `None` for the cleanup of a task, which no edge starts.
fn awaited(task: &RawTask, wf: &RawWorkflow) -> Option<BTreeSet<String>> {
    (cleans(task).next().is_none()).then(|| reads(task, wf))
}

/// The tasks `task` cleans up after.
fn cleans(task: &RawTask) -> impl Iterator<Item = &String> {
    (task.after.iter())
        .filter(|(_, predicate)| matches!(predicate.value, AfterPredicate::Unwind))
        .map(|(target, _)| &target.value)
}

/// Every task an edge of `task` names, the members of a group it folds included.
fn reads(task: &RawTask, wf: &RawWorkflow) -> BTreeSet<String> {
    let folded = folded_groups(task, &wf.tasks).into_values().flatten();
    let edges = nika_check::analyzer::edges::producer_ids(task).into_iter();
    edges.chain(folded).collect()
}
