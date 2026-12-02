// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika:jq` holds jaq's JSON to the depth `serde_json` reads: `fromjson` refuses a deeper text
//! with a jq error `try` catches, and a deeper input, output or value an error carries is
//! `NIKA-BUILTIN-JQ-001`, each before jaq's reader or writer recurses on it. The isolated helper
//! answers the same. The test whose subjects are far deeper than the bound runs in a child.

use super::jq_bound::{CHILD, in_child, last_lines};
use super::{args, both_ways, jq};

/// Whether this process is the child a test started for itself.
#[allow(
    clippy::disallowed_methods,
    reason = "the test binary reads the one variable it sets on its own child"
)]
fn is_child() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// The `NIKA-BUILTIN-JQ-001` message `program` fails with over `input`.
fn refusal(program: &str, input: &serde_json::Value) -> String {
    let call = args(serde_json::json!({ "input": input, "expression": program }));
    match jq(&call) {
        Err(failure) if failure.code == "NIKA-BUILTIN-JQ-001" => {
            assert!(!failure.transient, "{program:.80}");
            failure.message
        }
        other => panic!("{program:.80}: {other:?}"),
    }
}

fn value(program: &str, input: &serde_json::Value) -> Option<serde_json::Value> {
    jq(&args(
        serde_json::json!({ "input": input, "expression": program }),
    ))
    .ok()
}

/// `n` arrays around `1`, as JSON text.
fn arrays(n: usize) -> String {
    format!("{}1{}", "[".repeat(n), "]".repeat(n))
}

const TEXT_TOO_DEEP: &str = "cannot parse JSON nested deeper than 127 levels";
const OUTPUT_TOO_DEEP: &str = "the output nests arrays and objects deeper than 127 levels";
const ERROR_TOO_DEEP: &str =
    "jq runtime error: the error carries a value nested deeper than 127 levels";
const INPUT_TOO_DEEP: &str = "the input nests arrays and objects deeper than 127 levels";

/// A text, an output and an error value far past the bound: each is the builtin's failure, or
/// the value `try` caught, and the evaluator is whole afterwards.
#[test]
fn a_value_far_deeper_than_serde_reads_is_refused_before_jaq_recurses_on_it() {
    if !is_child() {
        let child = in_child(concat!(
            module_path!(),
            "::a_value_far_deeper_than_serde_reads_is_refused_before_jaq_recurses_on_it"
        ));
        let said = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "the child ({}): {}",
            child.status,
            last_lines(&said, 6)
        );
        return;
    }
    let text = serde_json::json!("[".repeat(100_000));
    assert_eq!(
        value("try (fromjson | length) catch \"refused\"", &text),
        Some(serde_json::json!("refused"))
    );
    assert!(refusal("fromjson | length", &text).contains(TEXT_TOO_DEEP));
    let output = refusal(
        "reduce range(10000) as $_ (null; [.])",
        &serde_json::json!(null),
    );
    assert!(output.starts_with(OUTPUT_TOO_DEEP), "{output:.200}");
    for program in [
        "reduce range(10000) as $_ (null; [.]) | error",
        "reduce range(10000) as $_ (null; [.]) | .a",
    ] {
        let error = refusal(program, &serde_json::json!(null));
        assert!(error.starts_with(ERROR_TOO_DEEP), "{program}: {error:.200}");
    }
    let call = serde_json::json!({
        "input": "[".repeat(100_000),
        "expression": "fromjson",
    });
    let (isolated, in_process) = both_ways(&call, 1_700_000_000_125_000_000);
    assert_eq!(isolated, in_process);
    assert!(isolated.contains(TEXT_TOO_DEEP), "{isolated:.300}");
    assert_eq!(
        value(".a | map(. + 1)", &serde_json::json!({ "a": [1, 2] })),
        Some(serde_json::json!([2, 3]))
    );
}

/// The boundary at this seam: 127 levels are read, emitted and carried by an error as before,
/// and 128 are refused, as a text, an input, a bound variable's value or an output.
#[test]
fn the_builtin_reads_exactly_the_depth_serde_reads() {
    let deepest: serde_json::Value = serde_json::from_str(&arrays(127)).expect("serde reads 127");
    assert_eq!(
        value("fromjson", &serde_json::json!(arrays(127))),
        Some(deepest.clone())
    );
    assert_eq!(value(".", &deepest), Some(deepest.clone()));
    assert!(refusal("fromjson", &serde_json::json!(arrays(128))).contains(TEXT_TOO_DEEP));
    let output = refusal("reduce range(128) as $_ (1; [.])", &serde_json::json!(null));
    assert!(output.starts_with(OUTPUT_TOO_DEEP), "{output:.200}");
    let error = refusal(
        "reduce range(128) as $_ (1; [.]) | error",
        &serde_json::json!(null),
    );
    assert!(error.starts_with(ERROR_TOO_DEEP), "{error:.200}");
    let deeper = serde_json::json!([deepest.clone()]);
    let input = refusal("length", &deeper);
    assert!(input.starts_with(INPUT_TOO_DEEP), "{input:.200}");
    let bound = refusal("$rows | length", &serde_json::json!({ "rows": deepest }));
    assert!(bound.starts_with(INPUT_TOO_DEEP), "{bound:.200}");
}

/// An isolated evaluation holds the depth the in-process one does: an input or an output at 126
/// and 127 levels comes back with its value, and 128 levels of either is refused in the same
/// words, as in process.
#[test]
fn an_isolated_evaluation_holds_the_depth_the_in_process_one_does() {
    let nested =
        |n: usize| (0..n).fold(serde_json::json!(1), |inner, _| serde_json::json!([inner]));
    for n in [126, 127, 128] {
        let refused = n > 127;
        let call = serde_json::json!({ "input": nested(n), "expression": "." });
        let (isolated, in_process) = both_ways(&call, 1_700_000_000_125_000_000);
        assert_eq!(isolated, in_process, "an input at {n} levels");
        assert_eq!(
            isolated.contains("NIKA-BUILTIN-JQ-001"),
            refused,
            "{n}: {isolated:.300}"
        );
        assert_eq!(
            isolated.contains(INPUT_TOO_DEEP),
            refused,
            "{n}: {isolated:.300}"
        );
        let call = serde_json::json!({
            "input": null,
            "expression": format!("reduce range({n}) as $_ (1; [.])"),
        });
        let (isolated, in_process) = both_ways(&call, 1_700_000_000_125_000_000);
        assert_eq!(isolated, in_process, "an output at {n} levels");
        assert_eq!(
            isolated.contains("NIKA-BUILTIN-JQ-001"),
            refused,
            "{n}: {isolated:.300}"
        );
        assert_eq!(
            isolated.contains(OUTPUT_TOO_DEEP),
            refused,
            "{n}: {isolated:.300}"
        );
    }
}
