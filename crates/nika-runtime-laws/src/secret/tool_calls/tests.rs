// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The sink on a seat's tool-call rows: every assertion that a planted value is gone comes
//! before the exact field, and names the case, never the value.

#![allow(clippy::expect_used)] // REASON: test fixtures

use nika_kernel::ai::harness::HarnessToolCall;
use nika_types::resource::{KeyValue, Value as Field};
use serde_json::{Value, json};

/// A planted value long enough to be masked in every field.
const PLANTED: &str = "planted-7c3a9e1f5b2d";

/// A second planted value, in a path.
const TOKEN_LIKE: &str = "token_like-4d1e8a90";

/// `event` through the run's sink, `resolved` as the run's secrets: the journal line.
fn through_the_sink(resolved: &[(&str, &str)], event: nika_event::Event) -> nika_event::Event {
    use crate::stamp::EventSink as _;
    let resolved = (resolved.iter())
        .map(|(name, value)| ((*name).to_owned(), Value::String((*value).to_owned())))
        .collect();
    let mut inner = crate::VecSink::new();
    super::super::RedactingSink::new(&mut inner, &resolved).emit(event);
    inner.into_events().pop().expect("the frame")
}

/// A frame of `kind` holding `fields`.
fn frame(kind: nika_event::EventKind, fields: &[(&str, Field)]) -> nika_event::Event {
    let mut event = nika_event::Event::new(
        nika_types::id::EventId::new(uuid::Uuid::nil()),
        nika_types::timestamp::Timestamp::from_unix_ms(0),
        kind,
    );
    for (key, value) in fields {
        event = event.with_field(KeyValue::new(*key, value.clone()));
    }
    event
}

/// `call` as its `agent_tool_call_observed` frame through the sink: the journal line, and the
/// row read back.
fn row_through_the_sink(resolved: &[(&str, &str)], call: &HarnessToolCall) -> (String, Value) {
    let field = Field::String(call.observation().to_string());
    let event = frame(
        nika_event::EventKind::AgentToolCallObserved,
        &[
            ("task", Field::String("seat".to_owned())),
            ("harness_tool_call", field),
        ],
    );
    let event = through_the_sink(resolved, event);
    let row = event.str_field("harness_tool_call").expect("the row");
    let row = serde_json::from_str(row).expect("the row is JSON");
    (serde_json::to_string(&event).expect("line"), row)
}

/// A command call whose title, path and id hold planted values.
fn planted_call() -> HarnessToolCall {
    let mut call = HarnessToolCall::new(&format!("call-{PLANTED}"));
    call.set_kind("execute");
    call.set_title(&format!(
        "curl -H 'Authorization: Bearer {PLANTED}'\nhttps://api.example"
    ));
    call.set_locations([
        format!("/home/me/{TOKEN_LIKE}/notes.md").as_str(),
        "src/main.rs",
    ]);
    call.set_raw_input_bytes(512);
    call.set_status("completed");
    call
}

/// The run's secrets are masked in the title, in each path and in the id; the title is folded
/// onto one line; nothing else of the row changes.
#[test]
fn a_tool_call_row_holds_no_planted_value() {
    let secrets = [("api", PLANTED), ("path", TOKEN_LIKE)];
    let (line, row) = row_through_the_sink(&secrets, &planted_call());
    assert!(
        !line.contains(PLANTED),
        "the title's and the id's planted value left the line"
    );
    assert!(
        !line.contains(TOKEN_LIKE),
        "the path's planted value left the line"
    );
    assert_eq!(
        row["title"],
        "curl -H 'Authorization: Bearer ***' https://api.example"
    );
    assert_eq!(
        row["locations"],
        json!(["/home/me/***/notes.md", "src/main.rs"])
    );
    assert_eq!(row["tool_call_id"], "call-***");
    assert_eq!(row["kind"], "execute");
    assert_eq!(row["status"], "completed");
    assert_eq!(row["raw_input_bytes"], 512);
    assert_eq!(row["raw_output_bytes"], Value::Null);
    assert_eq!(row["title_cut"], false);
}

/// A title past the shown bound is cut once it is masked: a planted value that the cut would
/// have halved is masked whole, and the row says the title was cut.
#[test]
fn a_long_title_is_cut_after_its_secrets_are_masked() {
    let mut call = HarnessToolCall::new("call_long");
    // The planted value starts 10 bytes before the shown head's end (512 bytes).
    let title = format!("{}{PLANTED}{}", "a".repeat(502), "z".repeat(3_000));
    call.set_title(&title);
    let (line, row) = row_through_the_sink(&[("api", PLANTED)], &call);
    assert!(
        !line.contains(&PLANTED[..10]),
        "the head the cut would have left is in the line"
    );
    let shown = row["title"].as_str().expect("a title");
    assert!(
        shown.starts_with(&format!("{}***", "a".repeat(502))),
        "the head ends masked"
    );
    assert!(
        shown.contains(" bytes not shown] … "),
        "the cut names the bytes left out"
    );
    assert!(
        shown.ends_with(&"z".repeat(500)),
        "the tail is the title's end"
    );
    assert_eq!(row["title_cut"], true);
    assert_eq!(row["title_bytes"], 3_522);
}

/// A title the kernel's byte bound cut inside a planted value: the head left before the marker
/// is masked from 4 bytes, so the shown tail ends with the mask and the marker.
#[test]
fn the_head_of_a_secret_the_byte_bound_cut_is_masked() {
    let mut call = HarnessToolCall::new("call_huge");
    let before = HarnessToolCall::MAX_TITLE_BYTES - 3 - 12;
    call.set_title(&format!(
        "{}{PLANTED}{}",
        "b".repeat(before),
        "y".repeat(100)
    ));
    assert!(
        call.title().ends_with('\u{2026}'),
        "the kernel cut the title"
    );
    let (line, row) = row_through_the_sink(&[("api", PLANTED)], &call);
    assert!(
        !line.contains(&PLANTED[..12]),
        "the cut head of the planted value is in the line"
    );
    let shown = row["title"].as_str().expect("a title");
    assert!(
        shown.ends_with("b***\u{2026}"),
        "the shown tail ends masked and marked"
    );
    assert_eq!(row["title_cut"], true);
}

/// Without any secret the title is still folded and cut, on every run; a row that is already
/// its line is left as it is.
#[test]
fn a_row_is_cut_on_every_run_and_left_alone_when_it_is_its_line() {
    let mut call = HarnessToolCall::new("call_1");
    call.set_kind("read");
    call.set_title("Read src/a.rs");
    let field = call.observation().to_string();
    let (_, row) = row_through_the_sink(&[], &call);
    assert_eq!(row, call.observation(), "a short one-line row is unchanged");
    assert_eq!(serde_json::to_string(&row).expect("row"), field);
    call.set_title(&"x".repeat(2_000));
    let (_, row) = row_through_the_sink(&[], &call);
    let shown = row["title"].as_str().expect("a title");
    assert!(
        shown.contains("[976 bytes not shown]"),
        "cut without secrets"
    );
    assert_eq!(row["title_cut"], true);
}

/// A row the sink does not understand, or another shape, is withheld whole.
#[test]
fn a_row_of_another_shape_is_withheld_whole() {
    let mut odd = planted_call().observation();
    odd["raw_input"] = json!({"command": PLANTED});
    for field in [
        odd.to_string(),
        "not json".to_owned(),
        json!([1, 2]).to_string(),
        json!({"schema": "other@1"}).to_string(),
    ] {
        let event = frame(
            nika_event::EventKind::AgentToolCallObserved,
            &[("harness_tool_call", Field::String(field))],
        );
        let event = through_the_sink(&[("api", PLANTED)], event);
        assert_eq!(event.str_field("harness_tool_call"), Some(super::REDACTED));
    }
}

/// An ask's decision names the call's id masked the same way as the call's row holds it, so
/// the two join.
#[test]
fn the_decision_and_the_row_name_the_same_masked_id() {
    let secrets = [("api", PLANTED)];
    let (_, row) = row_through_the_sink(&secrets, &planted_call());
    let decision = frame(
        nika_event::EventKind::PermitChecked,
        &[
            ("plane", Field::String("exec".to_owned())),
            ("tool_call_id", Field::String(format!("call-{PLANTED}"))),
        ],
    );
    let decision = through_the_sink(&secrets, decision);
    assert_eq!(
        decision.str_field("tool_call_id"),
        row["tool_call_id"].as_str()
    );
}

/// A `think` row's title is emptied whoever wrote it, never cut, its size kept: a thought that
/// holds a planted value reaches no line.
#[test]
fn a_thought_title_reaches_no_line() {
    let row = json!({"schema": HarnessToolCall::SCHEMA, "source": "harness_reported",
        "tool_call_id": "think-1", "kind": "think",
        "title": format!("weighing whether {PLANTED} still works"), "title_bytes": 44,
        "title_cut": false, "status": "completed", "locations": [], "locations_more": 0,
        "raw_input_bytes": null, "raw_output_bytes": null, "updates": 0, "asked": false});
    let event = frame(
        nika_event::EventKind::AgentToolCallObserved,
        &[("harness_tool_call", Field::String(row.to_string()))],
    );
    let event = through_the_sink(&[], event);
    let line = serde_json::to_string(&event).expect("line");
    assert!(
        !line.contains(PLANTED),
        "a thought's planted value reached the line"
    );
    let row: Value = serde_json::from_str(event.str_field("harness_tool_call").expect("the row"))
        .expect("the row is JSON");
    assert_eq!(
        (&row["title"], &row["title_cut"], &row["title_bytes"]),
        (&json!(""), &json!(false), &json!(44))
    );
}

/// The id has no head rule (spec 17): an id the kernel's 256-byte bound cut inside a planted
/// value keeps the head it cut, which no hit finds. A head rule for the id is a spec change.
#[test]
fn an_id_cut_inside_a_secret_keeps_the_head_its_bound_cut() {
    let before = HarnessToolCall::MAX_ID_BYTES - 3 - 10;
    let call = HarnessToolCall::new(&format!("{}{PLANTED}", "c".repeat(before)));
    assert!(
        call.tool_call_id().ends_with('\u{2026}'),
        "the kernel cut the id"
    );
    let (_, row) = row_through_the_sink(&[("api", PLANTED)], &call);
    let kept = format!("{}{}\u{2026}", "c".repeat(before), &PLANTED[..10]);
    assert!(
        row["tool_call_id"] == Value::String(kept),
        "the id keeps the 10-byte head its bound cut"
    );
}

/// A short secret masked in two ids can make them one: with a secret `1`, `call_1` and
/// `call_11` both become `call_***` (touching hits merge), so a decision about either joins
/// both rows.
#[test]
fn a_short_secret_can_mask_two_ids_into_one() {
    let masked = |id: &str| row_through_the_sink(&[("digit", "1")], &HarnessToolCall::new(id)).1;
    assert!(
        masked("call_1")["tool_call_id"] == "call_***",
        "the shorter id's one hit is masked"
    );
    assert!(
        masked("call_11")["tool_call_id"] == "call_***",
        "the longer id's two touching hits merge into one mask"
    );
}

mod sweep;
