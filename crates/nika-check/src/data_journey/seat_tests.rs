// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A declared seat in the journey: named and counted, its tasks listed, never its API
//! provider's terms, its own only where a dated source states them; a journey without one keeps
//! its wire byte for byte.

#![allow(clippy::expect_used, clippy::panic)]

use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;
use serde_json::json;

use crate::DataJourney;

fn journey_of(yaml: &str) -> DataJourney {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    crate::check(&wf).data_journey
}

/// One `agent:` task under `run.access`, the model line written as given.
fn seated(via: &str, model_line: &str) -> String {
    format!(
        "nika: seat\n{model_line}permits: {{}}\nrun:\n  access:\n    via: {via}\n    protocol: \
         acp\ntasks:\n  ask:\n    agent:\n      prompt: \"audit the parser\"\n"
    )
}

#[test]
fn a_seat_with_no_model_is_named_and_counted() {
    let j = journey_of(&seated("opencode", ""));
    assert!(j.model_endpoints.is_empty(), "{:?}", j.model_endpoints);
    assert_eq!(
        serde_json::to_value(&j.seats).expect("serializes"),
        json!([{"seat": "opencode", "tasks": ["ask"]}])
    );
}

#[test]
fn a_seat_with_an_api_model_never_carries_the_api_terms() {
    let j = journey_of(&seated("codex", "model: openai/gpt-5.5\n"));
    let [ep] = j.model_endpoints.as_slice() else {
        panic!("one endpoint: {:?}", j.model_endpoints);
    };
    assert_eq!(ep.seat.as_deref(), Some("codex"));
    assert_eq!(ep.retention, None, "never the API's retention");
    assert_eq!(ep.trains, None, "never the API's training class");
    assert!(j.trace_retention.is_empty(), "{:?}", j.trace_retention);
    assert_eq!(
        serde_json::to_value(&j.seats).expect("serializes"),
        json!([{"seat": "codex", "tasks": ["ask"]}])
    );
}

#[test]
fn a_free_model_on_opencode_carries_its_dated_terms() {
    let j = journey_of(&seated("opencode", "model: opencode/big-pickle\n"));
    assert_eq!(
        serde_json::to_value(&j.seats).expect("serializes"),
        json!([{"seat": "opencode", "tasks": ["ask"], "terms": [{
            "model": "opencode/big-pickle",
            "says": "what it receives may be used to improve the model",
            "source": "https://opencode.ai/docs/console/models",
            "read_on": "2026-12-12"}]}])
    );
    // Another model on the same seat: its terms stay unknown.
    let other = journey_of(&seated("opencode", "model: opencode/some-paid-model\n"));
    assert_eq!(
        serde_json::to_value(&other.seats).expect("serializes"),
        json!([{"seat": "opencode", "tasks": ["ask"]}])
    );
}

#[test]
fn a_declared_api_protocol_seats_no_session() {
    let yaml = "nika: api\nmodel: openai/gpt-5.5\npermits: {}\nrun:\n  access:\n    via: codex\n    \
                protocol: api\ntasks:\n  ask:\n    infer:\n      prompt: \"hi\"\n";
    let j = journey_of(yaml);
    assert!(j.seats.is_empty(), "{:?}", j.seats);
}

/// A journey without a seat keeps its wire byte for byte: no `seats`, no `seat`.
#[test]
fn a_journey_without_a_seat_keeps_its_wire() {
    let j = journey_of(
        "nika: wire\nmodel: openai/gpt-4o-mini\npermits: {}\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 5 }\n",
    );
    let wire = serde_json::to_string(&j).expect("serializes");
    assert!(!wire.contains("\"seat"), "{wire}");
    assert!(
        j.model_endpoints[0].retention.is_some(),
        "an API call keeps its provider's sourced terms"
    );
}
