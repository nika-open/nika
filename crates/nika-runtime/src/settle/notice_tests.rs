// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A seat's notices on the terminal frame of every settled shape: a skip, the recovery
//! backstop, an operator's stop, retried attempts and a fan-out, each row naming its attempt and
//! its item's index, the latest 32 kept when more arrived.
#![allow(clippy::unwrap_used, clippy::panic)]

use super::*;
use crate::agent_events::StampedAgentEvent;
use nika_kernel::ai::harness::{HarnessNotice, NoticeSeverity};
use nika_types::resource::Value as Field;
use nika_verb_agent::AgentEvent;

/// A notice titled `title`, stamped with its attempt and its item's index.
fn notice(attempt: u32, iteration: Option<u32>, title: &str) -> StampedAgentEvent {
    StampedAgentEvent {
        attempt,
        iteration,
        event: AgentEvent::HarnessNotice {
            notice: HarnessNotice::new(NoticeSeverity::Warning, title).unwrap(),
        },
    }
}

fn failure() -> TaskErrorRecord {
    TaskErrorRecord::new("NIKA-INFER-001", "the seat refused", false)
}

fn ran(agent_events: Vec<StampedAgentEvent>, result: task::RunResult) -> task::RanTask {
    task::RanTask {
        note: "agent · scripted-seat".into(),
        retries: Vec::new(),
        agent_events,
        decisions: Vec::new(),
        cleanup_declassified: Vec::new(),
        evidence: None,
        duration_ms: 1,
        began_at_ns: None,
        items: None,
        usage: None,
        result,
    }
}

/// The run settled: its terminal frame of `kind`.
fn frame_of(run: task::RanTask, kind: EventKind) -> nika_event::Event {
    let mut ok = true;
    let mut sink = crate::VecSink::new();
    let _ = settle_ran(
        "ask",
        run,
        None,
        &nika_cap::Integrity::trusted(),
        &[],
        None,
        &mut ok,
        &mut crate::DeterministicStamper::new(),
        &mut sink,
    );
    (sink.into_events().into_iter())
        .find(|event| event.kind == kind)
        .unwrap_or_else(|| panic!("no {kind:?} frame"))
}

/// The run settled: the terminal frame of `kind`, its notice count and its rows.
fn settled(run: task::RanTask, kind: EventKind) -> (Option<i64>, Option<serde_json::Value>) {
    let frame = frame_of(run, kind);
    let value = |name: &str| {
        frame
            .fields
            .iter()
            .find(|f| f.key == name)
            .map(|f| &f.value)
    };
    let count = match value("seat_notice_count") {
        Some(Field::Int(n)) => Some(*n),
        _ => None,
    };
    let rows = match value("seat_notices") {
        Some(Field::String(raw)) => Some(serde_json::from_str(raw).unwrap()),
        _ => None,
    };
    (count, rows)
}

fn row(attempt: u32, title: &str) -> serde_json::Value {
    serde_json::json!({"attempt": attempt, "severity": "warning", "title": title})
}

/// `on_error: skip`: the skip frame records the notices of the attempt it skipped.
#[test]
fn a_skipped_task_records_its_seat_notices() {
    let run = ran(
        vec![notice(1, None, "PreToolUse hook failed")],
        task::RunResult::SkippedWithError {
            error: failure(),
            cost_usd: None,
            cost_unpriced: None,
            child: None,
        },
    );
    let (count, rows) = settled(run, EventKind::TaskSkipped);
    assert_eq!(count, Some(1));
    assert_eq!(
        rows,
        Some(serde_json::json!([row(1, "PreToolUse hook failed")]))
    );
}

/// The recovery backstop settles its failure with the run's receipt, notices included.
#[test]
fn the_recovery_backstop_records_its_seat_notices() {
    let pending = crate::recover::PendingRecovery {
        failed: task::FailedOutcome::new(failure(), None, None, None),
        render_error: TaskErrorRecord::new("NIKA-VAR-001", "unresolved reference", false),
        awaiting: std::collections::BTreeSet::from(["ghost".to_owned()]),
        with_ns: std::collections::BTreeMap::new(),
    };
    let run = ran(
        vec![notice(1, None, "Model fallback")],
        task::RunResult::PendingRecovery(Box::new(pending)),
    );
    let (count, rows) = settled(run, EventKind::TaskFailed);
    assert_eq!(count, Some(1));
    assert_eq!(rows, Some(serde_json::json!([row(1, "Model fallback")])));
}

/// The recovery backstop's frame carries the run's usage receipt too: the tokens the seat
/// reported beside its notices.
#[test]
fn the_recovery_backstop_carries_the_usage_receipt() {
    let pending = crate::recover::PendingRecovery {
        failed: task::FailedOutcome::new(failure(), None, None, None),
        render_error: TaskErrorRecord::new("NIKA-VAR-001", "unresolved reference", false),
        awaiting: std::collections::BTreeSet::from(["ghost".to_owned()]),
        with_ns: std::collections::BTreeMap::new(),
    };
    let mut run = ran(
        vec![notice(1, None, "Model fallback")],
        task::RunResult::PendingRecovery(Box::new(pending)),
    );
    run.usage = Some(Box::new(crate::usage::UsageSplit {
        input: 1_200,
        output: 340,
        ..Default::default()
    }));
    let frame = frame_of(run, EventKind::TaskFailed);
    let tokens: Vec<(&str, &Field)> = (frame.fields.iter())
        .filter(|f| f.key.starts_with("tokens_"))
        .map(|f| (f.key.as_str(), &f.value))
        .collect();
    assert_eq!(
        tokens,
        [
            ("tokens_in", &Field::Int(1_200)),
            ("tokens_out", &Field::Int(340))
        ]
    );
}

/// An operator's stop records the notices the seat sent before it.
#[test]
fn a_cancelled_task_records_its_seat_notices() {
    let stopped = task::FailedOutcome::new(failure(), None, None, None);
    let run = ran(
        vec![notice(1, None, "Task stopped by user")],
        task::RunResult::OperatorCancelled(Box::new(stopped)),
    );
    let (count, rows) = settled(run, EventKind::TaskCancelled);
    assert_eq!(count, Some(1));
    assert_eq!(
        rows,
        Some(serde_json::json!([row(1, "Task stopped by user")]))
    );
}

/// Retried attempts: every attempt's notices, each row naming its attempt.
#[test]
fn a_retried_task_records_the_notices_of_every_attempt() {
    let run = ran(
        vec![
            notice(1, None, "Rate limited"),
            notice(2, None, "Model fallback"),
        ],
        task::RunResult::Failed {
            error: failure(),
            cost_usd: None,
            cost_unpriced: None,
            access: None,
            access_refused: None,
            child: None,
        },
    );
    let (count, rows) = settled(run, EventKind::TaskFailed);
    assert_eq!(count, Some(2));
    assert_eq!(
        rows,
        Some(serde_json::json!([
            row(1, "Rate limited"),
            row(2, "Model fallback")
        ]))
    );
}

/// A fan-out: each row names the item it came from.
#[test]
fn a_fan_out_records_each_notice_with_its_item() {
    let run = ran(
        vec![
            notice(1, Some(0), "Context compacted"),
            notice(1, Some(3), "Model rerouted"),
        ],
        task::RunResult::Success {
            value: serde_json::json!(["a", "b"]),
            tokens: None,
            recovered_from: None,
            recover_identity: None,
            warning: None,
            child: None,
            cost_usd: None,
            cost_unpriced: None,
            model: None,
            access: None,
        },
    );
    let (count, rows) = settled(run, EventKind::TaskCompleted);
    assert_eq!(count, Some(2));
    assert_eq!(
        rows,
        Some(serde_json::json!([
            {"attempt": 1, "iteration": 0, "severity": "warning", "title": "Context compacted"},
            {"attempt": 1, "iteration": 3, "severity": "warning", "title": "Model rerouted"}
        ]))
    );
}

/// Past 32 the frame keeps the latest 32, in arrival order, and counts every one.
#[test]
fn past_32_notices_the_frame_keeps_the_latest() {
    let events = (1..=40)
        .map(|n| notice(1, None, &format!("notice {n}")))
        .collect();
    let run = ran(
        events,
        task::RunResult::Failed {
            error: failure(),
            cost_usd: None,
            cost_unpriced: None,
            access: None,
            access_refused: None,
            child: None,
        },
    );
    let (count, rows) = settled(run, EventKind::TaskFailed);
    assert_eq!(count, Some(40));
    let titles: Vec<serde_json::Value> = (9..=40).map(|n| row(1, &format!("notice {n}"))).collect();
    assert_eq!(rows, Some(serde_json::Value::Array(titles)));
}
