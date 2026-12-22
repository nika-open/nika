// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Which rows the opening frame carries, and what it says of the whole table.

#![allow(clippy::expect_used, clippy::panic)]

use nika_catalog::admission::tariffs;
use serde_json::Value;

/// The record of a run of `yaml`.
fn record(yaml: &str, model_override: Option<&str>, seated: bool) -> Value {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the fixture parses");
    serde_json::from_str(&super::record(&wf, model_override, seated)).expect("one JSON document")
}

/// The rows of `record`.
fn rows(record: &Value) -> &Vec<Value> {
    record["tariffs"].as_array().expect("the rows")
}

/// The `<provider>/<model>` of each row of `record`.
fn names(record: &Value) -> Vec<String> {
    let text = |row: &Value, key: &str| row[key].as_str().expect("a name").to_owned();
    (rows(record).iter())
        .map(|row| format!("{}/{}", text(row, "provider"), text(row, "model")))
        .collect()
}

/// One `infer:` task on `model`.
fn asks(model: &str) -> String {
    format!(
        "nika: pay\ntasks:\n  t:\n    infer: {{ prompt: hi, model: \"{model}\", max_tokens: 8 }}\n"
    )
}

const OFFLINE: &str = "nika: pay\ntasks:\n  t:\n    exec: { command: [\"echo\", \"x\"] }\n";
const FROM_AN_INPUT: &str = "nika: pay\ninputs:\n  m: { type: string }\ntasks:\n  t:\n    infer: \
                             { prompt: hi, model: \"${{ inputs.m }}\", max_tokens: 8 }\n";

/// xAI answers the retired `grok-3` with `grok-4.3`, and the call is settled at that model's
/// price: the opening frame shows that row, and no other.
#[test]
fn a_retired_name_keeps_the_row_of_the_model_that_answers_it() {
    let kept = record(&asks("xai/grok-3"), None, false);
    assert_eq!(names(&kept), ["xai/grok-4.3"]);
    let answers = record(&asks("xai/grok-4.3"), None, false);
    assert_eq!(
        rows(&kept),
        rows(&answers),
        "at the price of the model that answers"
    );
}

#[test]
fn a_run_keeps_the_rows_of_the_models_it_can_call() {
    let fallback = "nika: pay\ntasks:\n  t:\n    infer:\n      prompt: hi\n      model: \
                    openai/gpt-5.5\n      access:\n        via: openai\n        protocol: api\n        \
                    fallback:\n          - { via: anthropic, protocol: api, model: \
                    anthropic/claude-sonnet-4-6 }\n";
    let two = "nika: pay\nmodel: openai/gpt-5.5\ntasks:\n  a:\n    infer: { prompt: hi, \
               max_tokens: 8 }\n  b:\n    agent: { prompt: hi, model: deepseek/deepseek-v4-pro }\n";
    let own = asks("openai/gpt-5.5");
    let cases: [(&str, String, Option<&str>, &[&str]); 12] = [
        ("no model", OFFLINE.to_owned(), None, &[]),
        (
            "no task reads it",
            OFFLINE.replace("\ntasks", "\nmodel: openai/gpt-5.5\ntasks"),
            None,
            &[],
        ),
        ("its own", own.clone(), None, &["openai/gpt-5.5"]),
        (
            "its own under --model",
            own,
            Some("deepseek/deepseek-v4-pro"),
            &["openai/gpt-5.5"],
        ),
        (
            "two tasks",
            two.to_owned(),
            None,
            &["deepseek/deepseek-v4-pro", "openai/gpt-5.5"],
        ),
        (
            "--model",
            two.to_owned(),
            Some("xai/grok-4.7"),
            &["deepseek/deepseek-v4-pro", "xai/grok-4.7"],
        ),
        (
            "a fallback",
            fallback.to_owned(),
            None,
            &["openai/gpt-5.5", "anthropic/claude-sonnet-4-6"],
        ),
        (
            "a nickname",
            asks("anthropic/opus"),
            None,
            &["anthropic/claude-opus-5-6"],
        ),
        (
            "a provider's other name",
            asks("grok/grok-4.7"),
            None,
            &["xai/grok-4.7"],
        ),
        (
            "a gateway",
            asks("openrouter/openai/gpt-6-luna"),
            None,
            &["openrouter/openai/gpt-6-luna"],
        ),
        (
            "a model with no price here",
            asks("openai/gpt-9"),
            None,
            &[],
        ),
        ("a test model", asks("mock/echo"), None, &[]),
    ];
    for (case, yaml, model_override, expected) in cases {
        let mut kept = names(&record(&yaml, model_override, false));
        kept.sort_unstable();
        let mut expected = expected.to_vec();
        expected.sort_unstable();
        assert_eq!(kept, expected, "{case}");
    }
}

#[test]
fn a_model_known_only_as_the_run_goes_keeps_the_whole_table() {
    let whole = tariffs().count();
    let unnamed = "nika: pay\ntasks:\n  t:\n    agent: { prompt: hi }\n";
    let child = "nika: pay\ntasks:\n  t:\n    invoke: { workflow: ./child.nika }\n";
    let beside = format!("{OFFLINE}  u:\n    invoke: {{ workflow: ./child.nika }}\n");
    let secret = "nika: pay\nsecrets:\n  k: { source: env, key: MY_K }\ntasks:\n  t:\n    infer: \
                  { prompt: hi, model: \"openai/${{ secrets.k }}\", max_tokens: 8 }\n";
    let cases: [(&str, String, bool); 8] = [
        ("an input", FROM_AN_INPUT.to_owned(), false),
        ("a secret", secret.to_owned(), false),
        ("no model at all", unnamed.to_owned(), true),
        ("a nickname a seat reads", asks("anthropic/opus"), true),
        ("a child workflow", child.to_owned(), false),
        ("a child beside a task", beside, false),
        ("a provider nobody knows", asks("acme/one"), false),
        ("no provider", asks("gpt-5.5"), false),
    ];
    for (case, yaml, seated) in cases {
        assert_eq!(rows(&record(&yaml, None, seated)).len(), whole, "{case}");
    }
    // A seat does not hide a model the file names whole.
    assert_eq!(
        names(&record(&asks("anthropic/claude-opus-5-6"), None, true)),
        ["anthropic/claude-opus-5-6"]
    );
}

/// Whatever rows a trace keeps, it names the prices that were in force: the count and the digest
/// are the whole table's, the ones a trace that kept every row gives.
#[test]
fn every_record_identifies_the_whole_table() {
    let whole = record(FROM_AN_INPUT, None, false);
    let mut bare = whole.clone();
    let table = (bare.as_object_mut())
        .and_then(|fields| fields.remove("table"))
        .expect("the table's identity");
    let bytes = serde_json_canonicalizer::to_vec(&bare).expect("canonical bytes");
    assert_eq!(
        table,
        serde_json::json!({
            "rows": tariffs().count(),
            "sha256": nika_event::source_id::sha256_hex(&bytes),
        })
    );
    let one = record(&asks("openai/gpt-5.5"), None, false);
    for kept in [&record(OFFLINE, None, false), &one] {
        for key in ["schema", "projection", "table"] {
            assert_eq!(kept[key], whole[key], "{key}");
        }
    }
    assert_eq!(whole["schema"], "nika/inference-admission@1.3");
    let row = &rows(&one)[0];
    assert!(
        rows(&whole).contains(row),
        "a kept row is the whole one: {row}"
    );
}
