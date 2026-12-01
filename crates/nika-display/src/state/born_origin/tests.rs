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
            "from inputs.flag (the file's default, treated as untrusted)",
        ),
        (
            InputOrigin::CliOperator,
            "from inputs.flag (given on the command line, treated as untrusted)",
        ),
        (
            InputOrigin::CiContext,
            "from inputs.flag (given on the command line in CI, treated as untrusted)",
        ),
        (
            InputOrigin::Env,
            "from inputs.flag (read from the environment, treated as untrusted)",
        ),
        (
            InputOrigin::ApiCaller,
            "from inputs.flag (given by the calling program, treated as untrusted)",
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
            Some("from inputs.flag (a launch input, treated as untrusted)"),
            "{origins:?}"
        );
    }
}

/// A source that is content from outside (an ingress task, a fold of
/// tasks) keeps the label that says so, whatever the frame recorded. A
/// task id cannot hold a dot, so only `inputs.<name>` names an input.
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
        }
    }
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
        Some("from inputs.flag (a launch input, treated as untrusted)")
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
            "  ✔  a  invoke · nika:jq · from inputs.flag (the file's default, treated as untrusted)  5ms",
            "  ✔  b  invoke · nika:jq · from inputs.who (given on the command line, treated as untrusted)  5ms",
            "  ✔  c  invoke · nika:jq · from inputs.gone (a launch input, treated as untrusted)  5ms",
            "  ✔  d  invoke · nika:jq · untrusted input from fetch_top  5ms",
        ],
        "{lines:#?}"
    );
}
