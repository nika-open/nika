// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The value of a turn that said a secret across two messages, on the frames of the run and in
//! the outputs it returns.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use nika_types::id::EventId;
use nika_types::resource::KeyValue;
use nika_types::timestamp::Timestamp;
use serde_json::json;

use super::super::line_feed_tests::{KEY, resolved};
use super::super::*;

/// The secret the turns say across two messages.
const PEM: &str = "pem-line-one\npem-line-two";

fn event(kind: EventKind, fields: &[(&'static str, String)]) -> Event {
    let event = Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(0),
        kind,
    );
    (fields.iter()).fold(event, |event, (key, text)| {
        event.with_field(KeyValue::new(*key, FieldValue::String(text.clone())))
    })
}

fn field<'e>(event: &'e Event, key: &str) -> Option<&'e FieldValue> {
    (event.fields.iter().find(|field| field.key == key)).map(|field| &field.value)
}

fn text(event: &Event, key: &str) -> Value {
    match field(event, key) {
        Some(FieldValue::String(text)) => serde_json::from_str(text).unwrap_or_default(),
        other => panic!("{key} rides as text: {other:?}"),
    }
}

/// One run whose only task is a turn of the text `whole` and of the value `value`, which its
/// `outputs:` return inside an object: its two frames, and the map as the run hands it back.
fn run(whole: &str, value: &Value) -> (Vec<Event>, Value) {
    let outcome = json!({"class": "ok", "payload": {"value": value}});
    let mut outputs = BTreeMap::from([("answer".to_owned(), json!({"said": value}))]);
    let secrets = resolved(&[PEM, KEY]);
    scrub_outputs(&mut outputs, &secrets);
    let mut inner = crate::VecSink::new();
    let mut sink = RedactingSink::new(&mut inner, &secrets);
    sink.emit(event(
        EventKind::TaskCompleted,
        &[
            ("outcome", outcome.to_string()),
            (crate::resume_fields::fields::OUTPUT, value.to_string()),
            ("seat_transcript", whole.to_owned()),
        ],
    ));
    let map = json!(outputs).to_string();
    sink.emit(event(EventKind::WorkflowCompleted, &[(OUTPUTS_FIELD, map)]));
    sink.mask_tails(&mut outputs);
    (inner.into_events(), outputs["answer"]["said"].clone())
}

/// The end of a secret an earlier message began is masked in every text the frame records of
/// the value, with every other secret in it, also when blank messages end the turn; the terminal
/// frame withholds the outputs that return it, and the map the run returns holds it masked.
#[test]
fn the_end_of_a_secret_an_earlier_message_began_is_masked_in_the_value() {
    for (value, masked) in [
        ("pem-line-two loaded.".to_owned(), "*** loaded."),
        (format!("pem-line-two and {KEY}."), "*** and ***."),
        ("line-two".to_owned(), "***"),
    ] {
        for blank in ["", "\n", "\n  \n"] {
            let head = PEM.strip_suffix(value.split(' ').next().unwrap()).unwrap();
            let whole = format!("Key: {head}\n{value}{blank}");
            let (events, returned) = run(&whole, &json!(value));
            let outcome = text(&events[0], "outcome");
            assert_eq!(outcome["payload"]["value"], json!(masked), "{whole:?}");
            assert_eq!(text(&events[0], "output"), json!(masked), "{whole:?}");
            assert_eq!(
                (field(&events[1], OUTPUTS_FIELD), returned),
                (None, json!(masked)),
                "{whole:?}"
            );
            assert_eq!(
                field(&events[1], OUTPUTS_WITHHELD_FIELD),
                Some(&FieldValue::Bool(true))
            );
        }
    }
}

/// A returned text is masked where it holds the value, from eight bytes; a shorter value is masked
/// only where it is the whole text, never inside the words of another output.
#[test]
fn a_short_end_is_masked_only_as_a_whole_text() {
    let secrets = resolved(&[PEM]);
    for (end, held, kept) in [
        ("ine-two", "a pine-two box", "a pine-two box"),
        ("line-two", "a pline-two box", "a p*** box"),
    ] {
        let mut inner = crate::VecSink::new();
        let mut sink = RedactingSink::new(&mut inner, &secrets);
        let outcome = json!({"class": "ok", "payload": {"value": end}});
        let head = PEM.strip_suffix(end).expect("the secret's end");
        sink.emit(event(
            EventKind::TaskCompleted,
            &[
                ("outcome", outcome.to_string()),
                ("seat_transcript", format!("{head}\n{end}")),
            ],
        ));
        let mut outputs = BTreeMap::from([
            ("whole".to_owned(), json!(end)),
            ("other".to_owned(), json!(held)),
        ]);
        sink.mask_tails(&mut outputs);
        assert_eq!(outputs["whole"], json!("***"), "{end}");
        assert_eq!(outputs["other"], json!(kept), "{end}");
    }
}

/// A value no secret runs into is recorded as it is: a secret whole in an earlier message, the
/// same words as a secret's end with no secret begun before them, and an object a `schema:`
/// asked for.
#[test]
fn a_value_no_secret_runs_into_is_kept() {
    let object = json!({"title": "pem-line-two"});
    for (whole, value) in [
        (format!("Key: {PEM}\nloaded."), json!("loaded.")),
        (
            "Key loaded.\npem-line-two is a file.".to_owned(),
            json!("pem-line-two is a file."),
        ),
        (format!("Key: pem-line-one\n{object}"), object.clone()),
    ] {
        let (events, returned) = run(&whole, &value);
        let outcome = text(&events[0], "outcome");
        assert_eq!(outcome["payload"]["value"], value, "{whole:?}");
        assert_eq!(text(&events[0], "output"), value, "{whole:?}");
        assert_eq!(text(&events[1], OUTPUTS_FIELD)["answer"]["said"], value);
        assert_eq!(returned, value, "{whole:?}");
    }
}
