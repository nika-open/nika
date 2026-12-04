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
            size: unknown_size,
        },
        Screen {
            dumb: false,
            size: || Some((200, 3)),
        },
        // A narrow pane (a tmux split, an IDE panel) wraps the rows' notes and timers.
        Screen {
            dumb: false,
            size: || Some((60, 200)),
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
        size: || Some((200, 200)),
    });
    let mute = fold.writer.len();
    fold.spin_at(13_000);
    assert!(
        painted_since(&fold, mute).contains("elapsed 12.0s"),
        "a frame the window holds is redrawn"
    );
}

/// The window holds a frame row for row only with more rows than the frame's lines: the
/// cursor climbs `lines` rows from the row below the frame, so a window exactly as tall as
/// the frame would scroll its first line away on each redraw.
#[test]
fn the_window_must_be_one_row_taller_than_the_frame() {
    assert!(
        !holds_frame(Some((120, 12)), 12, 40),
        "as tall as the frame: refused"
    );
    assert!(
        holds_frame(Some((120, 13)), 12, 40),
        "one row taller: redrawn"
    );
    assert!(
        holds_frame(None, 500, 500),
        "an unknown size refuses nothing"
    );
}

/// A line wider than the window wraps into a row the frame does not count, and below 80
/// columns the rows' notes and timers wrap: either refuses the timer's redraw.
#[test]
fn a_window_narrower_than_eighty_columns_or_than_the_widest_line_is_refused() {
    assert!(!holds_frame(Some((60, 200)), 12, 40), "a narrow pane");
    assert!(
        !holds_frame(Some((79, 200)), 12, 40),
        "one column short of 80"
    );
    assert!(
        holds_frame(Some((80, 200)), 12, 80),
        "80 columns, a line as wide"
    );
    assert!(
        !holds_frame(Some((100, 200)), 12, 101),
        "a line one cell wider"
    );
    assert!(
        holds_frame(Some((100, 200)), 12, 100),
        "a line exactly as wide"
    );
}

/// The window's columns for [`a_tick_that_would_wrap_the_frame_is_not_painted_in_place`]: a
/// screen's size is a plain function, so the test sets the width it reads here.
static COLUMNS: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// One running task whose row is wide enough that the row, with its timer, is the frame's
/// widest line, at `at_ms` on a screen of `screen`.
fn wide_fold_at(screen: Screen, at_ms: i64) -> FoldSink<Vec<u8>> {
    let task = format!("render-{}", "x".repeat(72));
    let mut fold = FoldSink::new(Vec::new(), Theme::new(false, false, true), RenderMode::Live);
    fold.set_screen(screen);
    fold.set_plan(vec![vec![task.clone()]]);
    fold.emit(at(EventKind::WorkflowStarted, 1_000, None));
    fold.emit(at(EventKind::TaskScheduled, 1_001, Some(&task)));
    fold.spin_at(at_ms);
    fold
}

/// A timer column that gains a digit (`9.5s` → `10.6s`) widens the frame by one cell. In a
/// window exactly as wide as the frame before the tick, that tick would wrap a line the
/// cursor never climbs back over: the beat judges the frame it would paint, and does not
/// paint it in place. One column more and the same beat is painted.
#[test]
fn a_tick_that_would_wrap_the_frame_is_not_painted_in_place() {
    let unknown = Screen {
        dumb: false,
        size: unknown_size,
    };
    let before = wide_fold_at(unknown, 10_500).last_width;
    let after = wide_fold_at(unknown, 11_600).last_width;
    assert!(
        before >= 80,
        "the scenario needs a frame of 80 columns or more"
    );
    assert_eq!(after, before + 1, "the timer column gains one cell");

    let exact = Screen {
        dumb: false,
        size: || Some((COLUMNS.load(std::sync::atomic::Ordering::Relaxed), 200)),
    };
    for (columns, painted) in [(before, false), (after, true)] {
        let columns = u16::try_from(columns).expect("a frame narrower than u16");
        COLUMNS.store(columns, std::sync::atomic::Ordering::Relaxed);
        let mut fold = wide_fold_at(exact, 10_500);
        assert_eq!(
            fold.last_width, before,
            "painted at 9.5 s in {columns} columns"
        );
        let (lines, quiet) = (fold.last_lines, fold.writer.len());
        fold.spin_at(11_600);
        if painted {
            // Redrawn in place: climb the frame on screen, clear, paint the wider frame.
            let frame = painted_since(&fold, quiet);
            assert!(
                frame.starts_with(&format!("\x1b[?2026h\x1b[{lines}A\x1b[0J")),
                "{frame:?}"
            );
            assert!(frame.contains("10.6s"), "{frame:?}");
            assert_eq!(
                fold.last_width, after,
                "the next climb reads the wider frame"
            );
        } else {
            assert_eq!(fold.writer.len(), quiet, "{columns} columns: no repaint");
            assert_eq!(
                (fold.last_lines, fold.last_width),
                (lines, before),
                "the next climb still reads the frame on screen"
            );
        }
    }
}

/// The widest line is measured in cells, without the theme's escapes: a coloured frame is
/// exactly as wide as its plain twin.
#[test]
fn the_frame_width_counts_cells_not_escapes() {
    let plain = mute_fold(Theme::new(false, false, false));
    let coloured = mute_fold(Theme::new(true, false, false));
    assert_ne!(
        painted_since(&coloured, 0),
        painted_since(&plain, 0),
        "the coloured frame carries its escapes"
    );
    assert!(plain.last_width > 0, "the frame was measured");
    assert_eq!(coloured.last_width, plain.last_width);
}

/// The measured width is pinned against a count made without `painted_width`: the plain
/// frame's last paint, after its clear sequence, counted in characters, every glyph of the
/// plain frame taking one cell.
#[test]
fn the_widest_line_matches_an_independent_count() {
    let plain = mute_fold(Theme::new(false, false, false));
    let painted = painted_since(&plain, 0);
    let last = (painted.rsplit("\x1b[0J").next())
        .expect("a frame")
        .replace("\x1b[?2026l", "");
    assert!(!last.contains('\x1b'), "the plain frame carries no escape");
    let counted = (last.lines())
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0);
    assert!(counted > 0, "the frame has text");
    assert_eq!(plain.last_width, counted);
}

/// `TERM` set to `dumb`, empty or unset names no terminal a timer repaint can trust.
#[test]
fn an_unset_or_empty_term_counts_as_dumb() {
    assert!(dumb_term(None));
    assert!(dumb_term(Some("")));
    assert!(dumb_term(Some("dumb")));
    assert!(!dumb_term(Some("xterm-256color")));
    assert!(!dumb_term(Some("tmux-256color")));
}

/// #2041 · the rows a frame takes: one per line, `ceil(width / columns)` for a line the window
/// wraps, one for a line exactly as wide as the window; an unknown window counts lines.
#[test]
fn a_frame_takes_one_row_per_line_and_more_for_a_wrapped_one() {
    let lines: Vec<String> = [80, 81, 0, 160, 161]
        .iter()
        .map(|cells| "x".repeat(*cells))
        .collect();
    assert_eq!(rows_taken(&lines, Some((80, 24))), 1 + 2 + 1 + 2 + 3);
    assert_eq!(rows_taken(&lines, None), 5);
    // Colour escapes take no cell, a wide glyph takes two.
    let painted = vec![format!("\x1b[2m{}\x1b[0m", "任".repeat(41))];
    assert_eq!(rows_taken(&painted, Some((80, 24))), 2);
}

/// The window [`a_redraw_climbs_the_rows_a_wrapped_frame_took`] reads (its own, so no other
/// test's window moves under it).
static CLIMB_COLUMNS: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// #2041 · in a window exactly as wide as the 9.5 s frame, the tick at 10 s is refused and the
/// next event paints the wider frame anyway, wrapping its widest line into a second row. The
/// redraw after it climbs that row too, and clears the whole frame.
#[test]
fn a_redraw_climbs_the_rows_a_wrapped_frame_took() {
    let unknown = Screen {
        dumb: false,
        size: unknown_size,
    };
    let before = wide_fold_at(unknown, 10_500).last_width;
    let columns = u16::try_from(before).expect("a frame narrower than u16");
    CLIMB_COLUMNS.store(columns, std::sync::atomic::Ordering::Relaxed);
    let exact = Screen {
        dumb: false,
        size: || {
            Some((
                CLIMB_COLUMNS.load(std::sync::atomic::Ordering::Relaxed),
                200,
            ))
        },
    };
    let mut fold = wide_fold_at(exact, 10_500);
    let lines = fold.last_lines;
    assert_eq!(
        fold.last_rows, lines,
        "the 9.5 s frame fits: one row per line"
    );

    // An event repaint paints the frame it brings: at 10.6 s it is one cell wider.
    assert!(fold.view.set_live_now(11_600), "the run is still open");
    fold.repaint().expect("a Vec writer takes the frame");
    assert_eq!(fold.last_width, before + 1);
    assert_eq!(
        fold.last_rows,
        lines + 1,
        "its widest line wrapped into a second row"
    );

    let from = fold.writer.len();
    fold.repaint().expect("a Vec writer takes the frame");
    let redraw = painted_since(&fold, from);
    assert!(
        redraw.starts_with(&format!("\x1b[?2026h\x1b[{}A\x1b[0J", lines + 1)),
        "the redraw climbs every row the wrapped frame took: {redraw:?}"
    );
}
