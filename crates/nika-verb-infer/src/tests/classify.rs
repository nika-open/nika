// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The classification lane end to end over the mock wire (spec 02 §Classification · stdlib
//! providers §mock): `mock/echo` answers as a generative model, `mock/decision` natively.

use super::*;
use serde_json::json;

fn verb() -> InferVerb {
    let registry = Arc::new(ProviderRegistry::without_http(
        nika_providers::ProvidersConfig::default(),
    ));
    InferVerb::new(registry, "mock/echo")
}

fn classify(model: &str, floor: Option<f64>) -> InferInput {
    let mut input = InferInput::new("The invoice total is wrong and I was charged twice.");
    input.model = Some(model.to_owned());
    input.classify = Some(
        Classification::new(json!({
            "technical": "a bug or an integration problem",
            "billing": "a payment or subscription issue",
        }))
        .with_min_confidence(floor),
    );
    input
}

/// `mock/echo` answers through the closed schema: the first own key in code-point order, both
/// numbers null, and the record says the model reported none.
#[tokio::test]
async fn a_generative_model_answers_choice_alone() {
    let out = verb()
        .run(classify("mock/echo", None))
        .await
        .expect("classified");
    assert_eq!(
        out.output,
        InferValue::Structured(
            json!({ "choice": "billing", "probabilities": null, "confidence": null })
        )
    );
    let record = out.classified.expect("a record").record();
    assert_eq!(record["interface"], "generative");
    assert_eq!(record["offered"], json!(["billing", "technical", "none"]));
    assert_eq!(record["reported_by"], "none");
    assert!(record.get("cleared").is_none(), "no floor, no verdict");
}

/// `mock/decision` answers natively with the numbers it reports.
#[tokio::test]
async fn a_decision_model_answers_with_its_numbers() {
    let out = verb()
        .run(classify("mock/decision", Some(0.7)))
        .await
        .expect("classified");
    assert_eq!(
        out.output,
        InferValue::Structured(json!({
            "choice": "billing",
            "probabilities": { "billing": 1.0, "none": 0.0, "technical": 0.0 },
            "confidence": 1.0
        }))
    );
    let record = out.classified.expect("a record").record();
    assert_eq!(record["interface"], "decision");
    assert_eq!(record["reported_by"], "model");
    assert_eq!(record["cleared"], json!(true));
    assert_eq!(out.model_resolved, "mock/decision");
}

/// A floor beside a generative model fails every answer (`NIKA-INFER-007`), the answer kept at
/// `details.classification` beside the floor, never the output.
#[tokio::test]
async fn a_floor_on_a_generative_model_fails_with_the_answer_kept() {
    let err = verb()
        .run(classify("mock/echo", Some(0.7)))
        .await
        .expect_err("no confidence clears no floor");
    assert_eq!(
        nika_error::traits::NikaErrorCode::spec_code(&err),
        "NIKA-INFER-007"
    );
    assert!(!nika_error::traits::NikaErrorCode::is_transient(&err));
    let details = VerbInferError::details_of(&err).expect("details");
    assert_eq!(
        details,
        json!({
            "classification": { "choice": "billing", "probabilities": null, "confidence": null },
            "min_confidence": 0.7
        })
    );
    let record = err
        .classified()
        .expect("the record survives the failure")
        .record();
    assert_eq!(record["cleared"], json!(false));
}

/// A decision model refuses a free-text infer and a sampling field before any call.
#[tokio::test]
async fn a_decision_model_is_refused_before_any_call() {
    let mut plain = InferInput::new("Summarize this ticket.");
    plain.model = Some("mock/decision".to_owned());
    let err = verb().run(plain).await.expect_err("refused");
    assert_eq!(
        nika_error::traits::NikaErrorCode::spec_code(&err),
        "NIKA-INFER-008"
    );
    let mut warm = classify("mock/decision", None);
    warm.temperature = Some(0.3);
    let err = verb().run(warm).await.expect_err("refused");
    assert!(err.to_string().contains("temperature:"), "{err}");
    assert!(err.classified().is_none(), "nothing was answered");
}

/// Options rendered at run that break the law fail before any call.
#[tokio::test]
async fn rendered_options_that_break_the_law_are_refused() {
    let mut input = classify("mock/echo", None);
    input.classify = Some(Classification::new(json!({ "only": "x" })).with_none(false));
    let err = verb()
        .run(input)
        .await
        .expect_err("one option under none: false");
    assert_eq!(
        nika_error::traits::NikaErrorCode::spec_code(&err),
        "NIKA-INFER-008"
    );
    assert!(err.to_string().contains("holds 1 entry"), "{err}");
}

/// One `chat/completions` reply whose visible answer is `content`.
fn reply(content: &str) -> String {
    json!({
        "choices": [{ "message": { "content": content }, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 9, "completion_tokens": 4 }
    })
    .to_string()
}

/// Spec 02 §Classification: a `choice` that is not an offered key is never coerced and never
/// mapped to the nearest key. Each reply here is one the `schema:` lane's rescue pass repairs
/// (a case, a space), which the control proves over the same closed schema;
/// the classification fails `NIKA-INFER-002` after its re-asks, with no answer to record.
#[tokio::test]
async fn a_generative_choice_is_never_coerced_to_an_offered_key() {
    for content in [
        r#"{"choice": "Billing"}"#,
        r#"{"choice": " billing "}"#,
        r#"{"choice": "BILLING"}"#,
    ] {
        let body = reply(content);
        let seam = SeamHttp::with_json(&[&body, &body, &body]);
        let err = openai_verb(&seam)
            .run(classify("openai/gpt-4o-mini", None))
            .await
            .expect_err(content);
        assert_eq!(
            nika_error::traits::NikaErrorCode::spec_code(&err),
            "NIKA-INFER-002",
            "{content}: {err}"
        );
        assert!(err.classified().is_none(), "{content}: nothing to record");
        assert_eq!(
            seam.captured().len(),
            3,
            "{content}: asked again, not repaired"
        );

        let seam = SeamHttp::with_json(&[&body]);
        let mut schema = InferInput::new("Which?");
        schema.schema = Some(json!({
            "type": "object", "additionalProperties": false, "required": ["choice"],
            "properties": { "choice": { "type": "string", "enum": ["billing", "technical"] } }
        }));
        let out = openai_verb(&seam).run(schema).await.expect("rescued");
        assert_eq!(
            out.output,
            InferValue::Structured(json!({ "choice": "billing" })),
            "{content}: a plain schema: keeps its rescue"
        );
    }
}

/// The same lane with the exact key: one call, the key as written.
#[tokio::test]
async fn a_generative_choice_written_exactly_is_the_answer() {
    let body = reply(r#"{"choice": "none"}"#);
    let seam = SeamHttp::with_json(&[&body]);
    let out = openai_verb(&seam)
        .run(classify("openai/gpt-4o-mini", None))
        .await
        .expect("classified");
    assert_eq!(
        out.output,
        InferValue::Structured(
            json!({ "choice": "none", "probabilities": null, "confidence": null })
        )
    );
    assert_eq!(seam.captured().len(), 1);
}
