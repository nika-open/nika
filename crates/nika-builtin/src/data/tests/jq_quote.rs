// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a `nika:jq` runtime error keeps of the value it failed on. jq quotes that value whole,
//! between the few words that say what it could not do with it, and a value has no bound: the
//! failure keeps the head and the tail of the message and states its full length.

use serde_json::json;

use super::{args, jq};

/// The message of the failure `expression` raises over `input`, past its prefix.
fn refusal(input: &serde_json::Value, expression: &str) -> String {
    let failure =
        jq(&args(json!({ "input": input, "expression": expression }))).expect_err(expression);
    assert_eq!(failure.code, "NIKA-BUILTIN-JQ-001", "{}", failure.message);
    (failure.message.strip_prefix("jq runtime error: "))
        .unwrap_or_else(|| panic!("a runtime error: {}", failure.message))
        .to_owned()
}

#[test]
fn a_message_within_the_bound_is_kept_whole() {
    let at_the_bound = format!("\"{}\"", "x".repeat(238));
    for (input, expression, message) in [
        (
            json!({"len": 30}),
            ".[] | explode",
            "cannot use 30 as string",
        ),
        (json!({"a": 1}), ". + 1", r#"cannot calculate {"a":1} + 1"#),
        (json!("x".repeat(238)), "error", at_the_bound.as_str()),
    ] {
        assert_eq!(refusal(&input, expression), message, "{expression}");
    }
    assert_eq!(at_the_bound.chars().count(), 240);
}

#[test]
fn a_longer_message_keeps_its_head_and_its_tail_and_states_its_length() {
    // One character past the bound: 200 kept at the head, 40 at the tail.
    assert_eq!(
        refusal(&json!("x".repeat(239)), "error"),
        format!(
            "\"{}…{}\" (241 characters in full)",
            "x".repeat(199),
            "x".repeat(39)
        )
    );
    // The bound counts characters: a text of two-byte characters is cut between two of them.
    assert_eq!(
        refusal(&json!("é".repeat(300)), "error"),
        format!(
            "\"{}…{}\" (302 characters in full)",
            "é".repeat(199),
            "é".repeat(39)
        )
    );
}

/// The object a binary read returns, 4000 characters of base64 in it: 4030 characters as jq
/// quotes it.
#[test]
fn the_words_around_a_quoted_value_stay_and_the_value_is_cut() {
    let value = json!({"bytes_base64": "Q".repeat(4000), "len": 3000});
    for (expression, opens, closes, total) in [
        (
            "explode",
            r#"cannot use {"bytes_base64":"QQQ"#,
            r#"QQQ","len":3000} as string"#,
            4051,
        ),
        (
            ". + 1",
            r#"cannot calculate {"bytes_base64":"QQQ"#,
            r#"QQQ","len":3000} + 1"#,
            4051,
        ),
        (
            ".[0:1]",
            r#"cannot use {"bytes_base64":"QQQ"#,
            "0} as rangeable (array or string)",
            4072,
        ),
        (
            "error",
            r#"{"bytes_base64":"QQQ"#,
            r#"QQQ","len":3000}"#,
            4030,
        ),
    ] {
        let said = refusal(&value, expression);
        let stated = format!(" ({total} characters in full)");
        let kept = (said.strip_suffix(&stated))
            .unwrap_or_else(|| panic!("{expression} states its length: {said}"));
        assert_eq!(kept.chars().count(), 200 + 1 + 40, "{expression}: {said}");
        assert!(
            kept.starts_with(opens) && kept.ends_with(closes) && kept.contains('…'),
            "{expression}: {said}"
        );
    }
}

/// A failure that teaches the shape of the input says nothing of its content, as before.
#[test]
fn the_hint_for_an_encoded_container_is_not_a_quote() {
    let encoded = format!(r#"{{"items":["{}"]}}"#, "Q".repeat(4000));
    let failure = jq(&args(json!({ "input": encoded, "expression": ".items" })))
        .expect_err("an encoded container stays a string");
    assert!(
        failure.message.contains("`input` is a string"),
        "{failure:?}"
    );
    assert!(!failure.message.contains("QQQ"), "{failure:?}");
}
