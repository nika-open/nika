// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #1959 · a resume gives again every input the recorded run was given by
//! its caller, or it refuses and names the ones left out. Values are never
//! read: only where each input came from.

use nika_types::InputOrigin;

use super::*;

/// One input with a default, one optional without.
const ASKED: &str = "nika: resume-inputs\nmodel: mock/echo\ninputs:\n  replace: { type: bool, default: false }\n  note: { type: string }\ntasks:\n  greet:\n    infer:\n      prompt: hi\n";

fn paused() -> Event {
    Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(2),
        EventKind::WorkflowPaused,
    )
}

/// The boot manifest of a run of `ASKED` that recorded `inputs`.
fn boot_given(inputs: &str) -> Event {
    boot("resume-inputs", ASKED, ENGINE).with_field(KeyValue::new("inputs", text(inputs)))
}

fn origins(given: &[(&str, InputOrigin)]) -> BTreeMap<String, InputOrigin> {
    given
        .iter()
        .map(|(name, origin)| ((*name).to_owned(), *origin))
        .collect()
}

/// The verdict of resuming `events` as `source`, binding `given`.
fn resumed(
    events: &[Event],
    source: &str,
    given: Option<&[(&str, InputOrigin)]>,
) -> Result<Continuation, ResumeRefusal> {
    let dir = tempfile::tempdir().expect("dir");
    let path = journal(dir.path(), events);
    let (wf, label) = (parsed(source), path.display().to_string());
    let given = given.map(origins);
    let ask = ResumeAsk::new(&path, &label, &wf, source, ENGINE).with_inputs(given.as_ref());
    judged(&ask, &path).0
}

/// What a refused resume named, and its sentence.
fn missing(result: Result<Continuation, ResumeRefusal>) -> (Vec<String>, String) {
    match result {
        Err(ResumeRefusal::InputsMissing { names, message }) => (names, message),
        other => panic!("the resume names the inputs it leaves out: {other:?}"),
    }
}

const CLI: &str = r#"{"replace":"cli-operator"}"#;

/// The issue's case: the paused run was given `replace` on the command line
/// and the resume leaves it to the workflow's default.
#[test]
fn an_input_left_to_its_default_refuses_and_is_named() {
    let events = [boot_given(CLI), paused()];
    let on_default: &[(&str, InputOrigin)] = &[("replace", InputOrigin::File)];
    let (names, message) = missing(resumed(&events, ASKED, Some(on_default)));
    assert_eq!(names, ["replace"]);
    assert_eq!(
        message,
        "the paused run was given `replace` (--var); this resume does not give it, so it would \
         run on the workflow's default — pass the same --var replace=… again, or start a fresh \
         run (no --resume)"
    );
}

/// Any channel gives it again: the operator's `--var`, the same under CI,
/// the declared `@env:` read, a literal `--inputs-json` map.
#[test]
fn an_input_given_again_through_any_channel_proceeds() {
    let events = [boot_given(CLI), paused()];
    for origin in [
        InputOrigin::CliOperator,
        InputOrigin::CiContext,
        InputOrigin::Env,
        InputOrigin::ApiCaller,
    ] {
        let given: &[(&str, InputOrigin)] = &[("replace", origin)];
        let result = resumed(&events, ASKED, Some(given));
        assert!(result.is_ok(), "{origin:?} gives it again: {result:?}");
    }
}

/// Nothing to hold the resume to: a journal that records no origin, an
/// input the workflow no longer declares, an input the recorded run took
/// from its default, and a door that judges no input.
#[test]
fn a_resume_with_nothing_left_out_proceeds() {
    let none: &[(&str, InputOrigin)] = &[];
    let unrecorded = [boot("resume-inputs", ASKED, ENGINE), paused()];
    let result = resumed(&unrecorded, ASKED, Some(none));
    assert!(result.is_ok(), "no recorded origin: {result:?}");

    let undeclared = [
        boot("hello", HELLO, ENGINE).with_field(KeyValue::new("inputs", text(CLI))),
        paused(),
    ];
    let result = resumed(&undeclared, HELLO, Some(none));
    assert!(result.is_ok(), "an input no longer declared: {result:?}");

    let defaulted = [boot_given(r#"{"replace":"file"}"#), paused()];
    let given: &[(&str, InputOrigin)] = &[("replace", InputOrigin::CliOperator)];
    let result = resumed(&defaulted, ASKED, Some(given));
    assert!(result.is_ok(), "a default now given: {result:?}");
    let on_default: &[(&str, InputOrigin)] = &[("replace", InputOrigin::File)];
    let result = resumed(&defaulted, ASKED, Some(on_default));
    assert!(result.is_ok(), "a default left a default: {result:?}");

    let result = resumed(&[boot_given(CLI), paused()], ASKED, None);
    assert!(result.is_ok(), "a door that judges no input: {result:?}");
}

/// Every input left out is named, with the channel the recorded run used,
/// and the sentence says what the resume would run on. A run that did not
/// pause is not called paused.
#[test]
fn every_input_left_out_is_named_with_its_channel() {
    let both = boot_given(r#"{"note":"env","replace":"api-caller"}"#);
    let on_default: &[(&str, InputOrigin)] = &[("replace", InputOrigin::File)];
    let (names, message) = missing(resumed(&[both], ASKED, Some(on_default)));
    assert_eq!(names, ["note", "replace"]);
    assert_eq!(
        message,
        "the recorded run was given `note` (--var @env:), `replace` (--inputs-json); this resume \
         does not give them, so it would run on the workflow's defaults, or without them — pass \
         the same --var note=@env:… --inputs-json again, or start a fresh run (no --resume)"
    );

    let optional = boot_given(r#"{"note":"ci-context"}"#);
    let none: &[(&str, InputOrigin)] = &[];
    let (names, message) = missing(resumed(&[optional, paused()], ASKED, Some(none)));
    assert_eq!(names, ["note"]);
    assert_eq!(
        message,
        "the paused run was given `note` (--var); this resume does not give it, so it would run \
         without it — pass the same --var note=… again, or start a fresh run (no --resume)"
    );
}

/// A recorded `inputs` field that is not a map of names to origins refuses:
/// what the recorded run was given cannot be read, so it is not guessed.
#[test]
fn a_malformed_inputs_field_refuses() {
    let given: &[(&str, InputOrigin)] = &[("replace", InputOrigin::CliOperator)];
    for field in ["not json", r#"["replace"]"#, r#"{"replace":true}"#] {
        let result = resumed(&[boot_given(field), paused()], ASKED, Some(given));
        match result {
            Err(ResumeRefusal::Refused(_, message)) => assert_eq!(
                message,
                "the trace's recorded `inputs` field is malformed: the inputs the recorded run \
                 was given cannot be read",
                "{field}"
            ),
            other => panic!("`{field}` refuses: {other:?}"),
        }
    }
}

/// The judgments before it keep their place: a journal of another workflow
/// refuses as foreign, and a dropped model override refuses first.
#[test]
fn the_earlier_judgments_refuse_first() {
    let on_default: &[(&str, InputOrigin)] = &[("replace", InputOrigin::File)];
    let foreign =
        boot("compose-brief", BRIEF, ENGINE).with_field(KeyValue::new("inputs", text(CLI)));
    match resumed(&[foreign, paused()], ASKED, Some(on_default)) {
        Err(ResumeRefusal::Refused(_, message)) => {
            assert!(message.contains("compose-brief"), "{message}");
        }
        other => panic!("a foreign journal refuses as foreign: {other:?}"),
    }
    let seated = boot_given(CLI).with_field(KeyValue::new("model_override", text("mock/echo")));
    match resumed(&[seated, paused()], ASKED, Some(on_default)) {
        Err(ResumeRefusal::Refused(_, message)) => {
            assert!(message.contains("--model mock/echo"), "{message}");
        }
        other => panic!("the dropped model refuses first: {other:?}"),
    }
}
