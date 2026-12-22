// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A recovered task on resume (spec 17 §a recovered task on resume). A task
//! the journal records as recovered by its `recover:`, and that is unchanged
//! since, never runs its action again: its `recover:` is rendered again over
//! the resumed run's records, with the run's value authorities and no effect
//! authority. The journaled value is served only where that render's
//! identity equals the journal's and the journal holds the value; otherwise
//! the task settles with the value the render gave, or with the render's own
//! error. A task the journal records as recovered by `on_error: skip` is
//! judged as any settled task. Under a declared compatibility, or where the
//! journal records the task failed by this section, one whose `on_error` no
//! longer recovers the recorded code settles `failure` with that code's
//! error, its `recover:` never evaluated. A failed evaluation's frame keeps
//! the mark, so the next leg judges the task the same way.

use std::collections::{BTreeMap, BTreeSet};

use nika_schema::raw::{RawTask, RawWorkflow};
use nika_schema::types::OnErrorAction;
use serde_json::Value;

use super::{FanItems, Finish, SettleAs, bind_outputs, on_error_applies, runtime_error_record};
use crate::bags::ValueBags;
use crate::errors::RuntimeError;
use crate::expr;
use crate::record::{TaskErrorRecord, TaskRecord};
use crate::resume::{
    PriorRecovery, PriorSuccess, ResumeContext, ResumePlan, ResumeStamp, recovery_unchanged,
};

/// A recovered task evaluated again on resume: what it settles with, and
/// what the journal recorded of the recovery it repeats.
pub(crate) struct Reevaluated {
    /// The value the task settles with, or the error its render failed with.
    pub settled: Result<Value, TaskErrorRecord>,
    /// The identity of this render ([`crate::resume::recover_identity`]);
    /// `None` where the render carries a secret or did not render.
    pub identity: Option<String>,
    /// The error the journaled recovery repaired (its `recovered_from`).
    pub recovered_from: TaskErrorRecord,
    /// The attempts the journal recorded, the settling one included.
    pub attempts: u32,
    /// A `for_each` task's recorded `items` rows and its repair count.
    /// `None` off a fan-out.
    pub items: Option<FanItems>,
    /// Whether the leg rendered `recover:` again: `false` where the
    /// recovery was refused without it (spec 17 rule 6), whose frame then
    /// carries no `reevaluated`.
    pub evaluated: bool,
    /// Set while the render reads tasks that have not settled yet: what the
    /// settle spine renders it again with once they have, as it does for a
    /// live recovery. `settled` then holds the render's error, which the
    /// task settles with where it cannot wait.
    pub awaits: Option<Box<Recorded>>,
}

/// A recovery evaluated again whose render waits for tasks not settled yet:
/// what the settle spine needs to render it again once they settle.
pub(crate) struct Recorded {
    /// The `tasks.<id>` roots the render waits for.
    pub awaiting: BTreeSet<String>,
    /// The task's rendered `with:`.
    pub with_ns: BTreeMap<String, Value>,
    /// The journaled record of the task.
    pub prior: PriorSuccess,
    /// Its recovered mark.
    pub mark: PriorRecovery,
    /// The render's error while it waits.
    pub render_error: TaskErrorRecord,
}

/// The finish of `task` when the journal records it recovered by its
/// `recover:`, or failed by this section, and it is unchanged (spec 17 rule
/// 1): evaluated again, never run. `None` hands the task to the cache hit,
/// which serves it as any settled task (a recovery by `on_error: skip`) or
/// lets it run (anything else changed, no stamp this run, or a fan-out whose
/// journal does not hold the rows it does not evaluate).
///
/// Under a declared compatibility (`crossed`) whose key recipe differs from
/// the one the record was hashed with, the hashes are not compared (spec 17
/// rule 6). Where the task's `on_error` still recovers the recorded code,
/// its `recover:` is evaluated again; otherwise, and for an unchanged task
/// the journal records failed by this section whose `on_error` no longer
/// recovers it, it settles `failure` with the recorded error. Its action
/// never runs again.
pub(super) fn recovered_finish(
    (task, wf): (&RawTask, &RawWorkflow),
    (plan, declared): (&ResumePlan, bool),
    stamp: Option<&ResumeStamp>,
    reads: (
        &BTreeMap<String, TaskRecord>,
        ValueBags<'_>,
        &BTreeMap<String, Value>,
    ),
    (resume_ctx, jq_clock): (&ResumeContext, nika_cap::JqClock),
) -> Option<Finish> {
    let prior = plan.get(&task.id.value)?;
    let mark = prior.recovery.as_ref()?;
    let template = recover_of(task);
    // A recovery by `on_error: skip` is served as any settled task.
    if template.is_none() && mark.def_hash_core.is_none() && !mark.failed {
        return None;
    }
    let crossed = declared && mark.recipe != crate::resume::KEY_VERSION;
    if !crossed && !stamp.is_some_and(|stamp| recovery_unchanged(stamp, prior, mark)) {
        return None;
    }
    // Only a recipe the hashes cannot judge, or a recorded failure, is judged by its code.
    let judged = !(crossed || mark.failed) || still_recovers(task, &mark.recovered_from);
    let again = match template.filter(|_| judged) {
        None => refused(mark),
        Some(template) if task.for_each.is_none() => evaluate(wf, template, reads, (prior, mark)),
        Some(template) => match rows::evaluate((task, wf), template, reads, (prior, mark)) {
            Some(rows) => rows,
            None if crossed => refused(mark),
            None => return None,
        },
    };
    Some(reevaluated_finish(
        task,
        Box::new(again),
        stamp,
        resume_ctx,
        jq_clock,
    ))
}

/// Whether `task`'s `on_error` still recovers `error`'s code.
fn still_recovers(task: &RawTask, error: &TaskErrorRecord) -> bool {
    (task.on_error.as_ref()).is_some_and(|on_error| on_error_applies(&on_error.value, error))
}

/// The declared `recover:` of `task`, when its `on_error` holds one.
pub(crate) fn recover_of(task: &RawTask) -> Option<&Value> {
    match &task.on_error.as_ref()?.value.action {
        OnErrorAction::Recover(value) => Some(&value.value),
        _ => None,
    }
}

/// Render `template` again over `records` with the task's `with:` and the
/// run's value authorities, never its effect authority (spec 17 rule 3). A
/// render that fails only on tasks not settled yet waits for them
/// ([`Reevaluated::awaits`]), as a live recovery's does.
fn evaluate(
    wf: &RawWorkflow,
    template: &Value,
    (records, bags, with_ns): (
        &BTreeMap<String, TaskRecord>,
        ValueBags<'_>,
        &BTreeMap<String, Value>,
    ),
    (prior, mark): (&PriorSuccess, &PriorRecovery),
) -> Reevaluated {
    let scope = (bags.scope(records)).with_task_context(Some(with_ns), None, None, None);
    match expr::render_json(template, &scope) {
        Ok(value) => {
            let identity = crate::resume::recover_identity(template, &scope, &wf.tasks);
            settled_value(value, identity, prior, mark)
        }
        Err(err) => {
            let error = runtime_error_record(&RuntimeError::from(err));
            let awaits = crate::recover::classify_await(template, &scope).map(|awaiting| {
                Box::new(Recorded {
                    awaiting,
                    with_ns: with_ns.clone(),
                    prior: prior.clone(),
                    mark: mark.clone(),
                    render_error: error.clone(),
                })
            });
            failed(error, mark, awaits)
        }
    }
}

/// A recovery evaluated again whose render failed with `error`, waiting
/// for the tasks of `awaits` when it may.
pub(crate) fn failed(
    error: TaskErrorRecord,
    mark: &PriorRecovery,
    awaits: Option<Box<Recorded>>,
) -> Reevaluated {
    Reevaluated {
        settled: Err(error),
        identity: None,
        recovered_from: mark.recovered_from.clone(),
        attempts: mark.attempts,
        items: recorded_items(mark),
        evaluated: true,
        awaits,
    }
}

/// A recovery refused without evaluating its `recover:` (spec 17 rule 6):
/// `failure` with the recorded error, its action never run.
fn refused(mark: &PriorRecovery) -> Reevaluated {
    Reevaluated {
        evaluated: false,
        ..failed(mark.recovered_from.clone(), mark, None)
    }
}

/// A `for_each` task's recorded `items` rows without the evidence of the
/// leg that ran them, as its failed frame journals them, with its repair
/// count; `None` off a fan-out.
fn recorded_items(mark: &PriorRecovery) -> Option<FanItems> {
    let table = mark.items.as_deref().and_then(rows::without_leg_evidence)?;
    Some(FanItems::new(table, mark.rows.len()))
}

/// What a render that gave `value`, identified by `identity`, settles with
/// (spec 17 rule 2): the journaled value where both identities are equal
/// and the journal holds that value, `value` otherwise.
pub(crate) fn settled_value(
    value: Value,
    identity: Option<String>,
    prior: &PriorSuccess,
    mark: &PriorRecovery,
) -> Reevaluated {
    let held = mark.output_held && !crate::resume::withholds_bytes(&prior.output);
    let same = identity.is_some() && identity == mark.recover_identity;
    Reevaluated {
        settled: Ok(if held && same {
            Value::clone(&prior.output)
        } else {
            value
        }),
        identity,
        recovered_from: mark.recovered_from.clone(),
        attempts: mark.attempts,
        items: None,
        evaluated: true,
        awaits: None,
    }
}

/// The finish of a recovered task evaluated again: its `output:` bindings
/// over the value it settles with, and its stamp through the leak filter a
/// live recovery passes. Nothing ran here: no door opened, no decision was
/// taken.
pub(crate) fn reevaluated_finish(
    task: &RawTask,
    again: Box<Reevaluated>,
    stamp: Option<&ResumeStamp>,
    resume_ctx: &ResumeContext,
    jq_clock: nika_cap::JqClock,
) -> Finish {
    let mut settle = SettleAs::Reevaluated(again);
    let named = bind_outputs(task, &mut settle, jq_clock);
    let resume = super::filter_leaky_resume(stamp.cloned(), &settle, resume_ctx);
    Finish {
        id: task.id.value.clone(),
        settle,
        named,
        resume,
        // Stamped by the caller with the pipeline's label.
        integrity: nika_cap::Integrity::trusted(),
        declassified: Vec::new(),
        approval: None,
    }
}

mod rows;

#[cfg(test)]
mod tests;
