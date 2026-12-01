// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A pause frame carries the settlement so far, the calls the run counted before its gate: the
//! fold takes it as it takes every terminal frame's, and each meter reads it.

use super::*;
use crate::render::{frame, stream_summary, verdict_frame};
use crate::theme::Theme;

const PLAIN: Theme = Theme::new(false, false, false);

/// A run whose seat task `draw` paused at its gate after `before`, the pause frame carrying
/// `spend` beside the gate's own fields.
fn paused_at_a_gate(before: &[Event], spend: &[(&str, Value)]) -> RunView {
    let mut view = RunView::new();
    view.apply(&ev_at(
        EventKind::WorkflowStarted,
        0,
        &[("workflow", s("w"))],
    ));
    for event in before {
        view.apply(event);
    }
    view.apply(&ev_at(
        EventKind::TaskStarted,
        1,
        &[("task", s("draw")), ("note", s("agent · scripted-seat"))],
    ));
    let mut fields = vec![
        ("task", s("draw")),
        ("mode", s("confirm")),
        ("message", s("Edit files")),
    ];
    fields.extend(spend.iter().cloned());
    view.apply(&ev_at(EventKind::WorkflowPaused, 2, &fields));
    view
}

/// The footer meter among `lines`, without the rule that pads it.
fn meter(lines: &[String]) -> Vec<&str> {
    (lines.iter())
        .filter(|line| line.contains(" done · "))
        .map(|line| line.trim_end_matches('─').trim_end())
        .collect()
}

/// A seat turn paused at its gate was one call of unknown cost, and the pause frame says so
/// (`unpriced_calls: 1`, no total): the live frame, the plain close and the quiet headline
/// read `unpriced (1 call)`, never `unmetered`.
#[test]
fn a_pause_frame_with_one_unpriced_call_reads_unpriced_never_unmetered() {
    let view = paused_at_a_gate(
        &[],
        &[
            ("priced_calls", Value::Int(0)),
            ("unpriced_calls", Value::Int(1)),
            ("cost_qualifier", s("unpriced")),
        ],
    );
    assert_eq!(view.paused_task.as_deref(), Some("draw"));
    assert_eq!((view.priced_calls, view.unpriced_calls), (0, 1));
    let expected = "  ── 0/1 done · unpriced (1 call) · elapsed 0.0s";
    assert_eq!(meter(&frame(&view, &PLAIN, 0)), [expected]);
    assert_eq!(meter(&stream_summary(&view, &PLAIN, &[])), [expected]);
    let quiet = verdict_frame(&view, &PLAIN);
    let headline: Vec<&str> = (quiet.iter())
        .filter_map(|line| line.split_once(" w · "))
        .map(|(_, facts)| facts)
        .collect();
    assert_eq!(headline, ["1 task · 0.0s · unpriced (1 call)"]);
}

/// The pause frame's counts are the run's own, so they replace what the fold summed from the
/// task frames: a call the paused task made is on no task frame. A pause frame without counts
/// (an older journal) leaves the fold's sum as it was.
#[test]
fn a_pause_frame_replaces_the_live_sum_and_one_without_counts_leaves_it() {
    let local = [ev_at(
        EventKind::TaskCompleted,
        1,
        &[("task", s("pick")), ("cost_unpriced", s("local_model"))],
    )];
    let counted = paused_at_a_gate(
        &local,
        &[
            ("priced_calls", Value::Int(0)),
            ("unpriced_calls", Value::Int(2)),
        ],
    );
    assert_eq!((counted.priced_calls, counted.unpriced_calls), (0, 2));
    assert_eq!(
        meter(&stream_summary(&counted, &PLAIN, &[])),
        ["  ── 1/2 done · unpriced (2 calls) · elapsed 0.0s"]
    );
    let older = paused_at_a_gate(&local, &[]);
    assert_eq!((older.priced_calls, older.unpriced_calls), (0, 1));
}
