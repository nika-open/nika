// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The runtime's `typesafe` provider against the live service (spec 02 §Classification): one
//! paid call, run only on request (`cargo test -p nika-cli-host-typesafe -- --ignored
//! the_runtime_provider_classifies_live`) with `TYPESAFE_API_KEY` set. The key is never printed.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_methods,
    reason = "a live harness: the key comes by env"
)]

use std::sync::Arc;

use nika_http::ReqwestHttp;
use nika_kernel::ai::provider::{
    ChoiceFormat, ContentBlock, InferRequest, Message, ResponseFormat, Role,
};
use nika_kernel::secret::Secret;
use nika_providers::{ProviderRegistry, ProvidersConfig};
use serde_json::Value;

#[tokio::test]
#[ignore = "a paid call to the live TypeSafe service; needs TYPESAFE_API_KEY"]
async fn the_runtime_provider_classifies_live() {
    let key = std::env::var("TYPESAFE_API_KEY").expect("TYPESAFE_API_KEY is set");
    let http = Arc::new(ReqwestHttp::new().expect("an http client"));
    let config = ProvidersConfig::default().with_key("typesafe", Secret::new(key));
    let provider = ProviderRegistry::new(http, config)
        .resolve("typesafe/jev-1.14.0")
        .expect("typesafe resolves");
    let mut request = InferRequest::new(
        "jev-1.14.0",
        vec![Message::text(
            Role::User,
            "The invoice total is wrong and I was charged twice.".to_owned(),
        )],
    );
    let options = [
        ("billing", "a payment or subscription issue"),
        ("technical", "a bug or an integration problem"),
    ]
    .into_iter()
    .map(|(k, c)| (k.to_owned(), c.to_owned()))
    .collect();
    request.response_format = ResponseFormat::Choice(ChoiceFormat::new(options, true));
    let (response, report) = provider.infer_reported(request).await.expect("answered");
    let ContentBlock::Text { text } = &response.content[0] else {
        panic!("a text answer");
    };
    let answer: Value = serde_json::from_str(text).expect("JSON");
    let choice = answer["choice"].as_str().expect("a choice");
    assert!(
        ["billing", "technical", "none"].contains(&choice),
        "{answer}"
    );
    if let Some(confidence) = answer["confidence"].as_f64() {
        assert!((0.0..=1.0).contains(&confidence), "{answer}");
    }
    assert!(
        response.usage_reported,
        "the input is billed, so its count is reported"
    );
    assert!(response.usage.input_tokens > 0, "{answer}");
    assert_eq!(report.inference_calls.len(), 1, "one physical request");
}
