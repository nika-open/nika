// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The binding seam holds jaq's JSON to the depth `serde_json` reads: `fromjson` refuses a deeper
//! text with a jq error `try` catches, and a deeper input, output or value an error carries is a
//! `NIKA-VAR-004` refusal, each before jaq's reader or writer recurses on it. Each test whose
//! subject is far deeper than the bound runs in a child.

use nika_cap::JqClock;
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};

use super::child;
use super::eval_binding;
use crate::errors::DataflowError;

fn eval(program: &str, input: &Value) -> Result<Value, DataflowError> {
    let clock = JqClock::at(Timestamp::from_unix_ns(1_700_000_000_125_000_000));
    eval_binding("deep", program, input, clock)
}

/// The `NIKA-VAR-004` message of a refused binding.
fn refusal(program: &str, input: &Value) -> String {
    match eval(program, input) {
        Err(DataflowError::OutputBinding {
            code: "NIKA-VAR-004",
            message,
        }) => message,
        other => panic!("{program:.80}: {other:?}"),
    }
}

/// `n` arrays around `1`, as JSON text.
fn arrays(n: usize) -> String {
    format!("{}1{}", "[".repeat(n), "]".repeat(n))
}

/// `n` objects around `1`, as JSON text.
fn objects(n: usize) -> String {
    format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n))
}

/// What `fromjson` says of a text past the bound.
const TEXT_TOO_DEEP: &str = "cannot parse JSON nested deeper than 127 levels";

/// A text of opening brackets far past the bound, as an API answer or a model's output can
/// carry: an innocent program that parses it under `try` gets the refusal back as a value, and
/// one without `try` fails with it.
#[test]
fn a_deep_json_text_in_the_input_is_a_jq_error_try_catches() {
    if !child::is_child() {
        child::passes(concat!(
            module_path!(),
            "::a_deep_json_text_in_the_input_is_a_jq_error_try_catches"
        ));
        return;
    }
    for n in [100_000, 1_000_000] {
        for text in ["[".repeat(n), "{\"a\":".repeat(n), arrays(n)] {
            let input = json!(text);
            assert_eq!(
                eval("try (fromjson | length) catch \"refused\"", &input).ok(),
                Some(json!("refused")),
                "{n} levels"
            );
            let message = refusal("fromjson | length", &input);
            assert!(
                message.starts_with("output binding `deep` · jq runtime error: ")
                    && message.contains(TEXT_TOO_DEEP),
                "{n} levels: {message:.200}"
            );
        }
    }
    // The evaluator is whole: the next binding evaluates.
    assert_eq!(eval(".a + 1", &json!({ "a": 1 })).ok(), Some(json!(2)));
}

/// `fromjson` reads what `serde_json` reads: 127 levels parse to the same value, 128 do not, and
/// a bracket inside a string, an escape or a comment is no level.
#[test]
fn fromjson_reads_exactly_the_depth_serde_reads() {
    for text in [arrays(127), objects(127)] {
        let parsed: Value = serde_json::from_str(&text).expect("serde reads 127 levels");
        assert_eq!(eval("fromjson", &json!(text)).ok(), Some(parsed));
    }
    for text in [arrays(128), objects(128), "[".repeat(128)] {
        assert!(
            serde_json::from_str::<Value>(&text).is_err(),
            "serde refuses 128"
        );
        assert!(refusal("fromjson", &json!(text)).contains(TEXT_TOO_DEEP));
        assert_eq!(
            eval("try fromjson catch \"refused\"", &json!(text)).ok(),
            Some(json!("refused"))
        );
    }
    let brackets = "[{".repeat(200);
    let quoted = format!(
        "[{}, \"\\\"{brackets}\", \"\\\\\", {{\"{brackets}\": 1}}] # {brackets}\n",
        json!(brackets)
    );
    assert_eq!(
        eval("fromjson | length", &json!(quoted)).ok(),
        Some(json!(4)),
        "{quoted:.120}"
    );
}

/// A program that builds a value far past the bound and emits it is refused before the value is
/// written; the deepest value serde reads is still emitted, and one level more is refused.
#[test]
fn an_output_nested_deeper_than_serde_reads_is_refused_before_it_is_rendered() {
    if !child::is_child() {
        child::passes(concat!(
            module_path!(),
            "::an_output_nested_deeper_than_serde_reads_is_refused_before_it_is_rendered"
        ));
        return;
    }
    let too_deep = "output binding `deep` · the output nests arrays and objects deeper than 127 \
                    levels";
    for program in [
        "reduce range(10000) as $_ (null; [.])",
        "reduce range(10000) as $_ (null; {a: .})",
        "reduce range(128) as $_ (1; [.])",
    ] {
        let message = refusal(program, &json!(null));
        assert!(message.starts_with(too_deep), "{program}: {message:.200}");
    }
    let deepest: Value = serde_json::from_str(&arrays(127)).expect("serde reads 127 levels");
    assert_eq!(
        eval("reduce range(127) as $_ (1; [.])", &json!(null)).ok(),
        Some(deepest)
    );
    // A string that holds brackets is no level.
    assert_eq!(
        eval("reduce range(200) as $_ (1; [.]) | tojson", &json!(null)).ok(),
        Some(json!(arrays(200)))
    );
}

/// An error whose value is far past the bound is refused before its message is written: the
/// value of `error`, the indexed value of `cannot index` and an operand of `cannot calculate`.
/// An error within the bound keeps jaq's words.
#[test]
fn a_deep_value_an_error_carries_is_refused_before_it_is_rendered() {
    if !child::is_child() {
        child::passes(concat!(
            module_path!(),
            "::a_deep_value_an_error_carries_is_refused_before_it_is_rendered"
        ));
        return;
    }
    let too_deep = "output binding `deep` · jq runtime error: the error carries a value nested \
                    deeper than 127 levels";
    for program in [
        "reduce range(10000) as $_ (null; [.]) | error",
        "reduce range(10000) as $_ (null; [.]) | .a",
        "reduce range(10000) as $_ (null; {a: .}) | . - 1",
        "reduce range(128) as $_ (1; [.]) | error",
    ] {
        let message = refusal(program, &json!(null));
        assert!(message.starts_with(too_deep), "{program}: {message:.200}");
    }
    let message = refusal(".a", &json!([[1]]));
    assert!(
        message.ends_with("jq runtime error: cannot index [[1]] with \"a\""),
        "{message}"
    );
    let message = refusal("reduce range(127) as $_ (1; [.]) | error", &json!(null));
    assert!(
        message.contains("jq runtime error: [[[[") && message.ends_with("(255 characters in full)"),
        "{message}"
    );
}

/// An input deeper than serde reads, built as a value rather than parsed, is refused before
/// jaq reads it; the deepest one serde reads still evaluates.
#[test]
fn an_input_nested_deeper_than_serde_reads_is_refused_before_it_is_read() {
    let nested = |n: usize| (0..n).fold(json!(1), |inner, _| json!([inner]));
    assert_eq!(eval("length", &nested(127)).ok(), Some(json!(1)));
    let message = refusal("length", &nested(128));
    assert!(
        message.starts_with(
            "output binding `deep` · the input nests arrays and objects deeper than 127 levels"
        ),
        "{message:.200}"
    );
}
