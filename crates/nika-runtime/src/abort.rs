// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The wave boundary's abort — the budget's (NIKA-1704) and the operator's
//! (#1353): the unstarted tasks settle as cancelled, the run ends with its
//! terminal frame, the settlement says which (ADR-128), or that a guarded
//! file changed while the run ran (NIKA-1713), which outranks both.

use std::collections::BTreeMap;

use nika_dataflow::TaskRecord as DataflowTaskRecord;
use nika_event::EventKind;
use nika_event::settlement::{RunCause, RunSettlement, RunState, SettlementError};
use nika_schema::raw::RawWorkflow;

use super::{EventSink, RunOutcome, Stamper, emit, emit_terminal, ledger, record, s, settlement};

/// Settle every unstarted task as cancelled (the operator's cancellation when
/// `operator`, the budget otherwise), end the run with its terminal frame and
/// return the outcome. In-flight work settled and was counted before this:
/// under the operator's Stop an `mcp:` call in flight was told to cancel and
/// failed `NIKA-CANCEL-001`, other work completed. A guarded file that
/// `changed` fails the run instead: its terminal frame settles that.
#[allow(clippy::too_many_arguments)] // the wave boundary's own knob set
pub(super) fn abort_unran(
    wf: &RawWorkflow,
    workflow_name: &str,
    mut records: BTreeMap<String, DataflowTaskRecord>,
    cache_hits: Vec<String>,
    answers: &BTreeMap<String, serde_json::Value>,
    snapshot: &ledger::LedgerSnapshot,
    (operator, changed): (bool, Option<&crate::RuntimeError>),
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) -> RunOutcome {
    let (cause, note) = if operator {
        (
            nika_dataflow::TerminalCause::Operator,
            "cancelled by the operator",
        )
    } else {
        (
            nika_dataflow::TerminalCause::Budget,
            "budget · --max-cost-usd reached",
        )
    };
    for task in &wf.tasks {
        let id = &task.value.id.value;
        if !records.contains_key(id) {
            // Spec 13 · cancelled/budget: this task was UNSTARTED when
            // the boundary hit (in-flight work settled and was counted).
            let record = DataflowTaskRecord::unran(nika_dataflow::TaskStatus::Cancelled, cause);
            emit(
                stamper,
                sink,
                EventKind::TaskCancelled,
                &[
                    ("task", s(id)),
                    ("note", s(note)),
                    ("outcome", s(&record::outcome_json(&record))),
                ],
            );
            records.insert(id.clone(), record);
        }
    }
    // An `--answer` for a task the boundary cancelled was not used.
    let unused = crate::unused_answers::of(answers, wf, &records);
    let told = (&records, &unused);
    let settlement = match changed {
        Some(changed) => {
            settlement::emit_changed(workflow_name, changed, told, snapshot, stamper, sink)
        }
        None => emit_stopped(workflow_name, operator, told, snapshot, stamper, sink),
    };
    let mut outcome = RunOutcome::new(false, records, BTreeMap::new()).with_settlement(settlement);
    outcome.cache_hits = cache_hits;
    outcome.unused_answers = unused;
    outcome
}

/// The terminal frame of a run the operator (`operator`) or the budget stopped, and its
/// settlement.
fn emit_stopped(
    workflow_name: &str,
    operator: bool,
    (records, unused): (
        &BTreeMap<String, DataflowTaskRecord>,
        &BTreeMap<String, crate::AnswerUnused>,
    ),
    snapshot: &ledger::LedgerSnapshot,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) -> RunSettlement {
    let (state, run_cause, detail, error) = if operator {
        (
            RunState::Cancelled,
            RunCause::Operator,
            "cancelled by the operator — in-flight work settled and was counted (an MCP \
             call in flight is told to cancel) · unstarted tasks were cancelled"
                .to_owned(),
            None,
        )
    } else {
        let detail = format!(
            "NIKA-1704 · run budget exceeded — spent ${:.6} of ${:.6} (--max-cost-usd) · \
             in-flight work completed and was counted · unstarted tasks were cancelled",
            snapshot.spent_usd,
            snapshot.budget.unwrap_or(0.0),
        );
        let error = SettlementError::new("NIKA-1704", detail.clone(), None);
        (RunState::Failed, RunCause::Budget, detail, Some(error))
    };
    let settlement = settlement::settle_run(records, snapshot, state, run_cause, error);
    let mut fields = vec![("workflow", s(workflow_name)), ("detail", s(&detail))];
    fields.extend(crate::unused_answers::field(unused));
    emit_terminal(stamper, sink, &fields, &settlement);
    settlement
}
