// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Standing consent: the one exception to fresh consent (spec 10 §The two judges that remain).
//!
//! A person may let a gate's affirmative decision stand for later runs of the unchanged workflow.
//! The runtime names no record and no store: the door that starts a run hands it one
//! [`StandingConsent`], and a confirm gate asks it only where a person would otherwise be asked
//! (no answer supplied, no `default:`, not a resumed run). A gate passed on a record mints its own
//! ticket, takes the ticket's affirmative decision from the record with the source
//! [`SOURCE`], and attests the reuse in a `consent_reused` frame beside `approval_decided`.

pub use nika_runtime_laws::approval::standing::{
    SOURCE, StandingAdmission, StandingConsent, StandingHit, StandingLookup, StandingQuery,
};
pub(crate) use nika_runtime_laws::approval::standing::{admission_fields, standing_hit};

/// Whether `wf` holds a gate a standing consent record could stand for (spec 10, standing
/// consent): a direct `nika:prompt` whose mode is `confirm` or known only at run, outside a
/// `for_each`, with no `default:` and no cleanup attached (`after: { <gate>: unwind }`). A
/// workflow with none can never be granted a record, so no door walks its world or journals it.
#[must_use]
pub fn has_standing_gate(wf: &nika_schema::raw::RawWorkflow) -> bool {
    wf.tasks.iter().any(|task| {
        let task = &task.value;
        let args = match &task.action {
            nika_schema::raw::RawAction::Invoke(invoke) => invoke.args.as_ref().map(|a| &a.value),
            _ => None,
        };
        let mode = args.and_then(|args| args.get("mode"));
        let confirm = mode.is_none_or(|mode| {
            mode.as_str()
                .is_none_or(|mode| mode == "confirm" || mode.contains("${{"))
        });
        super::is_prompt_task(task)
            && task.for_each.is_none()
            && crate::task::unwind_tasks_of(wf, &task.id.value).is_empty()
            && args.and_then(|args| args.get("default")).is_none()
            && confirm
    })
}
