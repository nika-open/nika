// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a binding's jq runtime error keeps of the value it failed on. jq quotes that value whole,
//! between the few words that say what it could not do with it, and a value has no bound: the
//! error keeps the head and the tail of the message and states its full length, as a `nika:jq`
//! failure does.

use serde_json::json;

/// The message of the error `program` raises over `input`, past the binding's name.
fn refusal(program: &str, input: &serde_json::Value) -> String {
    let clock = nika_cap::JqClock::at(nika_types::timestamp::Timestamp::from_unix_ns(
        1_700_000_000_125_000_000,
    ));
    let error = super::eval_binding("first", program, input, clock).expect_err(program);
    let super::DataflowError::OutputBinding { code, message } = &error else {
        panic!("a binding error: {error:?}");
    };
    assert_eq!(*code, "NIKA-VAR-004", "{message:.300}");
    (message.strip_prefix("output binding `first` · jq runtime error: "))
        .unwrap_or_else(|| panic!("a runtime error: {message:.300}"))
        .to_owned()
}

#[test]
fn a_runtime_error_within_the_bound_is_kept_whole() {
    assert_eq!(
        refusal("explode", &json!({"len": 30})),
        r#"cannot use {"len":30} as string"#
    );
    let at_the_bound = format!("\"{}\"", "x".repeat(238));
    assert_eq!(refusal("error", &json!("x".repeat(238))), at_the_bound);
    assert_eq!(at_the_bound.chars().count(), 240);
}

/// The object a binary read returns, 4000 characters of base64 in it: 4030 characters as jq
/// quotes it.
#[test]
fn a_longer_runtime_error_keeps_its_head_and_its_tail_and_states_its_length() {
    let value = json!({"bytes_base64": "Q".repeat(4000), "len": 3000});
    for (program, opens, closes, total) in [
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
            "error",
            r#"{"bytes_base64":"QQQ"#,
            r#"QQQ","len":3000}"#,
            4030,
        ),
    ] {
        let said = refusal(program, &value);
        let stated = format!(" ({total} characters in full)");
        let kept = (said.strip_suffix(&stated))
            .unwrap_or_else(|| panic!("{program} states its length: {said:.120}"));
        assert_eq!(kept.chars().count(), 200 + 1 + 40, "{program}: {said}");
        assert!(
            kept.starts_with(opens) && kept.ends_with(closes) && kept.contains('…'),
            "{program}: {said}"
        );
    }
    // One character past the bound, and the bound counts characters, not bytes.
    assert_eq!(
        refusal("error", &json!("é".repeat(239))),
        format!(
            "\"{}…{}\" (241 characters in full)",
            "é".repeat(199),
            "é".repeat(39)
        )
    );
}
