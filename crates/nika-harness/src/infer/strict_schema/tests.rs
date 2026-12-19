// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The Codex seat's strict schema and the answer given back (#2451).

use serde_json::{Value, json};

use super::{for_codex, restored};

/// The schema of the failing case: `colour` is optional.
fn fruit() -> Value {
    json!({
        "type": "object",
        "properties": {"fruit": {"type": "string"}, "colour": {"type": "string"}},
        "required": ["fruit"],
        "additionalProperties": false
    })
}

/// The optional property is sent required and nullable, the authored schema whole inside; the
/// required one is sent as written.
#[test]
fn an_optional_property_is_sent_required_and_nullable() {
    assert_eq!(
        for_codex(&fruit()),
        json!({
            "type": "object",
            "properties": {
                "fruit": {"type": "string"},
                "colour": {"anyOf": [{"type": "string"}, {"type": "null"}]}
            },
            "required": ["colour", "fruit"],
            "additionalProperties": false
        })
    );
}

/// Every object that lists properties is closed and lists them all, down the properties, the
/// items, the `anyOf` branches and the definitions; a property that already accepts null is
/// required as it is; a strict schema is sent unchanged.
#[test]
fn every_listed_object_is_closed_and_complete_and_a_strict_one_is_unchanged() {
    let authored = json!({
        "type": "object",
        "properties": {
            "note": {"type": ["string", "null"]},
            "rows": {"type": "array", "items": {
                "type": "object", "properties": {"a": {"type": "string"}}
            }},
            "pick": {"$ref": "#/$defs/pick"}
        },
        "required": ["rows"],
        "$defs": {"pick": {"type": "object", "properties": {"b": {"type": "integer"}},
            "additionalProperties": true}}
    });
    let sent = for_codex(&authored);
    assert_eq!(
        sent["properties"]["note"],
        json!({"type": ["string", "null"]})
    );
    assert_eq!(sent["required"], json!(["note", "pick", "rows"]));
    assert_eq!(sent["additionalProperties"], json!(false));
    let row = &sent["properties"]["rows"]["anyOf"];
    assert!(row.is_null(), "a required property is not wrapped: {sent}");
    let item = &sent["properties"]["rows"]["items"];
    assert_eq!(item["required"], json!(["a"]));
    assert_eq!(item["properties"]["a"]["anyOf"][1], json!({"type": "null"}));
    assert_eq!(item["additionalProperties"], json!(false));
    assert_eq!(
        sent["properties"]["pick"],
        json!({"anyOf": [{"$ref": "#/$defs/pick"}, {"type": "null"}]})
    );
    assert_eq!(sent["$defs"]["pick"]["additionalProperties"], json!(false));
    assert_eq!(sent["$defs"]["pick"]["required"], json!(["b"]));
    let strict = for_codex(&fruit());
    assert_eq!(
        for_codex(&strict),
        strict,
        "a strict schema is sent as it is"
    );
}

/// A null the seat wrote for an optional property is removed, so the property is absent again;
/// a value it gave stays; a null where the authored schema accepts null stays; an answer that
/// is not JSON comes back as it came.
#[test]
fn a_null_written_for_an_optional_property_is_absent_again() {
    let back = |answer: &str| serde_json::from_str::<Value>(&restored(answer, &fruit())).ok();
    assert_eq!(
        back(r#"{"fruit":"banana","colour":null}"#),
        Some(json!({"fruit": "banana"}))
    );
    assert_eq!(
        back(r#"{"fruit":"lime","colour":"green"}"#),
        Some(json!({"fruit": "lime", "colour": "green"}))
    );
    let same = r#"{"colour":"green","fruit":"lime"}"#;
    assert_eq!(
        restored(same, &fruit()),
        same,
        "an answer with nothing to remove is kept"
    );
    assert_eq!(
        restored("a banana", &fruit()),
        "a banana",
        "not JSON: the judge says why"
    );
    let nullable = json!({"type": "object", "properties": {"note": {"type": ["string", "null"]}}});
    assert_eq!(restored(r#"{"note":null}"#, &nullable), r#"{"note":null}"#);
}

/// The walk follows the items, a local `$ref` and an `anyOf` with one object branch; an `anyOf`
/// with two object branches is left as it came.
#[test]
fn the_nulls_are_removed_down_the_items_the_references_and_one_object_branch() {
    let authored = json!({
        "type": "object",
        "properties": {
            "rows": {"type": "array", "items": {"$ref": "#/$defs/row"}},
            "maybe": {"anyOf": [{"type": "object", "properties": {"x": {"type": "string"}}},
                {"type": "null"}]},
            "either": {"anyOf": [
                {"type": "object", "properties": {"y": {"type": "string"}}},
                {"type": "object", "properties": {"y": {"type": ["string", "null"]}},
                    "required": ["y"]}
            ]}
        },
        "required": ["rows", "maybe", "either"],
        "$defs": {"row": {"type": "object", "properties": {"a": {"type": "string"},
            "b": {"type": "string"}}, "required": ["a"]}}
    });
    let answer = json!({
        "rows": [{"a": "1", "b": null}, {"a": "2", "b": "two"}],
        "maybe": {"x": null},
        "either": {"y": null}
    });
    let back: Value =
        serde_json::from_str(&restored(&answer.to_string(), &authored)).expect("json");
    assert_eq!(
        back,
        json!({
            "rows": [{"a": "1"}, {"a": "2", "b": "two"}],
            "maybe": {},
            "either": {"y": null}
        })
    );
}

/// The scripted seat answers only a schema the service accepts (every property required, the
/// optional one nullable), as `codex exec` 0.174.0 does, and writes null for the colour; the
/// task gets its answer with the colour absent. Before #2451 the authored schema was sent as
/// written and the seat refused it.
#[cfg(unix)]
#[tokio::test]
async fn the_codex_seat_answers_an_optional_property_and_it_comes_back_absent() {
    use crate::infer::{Adapter, CodexExec, HarnessInferRequest, StructuredOutputGrade};
    let body = r#"schema=""; prev=""
for a in "$@"; do [ "$prev" = --output-schema ] && schema="$a"; prev="$a"; done
grep -q '"required":\["colour","fruit"\]' "$schema" || { printf '%s\n' '{"type":"error","message":"Invalid schema: Missing colour"}'; exit 1; }
grep -q '"anyOf":\[{"type":"string"},{"type":"null"}\]' "$schema" || { printf '%s\n' '{"type":"error","message":"colour is not nullable"}'; exit 1; }
IFS= read -r _p
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"m","type":"agent_message","text":"{\"colour\":null,\"fruit\":\"banana\"}"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'"#;
    let (_dir, bin) = crate::infer::tests::scripted_codex(body);
    let seat = crate::infer::meet_with_adapter(
        "codex",
        StructuredOutputGrade::JsonSchema,
        Adapter::Codex(CodexExec::with_command(bin)),
    )
    .expect("meet");
    let request = HarnessInferRequest::new("Name a fruit and its colour.", "openai/gpt-5.5")
        .with_schema(Some(fruit()));
    let out = seat
        .run(request)
        .await
        .expect("the seat accepts the schema it is sent");
    let answer: Value = serde_json::from_str(&out.output).expect("json");
    assert_eq!(answer, json!({"fruit": "banana"}));
}
