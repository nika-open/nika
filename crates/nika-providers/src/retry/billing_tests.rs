// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
use super::billing::observe;
use super::{BillingRoute, TransportReport};
use crate::admission::{HardMonetaryCap, InferenceAdmission, UnknownCostPolicy};
use nika_kernel::ai::provider::{
    InferRequest, InferResponse, ProviderInferDyn, StopReason, TokenUsage, UsageCompleteness,
};
use nika_kernel::prelude::NikaErrorCode;
use nika_types::cost::Cost;

fn route(endpoint: &str) -> BillingRoute {
    BillingRoute::new("deepseek".into(), "deepseek-v4-pro".into(), endpoint.into()).expect("safe")
}
fn response() -> InferResponse {
    let mut usage = TokenUsage::new(100, 10);
    usage.cache_read_tokens = Some(80);
    let mut r = InferResponse::new(vec![], usage, StopReason::EndTurn);
    r.usage_completeness = UsageCompleteness::Complete;
    r.gen_ai.response_model = Some("deepseek-v4-pro".into());
    r
}
const OFFICIAL: &str = "https://api.deepseek.com/v1/chat/completions";

#[test]
fn s80_peak_cache_price_requires_exact_route_and_returned_model() {
    let good = route(OFFICIAL);
    let r = response();
    let call = observe(Some(&good), Some(&r), None);
    assert_eq!(call.known_estimate(), Some(Cost::new(69_520)));
    assert_eq!(call.route.as_ref().expect("route").model, "deepseek-v4-pro");
    for endpoint in [
        "https://evil.example/v1/chat/completions",
        "https://api.deepseek.com/v1/other",
        "http://127.0.0.1:8000/v1/chat/completions",
    ] {
        assert_eq!(
            observe(Some(&route(endpoint)), Some(&r), None).known_estimate(),
            None
        );
    }
    let mut wrong = good.clone();
    wrong.model = "deepseek-v4-pro-suffix".into();
    assert_eq!(observe(Some(&wrong), Some(&r), None).known_estimate(), None);
    let mut returned = r.clone();
    returned.gen_ai.response_model = Some("deepseek-v4-flash".into());
    let mismatched = observe(Some(&good), Some(&returned), None);
    assert_eq!(mismatched.known_estimate(), None);
    assert_eq!(
        mismatched.response_model.as_deref(),
        Some("deepseek-v4-flash")
    );
    returned.gen_ai.response_model = None;
    assert_eq!(
        observe(Some(&good), Some(&returned), None).known_estimate(),
        None
    );
}

#[test]
fn s80_absent_or_partial_usage_and_absent_route_are_unknown() {
    let route = route(OFFICIAL);
    let mut r = response();
    r.usage_reported = false;
    let call = observe(Some(&route), Some(&r), None);
    assert!(call.usage.is_none());
    assert_eq!(call.known_estimate(), None);
    r.usage_reported = true;
    r.usage_completeness = UsageCompleteness::Unknown;
    assert_eq!(observe(Some(&route), Some(&r), None).known_estimate(), None);
    r.usage_completeness = UsageCompleteness::Complete;
    assert_eq!(observe(None, Some(&r), None).known_estimate(), None);
    r.usage.cache_read_tokens = Some(101);
    assert_eq!(observe(Some(&route), Some(&r), None).known_estimate(), None);
}

#[test]
fn s80_mixed_routes_keep_individual_estimates_and_eur_stays_unknown_usd() {
    let mut a = TransportReport::new();
    a.record(Some(observe(
        Some(&route(OFFICIAL)),
        Some(&response()),
        None,
    )));
    let mut b = TransportReport::new();
    let eur = BillingRoute::new(
        "openai".into(),
        "gpt-oss-120b".into(),
        "https://api.scaleway.ai/v1/chat/completions".into(),
    )
    .expect("route");
    let mut r = response();
    r.gen_ai.response_model = Some("gpt-oss-120b".into());
    let call = observe(Some(&eur), Some(&r), None);
    assert_eq!(call.known_estimate(), None);
    let provenance: serde_json::Value =
        serde_json::from_str(call.pricing.as_deref().expect("pricing")).expect("JSON");
    assert_eq!(provenance["currency"], "EUR");
    b.record(Some(call));
    a.absorb(&b);
    assert!(a.billing_route.is_none());
    assert_eq!(a.inference_calls.len(), 2);
    assert_eq!(
        a.inference_calls[0].known_estimate(),
        Some(Cost::new(69_520))
    );
    assert_eq!(a.inference_calls[1].known_estimate(), None);
}

#[test]
fn s80_declared_observation_is_never_a_catalog_estimate() {
    use crate::admission::{DeclaredTariff, TariffUnit, UnknownCostChoice};
    let choice = UnknownCostChoice::new(
        "candidate".into(),
        "invocation".into(),
        "deepseek".into(),
        "deepseek-v4-pro".into(),
        OFFICIAL.into(),
        1,
        64,
        std::time::Duration::from_secs(1),
    )
    .expect("choice");
    let declared = DeclaredTariff::new(
        &choice,
        "operator-contract".into(),
        "USD".into(),
        TariffUnit::PerMillionTokens,
        [2.0, 3.0, 1.0],
        "contract-local".into(),
        "v1".into(),
    )
    .expect("tariff");
    let call = observe(Some(&route(OFFICIAL)), Some(&response()), Some(&declared));
    assert_eq!(call.known_estimate(), Some(Cost::new(150_000)));
    let p: serde_json::Value =
        serde_json::from_str(call.pricing.as_deref().expect("pricing")).expect("JSON");
    assert_eq!(p["kind"], "user_declared_estimate_not_invoice");
    assert_eq!(p["provenance"], "contract-local");
    assert!(p.get("table_schema").is_none());
    let proxy = observe(
        Some(&route("https://proxy.example/v1/chat/completions")),
        Some(&response()),
        Some(&declared),
    );
    assert_eq!(proxy.known_estimate(), None);

    // The account's durable reservation must use the same declared label.
    let choice = choice
        .with_declared_tariff(declared)
        .expect("bound declaration");
    let policy = UnknownCostPolicy::new(
        true,
        HardMonetaryCap::Absent,
        HardMonetaryCap::Absent,
        HardMonetaryCap::Absent,
        None,
        None,
    );
    let account = InferenceAdmission::new_unknown(choice, policy)
        .expect("permitted")
        .for_scope("candidate", "invocation")
        .expect("scope");
    let _attempt = account
        .reserve("deepseek", "deepseek-v4-pro", OFFICIAL, 64)
        .expect("reserve");
    assert_eq!(
        account.snapshot().expect("receipt").unknown_attempts[0].pricing["kind"],
        "user_declared_estimate_not_invoice"
    );
}

#[tokio::test]
async fn s80_kernel_failure_after_dispatch_retains_route_and_original_error() {
    use crate::test_support::{FakeHttp, resolved_with};
    let fake = FakeHttp::with_sequence(&[(500, r#"{"error":{"message":"failed"}}"#, &[])]);
    let rp = resolved_with(&fake, "deepseek/deepseek-v4-pro", "fake");
    let error = ProviderInferDyn::infer(&rp, InferRequest::new("deepseek-v4-pro", vec![]))
        .await
        .expect_err("500");
    assert_eq!(fake.captured().len(), 1);
    assert_eq!(error.nika_code().num, 330);
    assert!(error.is_transient());
    let calls = error.inference_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].route.as_ref().expect("response route").endpoint,
        OFFICIAL
    );
    assert!(calls[0].usage.is_none());
    assert_eq!(calls[0].known_estimate(), None);
}

#[tokio::test]
async fn s80_kernel_success_carries_complete_wire_observation() {
    use crate::test_support::{FakeHttp, resolved_with};
    let body = r#"{"id":"r1","model":"deepseek-v4-pro","choices":[{"message":{"content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"completion_tokens":10,"prompt_cache_hit_tokens":80,"prompt_cache_miss_tokens":20,"total_tokens":110}}"#;
    let fake = FakeHttp::with_sequence(&[(200, body, &[])]);
    let rp = resolved_with(&fake, "deepseek/deepseek-v4-pro", "fake");
    let response = ProviderInferDyn::infer(&rp, InferRequest::new("deepseek-v4-pro", vec![]))
        .await
        .expect("wire");
    assert_eq!(response.inference_calls.len(), 1);
    assert_eq!(
        response.inference_calls[0].known_estimate(),
        Some(Cost::new(69_520))
    );
}

#[tokio::test]
async fn s80_dispatch_without_http_response_keeps_request_endpoint_but_no_final_route() {
    use crate::test_support::{FakeHttp, resolved_with};
    let fake = FakeHttp::with_sequence(&[]);
    let rp = resolved_with(&fake, "deepseek/deepseek-v4-pro", "fake");
    let error = ProviderInferDyn::infer(&rp, InferRequest::new("deepseek-v4-pro", vec![]))
        .await
        .expect_err("no HTTP response");
    assert_eq!(fake.captured().len(), 1);
    let calls = error.inference_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].requested_endpoint.as_deref(), Some(OFFICIAL));
    assert!(calls[0].route.is_none());
    assert!(calls[0].usage.is_none());
    assert_eq!(calls[0].known_estimate(), None);
}

const ANTHROPIC: &str = "https://api.anthropic.com/v1/messages";

/// A complete answer of `model` whose input (300,000 tokens) holds 100,000 read from the cache and
/// 100,000 written to it, as the wire's `meter` reports them, with 10,000 output tokens.
fn wrote(model: &str, meter: fn(&mut TokenUsage, u64)) -> InferResponse {
    let mut usage = TokenUsage::new(300_000, 10_000);
    usage.cache_read_tokens = Some(100_000);
    meter(&mut usage, 100_000);
    let mut r = InferResponse::new(vec![], usage, StopReason::EndTurn);
    r.usage_completeness = UsageCompleteness::Complete;
    r.gen_ai.response_model = Some(model.into());
    r
}

fn created(usage: &mut TokenUsage, tokens: u64) {
    usage.cache_creation_tokens = Some(tokens);
}

fn written(usage: &mut TokenUsage, tokens: u64) {
    usage.cache_write_tokens = Some(tokens);
}

/// A call that wrote to the cache stays priced at the row's own write rate. Claude Sonnet 4.5's
/// row: input $3, cache read $0.30, cache write $3.75 and output $15 per million, so 100,000
/// uncached, 100,000 read, 100,000 written and 10,000 output tokens cost $0.855, whichever meter
/// the wire reports the writes in.
#[test]
fn a_cache_write_prices_at_the_rows_write_rate() {
    let model = "claude-sonnet-4-5";
    let route =
        BillingRoute::new("anthropic".into(), model.into(), ANTHROPIC.into()).expect("route");
    let meters: [fn(&mut TokenUsage, u64); 2] = [created, written];
    for meter in meters {
        let call = observe(Some(&route), Some(&wrote(model, meter)), None);
        assert_eq!(call.known_estimate(), Some(Cost::new(855_000_000)));
    }
    let mut both = wrote(model, created);
    both.usage.cache_write_tokens = Some(100_000);
    assert_eq!(
        observe(Some(&route), Some(&both), None).known_estimate(),
        Some(Cost::new(855_000_000)),
        "two meters that agree"
    );
    both.usage.cache_write_tokens = Some(99_999);
    assert_eq!(
        observe(Some(&route), Some(&both), None).known_estimate(),
        None,
        "two meters that disagree"
    );
    let mut over = wrote(model, created);
    over.usage.input_tokens = 199_999;
    assert_eq!(
        observe(Some(&route), Some(&over), None).known_estimate(),
        None,
        "cache subsets larger than the input"
    );
}

/// A row that states no write rate, an admission tariff and a declared tariff price no cache
/// write: the call stays unknown, while the same route without a write stays priced.
#[test]
fn a_cache_write_without_a_stated_write_rate_stays_unknown() {
    let model = "gpt-4o-2024-08-06";
    let openai = BillingRoute::new(
        "openai".into(),
        model.into(),
        "https://api.openai.com/v1/chat/completions".into(),
    )
    .expect("route");
    assert_eq!(
        observe(Some(&openai), Some(&wrote(model, written)), None).known_estimate(),
        None
    );
    let mut read_only = wrote(model, written);
    read_only.usage.cache_write_tokens = None;
    assert!(
        observe(Some(&openai), Some(&read_only), None)
            .known_estimate()
            .is_some()
    );
    let deepseek = route(OFFICIAL);
    let mut r = response();
    r.usage.cache_creation_tokens = Some(10);
    assert_eq!(
        observe(Some(&deepseek), Some(&r), None).known_estimate(),
        None
    );
}

/// `OpenRouter` reported `usage.cost` for complete usage at its own endpoint: the call's known
/// amount is that charge, whatever the catalog says (no admission row is needed), a cache write
/// included. The same reply through a configured gateway, or answered by another model, keeps
/// no reported amount.
#[test]
fn a_reported_charge_settles_the_call_only_at_the_providers_own_endpoint() {
    let model = "anthropic/claude-sonnet-4.6";
    let openrouter = |endpoint: &str| {
        BillingRoute::new("openrouter".into(), model.into(), endpoint.into()).expect("route")
    };
    let official = openrouter("https://openrouter.ai/api/v1/chat/completions");
    let mut r = wrote(model, written);
    r.cost = Some(Cost::new(1_200_000));
    let call = observe(Some(&official), Some(&r), None);
    assert_eq!(call.known_estimate(), Some(Cost::new(1_200_000)));
    let pricing: serde_json::Value =
        serde_json::from_str(call.pricing.as_deref().expect("provenance")).expect("JSON");
    assert_eq!(pricing["kind"], "provider_reported_charge");
    assert_eq!(pricing["currency"], "USD");
    assert!(
        pricing["source"]
            .as_str()
            .is_some_and(|s| s.starts_with("https://openrouter.ai/docs/"))
    );
    let gateway = openrouter("https://gateway.example/api/v1/chat/completions");
    assert_eq!(
        observe(Some(&gateway), Some(&r), None).known_estimate(),
        None
    );
    let mut other = r.clone();
    other.gen_ai.response_model = Some("anthropic/claude-4.6-sonnet-20260217".into());
    assert_eq!(
        observe(Some(&official), Some(&other), None).known_estimate(),
        None
    );
    let mut partial = r;
    partial.usage_completeness = UsageCompleteness::Unknown;
    assert_eq!(
        observe(Some(&official), Some(&partial), None).known_estimate(),
        None,
        "a charge beside incomplete meters stays unknown"
    );
}

/// NIK-152: a complete Claude reply on Anthropic's own endpoint is priced at its admission tariff
/// (Claude Sonnet 5.5: 2,000 input and 10,000 output nano-USD per token); Claude Haiku 5.5 is
/// priced up to its 100,000-token tier and unknown above it, which bills at another rate; a reply
/// whose usage is not complete stays unknown, the provider's silence.
#[test]
fn a_complete_claude_reply_is_priced_at_its_admission_tariff() {
    let route = |model: &str| {
        BillingRoute::new("anthropic".into(), model.into(), ANTHROPIC.into()).expect("route")
    };
    let answered = |model: &str, input: u64, complete: bool| {
        let mut r = InferResponse::new(vec![], TokenUsage::new(input, 100), StopReason::EndTurn);
        if complete {
            r.usage_completeness = UsageCompleteness::Complete;
        }
        r.gen_ai.response_model = Some(model.into());
        r
    };
    let sonnet = "claude-sonnet-5-5";
    let call = observe(
        Some(&route(sonnet)),
        Some(&answered(sonnet, 1_000, true)),
        None,
    );
    assert_eq!(
        call.known_estimate(),
        Some(Cost::new(1_000 * 2_000 + 100 * 10_000))
    );
    assert!(
        call.pricing
            .as_deref()
            .is_some_and(|p| p.contains("\"as_of\":\"2026-10-15\"")),
        "{:?}",
        call.pricing
    );
    let haiku = "claude-haiku-5-5";
    let within = observe(
        Some(&route(haiku)),
        Some(&answered(haiku, 100_000, true)),
        None,
    );
    assert_eq!(
        within.known_estimate(),
        Some(Cost::new(100_000 * 100 + 100 * 500))
    );
    let over = observe(
        Some(&route(haiku)),
        Some(&answered(haiku, 100_001, true)),
        None,
    );
    assert_eq!(
        over.known_estimate(),
        None,
        "the longer tier is unpriced here"
    );
    let silent = observe(
        Some(&route(sonnet)),
        Some(&answered(sonnet, 1_000, false)),
        None,
    );
    assert_eq!(silent.known_estimate(), None);
    assert!(!silent.usage_complete);
}

/// A reply that spells the route's model in another way is that model's: a `models/` prefix,
/// another letter case, a release number or date. Any other name keeps the call unknown, and so
/// does the route's own name at another endpoint.
#[test]
fn another_spelling_of_the_model_prices_as_its_row() {
    let good = route(OFFICIAL);
    let answered = |named: &str, route: &BillingRoute| {
        let mut r = response();
        r.gen_ai.response_model = Some(named.into());
        let call = observe(Some(route), Some(&r), None);
        assert_eq!(call.response_model.as_deref(), Some(named));
        assert_eq!(call.route.as_ref().expect("route").model, "deepseek-v4-pro");
        call.known_estimate()
    };
    for named in [
        "deepseek-v4-pro",
        "DeepSeek-V4-Pro",
        "models/deepseek-v4-pro",
        "Models/DeepSeek-V4-Pro-0813",
        "deepseek-v4-pro-001",
        "deepseek-v4-pro-0813",
        "deepseek-v4-pro-20260813",
        "deepseek-v4-pro-2026-08-13",
    ] {
        assert_eq!(answered(named, &good), Some(Cost::new(69_520)), "{named}");
    }
    let gateway = route("https://gateway.example/v1/chat/completions");
    assert_eq!(answered("deepseek-v4-pro-0813", &gateway), None);
    for named in [
        "",
        "models/",
        "deepseek-v4",
        "deepseek-v4-flash",
        "deepseek-v4-pro-lite",
        "deepseek-v4-pro-latest",
        "deepseek-v4-pro-08",
        "deepseek-v4-pro-08135",
        "deepseek-v4-pro0813",
        "deepseek-v4-pro-0813-fast",
        "deepseek-v4-pro-2026-8-013",
        "deepseek-v4-pro-2026_08_13",
        "deepseek-v4-prö",
        "vendor/deepseek-v4-pro",
    ] {
        assert_eq!(answered(named, &good), None, "{named}");
    }
}

/// A dated name the catalogue also prices counts at the dearer of the two rows: `gpt-4o` is
/// $2.50 and $10 per million, its first release $5 and $15, in any letter case.
#[test]
fn a_dated_name_with_a_row_of_its_own_counts_at_the_dearer_price() {
    let openai = "https://api.openai.com/v1/chat/completions";
    let route = |model: &str| {
        BillingRoute::new("openai".into(), model.into(), openai.into()).expect("route")
    };
    let first = "gpt-4o-2024-05-13";
    for (named, cost, priced) in [
        ("gpt-4o", 100 * 2_500 + 10 * 10_000, "gpt-4o"),
        ("gpt-4o-2024-08-06", 100 * 2_500 + 10 * 10_000, "gpt-4o"),
        (first, 100 * 5_000 + 10 * 15_000, first),
        ("GPT-4o-2024-05-13", 100 * 5_000 + 10 * 15_000, first),
    ] {
        let mut r = response();
        r.usage.cache_read_tokens = None;
        r.gen_ai.response_model = Some(named.into());
        let call = observe(Some(&route("gpt-4o")), Some(&r), None);
        assert_eq!(call.known_estimate(), Some(Cost::new(cost)), "{named}");
        let pricing: serde_json::Value =
            serde_json::from_str(call.pricing.as_deref().expect("pricing")).expect("JSON");
        assert_eq!(pricing["route"]["model"], priced, "{named}");
        assert_eq!(pricing["kind"], "catalog_estimate_not_invoice", "{named}");
    }
}

/// Past 272,000 input tokens `OpenAI` bills the whole request of a model with a window of
/// 1,050,000 at twice the input and one and a half times the output, and Google its Pro models
/// past 200,000. A row the catalogue holds no longer tier for gives no price there, whether the
/// reply dates the model or not: 9.18 dollars for a call of 18.27 would pass a cap of 10. A model
/// without a longer tier keeps its price.
#[test]
fn a_prompt_past_the_vendors_threshold_has_no_price() {
    let tools = "gemini-3.1-pro-preview-customtools";
    let google = "https://generativelanguage.googleapis.com/v1beta/models";
    let estimate = |asked: &str, named: &str, input: u64| {
        let (provider, endpoint) = if asked == tools {
            ("gemini", format!("{google}/{tools}:generateContent"))
        } else {
            let openai = "https://api.openai.com/v1/chat/completions";
            ("openai", openai.to_owned())
        };
        let route = BillingRoute::new(provider.into(), asked.into(), endpoint).expect("route");
        let mut r = response();
        r.usage = TokenUsage::new(input, 1_000);
        r.gen_ai.response_model = Some(named.into());
        let call = observe(Some(&route), Some(&r), None);
        assert!(call.usage_complete, "{named}: the usage is kept");
        let pricing: serde_json::Value =
            serde_json::from_str(call.pricing.as_deref().expect("pricing")).expect("JSON");
        let kind = if call.known_estimate().is_some() {
            "catalog_estimate_not_invoice"
        } else {
            "unknown"
        };
        assert_eq!(pricing["kind"], kind, "{named} at {input}");
        call.known_estimate()
    };
    // The nano-dollars of one input token and of one output token.
    for (asked, named, input, output) in [
        ("gpt-5.4", "gpt-5.4-2026-03-05", 2_500, 15_000),
        ("gpt-5.4-pro", "gpt-5.4-pro-2026-03-05", 30_000, 180_000),
        ("gpt-5.5-pro", "gpt-5.5-pro-2026-04-23", 30_000, 180_000),
        ("gpt-5.4", "gpt-5.4", 2_500, 15_000),
        ("gpt-5.6-terra", "gpt-5.6-terra", 2_000, 12_000),
        ("gpt-5.6-luna", "gpt-5.6-luna", 200, 1_200),
        (tools, tools, 2_000, 12_000),
    ] {
        let threshold = if asked == tools { 200_000 } else { 272_000 };
        let within = Cost::new(i128::from(threshold) * input + 1_000 * output);
        assert_eq!(estimate(asked, named, threshold), Some(within), "{named}");
        for past in [threshold + 1, 300_000] {
            assert_eq!(estimate(asked, named, past), None, "{named} at {past}");
        }
    }
    let flat = Cost::new(300_000 * 2_000 + 1_000 * 8_000);
    let priced = estimate("gpt-4.1", "gpt-4.1-2025-04-14", 300_000);
    assert_eq!(priced, Some(flat));
}
