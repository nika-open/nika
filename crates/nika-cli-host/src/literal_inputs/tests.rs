// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;
use serde_json::json;

fn parse(bytes: &[u8]) -> Result<BTreeMap<String, Value>, Refusal> {
    read(bytes)
}

#[test]
fn json_values_survive_without_interpretation() {
    let value = json!({"text":"@env:SECRET ${{ inputs.other }} café 🦋", "number":42,
        "string":"42", "nested":{"list":[true, null, 4.25, {"a":"b"}]}, "max":u64::MAX});
    let bytes = serde_json::to_vec(&value).expect("JSON");
    assert_eq!(
        serde_json::to_value(parse(&bytes).expect("literal map")).expect("JSON"),
        value
    );
}

#[test]
fn malformed_roots_bytes_and_duplicate_keys_refuse() {
    for bytes in [b"null".as_slice(), b"[]", b"42", b"true", br#""text""#] {
        assert_eq!(
            parse(bytes).expect_err("object required").code,
            "invalid_inputs_root"
        );
    }
    for bytes in [
        b"".as_slice(),
        b"{",
        b"{}{}",
        br#"{"a":1,"a":2}"#,
        br#"{"a":{"x":1,"x":2}}"#,
        br#"{"a":[{"x":1,"\u0078":2}]}"#,
    ] {
        assert_eq!(
            parse(bytes).expect_err("invalid JSON").code,
            "invalid_inputs_json"
        );
    }
    assert_eq!(
        parse(b"{\"a\":\"\xff\"}").expect_err("UTF-8").code,
        "invalid_inputs_utf8"
    );
}

#[test]
fn ceiling_is_inclusive_and_reader_consumption_is_bounded() {
    let mut exact = b"{}".to_vec();
    exact.resize(MAX_BYTES, b' ');
    assert!(parse(&exact).expect("exact ceiling").is_empty());
    exact.push(b' ');
    assert_eq!(
        parse(&exact).expect_err("one byte over").code,
        "inputs_too_large"
    );
    // An endless source must terminate at limit+1, never read until EOF.
    let mut source = std::io::repeat(b' ');
    assert_eq!(
        read(&mut source).expect_err("bounded endless input").code,
        "inputs_too_large"
    );
    let bytes = vec![b' '; MAX_BYTES * 2];
    let mut cursor = std::io::Cursor::new(bytes);
    assert!(read(&mut cursor).is_err());
    assert_eq!(cursor.position(), (MAX_BYTES + 1) as u64);
}

#[test]
fn reader_failure_is_typed() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("injected stdin failure"))
        }
    }
    assert_eq!(
        read(Broken).expect_err("read failure").code,
        "input_read_failed"
    );
}

const WF: &str = "nika: values\ninputs:\n  text: {type: string, required: true}\n  count: {type: integer, default: 7}\n  absent: {type: string}\n  nothing: {type: null}\ntasks:\n  echo:\n    infer: {prompt: hi}\n";
fn workflow() -> RawWorkflow {
    nika_schema::parse(
        WF,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture")
}

#[test]
fn canonical_fit_required_and_origins_are_used() {
    let wf = workflow();
    let values = parse(br#"{"text":"42","nothing":null}"#).expect("JSON");
    let bound = validate(&values, &wf).expect("bind");
    assert_eq!(bound.values, values);
    assert_eq!(bound.origins["text"], nika_runtime::InputOrigin::ApiCaller);
    assert_eq!(
        bound.origins["nothing"],
        nika_runtime::InputOrigin::ApiCaller
    );
    assert_eq!(bound.origins["count"], nika_runtime::InputOrigin::File);
    assert!(!bound.origins.contains_key("absent"));
    for (bytes, code) in [
        (b"{}".as_slice(), "NIKA-1708"),
        (br#"{"text":42}"#, "input_type_mismatch"),
        (br#"{"text":null}"#, "input_type_mismatch"),
        (br#"{"text":"x","count":"42"}"#, "input_type_mismatch"),
        (br#"{"text":"x","extra":1}"#, "unknown_input"),
    ] {
        assert_eq!(
            validate(&parse(bytes).expect("JSON"), &wf)
                .expect_err("refuse")
                .code,
            code
        );
    }
}

const CARD: &str = "nika: card\ninputs:\n  card:\n    type:\n      object:\n        name: string\n        tags: { array: string }\n        owner:\n          object:\n            name: string\n            age: number\n    required: true\ntasks:\n  echo:\n    infer: {prompt: hi}\n";

/// #2228 · a typed input that does not conform names the input, the path of the first value
/// that does not, what was declared there and the kind found, never the value.
#[test]
fn a_misfit_names_the_input_and_the_path_of_the_first_value_that_does_not_conform() {
    let wf = nika_schema::parse(
        CARD,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture");
    for (bytes, message) in [
        (
            br#"{"card":{"name":"a","tags":["x"],"owner":{"name":"b","age":"hunter2"}}}"#
                .as_slice(),
            "input `card`: `owner.age` is declared number, found string",
        ),
        (
            br#"{"card":{"name":"a","tags":["x",7],"owner":{"name":"b","age":3}}}"#,
            "input `card`: `tags[1]` is declared string, found number",
        ),
        (
            br#"{"card":{"name":"a","tags":["x"],"owner":{"age":3}}}"#,
            "input `card`: `owner.name` is required and absent",
        ),
        (
            br#"{"card":"a card"}"#,
            "input `card` is declared object, found string",
        ),
    ] {
        let refusal = validate(&parse(bytes).expect("JSON"), &wf).expect_err("refuse");
        assert_eq!(refusal.code, "input_type_mismatch");
        assert_eq!(refusal.message, message);
    }
}

/// A value of the right kind and length that its declared `pattern:` does not match is refused
/// wherever it sits, and the sentence names the input, the place and the pattern. The value stays
/// out of it, as for every other misfit: this door cannot tell a private value from another.
#[test]
fn a_value_outside_its_declared_pattern_names_the_place_and_the_pattern() {
    let wf = nika_schema::parse(
        "nika: held\ninputs:\n  word: { type: { string: { pattern: \"^a$\", max_len: 4 } }, required: true }\n  \
         card:\n    required: true\n    type:\n      object:\n        code: { string: { pattern: \"^[0-9]{4}$\" } }\n        \
         tags: { array: { string: { pattern: \"^[a-z]+$\" } } }\n\
         tasks:\n  t: { invoke: { tool: \"nika:uuid\" } }\n",
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let judge = |values: Value| {
        let values: BTreeMap<String, Value> = serde_json::from_value(values).expect("object");
        validate(&values, &wf).map(|_| ())
    };
    let good = json!({"word": "a", "card": {"code": "0042", "tags": ["x", "yz"]}});
    assert!(judge(good).is_ok(), "each value matches its pattern");
    for (values, place, pattern) in [
        (
            json!({"word": "zed", "card": {"code": "0042", "tags": []}}),
            "input `word`",
            "`^a$`",
        ),
        (
            json!({"word": "a", "card": {"code": "42zed", "tags": []}}),
            "input `card`: `code`",
            "`^[0-9]{4}$`",
        ),
        (
            json!({"word": "a", "card": {"code": "0042", "tags": ["x", "Zed"]}}),
            "input `card`: `tags[1]`",
            "`^[a-z]+$`",
        ),
    ] {
        let refused = judge(values).expect_err(place);
        assert_eq!(refused.code, "input_type_mismatch");
        let said = refused.to_string();
        assert!(said.contains(place) && said.contains(pattern), "{said}");
        assert!(
            !said.to_lowercase().contains("zed"),
            "the value stays out: {said}"
        );
    }
}
