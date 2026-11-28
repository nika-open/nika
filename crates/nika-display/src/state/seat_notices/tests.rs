// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat task's notices folded from its terminal frame and printed in both registers: the live
//! frame and the plain summary.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use nika_event::EventKind;
use nika_types::resource::{KeyValue, Value};

use crate::render::{frame, stream_summary};
use crate::state::RunView;
use crate::theme::Theme;

const UNICODE: Theme = Theme::new(false, false, false);
const ASCII: Theme = Theme::new(false, true, false);
const COLOR: Theme = Theme::new(true, false, false);

const AUTO: &str = "  \u{26a0} ask \u{b7} seat warning \u{b7} Auto mode unavailable \u{b7} The \
                    selected model does not support Auto mode; using Accept edits instead.";
const COMPACTED: &str = "  \u{b7} ask \u{b7} seat info \u{b7} Context compacted \u{b7} \
                         Conversation compacted to fit the model's context window.";

/// [`AUTO`] as the live frame prints it: cut to the frame's 80 columns, its marker included.
const AUTO_LIVE: &str = "  \u{26a0} ask \u{b7} seat warning \u{b7} Auto mode unavailable \u{b7} \
                         The selected model does not su\u{2026}";
/// [`COMPACTED`] as the live frame prints it.
const COMPACTED_LIVE: &str = "  \u{b7} ask \u{b7} seat info \u{b7} Context compacted \u{b7} \
                              Conversation compacted to fit the mod\u{2026}";

fn event(kind: EventKind, ms: u64, fields: &[(&str, Value)]) -> nika_event::Event {
    let mut event = crate::demo::bare_event(kind, ms);
    for (key, value) in fields {
        event = event.with_field(KeyValue::new(*key, value.clone()));
    }
    event
}

fn s(text: &str) -> Value {
    Value::String(text.to_owned())
}

/// A run of one seat task `ask` that settles as `terminal` with `fields` beside its id.
fn run(terminal: EventKind, fields: &[(&str, Value)]) -> RunView {
    run_as("ask", terminal, fields)
}

/// A run of one seat task `id` that settles as `terminal` with `fields` beside its id.
fn run_as(id: &str, terminal: EventKind, fields: &[(&str, Value)]) -> RunView {
    let mut view = RunView::new();
    view.apply(&event(
        EventKind::WorkflowStarted,
        0,
        &[("workflow", s("w"))],
    ));
    view.apply(&event(
        EventKind::TaskStarted,
        1,
        &[("task", s(id)), ("note", s("agent \u{b7} scripted-seat"))],
    ));
    let mut all = vec![("task", s(id))];
    all.extend(fields.iter().cloned());
    view.apply(&event(terminal, 2, &all));
    let end = if matches!(terminal, EventKind::TaskFailed | EventKind::TaskCancelled) {
        EventKind::WorkflowFailed
    } else {
        EventKind::WorkflowCompleted
    };
    view.apply(&event(end, 3, &[]));
    view
}

/// The two measured notices: Claude Code's Auto mode warning and Codex's compaction.
fn measured() -> Vec<(&'static str, Value)> {
    let notices = serde_json::json!([
        {"severity": "warning", "title": "Auto mode unavailable", "description":
            "The selected model does not support Auto mode; using Accept edits instead."},
        {"severity": "info", "title": "Context compacted", "description":
            "Conversation compacted to fit the model's context window."}
    ]);
    vec![
        ("seat_notice_count", Value::Int(2)),
        ("seat_notices", s(&notices.to_string())),
    ]
}

/// Every printed line of both registers.
fn printed(view: &RunView, theme: Theme) -> (Vec<String>, Vec<String>) {
    (frame(view, &theme, 0), stream_summary(view, &theme, &[]))
}

/// A completed seat task prints one line per notice in the live frame and in the plain
/// summary: the task, that it is the seat's, the severity, the title, then the description,
/// cut to the frame's width in the live frame and whole in the plain summary.
#[test]
fn a_completed_task_prints_its_notices_in_both_registers() {
    let view = run(EventKind::TaskCompleted, &measured());
    let (live, plain) = printed(&view, UNICODE);
    let notices = |lines: &[String]| -> Vec<String> {
        (lines.iter())
            .filter(|l| l.contains(" seat "))
            .cloned()
            .collect()
    };
    assert_eq!(notices(&live), [AUTO_LIVE, COMPACTED_LIVE]);
    assert_eq!(notices(&plain), [AUTO, COMPACTED]);
    let (live, plain) = printed(&view, ASCII);
    for lines in [&live, &plain] {
        let marks: Vec<&str> = (lines.iter())
            .filter(|l| l.contains(" seat "))
            .map(|l| &l[..4])
            .collect();
        assert_eq!(marks, ["  ! ", "  - "], "ASCII marks");
    }
}

/// `warning` and `error` speak in the warn role, `info` and `other` in the quiet one.
#[test]
fn loud_notices_take_the_warn_role_and_the_others_stay_quiet() {
    let view = run(EventKind::TaskCompleted, &measured());
    let live = frame(&view, &COLOR, 0);
    let notices: Vec<String> = live.into_iter().filter(|l| l.contains("mseat ")).collect();
    let painted = |line: &str, sgr: &str| {
        let (mark, words) = line[2..].split_once(" ask \u{b7} ").expect("a notice line");
        format!("  \x1b[{sgr}m{mark}\x1b[0m ask \u{b7} \x1b[{sgr}m{words}\x1b[0m")
    };
    assert_eq!(
        notices,
        [painted(AUTO_LIVE, "33"), painted(COMPACTED_LIVE, "2")]
    );
}

/// A failed seat task prints the notices its seat surfaced, where an `error` notice matters
/// most.
#[test]
fn a_failed_task_prints_its_notices_too() {
    let notices = serde_json::json!([{"severity": "error", "title": "PreToolUse hook failed",
        "description": "exit status 2"}]);
    let view = run(
        EventKind::TaskFailed,
        &[
            ("detail", s("NIKA-INFER-001 \u{b7} stop reason `refusal`")),
            ("seat_notice_count", Value::Int(1)),
            ("seat_notices", s(&notices.to_string())),
        ],
    );
    let expected =
        "  \u{26a0} ask \u{b7} seat error \u{b7} PreToolUse hook failed \u{b7} exit status 2";
    let (live, plain) = printed(&view, UNICODE);
    for lines in [&live, &plain] {
        assert_eq!(
            lines.iter().filter(|l| *l == expected).count(),
            1,
            "{lines:#?}"
        );
    }
}

/// A task skipped once its seat had run (a failure its policy skips) prints the notices its
/// seat surfaced, in both registers.
#[test]
fn a_skipped_task_prints_its_notices_too() {
    let notices = serde_json::json!([{"severity": "error", "title": "PreToolUse hook failed",
        "description": "exit status 2"}]);
    let view = run(
        EventKind::TaskSkipped,
        &[
            ("seat_notice_count", Value::Int(1)),
            ("seat_notices", s(&notices.to_string())),
        ],
    );
    let expected =
        "  \u{26a0} ask \u{b7} seat error \u{b7} PreToolUse hook failed \u{b7} exit status 2";
    let (live, plain) = printed(&view, UNICODE);
    for lines in [&live, &plain] {
        let notices: Vec<&String> = lines.iter().filter(|l| l.contains(" seat ")).collect();
        assert_eq!(notices, [expected]);
    }
}

/// A task the operator stopped prints the notices its seat surfaced before the stop.
#[test]
fn a_cancelled_task_prints_its_notices_too() {
    let mut fields = measured();
    fields.push(("note", s("cancelled by the operator")));
    let view = run(EventKind::TaskCancelled, &fields);
    let (live, plain) = printed(&view, UNICODE);
    for (lines, expected) in [
        (&live, [AUTO_LIVE, COMPACTED_LIVE]),
        (&plain, [AUTO, COMPACTED]),
    ] {
        let notices: Vec<&String> = lines.iter().filter(|l| l.contains(" seat ")).collect();
        assert_eq!(notices, expected);
    }
}

/// Past three lines a task prints one more line saying how many more notices arrived, counted
/// from `seat_notice_count` (here twenty, five listed), and that the trace lists at most 32: in
/// fewer words in the live frame, where the line must fit.
#[test]
fn past_three_lines_one_line_says_how_many_more() {
    let rows: Vec<serde_json::Value> = (1..=5)
        .map(|n| serde_json::json!({"severity": "info", "title": format!("Notice {n}")}))
        .collect();
    let view = run(
        EventKind::TaskCompleted,
        &[
            ("seat_notice_count", Value::Int(20)),
            (
                "seat_notices",
                s(&serde_json::Value::Array(rows).to_string()),
            ),
        ],
    );
    let (live, plain) = printed(&view, UNICODE);
    for (lines, more) in [
        (&live, "at least 17 more \u{b7} the trace lists at most 32"),
        (
            &plain,
            "at least 17 more seat notices arrived \u{b7} the trace lists at most 32",
        ),
    ] {
        let notices: Vec<&String> = (lines.iter())
            .filter(|l| l.contains(" seat") || l.contains("at least"))
            .collect();
        assert_eq!(
            notices,
            [
                "  \u{b7} ask \u{b7} seat info \u{b7} Notice 1",
                "  \u{b7} ask \u{b7} seat info \u{b7} Notice 2",
                "  \u{b7} ask \u{b7} seat info \u{b7} Notice 3",
                &format!("  \u{b7} ask \u{b7} {more}"),
            ]
        );
    }
}

/// A frame without notices prints no notice line, and a new attempt forgets the notices of
/// the one before.
#[test]
fn no_notice_no_line_and_a_new_attempt_starts_clean() {
    let view = run(EventKind::TaskCompleted, &[("output", s("\"done\""))]);
    let (live, plain) = printed(&view, UNICODE);
    assert!(!live.iter().chain(&plain).any(|l| l.contains(" seat ")));
    assert_eq!(view.rows()[0].seat_notices, None);
    let mut view = run(EventKind::TaskCompleted, &measured());
    assert!(view.rows()[0].seat_notices.is_some());
    view.apply(&event(EventKind::TaskStarted, 4, &[("task", s("ask"))]));
    assert_eq!(
        view.rows()[0].seat_notices,
        None,
        "a new attempt starts clean"
    );
}

/// The notices never take the warning slot: an agent row that answered empty still says so
/// beside its notices.
#[test]
fn notices_leave_the_empty_answer_caution_in_place() {
    let mut fields = measured();
    fields.push(("output", s("\"\"")));
    let view = run(EventKind::TaskCompleted, &fields);
    assert_eq!(view.rows()[0].warning, None);
    let (live, plain) = printed(&view, UNICODE);
    for (lines, auto) in [(&live, AUTO_LIVE), (&plain, AUTO)] {
        assert!(
            lines
                .iter()
                .any(|l| l.ends_with("ask \u{b7} answered empty")),
            "{lines:#?}"
        );
        assert!(lines.iter().any(|l| l == auto), "{lines:#?}");
    }
}

/// A hand-made frame is never trusted: words that hold a control character, an escape, a line
/// break or a direction override, words past the record's bounds, a title that is not text or
/// is missing, and fields that are not the expected JSON print nothing of themselves, never
/// panic, and still count in the line that says how many the trace records.
#[test]
fn a_hand_made_frame_prints_nothing_unsafe() {
    let rows = serde_json::json!([
        {"severity": "warning", "title": "Safe title"},
        {"severity": "warning", "title": "Clear\u{1b}[2J screen"},
        {"severity": "error", "title": "Two\nlines"},
        {"severity": "info", "title": "Reversed \u{202e}txet"},
        {"severity": "info", "title": "t".repeat(257)},
        {"severity": "info", "title": "Fine", "description": "d".repeat(1_001)},
        {"severity": "info", "title": 7},
        {"severity": "\u{1b}[31m", "description": "no title"},
        "not an object"
    ]);
    let view = run(
        EventKind::TaskCompleted,
        &[
            ("seat_notice_count", Value::Int(9)),
            ("seat_notices", s(&rows.to_string())),
        ],
    );
    let (live, plain) = printed(&view, UNICODE);
    for (lines, more) in [
        (&live, "at least 8 more \u{b7} the trace lists at most 32"),
        (
            &plain,
            "at least 8 more seat notices arrived \u{b7} the trace lists at most 32",
        ),
    ] {
        let notices: Vec<&String> = (lines.iter())
            .filter(|l| l.contains(" seat") || l.contains("at least"))
            .collect();
        assert_eq!(
            notices,
            [
                "  \u{26a0} ask \u{b7} seat warning \u{b7} Safe title",
                &format!("  \u{b7} ask \u{b7} {more}"),
            ]
        );
        for line in lines {
            assert!(!line.chars().any(char::is_control), "{line:?}");
            assert!(!line.contains('\u{202e}'), "{line:?}");
        }
    }
    for (count, listed) in [
        (Value::Int(3), s("not json")),
        (Value::Int(3), s("{\"title\": \"an object\"}")),
        (Value::Int(-4), s("[1, 2]")),
        (Value::Int(2), s(&format!("[{}]", " ".repeat(300 * 1024)))),
        (s("two"), Value::Int(2)),
    ] {
        let view = run(
            EventKind::TaskCompleted,
            &[("seat_notice_count", count), ("seat_notices", listed)],
        );
        let (live, plain) = printed(&view, UNICODE);
        for line in live.iter().chain(&plain) {
            assert!(!line.chars().any(char::is_control), "{line:?}");
            assert!(!line.contains("an object"), "{line:?}");
        }
    }
}

/// The live frame is repainted by counting its lines, so no notice line may wrap: at 80
/// columns no line of the frame is wider than the frame, while the plain summary keeps the
/// measured notice whole.
#[test]
fn no_line_of_the_live_frame_is_wider_than_the_frame() {
    let view = run(EventKind::TaskCompleted, &measured());
    for theme in [UNICODE, ASCII] {
        let (live, plain) = printed(&view, theme);
        let widest = live.iter().map(|l| l.chars().count()).max();
        assert!(widest.is_some_and(|w| w <= 80), "{live:#?}");
        assert!(plain.iter().any(|l| l.chars().count() > 80), "{plain:#?}");
    }
}

/// A wide character takes two columns: a title of them is cut at half as many characters.
#[test]
fn the_live_frame_counts_a_wide_character_as_two_columns() {
    let rows = serde_json::json!([{"severity": "info", "title": "\u{6ce8}".repeat(100)}]);
    let view = run(
        EventKind::TaskCompleted,
        &[
            ("seat_notice_count", Value::Int(1)),
            ("seat_notices", s(&rows.to_string())),
        ],
    );
    let live = frame(&view, &UNICODE, 0);
    let notices: Vec<&String> = live.iter().filter(|l| l.contains(" seat ")).collect();
    let expected = format!(
        "  \u{b7} ask \u{b7} seat info \u{b7} {}\u{2026}",
        "\u{6ce8}".repeat(28)
    );
    assert_eq!(notices, [&expected]);
}

/// The first and last character of each range the display refuses to print. The kernel's fold
/// (`nika_kernel::ai::text::invisible`, which pins the same list) drops every one, so a line the
/// run recorded is a line the display prints.
const REFUSED: [char; 32] = [
    '\u{00ad}',
    '\u{0600}',
    '\u{0605}',
    '\u{061c}',
    '\u{06dd}',
    '\u{070f}',
    '\u{0890}',
    '\u{0891}',
    '\u{08e2}',
    '\u{180e}',
    '\u{200b}',
    '\u{200f}',
    '\u{202a}',
    '\u{202e}',
    '\u{2060}',
    '\u{2064}',
    '\u{2066}',
    '\u{206f}',
    '\u{feff}',
    '\u{fff9}',
    '\u{fffb}',
    '\u{110bd}',
    '\u{110cd}',
    '\u{13430}',
    '\u{1343f}',
    '\u{1bca0}',
    '\u{1bca3}',
    '\u{1d173}',
    '\u{1d17a}',
    '\u{e0001}',
    '\u{e0020}',
    '\u{e007f}',
];

#[test]
fn the_display_refuses_the_characters_the_kernel_drops() {
    for c in REFUSED {
        assert!(crate::render::is_format_char(c), "U+{:04X}", u32::from(c));
    }
}

/// A task paused at its harness's gate never settles: the pause frame records the notices its
/// seat sent, and both registers print them.
#[test]
fn a_paused_task_prints_the_notices_its_pause_records() {
    let mut view = RunView::new();
    view.apply(&event(
        EventKind::WorkflowStarted,
        0,
        &[("workflow", s("w"))],
    ));
    view.apply(&event(EventKind::TaskStarted, 1, &[("task", s("ask"))]));
    let mut fields = vec![
        ("task", s("ask")),
        ("mode", s("confirm")),
        ("message", s("Edit files")),
    ];
    fields.extend(measured());
    view.apply(&event(EventKind::WorkflowPaused, 2, &fields));
    let (live, plain) = printed(&view, UNICODE);
    for (lines, expected) in [
        (&live, [AUTO_LIVE, COMPACTED_LIVE]),
        (&plain, [AUTO, COMPACTED]),
    ] {
        let notices: Vec<&String> = lines.iter().filter(|l| l.contains(" seat ")).collect();
        assert_eq!(notices, expected);
    }
}

/// Five notices listed and twenty counted, on a task named `id`.
fn twenty_notices_of(id: &str) -> RunView {
    let rows: Vec<serde_json::Value> = (1..=5)
        .map(|n| serde_json::json!({"severity": "info", "title": format!("Notice {n}")}))
        .collect();
    run_as(
        id,
        EventKind::TaskCompleted,
        &[
            ("seat_notice_count", Value::Int(20)),
            (
                "seat_notices",
                s(&serde_json::Value::Array(rows).to_string()),
            ),
        ],
    )
}

/// Beside a task id of 24 columns, the live line that says how many more notices arrived fits
/// the frame's 80 columns whole; the plain summary keeps its longer words.
#[test]
fn the_more_line_fits_the_live_frame_beside_an_id_of_24_columns() {
    let id = "summarize-each-feed-item";
    let view = twenty_notices_of(id);
    let (live, plain) = printed(&view, UNICODE);
    let more = |lines: &[String]| -> Vec<String> {
        lines
            .iter()
            .filter(|l| l.contains("at least"))
            .cloned()
            .collect()
    };
    assert_eq!(
        more(&live),
        [format!(
            "  \u{b7} {id} \u{b7} at least 17 more \u{b7} the trace lists at most 32"
        )]
    );
    assert!(more(&live).iter().all(|l| l.chars().count() <= 80));
    assert_eq!(
        more(&plain),
        [format!(
            "  \u{b7} {id} \u{b7} at least 17 more seat notices arrived \u{b7} the trace lists at \
             most 32"
        )]
    );
}

/// A task id of 100 columns is cut in the lead of a live notice line, after 23 columns and the
/// marker, so no notice line of the live frame is wider than 80 columns; the plain summary keeps
/// the id whole.
#[test]
fn a_long_task_id_never_widens_a_live_notice_line_past_the_frame() {
    let id = format!("{}last", "fetch-each-page-".repeat(6));
    let view = twenty_notices_of(&id);
    for theme in [UNICODE, ASCII] {
        let (live, plain) = printed(&view, theme);
        let notices: Vec<&String> = (live.iter())
            .filter(|l| l.contains(" seat ") || l.contains("at least"))
            .collect();
        assert_eq!(notices.len(), 4);
        for line in &notices {
            assert!(line.chars().count() <= 80, "{line}");
            assert!(line.contains(" fetch-each-page-fetch-e\u{2026} "), "{line}");
        }
        assert!(
            (plain.iter())
                .filter(|l| l.contains(" seat ") || l.contains("at least"))
                .all(|l| l.contains(&format!(" {id} "))),
            "{plain:#?}"
        );
    }
}
