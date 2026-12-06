// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The sink on a seat's image requests (spec 17 §Harness image requests): every run secret in the
//! text is masked, whatever its length, as written, JSON-escaped and across line feeds; the head
//! of one the receive bound cut is masked from 4 bytes; nothing cuts the text after; the id is
//! masked as a row's, so the request still joins its row and its images; each session path of
//! the references is masked and never cut; a record the sink cannot read is withheld whole, on
//! every run.

#![allow(clippy::expect_used, clippy::panic)] // REASON: test fixtures

use std::collections::BTreeMap;

use nika_event::EventKind;
use nika_kernel::ai::harness::{
    HarnessFolderImage, HarnessImage, HarnessImageRequest, HarnessToolCall, ImageReference,
    ImageReferences, ImageRequestRecognizer, ToolCallStatus,
};
use nika_types::resource::{KeyValue, Value as Field};
use serde_json::{Value, json};

/// A planted value long enough to be masked in every field.
const PLANTED: &str = "planted-7c3a9e1f5b2d";

/// The field a request rides.
const FIELD: &str = "harness_image_request";

/// `text` as the field `field` of a `kind` frame through the run's sink, `resolved` as the
/// run's secrets: the field as journaled.
fn through_the_sink(
    resolved: &[(&str, &str)],
    kind: EventKind,
    field: &str,
    text: String,
) -> String {
    use crate::stamp::EventSink as _;
    let resolved: BTreeMap<String, Value> = (resolved.iter())
        .map(|(name, value)| ((*name).to_owned(), Value::String((*value).to_owned())))
        .collect();
    let event = nika_event::Event::new(
        nika_types::id::EventId::new(uuid::Uuid::nil()),
        nika_types::timestamp::Timestamp::from_unix_ms(0),
        kind,
    )
    .with_field(KeyValue::new("task", Field::String("seat".to_owned())))
    .with_field(KeyValue::new(field, Field::String(text)));
    let mut inner = crate::VecSink::new();
    super::super::RedactingSink::new(&mut inner, &resolved).emit(event);
    let event = inner.into_events().pop().expect("the frame");
    event.str_field(field).expect("the field").to_owned()
}

/// `text` read back as JSON, or as the string it is when it is not.
fn parsed(text: String) -> Value {
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

/// `record` as the field `field` of a `kind` frame through the sink: the record as journaled.
fn journaled_as(resolved: &[(&str, &str)], kind: EventKind, field: &str, record: &Value) -> Value {
    parsed(through_the_sink(resolved, kind, field, record.to_string()))
}

/// `record` on its request frame through the sink: the record as journaled.
fn journaled(resolved: &[(&str, &str)], record: &Value) -> Value {
    journaled_as(
        resolved,
        EventKind::AgentImageRequestObserved,
        FIELD,
        record,
    )
}

/// The request a call `id` made, as `recognizer` reads it, with the seat's `text`.
fn request(recognizer: ImageRequestRecognizer, id: &str, text: &str) -> HarnessImageRequest {
    let mut call = HarnessToolCall::new(id);
    call.set_status("completed");
    let mut request = HarnessImageRequest::new(&call, recognizer);
    request.set_prompt(text, ["draw a boat"]);
    request
}

/// An Antigravity request of the call `id`.
fn brief(id: &str, text: &str) -> Value {
    request(ImageRequestRecognizer::AntigravityImageSubagent, id, text).record()
}

/// An Antigravity image tool request of the call `id`, naming the session paths `paths` and one
/// reference outside the session directory.
fn tool_prompt(id: &str, text: &str, paths: &[&str]) -> Value {
    let mut request = request(ImageRequestRecognizer::AntigravityGenerateImage, id, text);
    let judged = (paths.iter()).map(|path| ImageReference::Inside((*path).to_owned()));
    let outside = std::iter::once(ImageReference::Outside);
    request.set_references(Some(ImageReferences::from_judged(judged.chain(outside))));
    request.record()
}

/// Every run secret in a session path is masked by the text's rule, the path never cut; the
/// counts and the rest of the record stay as written. Without the path rule a secret in a file
/// name would reach the journal.
#[test]
fn every_run_secret_in_a_reference_path_is_masked_and_the_path_never_cut() {
    let long = format!("refs/{}/a.png", "xy".repeat(200));
    let original = tool_prompt(
        "call_1",
        "a red paper boat",
        &["style/planted-7c3a9e1f5b2d.png", "refs/4417/sea.png", &long],
    );
    let masked = journaled(
        &[("api", PLANTED), ("pin", "4417"), ("one", "x")],
        &original,
    );
    let grown = format!("refs/{}/a.png", "***y".repeat(200));
    assert_eq!(
        masked["references"],
        json!(["style/***.png", "refs/***/sea.png", grown])
    );
    let mut expected = original.clone();
    expected["references"] = masked["references"].clone();
    expected["tool_call_id"] = masked["tool_call_id"].clone();
    assert_eq!(
        masked, expected,
        "only the paths change, and the id by its rule"
    );
    assert_eq!(
        (&masked["references_more"], &masked["references_outside"]),
        (&json!(0), &json!(1))
    );
}

/// An image tool request whose raw input held no `ImagePaths` list reports none: its three
/// reference keys are `null`, which the sink reads, and the record is journaled as written.
#[test]
fn an_image_tool_request_that_reported_no_references_is_journaled_as_written() {
    let mut request = request(
        ImageRequestRecognizer::AntigravityGenerateImage,
        "call_1",
        "a red paper boat",
    );
    request.set_references(None);
    let original = request.record();
    assert_eq!(original["references"], Value::Null);
    assert_eq!(journaled(&[("api", PLANTED)], &original), original);
}

/// A record that holds no secret is journaled byte for byte as written, with secrets or none.
#[test]
fn a_record_without_a_secret_is_journaled_as_written() {
    let text = brief("call_1", "a red paper boat").to_string();
    let kind = EventKind::AgentImageRequestObserved;
    let none: &[(&str, &str)] = &[];
    for secrets in [&[("api", PLANTED)][..], none] {
        assert_eq!(through_the_sink(secrets, kind, FIELD, text.clone()), text);
    }
}

/// Every run secret in the text is masked, whatever its length: as written, JSON-escaped (a JSON
/// text in the brief) and across a line feed between its bytes; the id is masked by the id
/// rule; nothing else of the record changes, its size and judgment included.
#[test]
fn every_run_secret_in_the_text_is_masked_whatever_its_length() {
    let text = format!(
        "Draw a boat named planted-7c3a\n9e1f5b2d, flag 4417, label {}",
        r#"{"k":"q\"x-91c2"}"#
    );
    let secrets = [("api", PLANTED), ("pin", "4417"), ("quote", "q\"x-91c2")];
    let original = brief("call_4417", &text);
    let masked = journaled(&secrets, &original);
    assert_eq!(
        masked["prompt"],
        r#"Draw a boat named ***, flag ***, label {"k":"***"}"#
    );
    assert_eq!(masked["tool_call_id"], "call_***");
    let mut expected = original.clone();
    expected["prompt"] = masked["prompt"].clone();
    expected["tool_call_id"] = json!("call_***");
    assert_eq!(masked, expected, "only the text and the id change");
    assert_eq!(masked["prompt_bytes"], text.len());
}

/// The head of a secret the receive bound cut is masked from 4 bytes of it, line feeds between
/// its bytes included, to the bound's marker; a head of 3 bytes stays in view. Without the head
/// rule the 10, 9 and 4 bytes kept would reach the journal.
#[test]
fn the_head_of_a_secret_the_bound_cut_is_masked_from_four_bytes() {
    let keep = HarnessImageRequest::MAX_PROMPT_BYTES - HarnessImageRequest::MARKER.len_utf8();
    for (kept, shown) in [
        (&PLANTED[..10], "***…"),
        ("plant\ned-7", "***…"),
        (&PLANTED[..4], "***…"),
        (&PLANTED[..3], "pla…"),
    ] {
        let lead = "a".repeat(keep - kept.len());
        let whole = format!("{lead}{kept}{}", "z".repeat(100));
        let original = brief("call_1", &whole);
        assert_eq!(original["prompt_cut"], true, "{kept:?}: the bound cut it");
        let masked = journaled(&[("api", PLANTED)], &original);
        assert_eq!(
            masked["prompt"].as_str(),
            Some(format!("{lead}{shown}").as_str()),
            "{kept:?}"
        );
        assert_eq!(masked["prompt_bytes"], whole.len());
        assert_eq!(masked["prompt_cut"], true);
    }
}

/// Masking is the last step: a text that grows as it is masked (a secret of one byte) is never
/// cut back to the bound, and the record's own words (its recognizer here holds that byte) are
/// never scrubbed.
#[test]
fn the_masked_text_is_never_cut() {
    let text = "xy".repeat(HarnessImageRequest::MAX_PROMPT_BYTES / 2);
    let codex = ImageRequestRecognizer::CodexImageGeneration;
    let original = request(codex, "c-1", &text).record();
    assert_eq!(original["prompt_cut"], false);
    let masked = journaled(&[("one", "x")], &original);
    assert_eq!(
        masked["prompt"].as_str(),
        Some("***y".repeat(16_384).as_str())
    );
    assert_eq!(masked["recognizer"], "codex.image_generation");
    assert_eq!(masked["prompt_role"], "revised_prompt");
}

/// `record` with `key` set to `value`, as JSON text.
fn with(record: &Value, key: &str, value: Value) -> String {
    let mut changed = record.clone();
    changed[key] = value;
    changed.to_string()
}

/// `record` without `key`, as JSON text.
fn without(record: &Value, key: &str) -> String {
    let mut changed = record.clone();
    if let Some(fields) = changed.as_object_mut() {
        fields.remove(key);
    }
    changed.to_string()
}

/// `record` with `paths` as its references and both counts `0`, as JSON text.
fn reported(record: &Value, paths: Value) -> String {
    let mut changed = record.clone();
    changed["references"] = paths;
    changed["references_more"] = json!(0);
    changed["references_outside"] = json!(0);
    changed.to_string()
}

/// Each case's text is journaled as `***`, with a run secret or none.
fn withheld<const N: usize>(cases: [(&str, String); N]) {
    let kind = EventKind::AgentImageRequestObserved;
    let none: &[(&str, &str)] = &[];
    for (case, text) in cases {
        for (with_a_run_secret, secrets) in [(true, &[("api", PLANTED)][..]), (false, none)] {
            let journaled = through_the_sink(secrets, kind, FIELD, text.clone());
            assert_eq!(
                journaled, "***",
                "{case}, with a run secret: {with_a_run_secret}"
            );
        }
    }
}

/// A record the sink cannot read is withheld whole, as `***`, with secrets or none: not JSON,
/// not an object, a key missing or more, a role that is not its recognizer's, a text or an id
/// past its receive bound, a cut text without the bound's marker, a word or a size of another
/// shape, another schema (the earlier one included), and a record past the reader's bound.
#[test]
fn a_record_the_sink_cannot_read_is_withheld_whole() {
    let record = brief("call_1", "a boat");
    let mut without_status = record.clone();
    let removed = (without_status.as_object_mut()).and_then(|fields| fields.remove("status"));
    assert_eq!(removed, Some(json!("completed")));
    let earlier = json!("nika/harness-image-request-observation@1");
    withheld([
        ("not JSON", "a boat".to_owned()),
        ("not an object", json!(["a boat"]).to_string()),
        ("a key missing", without_status.to_string()),
        (
            "a key more",
            with(&record, "raw_input", json!({"Prompt": "a boat"})),
        ),
        (
            "another role",
            with(&record, "prompt_role", json!("revised_prompt")),
        ),
        (
            "another recognizer",
            with(&record, "recognizer", json!("gemini.image")),
        ),
        (
            "a text past the bound",
            with(&record, "prompt", json!("a".repeat(32_769))),
        ),
        (
            "an id past the bound",
            with(&record, "tool_call_id", json!("c".repeat(257))),
        ),
        (
            "a cut text without its marker",
            with(&record, "prompt_cut", json!(true)),
        ),
        ("another status", with(&record, "status", json!("done"))),
        (
            "another schema",
            with(&record, "schema", json!("nika/other@1")),
        ),
        ("the earlier schema", with(&record, "schema", earlier)),
        (
            "a size of another shape",
            with(&record, "prompt_bytes", json!(-1)),
        ),
        (
            "past the reader's bound",
            format!(
                "{record}{}",
                " ".repeat(HarnessImageRequest::MAX_RECORD_BYTES)
            ),
        ),
    ]);
}

/// The keys `@2` adds are read as the kernel writes them: 16 paths of its shape pass; a verbatim
/// of another shape, a matched prefix the size does not hold, references a recognizer does not
/// read or apart from their counts, and a path or a list past its bound are withheld whole.
#[test]
fn a_record_whose_later_keys_the_sink_cannot_read_is_withheld_whole() {
    let record = brief("call_1", "a boat");
    let tool = tool_prompt("call_1", "a boat", &["a.png"]);
    let sixteen = reported(&tool, json!(vec!["a.png"; 16]));
    assert_eq!(
        through_the_sink(
            &[],
            EventKind::AgentImageRequestObserved,
            FIELD,
            sixteen.clone()
        ),
        sixteen,
        "16 paths of the kernel's shape are read"
    );
    withheld([
        (
            "a verbatim of another shape",
            with(&record, "verbatim", json!("yes")),
        ),
        (
            "a matched prefix past the size",
            with(&record, "matched_prefix_bytes", json!(7)),
        ),
        (
            "a matched prefix without a size",
            with(&record, "prompt_bytes", Value::Null),
        ),
        (
            "references from a recognizer that reads none",
            reported(&record, json!(["a.png"])),
        ),
        (
            "references without their counts",
            with(&record, "references", json!(["a.png"])),
        ),
        (
            "a count without its references",
            with(&record, "references_outside", json!(1)),
        ),
        (
            "a path that is no string",
            reported(&tool, json!(["a.png", 7])),
        ),
        (
            "a path past its bound",
            reported(&tool, json!(["p".repeat(513)])),
        ),
        (
            "a list past its bound",
            reported(&tool, json!(vec!["a.png"; 17])),
        ),
    ]);
}

/// Under a secret of one byte, the request, its call's row, the image the call carried and the
/// image read from a session folder that names the request all hold the same masked id: they
/// still join. Without the id rule on the image observation, its ids would stay unmasked.
#[test]
fn the_request_joins_its_row_and_its_images_under_a_short_secret() {
    let secrets = [("digit", "7")];
    let codex = ImageRequestRecognizer::CodexImageGeneration;
    let recorded = journaled(&secrets, &request(codex, "call_7", "a boat").record());
    let mut call = HarnessToolCall::new("call_7");
    call.set_status("completed");
    let row_kind = EventKind::AgentToolCallObserved;
    let row = journaled_as(&secrets, row_kind, "harness_tool_call", &call.observation());
    let image_kind = EventKind::AgentImageObserved;
    let carried = HarnessImage::new("call_7").observation();
    let carried = journaled_as(&secrets, image_kind, "harness_image", &carried);
    let mut drawn = HarnessImage::new("folder-image");
    let mut folder = HarnessFolderImage::new("antigravity", "boat.jpg", 1);
    folder.request_tool_call_id = Some("call_7".to_owned());
    drawn.folder = Some(folder);
    let drawn = journaled_as(&secrets, image_kind, "harness_image", &drawn.observation());
    assert_eq!(recorded["tool_call_id"], "call_***");
    assert_eq!(row["tool_call_id"], recorded["tool_call_id"]);
    assert_eq!(carried["tool_call_id"], recorded["tool_call_id"]);
    assert_eq!(drawn["request_tool_call_id"], recorded["tool_call_id"]);
}

/// Spec 17 §Harness image requests · the engine's own record of a call of its tool, `nika.draw`
/// with the source `engine_served` and the schema `@3`, is journaled as written, its secrets
/// masked; the source of another recognizer, an earlier schema, or a seat's record naming the
/// engine's source is withheld whole.
#[test]
fn the_engine_served_record_is_journaled_and_no_other_source_mix_is() {
    let mut served = HarnessImageRequest::served("nika-draw-1");
    served.set_prompt("a red paper boat", ["Draw a red paper boat"]);
    served.set_status(ToolCallStatus::Completed);
    let record = served.record();
    assert_eq!(record["schema"], "nika/harness-image-request-observation@3");
    assert_eq!(record["request_sent"], false);
    assert_eq!(
        brief("call_1", "a boat")["schema"],
        "nika/harness-image-request-observation@2"
    );
    assert_eq!(record["source"], "engine_served");
    assert_eq!(record["recognizer"], "nika.draw");
    assert_eq!(journaled(&[], &record), record);

    let mut secret = HarnessImageRequest::served("nika-draw-2");
    secret.set_prompt(&format!("a boat {PLANTED}"), ["a boat"]);
    let masked = journaled(&[("api", PLANTED)], &secret.record());
    assert_eq!(masked["prompt"], "a boat ***");

    withheld([
        (
            "a seat's record naming the engine's source",
            with(&brief("call_1", "a boat"), "source", json!("engine_served")),
        ),
        (
            "the engine's record naming a seat's source",
            with(&record, "source", json!("harness_reported")),
        ),
        (
            "the engine's record under an earlier schema",
            with(
                &record,
                "schema",
                json!("nika/harness-image-request-observation@2"),
            ),
        ),
        (
            "the engine's record without request_sent",
            without(&record, "request_sent"),
        ),
        (
            "a seat's record under the engine's schema",
            with(
                &brief("call_1", "a boat"),
                "schema",
                json!("nika/harness-image-request-observation@3"),
            ),
        ),
        (
            "a seat's record with request_sent",
            with(&brief("call_1", "a boat"), "request_sent", json!(true)),
        ),
    ]);
}
