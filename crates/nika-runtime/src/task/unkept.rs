// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The finished tasks a resume settles on their record alone (ADR-099 §7): one whose value the
//! journal did not keep, and one that read such a value and whose own is there. Their `with:` has
//! nothing to render from, so they settle right after their gate, their definition unchanged, and
//! nothing they did is done again.

use std::collections::BTreeMap;

use nika_check::analyzer::edges::incoming_of;
use nika_schema::raw::{RawTask, RawWorkflow};
use serde_json::Value;

use super::{Finish, SettleAs, bind_outputs, folded_groups, null_bindings};
use crate::approval::is_prompt_task;
use crate::record::{TaskErrorRecord, TaskRecord};
use crate::resume::{PriorSuccess, ResumeContext, ResumePlan, ResumeStamp, same_definition};

/// The finish of `task` when the journal settles it on its record alone. Any other task that
/// reads a value the journal did not keep fails before it starts: it never runs over an empty
/// one. `None`: the pipeline goes on.
pub(super) fn recorded_finish(
    (task, wf): (&RawTask, &RawWorkflow),
    plan: &ResumePlan,
    records: &BTreeMap<String, TaskRecord>,
    ctx: &ResumeContext,
    jq_clock: nika_cap::JqClock,
) -> Option<Finish> {
    if plan.is_empty() {
        return None;
    }
    let stands = |task: &RawTask| {
        (plan.get(&task.id.value)).filter(|prior| same_definition(task, prior, ctx))
    };
    let unkept = |task: &RawTask| stands(task).filter(|prior| !prior.value_kept);
    let label = || {
        let folds = folded_groups(task, &wf.tasks);
        crate::integrity::task_integrity(task, records, &folds)
    };
    if let Some(prior) = unkept(task) {
        let settle = SettleAs::CacheHit {
            output: Value::clone(&prior.output),
        };
        return Some(finish(task, (settle, null_bindings(task)), None, label()));
    }
    let lost = values_read(task, wf).into_iter().find(|id| {
        plan.get(id).is_some_and(|prior| !prior.value_kept)
            && (wf.tasks.iter().map(|task| &task.value))
                .any(|task| task.id.value == *id && unkept(task).is_some())
    })?;
    // A decision is served over the content it bound, a recovery over what it reads: not here.
    let served = |prior: &&PriorSuccess| prior.recovery.is_none() && !is_prompt_task(task);
    let Some(prior) = stands(task).filter(served) else {
        let settle = SettleAs::FailedBeforeStart {
            stage: "with",
            error: unkept_value(&lost),
        };
        let trusted = nika_cap::Integrity::trusted();
        return Some(finish(task, (settle, null_bindings(task)), None, trusted));
    };
    let mut settle = SettleAs::CacheHit {
        output: Value::clone(&prior.output),
    };
    let named = bind_outputs(task, &mut settle, jq_clock);
    let stamp = ResumeStamp::new(prior.def_hash.clone(), prior.input_hash.clone(), None);
    Some(finish(task, (settle, named), Some(stamp), label()))
}

/// The tasks whose value the `with:` of `task` reads, those of a `group.<name>` fold included.
fn values_read(task: &RawTask, wf: &RawWorkflow) -> Vec<String> {
    let folded = folded_groups(task, &wf.tasks).into_values().flatten();
    (incoming_of(task).into_iter())
        .filter(|(_, kind)| kind.carries_value())
        .map(|(id, _)| id)
        .chain(folded)
        .collect()
}

fn unkept_value(id: &str) -> TaskErrorRecord {
    TaskErrorRecord::new(
        "NIKA-VAR-001",
        format!(
            "unresolved template reference `tasks.{id}`: `{id}` finished before this resume and \
             the journal did not keep its value · resume with `--from {id}` to run it again"
        ),
        false,
    )
}

fn finish(
    task: &RawTask,
    (settle, named): (SettleAs, BTreeMap<String, Value>),
    resume: Option<ResumeStamp>,
    integrity: nika_cap::Integrity,
) -> Finish {
    Finish {
        id: task.id.value.clone(),
        settle,
        named,
        resume,
        integrity,
        declassified: Vec::new(),
        approval: None,
    }
}
