// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Opaque bytes in a journaled value: an object whose `bytes_base64` is a
//! string goes to the journal by length and digest, at any depth, on both
//! copies a `task_completed` frame carries (`output` and the outcome's
//! `value`); every other value is journaled as the exact text it always was.

#![allow(clippy::expect_used, clippy::panic)]

use serde_json::json;

use super::*;
use crate::record::{TaskStatus, TerminalCause};
use crate::{DeterministicStamper, VecSink};

/// The base64 of the four bytes `00 ff 68 69`, and their sha256.
const FOUR: &str = "AP9oaQ==";
const FOUR_SHA: &str = "c2e3bc8f9da2ee3ce16154800840a917a9effdcbf1020f6346412903055afa51";
/// The base64 of the three bytes `01 02 03`, and their sha256.
const THREE: &str = "AQID";
const THREE_SHA: &str = "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81";
/// The sha256 of no bytes at all.
const NONE_SHA: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// What the journal keeps of `len` bytes whose sha256 is `sha256`.
fn kept(len: usize, sha256: &str) -> Value {
    json!({"len": len, "sha256": sha256})
}

/// The one `task_completed` frame a stamped success with `output` emits, and
/// the record it was emitted from.
fn completed(output: Value) -> (nika_event::Event, TaskRecord) {
    let mut record = TaskRecord::unran(TaskStatus::Success, TerminalCause::Normal);
    record.output = output;
    record.attempts = Some(1);
    let stamp = resume::ResumeStamp {
        def_hash: "d".repeat(64),
        input_hash: "f".repeat(64),
        approval: None,
        def_hash_core: None,
        recover_identity: None,
        output_kept: true,
    };
    let mut sink = VecSink::new();
    emit_completed(
        "r",
        "invoke · nika:read",
        3,
        None,
        None,
        None,
        (None, None),
        None,
        None,
        Some(&stamp),
        (None, None),
        None,
        &record,
        &mut DeterministicStamper::new(),
        &mut sink,
    );
    let mut events = sink.into_events();
    assert_eq!(events.len(), 1, "one terminal frame");
    (events.remove(0), record)
}

fn text<'a>(frame: &'a nika_event::Event, key: &str) -> &'a str {
    frame
        .str_field(key)
        .unwrap_or_else(|| panic!("the frame carries `{key}`"))
}

/// The outcome text of a first-attempt success whose journaled value reads `value`.
fn success(value: &str) -> String {
    format!(r#"{{"cause":"normal","class":"success","payload":{{"attempts":1,"value":{value}}}}}"#)
}

#[test]
fn opaque_bytes_journal_by_length_and_digest() {
    let read = json!({"bytes_base64": FOUR, "len": 4});
    let (frame, record) = completed(read.clone());
    let marker = format!(
        r#"{{"bytes_base64":null,"bytes_withheld":{{"len":4,"sha256":"{FOUR_SHA}"}},"len":4}}"#
    );
    assert_eq!(text(&frame, "output"), marker);
    assert_eq!(text(&frame, "outcome"), success(&marker));
    assert_eq!(
        record.field("output"),
        Some(read),
        "the live record keeps the bytes for the tasks that read them"
    );
}

#[test]
fn nested_and_fanned_bytes_keep_their_shape() {
    let fanned = json!([
        {"bytes_base64": FOUR, "len": 4},
        {"bytes_base64": THREE, "len": 3, "name": "b.bin"},
    ]);
    let (frame, _) = completed(fanned);
    let output: Value = serde_json::from_str(text(&frame, "output")).expect("JSON");
    assert_eq!(
        output,
        json!([
            {"bytes_base64": null, "bytes_withheld": kept(4, FOUR_SHA), "len": 4},
            {"bytes_base64": null, "bytes_withheld": kept(3, THREE_SHA), "len": 3, "name": "b.bin"},
        ]),
        "a fan-out keeps one answer per item, each marked"
    );
    let outcome: Value = serde_json::from_str(text(&frame, "outcome")).expect("JSON");
    assert_eq!(
        outcome["payload"]["value"], output,
        "one projection, both copies"
    );

    let nested = json!({"page": {"file": {"bytes_base64": THREE}, "n": 1}, "title": "t"});
    let (frame, _) = completed(nested);
    let output: Value = serde_json::from_str(text(&frame, "output")).expect("JSON");
    assert_eq!(
        output,
        json!({
            "page": {"file": {"bytes_base64": null, "bytes_withheld": kept(3, THREE_SHA)}, "n": 1},
            "title": "t",
        })
    );
    let outcome: Value = serde_json::from_str(text(&frame, "outcome")).expect("JSON");
    assert_eq!(outcome["payload"]["value"], output);
}

#[test]
fn ordinary_values_journal_byte_identically() {
    for (value, journaled) in [
        (json!("hi"), r#""hi""#),
        (json!({"n": 1}), r#"{"n":1}"#),
        (json!({"bytes_base64": 5}), r#"{"bytes_base64":5}"#),
        (json!(null), "null"),
        (
            json!([{"len": 4, "text": "AP9oaQ=="}, 2.5, true]),
            r#"[{"len":4,"text":"AP9oaQ=="},2.5,true]"#,
        ),
    ] {
        let (frame, _) = completed(value);
        assert_eq!(text(&frame, "output"), journaled);
        assert_eq!(text(&frame, "outcome"), success(journaled));
    }
}

#[test]
fn the_projection_borrows_a_value_without_opaque_bytes() {
    for value in [
        json!("AP9oaQ=="),
        json!({"n": 1, "deep": [{"bytes_base64": null}, {"bytes_base64": ["AQID"]}]}),
        json!({"bytes_base64": null, "bytes_withheld": kept(4, FOUR_SHA), "len": 4}),
    ] {
        assert!(
            matches!(journaled(&value), Cow::Borrowed(_)),
            "{value} is journaled as it is"
        );
    }
}

#[test]
fn the_projection_measures_the_decoded_bytes() {
    assert_eq!(
        *journaled(&json!({"bytes_base64": FOUR, "len": 4})),
        json!({"bytes_base64": null, "bytes_withheld": kept(4, FOUR_SHA), "len": 4})
    );
    assert_eq!(
        *journaled(&json!({"bytes_base64": ""})),
        json!({"bytes_base64": null, "bytes_withheld": kept(0, NONE_SHA)}),
        "an empty file is a file: no bytes, and their digest"
    );
    // The length and digest are the decoded bytes', never the text's or a claimed `len`.
    assert_eq!(
        *journaled(&json!({"bytes_base64": THREE, "len": 99})),
        json!({"bytes_base64": null, "bytes_withheld": kept(3, THREE_SHA), "len": 99})
    );
}

/// A text `nika:write` refuses is withheld without a measure: a length no
/// padded text has, a sign outside the alphabet, padding out of its place.
#[test]
fn text_that_does_not_decode_is_withheld_without_a_measure() {
    for not_base64 in [
        "not base64!",
        "AQID=",
        "AQI",
        "A",
        " AQID",
        "AQID\n",
        "QUI-",
        "QUI_",
        "Q===",
        "====",
        "=UI=",
        "QU=I",
        "QUI=QUI=",
        "QUI=AQID",
    ] {
        assert_eq!(
            *journaled(&json!({"bytes_base64": not_base64, "len": 3})),
            json!({"bytes_base64": null, "bytes_withheld": {}, "len": 3}),
            "{not_base64:?}"
        );
    }
}

/// The sha256 of the two bytes `AB`, and of the byte `A`.
const AB_SHA: &str = "38164fbd17603d73f696b8b4d72664d735bb6a7c88577687fd2ae33fd6964153";
const A_SHA: &str = "559aead08264d5795d3909718cdd05abd49572e84fe55590eef31a88a08fdffd";

/// `nika:write` reads a last symbol whose unused low bits are set as it
/// reads the symbol that has none set, so the journal measures the bytes
/// such a text writes: two unused bits before one `=`, four before `==`.
#[test]
fn a_last_symbol_with_unused_bits_set_is_measured_as_it_is_written() {
    let rows = [
        ("", 0, NONE_SHA),
        ("QUI=", 2, AB_SHA),
        ("QUJ=", 2, AB_SHA),
        ("QUK=", 2, AB_SHA),
        ("QUL=", 2, AB_SHA),
        ("QQ==", 1, A_SHA),
        ("QR==", 1, A_SHA),
        ("Qf==", 1, A_SHA),
        (FOUR, 4, FOUR_SHA),
        ("AP9oaR==", 4, FOUR_SHA),
    ];
    for (text, len, sha256) in rows {
        assert_eq!(
            *journaled(&json!({"bytes_base64": text})),
            json!({"bytes_base64": null, "bytes_withheld": kept(len, sha256)}),
            "{text:?}"
        );
    }
}

#[test]
fn the_projection_reaches_every_depth_and_replaces_only_the_bytes() {
    // A tagged object's other keys are kept, and read through in their turn.
    let value = json!({
        "bytes_base64": FOUR,
        "bytes_withheld": "an earlier word",
        "inner": [{"bytes_base64": THREE}, "kept", {"bytes_base64": 7}],
        "mime": "image/webp",
    });
    assert_eq!(
        *journaled(&value),
        json!({
            "bytes_base64": null,
            "bytes_withheld": kept(4, FOUR_SHA),
            "inner": [
                {"bytes_base64": null, "bytes_withheld": kept(3, THREE_SHA)},
                "kept",
                {"bytes_base64": 7},
            ],
            "mime": "image/webp",
        })
    );
}

#[test]
fn the_outputs_map_is_journaled_through_the_same_projection() {
    let plain: BTreeMap<String, Value> =
        BTreeMap::from([("n".to_owned(), json!(1)), ("said".to_owned(), json!("hi"))]);
    assert!(
        matches!(journaled_outputs(&plain), Cow::Borrowed(_)),
        "a map without opaque bytes is journaled as it is"
    );
    let mut returned = plain.clone();
    returned.insert("page".to_owned(), json!({"bytes_base64": FOUR, "len": 4}));
    let mut expected = plain;
    expected.insert(
        "page".to_owned(),
        json!({"bytes_base64": null, "bytes_withheld": kept(4, FOUR_SHA), "len": 4}),
    );
    assert_eq!(*journaled_outputs(&returned), expected);
}
