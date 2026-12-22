// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The wave boundary's abort — a changed world's (NIKA-SEC-010, a run held to
//! a standing consent record), the budget's (NIKA-1704) and the operator's
//! (#1353): the unstarted tasks settle as cancelled, the run ends with its
//! terminal frame, the settlement says which (ADR-128), or that a guarded
//! file changed while the run ran (NIKA-1713), which outranks all three. A
//! resumed run stops there too before a finished effect it cannot serve.

use std::collections::{BTreeMap, BTreeSet};

use nika_dataflow::TaskRecord as DataflowTaskRecord;
use nika_event::EventKind;
use nika_event::settlement::{RunCause, RunSettlement, RunState, SettlementError};
use nika_schema::raw::RawWorkflow;

use super::{EventSink, RunOutcome, Stamper, emit, emit_terminal, ledger, record, s, settlement};

/// What stopped the run at a wave boundary, ranked: a changed world first (its latch also
/// cancels the run's token), then the operator, then the budget.
pub(super) enum Stop {
    /// A read after a gate passed on a standing consent record found the world the record
    /// bound changed: why (a path and the difference, never a file's content).
    WorldChanged(String),
    /// The operator's Stop.
    Operator,
    /// `--max-cost-usd` was reached.
    Budget,
    /// A finished effect this resumed run cannot serve comes next: the run's own error.
    Unserved(SettlementError),
}

impl Stop {
    /// The stop a wave boundary found: a changed world's (`world`, its reason) first, then the
    /// operator's (`cancelled`), else the budget's.
    pub(super) fn of(world: Option<String>, cancelled: bool) -> Self {
        match world {
            Some(why) => Self::WorldChanged(why),
            None if cancelled => Self::Operator,
            None => Self::Budget,
        }
    }
}

/// Settle every unstarted task as cancelled (with the cause of `stop`), end the run with its
/// terminal frame and return the outcome. An unwind task is settled only when the stop kept it
/// from starting (`kept`, spec 03 §unwind guarantee 1's exception): an unwind that ran, or one
/// whose producer never started, keeps no record, as in a run that ends without a stop.
/// In-flight work settled and was counted before this: under the operator's Stop an `mcp:`
/// call in flight was told to cancel and failed `NIKA-CANCEL-001`, under a changed world it
/// was stopped and its task failed `NIKA-SEC-010`, other work completed. A guarded file that
/// `changed` fails the run instead: its terminal frame settles that.
#[allow(clippy::too_many_arguments)] // the wave boundary's own knob set
pub(super) fn abort_unran(
    (wf, kept): (&RawWorkflow, &BTreeSet<String>),
    workflow_name: &str,
    mut records: BTreeMap<String, DataflowTaskRecord>,
    cache_hits: Vec<String>,
    answers: &BTreeMap<String, serde_json::Value>,
    snapshot: &ledger::LedgerSnapshot,
    (stop, changed): (Stop, Option<&crate::RuntimeError>),
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) -> RunOutcome {
    let (cause, note) = match &stop {
        Stop::WorldChanged(_) => (
            nika_dataflow::TerminalCause::WorldChanged,
            "stopped · the world a standing consent record bound changed",
        ),
        Stop::Operator => (
            nika_dataflow::TerminalCause::Operator,
            "cancelled by the operator",
        ),
        Stop::Budget => (
            nika_dataflow::TerminalCause::Budget,
            "budget · --max-cost-usd reached",
        ),
        // The refused task settled as a failure before this: the rest is cancelled after it.
        Stop::Unserved(_) => (
            nika_dataflow::TerminalCause::Upstream,
            "stopped · a finished effect this run cannot serve",
        ),
    };
    for task in &wf.tasks {
        let id = &task.value.id.value;
        let unwind = (task.value.after.iter())
            .any(|(_, pred)| matches!(pred.value, nika_schema::types::AfterPredicate::Unwind));
        if unwind && !kept.contains(id) {
            continue;
        }
        if !records.contains_key(id) {
            // Spec 13 · cancelled with the stop's cause: this task was UNSTARTED when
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
        None => emit_stopped(workflow_name, &stop, told, snapshot, stamper, sink),
    };
    let mut outcome = RunOutcome::new(false, records, BTreeMap::new()).with_settlement(settlement);
    outcome.cache_hits = cache_hits;
    outcome.unused_answers = unused;
    outcome
}

/// The terminal frame of a run a changed world, the operator or the budget stopped, and its
/// settlement.
fn emit_stopped(
    workflow_name: &str,
    stop: &Stop,
    (records, unused): (
        &BTreeMap<String, DataflowTaskRecord>,
        &BTreeMap<String, crate::AnswerUnused>,
    ),
    snapshot: &ledger::LedgerSnapshot,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) -> RunSettlement {
    let (state, run_cause, detail, error) = match stop {
        Stop::WorldChanged(why) => {
            let detail = format!(
                "NIKA-SEC-010 · approval.world_changed · {why} · a standing consent record let a \
                 gate through and the world it bound changed since · in-flight work completed \
                 and was counted (an MCP call in flight was stopped) · unstarted tasks were \
                 cancelled · no unwind started"
            );
            let error = SettlementError::new("NIKA-SEC-010", detail.clone(), None);
            (RunState::Failed, RunCause::Refused, detail, Some(error))
        }
        Stop::Operator => (
            RunState::Cancelled,
            RunCause::Operator,
            "cancelled by the operator — in-flight work settled and was counted (an MCP \
             call in flight is told to cancel) · unstarted tasks were cancelled"
                .to_owned(),
            None,
        ),
        Stop::Budget => {
            let detail = format!(
                "NIKA-1704 · run budget exceeded — spent ${:.6} of ${:.6} (--max-cost-usd) · \
                 in-flight work completed and was counted · unstarted tasks were cancelled",
                snapshot.spent_usd,
                snapshot.budget.unwrap_or(0.0),
            );
            let error = SettlementError::new("NIKA-1704", detail.clone(), None);
            (RunState::Failed, RunCause::Budget, detail, Some(error))
        }
        Stop::Unserved(error) => {
            let detail = format!("{} · {}", error.code, error.message);
            let error = Some(error.clone());
            (RunState::Failed, RunCause::Refused, detail, error)
        }
    };
    let settlement = settlement::settle_run(records, snapshot, state, run_cause, error);
    let mut fields = vec![("workflow", s(workflow_name)), ("detail", s(&detail))];
    fields.extend(crate::unused_answers::field(unused));
    fields.extend(snapshot.closing_fields());
    emit_terminal(stamper, sink, &fields, &settlement);
    settlement
}
