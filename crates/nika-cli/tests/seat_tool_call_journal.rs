// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

//! The tool calls a seat reported reach the run's journal through the one emission path (the
//! runtime's agent events, its redacting sink, the journal writer), and the journal still
//! verifies: its chain walks end to end, its rows are masked, and past the task's bound one
//! last row counts the calls not recorded. The seat is a scripted beat stream: no host
//! program, no adapter. Every assertion that a planted value is gone names the case, never
//! the value.

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use nika_kernel::ai::harness::{
    DynAgentBackend, HarnessError, HarnessEvent, HarnessEventStream, HarnessOutcome,
    HarnessRequest, HarnessToolCall,
};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};

/// A planted value the run resolves as a secret, in a reported command's title.
const PLANTED: &str = "planted-91c4e07ab3";

/// The beats a seat sends, in order.
struct Beats(VecDeque<HarnessEvent>);

impl futures_core::Stream for Beats {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.get_mut().0.pop_front().map(Ok))
    }
}

/// A seat that reports `calls` tool calls in its turn, then completes it.
struct Seat {
    calls: usize,
}

impl DynAgentBackend for Seat {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let mut beats = VecDeque::from([HarnessEvent::SessionConfined {
            mode: Some("default".to_owned()),
            selected: true,
            unasked: "reads files in the project".to_owned(),
        }]);
        for n in 0..self.calls {
            let mut call = HarnessToolCall::new(&format!("call-{n}"));
            call.set_kind("execute");
            call.set_title(&format!("git push https://bot:{PLANTED}@forge.example/{n}"));
            call.set_raw_input_bytes(64);
            call.set_status("completed");
            beats.push_back(HarnessEvent::ToolCallObserved {
                call: Box::new(call),
            });
        }
        beats.push_back(HarnessEvent::Completed {
            outcome: Box::new(HarnessOutcome::new("done")),
        });
        Box::pin(async move { Ok(Box::pin(Beats(beats)) as HarnessEventStream) })
    }
}

/// The run's one secret, `tok`, is [`PLANTED`].
struct Resolver;

impl nika_runtime::WorkflowSecretResolver for Resolver {
    fn resolve(
        &self,
        name: &str,
        _reference: &nika_schema::types::SecretRef,
    ) -> Result<String, nika_runtime::SecretResolveError> {
        if name == "tok" {
            return Ok(PLANTED.to_owned());
        }
        Err(nika_runtime::SecretResolveError {
            name: name.to_owned(),
            reason: "absent".to_owned(),
        })
    }
}

/// One run of an `agent:` task on a seat that reports `calls` calls, journaled in `dir`: the
/// journal's path.
fn journal_of(calls: usize, dir: &std::path::Path) -> std::path::PathBuf {
    let yaml = "nika: seat-tool-call-journal\nmodel: mock/echo\npermits: { exec: [\"git\"] }\n\
                secrets:\n  tok: { source: env, key: NIKA_TOK }\n\
                tasks:\n  ask:\n    agent:\n      prompt: \"tidy the repository\"\n";
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let invoke = Arc::new(nika_verb_invoke::InvokeVerb::new(Arc::new(
        MockToolExecutor::new(),
    )));
    let runtime = nika_runtime::Runtime::new(
        nika_verb_exec::ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        nika_verb_infer::InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            "mock/echo",
        ),
        nika_verb_agent::AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        nika_runtime::RuntimeConfig::default(),
    )
    .with_secret_resolver(Arc::new(Resolver))
    .with_harness_backend(Arc::new(Seat { calls }), "claude-code".into())
    .expect("seated");
    let mut sink = nika_dap::journal::TraceFileSink::new(dir);
    let executor = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("executor");
    let outcome = executor
        .block_on(runtime.run(
            &wf,
            &report,
            &mut nika_runtime::DeterministicStamper::new(),
            &mut sink,
        ))
        .expect("the run settles");
    assert!(outcome.ok, "the seat completed its turn");
    sink.path().expect("the journal was opened").to_path_buf()
}

/// The journal's `agent_tool_call_observed` frames: each row read back, and the count the
/// last one gives of the calls not recorded.
fn rows(journal: &str) -> (Vec<serde_json::Value>, Option<u64>) {
    let (mut rows, mut left_out) = (Vec::new(), None);
    for line in journal.lines() {
        let frame: serde_json::Value = serde_json::from_str(line).expect("a JSON frame");
        if frame["kind"] != "agent_tool_call_observed" {
            continue;
        }
        let fields = frame["fields"].as_array().expect("fields");
        let field = |key: &str| fields.iter().find(|f| f["key"] == key).map(|f| &f["value"]);
        match field("harness_tool_call").and_then(serde_json::Value::as_str) {
            Some(row) => rows.push(serde_json::from_str(row).expect("a JSON row")),
            None => {
                left_out =
                    field("harness_tool_calls_not_recorded").and_then(serde_json::Value::as_u64);
            }
        }
    }
    (rows, left_out)
}

/// Three reported calls: three masked rows in a journal whose chain walks clean.
#[test]
fn a_journal_with_reported_calls_verifies_and_holds_no_planted_value() {
    let dir = tempfile::tempdir().expect("journal room");
    let path = journal_of(3, dir.path());
    let journal = std::fs::read_to_string(&path).expect("readable journal");
    assert!(
        !journal.contains(PLANTED),
        "a title's planted value reached the journal"
    );
    let (rows, left_out) = rows(&journal);
    assert_eq!(rows.len(), 3);
    assert_eq!(left_out, None, "no call was left out");
    assert_eq!(rows[0]["title"], "git push https://bot:***@forge.example/0");
    assert_eq!(
        (rows[2]["tool_call_id"].as_str(), rows[2]["status"].as_str()),
        (Some("call-2"), Some("completed"))
    );
    let verdict = nika_cli::verbs::trace_verify::verify(&path.to_string_lossy());
    assert_eq!(verdict.code, 0, "the journal verifies: {}", verdict.text);
    assert!(verdict.text.contains("chain intact"), "{}", verdict.text);
}

/// 300 reported calls: 256 rows, one row counting the 44 left out, and the chain still walks.
#[test]
fn past_the_bound_the_journal_counts_the_rest_and_still_verifies() {
    let dir = tempfile::tempdir().expect("journal room");
    let path = journal_of(300, dir.path());
    let journal = std::fs::read_to_string(&path).expect("readable journal");
    assert!(
        !journal.contains(PLANTED),
        "a title's planted value reached the journal"
    );
    let (rows, left_out) = rows(&journal);
    assert_eq!((rows.len(), left_out), (256, Some(44)));
    assert_eq!(
        rows[255]["tool_call_id"], "call-255",
        "the first 256 calls are the ones kept"
    );
    let verdict = nika_cli::verbs::trace_verify::verify(&path.to_string_lossy());
    assert_eq!(verdict.code, 0, "the journal verifies: {}", verdict.text);
    assert!(verdict.text.contains("chain intact"), "{}", verdict.text);
}
