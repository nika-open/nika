// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the end of a failed run says beside its quarantine: whether the run
//! failed as it was built to (a `nika:assert` refused on purpose), and which
//! files its failure path wrote. Compute only: the door renders the line.

use nika_event::settlement::RunState;
use nika_runtime::{RunOutcome, TaskStatus};
use nika_schema::raw::{RawAction, RawTask, RawWorkflow};

/// The code of an assert that refused (stdlib §assert).
const ASSERT_REFUSED: &str = "NIKA-BUILTIN-ASSERT-001";

/// The words the invoke verb puts before a tool's own error message.
const ASSERT_PREFIX: &str = "tool `nika:assert` reported an error: ";

/// The refusal a failed run was built to make. When every task that failed
/// is a `nika:assert` that refused (`NIKA-BUILTIN-ASSERT-001`), their own
/// messages in declaration order, joined by `; `. `None` when the run did
/// not fail, when no task failed, or when any other task failed: a crash is
/// never called a design.
#[must_use]
pub fn designed_refusal(wf: &RawWorkflow, outcome: &RunOutcome) -> Option<String> {
    if outcome.settlement.state != RunState::Failed {
        return None;
    }
    let failed = (outcome.records.values())
        .filter(|record| record.status == TaskStatus::Failure)
        .count();
    let mut messages = Vec::new();
    for task in &wf.tasks {
        let task = &task.value;
        let Some(record) = outcome.records.get(task.id.value.as_str()) else {
            continue;
        };
        if record.status != TaskStatus::Failure {
            continue;
        }
        let error = record.error.as_ref()?;
        if !is_assert(task) || error.code != ASSERT_REFUSED {
            return None;
        }
        messages.push(own_words(&error.message).to_owned());
    }
    (failed > 0 && messages.len() == failed).then(|| messages.join("; "))
}

/// The paths a failed run's failure path wrote: each Success-settled
/// `nika:write`/`nika:edit` admitted by `after:` on `failure`, `terminal`
/// or `unwind`. The quarantine spares them and its fold does not name them;
/// the end of the run counts them among the files it kept. Empty unless the
/// run failed.
#[must_use]
pub fn failure_path_outputs(wf: &RawWorkflow, outcome: &RunOutcome) -> Vec<String> {
    if outcome.settlement.state != RunState::Failed {
        return Vec::new();
    }
    super::settled_paths(wf, outcome, &|_| None, &|task| {
        super::is_writer(task) && super::on_the_failure_path(task)
    })
}

/// The assert's own `message:`, without the words the invoke verb puts before it
/// ([`ASSERT_PREFIX`]) and the code the builtin puts after them.
fn own_words(message: &str) -> &str {
    let message = message.strip_prefix(ASSERT_PREFIX).unwrap_or(message);
    (message.strip_prefix(ASSERT_REFUSED))
        .and_then(|rest| rest.strip_prefix(" · "))
        .unwrap_or(message)
}

fn is_assert(task: &RawTask) -> bool {
    matches!(&task.action, RawAction::Invoke(invoke) if invoke.tool().is_some_and(|tool| tool.value == "nika:assert"))
}
