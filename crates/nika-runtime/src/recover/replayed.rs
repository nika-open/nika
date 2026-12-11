// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A recovery evaluated again on resume whose render waits for tasks not
//! settled yet (spec 17 §a recovered task on resume). It parks on the settle
//! spine as a live recovery does, and resolves the same way: against the
//! final view, with the task's rendered `with:` and no effect authority,
//! labelled from what that view gives, its stamp through the same leak
//! filter. Nothing ran in this leg, so it settles with the frames of a
//! recovery evaluated again.

use std::collections::BTreeMap;

use crate::errors::RuntimeError;
use crate::expr;
use crate::record::TaskRecord;
use crate::resume::ResumeStamp;
use crate::task::{Finish, Recorded, SettleAs, bind_outputs, runtime_error_record};

use super::{Origin, Parked, ParkedRecoveries, ResolveScope};

/// Park `finish` when it is a recovery evaluated again whose render waits
/// for declared tasks: `None` then. `Some` settles: any other finish as it
/// is, and one whose render waits for a root that is not a declared task,
/// which can never settle, with the render's error.
pub(super) fn try_park(
    mut finish: Finish,
    scope: &ResolveScope<'_>,
    parked: &mut ParkedRecoveries,
) -> Option<Finish> {
    let recorded = match &mut finish.settle {
        SettleAs::Reevaluated(again) => again.awaits.take(),
        _ => None,
    };
    let Some(recorded) = recorded else {
        return Some(finish);
    };
    let declared = |t: &String| scope.wf.tasks.iter().any(|s| s.value.id.value == *t);
    let index =
        super::task_index(scope.wf, &finish.id).filter(|_| recorded.awaiting.iter().all(declared));
    let Some(task_index) = index else {
        return Some(finish);
    };
    let park = Parked {
        task_index,
        resume: finish.resume,
        origin: Origin::Replayed(recorded),
    };
    parked.entries.insert(finish.id, park);
    None
}

/// Resolve a recovery evaluated again against `view`: its `recover:`
/// rendered with the task's `with:`, settled by the identity rule, its
/// `output:` bound over the value it settles with, its stamp filtered for
/// secrets and its label read from `view`.
pub(super) fn resolve(
    (id, task_index): (String, usize),
    recorded: Recorded,
    resume: Option<ResumeStamp>,
    scope: &ResolveScope<'_>,
    view: &BTreeMap<String, TaskRecord>,
) -> Finish {
    let Recorded {
        awaiting: _,
        with_ns,
        prior,
        mark,
        render_error,
    } = recorded;
    let again = match super::recover_template(scope.wf, task_index) {
        Some(template) => {
            let render_scope = super::parked_render_scope(scope, view, &with_ns);
            match expr::render_json(template, &render_scope) {
                Ok(value) => {
                    let tasks = &scope.wf.tasks;
                    let identity = crate::resume::recover_identity(template, &render_scope, tasks);
                    crate::task::settled_value(value, identity, &prior, &mark)
                }
                Err(err) => {
                    let error = runtime_error_record(&RuntimeError::from(err));
                    crate::task::reevaluated_failed(error, &mark, None)
                }
            }
        }
        // Total backstop: a park is only built from a `recover:`.
        None => crate::task::reevaluated_failed(render_error, &mark, None),
    };
    let mut settle = SettleAs::Reevaluated(Box::new(again));
    let named = match scope.wf.tasks.get(task_index) {
        Some(task) => bind_outputs(&task.value, &mut settle, scope.jq_clock),
        None => BTreeMap::new(),
    };
    let resume = crate::task::filter_leaky_resume(resume, &settle, scope.resume_ctx);
    let integrity = super::parked_integrity(scope, task_index, view);
    // A recovered prompt's value came from the recovery: no decision to attest.
    super::finish_with(id, settle, named, resume, integrity, Vec::new(), None)
}
