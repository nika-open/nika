// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A recovered task on resume (spec 17 §a recovered task on resume). A task
//! the journal records as recovered by its `recover:`, and that is unchanged
//! since, never runs its action again: its `recover:` is rendered again over
//! the resumed run's records, with the run's value authorities and no effect
//! authority. The journaled value is served only where that render's
//! identity equals the journal's and the journal holds the value; otherwise
//! the task settles with the value the render gave, or with the render's own
//! error. A task the journal records as recovered by `on_error: skip`, or
//! whose `on_error` no longer holds `recover:`, is judged as any settled
//! task.

use std::collections::BTreeMap;

use nika_schema::raw::{RawTask, RawWorkflow};
use nika_schema::types::OnErrorAction;
use serde_json::Value;

use super::{FanItems, Finish, SettleAs, bind_outputs, runtime_error_record};
use crate::bags::ValueBags;
use crate::errors::RuntimeError;
use crate::expr;
use crate::record::{TaskErrorRecord, TaskRecord};
use crate::resume::{PriorRecovery, PriorSuccess, ResumeContext, ResumePlan, ResumeStamp};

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
}

/// What rendering a recovery again came to.
enum Again {
    /// The task settles.
    Settled(Box<Reevaluated>),
    /// The render reads a task that has not settled yet.
    Awaits,
}

/// The finish of `task` when the journal records it recovered by its
/// `recover:` and it is unchanged (spec 17 rule 1): evaluated again, never
/// run. `None` hands the task to the cache hit, which serves it as any
/// settled task (no mark, an `on_error` that no longer holds `recover:`) or
/// lets it run (anything else changed, or no stamp this run).
pub(super) fn recovered_finish(
    (task, wf): (&RawTask, &RawWorkflow),
    plan: &ResumePlan,
    stamp: Option<&ResumeStamp>,
    (records, bags, with_ns): (
        &BTreeMap<String, TaskRecord>,
        ValueBags<'_>,
        &BTreeMap<String, Value>,
    ),
    (resume_ctx, jq_clock): (&ResumeContext, nika_cap::JqClock),
) -> Option<Finish> {
    let stamp = stamp?;
    let prior = plan.get(&task.id.value)?;
    let mark = prior.recovery.as_ref()?;
    let template = recover_of(task)?;
    // A fan-out evaluates its recovered rows one by one; until then its
    // record is judged as any settled task's.
    if task.for_each.is_some() || !crate::resume::recovery_unchanged(stamp, prior, mark) {
        return None;
    }
    match evaluate(wf, template, (records, bags, with_ns), (prior, mark)) {
        Again::Settled(again) => Some(reevaluated_finish(task, again, stamp, resume_ctx, jq_clock)),
        // A render that waits for a task not settled yet serves the record
        // as a settled task's; its action never runs.
        Again::Awaits => Some(served_while_awaiting(task, prior, mark, stamp, jq_clock)),
    }
}

/// The declared `recover:` of `task`, when its `on_error` holds one.
pub(crate) fn recover_of(task: &RawTask) -> Option<&Value> {
    match &task.on_error.as_ref()?.value.action {
        OnErrorAction::Recover(value) => Some(&value.value),
        _ => None,
    }
}

/// Render `template` again over `records` with the task's `with:` and the
/// run's value authorities, never its effect authority (spec 17 rule 3).
fn evaluate(
    wf: &RawWorkflow,
    template: &Value,
    (records, bags, with_ns): (
        &BTreeMap<String, TaskRecord>,
        ValueBags<'_>,
        &BTreeMap<String, Value>,
    ),
    (prior, mark): (&PriorSuccess, &PriorRecovery),
) -> Again {
    let scope = (bags.scope(records)).with_task_context(Some(with_ns), None, None, None);
    match expr::render_json(template, &scope) {
        Ok(value) => {
            let identity = crate::resume::recover_identity(template, &scope, &wf.tasks);
            Again::Settled(Box::new(settled_value(value, identity, prior, mark)))
        }
        Err(err) => match crate::recover::classify_await(template, &scope) {
            Some(_) => Again::Awaits,
            None => Again::Settled(Box::new(Reevaluated {
                settled: Err(runtime_error_record(&RuntimeError::from(err))),
                identity: None,
                recovered_from: mark.recovered_from.clone(),
                attempts: mark.attempts,
                items: None,
            })),
        },
    }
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
            prior.output.clone()
        } else {
            value
        }),
        identity,
        recovered_from: mark.recovered_from.clone(),
        attempts: mark.attempts,
        items: None,
    }
}

/// The finish of a recovered task evaluated again: its `output:` bindings
/// over the value it settles with, and its stamp through the leak filter a
/// live recovery passes. Nothing ran here: no door opened, no decision was
/// taken.
pub(crate) fn reevaluated_finish(
    task: &RawTask,
    again: Box<Reevaluated>,
    stamp: &ResumeStamp,
    resume_ctx: &ResumeContext,
    jq_clock: nika_cap::JqClock,
) -> Finish {
    let mut settle = SettleAs::Reevaluated(again);
    let named = bind_outputs(task, &mut settle, jq_clock);
    let resume = super::filter_leaky_resume(Some(stamp.clone()), &settle, resume_ctx);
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

/// A recovered task whose render waits for a task not settled yet, served
/// from its record as a settled task is. A record that does not hold its
/// value settles with the journaled error instead. Its action never runs.
fn served_while_awaiting(
    task: &RawTask,
    prior: &PriorSuccess,
    mark: &PriorRecovery,
    stamp: &ResumeStamp,
    jq_clock: nika_cap::JqClock,
) -> Finish {
    let held = mark.output_held && !crate::resume::withholds_bytes(&prior.output);
    let mut settle = if held {
        SettleAs::CacheHit {
            output: prior.output.clone(),
        }
    } else {
        SettleAs::Reevaluated(Box::new(Reevaluated {
            settled: Err(mark.recovered_from.clone()),
            identity: None,
            recovered_from: mark.recovered_from.clone(),
            attempts: mark.attempts,
            items: None,
        }))
    };
    let named = bind_outputs(task, &mut settle, jq_clock);
    Finish {
        id: task.id.value.clone(),
        settle,
        named,
        resume: Some(stamp.clone()),
        integrity: nika_cap::Integrity::trusted(),
        declassified: Vec::new(),
        approval: None,
    }
}

#[cfg(test)]
mod tests;
