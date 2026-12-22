// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Seam captures of an explicit reasoning effort (R4 B16). Every body below is the one the
//! adapter handed the kernel HTTP effect on the provider's own endpoint, captured by the test
//! double: hermetic evidence of the dispatched bytes, never a network capture.

use std::sync::Arc;

use nika_kernel::ai::provider::{
    InferRequest, Message, ProviderError, ProviderInferDyn, ProviderStreamDyn, ReasoningEffort,
    ReasoningWire, ResponseFormat, Role,
};
use nika_kernel::secret::Secret;
use serde_json::{Value, json};

use crate::registry::{ProviderRegistry, ProvidersConfig, ResolvedProvider};
use crate::test_support::{FakeHttp, collect, resolved_with};

const PRO: &str = "deepseek/deepseek-v4-pro";
/// The exact Flash ID, on its own direct route (CALIBRATION-01).
const FLASH: &str = "deepseek/deepseek-flash";
/// The direct endpoint the normal `DeepSeek` profile dispatches to.
const DIRECT: &str = "https://api.deepseek.com/v1/chat/completions";
const ANSWER: &str = r#"{"model":"deepseek-v4-pro","choices":[{"message":{"content":"{}"},"finish_reason":"stop"}],"usage":{"prompt_tokens":9,"completion_tokens":3}}"#;
const STREAM: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"{}\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);

/// A structured, authoring-shaped request under `cap`, naming `level` when given.
fn request(cap: u32, level: Option<ReasoningEffort>) -> InferRequest {
    let mut req = InferRequest::new("m", vec![Message::text(Role::User, "pick one")]);
    req.max_tokens = Some(cap);
    req.response_format = ResponseFormat::JsonSchema(json!({"type": "object"}));
    req.reasoning_effort = level;
    req
}

/// Every body the double captured, as JSON.
fn sent(fake: &FakeHttp) -> Vec<Value> {
    fake.captured()
        .iter()
        .map(|r| serde_json::from_slice(r.body.as_ref().expect("body")).expect("json"))
        .collect()
}

/// A route resolved under the operator's base-URL override.
fn overridden(fake: &Arc<FakeHttp>, model: &str, url: &str) -> ResolvedProvider<FakeHttp> {
    let id = model.split('/').next().unwrap_or_default();
    let config = ProvidersConfig::new()
        .with_key(id, Secret::new("fixture"))
        .with_base_url(id, url);
    ProviderRegistry::new(Arc::clone(fake), config)
        .resolve(model)
        .expect("resolves")
}

/// The refusal's reason, when the error is the local admission refusal.
fn denied(error: &ProviderError) -> Option<&str> {
    match error {
        ProviderError::AdmissionDenied { reason } => Some(reason),
        ProviderError::Observed { source, .. } => denied(source),
        _ => None,
    }
}

#[tokio::test]
async fn max_rides_the_direct_deepseek_route_as_two_structural_keys() {
    let max = || ReasoningWire::new(Some("enabled".into()), Some("max".into()));
    for cap in [2048, 16_384] {
        let fake = FakeHttp::with_json(200, ANSWER);
        let provider = resolved_with(&fake, PRO, "fixture");
        let response = provider
            .infer(request(cap, Some(ReasoningEffort::Max)))
            .await
            .expect("answer");
        let bodies = sent(&fake);
        assert_eq!(bodies.len(), 1, "{cap}");
        assert_eq!(bodies[0]["thinking"], json!({"type": "enabled"}), "{cap}");
        assert_eq!(bodies[0]["reasoning_effort"], "max", "{cap}: never low");
        assert_eq!(bodies[0]["max_tokens"], cap, "the cap is the caller's");
        assert_eq!(
            response.reasoning_wire,
            Some(max()),
            "read back from the bytes"
        );

        let fake = FakeHttp::with_stream(200, STREAM, 7);
        let provider = resolved_with(&fake, PRO, "fixture");
        let events = collect(
            provider
                .infer_stream(request(cap, Some(ReasoningEffort::Max)))
                .await
                .expect("opens"),
        )
        .await;
        assert!(events.iter().all(Result::is_ok), "{events:?}");
        let bodies = sent(&fake);
        assert_eq!(bodies.len(), 1, "stream {cap}");
        assert_eq!(bodies[0]["stream"], true);
        assert_eq!(bodies[0]["thinking"], json!({"type": "enabled"}), "stream");
        assert_eq!(bodies[0]["reasoning_effort"], "max", "stream {cap}");
    }
}

/// The exact Flash ID asks each level it documents on both doors, on the direct endpoint, for the
/// same model and under the caller's cap (the authoring 16384 and the label 4096): two structural
/// keys added, nothing else moved. Hermetic: the bytes handed the HTTP effect, never the service.
#[tokio::test]
async fn flash_rides_each_documented_level_on_the_direct_route_unchanged() {
    let levels = [
        (ReasoningEffort::Low, "low"),
        (ReasoningEffort::High, "high"),
        (ReasoningEffort::Max, "max"),
    ];
    for (level, word) in levels {
        for cap in [4096, 16_384] {
            let fake = FakeHttp::with_json(200, ANSWER);
            let provider = resolved_with(&fake, FLASH, "fixture");
            let response = provider
                .infer(request(cap, Some(level)))
                .await
                .unwrap_or_else(|e| panic!("{word} {cap}: {e}"));
            let captured = fake.captured();
            assert_eq!(captured.len(), 1, "{word} {cap}");
            assert_eq!(captured[0].url, DIRECT, "{word} {cap}: the direct route");
            let body = &sent(&fake)[0];
            assert_eq!(
                body["model"], "deepseek-flash",
                "{word} {cap}: the exact model"
            );
            assert_eq!(body["thinking"], json!({"type": "enabled"}), "{word} {cap}");
            assert_eq!(body["reasoning_effort"], word, "{word} {cap}");
            assert_eq!(body["max_tokens"], cap, "{word}: the cap is the caller's");
            assert_eq!(
                response.reasoning_wire,
                Some(ReasoningWire::new(
                    Some("enabled".into()),
                    Some(word.into())
                )),
                "{word} {cap}: read back from the bytes"
            );

            let fake = FakeHttp::with_stream(200, STREAM, 7);
            let provider = resolved_with(&fake, FLASH, "fixture");
            let events = collect(
                provider
                    .infer_stream(request(cap, Some(level)))
                    .await
                    .expect("opens"),
            )
            .await;
            assert!(events.iter().all(Result::is_ok), "{events:?}");
            let captured = fake.captured();
            assert_eq!(captured.len(), 1, "stream {word} {cap}");
            assert_eq!(captured[0].url, DIRECT, "stream {word} {cap}");
            let body = &sent(&fake)[0];
            assert_eq!(body["stream"], true);
            assert_eq!(body["model"], "deepseek-flash", "stream {word} {cap}");
            assert_eq!(
                body["thinking"],
                json!({"type": "enabled"}),
                "stream {word}"
            );
            assert_eq!(body["reasoning_effort"], word, "stream {word} {cap}");
            assert_eq!(body["max_tokens"], cap, "stream {word}");
        }
    }
}

#[tokio::test]
async fn no_level_keeps_the_route_bytes_and_the_wire_says_what_went() {
    for (cap, route_default) in [(2048, Some("low")), (16_384, None)] {
        let fake = FakeHttp::with_json(200, ANSWER);
        let provider = resolved_with(&fake, PRO, "fixture");
        let response = provider.infer(request(cap, None)).await.expect("answer");
        let body = &sent(&fake)[0];
        assert!(body.get("thinking").is_none(), "{cap}");
        assert_eq!(
            body.get("reasoning_effort").and_then(Value::as_str),
            route_default,
            "{cap}"
        );
        // Nothing was configured, and the wire reports the route's own default all the same.
        assert_eq!(
            response.reasoning_wire,
            Some(ReasoningWire::new(None, route_default.map(str::to_owned)))
        );
    }
}

/// Assert both doors refuse `max` on `provider` with nothing sent.
async fn refuses_on_both_doors(
    provider: &ResolvedProvider<FakeHttp>,
    fake: &FakeHttp,
    label: &str,
) {
    let error = provider
        .infer(request(2048, Some(ReasoningEffort::Max)))
        .await
        .expect_err(label);
    let reason = denied(&error).unwrap_or_else(|| panic!("{label}: {error}"));
    assert!(
        reason.contains("`max`") && reason.contains("nothing was sent"),
        "{label}: {reason}"
    );
    let Err(error) = provider
        .infer_stream(request(2048, Some(ReasoningEffort::Max)))
        .await
    else {
        panic!("{label}: the stream opened");
    };
    assert!(denied(&error).is_some(), "{label} stream: {error}");
    assert!(fake.captured().is_empty(), "{label}: a byte left");
}

#[tokio::test]
async fn an_unqualified_route_refuses_before_any_byte_on_both_doors() {
    for model in [
        "deepseek/deepseek-flash-0731",
        "deepseek/deepseek-v4-flash",
        "openrouter/deepseek/deepseek-flash",
        "deepseek/deepseek-chat",
        "openai/deepseek-v4-pro",
        "openrouter/deepseek/deepseek-v4-pro",
        "anthropic/claude-sonnet-4-20250514",
        "gemini/gemini-2.5-pro",
        "mock/echo",
    ] {
        let fake = FakeHttp::with_stream(200, STREAM, 7);
        let provider = resolved_with(&fake, model, "fixture");
        refuses_on_both_doors(&provider, &fake, model).await;
    }
    for url in [
        "http://127.0.0.1:9/v1/chat/completions",
        "https://api.deepseek.com/v1/chat/completions/",
        "http://api.deepseek.com/v1/chat/completions",
        "https://api.deepseek.com/v1/chat/completions?beta=true",
        "https://gateway.example/v1/chat/completions",
    ] {
        for model in [PRO, FLASH] {
            let fake = FakeHttp::with_stream(200, STREAM, 7);
            let provider = overridden(&fake, model, url);
            refuses_on_both_doors(&provider, &fake, &format!("{model} {url}")).await;
        }
    }
}

#[tokio::test]
async fn a_level_never_rides_beside_a_budget_or_a_raw_reasoning_key() {
    let tweaks: [fn(&mut InferRequest); 3] = [
        |r| r.thinking_budget = Some(1024),
        |r| {
            r.extra
                .params
                .insert("reasoning_effort".into(), json!("low"));
        },
        |r| {
            r.extra
                .params
                .insert("thinking".into(), json!({"type": "disabled"}));
        },
    ];
    for tweak in tweaks {
        for (model, level) in [(PRO, ReasoningEffort::Max), (FLASH, ReasoningEffort::Low)] {
            let fake = FakeHttp::with_json(200, ANSWER);
            let provider = resolved_with(&fake, model, "fixture");
            let mut req = request(2048, Some(level));
            tweak(&mut req);
            let error = provider.infer(req).await.expect_err("refused");
            assert!(denied(&error).is_some(), "{model}: {error}");
            assert!(fake.captured().is_empty(), "{model}");
        }
    }
}

/// The local servers, resolved with no key.
const LOCAL: [&str; 5] = ["ollama", "lmstudio", "llamacpp", "localai", "vllm"];

/// The body `model`'s own wire hands the HTTP effect for a one-line text request that `set`
/// completes; `None` when the wire refused it before anything was sent.
async fn body_with(model: &str, set: impl FnOnce(&mut InferRequest)) -> Option<Value> {
    let fake = FakeHttp::with_json(200, "{}");
    let id = model.split('/').next().unwrap_or_default();
    let key = if LOCAL.contains(&id) { "" } else { "fixture" };
    let route = resolved_with(&fake, model, key);
    let mut req = InferRequest::new(model, vec![Message::text(Role::User, "x")]);
    req.max_tokens = Some(8000);
    set(&mut req);
    // The body is what is judged: whether `{}` reads as an answer is each dialect's own.
    drop(route.infer(req).await);
    sent(&fake).into_iter().next()
}

/// #2587 · the catalog says which route is sent a task's `thinking:` and the wires send exactly
/// that: on every provider and dialect the body changes if and only if the catalog says the
/// switch or the budget is carried. `nika check` names what is not sent from the same answer, so
/// no part of the block is dropped without a word.
#[tokio::test]
async fn a_body_carries_the_thinking_block_exactly_where_the_catalog_says() {
    let chat = |id: &&str| !matches!(*id, "mock" | "typesafe");
    let any = (crate::profile::CANONICAL_IDS.into_iter())
        .filter(chat)
        .map(|id| format!("{id}/a-model"));
    let named = [
        "deepseek/deepseek-flash",
        "deepseek/deepseek-v4-pro",
        "gemini/gemini-2.5-flash",
        "gemini/gemini-2.5-pro",
        "gemini/gemini-3.5-flash-lite",
        "gemini/gemini-3.8-flash",
        "groq/openai/gpt-oss-120b",
        "anthropic/claude-sonnet-5-5",
        "anthropic/claude-sonnet-4-5-20250929",
        "openai/gpt-6.1-terra",
    ];
    for model in any.chain(named.map(str::to_owned)) {
        let (provider, name) = model.split_once('/').expect("a provider and a model");
        let plain = body_with(&model, |_| {}).await.expect("a body");
        for enabled in [false, true] {
            let body = body_with(&model, |r| r.thinking = Some(enabled)).await;
            assert_eq!(
                body.expect("a body") != plain,
                nika_catalog::carries_thinking_switch(provider, name, enabled),
                "{model}: enabled {enabled}"
            );
        }
        // The Claude 5 models refuse a budget and Ollama takes none: neither sends anything.
        let budget = body_with(&model, |r| r.thinking_budget = Some(2048)).await;
        let refused = provider == "ollama" || nika_catalog::refuses_thinking_budget(provider, name);
        assert_eq!(budget.is_none(), refused, "{model}");
        if let Some(budget) = budget {
            assert_eq!(
                budget != plain,
                nika_catalog::carries_thinking_budget(provider),
                "{model}: a budget"
            );
        }
    }
}

/// #2587 · a typed answer on `DeepSeek` under each reading of `thinking:`, on both doors: off is
/// sent the documented switch and no effort (an effort asks the model to reason), unset keeps the
/// bytes of before, on names the switch. The answer stays JSON under the caller's cap throughout.
#[tokio::test]
async fn a_typed_answer_rides_deepseek_with_thinking_off_unset_and_on() {
    let effort_of = |body: &Value| body.get("reasoning_effort").cloned();
    for (thinking, switch, effort) in [
        (Some(false), Some(json!({"type": "disabled"})), None),
        (None, None, Some(json!("low"))),
        (
            Some(true),
            Some(json!({"type": "enabled"})),
            Some(json!("low")),
        ),
    ] {
        let asked = || {
            let mut req = request(2048, None);
            req.thinking = thinking;
            req
        };
        let fake = FakeHttp::with_json(200, ANSWER);
        let answer = resolved_with(&fake, FLASH, "fixture").infer(asked()).await;
        assert!(answer.is_ok(), "{thinking:?}: {answer:?}");
        let door = FakeHttp::with_stream(200, STREAM, 7);
        let route = resolved_with(&door, FLASH, "fixture");
        let events = collect(route.infer_stream(asked()).await.expect("opens")).await;
        assert!(events.iter().all(Result::is_ok), "{events:?}");
        for body in [sent(&fake), sent(&door)].concat() {
            assert_eq!(
                body.get("thinking"),
                switch.as_ref(),
                "{thinking:?}: {body}"
            );
            assert_eq!(effort_of(&body), effort, "{thinking:?}: {body}");
            assert_eq!(body["response_format"], json!({"type": "json_object"}));
            assert_eq!(body["max_tokens"], 2048, "{thinking:?}");
        }
    }
}

/// `DeepSeek` cuts an answer with no `max_tokens` at 8K tokens once the reasoning is off, where it
/// gives 64K with it on: that 64K rides with the off switch, on every model, and with nothing else.
/// The task's own cap and a raw one of the caller's are kept.
#[tokio::test]
async fn an_uncapped_deepseek_answer_keeps_its_room_when_the_reasoning_is_off() {
    let uncapped = |model: &'static str, thinking: Option<bool>| async move {
        let body = body_with(model, |r| {
            r.max_tokens = None;
            r.thinking = thinking;
        });
        body.await.expect("a body").get("max_tokens").cloned()
    };
    for model in [FLASH, "deepseek/deepseek-v4-pro", "deepseek/a-later-model"] {
        assert_eq!(uncapped(model, Some(false)).await, Some(json!(65_536)));
        assert_eq!(uncapped(model, None).await, None, "{model}: unset");
        assert_eq!(uncapped(model, Some(true)).await, None, "{model}: on");
    }
    let llama = uncapped("llamacpp/a-model", Some(false)).await;
    assert_eq!(llama, None, "DeepSeek's rule alone");

    let own = body_with(FLASH, |r| r.thinking = Some(false)).await;
    assert_eq!(own.expect("a body")["max_tokens"], 8000);
    let raw = body_with(FLASH, |r| {
        r.max_tokens = None;
        r.thinking = Some(false);
        (r.extra.params).insert("max_tokens".to_owned(), json!(300));
    });
    assert_eq!(raw.await.expect("a body")["max_tokens"], 300);
}

/// llama.cpp's own word for off is the effort `none`; `DeepSeek`'s switch is never sent there.
/// An explicit effort and a raw key of the caller's are kept over the switch.
#[tokio::test]
async fn the_switch_is_each_providers_own_word_and_never_replaces_the_callers() {
    let llama = body_with("llamacpp/a-model", |r| r.thinking = Some(false)).await;
    let llama = llama.expect("a body");
    assert_eq!(llama["reasoning_effort"], "none");
    assert!(llama.get("thinking").is_none(), "{llama}");

    let effort = body_with(FLASH, |r| {
        r.thinking = Some(false);
        r.reasoning_effort = Some(ReasoningEffort::Low);
    });
    let effort = effort.await.expect("a body");
    assert_eq!(effort["thinking"], json!({"type": "enabled"}));
    assert_eq!(effort["reasoning_effort"], "low");

    let raw = body_with(FLASH, |r| {
        r.thinking = Some(false);
        r.extra
            .params
            .insert("thinking".to_owned(), json!({"type": "enabled"}));
    });
    let raw = raw.await.expect("a body");
    assert_eq!(raw["thinking"], json!({"type": "enabled"}));
}
