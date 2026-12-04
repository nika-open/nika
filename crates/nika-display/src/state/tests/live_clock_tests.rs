// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The live clock (#2010): a task's frames reach the fold only when it settles, so the stream
//! is mute while it runs and the live frame used to read `elapsed 0.0s` with every task
//! pending. The run verb's timer sets its clock on the view (`Instant` time since the first
//! frame arrived, added to that frame's stamp): the readout and the task the runtime
//! dispatched first move with it, a prompt is never drawn running, and a view that reached its
//! terminal frame reads as if no clock had ever been set.

use std::collections::BTreeSet;

use super::*;
use crate::render::frame;
use crate::theme::Theme;

const PLAIN: Theme = Theme::new(false, false, false);

/// `slow` and `quick` dispatch together, `next` waits for both: all the stream has said is
/// the opening frame and the three schedules, as it has 12 s into a 22 s `nika:wait`.
fn mute_run() -> RunView {
    let mut view = RunView::new();
    view.set_plan(vec![
        vec!["slow".to_owned(), "quick".to_owned()],
        vec!["next".to_owned()],
    ]);
    view.apply(&ev_at(
        EventKind::WorkflowStarted,
        1_000,
        &[("workflow", s("probe"))],
    ));
    for task in ["slow", "quick", "next"] {
        view.apply(&ev_at(
            EventKind::TaskScheduled,
            1_001,
            &[("task", s(task))],
        ));
    }
    view
}

/// One task's whole story, as the runtime delivers it at its settle.
fn settle(view: &mut RunView, task: &str, started: u64, ended: u64) {
    view.apply(&ev_at(
        EventKind::TaskStarted,
        started,
        &[("task", s(task)), ("note", s("invoke · nika:wait"))],
    ));
    view.apply(&ev_at(
        EventKind::TaskCompleted,
        ended,
        &[("task", s(task))],
    ));
}

/// The frame line that names `task` as its row.
fn row_line<'a>(lines: &'a [String], task: &str) -> &'a str {
    lines
        .iter()
        .find(|line| line.split_whitespace().any(|word| word == task))
        .map_or("", String::as_str)
}

fn meter(lines: &[String]) -> &str {
    lines
        .iter()
        .find(|line| line.contains("elapsed"))
        .map_or("", String::as_str)
}

#[test]
fn without_a_clock_the_mute_stream_reads_as_it_always_did() {
    let view = mute_run();
    assert_eq!(view.in_flight(), None, "no clock, no claim");
    let lines = frame(&view, &PLAIN, 0);
    assert!(meter(&lines).contains("elapsed 0.0s"), "{lines:#?}");
}

#[test]
fn the_clock_moves_the_readout_and_draws_the_head_of_the_wave_running() {
    let mut view = mute_run();
    assert!(view.set_live_now(13_000), "an open run takes the clock");
    assert_eq!(view.in_flight(), Some(("slow", 12_000)));

    let lines = frame(&view, &PLAIN, 0);
    assert!(meter(&lines).contains("elapsed 12.0s"), "{lines:#?}");
    let pending = PLAIN.glyph(TaskState::Pending, 0);
    let running = PLAIN.glyph(TaskState::Running, 0);
    let slow = row_line(&lines, "slow");
    assert!(
        slow.contains(&running) && slow.contains("12.0s"),
        "{slow:?}"
    );
    // `quick` may already be done, waiting behind `slow`'s settle: no claim either way.
    let quick = row_line(&lines, "quick");
    assert!(
        quick.contains(&pending) && !quick.contains("12.0s"),
        "{quick:?}"
    );
    let next = row_line(&lines, "next");
    assert!(
        next.contains(&pending),
        "the next wave has not dispatched: {next:?}"
    );
}

#[test]
fn the_next_wave_runs_from_the_last_settle_of_the_one_before() {
    let mut view = mute_run();
    settle(&mut view, "slow", 1_002, 23_000);
    settle(&mut view, "quick", 1_002, 23_001);
    assert!(view.set_live_now(25_001));
    assert_eq!(view.in_flight(), Some(("next", 2_000)));
    let lines = frame(&view, &PLAIN, 0);
    assert!(meter(&lines).contains("elapsed 24.0s"), "{lines:#?}");
}

#[test]
fn the_readout_never_moves_backwards() {
    let mut view = mute_run();
    assert!(view.set_live_now(9_000));
    // A settle stamped before the clock's last reading folds in.
    settle(&mut view, "slow", 1_002, 6_000);
    let lines = frame(&view, &PLAIN, 0);
    assert!(meter(&lines).contains("elapsed 8.0s"), "{lines:#?}");
}

#[test]
fn a_terminal_frame_stops_the_clock_and_the_view_reads_as_folded() {
    let finish = |view: &mut RunView| {
        settle(view, "slow", 1_002, 23_000);
        settle(view, "quick", 1_002, 23_001);
        settle(view, "next", 23_002, 23_010);
        view.apply(&ev_at(
            EventKind::WorkflowCompleted,
            23_011,
            &[("workflow", s("probe"))],
        ));
    };
    let mut clocked = mute_run();
    assert!(clocked.set_live_now(13_000));
    finish(&mut clocked);
    assert!(
        !clocked.set_live_now(99_000),
        "a settled run ignores the clock"
    );
    assert_eq!(clocked.in_flight(), None);

    let mut folded = mute_run();
    finish(&mut folded);
    assert_eq!(
        frame(&clocked, &PLAIN, 0),
        frame(&folded, &PLAIN, 0),
        "a replay renders the same final view"
    );
}

#[test]
fn a_failed_or_paused_run_ignores_the_clock() {
    let mut failed = mute_run();
    failed.apply(&ev_at(
        EventKind::WorkflowFailed,
        2_000,
        &[("workflow", s("probe"))],
    ));
    assert!(!failed.set_live_now(9_000));
    assert_eq!(failed.in_flight(), None);

    let mut paused = mute_run();
    paused.apply(&ev_at(
        EventKind::WorkflowPaused,
        2_000,
        &[("task", s("slow")), ("mode", s("confirm"))],
    ));
    assert!(!paused.set_live_now(9_000));
    assert_eq!(paused.in_flight(), None);
}

/// `confirm` (a `nika:prompt`) and `research` dispatch together. With nothing to bind, the
/// prompt parks the run at the end of its wave without a frame while `research` runs: the clock
/// draws `research` running, never the prompt, and a prompt left alone in its wave is parked,
/// not running.
#[test]
fn a_prompt_at_the_head_of_its_wave_is_never_drawn_running() {
    let mut view = RunView::new();
    view.set_plan(vec![vec!["confirm".to_owned(), "research".to_owned()]]);
    view.set_prompt_tasks(BTreeSet::from(["confirm".to_owned()]));
    view.apply(&ev_at(
        EventKind::WorkflowStarted,
        1_000,
        &[("workflow", s("probe"))],
    ));
    for task in ["confirm", "research"] {
        view.apply(&ev_at(
            EventKind::TaskScheduled,
            1_001,
            &[("task", s(task))],
        ));
    }
    assert!(view.set_live_now(31_000));
    assert_eq!(view.in_flight(), Some(("research", 30_000)));

    let lines = frame(&view, &PLAIN, 0);
    let pending = PLAIN.glyph(TaskState::Pending, 0);
    let running = PLAIN.glyph(TaskState::Running, 0);
    let research = row_line(&lines, "research");
    assert!(
        research.contains(&running) && research.contains("30.0s"),
        "{research:?}"
    );
    let confirm = row_line(&lines, "confirm");
    assert!(
        confirm.contains(&pending) && !confirm.contains("30.0s"),
        "{confirm:?}"
    );

    settle(&mut view, "research", 1_002, 31_000);
    assert!(view.set_live_now(32_000));
    assert_eq!(
        view.in_flight(),
        None,
        "a prompt alone in its wave is parked, not running"
    );
}
