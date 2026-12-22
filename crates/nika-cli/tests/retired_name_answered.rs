// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]

//! A run on a retired name its provider answers with another model (#1737), from the confirmed
//! unknown cost to `nika trace verify`: the journal keeps the name written and the one that
//! answered, at the price of the latter, and its cost replays; a cost cap counts the call however
//! the reply spells the model, and a call past the prompt its row prices is said unpriced. The
//! provider is a double behind the HTTP seam: no request leaves.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nika_dap::journal::JsonSink;
use nika_kernel::http::{HttpError, HttpPostDyn, HttpRequest, HttpResponse, HttpStreamResponse};
use nika_kernel::secret::Secret;
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::admission::{CostHostEvidence, CostReview, CostRoute};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{DeterministicStamper, Runtime, RuntimeConfig};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};

const WRITTEN: &str = "xai/grok-3";
const SOURCE: &str = "nika: retired-name\nmodel: xai/grok-3\npermits: {}\ntasks:\n  ask:\n    infer: { prompt: 'primes?', max_tokens: 40 }\n";

/// xAI, which answers every request as `grok-4.3`: 100 input tokens at 1,250 nano-dollars and 20
/// output tokens at 2,500 are the 0.000175 dollars it reports.
#[derive(Default)]
struct AnswersAsGrok43(AtomicUsize);

impl HttpPostDyn for AnswersAsGrok43 {
    fn supports_single_attempt(&self) -> bool {
        true
    }
    async fn post(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let sent: Value =
            serde_json::from_slice(req.body.as_ref().expect("a body")).expect("a JSON body");
        assert_eq!(sent["model"], "grok-3", "the name written is the name sent");
        let reply = json!({
            "id": "xai-1", "model": "grok-4.3",
            "choices": [{"message": {"content": "46"}, "finish_reason": "stop"}],
            "usage": {
                "prompt_tokens": 100, "completion_tokens": 20, "total_tokens": 120,
                "prompt_tokens_details": {"text_tokens": 100, "cached_tokens": 0},
                "completion_tokens_details": {"reasoning_tokens": 0},
                "num_sources_used": 0, "cost_in_usd_ticks": 1_750_000
            },
        });
        Ok(HttpResponse::new(
            200,
            BTreeMap::new(),
            reply.to_string().into(),
            req.url,
        ))
    }
    async fn send_streaming(&self, _: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        panic!("a run under a confirmed unknown cost never streams");
    }
}

/// A provider that sends the same reply to every request.
struct Answers {
    asked: AtomicUsize,
    reply: Value,
}

impl HttpPostDyn for Answers {
    fn supports_single_attempt(&self) -> bool {
        true
    }
    async fn post(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let body = self.reply.to_string().into();
        Ok(HttpResponse::new(200, BTreeMap::new(), body, req.url))
    }
    async fn send_streaming(&self, _: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        panic!("nothing here streams");
    }
}

/// Google's reply under the name it is told, or naming no model: 100,000 input tokens and 1,000
/// output tokens, 0.1575 dollars at the price of `gemini-3.8-flash`.
fn google(named: Option<&str>) -> Value {
    let mut reply = json!({
        "candidates": [{"content": {"role": "model", "parts": [{"text": "46"}]},
                        "finishReason": "STOP"}],
        "usageMetadata": {
            "promptTokenCount": 100_000, "candidatesTokenCount": 1_000,
            "totalTokenCount": 101_000, "serviceTier": "standard",
            "promptTokensDetails": [{"modality": "TEXT", "tokenCount": 100_000}]
        },
        "responseId": "g-1",
    });
    if let Some(named) = named {
        reply["modelVersion"] = json!(named);
    }
    reply
}

/// The run of `source` on `model`, whose provider sends `reply`, under a cap in dollars: its
/// outcome, its events and the requests it sent.
async fn capped(
    source: &str,
    model: &str,
    reply: Value,
    cap: f64,
) -> (nika_runtime::RunOutcome, Vec<nika_event::Event>, usize) {
    let wf = nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the workflow parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let http = Arc::new(Answers {
        asked: AtomicUsize::new(0),
        reply,
    });
    let provider = model.split_once('/').expect("a provider").0;
    let config = ProvidersConfig::new().with_key(provider, Secret::new("fixture"));
    let registry = ProviderRegistry::new(Arc::clone(&http), config);
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(Arc::new(registry), model),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default().with_max_cost_usd(Some(cap)),
    );
    let mut sink = nika_runtime::VecSink::new();
    let run = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    (run, sink.into_events(), http.asked.load(Ordering::SeqCst))
}

/// The value of `key` on the one `kind` frame of `journal`.
fn field(journal: &str, kind: &str, key: &str) -> Value {
    let frames: Vec<Value> = (journal.lines())
        .map(|line| serde_json::from_str::<Value>(line).expect("a JSON line"))
        .filter(|frame| frame["kind"] == kind)
        .collect();
    let [frame] = frames.as_slice() else {
        panic!("one {kind} frame: {journal}");
    };
    (frame["fields"].as_array().into_iter().flatten())
        .find(|field| field["key"] == key)
        .map_or_else(
            || panic!("{kind} carries {key}: {frame}"),
            |field| field["value"].clone(),
        )
}

#[tokio::test]
async fn a_run_on_a_redirected_name_is_answered_priced_and_replayed() {
    let config = || ProvidersConfig::new().with_key("xai", Secret::new("fixture"));
    let route = CostRoute::observe(WRITTEN, config()).expect("route");
    let evidence = CostHostEvidence::unmanaged_interactive_local();
    let account = CostReview::new(
        "wf".into(),
        "run".into(),
        route.clone(),
        evidence,
        None,
        None,
    )
    .expect("review")
    .for_run(1)
    .expect("one request")
    .confirm("wf", &route)
    .expect("a fresh yes");
    let http = Arc::new(AnswersAsGrok43::default());
    let registry = ProviderRegistry::new(Arc::clone(&http), config())
        .with_inference_admission(account.clone());
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(Arc::new(registry), WRITTEN),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::new(None, 0)
            .with_inference_admission(&account, "wf", "run")
            .expect("the confirmed scope"),
    );
    let wf = nika_schema::parse(
        SOURCE,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the workflow parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let room = tempfile::tempdir().expect("room");
    let trace = room.path().join("retired-name.ndjson");
    let mut sink = JsonSink::new(std::fs::File::create(&trace).expect("the journal opens"));
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run starts");
    assert!(sink.into_error().is_none(), "every line landed");
    let journal = std::fs::read_to_string(&trace).expect("the journal");
    assert!(outcome.ok, "the recorded redirect is an answer: {journal}");
    assert_eq!(http.0.load(Ordering::SeqCst), 1, "one request");

    // Both names, and the price of the one that answered.
    let calls = field(&journal, "task_completed", "inference_calls");
    let calls: Value = serde_json::from_str(calls.as_str().expect("text")).expect("calls");
    assert_eq!(calls.as_array().map(Vec::len), Some(1), "{calls}");
    assert_eq!(calls[0]["route"]["model"], "grok-3");
    assert_eq!(calls[0]["response_model"], "grok-4.3");
    assert_eq!(calls[0]["estimate_known"], true);
    assert_eq!(calls[0]["pricing"]["route"]["model"], "grok-4.3");

    // The replay re-sums the dollars of the journal and judges no name.
    let verified = nika_cli::verbs::trace_verify::verify(&trace.to_string_lossy());
    assert_eq!(verified.code, 0, "{}", verified.text);
    for said in [
        "COST-REPLAY — the pinned pricing table is this engine's",
        "re-summed $0.000175 across 1 priced frame(s)",
        "totals: agrees",
    ] {
        assert!(verified.text.contains(said), "{said}: {}", verified.text);
    }
}

/// Four calls of 0.1575 dollars under a cap of 0.20 stop after the second, however Google spells
/// the model that answers the retired name: its exact name, a release of it, another letter case,
/// a `models/` prefix; the retired name itself, which counts at the dearer of the two prices; or
/// no name at all.
#[tokio::test]
async fn a_cap_sees_a_redirected_call_however_the_reply_names_the_model() {
    const FOUR: &str = "nika: four-calls
model: gemini/gemini-2.5-pro
permits: {}
tasks:
  ask:
    for_each: { items: [1, 2, 3, 4], max_parallel: 1 }
    infer: { prompt: 'primes?', max_tokens: 1000 }
";
    for named in [
        Some("gemini-3.8-flash"),
        Some("gemini-3.8-flash-001"),
        Some("Gemini-3.8-Flash"),
        Some("models/gemini-3.8-flash"),
        Some("gemini-2.5-pro"),
        Some("models/Gemini-2.5-Pro-001"),
        None,
    ] {
        let (run, _, asked) = capped(FOUR, "gemini/gemini-2.5-pro", google(named), 0.20).await;
        assert_eq!(asked, 2, "{named:?}");
        assert!(run.budget_exceeded, "{named:?}");
        let error = run.settlement.error.as_ref().expect("the cap's refusal");
        assert_eq!(error.code, "NIKA-1704", "{named:?}");
        let total = run.total_cost_usd.expect("priced calls");
        assert!((total - 0.315).abs() < 1e-9, "{named:?}: {total}");
        assert_eq!((run.priced_calls, run.unpriced_calls), (2, 0), "{named:?}");
    }
}

/// `OpenAI` answers `gpt-5.4` under its dated name and bills 300,000 input tokens at its long
/// rates, 1.5225 dollars; the catalogue holds only the short ones, 0.765. The run gives the call
/// no price and says so, instead of a total that looks complete.
#[tokio::test]
async fn a_prompt_past_the_vendors_threshold_is_said_unpriced() {
    let reply = |input: u64| {
        json!({
            "id": "o-1", "model": "gpt-5.4-2026-03-05",
            "choices": [{"message": {"content": "46"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": input, "completion_tokens": 1_000,
                      "total_tokens": input + 1_000}
        })
    };
    let source =
        (SOURCE.replace(WRITTEN, "openai/gpt-5.4")).replace("max_tokens: 40", "max_tokens: 1000");
    let run = async |input| {
        let (run, events, asked) = capped(&source, "openai/gpt-5.4", reply(input), 10.0).await;
        assert!(run.ok && asked == 1, "{input}: {:?}", run.settlement);
        let done = (events.iter())
            .find(|event| event.kind == nika_event::EventKind::TaskCompleted)
            .expect("the task completed");
        let why = done.str_field("cost_unpriced").map(str::to_owned);
        let calls = (run.priced_calls, run.unpriced_calls);
        (run.total_cost_usd, calls, why)
    };
    let (total, calls, why) = run(272_000).await;
    assert!((total.expect("priced") - 0.695).abs() < 1e-9, "{total:?}");
    assert_eq!((calls, why), ((1, 0), None));
    let missing = Some("missing_catalog_price".to_owned());
    assert_eq!(run(300_000).await, (None, (0, 1), missing));
}
