// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The live clock's terminal contract (#2010): the operator's cancel stops the timer and the
//! frame says so, the wire map draws the task the clock names, stamps of their own time base
//! never drive the clock, and a screen that cannot redraw in place gets no timer repaint.

use nika_event::EventKind;
use nika_types::resource::{KeyValue, Value};

use super::*;
use crate::demo;
use crate::display::theme::ROUNDTRIP;

/// One frame at `ms`, naming `task` when it has one.
fn at(kind: EventKind, ms: u64, task: Option<&str>) -> Event {
    let event = demo::bare_event(kind, ms);
    match task {
        Some(t) => event.with_field(KeyValue::new("task", Value::String(t.to_owned()))),
        None => event,
    }
}

/// `slow` and `quick` dispatched together at 1 000 ms; the stream has said nothing since.
fn mute_fold(theme: Theme) -> FoldSink<Vec<u8>> {
    let mut fold = FoldSink::new(Vec::new(), theme, RenderMode::Live);
    fold.set_plan(vec![vec!["slow".to_owned(), "quick".to_owned()]]);
    fold.emit(at(EventKind::WorkflowStarted, 1_000, None));
    fold.emit(at(EventKind::TaskScheduled, 1_001, Some("slow")));
    fold.emit(at(EventKind::TaskScheduled, 1_001, Some("quick")));
    fold
}

fn painted_since(fold: &FoldSink<Vec<u8>>, from: usize) -> String {
    String::from_utf8_lossy(&fold.writer[from..]).into_owned()
}

/// Every `elapsed N.Ns` reading, in paint order.
fn readouts(painted: &str) -> Vec<f64> {
    painted
        .split("elapsed ")
        .skip(1)
        .filter_map(|rest| rest.split('s').next()?.parse().ok())
        .collect()
}

/// The listener prints its Ctrl-C notice below the frame; a timer redraw climbs the frame's
/// own height from one line lower and clears the notice within 100 ms. Once the operator asks,
/// the timer stays still, and every event repaint until the terminal frame ends on the
/// `cancelling` line, so a cleared notice still leaves the screen saying so.
#[test]
fn a_cancel_stops_the_timer_and_the_frame_says_cancelling() {
    let mut fold = mute_fold(Theme::new(false, false, true)); // animated: ten beats a second
    let cancel = CancelCtx::new();
    fold.set_cancel(cancel.clone());

    let mute = fold.writer.len();
    fold.spin_at(2_000);
    let before = painted_since(&fold, mute);
    assert!(
        before.contains("elapsed 1.0s") && !before.contains(CANCELLING),
        "{before:?}"
    );

    cancel.cancel();
    let asked = fold.writer.len();
    fold.spin_at(2_100);
    fold.spin_at(3_100);
    assert_eq!(
        fold.writer.len(),
        asked,
        "no timer repaint once the operator asked to cancel"
    );

    fold.emit(at(EventKind::TaskCompleted, 5_000, Some("slow")));
    let settled = painted_since(&fold, asked);
    let notice = format!("  {CANCELLING}");
    assert!(
        settled.lines().any(|line| line == notice),
        "an event repaint while cancelling ends on the notice: {settled:?}"
    );

    let open = fold.writer.len();
    fold.emit(at(EventKind::WorkflowCancelled, 5_002, None));
    let closed = painted_since(&fold, open);
    assert!(
        !closed.contains(CANCELLING),
        "the terminal frame's own card speaks: {closed:?}"
    );
}

/// Every live `nika run` draws the sink's wire map, never the frame's own map line: the task
/// the clock draws running in the rows below must not read as pending in the map above.
#[test]
fn the_wire_map_draws_the_task_the_clock_names_running() {
    let yaml = "nika: live-clock\npermits:\n  tools: [\"nika:wait\", \"nika:jq\"]\ntasks:\n  slow:\n    invoke: { tool: \"nika:wait\", args: { duration: \"4s\" } }\n  quick:\n    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n";
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    let mut theme = Theme::new(false, false, false);
    theme.accents = true; // the interactive surface: the sink draws the wire map
    let mut fold = FoldSink::new(Vec::new(), theme, RenderMode::Live);
    fold.set_map(
        crate::verbs::graph::project(&wf, &report),
        report.waves.clone(),
    );
    fold.set_plan(vec![vec!["slow".to_owned(), "quick".to_owned()]]);
    fold.emit(at(EventKind::WorkflowStarted, 1_000, None));
    fold.emit(at(EventKind::TaskScheduled, 1_001, Some("slow")));
    fold.emit(at(EventKind::TaskScheduled, 1_001, Some("quick")));

    fold.spin_at(13_000);
    assert_eq!(fold.view().in_flight(), Some(("slow", 12_000)));
    let map = fold.living_map().expect("the wire law draws one wave");
    assert!(
        map.contains(&format!("{} slow", ROUNDTRIP[0])),
        "the task the clock names spins in the map: {map:?}"
    );
    assert!(
        map.contains("· quick"),
        "its sibling stays drawn pending: {map:?}"
    );
}

/// `run.entropy: none | seeded` stamps 10 ms per event whatever the time: `Instant` time added
/// to the first stamp ran the readout to 20 s, then the settle's folded span dropped it back to
/// 0.0 s. With the clock off the readout only ever shows the folded span, so it never steps
/// backwards, and no task is drawn running.
#[test]
fn deterministic_stamps_never_drive_the_live_clock() {
    let theme = Theme::new(false, false, false);
    let mut fold = FoldSink::new(Vec::new(), theme, RenderMode::Live);
    fold.set_live_clock(false);
    fold.set_plan(vec![vec!["slow".to_owned(), "quick".to_owned()]]);
    fold.emit(at(EventKind::WorkflowStarted, 10, None));
    fold.emit(at(EventKind::TaskScheduled, 20, Some("slow")));
    fold.emit(at(EventKind::TaskScheduled, 30, Some("quick")));

    let mute = fold.writer.len();
    fold.spin_at(20_010); // 20 s of real time after the first frame
    assert_eq!(fold.writer.len(), mute, "no clock, no timer repaint");
    assert_eq!(fold.view().in_flight(), None, "no clock, no claim");

    fold.emit(at(EventKind::TaskCompleted, 40, Some("slow")));
    fold.emit(at(EventKind::TaskCompleted, 50, Some("quick")));
    fold.emit(at(EventKind::WorkflowCompleted, 60, None));
    let painted = String::from_utf8_lossy(&fold.writer).into_owned();
    let readings = readouts(&painted);
    assert!(
        !readings.is_empty() && readings.windows(2).all(|pair| pair[0] <= pair[1]),
        "the readout never steps backwards: {readings:?}"
    );
    assert!(!painted.contains("elapsed 20.0s"), "{painted:?}");
}

/// `TERM=dumb` has no cursor motion, and a frame taller than the window cannot be redrawn in
/// place: a timer redraw there appends a whole frame (or pushes the overflow into the
/// scrollback) ten times a second. The timer stays still; an event repaints as it always did.
#[test]
fn a_screen_that_cannot_redraw_in_place_gets_no_timer_repaint() {
    let refusing = [
        Screen {
            dumb: true,
            rows: unknown_rows,
        },
        Screen {
            dumb: false,
            rows: || Some(3),
        },
    ];
    for screen in refusing {
        let mut fold = mute_fold(Theme::new(false, false, true));
        fold.set_screen(screen);
        let mute = fold.writer.len();
        fold.spin_at(13_000);
        assert_eq!(fold.writer.len(), mute, "no timer repaint: {screen:?}");
        fold.emit(at(EventKind::TaskCompleted, 14_000, Some("quick")));
        assert!(
            fold.writer.len() > mute,
            "an event still repaints: {screen:?}"
        );
    }

    // A window that holds the frame takes the timer's redraw.
    let mut fold = mute_fold(Theme::new(false, false, true));
    fold.set_screen(Screen {
        dumb: false,
        rows: || Some(200),
    });
    let mute = fold.writer.len();
    fold.spin_at(13_000);
    assert!(
        painted_since(&fold, mute).contains("elapsed 12.0s"),
        "a frame the window holds is redrawn"
    );
}
