// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The hints of one `invoke:` action, in the order `scan_hints` prints
//! them. One call from the scan, so a new invoke hint adds a line here and
//! none to the scan.

use nika_schema::raw::{RawAction, RawInvokeAction, RawTask, RawWorkflow};

use super::{
    Hint, hint, push_documentation_host_hint, push_fail_open_consent_hint, push_glob_readme_hint,
    push_headless_prompt_hint,
};
use crate::permits_fit::ConstStrings;

/// What the whole file holds that the hints of one `invoke:` read.
#[derive(Clone, Copy, Debug)]
pub(super) struct FileFacts {
    /// A task that can act: the same predicate the trifecta lane's ② leg
    /// reads, so the two cannot disagree about what counts as an effect.
    pub(super) gates_an_effect: bool,
    /// An `infer:` or `agent:` task, or a call to a child workflow that may hold one: a model
    /// may read what the file gathers.
    pub(super) calls_a_model: bool,
}

impl FileFacts {
    pub(super) fn of(wf: &RawWorkflow) -> Self {
        let actions = || wf.tasks.iter().map(|task| &task.value.action);
        Self {
            gates_an_effect: actions().any(crate::trifecta::egress_capable),
            calls_a_model: actions().any(|action| match action {
                RawAction::Infer(_) | RawAction::Agent(_) => true,
                RawAction::Invoke(invoke) => invoke.workflow().is_some(),
                _ => false,
            }),
        }
    }
}

/// Every hint that reads the action of an `invoke:` task alone, with the
/// facts of the file it sits in.
pub(super) fn push_invoke_hints(
    hints: &mut Vec<Hint>,
    task: &RawTask,
    action: &RawInvokeAction,
    consts: &ConstStrings,
    facts: FileFacts,
) {
    let id = task.id.value.as_str();
    push_documentation_host_hint(hints, id, action, consts, task.on_error.is_some());
    push_headless_prompt_hint(hints, id, action, facts.gates_an_effect);
    push_fail_open_consent_hint(hints, id, action, facts.gates_an_effect);
    push_glob_readme_hint(hints, id, action, facts.calls_a_model);
    if let Some(advice) = nika_check_analyzer::jq_as_map_advice(id, action) {
        hints.push(hint("jq-as-map", id, advice));
    }
}
