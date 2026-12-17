// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The System One wire over a stub transport: no byte leaves the process.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use nika_kernel::ai::provider::{
    ChoiceFormat, ContentBlock, InferRequest, Message, ProviderError, ResponseFormat, Role,
    UsageCompleteness,
};
use nika_kernel::secret::Secret;
use nika_types::cost::Cost;
use serde_json::{Value, json};

use crate::registry::{ProviderRegistry, ProvidersConfig};
use crate::test_support::FakeHttp;

fn registry(http: &Arc<FakeHttp>) -> ProviderRegistry<FakeHttp> {
    let config = ProvidersConfig::default()
        .with_base_url("typesafe", "https://typesafe.example")
        .with_key("typesafe", Secret::new("ts-test-key"));
    ProviderRegistry::new(Arc::clone(http), config)
}

fn classify(system: Option<&str>) -> InferRequest {
    let mut messages = Vec::new();
    if let Some(system) = system {
        messages.push(Message::text(Role::System, system.to_owned()));
    }
    messages.push(Message::text(Role::User, "I was charged twice.".to_owned()));
    let mut request = InferRequest::new("jev-1.14.0", messages);
    let options = [
        ("technical", "a bug or an integration problem"),
        ("billing", "a payment or subscription issue"),
    ]
    .into_iter()
    .map(|(k, c)| (k.to_owned(), c.to_owned()))
    .collect();
    request.response_format = ResponseFormat::Choice(ChoiceFormat::new(options, true));
    request
}

const ANSWERED: &str = r#"{"model":"jev-1.14.0","answers":{"classify":{"type":"choice","choice":"billing","probabilities":{"billing":0.86,"technical":0.09,"none":0.05},"confidence":0.86}},"usage":{"input_tokens":212,"output_tokens":0,"billing_units":1}}"#;

fn body_of(http: &FakeHttp) -> Value {
    let sent = http.captured();
    assert_eq!(sent.len(), 1, "one request per question");
    serde_json::from_slice(sent[0].body.as_ref().expect("a body")).expect("JSON")
}

#[tokio::test]
async fn one_choice_question_is_sent_with_none_as_its_own_criterion() {
    let http = FakeHttp::with_json(200, ANSWERED);
    let provider = registry(&http)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    provider
        .infer_reported(classify(Some("Route the ticket.")))
        .await
        .expect("answered");
    let sent = &http.captured()[0];
    assert_eq!(sent.url, "https://typesafe.example/v1/systemone");
    assert_eq!(sent.headers["authorization"], "Bearer ts-test-key");
    assert_eq!(
        body_of(&http),
        json!({"model": "jev-1.14.0", "state": {"input": "I was charged twice."},
               "questions": {"classify": {"type": "choice", "instructions": "Route the ticket.",
                 "criteria": {"billing": "a payment or subscription issue",
                              "technical": "a bug or an integration problem",
                              "none": "none of the other options fits"}}}})
    );
}

#[tokio::test]
async fn without_system_the_instructions_are_the_fixed_sentence() {
    let http = FakeHttp::with_json(200, ANSWERED);
    let provider = registry(&http)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    provider
        .infer_reported(classify(None))
        .await
        .expect("answered");
    let instructions = &body_of(&http)["questions"]["classify"]["instructions"];
    assert_eq!(instructions, super::INSTRUCTIONS);
}

#[tokio::test]
async fn the_answer_keeps_the_reported_numbers_and_the_billed_input() {
    let http = FakeHttp::with_json(200, ANSWERED);
    let provider = registry(&http)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    let (response, report) = provider
        .infer_reported(classify(None))
        .await
        .expect("answered");
    let ContentBlock::Text { text } = &response.content[0] else {
        panic!("a text answer");
    };
    let answer: Value = serde_json::from_str(text).expect("JSON");
    assert_eq!(
        answer,
        json!({"choice": "billing",
               "probabilities": {"technical": 0.09, "billing": 0.86, "none": 0.05},
               "confidence": 0.86})
    );
    assert_eq!(
        (response.usage.input_tokens, response.usage.output_tokens),
        (212, 0)
    );
    assert!(response.usage_reported);
    assert_eq!(report.inference_calls.len(), 1, "one billed call");
}

/// A call to the service's own endpoint is priced from the catalog's rate: 212 input tokens at
/// $0.042 per million are $0.000008904, 8,904 nano-dollars, and the output is free. The same
/// answer behind another base is no official route, so its price stays unknown, never zero.
#[tokio::test]
async fn a_call_to_the_services_own_endpoint_is_priced_from_its_input() {
    let http = FakeHttp::with_json(200, ANSWERED);
    let config = ProvidersConfig::default().with_key("typesafe", Secret::new("ts-test-key"));
    let provider = ProviderRegistry::new(Arc::clone(&http), config)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    let (response, report) = provider
        .infer_reported(classify(None))
        .await
        .expect("answered");
    assert_eq!(
        http.captured()[0].url,
        "https://api.typesafe.ai/v1/systemone"
    );
    assert_eq!(response.usage_completeness, UsageCompleteness::Complete);
    let call = &report.inference_calls[0];
    assert!(call.usage_complete);
    assert_eq!(call.estimated_usd, Some(Cost::new(8_904)));

    let http = FakeHttp::with_json(200, ANSWERED);
    let gateway = registry(&http)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    let (_, report) = gateway
        .infer_reported(classify(None))
        .await
        .expect("answered");
    assert_eq!(report.inference_calls[0].estimated_usd, None);
}

/// A redirect is never followed: the 3xx is the answer, and the prompt, the criteria and the
/// key go nowhere else.
#[tokio::test]
async fn a_redirect_is_refused_never_followed() {
    let http = FakeHttp::with_json(307, "");
    let provider = registry(&http)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    let Err((err, _)) = provider.infer_reported(classify(None)).await else {
        panic!("a redirect answers nothing");
    };
    let sent = http.captured();
    assert_eq!(sent.len(), 1, "{err}");
    assert!(!sent[0].follow_redirects);
    assert!(err.to_string().contains("307"), "{err}");
}

#[tokio::test]
async fn an_unreported_probability_map_reads_null() {
    let http = FakeHttp::with_json(
        200,
        r#"{"model":"jev-1.14.0","answers":{"classify":{"type":"choice","choice":"none"}}}"#,
    );
    let provider = registry(&http)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    let (response, _) = provider
        .infer_reported(classify(None))
        .await
        .expect("answered");
    let ContentBlock::Text { text } = &response.content[0] else {
        panic!("a text answer");
    };
    assert_eq!(
        serde_json::from_str::<Value>(text).expect("JSON"),
        json!({"choice": "none", "probabilities": null, "confidence": null})
    );
    assert!(
        !response.usage_reported && response.usage_completeness == UsageCompleteness::Unknown,
        "no input count: the spend is unknown, never zero"
    );
}

#[tokio::test]
async fn a_refusal_is_read_by_its_closed_reason_never_its_words() {
    let http = FakeHttp::with_json(
        400,
        r#"{"detail":{"error_type":"max_tokens_exceeded","message":"echo I was charged twice"}}"#,
    );
    let provider = registry(&http)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    let Err((err, _)) = provider.infer_reported(classify(None)).await else {
        panic!("refused");
    };
    assert!(
        matches!(err, ProviderError::ContextOverflow { .. }),
        "{err:?}"
    );
    assert!(!err.to_string().contains("charged"), "{err}");

    let http = FakeHttp::with_json(400, r#"{"detail":{"error_type":"api_usage_error"}}"#);
    let provider = registry(&http)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    let Err((err, _)) = provider.infer_reported(classify(None)).await else {
        panic!("refused");
    };
    assert!(err.to_string().contains("api_usage_error"), "{err}");
    assert!(!err.is_transient());
}

#[tokio::test]
async fn a_free_text_request_is_refused_before_any_byte_leaves() {
    let http = FakeHttp::with_json(200, ANSWERED);
    let provider = registry(&http)
        .resolve("typesafe/jev-1.14.0")
        .expect("resolves");
    let mut request = classify(None);
    request.response_format = ResponseFormat::Text;
    let Err((err, _)) = provider.infer_reported(request).await else {
        panic!("refused");
    };
    assert!(err.to_string().contains("decision model"), "{err}");
    assert!(
        err.to_string()
            .contains(nika_types::classify::DECISION_ANSWERS),
        "#2368 · {err}"
    );
    assert!(http.captured().is_empty());
}
