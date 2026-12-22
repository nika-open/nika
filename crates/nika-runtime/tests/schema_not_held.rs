// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]

//! An answer Anthropic could not hold to its schema (`stop_reason: schema_enforcement_failed`, on
//! models later than 5.5), through the real parse, check, run and wire: the task asks again
//! before an `on_error:` is ever consulted, and says what happened when it never gets one.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use nika_kernel::http::{HttpError, HttpPostDyn, HttpRequest, HttpResponse, HttpStreamResponse};
use nika_kernel::secret::Secret;
use nika_kernel_mock::{MockClock, MockShell, MockToolDefinitionProvider, MockToolExecutor};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, VecSink};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};

const MODEL: &str = "anthropic/claude-opus-5-6";
const NOT_HELD: &str = "schema_enforcement_failed";

/// Anthropic's Messages API, answering each request with the next text and stop reason.
struct Anthropic {
    answers: Mutex<VecDeque<(&'static str, &'static str)>>,
}

impl HttpPostDyn for Anthropic {
    async fn post(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        let next = self.answers.lock().expect("answers").pop_front();
        let (text, stop) = next.expect("no request past the last answer");
        let reply = json!({
            "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-opus-5-6",
            "content": [{"type": "text", "text": text}], "stop_reason": stop,
            "usage": {"input_tokens": 100, "output_tokens": 20}
        });
        Ok(HttpResponse::new(
            200,
            BTreeMap::new(),
            reply.to_string().into(),
            req.url.clone(),
        ))
    }
    async fn send_streaming(&self, _: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        panic!("the verbs dispatch buffered, never streamed");
    }
}

/// The run of one typed task of `verb`, its `on_error:` giving `{ total: 0 }`, that receives
/// `answers` in order; and how many of them it left.
async fn run(verb: &str, answers: &[(&'static str, &'static str)]) -> (RunOutcome, usize) {
    let source = format!(
        "nika: typed\nmodel: {MODEL}\ntasks:\n  sum:\n    {verb}:\n      prompt: \"Add the numbers.\"\n      schema:\n        type: object\n        properties: {{ total: {{ type: integer }} }}\n        required: [total]\n    on_error:\n      recover: {{ total: 0 }}\n"
    );
    let wf = nika_schema::parse(
        &source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{:?}", report.findings);
    let wire = Arc::new(Anthropic {
        answers: Mutex::new(answers.iter().copied().collect()),
    });
    let config = ProvidersConfig::new().with_key("anthropic", Secret::new("sk-ant-fixture"));
    let registry = Arc::new(ProviderRegistry::new(Arc::clone(&wire), config));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let claude = registry.resolve(MODEL).expect("resolves");
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, MODEL),
        AgentVerb::new(
            Arc::new(claude),
            invoke,
            Arc::new(MockToolDefinitionProvider::with_defs(Vec::new())),
            MODEL,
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
    let left = wire.answers.lock().expect("answers").len();
    (outcome, left)
}

/// The output of `outcome`'s task.
fn output(outcome: &RunOutcome) -> &Value {
    &outcome.records["sum"].output
}

#[tokio::test]
async fn a_typed_task_gives_the_answer_it_asked_again_not_its_recovery() {
    let again = [
        (r#"{"total": "4"#, NOT_HELD),
        (r#"{"total": 42}"#, "end_turn"),
    ];
    let (outcome, left) = run("infer", &again).await;
    assert_eq!((output(&outcome), left), (&json!({"total": 42}), 0));

    let prose = ("It adds up to 42.", "end_turn");
    let (outcome, left) = run("agent", &[prose, (r#"{"total": 1}"#, NOT_HELD), again[1]]).await;
    assert_eq!((output(&outcome), left), (&json!({"total": 42}), 0));
}

/// Past the re-asks the recovery is what the author wrote, for an interruption: the text such an
/// answer left is never the output, even when it matches.
#[tokio::test]
async fn a_typed_task_never_answered_recovers_from_the_interruption() {
    let unheld = (r#"{"total": 1}"#, NOT_HELD);
    let prose = ("It adds up to 42.", "end_turn");
    for (verb, answers) in [
        ("infer", [unheld, unheld, unheld, prose]),
        ("agent", [prose, unheld, unheld, prose]),
    ] {
        let (outcome, left) = run(verb, &answers).await;
        assert_eq!(
            (output(&outcome), left),
            (&json!({"total": 0}), 1),
            "{verb}: one call and two re-asks"
        );
        let told = (outcome.records["sum"].recovered_from.as_ref()).expect("what was recovered");
        assert_eq!(told.code, "NIKA-INFER-001", "{verb}");
        assert!(told.message.contains(NOT_HELD), "{verb}: {}", told.message);
    }
}
