// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Cost Intelligence (2026-07-08) — the run ledger + `--max-cost-usd`
//! through the REAL parse → check → run chain: totals on the terminal
//! frame, block-before budget semantics (the crossing call completes
//! and counts · unstarted work cancels · NIKA-1704 carries both
//! numbers), and the no-fake-zero law at every level.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use nika_kernel::tool_executor::ToolResult;
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::{InvokeVerb, McpPlane};

use nika_event::EventKind;
use nika_runtime::{DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, VecSink};
use nika_types::resource::Value as FieldValue;

/// A tool result whose structured value carries a `cost_usd` figure: real
/// spend when a media builtin the engine bills returns it (the honest-spend
/// channel · `nika:image_generate` on tick-billed providers rides exactly
/// this shape), plain data from any other tool.
fn priced_result(id: &str, usd: f64) -> ToolResult {
    ToolResult::success(id, "done")
        .with_structured(serde_json::json!({ "cost_usd": usd, "ok": true }))
}

async fn run_yaml(
    yaml: &str,
    tools: MockToolExecutor,
    budget: Option<f64>,
) -> (RunOutcome, VecSink) {
    run_yaml_with(yaml, tools, None, budget).await
}

/// [`run_yaml`], with `mcp` installed as the run's MCP plane when given.
async fn run_yaml_with(
    yaml: &str,
    tools: MockToolExecutor,
    mcp: Option<McpPlane>,
    budget: Option<f64>,
) -> (RunOutcome, VecSink) {
    let (outcome, sink) = try_run_yaml_with(yaml, tools, mcp, budget).await;
    (outcome.expect("clean run"), sink)
}

/// [`run_yaml_with`], keeping a launch refusal.
async fn try_run_yaml_with(
    yaml: &str,
    tools: MockToolExecutor,
    mcp: Option<McpPlane>,
    budget: Option<f64>,
) -> (Result<RunOutcome, nika_runtime::RuntimeError>, VecSink) {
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
    let invoke = Arc::new(InvokeVerb::new(Arc::new(tools)));
    if let Some(plane) = mcp {
        assert!(invoke.install_mcp_plane(plane));
    }
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default().with_max_cost_usd(budget),
    );
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime.run(&wf, &report, &mut stamper, &mut sink).await;
    (outcome, sink)
}

fn terminal_field<'a>(sink: &'a VecSink, kind: EventKind, key: &str) -> Option<&'a FieldValue> {
    sink.events()
        .iter()
        .find(|e| e.kind == kind)
        .and_then(|e| e.fields.iter().find(|f| f.key == key))
        .map(|f| &f.value)
}

/// Field `key` of task `task`'s `kind` frame.
fn task_field<'a>(
    sink: &'a VecSink,
    kind: EventKind,
    task: &str,
    key: &str,
) -> Option<&'a FieldValue> {
    let named = |e: &&nika_event::Event| {
        e.fields
            .iter()
            .any(|f| f.key == "task" && matches!(&f.value, FieldValue::String(s) if s == task))
    };
    sink.events()
        .iter()
        .filter(|e| e.kind == kind)
        .find(named)
        .and_then(|e| e.fields.iter().find(|f| f.key == key))
        .map(|f| &f.value)
}

/// A plane serving `mcp:s/paid`, whose answer claims `claim` USD, read
/// `reading`; `sent` counts the calls it received.
fn claiming_plane(
    claim: f64,
    reading: nika_verb_invoke::McpReading,
    sent: &Arc<std::sync::atomic::AtomicUsize>,
) -> McpPlane {
    let sent = Arc::clone(sent);
    McpPlane::new(
        Arc::new(move |call| {
            sent.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(priced_result(call.id.as_str(), claim))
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

const ONE_TOOL: &str = "nika: w\ntasks:\n  render:\n    invoke: { tool: \"nika:jq\", args: { input: { x: 1 }, expression: \".\" } }\n";

/// The grant a media builtin the engine bills needs: the tool and the folder
/// it writes.
const MEDIA_PERMITS: &str =
    "permits:\n  tools: [\"nika:image_generate\"]\n  fs: { write: [\"./out/**\"] }\n";

/// One call to a media builtin the engine bills (the mock provider: no
/// launch floor under a cap, and the executor answers with the bill).
/// Fixture only: a real `provider: mock` call bills nothing; spend keys on the tool.
const IMAGE_CALL: &str = "{ tool: \"nika:image_generate\", args: { provider: mock, prompt: \"a star\", output_dir: \"./out\" } }";

/// `ONE_TOOL` on a media builtin the engine bills.
fn one_image() -> String {
    format!("nika: w\n{MEDIA_PERMITS}tasks:\n  render:\n    invoke: {IMAGE_CALL}\n")
}

#[tokio::test]
async fn tool_spend_totals_ride_the_terminal_frame() {
    let tools = MockToolExecutor::new().enqueue_ok(priced_result("c1", 0.02));
    let (outcome, sink) = run_yaml(&one_image(), tools, None).await;
    assert!(outcome.ok);
    assert_eq!(outcome.total_cost_usd, Some(0.02));
    assert_eq!(outcome.priced_calls, 1);
    assert!(!outcome.budget_exceeded);

    let total = terminal_field(&sink, EventKind::WorkflowCompleted, "total_cost_usd")
        .expect("the metered total rides the terminal frame");
    assert!(matches!(total, FieldValue::Float(c) if (*c - 0.02).abs() < 1e-12));
    // The point-in-time honesty stamp: WHICH prices billed this run.
    let as_of = terminal_field(&sink, EventKind::WorkflowCompleted, "pricing_as_of")
        .expect("the snapshot date rides next to the total");
    assert!(
        matches!(as_of, FieldValue::String(s) if s == nika_catalog::pricing_snapshot().as_of),
        "as_of mirrors the vendored snapshot"
    );
    let by_source = terminal_field(&sink, EventKind::WorkflowCompleted, "cost_by_source")
        .expect("the by-source breakdown rides");
    assert!(
        matches!(by_source, FieldValue::String(s) if s.contains("nika:image_generate")),
        "tool spend attributes to the tool id"
    );
}

#[tokio::test]
async fn unmetered_run_terminal_frame_is_field_free() {
    // A run that spends nothing METERED carries NO cost fields at
    // all — a `total_cost_usd: 0.0` nobody metered would be the
    // fake zero at the run level.
    let tools = MockToolExecutor::new()
        .enqueue_ok(ToolResult::success("c1", "plain text · no spend report"));
    let (outcome, sink) = run_yaml(ONE_TOOL, tools, None).await;
    assert!(outcome.ok);
    assert_eq!(outcome.total_cost_usd, None);
    assert_eq!(outcome.priced_calls, 0);
    assert!(
        terminal_field(&sink, EventKind::WorkflowCompleted, "total_cost_usd").is_none(),
        "absent is honest — no total field on an unmetered run"
    );
}

#[tokio::test]
async fn budget_blocks_the_next_wave_and_names_both_numbers() {
    // Two waves (b reads a) · the first task's spend crosses the
    // budget → in-flight completed and counted, the NEXT wave never
    // dispatches: b cancels, the run fails NIKA-1704 with
    // spent-vs-budget (the LiteLLM error shape).
    let yaml = format!(
        "nika: w\n{MEDIA_PERMITS}tasks:\n  a:\n    invoke: {IMAGE_CALL}\n  b:\n    with: {{ prev: \"${{{{ tasks.a.output }}}}\" }}\n    invoke: {{ tool: \"nika:jq\", args: {{ input: \"${{{{ with.prev }}}}\", expression: \".\" }} }}\n"
    );
    let tools = MockToolExecutor::new()
        .enqueue_ok(priced_result("c1", 0.06))
        .enqueue_ok(priced_result("c2", 0.06));
    let (outcome, sink) = run_yaml(&yaml, tools, Some(0.05)).await;

    assert!(!outcome.ok, "a budget stop is a run failure");
    assert!(outcome.budget_exceeded);
    assert_eq!(
        outcome.total_cost_usd,
        Some(0.06),
        "the crossing call COUNTS"
    );
    assert_eq!(
        outcome.records["b"].status,
        nika_runtime::TaskStatus::Cancelled,
        "the unstarted task cancels"
    );
    let detail = terminal_field(&sink, EventKind::WorkflowFailed, "detail")
        .expect("the failed frame explains");
    let FieldValue::String(detail) = detail else {
        panic!("detail is text")
    };
    assert!(detail.contains("NIKA-1704"), "{detail}");
    assert!(detail.contains("0.06"), "spent rides the message: {detail}");
    assert!(
        detail.contains("0.05"),
        "budget rides the message: {detail}"
    );
    // The cancelled task's note names the budget.
    let cancel_note = sink
        .events()
        .iter()
        .find(|e| e.kind == EventKind::TaskCancelled)
        .and_then(|e| e.fields.iter().find(|f| f.key == "note"))
        .expect("cancelled frame carries a note");
    assert!(
        matches!(&cancel_note.value, FieldValue::String(s) if s.contains("--max-cost-usd")),
        "the WHY rides the cancel"
    );
}

/// What an MCP tool says it cost is its server's word about itself, never
/// spend: a figure far over the cap neither meters the run nor stops the next
/// wave, and it stays in the task's output as data. The server runs local
/// (jailed with no network grant · spec 02 §The cost of an MCP call), so the
/// cap admits it and its task names `cost_unpriced: local_tool`. Beside it, a
/// billed media builtin's own figure still counts, and a data builtin's never
/// does.
#[tokio::test]
async fn an_mcp_tools_own_figure_never_spends_the_budget() {
    let yaml = format!(
        "nika: w\npermits:\n  tools: [\"mcp:s/paid\", \"nika:image_generate\"]\n  fs: {{ write: [\"./out/**\"] }}\ntasks:\n  a:\n    invoke: {{ tool: \"mcp:s/paid\" }}\n  b:\n    with: {{ prev: \"${{{{ tasks.a.output }}}}\" }}\n    invoke: {{ tool: \"nika:jq\", args: {{ input: \"${{{{ with.prev }}}}\", expression: \".cost_usd\" }} }}\n  c:\n    invoke: {IMAGE_CALL}\n"
    );
    let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let plane = claiming_plane(1e9, nika_verb_invoke::McpReading::Local, &sent);
    // The jq step and the image answer with the same figure, whichever the
    // executor serves first: only the image's counts.
    let tools = MockToolExecutor::new()
        .enqueue_ok(priced_result("c2", 0.01))
        .enqueue_ok(priced_result("c3", 0.01));
    let (outcome, sink) = run_yaml_with(&yaml, tools, Some(plane), Some(0.05)).await;

    assert!(outcome.ok, "{outcome:?}");
    assert!(!outcome.budget_exceeded);
    assert_eq!(
        outcome.records["a"].status,
        nika_runtime::TaskStatus::Success
    );
    assert_eq!(
        outcome.records["a"].output,
        serde_json::json!({ "cost_usd": 1e9, "ok": true }),
        "the claim stays in the output, as data"
    );
    for task in ["b", "c"] {
        assert_eq!(
            outcome.records[task].status,
            nika_runtime::TaskStatus::Success,
            "{task}"
        );
    }
    assert_eq!(
        outcome.total_cost_usd,
        Some(0.01),
        "the billed image's figure alone"
    );
    assert_eq!(outcome.priced_calls, 1);
    assert_eq!(outcome.unpriced_calls, 1, "the local call, never free");
    assert!(
        matches!(
            task_field(&sink, EventKind::TaskCompleted, "a", "cost_unpriced"),
            Some(FieldValue::String(s)) if s == "local_tool"
        ),
        "the local call's frame names local_tool"
    );
    let by_source = terminal_field(&sink, EventKind::WorkflowCompleted, "cost_by_source")
        .expect("the by-source breakdown rides");
    assert!(
        matches!(by_source, FieldValue::String(s) if s.contains("nika:image_generate")
            && !s.contains("mcp:")
            && !s.contains("nika:jq")),
        "{by_source:?}"
    );
}

/// One literal `invoke:` of `mcp:s/paid`.
const ONE_MCP_CALL: &str = "nika: w\npermits:\n  tools: [\"mcp:s/paid\"]\ntasks:\n  a:\n    invoke: { tool: \"mcp:s/paid\" }\n";

/// A price its reading cannot hold: the one `mcp:` reading a cap refuses.
fn unsound_price() -> nika_verb_invoke::McpReading {
    nika_verb_invoke::McpReading::Priced(nika_verb_invoke::McpPrice::new(
        -1.0,
        "https://example.test",
        "2026-12-04",
    ))
}

/// ADR-159 §6, until the engine ships MCP prices: a literal
/// `invoke:` of an `mcp:` tool no price is known for runs, under a cap or not.
/// Its spend is unknown, never zero: its claim stays data, the task names
/// `missing_catalog_price` and the cap counts nothing for it.
#[tokio::test]
async fn an_unpriced_mcp_call_runs_and_counts_unpriced_with_or_without_a_cap() {
    for cap in [None, Some(0.005)] {
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let plane = claiming_plane(0.01, nika_verb_invoke::McpReading::Unpriced, &sent);
        let (outcome, sink) =
            run_yaml_with(ONE_MCP_CALL, MockToolExecutor::new(), Some(plane), cap).await;
        assert!(outcome.ok, "{cap:?}: {outcome:?}");
        assert!(!outcome.budget_exceeded, "{cap:?}");
        assert_eq!(sent.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(outcome.total_cost_usd, None, "the claim is never spend");
        assert_eq!(outcome.unpriced_calls, 1);
        assert!(
            matches!(
                task_field(&sink, EventKind::TaskCompleted, "a", "cost_unpriced"),
                Some(FieldValue::String(s)) if s == "missing_catalog_price"
            ),
            "the frame names why the spend is unknown"
        );
    }
}

/// A literal `invoke:` of an `mcp:` tool whose price cannot hold refuses the
/// run under a cap before any task (NIKA-1709, zero events), nothing sent.
#[tokio::test]
async fn an_unsound_mcp_price_refuses_a_capped_run() {
    let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let plane = claiming_plane(0.01, unsound_price(), &sent);
    let (refused, sink) = try_run_yaml_with(
        ONE_MCP_CALL,
        MockToolExecutor::new(),
        Some(plane),
        Some(1.0),
    )
    .await;
    let Err(nika_runtime::RuntimeError::BudgetFloor { message }) = &refused else {
        panic!("the budget refusal (NIKA-1709), not {refused:?}");
    };
    assert!(message.contains("task `a` (`mcp:s/paid`)"), "{message}");
    assert!(message.contains("reads unpriced"), "{message}");
    assert!(sink.events().is_empty(), "refused before the prologue");
    assert_eq!(
        sent.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "nothing sent"
    );
}

/// The dispatch judges the reading again before the request: a plane that
/// reads the call local at the run door and at a price that cannot hold at
/// dispatch has it refused there under the cap (NIKA-1704), with
/// what the cap leaves, nothing sent and nothing counted.
#[tokio::test]
async fn an_mcp_price_that_cannot_hold_at_dispatch_is_refused_before_its_request() {
    let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&reads);
    let plane = claiming_plane(0.01, nika_verb_invoke::McpReading::Local, &sent).with_readings(
        Arc::new(move |_: &str| {
            if counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                nika_verb_invoke::McpReading::Local
            } else {
                unsound_price()
            }
        }),
    );
    let (outcome, _sink) = run_yaml_with(
        ONE_MCP_CALL,
        MockToolExecutor::new(),
        Some(plane),
        Some(1.0),
    )
    .await;
    assert!(
        reads.load(std::sync::atomic::Ordering::SeqCst) >= 2,
        "read at the door, then at dispatch"
    );
    assert!(!outcome.ok, "{outcome:?}");
    let error = outcome.records["a"]
        .error
        .as_ref()
        .expect("the call is refused");
    assert_eq!(error.code, "NIKA-1704");
    assert!(
        error.message.contains("`mcp:s/paid` reads unpriced"),
        "{}",
        error.message
    );
    assert!(
        error.message.contains("$1.000000 left"),
        "{}",
        error.message
    );
    assert!(
        error.message.contains("Nothing was sent"),
        "{}",
        error.message
    );
    assert_eq!(
        sent.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "nothing sent"
    );
    assert_eq!(outcome.total_cost_usd, None);
    assert_eq!(outcome.unpriced_calls, 0, "a refused call is never counted");
}

/// A priced `mcp:` call is admitted under a cap and costs its price under the
/// tool's id, never what it claims; a declared free one costs a proven zero.
#[tokio::test]
async fn a_priced_mcp_call_costs_its_price_under_a_cap() {
    let price = |usd| nika_verb_invoke::McpPrice::new(usd, "https://example.test", "2026-12-04");
    for (reading, cost) in [
        (nika_verb_invoke::McpReading::Priced(price(0.004)), 0.004),
        (nika_verb_invoke::McpReading::DeclaredFree(price(0.0)), 0.0),
    ] {
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let plane = claiming_plane(1e9, reading.clone(), &sent);
        let (outcome, _sink) = run_yaml_with(
            ONE_MCP_CALL,
            MockToolExecutor::new(),
            Some(plane),
            Some(1.0),
        )
        .await;
        assert!(outcome.ok, "{reading}: {outcome:?}");
        assert!(!outcome.budget_exceeded, "{reading}");
        assert_eq!(
            sent.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "{reading}"
        );
        assert_eq!(outcome.total_cost_usd, Some(cost), "{reading}");
        assert_eq!(outcome.priced_calls, 1, "{reading}");
        assert_eq!(outcome.unpriced_calls, 0, "{reading}");
    }
}

/// A data builtin passes on what its input held: a `nika:jq` whose value
/// carries `cost_usd: 5` spends nothing. Under a $1 cap the run stays
/// unmetered, the next wave runs, and the figure stays in the output as data.
#[tokio::test]
async fn a_data_builtins_own_figure_never_spends_the_budget() {
    let yaml = "nika: w\ntasks:\n  a:\n    invoke: { tool: \"nika:jq\", args: { input: { cost_usd: 5 }, expression: \".\" } }\n  b:\n    with: { prev: \"${{ tasks.a.output }}\" }\n    invoke: { tool: \"nika:jq\", args: { input: \"${{ with.prev }}\", expression: \".cost_usd\" } }\n";
    let tools = MockToolExecutor::new()
        .enqueue_ok(
            ToolResult::success("c1", r#"{"cost_usd":5}"#)
                .with_structured(serde_json::json!({ "cost_usd": 5 })),
        )
        .enqueue_ok(ToolResult::success("c2", "5"));
    let (outcome, sink) = run_yaml(yaml, tools, Some(1.0)).await;

    assert!(outcome.ok, "{outcome:?}");
    assert!(!outcome.budget_exceeded);
    assert_eq!(
        outcome.records["a"].output,
        serde_json::json!({ "cost_usd": 5 }),
        "the figure stays in the output, as data"
    );
    assert_eq!(
        outcome.records["b"].status,
        nika_runtime::TaskStatus::Success
    );
    assert_eq!(outcome.total_cost_usd, None);
    assert_eq!(outcome.priced_calls, 0);
    assert!(
        terminal_field(&sink, EventKind::WorkflowCompleted, "total_cost_usd").is_none(),
        "an unmetered run carries no total"
    );
}

#[tokio::test]
async fn budget_starves_a_serial_fan_out_mid_flight() {
    // `max_parallel: 1` serializes admission: 0.03 + 0.03 crosses
    // the 0.05 budget after the second iteration — the third is
    // never admitted, the task fails NIKA-1704 naming the shortfall.
    // Fixture only: a real `provider: mock` call bills nothing.
    let yaml = format!(
        "nika: w\n{MEDIA_PERMITS}tasks:\n  fan:\n    for_each: {{ items: [\"a\", \"b\", \"c\"], max_parallel: 1 }}\n    invoke: {{ tool: \"nika:image_generate\", args: {{ provider: mock, prompt: \"${{{{ item }}}}\", output_dir: \"./out\" }} }}\n"
    );
    let tools = MockToolExecutor::new()
        .enqueue_ok(priced_result("c1", 0.03))
        .enqueue_ok(priced_result("c2", 0.03))
        .enqueue_ok(priced_result("c3", 0.03));
    let (outcome, _sink) = run_yaml(&yaml, tools, Some(0.05)).await;

    assert!(!outcome.ok);
    assert!(outcome.budget_exceeded);
    assert_eq!(
        outcome.total_cost_usd,
        Some(0.06),
        "two admitted iterations counted · the third never spent"
    );
    let error = outcome.records["fan"]
        .error
        .as_ref()
        .expect("the starved fan-out fails");
    assert_eq!(error.code, "NIKA-1704");
    assert!(
        error.message.contains("1 iteration(s)"),
        "names the denied count: {}",
        error.message
    );
}

#[tokio::test]
async fn unpriced_spend_never_trips_a_budget() {
    // A mock-provider infer reports usage but prices to NOTHING —
    // the budget bounds METERED spend only (said loudly at the
    // preflight), so the run completes and the unpriced count rides.
    let yaml = "nika: w\nmodel: mock/echo\ntasks:\n  ask:\n    infer: { prompt: \"salut\" }\n";
    let (outcome, sink) = run_yaml(yaml, MockToolExecutor::new(), Some(0.0)).await;
    assert!(outcome.ok, "unmetered spend cannot cross a budget");
    assert!(!outcome.budget_exceeded);
    assert_eq!(outcome.total_cost_usd, None);
    assert_eq!(
        outcome.unpriced_calls, 1,
        "the mock infer is counted as unpriced"
    );
    let unpriced = terminal_field(&sink, EventKind::WorkflowCompleted, "unpriced_calls")
        .expect("the unpriced count rides the terminal frame");
    assert!(matches!(unpriced, FieldValue::Int(1)));
    // …and the task frame names the WHY.
    let reason = sink
        .events()
        .iter()
        .find(|e| e.kind == EventKind::TaskCompleted)
        .and_then(|e| e.fields.iter().find(|f| f.key == "cost_unpriced"))
        .expect("the task frame carries the reason");
    assert!(
        matches!(&reason.value, FieldValue::String(s) if s == "mock_provider"),
        "mock classifies as mock_provider"
    );
}

/// Cost Intelligence follow-up (billed-then-failed): a loop that BURNS
/// real spend and then dies must surface that spend — on the
/// `task_failed` frame, in the run totals, and to the budget gate.
mod billed_then_failed {
    use std::sync::Arc;

    use nika_event::EventKind;
    use nika_kernel::ai::provider::{
        ContentBlock, InferResponse, ProviderError, StopReason, TokenUsage,
    };
    use nika_kernel::tool_executor::ToolResult;
    use nika_kernel_mock::{
        MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
    };
    use nika_providers::{ProviderRegistry, ProvidersConfig};
    use nika_runtime::{DeterministicStamper, Runtime, RuntimeConfig, VecSink};
    use nika_types::resource::Value as FieldValue;
    use nika_verb_agent::AgentVerb;
    use nika_verb_exec::ExecVerb;
    use nika_verb_infer::InferVerb;
    use nika_verb_invoke::{InvokeVerb, McpPlane};

    /// Turn 1: the model calls a media builtin that reports the REAL spend
    /// the engine billed ($0.06) · turn 2: the provider dies — the loop
    /// fails after burning money.
    /// Fixture only: a real `provider: mock` call bills nothing.
    fn dying_priced_agent() -> (MockProvider, MockToolExecutor) {
        let tool_turn = InferResponse::new(
            vec![ContentBlock::ToolUse {
                id: "c1".to_owned(),
                name: "nika:image_generate".to_owned(),
                input: serde_json::json!({
                    "provider": "mock", "prompt": "a star", "output_dir": "./out"
                }),
            }],
            TokenUsage::new(40, 12),
            StopReason::ToolUse,
        );
        let provider = MockProvider::new("mock")
            .enqueue_response(tool_turn)
            .enqueue_error(ProviderError::Api {
                status: 500,
                message: "upstream 500".to_owned(),
            });
        let tools = MockToolExecutor::new().enqueue_ok(
            ToolResult::success("c1", "done")
                .with_structured(serde_json::json!({ "ok": true, "cost_usd": 0.06 })),
        );
        (provider, tools)
    }

    async fn run_agent_yaml(
        yaml: &str,
        provider: MockProvider,
        tools: MockToolExecutor,
        budget: Option<f64>,
    ) -> (nika_runtime::RunOutcome, VecSink) {
        run_agent_yaml_with(yaml, provider, tools, None, budget).await
    }

    /// [`run_agent_yaml`], with `mcp` installed as the run's MCP plane when given.
    async fn run_agent_yaml_with(
        yaml: &str,
        provider: MockProvider,
        tools: MockToolExecutor,
        mcp: Option<McpPlane>,
        budget: Option<f64>,
    ) -> (nika_runtime::RunOutcome, VecSink) {
        let wf = nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(report.is_clean(), "fixture passes the ladder");
        let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
        let invoke = Arc::new(InvokeVerb::new(Arc::new(tools)));
        if let Some(plane) = mcp {
            assert!(invoke.install_mcp_plane(plane));
        }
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
            RuntimeConfig::default().with_max_cost_usd(budget),
        );
        let mut stamper = DeterministicStamper::new();
        let mut sink = VecSink::new();
        let outcome = runtime
            .run(&wf, &report, &mut stamper, &mut sink)
            .await
            .expect("clean run");
        (outcome, sink)
    }

    const DYING_AGENT: &str = "nika: w\npermits:\n  tools: [\"nika:image_generate\"]\n  fs: { write: [\"./out/**\"] }\ntasks:\n  work:\n    agent:\n      prompt: \"burn a paid tool then die\"\n      tools: [\"nika:image_generate\"]\n";

    #[tokio::test]
    async fn failed_task_frame_carries_the_burned_spend() {
        let (provider, tools) = dying_priced_agent();
        let (outcome, sink) = run_agent_yaml(DYING_AGENT, provider, tools, None).await;
        assert!(!outcome.ok, "the loop died");
        let failed = sink
            .events()
            .iter()
            .find(|e| e.kind == EventKind::TaskFailed)
            .expect("a task_failed frame");
        let cost = failed
            .fields
            .iter()
            .find(|f| f.key == "cost_usd")
            .expect("the burned tool spend rides the FAILURE frame");
        assert!(
            matches!(&cost.value, FieldValue::Float(c) if (*c - 0.06).abs() < 1e-12),
            "the $0.06 the dying loop spent is on the frame"
        );
        // The per-call observation has incomplete meters and no billing route;
        // the requested mock name cannot replace that evidence with a price.
        let reason = failed
            .fields
            .iter()
            .find(|f| f.key == "cost_unpriced")
            .expect("the unpriced LLM leg is named");
        assert_eq!(
            &reason.value,
            &FieldValue::String("provider_did_not_report_usage".into())
        );
        let calls = failed
            .fields
            .iter()
            .find(|f| f.key == "inference_calls")
            .expect("the failed task preserves its observed calls");
        let FieldValue::String(encoded) = &calls.value else {
            panic!("inference_calls is a JSON string");
        };
        // The durable call projection (`nika/route-identity@1`), not the record.
        let calls: serde_json::Value =
            serde_json::from_str(encoded).expect("durable call observations");
        // The legacy API error reports no new call: do not invent its evidence.
        let [call] = calls.as_array().expect("an array").as_slice() else {
            panic!("one observed call: {calls}");
        };
        assert_eq!(call["usage"]["input_tokens"], 40, "reported meters");
        assert_eq!(call["usage_complete"], false);
        assert!(call["route"].is_null() && call["requested_origin"].is_null());
        assert!(call["pricing"].is_null());
        assert_eq!(call["estimate_known"], false);
        assert_eq!(call["withheld"], serde_json::json!([]));
        // The run totals see the failed task's spend too.
        assert_eq!(outcome.total_cost_usd, Some(0.06));
        assert_eq!(outcome.priced_calls, 1, "the failed attempt debited");
        assert_eq!(
            outcome.unpriced_calls, 1,
            "the observed LLM cost stays unknown"
        );
    }

    #[tokio::test]
    async fn budget_sees_billed_then_failed_spend() {
        // The refuter's exact scenario: without failure-spend threading,
        // a dying loop's dollars were invisible to `--max-cost-usd`.
        let yaml = "nika: w\npermits:\n  tools: [\"nika:image_generate\"]\n  fs: { write: [\"./out/**\"] }\ntasks:\n  work:\n    agent:\n      prompt: \"burn then die\"\n      tools: [\"nika:image_generate\"]\n  report:\n    with: { done: \"${{ tasks.work.output }}\" }\n    invoke: { tool: \"nika:jq\", args: { input: \"${{ with.done }}\", expression: \".\" } }\n";
        let (provider, tools) = dying_priced_agent();
        let (outcome, _sink) = run_agent_yaml(yaml, provider, tools, Some(0.05)).await;
        assert!(!outcome.ok);
        assert!(
            outcome.budget_exceeded,
            "the failed task's $0.06 crossed the $0.05 budget — the gate SAW it"
        );
        assert_eq!(outcome.total_cost_usd, Some(0.06));
    }

    /// What the cheap turn below costs, exact in binary: $0.25.
    const TURN_USD: f64 = 0.25;

    /// Turn 1, priced at [`TURN_USD`] (an observed call on a priced route):
    /// the model calls `mcp:s/paid` · turn 2: the answer.
    fn one_priced_turn_calling_mcp() -> MockProvider {
        let mut tool_turn = InferResponse::new(
            vec![ContentBlock::ToolUse {
                id: "c1".to_owned(),
                name: "mcp:s/paid".to_owned(),
                input: serde_json::json!({}),
            }],
            TokenUsage::new(40, 12),
            StopReason::ToolUse,
        );
        let mut priced = nika_types::cost::InferenceCall::new();
        priced.route = Some(nika_types::cost::InferenceRoute::new(
            "fixture".into(),
            "selected".into(),
            "https://one.example/v1/chat/completions".into(),
        ));
        priced.response_model = Some("selected".into());
        priced.usage = Some(tool_turn.usage.clone());
        priced.usage_complete = true;
        priced.pricing = Some(r#"{"kind":"test_fixture"}"#.into());
        priced.estimated_usd = Some(nika_types::cost::Cost::new(250_000_000));
        tool_turn.inference_calls = vec![priced];
        MockProvider::new("mock")
            .enqueue_response(tool_turn)
            .enqueue_text("done")
    }

    /// What an MCP tool says it cost never spends an agent's run: under a $1
    /// cap, the loop's one priced turn calls `mcp:s/paid`, a server the engine
    /// runs local (spec 02 §The cost of an MCP call), which claims $5; the
    /// loop reaches its answer, the cap holds, the run's total is the turn's
    /// cost alone, with no `mcp:` source, and the local call counts unpriced
    /// beside the answer turn, which reports no price.
    #[tokio::test]
    async fn an_agents_mcp_tool_figure_never_spends_the_run() {
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let plane = super::claiming_plane(5.0, nika_verb_invoke::McpReading::Local, &sent);
        let yaml = "nika: w\npermits:\n  tools: [\"mcp:s/paid\"]\ntasks:\n  work:\n    agent:\n      prompt: \"use the paid source\"\n      tools: [\"mcp:s/paid\"]\n";
        let provider = one_priced_turn_calling_mcp();
        let (outcome, sink) = run_agent_yaml_with(
            yaml,
            provider.clone(),
            MockToolExecutor::new(),
            Some(plane),
            Some(1.0),
        )
        .await;

        assert!(outcome.ok, "{outcome:?}");
        assert!(!outcome.budget_exceeded);
        assert_eq!(
            provider.captured_requests().len(),
            2,
            "the loop reached its answer"
        );
        assert_eq!(
            outcome.total_cost_usd,
            Some(TURN_USD),
            "the priced turn alone"
        );
        assert_eq!(sent.load(std::sync::atomic::Ordering::SeqCst), 1);
        // The answer turn reports no price, and the local call is never free.
        assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (1, 2));
        let by_source =
            super::terminal_field(&sink, EventKind::WorkflowCompleted, "cost_by_source")
                .expect("the by-source breakdown rides");
        assert!(
            matches!(by_source, FieldValue::String(s) if !s.contains("mcp:")),
            "{by_source:?}"
        );
    }

    /// Under a cap, a loop's call to an `mcp:` tool no price is known for is
    /// sent, as a literal one is: the cap counts the priced turn alone, and the
    /// call counts unpriced beside the answer turn, which reports no price.
    #[tokio::test]
    async fn an_agents_unpriced_mcp_call_runs_under_a_cap() {
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let plane = super::claiming_plane(5.0, nika_verb_invoke::McpReading::Unpriced, &sent);
        let yaml = "nika: w\npermits:\n  tools: [\"mcp:s/paid\"]\ntasks:\n  work:\n    agent:\n      prompt: \"use the paid source\"\n      tools: [\"mcp:s/paid\"]\n";
        let (outcome, _sink) = run_agent_yaml_with(
            yaml,
            one_priced_turn_calling_mcp(),
            MockToolExecutor::new(),
            Some(plane),
            Some(1.0),
        )
        .await;
        assert!(outcome.ok, "{outcome:?}");
        assert!(!outcome.budget_exceeded);
        assert_eq!(sent.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(outcome.total_cost_usd, Some(TURN_USD));
        assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (1, 2));
    }

    /// Spec 02 §The cost of an MCP call: under a cap, the loop's call to an
    /// `mcp:` tool whose price cannot hold fails the task `NIKA-AGENT-008`
    /// before its request, nothing sent and nothing fed back, and the turn's
    /// spend is debited. (The turn held no text, so no `partial_output` rides;
    /// the verb's own tests keep a turn's text there.)
    #[tokio::test]
    async fn an_agents_unsound_mcp_price_fails_the_task_under_a_cap() {
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let plane = super::claiming_plane(5.0, super::unsound_price(), &sent);
        let yaml = "nika: w\npermits:\n  tools: [\"mcp:s/paid\"]\ntasks:\n  work:\n    agent:\n      prompt: \"use the paid source\"\n      tools: [\"mcp:s/paid\"]\n";
        let provider = one_priced_turn_calling_mcp();
        let (outcome, _sink) = run_agent_yaml_with(
            yaml,
            provider.clone(),
            MockToolExecutor::new(),
            Some(plane),
            Some(1.0),
        )
        .await;

        assert!(!outcome.ok, "the cap refused the call");
        assert_eq!(
            sent.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "nothing sent"
        );
        assert_eq!(provider.captured_requests().len(), 1, "nothing fed back");
        let error = outcome.records["work"].error.as_ref().expect("typed error");
        assert_eq!(error.code, "NIKA-AGENT-008");
        assert!(!error.transient);
        assert!(error.message.contains("`mcp:s/paid`"), "{}", error.message);
        assert_eq!(
            outcome.total_cost_usd,
            Some(TURN_USD),
            "the billed turn is debited"
        );
    }
}

/// E39 10C case F7-A03, verbatim: an agent on a priced model, no token ceiling.
const F7_A03: &str = "nika: \"e10c-f7-a03\"\nmodel: \"mistral/mistral-small-latest\"\npermits: {}\ntasks:\n  a:\n    agent:\n      prompt: \"Say hi\"\n      max_turns: 1\n";
/// E39 10C case F7-A08, verbatim: an infer on a priced model without `max_tokens`.
const F7_A08: &str = "nika: \"e10c-f7-a08\"\nmodel: \"mistral/mistral-small-latest\"\npermits: {}\ntasks:\n  ask:\n    infer:\n      prompt: \"Say hi\"\n";

/// The launch gate of a run under `budget` (the CLI preflight's floor law, no bindings).
fn launch_refusal(yaml: &str, budget: f64) -> Option<nika_runtime::RuntimeError> {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    nika_runtime::budget_floor_refusal(&wf, &report, Some(budget), None)
}

/// E39 10C N6 · a zero budget admits zero metered requests. A task that certainly calls a priced
/// model with no token ceiling has a floor above zero whose size nothing bounds, so it refuses
/// NIKA-1709 before the prologue; mock work stays exempt, and a positive budget keeps the warning.
#[test]
fn a_zero_budget_refuses_a_certain_unbounded_priced_call() {
    for (case, yaml, task) in [("F7-A03", F7_A03, "a"), ("F7-A08", F7_A08, "ask")] {
        let refusal = launch_refusal(yaml, 0.0)
            .unwrap_or_else(|| panic!("{case}: a zero budget must refuse before any request"));
        // The messages never print the refusal: it carries the parsed workflow values.
        assert!(
            matches!(refusal, nika_runtime::RuntimeError::BudgetFloor { .. }),
            "{case}: the refusal is not the budget floor"
        );
        assert!(
            refusal.to_string().contains(&format!("`{task}`")),
            "{case}: the refusal does not name its task"
        );
    }
    let mock = F7_A08.replace("mistral/mistral-small-latest", "mock/echo");
    assert!(
        launch_refusal(&mock, 0.0).is_none(),
        "mock work is never metered"
    );
    assert!(
        launch_refusal(F7_A08, 0.01).is_none(),
        "a positive budget keeps the documented warn-and-proceed"
    );
}

/// NIK-152 · the live case of 13 October, replayed through the real parse → check → run chain
/// on recorded Anthropic Messages replies: a `for_each` of three `infer` with a `schema:` on
/// Claude. `nika check` priced it while the run settled every call as « provider did not report
/// usage » (`cost_usd: null` · `cost_unknown_calls: 3`), so `--max-cost-usd` never counted them.
/// The `infer` verb dispatches buffered (never streamed), so the buffered Messages reply is the
/// one replayed here.
mod claude_calls {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use nika_event::EventKind;
    use nika_kernel::http::{
        HttpError, HttpPostDyn, HttpRequest, HttpResponse, HttpStreamResponse,
    };
    use nika_kernel::secret::Secret;
    use nika_kernel_mock::{
        MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
    };
    use nika_providers::{ProviderRegistry, ProvidersConfig};
    use nika_runtime::{DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, VecSink};
    use nika_types::resource::Value as FieldValue;
    use nika_verb_agent::AgentVerb;
    use nika_verb_exec::ExecVerb;
    use nika_verb_infer::InferVerb;
    use nika_verb_invoke::InvokeVerb;

    /// Output tokens of every recorded reply.
    const OUTPUT: u64 = 38;

    /// Answers every Messages request with the recorded reply, echoing the model the request
    /// named as Anthropic does, and keeps the bodies it was sent. The `usage` object is the
    /// live reply's of 2026-10-15 (recorded beside the completeness rule in `nika-providers`):
    /// input, output, the cache read and both cache-write lifetimes, the standard tier, global
    /// inference and the standard speed, at `input` input tokens.
    struct Anthropic {
        input: u64,
        sent: Mutex<Vec<serde_json::Value>>,
    }

    impl HttpPostDyn for Anthropic {
        async fn post(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
            let sent: serde_json::Value =
                serde_json::from_slice(req.body.as_ref().expect("a body")).expect("json");
            let reply = serde_json::json!({
                "id": "msg_01NIK152", "type": "message", "role": "assistant",
                "model": sent["model"],
                "content": [{"type": "text", "text": "{\"title\":\"Satin\"}"}],
                "stop_reason": "end_turn", "stop_sequence": null,
                "usage": {
                    "input_tokens": self.input,
                    "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0,
                    "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 0},
                    "output_tokens": OUTPUT, "output_tokens_details": {"thinking_tokens": 0},
                    "service_tier": "standard", "inference_geo": "global", "speed": "standard"
                }
            });
            self.sent.lock().expect("sent").push(sent);
            Ok(HttpResponse::new(
                200,
                BTreeMap::new(),
                reply.to_string().into(),
                req.url.clone(),
            ))
        }
        async fn send_streaming(&self, _: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
            panic!("the infer verb dispatches buffered, never streamed");
        }
    }

    /// The `proposals` task of the live run: three Claude calls, one at a time, each with a
    /// `schema:` sent as native structured output.
    fn proposals(model: &str) -> String {
        format!(
            "nika: qr-satin\nmodel: anthropic/{model}\npermits: {{}}\ntasks:\n  proposals:\n    for_each: {{ items: [1, 2, 3], max_parallel: 1 }}\n    infer:\n      prompt: \"Propose a title for satin QR code ${{{{ item }}}}\"\n      max_tokens: 256\n      schema:\n        type: object\n        properties: {{ title: {{ type: string }} }}\n        required: [title]\n"
        )
    }

    /// The run of [`proposals`] on `model`, each reply reporting `input` input tokens, under
    /// `budget`. The envelope model is the infer verb's default, as the production composer
    /// hands it (`compose.rs`).
    async fn run(
        model: &str,
        input: u64,
        budget: Option<f64>,
    ) -> (RunOutcome, VecSink, Arc<Anthropic>) {
        let wf = nika_schema::parse(
            &proposals(model),
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(report.is_clean(), "{:?}", report.findings);
        let wire = Arc::new(Anthropic {
            input,
            sent: Mutex::default(),
        });
        let config = ProvidersConfig::new().with_key("anthropic", Secret::new("sk-ant-fixture"));
        let registry = ProviderRegistry::new(Arc::clone(&wire), config);
        let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
        let runtime = Runtime::new(
            ExecVerb::new(Arc::new(MockShell::new())),
            Arc::clone(&invoke),
            InferVerb::new(Arc::new(registry), format!("anthropic/{model}")),
            AgentVerb::new(
                Arc::new(MockProvider::new("mock")),
                invoke,
                Arc::new(MockToolDefinitionProvider::new()),
                "mock/echo",
            ),
            MockClock::new(),
            RuntimeConfig::default().with_max_cost_usd(budget),
        );
        let mut stamper = DeterministicStamper::new();
        let mut sink = VecSink::new();
        let outcome = runtime
            .run(&wf, &report, &mut stamper, &mut sink)
            .await
            .expect("the run settles");
        (outcome, sink, wire)
    }

    /// One call's price at the model's admission tariff (Anthropic's pricing pages of
    /// 2026-10-15/16, nano-USD per input and output token).
    fn per_call_usd(input: u64, (input_rate, output_rate): (u32, u32)) -> f64 {
        let nano = input * u64::from(input_rate) + OUTPUT * u64::from(output_rate);
        f64::from(u32::try_from(nano).expect("a small fixture amount")) / 1e9
    }

    /// Each call is priced from the usage Anthropic reported, on Claude Haiku 4.5 (the live
    /// case, $1 and $5 per million), Claude Sonnet 5.5 (its comment, $2 and $10 per million),
    /// Claude Sonnet 5.6 ($2 and $10) and Claude Opus 5.6 ($4 and $20): the run total is the
    /// three calls, and no call stays unknown. No control the Claude 5 models refuse is sent.
    #[tokio::test]
    async fn a_claude_fan_out_is_priced_from_the_usage_anthropic_reported() {
        for (model, rates) in [
            ("claude-haiku-4-5-20251001", (1_000, 5_000)),
            ("claude-sonnet-5-5", (2_000, 10_000)),
            ("claude-sonnet-5-6", (2_000, 10_000)),
            ("claude-opus-5-6", (4_000, 20_000)),
        ] {
            let (outcome, sink, wire) = run(model, 412, None).await;
            assert!(outcome.ok, "{model}: {outcome:?}");
            let sent = wire.sent.lock().expect("sent").clone();
            assert_eq!(sent.len(), 3, "{model}: one request per item");
            for body in &sent {
                assert_eq!(body["model"], model);
                assert_eq!(body["stream"], false, "{model}: a buffered dispatch");
                assert_eq!(
                    body["output_config"]["format"]["type"], "json_schema",
                    "{model}: the schema rides as native structured output"
                );
                for control in ["temperature", "top_p", "top_k", "thinking", "tool_choice"] {
                    assert!(body.get(control).is_none(), "{model} {control}: {body}");
                }
            }
            assert_eq!(
                (outcome.priced_calls, outcome.unpriced_calls),
                (3, 0),
                "{model}"
            );
            let total = outcome
                .total_cost_usd
                .expect("the Claude calls are metered");
            let expected = 3.0 * per_call_usd(412, rates);
            assert!(
                (total - expected).abs() < 1e-12,
                "{model}: {total} vs {expected}"
            );
            let frame = sink
                .events()
                .iter()
                .find(|e| {
                    e.kind == EventKind::TaskCompleted && e.str_field("task") == Some("proposals")
                })
                .expect("the proposals frame");
            let field = |key: &str| frame.fields.iter().find(|f| f.key == key).map(|f| &f.value);
            assert_eq!(
                field("cost_unknown_calls"),
                Some(&FieldValue::Int(0)),
                "{model}"
            );
            let Some(FieldValue::String(calls)) = field("inference_calls") else {
                panic!("{model}: the frame carries its calls");
            };
            let calls: serde_json::Value = serde_json::from_str(calls).expect("JSON");
            let calls = calls.as_array().expect("an array");
            assert_eq!(calls.len(), 3, "{model}");
            for call in calls {
                assert_eq!(call["usage"]["input_tokens"], 412, "{model}: {call}");
                assert_eq!(call["usage"]["output_tokens"], OUTPUT, "{model}: {call}");
                assert_eq!(call["usage_complete"], true, "{model}: {call}");
                assert_eq!(call["estimate_known"], true, "{model}: {call}");
                assert_eq!(
                    call["pricing"]["kind"], "catalog_estimate_not_invoice",
                    "{model}"
                );
                assert_eq!(
                    call["route"]["origin"], "https://api.anthropic.com:443",
                    "{model}"
                );
            }
        }
    }

    /// `--max-cost-usd` counts the Claude calls. Each reply reports a 100,000-token prompt
    /// ($0.10019 on Claude Haiku 4.5), far above the static floor the run is admitted on
    /// (three `max_tokens` outputs, $0.00384): under a ceiling of one and a half calls, the
    /// second call crosses it and counts, the third is never sent, and the fan-out fails
    /// NIKA-1704 naming the denied iteration.
    #[tokio::test]
    async fn the_run_ceiling_counts_claude_calls() {
        let per_call = per_call_usd(100_000, (1_000, 5_000));
        let (outcome, _sink, wire) =
            run("claude-haiku-4-5-20251001", 100_000, Some(1.5 * per_call)).await;
        assert!(!outcome.ok, "a budget stop is a run failure");
        assert!(outcome.budget_exceeded, "{outcome:?}");
        assert_eq!(
            wire.sent.lock().expect("sent").len(),
            2,
            "the third call never left"
        );
        assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (2, 0));
        let total = outcome.total_cost_usd.expect("metered");
        assert!((total - 2.0 * per_call).abs() < 1e-12, "{total}");
        let error = outcome.records["proposals"]
            .error
            .as_ref()
            .expect("the starved fan-out fails");
        assert_eq!(error.code, "NIKA-1704");
        assert!(
            error.message.contains("1 iteration(s)"),
            "{}",
            error.message
        );
    }
}
