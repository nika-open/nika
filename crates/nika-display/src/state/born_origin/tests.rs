// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The born-origin words: a declared input reads as the launch value it is,
//! content from outside keeps its label, and the storyboard prints both.

use nika_event::EventKind;
use nika_types::InputOrigin;
use nika_types::resource::{KeyValue, Value};

use crate::demo;
use crate::render::frame;
use crate::state::RunView;
use crate::theme::Theme;

const PLAIN: Theme = Theme::new(false, false, false);

fn text(key: &'static str, value: &str) -> KeyValue {
    KeyValue::new(key, Value::String(value.to_owned()))
}

/// A run whose opening frame records `origins` (its `inputs` field, when
/// there is one) and whose tasks settled untrusted, each from its source.
fn run(origins: Option<&str>, tasks: &[(&str, &str)]) -> RunView {
    let mut view = RunView::new();
    let mut opening =
        demo::bare_event(EventKind::WorkflowStarted, 0).with_field(text("workflow", "w"));
    if let Some(origins) = origins {
        opening = opening.with_field(text("inputs", origins));
    }
    view.apply(&opening);
    // One after the other, 5 ms each: no row runs beside another.
    for (start, (id, source)) in (1..).step_by(10).zip(tasks) {
        view.apply(
            &demo::bare_event(EventKind::TaskStarted, start)
                .with_field(text("task", id))
                .with_field(text("note", "invoke · nika:jq")),
        );
        view.apply(
            &demo::bare_event(EventKind::TaskCompleted, start + 5)
                .with_field(text("task", id))
                .with_field(text("integrity", "untrusted"))
                .with_field(text("integrity_source", source)),
        );
    }
    view
}

/// The words of the one task of a run.
fn words(origins: Option<&str>, source: &str) -> Option<String> {
    let view = run(origins, &[("t", source)]);
    view.integrity_note(&view.rows()[0])
}

/// #1971 · a task that binds a declared input said `untrusted input from
/// inputs.flag`, for a `bool` whose value was the file's own default. The
/// label now says who supplied the value, as the opening frame recorded it.
#[test]
fn an_input_says_who_supplied_its_value() {
    let rows = [
        (
            InputOrigin::File,
            "inputs.flag (the file's default, untrusted)",
        ),
        (
            InputOrigin::CliOperator,
            "inputs.flag (given on the command line, untrusted)",
        ),
        (
            InputOrigin::CiContext,
            "inputs.flag (given on the command line in CI, untrusted)",
        ),
        (
            InputOrigin::Env,
            "inputs.flag (read from the environment, untrusted)",
        ),
        (
            InputOrigin::ApiCaller,
            "inputs.flag (given by the calling program, untrusted)",
        ),
    ];
    for (origin, want) in rows {
        // The frame's map, as the runtime writes it: the origin's wire word.
        let origins = format!(r#"{{"flag":"{}","other":"file"}}"#, origin.as_str());
        assert_eq!(
            words(Some(&origins), "inputs.flag").as_deref(),
            Some(want),
            "{origin:?}"
        );
    }
}

/// An input whose origin the frame did not record (a child run, an older
/// trace, an input the map does not name, an origin this reader does not
/// know, a field that is no map of words) is a launch input and no more:
/// the label never guesses who supplied it.
#[test]
fn an_input_with_no_recorded_origin_is_a_launch_input() {
    for origins in [
        None,
        Some("{}"),
        Some(r#"{"other":"file"}"#),
        Some(r#"{"flag":"satellite"}"#),
        Some(r#"{"flag":"File"}"#),
        Some(r#"{"flag":7}"#),
        Some(r#"["flag"]"#),
        Some("not json"),
    ] {
        assert_eq!(
            words(origins, "inputs.flag").as_deref(),
            Some("inputs.flag (a launch input, untrusted)"),
            "{origins:?}"
        );
    }
}

/// A source that is content from outside (an ingress task, a fold of
/// tasks) keeps the label that says so, whatever the frame recorded, and
/// has no input words. A task id cannot hold a dot, so only
/// `inputs.<name>` names an input.
#[test]
fn content_from_outside_keeps_its_label() {
    let origins = r#"{"flag":"file","fetch_top":"file","inputs":"file"}"#;
    for source in [
        "fetch_top",
        "group.pages",
        "inputs",
        "inputs_flag",
        "inputs.",
    ] {
        for origins in [None, Some(origins)] {
            assert_eq!(
                words(origins, source),
                Some(format!("untrusted input from {source}")),
                "{origins:?}"
            );
            let view = run(origins, &[("t", source)]);
            assert_eq!(view.input_origin_note(&view.rows()[0]), None, "{source}");
        }
    }
    // An input's words are the same from either question.
    let view = run(origins.into(), &[("t", "inputs.flag")]);
    let row = &view.rows()[0];
    assert_eq!(view.input_origin_note(row), view.integrity_note(row));
    assert_eq!(
        view.input_origin_note(row).as_deref(),
        Some("inputs.flag (the file's default, untrusted)")
    );
}

/// #1971 · the issue's row, whole: a `bool` input `flag` with a default the
/// run did not override, read by the task `t`. The live frame repaints by
/// counting lines, so a settled row wider than the terminal leaves a stale
/// line per beat: the row fits 80 columns. The other suppliers' rows are
/// measured beside it.
#[test]
fn the_issues_row_fits_an_eighty_column_terminal() {
    let row = |origins: Option<&str>| {
        let view = run(origins, &[("t", "inputs.flag")]);
        let lines = frame(&view, &PLAIN, 0);
        let rows: Vec<&String> = (lines.iter())
            .filter(|line| line.contains("inputs.flag"))
            .collect();
        assert_eq!(rows.len(), 1, "{lines:#?}");
        rows[0].clone()
    };
    let default = row(Some(r#"{"flag":"file"}"#));
    assert_eq!(
        default,
        "  ✔  t  invoke · nika:jq · inputs.flag (the file's default, untrusted)  5ms"
    );
    assert_eq!(default.chars().count(), 75);
    assert!(default.chars().count() <= 80);
    let widths: Vec<(&str, usize)> = ["cli-operator", "ci-context", "env", "api-caller", "none"]
        .into_iter()
        .map(|wire| {
            let origins = format!(r#"{{"flag":"{wire}"}}"#);
            (wire, row(Some(&origins)).chars().count())
        })
        .collect();
    assert_eq!(
        widths,
        [
            ("cli-operator", 82),
            ("ci-context", 88),
            ("env", 82),
            ("api-caller", 85),
            ("none", 71),
        ]
    );
}

/// A trusted row has no words, and a new opening frame forgets the origins
/// of the one before.
#[test]
fn a_trusted_row_has_no_words_and_a_new_start_forgets_the_origins() {
    let mut view = run(Some(r#"{"flag":"file"}"#), &[]);
    view.apply(&demo::bare_event(EventKind::TaskStarted, 1).with_field(text("task", "t")));
    view.apply(&demo::bare_event(EventKind::TaskCompleted, 2).with_field(text("task", "t")));
    assert_eq!(view.integrity_note(&view.rows()[0]), None);

    let mut view = run(Some(r#"{"flag":"file"}"#), &[]);
    view.apply(&demo::bare_event(EventKind::WorkflowStarted, 3).with_field(text("workflow", "w")));
    view.apply(
        &demo::bare_event(EventKind::TaskCompleted, 4)
            .with_field(text("task", "t"))
            .with_field(text("integrity", "untrusted"))
            .with_field(text("integrity_source", "inputs.flag")),
    );
    assert_eq!(
        view.integrity_note(&view.rows()[0]).as_deref(),
        Some("inputs.flag (a launch input, untrusted)")
    );
}

/// The storyboard prints the words on the row, whole: an input beside an
/// ingress task, each with its own.
#[test]
fn the_storyboard_rows_read_whole() {
    let view = run(
        Some(r#"{"flag":"file","who":"cli-operator"}"#),
        &[
            ("a", "inputs.flag"),
            ("b", "inputs.who"),
            ("c", "inputs.gone"),
            ("d", "fetch_top"),
        ],
    );
    let lines = frame(&view, &PLAIN, 0);
    let rows: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| line.contains("invoke · nika:jq"))
        .collect();
    assert_eq!(
        rows,
        [
            "  ✔  a  invoke · nika:jq · inputs.flag (the file's default, untrusted)  5ms",
            "  ✔  b  invoke · nika:jq · inputs.who (given on the command line, untrusted)  5ms",
            "  ✔  c  invoke · nika:jq · inputs.gone (a launch input, untrusted)  5ms",
            "  ✔  d  invoke · nika:jq · untrusted input from fetch_top  5ms",
        ],
        "{lines:#?}"
    );
}
