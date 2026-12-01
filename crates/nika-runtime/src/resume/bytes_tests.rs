// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A journaled output that withholds opaque bytes is never served: the
//! reading of such an output, and the plan a run admits.

use serde_json::json;

use super::*;

/// What a journal keeps of the four bytes `00 ff 68 69`.
fn kept() -> Value {
    json!({
        "len": 4,
        "sha256": "c2e3bc8f9da2ee3ce16154800840a917a9effdcbf1020f6346412903055afa51",
    })
}

fn prior(output: Value) -> PriorSuccess {
    PriorSuccess::new("d".repeat(64), "f".repeat(64), output)
}

#[test]
fn withholds_bytes_reads_a_journaled_output_at_any_depth() {
    for output in [
        json!({"bytes_base64": null, "bytes_withheld": kept(), "len": 4}),
        json!({"bytes_base64": null, "bytes_withheld": {}}),
        json!([{"n": 1}, {"page": {"bytes_base64": null, "bytes_withheld": kept()}}]),
        json!({"a": {"b": [1, {"bytes_withheld": {}}]}}),
    ] {
        assert!(withholds_bytes(&output), "{output}");
    }
    for output in [
        // An earlier engine's record: the bytes are there, it is served.
        json!({"bytes_base64": "AP9oaQ==", "len": 4}),
        json!({"bytes_base64": null, "len": 4}),
        json!("bytes_withheld"),
        json!(["bytes_withheld", {"n": 1}]),
        json!({"text": "bytes_withheld"}),
        json!(null),
        json!(3),
    ] {
        assert!(!withholds_bytes(&output), "{output}");
    }
}

#[test]
fn a_run_admits_every_record_but_those_that_withhold_bytes() {
    let plan = ResumePlan::from([
        (
            "inline".to_owned(),
            prior(json!({"bytes_base64": "AP9oaQ==", "len": 4})),
        ),
        ("plain".to_owned(), prior(json!("hi"))),
        (
            "read".to_owned(),
            prior(json!({"bytes_base64": null, "bytes_withheld": kept(), "len": 4})),
        ),
        (
            "nested".to_owned(),
            prior(json!([{"file": {"bytes_withheld": {}}}])),
        ),
    ]);
    let admitted: Vec<String> = servable(plan).into_keys().collect();
    assert_eq!(admitted, ["inline", "plain"]);
}
