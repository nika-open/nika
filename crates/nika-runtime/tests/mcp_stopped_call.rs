// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! A task `timeout:` that cuts an `mcp:` call names the call it stopped:
//! the timeout's error details, the task's terminal frame and the run's
//! settlement (`stopped_calls`) carry it, `unknown` once the call was sent
//! and `not_sent` when it never was, whatever the task became: failed,
//! continued past (`on_error: skip`) or recovered.

use std::sync::Arc;
use std::time::{Duration, Instant};

use nika_clock::SystemClock;
use nika_event::EventKind;
use nika_event::settlement::{StopOutcome, StoppedCall};
use nika_kernel::CancelCtx;
use nika_kernel::tool_executor::{ToolCall, ToolResult};
use nika_kernel_mock::{MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{
    DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, SecretResolveError, TaskStatus,
    VecSink, WorkflowSecretResolver,
};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::{InvokeVerb, McpPlane};

/// One slow `mcp:` task under a 200 ms `timeout:` (with `on_error`, when given).
fn slow_mcp(on_error: &str) -> String {
    format!(
        "nika: w\npermits:\n  tools: [\"mcp:s/slow\"]\ntasks:\n  a:\n    timeout: \"200ms\"\n{on_error}    invoke: {{ tool: \"mcp:s/slow\" }}\n"
    )
}

/// The same stoppable slow server arrangement for each timeout case.
fn slow_mcp_plane(begins: bool) -> McpPlane {
    McpPlane::stoppable(
        Arc::new(move |call: ToolCall, stop: &CancelCtx| {
            // `begins`: the server took the call; otherwise it still queued.
            if begins {
                let _ = stop.begin();
            }
            let started = Instant::now();
            while !stop.is_cancelled() && started.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(ToolResult::success(call.id.to_string(), "late"))
        }),
        Arc::new(Vec::new),
    )
}

/// The run of `source` over that server, holding `secret` where the file declares one.
async fn run_of(source: &str, begins: bool, secret: Secret) -> (RunOutcome, VecSink) {
    let wf = nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{:?}", report.findings);
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    invoke.install_mcp_plane(slow_mcp_plane(begins));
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
    .with_secret_resolver(Arc::new(secret));
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let run = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("the run settles");
    (run, sink)
}

/// The value of every secret a file declares.
struct Secret(&'static str);

impl WorkflowSecretResolver for Secret {
    fn resolve(
        &self,
        _: &str,
        _: &nika_schema::types::SecretRef,
    ) -> Result<String, SecretResolveError> {
        Ok(self.0.to_owned())
    }
}

/// The names in a stopped call are the engine's: a secret that is a word of them leaves the run
/// one row for the call, the frame and the error alike.
#[tokio::test]
async fn a_stopped_call_is_named_once_beside_any_secret() {
    for secret in ["slow", "unknown", "stopped"] {
        let declared = "permits:\n";
        let source = slow_mcp("").replace(
            declared,
            &format!("secrets:\n  token: {{ source: env, key: TOKEN }}\n{declared}"),
        );
        let (run, sink) = run_of(&source, true, Secret(secret)).await;
        let error = run.records["a"].error.as_ref().expect("the timeout");
        let named = &error.details.as_ref().expect("the stopped call")["stopped_call"];
        assert_eq!(named["tool"], "mcp:s/slow", "{secret}");
        assert_eq!(named["outcome"], "unknown", "{secret}");
        let call_id = named["call_id"].as_str().expect("the call id").to_owned();
        assert_eq!(
            run.settlement.stopped_calls,
            vec![StoppedCall::new(
                "a",
                "mcp:s/slow",
                call_id,
                StopOutcome::Unknown
            )],
            "{secret}"
        );
        let frame = (sink.events().iter())
            .find(|event| event.kind == EventKind::TaskFailed)
            .and_then(|event| event.str_field("stopped_call"));
        assert!(frame.is_some(), "{secret}");
    }
}

#[tokio::test]
async fn a_timeout_names_the_mcp_call_it_stopped() {
    let skip = "    on_error: { skip: true }\n";
    let recover = "    on_error: { recover: \"fallback\" }\n";
    for (begins, outcome, on_error, status, terminal) in [
        (
            true,
            StopOutcome::Unknown,
            "",
            TaskStatus::Failure,
            EventKind::TaskFailed,
        ),
        (
            false,
            StopOutcome::NotSent,
            "",
            TaskStatus::Failure,
            EventKind::TaskFailed,
        ),
        (
            true,
            StopOutcome::Unknown,
            skip,
            TaskStatus::Skipped,
            EventKind::TaskSkipped,
        ),
        (
            true,
            StopOutcome::Unknown,
            recover,
            TaskStatus::Success,
            EventKind::TaskCompleted,
        ),
    ] {
        let (run, sink) = run_of(&slow_mcp(on_error), begins, Secret("held")).await;

        let record = &run.records["a"];
        assert_eq!(record.status, status, "{on_error}");
        let error = record
            .error
            .as_ref()
            .or(record.recovered_from.as_ref())
            .expect("the timeout");
        assert_eq!(error.code, "NIKA-TIMEOUT-001");
        let details = error.details.as_ref().expect("the stopped call");
        assert_eq!(details["stopped_call"]["tool"], "mcp:s/slow");
        assert_eq!(details["stopped_call"]["outcome"], outcome.as_str());
        let call_id = details["stopped_call"]["call_id"]
            .as_str()
            .expect("the call id")
            .to_owned();
        let frame = sink
            .events()
            .iter()
            .find(|e| e.kind == terminal)
            .expect("the task's terminal frame");
        let field: serde_json::Value =
            serde_json::from_str(frame.str_field("stopped_call").expect("the frame names it"))
                .expect("one JSON text");
        assert_eq!(
            field, details["stopped_call"],
            "the frame mirrors the error"
        );
        assert_eq!(
            run.settlement.stopped_calls,
            vec![StoppedCall::new("a", "mcp:s/slow", call_id, outcome)],
            "{on_error}"
        );
    }
}
