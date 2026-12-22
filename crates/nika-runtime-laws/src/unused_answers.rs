// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `--answer` bindings a run was given and did not use.
//!
//! An answer binds when its task reaches its gate. A task whose `when:`
//! closed never asks, and a task the run did not reach never asks either:
//! the answer was accepted at launch and changed nothing. The run says so
//! at its end, on its terminal frame and on its outcome, and its verdict
//! is unchanged: an answer given ahead for a gate that may not open is a
//! legitimate launch line.
//!
//! Read from the run's final records. A task that ran (success or failure,
//! a refused answer included) reached its gate and is not reported; the
//! task a run paused at is not reported either, since the pause itself
//! asks. An `agent:` task that ran without asking is not judged: its
//! record does not say whether it asked.

use std::collections::BTreeMap;

use nika_dataflow::{TaskRecord, TaskStatus, TerminalCause};
use nika_schema::raw::RawWorkflow;
use nika_types::resource::Value as FieldValue;
use serde_json::Value;

/// The terminal frame's field: a JSON object text, task id to
/// [`AnswerUnused::as_str`]. Absent when every answer was used.
pub const UNUSED_ANSWERS_FIELD: &str = "unused_answers";

/// Why a run did not use an `--answer` it was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AnswerUnused {
    /// The task's `when:` closed: it was skipped, so its gate did not ask.
    WhenClosed,
    /// The task was skipped for another reason (a `for_each:` over an
    /// empty collection): its gate did not ask.
    Skipped,
    /// The run ended, or paused, before the task: it was cancelled or
    /// never started.
    NotReached,
}

impl AnswerUnused {
    /// The word the terminal frame carries.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WhenClosed => "when_closed",
            Self::Skipped => "skipped",
            Self::NotReached => "not_reached",
        }
    }
}

/// The answers of `answers` the run that left `records` did not use, by
/// task id.
#[must_use]
pub fn of(
    answers: &BTreeMap<String, Value>,
    wf: &RawWorkflow,
    records: &BTreeMap<String, TaskRecord>,
) -> BTreeMap<String, AnswerUnused> {
    answers
        .keys()
        .filter_map(|id| Some((id.clone(), why(wf, records, id)?)))
        .collect()
}

/// Why the task `id` did not reach its step in the run that left `records`: its `when:`
/// closed, it was skipped, the run did not reach it. `None` when it ran. A case file's unused
/// sample is told the same way (`samples.rs`).
#[must_use]
pub fn why(
    wf: &RawWorkflow,
    records: &BTreeMap<String, TaskRecord>,
    id: &str,
) -> Option<AnswerUnused> {
    match records.get(id).map(|record| (record.status, record.cause)) {
        None | Some((TaskStatus::Cancelled, _)) => Some(AnswerUnused::NotReached),
        Some((TaskStatus::Skipped, TerminalCause::Gate)) => Some(skipped(wf, id)),
        Some(_) => None,
    }
}

/// A gate skip is the `when:`'s when the task declares one and does not fan
/// out: a fan-out's skip may be its empty collection's.
fn skipped(wf: &RawWorkflow, id: &str) -> AnswerUnused {
    let task = wf.tasks.iter().find(|task| task.value.id.value == id);
    match task {
        Some(task) if task.value.when.is_some() && task.value.for_each.is_none() => {
            AnswerUnused::WhenClosed
        }
        _ => AnswerUnused::Skipped,
    }
}

/// The terminal frame's field for `unused`, when there is one to carry.
#[must_use]
pub fn field(unused: &BTreeMap<String, AnswerUnused>) -> Option<(&'static str, FieldValue)> {
    if unused.is_empty() {
        return None;
    }
    let object: serde_json::Map<String, Value> = unused
        .iter()
        .map(|(id, why)| (id.clone(), Value::String(why.as_str().to_owned())))
        .collect();
    Some((
        UNUSED_ANSWERS_FIELD,
        FieldValue::String(Value::Object(object).to_string()),
    ))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    const GATES: &str = "nika: gates\ninputs:\n  go: { type: bool, default: false }\n  rows: { type: { array: string }, default: [] }\npermits: { tools: [\"nika:prompt\"] }\ntasks:\n  closed:\n    when: ${{ inputs.go == true }}\n    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"closed?\" } }\n  each:\n    for_each: { items: \"${{ inputs.rows }}\" }\n    when: ${{ inputs.go == true }}\n    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"each?\" } }\n  ran:\n    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"ran?\" } }\n  refused:\n    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"refused?\" } }\n  errored:\n    on_error: { skip: true }\n    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"errored?\" } }\n  cut:\n    after: { refused: success }\n    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"cut?\" } }\n  later:\n    after: { ran: success }\n    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"later?\" } }\n";

    fn workflow() -> RawWorkflow {
        nika_schema::parse(
            GATES,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    /// Every way a task settles, against an answer given for it: only a
    /// task that did not reach its gate is reported, each with its reason.
    #[test]
    fn only_an_answer_whose_gate_did_not_ask_is_reported() {
        let wf = workflow();
        let answers: BTreeMap<String, Value> = [
            "closed", "each", "ran", "refused", "errored", "cut", "later",
        ]
        .into_iter()
        .map(|id| (id.to_owned(), Value::Bool(true)))
        .collect();
        let settled = |status, cause| TaskRecord::unran(status, cause);
        let records: BTreeMap<String, TaskRecord> = [
            ("closed", settled(TaskStatus::Skipped, TerminalCause::Gate)),
            ("each", settled(TaskStatus::Skipped, TerminalCause::Gate)),
            ("ran", settled(TaskStatus::Success, TerminalCause::Normal)),
            (
                "refused",
                settled(TaskStatus::Failure, TerminalCause::VerbError),
            ),
            (
                "errored",
                settled(TaskStatus::Skipped, TerminalCause::ErrorSkip),
            ),
            (
                "cut",
                settled(TaskStatus::Cancelled, TerminalCause::Upstream),
            ),
        ]
        .into_iter()
        .map(|(id, record)| (id.to_owned(), record))
        .collect();
        let unused = of(&answers, &wf, &records);
        assert_eq!(
            unused,
            BTreeMap::from([
                ("closed".to_owned(), AnswerUnused::WhenClosed),
                ("cut".to_owned(), AnswerUnused::NotReached),
                ("each".to_owned(), AnswerUnused::Skipped),
                ("later".to_owned(), AnswerUnused::NotReached),
            ])
        );
        let (key, value) = field(&unused).expect("a field to carry");
        assert_eq!(key, "unused_answers");
        assert_eq!(
            value,
            FieldValue::String(
                r#"{"closed":"when_closed","cut":"not_reached","each":"skipped","later":"not_reached"}"#
                    .to_owned()
            )
        );
    }

    /// A run given no answer, or one that used them all, carries no field.
    #[test]
    fn nothing_unused_is_no_field() {
        let wf = workflow();
        assert_eq!(of(&BTreeMap::new(), &wf, &BTreeMap::new()), BTreeMap::new());
        assert_eq!(field(&BTreeMap::new()), None);
    }
}
