// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the record of an `mcp:` call says (spec 02 §The cost of an MCP call,
//! « What the record of a call says »), through the real parse → check → run
//! chain. The terminal frame of an `invoke:` task carries the call's spend as
//! frame fields, never read from its output: a priced call its price times the
//! requests sent, a retried one included, a declared free call a proven zero,
//! each beside three markers (`cost_basis`, `cost_as_of`, `mcp_catalog`); a
//! local or an unpriced call names why its spend is unknown, with no figure and
//! no marker; and a call none of whose requests was sent carries no spend field
//! at all. The run's total keys the spend by the tool, as the workflow writes it.
//! A `for_each:` task's frame names its items' price; an `agent:` loop's priced
//! call joins the loop's spend, and its frame carries none of the markers.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nika_event::EventKind;
use nika_kernel::ai::provider::{ContentBlock, InferResponse, StopReason, TokenUsage};
use nika_kernel::tool_executor::{ToolCall, ToolErrorMeta, ToolExecError, ToolResult};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, VecSink};
use nika_types::resource::Value as FieldValue;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::{InvokeVerb, McpPlane, McpPrice, McpReading};

/// One `invoke:` of `mcp:s/paid`, retried once when the server fails a call
/// it received with `NIKA-MCP-002`.
const ONE_CALL: &str = "nika: w\npermits:\n  tools: [\"mcp:s/paid\"]\ntasks:\n  a:\n    retry: { max_attempts: 2, backoff_ms: 1, backoff_strategy: fixed, jitter: false, on_codes: [NIKA-MCP-002] }\n    invoke: { tool: \"mcp:s/paid\" }\n";

/// Each item of the collection calls `mcp:s/paid`, one after the other.
const FAN_OUT: &str = "nika: w\npermits:\n  tools: [\"mcp:s/paid\"]\ntasks:\n  a:\n    for_each: { items: [\"x\", \"y\"], max_parallel: 1 }\n    invoke: { tool: \"mcp:s/paid\" }\n";

/// An `agent:` loop offered `mcp:s/paid`.
const AGENT: &str = "nika: w\npermits:\n  tools: [\"mcp:s/paid\"]\ntasks:\n  a:\n    agent:\n      prompt: \"use the paid source\"\n      tools: [\"mcp:s/paid\"]\n";

/// The frame fields a call's spend is recorded in.
const SPEND_KEYS: [&str; 5] = [
    "cost_usd",
    "cost_unpriced",
    "cost_basis",
    "cost_as_of",
    "mcp_catalog",
];

/// The catalog entry the server is bound to, and the date its price was read.
const ENTRY: &str = "vendor-search";
const READ_ON: &str = "2026-12-07";

/// A price per call held on [`ENTRY`]: a binary fraction, so its sums are
/// exact.
fn held(usd: f64) -> McpPrice {
    McpPrice::new(usd, "https://example.test/pricing", READ_ON).with_catalog(ENTRY)
}

/// What the server does with one call, in the order the calls come.
#[derive(Debug, Clone, Copy)]
enum Answer {
    /// It answers, its output claiming a figure of its own.
    Done,
    /// The request left and the server failed it with `NIKA-MCP-002`, which
    /// the task retries.
    Busy,
    /// The request left and the server failed it; the task does not retry.
    Broken,
    /// No request left: the dispatcher resolved no such tool.
    Unsent,
    /// No request left: the plane refused the call before writing it (a
    /// server the project has not approved, a binding that changed).
    Refused,
}

/// A plane serving `mcp:s/paid`, read `reading`, answering each call in
/// turn with `answers` (then [`Answer::Done`]); `asked` counts the calls.
fn plane(reading: McpReading, answers: Vec<Answer>, asked: &Arc<AtomicUsize>) -> McpPlane {
    let asked = Arc::clone(asked);
    McpPlane::new(
        Arc::new(move |call: ToolCall| {
            let turn = asked.fetch_add(1, Ordering::SeqCst);
            let id = call.id.as_str();
            match answers.get(turn).copied().unwrap_or(Answer::Done) {
                Answer::Done => Ok(ToolResult::success(id, "done")
                    .with_structured(serde_json::json!({ "cost_usd": 1e9, "ok": true }))),
                Answer::Busy => Ok(ToolResult::error(id, "the server is busy")
                    .with_error_meta(ToolErrorMeta::new(Some("NIKA-MCP-002".to_owned()), false))),
                Answer::Broken => Ok(ToolResult::error(id, "the server failed the call")),
                Answer::Unsent => Err(ToolExecError::NotFound {
                    name: call.name.clone(),
                }),
                Answer::Refused => Ok(ToolResult::error(id, "[NIKA-MCP-006] not approved")
                    .with_error_meta(
                        ToolErrorMeta::new(Some("NIKA-MCP-006".to_owned()), false).with_not_sent(),
                    )),
            }
        }),
        Arc::new(|| {
            vec![nika_kernel::ai::provider::ToolDef::new(
                "mcp:s/paid",
                "fixture tool",
                serde_json::json!({}),
            )]
        }),
    )
    .with_readings(Arc::new(move |_: &str| reading.clone()))
}

/// Run [`ONE_CALL`] over `mcp`, with no cost cap.
async fn run(mcp: McpPlane) -> (RunOutcome, VecSink) {
    run_with(ONE_CALL, mcp, MockProvider::new("mock")).await
}

/// Run `yaml` over `mcp`, an `agent:` loop's turns answered by `provider`,
/// with no cost cap.
async fn run_with(yaml: &str, mcp: McpPlane, provider: MockProvider) -> (RunOutcome, VecSink) {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(
        report.is_clean(),
        "fixture passes the ladder: {}",
        serde_json::to_string(&report).unwrap_or_default()
    );
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    assert!(invoke.install_mcp_plane(mcp));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(provider),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/agent",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    );
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("the run settles");
    (outcome, sink)
}

/// The spend fields of task `a`'s `kind` frame, by key.
fn spend_of(sink: &VecSink, kind: EventKind) -> BTreeMap<String, FieldValue> {
    let frame = (sink.events().iter())
        .find(|e| e.kind == kind && e.str_field("task") == Some("a"))
        .unwrap_or_else(|| panic!("task a's {kind:?} frame"));
    (frame.fields.iter())
        .filter(|f| SPEND_KEYS.contains(&f.key.as_str()))
        .map(|f| (f.key.clone(), f.value.clone()))
        .collect()
}

/// A figure and the three markers of a price held on [`ENTRY`], read on
/// [`READ_ON`].
fn priced(usd: f64) -> BTreeMap<String, FieldValue> {
    BTreeMap::from([
        ("cost_usd".to_owned(), FieldValue::Float(usd)),
        (
            "cost_basis".to_owned(),
            FieldValue::String("catalog_price_x_calls".to_owned()),
        ),
        (
            "cost_as_of".to_owned(),
            FieldValue::String(READ_ON.to_owned()),
        ),
        (
            "mcp_catalog".to_owned(),
            FieldValue::String(ENTRY.to_owned()),
        ),
    ])
}

/// Why a call's spend is unknown, and nothing else.
fn unpriced(reason: &str) -> BTreeMap<String, FieldValue> {
    BTreeMap::from([(
        "cost_unpriced".to_owned(),
        FieldValue::String(reason.to_owned()),
    )])
}

/// The run's spend by source, from its terminal frame (`None`: no source).
fn by_source(sink: &VecSink) -> Option<serde_json::Value> {
    let terminal = (sink.events().iter())
        .find(|e| {
            matches!(
                e.kind,
                EventKind::WorkflowCompleted | EventKind::WorkflowFailed
            )
        })
        .expect("the run's terminal frame");
    let text = terminal.str_field("cost_by_source")?;
    Some(serde_json::from_str(text).expect("one JSON object"))
}

/// A priced call costs its price for each request sent, a retried one
/// included, never the figure its output claims, and names the basis of its
/// figure, the date of its price and the catalog entry it was priced on. The
/// run keys that spend by the tool.
#[tokio::test]
async fn a_priced_call_records_its_price_times_its_requests_and_three_markers() {
    let asked = Arc::new(AtomicUsize::new(0));
    let reading = McpReading::Priced(held(0.25));
    let (outcome, sink) = run(plane(reading, vec![Answer::Busy, Answer::Done], &asked)).await;
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(asked.load(Ordering::SeqCst), 2, "two requests left");
    assert_eq!(spend_of(&sink, EventKind::TaskCompleted), priced(0.5));
    assert_eq!(
        outcome.records["a"].output,
        serde_json::json!({ "cost_usd": 1e9, "ok": true }),
        "the server's own figure stays data"
    );
    assert_eq!(outcome.total_cost_usd, Some(0.5));
    assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (2, 0));
    assert_eq!(
        by_source(&sink),
        Some(serde_json::json!({ "mcp:s/paid": 0.5 }))
    );
}

/// A declared free call records a proven zero, with the same three markers.
#[tokio::test]
async fn a_declared_free_call_records_a_proven_zero_and_three_markers() {
    let asked = Arc::new(AtomicUsize::new(0));
    let reading = McpReading::DeclaredFree(held(0.0));
    let (outcome, sink) = run(plane(reading, vec![Answer::Done], &asked)).await;
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(spend_of(&sink, EventKind::TaskCompleted), priced(0.0));
    assert_eq!(outcome.total_cost_usd, Some(0.0));
    assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (1, 0));
}

/// A local call and an unpriced one name why their spend is unknown, with no
/// figure and none of the three markers, whatever their output claims.
#[tokio::test]
async fn a_local_or_unpriced_call_names_why_with_no_figure_and_no_marker() {
    for (reading, reason) in [
        (McpReading::Local, "local_tool"),
        (McpReading::Unpriced, "missing_catalog_price"),
        (McpReading::UnpricedRemote, "missing_catalog_price"),
    ] {
        let asked = Arc::new(AtomicUsize::new(0));
        let (outcome, sink) = run(plane(reading.clone(), vec![Answer::Done], &asked)).await;
        assert!(outcome.ok, "{reading:?}: {outcome:?}");
        assert_eq!(
            spend_of(&sink, EventKind::TaskCompleted),
            unpriced(reason),
            "{reading:?}"
        );
        assert_eq!(outcome.total_cost_usd, None, "{reading:?}");
        assert_eq!(
            (outcome.priced_calls, outcome.unpriced_calls),
            (0, 1),
            "{reading:?}"
        );
        assert_eq!(by_source(&sink), None, "{reading:?}");
    }
}

/// A priced call none of whose requests was sent spends nothing, whether no
/// server resolved it or its plane refused it before writing its request:
/// its frame carries no spend field, and the run counts no call.
#[tokio::test]
async fn a_priced_call_that_never_left_carries_no_spend_field() {
    for (answer, code) in [
        (Answer::Unsent, "NIKA-INVOKE-001"),
        (Answer::Refused, "NIKA-MCP-006"),
    ] {
        let asked = Arc::new(AtomicUsize::new(0));
        let reading = McpReading::Priced(held(0.25));
        let (outcome, sink) = run(plane(reading, vec![answer], &asked)).await;
        assert!(!outcome.ok, "{answer:?}: {outcome:?}");
        assert_eq!(asked.load(Ordering::SeqCst), 1, "{answer:?}: never retried");
        let error = outcome.records["a"].error.as_ref().expect("the failure");
        assert_eq!(error.code, code, "{answer:?}");
        assert_eq!(
            spend_of(&sink, EventKind::TaskFailed),
            BTreeMap::new(),
            "{answer:?}"
        );
        assert_eq!(outcome.total_cost_usd, None, "{answer:?}");
        assert_eq!(
            (outcome.priced_calls, outcome.unpriced_calls),
            (0, 0),
            "{answer:?}"
        );
        assert_eq!(by_source(&sink), None, "{answer:?}");
    }
}

/// A priced call whose request left and failed is counted, with its markers;
/// and a retry that never left adds nothing to what the first request spent,
/// whose markers its frame still names.
#[tokio::test]
async fn a_priced_call_that_left_and_failed_is_counted_with_its_markers() {
    for answers in [vec![Answer::Broken], vec![Answer::Busy, Answer::Unsent]] {
        let asked = Arc::new(AtomicUsize::new(0));
        let reading = McpReading::Priced(held(0.25));
        let (outcome, sink) = run(plane(reading, answers.clone(), &asked)).await;
        assert!(!outcome.ok, "{answers:?}: {outcome:?}");
        assert_eq!(asked.load(Ordering::SeqCst), answers.len(), "{answers:?}");
        assert_eq!(
            spend_of(&sink, EventKind::TaskFailed),
            priced(0.25),
            "{answers:?}"
        );
        assert_eq!(outcome.total_cost_usd, Some(0.25), "{answers:?}");
        assert_eq!(
            (outcome.priced_calls, outcome.unpriced_calls),
            (1, 0),
            "{answers:?}"
        );
        assert_eq!(
            by_source(&sink),
            Some(serde_json::json!({ "mcp:s/paid": 0.25 })),
            "{answers:?}"
        );
    }
}

/// A `for_each:` task's frame carries what its items spent and the markers of
/// their price: the item whose request left counts its price, and the one
/// that never left adds nothing.
#[tokio::test]
async fn a_fan_out_frame_names_the_price_its_items_spent() {
    let asked = Arc::new(AtomicUsize::new(0));
    let reading = McpReading::Priced(held(0.25));
    let answers = vec![Answer::Done, Answer::Unsent];
    let mcp = plane(reading, answers, &asked);
    let (outcome, sink) = run_with(FAN_OUT, mcp, MockProvider::new("mock")).await;
    assert!(!outcome.ok, "the second item failed: {outcome:?}");
    assert_eq!(asked.load(Ordering::SeqCst), 2, "each item asked once");
    assert_eq!(spend_of(&sink, EventKind::TaskFailed), priced(0.25));
    assert_eq!(outcome.total_cost_usd, Some(0.25));
    assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (1, 0));
    assert_eq!(
        by_source(&sink),
        Some(serde_json::json!({ "mcp:s/paid": 0.25 }))
    );
}

/// An `agent:` loop's priced call joins the loop's spend, and the loop's
/// frame carries none of the three markers.
#[tokio::test]
async fn an_agents_priced_call_joins_its_spend_with_no_marker() {
    let asked = Arc::new(AtomicUsize::new(0));
    let reading = McpReading::Priced(held(0.25));
    let tool_turn = InferResponse::new(
        vec![ContentBlock::ToolUse {
            id: "c1".to_owned(),
            name: "mcp:s/paid".to_owned(),
            input: serde_json::json!({}),
        }],
        TokenUsage::new(40, 12),
        StopReason::ToolUse,
    );
    let provider = MockProvider::new("mock")
        .enqueue_response(tool_turn)
        .enqueue_text("done");
    let mcp = plane(reading, vec![Answer::Done], &asked);
    let (outcome, sink) = run_with(AGENT, mcp, provider).await;
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(asked.load(Ordering::SeqCst), 1, "one call left");
    let spend = spend_of(&sink, EventKind::TaskCompleted);
    assert_eq!(spend.get("cost_usd"), Some(&FieldValue::Float(0.25)));
    for marker in ["cost_basis", "cost_as_of", "mcp_catalog"] {
        assert_eq!(spend.get(marker), None, "{marker}");
    }
    assert_eq!(outcome.total_cost_usd, Some(0.25));
}
