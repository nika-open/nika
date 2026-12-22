// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A retired name its provider answers with another model (#1737): the answer the catalogue
//! records is accepted on the provider's own route, both names kept, at the price of the model
//! that answered. Any other name, and any other route, keep the strict rule. No provider call.
use super::*;
use crate::retry::BillingRoute;
use crate::{ProviderRegistry, ProvidersConfig};
use nika_kernel::ai::provider::{
    ContentBlock, InferRequest, InferResponse, Message, Role, StopReason,
};
use nika_kernel::http::{HttpError, HttpPostDyn, HttpRequest, HttpResponse, HttpStreamResponse};
use nika_kernel::secret::Secret;
use nika_types::cost::InferenceCall;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const XAI: &str = "https://api.x.ai/v1/chat/completions";
const GATEWAY: &str = "https://gateway.example/v1/chat/completions";
const GEMINI: &str = "https://generativelanguage.googleapis.com/v1beta";
const PROJECT: &[u8] = b"canonical/project/a";
/// 100 input tokens at 1,250 and 20 output tokens at 2,500 nano-dollars: what grok-4.3 costs.
const AT_GROK_43: Cost = Cost::new(175_000);

/// Answers every request as the model it is told to, with a complete xAI usage object.
struct Answers {
    calls: AtomicUsize,
    named: &'static str,
    endpoint: &'static str,
}
impl HttpPostDyn for Answers {
    fn supports_single_attempt(&self) -> bool {
        true
    }
    async fn post(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(req.url, self.endpoint);
        let body: Value = serde_json::from_slice(req.body.as_ref().expect("body")).expect("json");
        assert_eq!(body["model"], "grok-3", "the name written is the name sent");
        let reply = json!({
            "id": "xai-1", "model": self.named,
            "choices": [{"message": {"content": "46"}, "finish_reason": "stop"}],
            "usage": {
                "prompt_tokens": 100, "completion_tokens": 20, "total_tokens": 120,
                "prompt_tokens_details": {
                    "text_tokens": 100, "audio_tokens": 0, "image_tokens": 0, "cached_tokens": 0
                },
                "completion_tokens_details": {
                    "reasoning_tokens": 0, "audio_tokens": 0,
                    "accepted_prediction_tokens": 0, "rejected_prediction_tokens": 0
                },
                "num_sources_used": 0, "cost_in_usd_ticks": 1_750_000
            },
        });
        Ok(HttpResponse::new(
            200,
            BTreeMap::new(),
            reply.to_string().into(),
            self.endpoint,
        ))
    }
    async fn send_streaming(&self, _: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        panic!("bounded inference must not stream");
    }
}

/// The choice of one Run to go on `xai/grok-3` at `endpoint` at an unknown cost.
fn choice(endpoint: &str) -> UnknownCostChoice {
    UnknownCostChoice::new(
        "candidate".into(),
        "invocation".into(),
        "xai".into(),
        "grok-3".into(),
        endpoint.into(),
        2,
        40,
        Duration::from_secs(10),
    )
    .expect("choice")
}

/// The price an operator declares for `xai/grok-3`: $3 and $15 per million.
fn declared() -> DeclaredTariff {
    DeclaredTariff::new(
        &choice(XAI),
        "operator".into(),
        "USD".into(),
        TariffUnit::PerMillionTokens,
        [3.0, 15.0, 3.0],
        "contract".into(),
        "v1".into(),
    )
    .expect("tariff")
}

/// The confirmed unknown cost of one Run under `choice`.
fn confirmed(choice: UnknownCostChoice) -> InferenceAdmission {
    let policy = UnknownCostPolicy::new(
        true,
        HardMonetaryCap::Absent,
        HardMonetaryCap::Absent,
        HardMonetaryCap::Absent,
        None,
        None,
    );
    InferenceAdmission::new_unknown(choice, policy)
        .expect("account")
        .for_scope("candidate", "invocation")
        .expect("scope")
}

/// One call to `xai/grok-3` at `endpoint`, answered by `named`: whether the answer was accepted,
/// what the call records, the requests sent and the account.
async fn asked(
    named: &'static str,
    endpoint: &'static str,
) -> (bool, InferenceCall, usize, InferenceAdmission) {
    let http = Arc::new(Answers {
        calls: AtomicUsize::new(0),
        named,
        endpoint,
    });
    let mut config = ProvidersConfig::new().with_key("xai", Secret::new("fixture"));
    if endpoint != XAI {
        config = config.with_base_url("xai", endpoint);
    }
    let account = confirmed(choice(endpoint));
    let registry =
        ProviderRegistry::new(http.clone(), config).with_inference_admission(account.clone());
    let provider = registry.resolve("xai/grok-3").expect("confirmed route");
    let mut request = InferRequest::new("xai/grok-3", vec![Message::text(Role::User, "primes?")]);
    request.max_tokens = Some(40);
    let (accepted, report) = match provider.infer_reported(request).await {
        Ok((_, report)) => (true, report),
        Err((_, report)) => (false, *report),
    };
    let [call] = report.inference_calls.as_slice() else {
        panic!("one dispatch observation: {report:?}");
    };
    let sent = http.calls.load(Ordering::SeqCst);
    (accepted, call.clone(), sent, account)
}

fn pricing(call: &InferenceCall) -> Value {
    serde_json::from_str(call.pricing.as_deref().expect("provenance")).expect("JSON")
}

/// xAI answers `grok-3` with `grok-4.3`, as its page says: one request, accepted. The call and
/// the account keep the name written and the one that answered, at the price of the latter.
#[tokio::test]
async fn the_model_the_catalogue_records_answers_a_retired_name() {
    let (accepted, call, sent, account) = asked("grok-4.3", XAI).await;
    assert!(accepted, "a redirect the catalogue records is an answer");
    assert_eq!(sent, 1);
    assert_eq!(call.route.as_ref().expect("route").model, "grok-3");
    assert_eq!(call.response_model.as_deref(), Some("grok-4.3"));
    assert_eq!(call.known_estimate(), Some(AT_GROK_43));
    let priced = pricing(&call);
    assert_eq!(priced["kind"], "provider_reported_charge");
    assert_eq!(priced["route"]["model"], "grok-4.3");

    let receipt = account.snapshot().expect("receipt");
    assert_eq!(receipt.state, AdmissionState::Open);
    assert_eq!(receipt.estimated, AT_GROK_43);
    assert_eq!(receipt.unknown_calls, 0);
    let attempt = &receipt.unknown_attempts[0];
    assert_eq!(attempt.choice.model(), "grok-3");
    assert_eq!(attempt.response_model.as_deref(), Some("grok-4.3"));
    assert_eq!(attempt.pricing["route"]["model"], "grok-4.3");

    // A Session reads the closed account back as completed, at the provider's own origin only.
    account.close("done").expect("close");
    let kept = account.snapshot().expect("receipt").durable_observation();
    assert!(CompletedCostReport::read(std::slice::from_ref(&kept)).is_ok());
    let mut elsewhere = kept;
    elsewhere["unknown_cost"]["origin"] = json!("https://gateway.example:443");
    elsewhere["unknown_attempts"][0]["choice"]["origin"] = json!("https://gateway.example:443");
    assert!(CompletedCostReport::read(&[elsewhere]).is_err());
}

/// The name itself answers as before; any other name contradicts the choice after one request,
/// and nothing is priced. A gateway serves models of its own: the redirect of xAI's page says
/// nothing of it, so the same answer contradicts the choice there.
#[tokio::test]
async fn another_name_or_another_route_keeps_the_strict_rule() {
    let (accepted, call, sent, _) = asked("grok-3", XAI).await;
    assert!(accepted && sent == 1);
    assert_eq!(call.known_estimate(), Some(AT_GROK_43));
    assert_eq!(pricing(&call)["route"]["model"], "grok-3");
    for (named, endpoint) in [
        ("grok-4.7", XAI),
        ("grok-4.3-latest", XAI),
        ("grok-4.3", GATEWAY),
    ] {
        let (accepted, call, sent, account) = asked(named, endpoint).await;
        assert!(!accepted, "{named} at {endpoint}");
        assert_eq!(sent, 1, "{named} at {endpoint}");
        assert_eq!(call.response_model.as_deref(), Some(named));
        assert_eq!(call.known_estimate(), None, "{named} at {endpoint}");
        let receipt = account.snapshot().expect("receipt");
        assert_eq!(receipt.state, AdmissionState::Uncertain, "{named}");
        assert_eq!(receipt.estimated, Cost::zero(), "{named}");
    }
}

/// 100 input and 20 output tokens, complete, answered by `named`.
fn reply(named: &str) -> InferResponse {
    let mut r = InferResponse::new(
        vec![ContentBlock::Text { text: "ok".into() }],
        TokenUsage::new(100, 20),
        StopReason::EndTurn,
    );
    r.usage_completeness = UsageCompleteness::Complete;
    r.gen_ai.response_model = Some(named.into());
    r
}

/// Under an allowance, a retired Gemini name settles at the tariff of the model that answers it,
/// and the kept account restores with that settlement. An answer without complete usage stays
/// held at the reservation, with the price of the name written beside it, as before.
#[test]
fn an_allowance_settles_the_model_that_answers_at_its_own_price() {
    for (written, answers, settled, own) in [
        (
            "gemini-2.5-pro",
            "gemini-3.8-flash",
            100 * 1_500 + 20 * 7_500,
            100 * 1_250 + 20 * 10_000,
        ),
        (
            "gemini-2.5-flash",
            "gemini-3.5-flash-lite",
            100 * 300 + 20 * 2_500,
            100 * 300 + 20 * 2_500,
        ),
        (
            "gemini-4-argon",
            "gemini-4-carbon",
            100 * 4_000 + 20 * 20_000,
            100 * 4_000 + 20 * 20_000,
        ),
    ] {
        for (named, complete) in [
            (answers, true),
            (answers, false),
            ("gemini-3.6-flash", true),
        ] {
            let account = InferenceAdmission::new(Cost::new(10_000_000_000)).expect("ten dollars");
            let mut call = account
                .reserve("gemini", written, GEMINI, 8192)
                .expect("reservation");
            call.sent().expect("dispatch");
            let mut r = reply(named);
            if !complete {
                r.usage_completeness = UsageCompleteness::Unknown;
            }
            let accepted = named == answers && complete;
            assert_eq!(call.settle(&r).is_ok(), accepted, "{written} by {named}");
            drop(call);
            let receipt = account.snapshot().expect("receipt");
            let attempt = &receipt.attempts[0];
            assert_eq!(attempt.model, written);
            assert_eq!(attempt.response_model.as_deref(), Some(named));
            assert_eq!(
                attempt.estimated,
                accepted.then_some(Cost::new(settled)),
                "{written} by {named}"
            );
            assert_eq!(
                attempt.reported_estimate,
                Some(Cost::new(if accepted { settled } else { own })),
                "{written} by {named}"
            );
            let kept = account.checkpoint(PROJECT).expect("checkpoint");
            let (again, _) = InferenceAdmission::from_checkpoint(&kept, PROJECT)
                .unwrap_or_else(|e| panic!("{written} by {named}: {e}"));
            let again = again.snapshot().expect("restored");
            assert_eq!(again.attempts, receipt.attempts, "{written} by {named}");
            assert_eq!(again.estimated, receipt.estimated, "{written} by {named}");
        }
    }
}

/// Without an account, the record of a call prices the model that answered, from that model's own
/// row; a price the operator declared is the written name's, so it prices that name's answers only.
#[test]
fn a_call_records_the_price_of_the_model_that_answered() {
    let observed = |provider: &str, model: &str, endpoint: &str, named, declared| {
        let route = BillingRoute::new(provider.into(), model.into(), endpoint.into());
        let mut call = None;
        crate::retry::record(&mut call, route.as_ref(), Some(&reply(named)), declared);
        call.expect("one call")
    };
    let pro = format!("{GEMINI}/models/gemini-2.5-pro:generateContent");
    let call = observed("gemini", "gemini-2.5-pro", &pro, "gemini-3.8-flash", None);
    assert_eq!(
        call.known_estimate(),
        Some(Cost::new(100 * 1_500 + 20 * 7_500))
    );
    assert_eq!(call.route.as_ref().expect("route").model, "gemini-2.5-pro");
    assert_eq!(
        pricing(&call)["route"]["endpoint"],
        format!("{GEMINI}/models/gemini-3.8-flash:generateContent")
    );
    let elsewhere = "https://gateway.example/models/gemini-2.5-pro:generateContent";
    for (endpoint, named) in [
        (pro.as_str(), "gemini-3.6-flash"),
        (elsewhere, "gemini-3.8-flash"),
    ] {
        let call = observed("gemini", "gemini-2.5-pro", endpoint, named, None);
        assert_eq!(call.known_estimate(), None, "{named} at {endpoint}");
    }

    let declared = declared();
    for (named, cost, kind) in [
        (
            "grok-3",
            Cost::new(100 * 3_000 + 20 * 15_000),
            "user_declared_estimate_not_invoice",
        ),
        ("grok-4.3", AT_GROK_43, "catalog_estimate_not_invoice"),
    ] {
        let call = observed("xai", "grok-3", XAI, named, Some(&declared));
        assert_eq!(call.known_estimate(), Some(cost), "{named}");
        assert_eq!(pricing(&call)["kind"], kind, "{named}");
    }
}

/// Nor does a declared price settle the account of a choice when the other model answered: the
/// reply settles at that model's tariff, the written name's own reply at the declared price.
#[test]
fn a_declared_price_settles_only_the_name_it_was_declared_for() {
    for (named, cost, kind) in [
        (
            "grok-3",
            Cost::new(100 * 3_000 + 20 * 15_000),
            "user_declared_estimate_not_invoice",
        ),
        ("grok-4.3", AT_GROK_43, "catalog_estimate_not_invoice"),
    ] {
        let choice = (choice(XAI).with_declared_tariff(declared())).expect("its own price");
        let account = confirmed(choice);
        let mut call = account.reserve("xai", "grok-3", XAI, 40).expect("request");
        call.sent().expect("dispatch");
        call.settle(&reply(named)).expect("an answer");
        let receipt = account.snapshot().expect("receipt");
        let attempt = &receipt.unknown_attempts[0];
        assert_eq!(attempt.estimated, Some(cost), "{named}");
        assert_eq!(attempt.native_estimated_nano, Some(cost.nano_usd));
        assert_eq!(attempt.pricing["kind"], kind, "{named}");
        assert_eq!(receipt.estimated, cost, "{named}");
    }
}

/// The provider's page says another model answers a retired name; a reply that keeps the retired
/// name does not say which one did. It counts at the dearer of the two prices for its usage,
/// never at the cheaper, in the call's record and in an allowance alike. The kept account
/// restores with that settlement, and so does one that settled the name at its own price, as an
/// account did before its model was retired.
#[test]
fn a_reply_that_keeps_the_retired_name_counts_at_the_dearer_price() {
    let endpoint = format!("{GEMINI}/models/gemini-2.5-pro:generateContent");
    let replacement = "gemini-3.8-flash";
    for (input, output, cost, own, priced) in [
        // Input weighs: 1,500 against 1,250 a token.
        (100_000, 1_000, 157_500_000, 135_000_000, replacement),
        // Output weighs: 10,000 against 7,500 a token.
        (1_000, 8_000, 81_250_000, 81_250_000, "gemini-2.5-pro"),
    ] {
        let mut r = reply("gemini-2.5-pro");
        r.usage = TokenUsage::new(input, output);
        let route = BillingRoute::new("gemini".into(), "gemini-2.5-pro".into(), endpoint.clone());
        let mut call = None;
        crate::retry::record(&mut call, route.as_ref(), Some(&r), None);
        let call = call.expect("one call");
        assert_eq!(call.known_estimate(), Some(Cost::new(cost)));
        assert_eq!(pricing(&call)["route"]["model"], priced);
        assert_eq!(call.route.as_ref().expect("route").model, "gemini-2.5-pro");
        assert_eq!(call.response_model.as_deref(), Some("gemini-2.5-pro"));

        let account = InferenceAdmission::new(Cost::new(10_000_000_000)).expect("ten dollars");
        let mut call = account
            .reserve("gemini", "gemini-2.5-pro", GEMINI, 8192)
            .expect("reservation");
        call.sent().expect("dispatch");
        call.settle(&r).expect("its own name answers");
        drop(call);
        let receipt = account.snapshot().expect("receipt");
        assert_eq!(receipt.estimated, Cost::new(cost));
        assert_eq!(receipt.attempts[0].reported_estimate, Some(Cost::new(cost)));
        for settled in [cost, own] {
            {
                let mut state = account.lock().expect("state");
                state.estimated = Cost::new(settled);
                state.attempts[0].estimated = Some(Cost::new(settled));
                state.attempts[0].reported_estimate = Some(Cost::new(settled));
            }
            let kept = account.checkpoint(PROJECT).expect("checkpoint");
            let (again, _) = InferenceAdmission::from_checkpoint(&kept, PROJECT).expect("restored");
            assert_eq!(
                again.snapshot().expect("restored").estimated,
                Cost::new(settled)
            );
        }
    }
}
