// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! Operator control is distinct from authored recovery, including on resume.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nika_clock::SystemClock;
use nika_event::EventKind;
use nika_kernel::process::{ShellCommand, ShellError, ShellResult, ShellRunDyn};
use nika_kernel::tool_executor::{StopOutcome, ToolCall, ToolErrorMeta, ToolResult};
use nika_kernel_mock::{MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::resume::{PriorSuccess, ResumePlan, fields};
use nika_runtime::{
    DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, TaskStatus, TerminalCause, VecSink,
};
use nika_types::cancel::CancelCtx;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::{InvokeVerb, McpPlane};

#[derive(Clone, Copy)]
enum Reply {
    OperatorStopped,
    CompletedAfterStop,
    OrdinaryErrorAfterStop,
    CancelCodeAfterStop,
    StoppedWithoutOperator,
    Timeout,
    /// The first call fails on a transport error a `retry:` takes back, the next succeeds.
    TransientThenSuccess,
    /// [`Reply::TransientThenSuccess`], the operator's stop landing while the first call runs.
    TransientAfterStop,
    Success,
}

fn source(on_error: &str, timeout: &str) -> String {
    format!(
        "nika: w\npermits:\n  tools: [\"mcp:s/work\"]\ntasks:\n  a:\n{timeout}{on_error}    invoke: {{ tool: \"mcp:s/work\" }}\n"
    )
}

async fn run_leg(
    source: &str,
    reply: Reply,
    cancel: CancelCtx,
    calls: Arc<Mutex<Vec<String>>>,
    plan: ResumePlan,
) -> (RunOutcome, VecSink) {
    let wf = nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{:?}", report.findings);
    let operator = cancel.clone();
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    invoke.install_mcp_plane(McpPlane::stoppable(
        Arc::new(move |call: ToolCall, stop: &CancelCtx| {
            let first = {
                let mut calls = calls.lock().expect("calls");
                calls.push(call.id.to_string());
                calls.len() == 1
            };
            let _ = stop.begin();
            match reply {
                Reply::OperatorStopped => {
                    operator.cancel();
                    assert!(stop.is_cancelled());
                    Ok(ToolResult::stopped(&call, StopOutcome::Unknown))
                }
                Reply::CompletedAfterStop => {
                    operator.cancel();
                    Ok(ToolResult::success(call.id.to_string(), "finished"))
                }
                Reply::OrdinaryErrorAfterStop => {
                    operator.cancel();
                    Ok(ToolResult::error(call.id.to_string(), "ordinary error"))
                }
                Reply::CancelCodeAfterStop => {
                    operator.cancel();
                    Ok(
                        ToolResult::error(call.id.to_string(), "NIKA-CANCEL-001").with_error_meta(
                            ToolErrorMeta::new(Some("NIKA-CANCEL-001".to_owned()), false),
                        ),
                    )
                }
                Reply::StoppedWithoutOperator => {
                    assert!(!operator.is_cancelled());
                    Ok(ToolResult::stopped(&call, StopOutcome::Unknown))
                }
                Reply::Timeout => {
                    let began = Instant::now();
                    while !stop.is_cancelled() && began.elapsed() < Duration::from_secs(5) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(ToolResult::success(call.id.to_string(), "too late"))
                }
                Reply::TransientThenSuccess | Reply::TransientAfterStop if first => {
                    if matches!(reply, Reply::TransientAfterStop) {
                        operator.cancel();
                    }
                    let meta = ToolErrorMeta::new(Some("NIKA-MCP-002".to_owned()), true);
                    Ok(
                        ToolResult::error(call.id.to_string(), "the server closed the stream")
                            .with_error_meta(meta),
                    )
                }
                Reply::Success | Reply::TransientThenSuccess | Reply::TransientAfterStop => {
                    Ok(ToolResult::success(call.id.to_string(), "fresh"))
                }
            }
        }),
        Arc::new(Vec::new),
    ));
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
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
        SystemClock,
        RuntimeConfig::default(),
    )
    .with_cancel(cancel)
    .with_resume_plan(plan);
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the leg settles");
    (outcome, sink)
}

fn plan_from(sink: &VecSink) -> ResumePlan {
    sink.events()
        .iter()
        .filter(|event| event.kind == EventKind::TaskCompleted)
        .filter_map(|event| {
            Some((
                event.str_field("task")?.to_owned(),
                PriorSuccess::new(
                    event.str_field(fields::DEF_HASH)?.to_owned(),
                    event.str_field(fields::INPUT_HASH)?.to_owned(),
                    serde_json::from_str(event.str_field(fields::OUTPUT)?).expect("output JSON"),
                ),
            ))
        })
        .collect()
}

const RECOVER: &str = "    on_error: { recover: \"fallback\" }\n";

#[tokio::test]
async fn genuine_operator_control_bypasses_error_armor_without_a_success_trio() {
    for on_error in ["", "    on_error: { skip: true }\n", RECOVER] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (run, sink) = run_leg(
            &source(on_error, ""),
            Reply::OperatorStopped,
            CancelCtx::new(),
            Arc::clone(&calls),
            ResumePlan::new(),
        )
        .await;
        assert!(run.cancelled);
        assert!(!run.ok);
        let record = &run.records["a"];
        assert_eq!(record.status, TaskStatus::Cancelled);
        assert_eq!(record.cause, TerminalCause::Operator);
        assert_eq!(record.output, serde_json::Value::Null);
        assert!(record.error.is_none());
        assert!(record.recovered_from.is_none());
        assert!(record.attempts.is_none());
        let terminal = sink
            .events()
            .iter()
            .filter(|event| {
                event.str_field("task") == Some("a")
                    && matches!(
                        event.kind,
                        EventKind::TaskCompleted
                            | EventKind::TaskFailed
                            | EventKind::TaskSkipped
                            | EventKind::TaskCancelled
                    )
            })
            .collect::<Vec<_>>();
        assert_eq!(terminal.len(), 1);
        assert_eq!(terminal[0].kind, EventKind::TaskCancelled);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                terminal[0].str_field("outcome").expect("outcome")
            )
            .expect("JSON"),
            serde_json::json!({"class": "cancelled", "cause": "operator", "payload": {"reason": "operator"}}),
        );
        for key in [fields::DEF_HASH, fields::INPUT_HASH, fields::OUTPUT] {
            assert!(terminal[0].str_field(key).is_none(), "{key}");
        }
        assert_eq!(
            run.settlement.stopped_calls,
            vec![nika_event::settlement::StoppedCall::new(
                "a",
                "mcp:s/work",
                calls.lock().expect("calls")[0].clone(),
                nika_event::settlement::StopOutcome::Unknown,
            )]
        );
        assert!(plan_from(&sink).is_empty());
    }
}

#[tokio::test]
async fn an_operator_stopped_leg_executes_again_instead_of_cache_hitting() {
    let wf = source(RECOVER, "");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (_, first) = run_leg(
        &wf,
        Reply::OperatorStopped,
        CancelCtx::new(),
        Arc::clone(&calls),
        ResumePlan::new(),
    )
    .await;
    let plan = plan_from(&first);
    assert!(plan.is_empty());
    let (resumed, _) = run_leg(
        &wf,
        Reply::Success,
        CancelCtx::new(),
        Arc::clone(&calls),
        plan,
    )
    .await;
    assert!(resumed.ok);
    assert!(resumed.cache_hits.is_empty());
    assert_eq!(resumed.records["a"].output, serde_json::json!("fresh"));
    assert_eq!(calls.lock().expect("calls").len(), 2);
}

#[tokio::test]
async fn ordinary_errors_and_code_strings_remain_recoverable_after_stop() {
    for reply in [Reply::OrdinaryErrorAfterStop, Reply::CancelCodeAfterStop] {
        let (run, sink) = run_leg(
            &source(RECOVER, ""),
            reply,
            CancelCtx::new(),
            Arc::new(Mutex::new(Vec::new())),
            ResumePlan::new(),
        )
        .await;
        assert!(run.cancelled);
        assert_eq!(run.records["a"].status, TaskStatus::Success);
        assert_eq!(run.records["a"].cause, TerminalCause::Recovered);
        assert_eq!(run.records["a"].output, serde_json::json!("fallback"));
        assert_eq!(plan_from(&sink).len(), 1);
    }
}

#[tokio::test]
async fn ordinary_error_skip_remains_valid_during_a_run_stop() {
    let (run, _) = run_leg(
        &source("    on_error: { skip: true }\n", ""),
        Reply::OrdinaryErrorAfterStop,
        CancelCtx::new(),
        Arc::new(Mutex::new(Vec::new())),
        ResumePlan::new(),
    )
    .await;
    assert!(run.cancelled);
    assert_eq!(run.records["a"].status, TaskStatus::Skipped);
    assert_eq!(run.records["a"].cause, TerminalCause::ErrorSkip);
    assert_eq!(
        run.records["a"].error.as_ref().expect("error").code,
        "NIKA-451"
    );
}

#[tokio::test]
async fn genuinely_completed_inflight_success_keeps_its_checkpoint() {
    let (run, sink) = run_leg(
        &source("", ""),
        Reply::CompletedAfterStop,
        CancelCtx::new(),
        Arc::new(Mutex::new(Vec::new())),
        ResumePlan::new(),
    )
    .await;
    assert!(run.cancelled);
    assert_eq!(run.records["a"].status, TaskStatus::Success);
    assert_eq!(run.records["a"].cause, TerminalCause::Normal);
    assert_eq!(run.records["a"].output, serde_json::json!("finished"));
    assert_eq!(plan_from(&sink).len(), 1);
}

#[tokio::test]
async fn timeout_and_nonoperator_recovered_successes_still_cache_hit() {
    for (reply, timeout, code) in [
        (
            Reply::Timeout,
            "    timeout: \"100ms\"\n",
            "NIKA-TIMEOUT-001",
        ),
        (Reply::StoppedWithoutOperator, "", "NIKA-CANCEL-001"),
    ] {
        let wf = source(RECOVER, timeout);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (first, sink) = run_leg(
            &wf,
            reply,
            CancelCtx::new(),
            Arc::clone(&calls),
            ResumePlan::new(),
        )
        .await;
        assert!(first.ok);
        assert!(!first.cancelled);
        assert_eq!(first.records["a"].cause, TerminalCause::Recovered);
        assert_eq!(
            first.records["a"]
                .recovered_from
                .as_ref()
                .expect("original")
                .code,
            code
        );
        let plan = plan_from(&sink);
        assert_eq!(plan.len(), 1);
        let (resumed, _) = run_leg(
            &wf,
            Reply::Success,
            CancelCtx::new(),
            Arc::clone(&calls),
            plan,
        )
        .await;
        assert!(resumed.ok);
        assert_eq!(resumed.cache_hits, vec!["a".to_owned()]);
        assert_eq!(resumed.records["a"].output, serde_json::json!("fallback"));
        assert_eq!(calls.lock().expect("calls").len(), 1);
    }
}

/// A `retry:` that waits one minute between its attempts.
const RETRY: &str = "    retry: { max_attempts: 3, backoff_ms: 60000, backoff_strategy: fixed, jitter: false, on_codes: [NIKA-MCP-002] }\n";

/// #2529 · a retry never goes out after the operator's stop: not when the stop lands while the
/// task waits out its backoff, nor when it lands while the attempt that fails is under way. The
/// task settles cancelled by the operator at once, whatever its `on_error:`, and the retry that
/// never went out is neither counted nor journaled.
#[tokio::test(start_paused = true)]
async fn a_retry_never_goes_out_after_the_operators_stop() {
    for on_error in ["", "    on_error: { skip: true }\n", RECOVER] {
        for reply in [Reply::TransientThenSuccess, Reply::TransientAfterStop] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let cancel = CancelCtx::new();
            let operator = cancel.clone();
            let stop = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                operator.cancel();
            });
            let began = tokio::time::Instant::now();
            let (run, sink) = run_leg(
                &source(on_error, RETRY),
                reply,
                cancel,
                Arc::clone(&calls),
                ResumePlan::new(),
            )
            .await;
            assert!(
                began.elapsed() < Duration::from_secs(3),
                "the stop ends the wait, never the backoff: {:?}",
                began.elapsed()
            );
            stop.abort();
            assert_eq!(
                calls.lock().expect("calls").len(),
                1,
                "one attempt went out"
            );
            assert!(run.cancelled);
            assert!(!run.ok);
            let record = &run.records["a"];
            assert_eq!(record.status, TaskStatus::Cancelled, "{on_error}");
            assert_eq!(record.cause, TerminalCause::Operator);
            assert!(record.error.is_none());
            assert!(record.recovered_from.is_none());
            assert!(
                !(sink.events().iter()).any(|event| event.kind == EventKind::TaskRetrying),
                "no retry is announced that never went out"
            );
            assert!(plan_from(&sink).is_empty(), "a resume runs the task again");
        }
    }
}

/// #2529 · each item of a fan-out waits out its own backoff, and the stop ends every one.
#[tokio::test(start_paused = true)]
async fn a_fan_out_item_waiting_for_its_retry_never_goes_out_after_the_stop() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let cancel = CancelCtx::new();
    let operator = cancel.clone();
    let stop = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        operator.cancel();
    });
    let fan = format!("    for_each: {{ items: [\"one\"] }}\n{RETRY}");
    let (run, _) = run_leg(
        &source("", &fan),
        Reply::TransientThenSuccess,
        cancel,
        Arc::clone(&calls),
        ResumePlan::new(),
    )
    .await;
    stop.await.expect("the operator stopped the run");
    assert_eq!(calls.lock().expect("calls").len(), 1);
    let record = &run.records["a"];
    assert_eq!(
        (record.status, record.cause),
        (TaskStatus::Cancelled, TerminalCause::Operator)
    );
}

/// The shell double of a fan-out: `step flaky` fails at once, any other item works three seconds.
/// It keeps what started and what finished, in order, and starts no process.
#[derive(Clone, Default)]
struct Steps {
    started: Arc<Mutex<Vec<String>>>,
    finished: Arc<Mutex<Vec<String>>>,
}

impl ShellRunDyn for Steps {
    async fn run(&self, command: ShellCommand) -> Result<ShellResult, ShellError> {
        let item = command.args.first().cloned().unwrap_or_default();
        self.started.lock().expect("started").push(item.clone());
        let flaky = item == "flaky";
        if !flaky {
            tokio::time::sleep(Duration::from_secs(3)).await;
            self.finished.lock().expect("finished").push(item);
        }
        let took = Duration::from_millis(1);
        Ok(ShellResult::new(i32::from(flaky), "", "", took))
    }
}

/// Run the fan-out `each` over `fan`, the operator stopping it one second in, on the paused
/// clock: the outcome, the status of each item's row, and the seconds the run took.
async fn stop_a_fan(steps: &Steps, fan: &str) -> (RunOutcome, Vec<String>, f64) {
    let source = format!(
        "nika: w\npermits:\n  exec: [\"step\"]\ntasks:\n  each:\n{fan}    exec: {{ command: [\"step\", \"${{{{ item }}}}\"] }}\n"
    );
    let wf = nika_schema::parse(
        &source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{:?}", report.findings);
    let cancel = CancelCtx::new();
    let operator = cancel.clone();
    let stop = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        operator.cancel();
    });
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(steps.clone())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(ProviderRegistry::without_http(ProvidersConfig::default())),
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        SystemClock,
        RuntimeConfig::default(),
    )
    .with_cancel(cancel);
    let mut sink = VecSink::new();
    let began = tokio::time::Instant::now();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let took = began.elapsed().as_secs_f64();
    stop.await.expect("the operator stopped the run");
    let terminal = (sink.events().iter())
        .find(|event| {
            event.kind == EventKind::TaskCancelled && event.str_field("task") == Some("each")
        })
        .expect("the fan-out settles cancelled");
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(terminal.str_field("items").expect("items")).expect("rows");
    let statuses = (rows.iter())
        .map(|row| row["status"].as_str().expect("status").to_owned())
        .collect();
    (outcome, statuses, took)
}

/// #2529 · a stop ends only what waits. One item waits out its retry's backoff, the other works:
/// under the default `fail_fast`, the waiting one is cancelled and the working one finishes and
/// is counted (spec 13 `cancelled` · `operator`), never dropped halfway.
#[tokio::test(start_paused = true)]
async fn a_stop_ends_the_waiting_item_and_lets_the_working_one_finish() {
    let steps = Steps::default();
    let fan = "    for_each: { items: [\"flaky\", \"slow\"], max_parallel: 2 }\n    retry: { max_attempts: 3, backoff_ms: 60000, backoff_strategy: fixed, jitter: false, on_codes: [NIKA-EXEC-001] }\n";
    let (run, rows, took) = stop_a_fan(&steps, fan).await;
    assert_eq!(rows, ["cancelled", "ok"]);
    assert_eq!(*steps.finished.lock().expect("finished"), ["slow"]);
    assert_eq!(
        *steps.started.lock().expect("started"),
        ["flaky", "slow"],
        "no second attempt left"
    );
    assert!((3.0..4.0).contains(&took), "{took}");
    let record = &run.records["each"];
    assert_eq!(
        (record.status, record.cause),
        (TaskStatus::Cancelled, TerminalCause::Operator)
    );
    assert!(run.cancelled);
}

/// #2529 · an item that waits for its start under `min_interval:` has not started: the stop
/// keeps it from starting at all (spec 03), and the item at work finishes.
#[tokio::test(start_paused = true)]
async fn a_paced_item_never_starts_after_the_stop() {
    let steps = Steps::default();
    let fan = "    for_each: { items: [\"one\", \"two\", \"three\"], min_interval: \"60s\" }\n";
    let (run, rows, took) = stop_a_fan(&steps, fan).await;
    assert_eq!(*steps.started.lock().expect("started"), ["one"]);
    assert_eq!(rows, ["ok", "never_started", "never_started"]);
    assert!((3.0..4.0).contains(&took), "{took}");
    let record = &run.records["each"];
    assert_eq!(
        (record.status, record.cause),
        (TaskStatus::Cancelled, TerminalCause::Operator)
    );
}

/// A run nobody stops keeps its retry and the whole of its backoff.
#[tokio::test(start_paused = true)]
async fn without_a_stop_a_retry_goes_out_once_its_backoff_elapsed() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let began = tokio::time::Instant::now();
    let (run, sink) = run_leg(
        &source("", RETRY),
        Reply::TransientThenSuccess,
        CancelCtx::new(),
        Arc::clone(&calls),
        ResumePlan::new(),
    )
    .await;
    let waited = began.elapsed();
    assert!(
        waited >= Duration::from_secs(60) && waited < Duration::from_secs(61),
        "{waited:?}"
    );
    assert!(run.ok);
    assert_eq!(calls.lock().expect("calls").len(), 2);
    assert_eq!(run.records["a"].attempts, Some(2));
    let retrying = (sink.events().iter())
        .filter(|event| event.kind == EventKind::TaskRetrying)
        .count();
    assert_eq!(retrying, 1);
}
