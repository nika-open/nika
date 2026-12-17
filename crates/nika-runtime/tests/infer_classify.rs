// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]

//! `infer:` with `classify:` through the real parse → check → run chain over the mock wire
//! (spec 02 §Classification · spec 17 §Classification records): the answer is the task output,
//! a confidence under the floor fails `NIKA-INFER-007` with the answer kept, rendered options
//! that break the law fail `NIKA-INFER-008` before any call, and every validated answer writes
//! one `infer_classified` frame, a failed one included.

use std::sync::Arc;

use nika_event::{Event, EventKind};
use nika_kernel::http::HttpPostDyn;
use nika_kernel::secret::Secret;
use nika_kernel_mock::{
    MockClock, MockHttp, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{
    DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, RuntimeError, TaskStatus, VecSink,
};
use nika_types::resource::Value as FieldValue;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};

async fn run(yaml: &str) -> (RunOutcome, Vec<Event>) {
    let registry = ProviderRegistry::without_http(ProvidersConfig::default());
    run_over(yaml, registry).await
}

async fn run_over<H>(yaml: &str, registry: ProviderRegistry<H>) -> (RunOutcome, Vec<Event>)
where
    H: HttpPostDyn + Send + Sync + 'static,
{
    let (outcome, events) = try_run(yaml, registry, MockShell::new()).await;
    (outcome.expect("the run settles"), events)
}

/// The run of `yaml` over `registry` and `shell`, settled or refused, with the events it wrote.
async fn try_run<H>(
    yaml: &str,
    registry: ProviderRegistry<H>,
    shell: MockShell,
) -> (Result<RunOutcome, RuntimeError>, Vec<Event>)
where
    H: HttpPostDyn + Send + Sync + 'static,
{
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(
        report.is_clean(),
        "the fixture passes the check: {:?}",
        report.findings
    );
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(shell)),
        Arc::clone(&invoke),
        InferVerb::new(Arc::new(registry), "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    );
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime.run(&wf, &report, &mut stamper, &mut sink).await;
    (outcome, sink.into_events())
}

fn field<'a>(event: &'a Event, key: &str) -> Option<&'a FieldValue> {
    event.fields.iter().find(|f| f.key == key).map(|f| &f.value)
}

/// The `classification` records of the run's `infer_classified` frames, with their task and
/// attempt, in journal order.
fn classified(events: &[Event]) -> Vec<(String, i64, Value)> {
    events
        .iter()
        .filter(|e| e.kind == EventKind::InferClassified)
        .map(|e| {
            let Some(FieldValue::String(task)) = field(e, "task") else {
                panic!("a task field");
            };
            let Some(FieldValue::Int(attempt)) = field(e, "attempt") else {
                panic!("an attempt field");
            };
            let Some(FieldValue::String(record)) = field(e, "classification") else {
                panic!("a classification field");
            };
            (
                task.clone(),
                *attempt,
                serde_json::from_str(record).expect("compact JSON"),
            )
        })
        .collect()
}

const OPTIONS: &str = "        options:\n          invoice: \"the document asks for payment\"\n          receipt: \"the document confirms a payment\"\n";

/// A decision model answers natively; the output is the closed object and `when:` decides over
/// its `choice`; one frame records the answer and its floor's verdict.
#[tokio::test]
async fn a_decision_answer_is_the_output_and_its_record_is_kept() {
    let yaml = format!(
        "nika: classify-run\ntasks:\n  kind:\n    infer:\n      model: mock/decision\n      prompt: \"Pay 40 EUR by Friday.\"\n      classify:\n{OPTIONS}        min_confidence: 0.7\n  pay:\n    with:\n      kind: ${{{{ tasks.kind.output.choice }}}}\n    when: ${{{{ with.kind == \"invoice\" }}}}\n    infer:\n      prompt: \"an invoice to pay\"\n"
    );
    let (outcome, events) = run(&yaml).await;
    assert!(outcome.ok, "{:?}", outcome.records["kind"].error);
    assert_eq!(
        outcome.records["kind"].output,
        json!({ "choice": "invoice",
                "probabilities": { "invoice": 1.0, "none": 0.0, "receipt": 0.0 },
                "confidence": 1.0 })
    );
    assert_eq!(
        outcome.records["pay"].status,
        TaskStatus::Success,
        "when: read the choice"
    );
    let frames = classified(&events);
    assert_eq!(frames.len(), 1);
    let (task, attempt, record) = &frames[0];
    assert_eq!((task.as_str(), *attempt), ("kind", 1));
    assert_eq!(record["schema"], "nika/infer-classification@1");
    assert_eq!(record["model"], "mock/decision");
    assert_eq!(record["interface"], "decision");
    assert_eq!(record["offered"], json!(["invoice", "receipt", "none"]));
    assert_eq!(record["reported_by"], "model");
    assert_eq!(record["min_confidence"], json!(0.7));
    assert_eq!(record["cleared"], json!(true));
    assert_eq!(record["criteria_sha256"].as_str().map(str::len), Some(64));
    let frame_at = events
        .iter()
        .position(|e| e.kind == EventKind::InferClassified);
    let done_at = events.iter().position(|e| {
        e.kind == EventKind::TaskCompleted
            && matches!(field(e, "task"), Some(FieldValue::String(t)) if t == "kind")
    });
    assert!(frame_at < done_at, "the record precedes the terminal frame");
}

/// `mock/echo` reports no confidence, so a floor fails it (`NIKA-INFER-007`): the answer rides
/// `error.details.classification` beside the floor, never the output, and its frame is written.
#[tokio::test]
async fn a_floor_without_a_confidence_fails_with_the_answer_kept() {
    let yaml = format!(
        "nika: classify-floor\ntasks:\n  kind:\n    infer:\n      model: mock/echo\n      prompt: \"Pay 40 EUR by Friday.\"\n      classify:\n{OPTIONS}        min_confidence: 0.7\n"
    );
    let (outcome, events) = run(&yaml).await;
    assert!(!outcome.ok);
    let record = &outcome.records["kind"];
    assert_eq!(record.status, TaskStatus::Failure);
    let error = record.error.as_ref().expect("an error");
    assert_eq!(error.code, "NIKA-INFER-007");
    assert!(!error.transient);
    let details = Value::Object(error.details.clone().expect("details"));
    assert_eq!(
        details,
        json!({ "classification": { "choice": "invoice", "probabilities": null, "confidence": null },
                "min_confidence": 0.7 })
    );
    let frames = classified(&events);
    assert_eq!(
        frames.len(),
        1,
        "an answer under its floor keeps its record"
    );
    assert_eq!(frames[0].2["cleared"], json!(false));
    assert_eq!(frames[0].2["reported_by"], "none");
    assert_eq!(frames[0].2["interface"], "generative");
}

/// Options that render at run are judged before any call (`NIKA-INFER-008`), and no frame is
/// written for a classification never asked.
#[tokio::test]
async fn rendered_options_that_break_the_law_fail_before_any_call() {
    let yaml = "nika: classify-rendered\ninputs:\n  labels: { type: { map: string }, default: { only: \"x\" } }\ntasks:\n  kind:\n    infer:\n      prompt: \"Which?\"\n      classify:\n        options: \"${{ inputs.labels }}\"\n        none: false\n";
    let (outcome, events) = run(yaml).await;
    let error = outcome.records["kind"].error.as_ref().expect("an error");
    assert_eq!(error.code, "NIKA-INFER-008");
    assert!(error.message.contains("holds 1 entry"), "{}", error.message);
    assert!(classified(&events).is_empty());
}

/// A decision model a declared default seats on an `agent:` is refused at launch: the run reads
/// the seat before any effect (spec 02 §Decision models), so not one event is written.
#[tokio::test]
async fn a_seated_decision_model_on_an_agent_is_refused_at_launch() {
    let yaml = "nika: classify-agent\ninputs:\n  m: { type: string, default: \"mock/decision\" }\ntasks:\n  loop:\n    agent:\n      model: \"${{ inputs.m }}\"\n      prompt: \"Sort the inbox.\"\n      max_tokens_total: 100\n";
    let registry = ProviderRegistry::without_http(ProvidersConfig::default());
    let (outcome, events) = try_run(yaml, registry, MockShell::new()).await;
    let err = outcome.expect_err("refused at launch");
    assert_eq!(err.spec_code(), "NIKA-1707");
    let detail = err.to_string();
    assert!(
        detail.contains("`loop` · NIKA-INFER-008: agent.model `mock/decision` is a decision model"),
        "{detail}"
    );
    assert!(events.is_empty(), "{events:?}");
}

/// A decision model only a task output decides, on an `agent:`, is refused before anything is
/// sent to it: the launch cannot read that seat, the dispatch does.
#[tokio::test]
async fn a_decision_model_a_task_output_decides_is_refused_on_an_agent() {
    let yaml = "nika: classify-agent\npermits: { exec: [\"true\"] }\ntasks:\n  pick:\n    exec: { command: [\"true\"] }\n  loop:\n    with: { m: \"${{ tasks.pick.output }}\" }\n    agent:\n      model: \"${{ with.m }}\"\n      prompt: \"Sort the inbox.\"\n      max_tokens_total: 100\n";
    let registry = ProviderRegistry::without_http(ProvidersConfig::default());
    let shell = MockShell::new().enqueue_ok("mock/decision");
    let (outcome, _) = try_run(yaml, registry, shell).await;
    let outcome = outcome.expect("the run settles");
    let error = outcome.records["loop"].error.as_ref().expect("an error");
    assert_eq!(error.code, "NIKA-INFER-008", "{}", error.message);
}

/// A generative model that writes `Invoice` chose no offered key (spec 02 §Classification · never
/// mapped to the nearest one): the task fails `NIKA-INFER-002` and no answer is recorded.
#[tokio::test]
async fn a_key_the_model_did_not_write_exactly_leaves_no_record() {
    let body = json!({
        "choices": [{ "message": { "content": "{\"choice\": \"Invoice\"}" }, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 9, "completion_tokens": 4 }
    })
    .to_string();
    let http = (0..3).fold(MockHttp::new(), |http, _| {
        http.enqueue_ok(200, body.clone())
    });
    let config = ProvidersConfig::default().with_key("openai", Secret::new("sk-test"));
    let yaml = format!(
        "nika: classify-exact\ntasks:\n  kind:\n    infer:\n      model: openai/gpt-4o-mini\n      prompt: \"Pay 40 EUR by Friday.\"\n      classify:\n{OPTIONS}"
    );
    let (outcome, events) = run_over(&yaml, ProviderRegistry::new(Arc::new(http), config)).await;
    let error = outcome.records["kind"].error.as_ref().expect("an error");
    assert_eq!(error.code, "NIKA-INFER-002", "{}", error.message);
    assert!(
        classified(&events).is_empty(),
        "a refused answer writes no frame"
    );
}

/// One System One answer to `classify` at the service's own endpoint, 212 input tokens billed.
fn typesafe() -> ProviderRegistry<MockHttp> {
    let body = json!({
        "model": "jev-1.14.0",
        "answers": { "classify": { "type": "choice", "choice": "invoice", "confidence": 0.86,
            "probabilities": { "invoice": 0.86, "receipt": 0.09, "none": 0.05 } } },
        "usage": { "input_tokens": 212, "output_tokens": 0, "billing_units": 1 }
    })
    .to_string();
    let http =
        MockHttp::new().enqueue_ok_final_url(200, body, "https://api.typesafe.ai/v1/systemone");
    let config = ProvidersConfig::default().with_key("typesafe", Secret::new("ts-test"));
    ProviderRegistry::new(Arc::new(http), config)
}

/// A `TypeSafe` call is priced at run from its catalog rate (212 input tokens at $0.042 per
/// million), whether its answer clears the floor or falls short of it: a billed call is billed.
#[tokio::test]
async fn a_typesafe_call_carries_its_price_cleared_or_not() {
    for (floor, terminal) in [
        ("0.7", EventKind::TaskCompleted),
        ("0.9", EventKind::TaskFailed),
    ] {
        let yaml = format!(
            "nika: classify-priced\ntasks:\n  kind:\n    infer:\n      model: typesafe/jev-1.14.0\n      prompt: \"Pay 40 EUR by Friday.\"\n      classify:\n{OPTIONS}        min_confidence: {floor}\n"
        );
        let (_, events) = run_over(&yaml, typesafe()).await;
        let settled = events
            .iter()
            .find(|e| e.kind == terminal)
            .unwrap_or_else(|| panic!("{floor}: a {terminal} frame"));
        let Some(FieldValue::Float(cost)) = field(settled, "cost_usd") else {
            panic!("{floor}: the frame carries its price: {:?}", settled.fields);
        };
        assert!((cost - 0.000_008_904).abs() < 1e-12, "{floor}: {cost}");
        let frames = classified(&events);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].2["cleared"], json!(floor == "0.7"));
        assert_eq!(frames[0].2["confidence"], json!(0.86));
    }
}
