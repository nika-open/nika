// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

//! An answer to an agent's ask has no time limit, so the claim that says it was used is kept as
//! long as its paused run may be resumed: the retention never removes it, whatever its age. The
//! seat is a scripted beat stream: no host program, no adapter.

use std::collections::{BTreeMap, VecDeque};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime};

use nika_kernel::ai::harness::{
    DynAgentBackend, HarnessError, HarnessEscalation, HarnessEvent, HarnessEventStream,
    HarnessOutcome, HarnessRequest, PermissionReply,
};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};

/// The beats a seat sends, in order.
struct Beats(VecDeque<HarnessEvent>);

impl futures_core::Stream for Beats {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.get_mut().0.pop_front().map(Ok))
    }
}

/// A seat that asks for one MCP call, counts the calls a person let through, then ends its turn.
#[derive(Default)]
struct Seat {
    granted: Arc<Mutex<usize>>,
}

impl DynAgentBackend for Seat {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let granted = Arc::clone(&self.granted);
        let beats = VecDeque::from([
            HarnessEvent::SessionConfined {
                mode: Some("read-only".to_owned()),
                selected: true,
                unasked: "reads files in the project".to_owned(),
            },
            HarnessEvent::EscalationAsked {
                question: "no tool named · execute".to_owned(),
                reply: PermissionReply::new(Box::new(move |_| *granted.lock().unwrap() += 1)),
                kind: Some("execute".to_owned()),
                command: Vec::new(),
                command_prose: None,
                url: None,
                locations: Vec::new(),
                escalation: HarnessEscalation::new().with_mcp("server `docs`, tool `search`"),
            },
            HarnessEvent::Completed {
                outcome: Box::new(HarnessOutcome::new("done")),
            },
        ]);
        Box::pin(async move { Ok(Box::pin(Beats(beats)) as HarnessEventStream) })
    }
}

/// One leg of a run whose agent asks for a call: the first one, or the resume of the journal
/// `paused`, answered yes, its claims kept under `home`. How many calls were let through, and
/// the leg's journal.
fn leg(
    paused: Option<(&[nika_event::Event], &std::path::Path)>,
) -> (usize, Vec<nika_event::Event>) {
    let yaml = "nika: asked\nmodel: mock/echo\npermits: {}\n\
                tasks:\n  draw:\n    agent:\n      prompt: \"write the report\"\n";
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
    let seat = Seat::default();
    let granted = Arc::clone(&seat.granted);
    let mut runtime = nika_runtime::Runtime::new(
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
    .with_prompt_pause(true)
    .with_harness_backend(Arc::new(seat), "claude-code".into())
    .expect("seated");
    if let Some((journal, home)) = paused {
        let ticket = nika_dap::resume::fold_plan(journal)
            .paused
            .expect("a ticket");
        let ticket = ticket.with_durable_claim_root(home).expect("a claim store");
        runtime = runtime
            .with_paused_approval(Some(ticket))
            .with_prompt_answers(BTreeMap::from([("draw".to_owned(), true.into())]));
    }
    let mut sink = nika_runtime::VecSink::new();
    let executor = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("executor");
    executor
        .block_on(runtime.run(
            &wf,
            &report,
            &mut nika_runtime::DeterministicStamper::new(),
            &mut sink,
        ))
        .expect("the run settles");
    let granted = *granted.lock().unwrap();
    (granted, sink.into_events())
}

/// A paused run answered, then answered again years of retention passes later: the call goes out
/// once. The claim is still there after a pass whose clock is far past the traces' window, under
/// the default window and under one that keeps no trace at all.
#[test]
fn an_answer_to_an_agent_is_still_used_once_after_the_retention_passed() {
    for days in [30, 0] {
        let home = tempfile::tempdir().expect("a home");
        let (granted, journal) = leg(None);
        assert_eq!(granted, 0, "nobody was asked yet");
        let resume = || leg(Some((&journal, home.path()))).0;
        assert_eq!(resume(), 1, "the yes lets one call through");
        assert_eq!(resume(), 0, "a second resume lets none through");

        let mut cfg = nika_dap::retention::RetentionConfig::default();
        cfg.max_age = Duration::from_secs(days * 24 * 3_600);
        let later = SystemTime::now() + Duration::from_secs(5 * 365 * 24 * 3_600);
        let removed = nika_dap::retention::prune_claims(home.path(), &cfg, later);
        assert_eq!(removed, None, "a window of {days} days");
        assert_eq!(
            resume(),
            0,
            "the answer was used, whenever it is given again"
        );
    }
}
