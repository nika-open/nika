// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 10 §The state folder: in a workflow that names its state folder, an `infer:` runs through
//! a model provider's API. An `infer:` on an agent application's seat is refused with
//! `NIKA-AUTH-013` before the seat starts, while the same task in a workflow that names no state
//! folder goes on to the seat's own gate.
//!
//! The seat is `tape`, a name no adapter answers to: its own gate refuses it before any program
//! starts, so neither test reaches a real application on the machine that runs it.

use std::sync::Arc;

use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;

use super::*;

type Seated = Runtime<
    MockShell,
    MockToolExecutor,
    nika_providers::NoHttp,
    MockProvider,
    MockToolDefinitionProvider,
    MockClock,
>;

/// A runtime whose `infer:` tasks are served by the seat `tape`.
fn runtime() -> Seated {
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    )
    .with_harness_seat_id(Some("tape".into()))
}

/// Runs one `infer:` on the seat in a workflow holding `permits`, and returns the task's error.
async fn infer_on_the_seat(permits: &str) -> crate::record::TaskErrorRecord {
    let yaml = format!(
        "nika: keeper\nmodel: mock/echo\n{permits}tasks:\n  say:\n    infer: \
         {{ prompt: hi, max_tokens: 64 }}\n"
    );
    let wf = nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{:?}", report.findings);
    let mut sink = VecSink::new();
    let outcome = runtime()
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    assert!(!outcome.ok && outcome.paused.is_none());
    (outcome.records["say"].error.clone()).expect("the task fails")
}

const OWN_FOLDER: &str = "permits:\n  fs:\n    read: [\"./.nika/state/keeper/**\"]\n    write: \
                          [\"./.nika/state/keeper/**\"]\n";

#[tokio::test]
async fn an_infer_on_a_seat_is_refused_before_the_seat_when_the_workflow_names_its_state_folder() {
    let error = infer_on_the_seat(OWN_FOLDER).await;
    assert_eq!(error.code, "NIKA-AUTH-013", "{error:?}");
    assert!(error.message.contains("`tape`"), "{error:?}");
}

#[tokio::test]
async fn the_same_infer_reaches_the_seats_own_gate_when_the_workflow_names_no_state_folder() {
    let error = infer_on_the_seat("").await;
    assert_eq!(error.code, "NIKA-INFER-001", "{error:?}");
    assert!(
        error.message.contains("seat `tape`"),
        "the seat's own gate answers: {error:?}"
    );
}
