// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a resume does with a finished task the journal cannot serve: a value past what a resume
//! holds, a value missing or altered beside the journal, a masked secret, withheld bytes, no
//! resume key (ADR-099 §7). In this order:
//!
//! 1. Nothing left to run reads its value: the task is done. It never starts again. A task that
//!    only reads or computes and returned bytes is the exception: it runs again, so that what it
//!    read is compared with what it reads now (ADR-099 §6).
//! 2. Something left reads it, and running the task again repeats nothing outside the engine, or
//!    the task is an `exec:` whose output holds a secret: it runs again.
//! 3. Otherwise the resume stops before any task starts.
//!
//! The person's own `--from` runs any of them again.

use std::collections::{BTreeMap, BTreeSet};

use nika_check::analyzer::edges::{
    EdgeKind, derive_edges, derive_recovery_reads, group_members, group_refs_in_value,
    role_of_field, task_refs_in_value,
};
use nika_event::{Event, EventKind};
use nika_runtime::resume::{PriorSuccess, fields, withholds_bytes};
use nika_schema::raw::{RawAction, RawTask, RawWorkflow};
use nika_schema::types::AfterPredicate;
use serde_json::Value;

use super::{RefusedWhy, ResumeNotice, ResumePlan, ResumeRefusal};
use crate::attempt::repeats_an_effect;
use crate::resume::{PlanFold, Unserved, forced_by};
use crate::spill::held::{HeldValues, returned};

/// How many tasks one line names, and how many a refusal tries as the task `--from` would name.
const NAMED: usize = 16;

/// What a journal shows in the place of a secret.
const MASK: &str = "***";

/// Say in `plan` which finished tasks of `workflow` act outside the engine: the run judges each
/// at its turn, when what it receives is not what its record was made with.
pub(super) fn mark_effects(workflow: &RawWorkflow, events: &[Event], plan: &mut ResumePlan) {
    for task in &workflow.tasks {
        if let Some(prior) = plan.get_mut(&task.value.id.value) {
            prior.acts = repeats_an_effect(&task.value, events);
        }
    }
}

/// What becomes of the finished tasks the journal cannot serve.
#[derive(Default)]
pub(super) struct Judged {
    /// Done, their value not kept, with the mark each one settles on.
    pub(super) done: Vec<(String, PriorSuccess)>,
    /// `exec:` tasks that run again: their output holds a secret.
    pub(super) secret: Vec<String>,
    /// How many others run again for want of bytes the journal keeps by length and digest.
    pub(super) withheld: usize,
    /// How many others run again.
    pub(super) keyless: usize,
}

/// A finished task the journal cannot serve.
struct Lost<'a> {
    why: &'a Unserved,
    /// The last record of the task: what says it finished, unless it says that it failed. `None`
    /// for one a resumed leg only named: its record did not come back.
    record: Option<&'a Event>,
}

/// The tasks of one workflow as a resume judges them, by index.
struct Tasks<'a> {
    workflow: &'a RawWorkflow,
    lost: BTreeMap<usize, Lost<'a>>,
    /// The tasks each one reads a value of.
    reads: Vec<Vec<usize>>,
    /// The cleanups that run when each one does.
    cleanups: Vec<Vec<usize>>,
}

/// Judge the finished tasks `fold` cannot serve, those `--from` runs again in `forced`.
///
/// # Errors
/// [`ResumeRefusal::Unserved`]: running one of them again would repeat what it did, and a task
/// left to run reads its value.
pub(super) fn judge(
    workflow: &RawWorkflow,
    events: &[Event],
    fold: &PlanFold,
    forced: &BTreeSet<String>,
    kept: &mut HeldValues,
) -> Result<Judged, ResumeRefusal> {
    let tasks = Tasks::of(workflow, events, fold);
    let mut judged = Judged::default();
    if tasks.lost.is_empty() {
        return Ok(judged);
    }
    let mut left = vec![false; workflow.tasks.len()];
    let (mut queue, mut read) = tasks.left_to_run(fold, forced, events);
    let (mut refused, mut again) = (BTreeSet::new(), BTreeSet::new());
    loop {
        // Before any value is judged: what runs anyway, as `--from` asks, refuses nothing.
        while let Some(task) = queue.pop() {
            if !std::mem::replace(&mut left[task], true) {
                read.extend(&tasks.reads[task]);
                queue.extend(&tasks.cleanups[task]);
            }
        }
        if read.is_empty() {
            break;
        }
        for of in std::mem::take(&mut read) {
            let Some(lost) = tasks.lost.get(&of).filter(|_| !left[of]) else {
                continue;
            };
            match tasks.runs_again(of, lost, events, kept) {
                Some(secret) => {
                    if secret {
                        again.insert(of);
                    }
                    queue.push(of);
                }
                None => {
                    refused.insert(of);
                }
            }
        }
    }
    if !refused.is_empty() {
        return Err(tasks.refusal(&refused, events, fold));
    }
    for (&at, lost) in &tasks.lost {
        let task = tasks.id(at).to_owned();
        if !left[at] {
            judged.done.push((task, lost.settled()));
        } else if again.contains(&at) {
            judged.secret.push(task);
        } else if *lost.why == Unserved::Withheld {
            judged.withheld += 1;
        } else {
            judged.keyless += 1;
        }
    }
    Ok(judged)
}

impl Judged {
    /// Say what runs again and what does not. `nothing_kept`: the journal has nothing for any task.
    pub(super) fn say(&self, nothing_kept: bool, notice: &mut dyn FnMut(ResumeNotice)) {
        if self.withheld > 0 {
            let count = self.withheld;
            notice(ResumeNotice::BytesWithheld { count });
        }
        if nothing_kept && self.withheld == 0 {
            notice(ResumeNotice::NoKeys);
        } else if self.keyless > 0 {
            let count = self.keyless;
            notice(ResumeNotice::Keyless { count });
        }
        let several = |tasks: usize, one, more| if tasks == 1 { one } else { more };
        if !self.secret.is_empty() {
            let runs = several(self.secret.len(), "runs again: its", "run again: their");
            let tasks = named(self.secret.iter().map(String::as_str));
            let note = format!("{tasks} {runs} output holds a secret and is not kept");
            notice(ResumeNotice::SecretRunsAgain { note });
        }
        if !self.done.is_empty() {
            let is = several(self.done.len(), "is done and does", "are done and do");
            let its = several(self.done.len(), "its value was", "their values were");
            let it = several(self.done.len(), "it", "them");
            let tasks = named(self.done.iter().map(|(task, _)| task.as_str()));
            let note = format!(
                "{tasks} {is} not run again: {its} not kept, and nothing left to run reads {it} \
                 (--from <task> runs one again, with every task after it)"
            );
            notice(ResumeNotice::DoneWithoutItsValue { note });
        }
    }
}

impl<'a> Tasks<'a> {
    fn of(workflow: &'a RawWorkflow, events: &'a [Event], fold: &'a PlanFold) -> Self {
        let count = workflow.tasks.len();
        let mut tasks = Self {
            workflow,
            lost: BTreeMap::new(),
            reads: vec![Vec::new(); count],
            cleanups: vec![Vec::new(); count],
        };
        if fold.unserved.is_empty() {
            return tasks;
        }
        let ids: BTreeMap<String, usize> = (workflow.tasks.iter().enumerate())
            .map(|(at, task)| (task.value.id.value.clone(), at))
            .collect();
        for event in events {
            let settled = matches!(
                event.kind,
                EventKind::TaskCompleted | EventKind::TaskCacheHit | EventKind::TaskFailed
            );
            let Some(id) = event.str_field("task").filter(|_| settled) else {
                continue;
            };
            let why = (fold.unserved.get(id)).filter(|_| !fold.plan.contains_key(id));
            if let (Some(&at), Some(why)) = (ids.get(id), why) {
                let record = Some(event);
                tasks.lost.insert(at, Lost { why, record });
            }
        }
        for (id, why) in &fold.unserved {
            if let Some(&at) = ids.get(id).filter(|_| !fold.plan.contains_key(id)) {
                let record = None;
                (tasks.lost.entry(at)).or_insert(Lost { why, record });
            }
        }
        for edge in derive_edges(&workflow.tasks, &ids) {
            if edge.kind.carries_value() {
                tasks.reads[edge.to].push(edge.from);
            } else if edge.kind == EdgeKind::Control(AfterPredicate::Unwind) {
                tasks.cleanups[edge.from].push(edge.to);
            }
        }
        for read in derive_recovery_reads(&workflow.tasks, &ids) {
            tasks.reads[read.to].push(read.from);
        }
        tasks
    }

    fn task(&self, at: usize) -> &'a RawTask {
        &self.workflow.tasks[at].value
    }

    fn id(&self, at: usize) -> &'a str {
        &self.task(at).id.value
    }

    /// The tasks a resume of `fold` runs whatever the journal kept, and the tasks whose value is
    /// read besides. A cleanup has no record of its own: it runs with its task.
    fn left_to_run(
        &self,
        fold: &PlanFold,
        forced: &BTreeSet<String>,
        events: &[Event],
    ) -> (Vec<usize>, Vec<usize>) {
        let cleanups: BTreeSet<usize> = self.cleanups.iter().flatten().copied().collect();
        // A value the workflow returns is read once the last task settles.
        let (mut queue, mut read) = (Vec::new(), outputs_read(self.workflow));
        for at in 0..self.workflow.tasks.len() {
            let (id, prompt) = (self.id(at), is_prompt(self.task(at)));
            let (prior, lost) = (fold.plan.get(id), self.lost.get(&at));
            if forced.contains(id) || (lost.is_some() && prompt) {
                queue.push(at);
            } else if let Some(prior) = prior {
                // A decision is judged over what its gate shows, a recovery is evaluated again.
                if prompt || prior.recovery.is_some() {
                    read.extend(&self.reads[at]);
                }
            } else if let Some(lost) = lost {
                let bytes = *lost.why == Unserved::Withheld;
                if (lost.record).is_some_and(|record| record.kind == EventKind::TaskFailed) {
                    read.push(at);
                } else if bytes && !repeats_an_effect(self.task(at), events) {
                    queue.push(at);
                }
            } else if !cleanups.contains(&at) {
                queue.push(at);
            }
        }
        (queue, read)
    }

    /// Whether the finished task `at`, whose value is read, runs again, and whether it is an
    /// `exec:` whose output holds a secret. `None`: running it again would repeat what it did.
    fn runs_again(
        &self,
        at: usize,
        lost: &Lost<'_>,
        events: &[Event],
        kept: &mut HeldValues,
    ) -> Option<bool> {
        match lost.why {
            // A bound of the reader never makes a run do its work twice.
            Unserved::TooLarge(_) => None,
            _ if !repeats_an_effect(self.task(at), events) => Some(false),
            Unserved::NoKey => (matches!(self.task(at).action, RawAction::Exec(_))
                && (lost.record).is_some_and(|record| kept.shows(record, MASK)))
            .then_some(true),
            _ => None,
        }
    }

    fn refusal(
        &self,
        refused: &BTreeSet<usize>,
        events: &[Event],
        fold: &PlanFold,
    ) -> ResumeRefusal {
        let first = refused.first().copied().unwrap_or_default();
        let why = self.lost.get(&first).map(|lost| lost.why);
        let others = named(refused.iter().skip(1).map(|&at| self.id(at)));
        // What a task did that finished and acts outside the engine is done again with it.
        let repeated = |again: Option<&BTreeSet<String>>| {
            named((0..self.workflow.tasks.len()).filter_map(|at| {
                let id = self.id(at);
                let finished = fold.plan.contains_key(id) || self.lost.contains_key(&at);
                (finished
                    && again.is_none_or(|again| again.contains(id))
                    && repeats_an_effect(self.task(at), events))
                .then_some(id)
            }))
        };
        // The task whose `--from` runs again every one of them, when one does.
        let from = refused.iter().take(NAMED).find_map(|&at| {
            let again = forced_by(self.workflow, self.id(at)).ok()?;
            (refused.iter().all(|&at| again.contains(self.id(at)))).then_some((at, again))
        });
        ResumeRefusal::Unserved {
            why: match why {
                Some(Unserved::TooLarge(_)) => RefusedWhy::ValueTooLarge,
                _ => RefusedWhy::EffectNotServed,
            },
            message: format!(
                "nothing ran: task `{}` finished and its result cannot be served: {}",
                self.id(first),
                why.map_or_else(String::new, ToString::to_string)
            ),
            others: if others.is_empty() {
                others
            } else {
                format!(" · nor can those of {others}")
            },
            from_repeats: from
                .as_ref()
                .map_or_else(String::new, |(_, again)| repeated(Some(again))),
            from: from.map(|(at, _)| self.id(at).to_owned()),
            repeats: repeated(None),
        }
    }
}

impl Lost<'_> {
    /// The mark the task settles on, with what its record shows of its value.
    fn settled(&self) -> PriorSuccess {
        let shown = (self.record)
            .and_then(|record| record.str_field("outcome"))
            .and_then(returned)
            .filter(|value| !withholds_bytes(value));
        let definition = (self.record)
            .and_then(|record| record.str_field(fields::DEF_HASH))
            .map(str::to_owned);
        PriorSuccess::finished(definition, shown.unwrap_or_default())
    }
}

fn is_prompt(task: &RawTask) -> bool {
    matches!(&task.action, RawAction::Invoke(invoke)
        if invoke.tool().is_some_and(|tool| tool.value == "nika:prompt"))
}

/// The tasks whose value the `outputs:` of `workflow` return.
fn outputs_read(workflow: &RawWorkflow) -> Vec<usize> {
    let (mut refs, mut groups) = (Vec::new(), Vec::new());
    for (_, output) in &workflow.outputs {
        let value = Value::String(output.value().value.clone());
        task_refs_in_value(&value, &mut refs);
        group_refs_in_value(&value, &mut groups);
    }
    let named = |id: &str| (workflow.tasks.iter()).position(|task| task.value.id.value == id);
    let members = group_members(&workflow.tasks);
    (refs.iter())
        .filter(|(_, field)| role_of_field(field.as_deref()).carries_value())
        .filter_map(|(id, _)| named(id))
        .chain(
            groups
                .iter()
                .filter_map(|group| members.get(group.as_str()))
                .flatten()
                .copied(),
        )
        .collect()
}

/// `ids` in one line, the first [`NAMED`] of them by name.
pub(super) fn named<'a>(ids: impl Iterator<Item = &'a str>) -> String {
    let ids: Vec<&str> = ids.collect();
    let mut names: Vec<String> = (ids.iter().take(NAMED))
        .map(|id| format!("`{id}`"))
        .collect();
    if ids.len() > NAMED {
        names.push(format!("{} more", ids.len() - NAMED));
    }
    names.join(", ")
}
