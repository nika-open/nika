// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The stop the runtime asks of a seat's turn at the task's `timeout:`, against a scripted
//! seat that asks it between two of its beats, as the runtime does between two polls of the
//! task: the seat request carries the stop; after it no ask is judged or granted, each is
//! journaled refused; no repair prompt is sent; the turn fails with its stop reason and its
//! text, `unanswered` when the agent gave none, and a stop during the repair turn keeps the
//! first turn's message.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use nika_error::traits::NikaErrorCode as _;
use nika_kernel::ai::harness::{
    DynAgentBackend, FollowUpReply, HarnessError, HarnessEvent, HarnessEventStream, HarnessOutcome,
    HarnessRequest, HarnessServing, HarnessStop, HarnessStopReason, PermissionDecision,
    PermissionReply,
};
use nika_kernel_mock::{MockProvider, MockToolDefinitionProvider, MockToolExecutor};

use super::*;
use crate::harness_path::HarnessSeat;

/// One beat of the scripted seat.
#[derive(Clone)]
enum Beat {
    /// A `think` ask, which the grants always cover; its answer is recorded.
    Ask,
    /// The runtime asks the stop (the seat's own copy of the request's stop).
    Stop,
    /// The turn ends with its lane open (a follow-up prompt on it is recorded).
    Ended(&'static str),
    /// The session's terminal beat, with the agent's stop reason if it gave one.
    Completed(&'static str, Option<HarnessStopReason>),
}

/// What the seat heard back: each ask's answer, and each follow-up prompt.
#[derive(Default)]
struct Heard {
    answers: Vec<&'static str>,
    prompts: Vec<String>,
}

struct Script {
    beats: Vec<Beat>,
    requests: Mutex<Vec<HarnessRequest>>,
    heard: Arc<Mutex<Heard>>,
}

struct Playback {
    beats: Vec<Beat>,
    stop: Option<HarnessStop>,
    /// The seat serves the turn from the stop's beat on, as a backend that honours it does.
    serving: Option<HarnessServing>,
    heard: Arc<Mutex<Heard>>,
}

/// An ask's reply lane that records how it was answered, a drop included.
fn recorded(heard: &Arc<Mutex<Heard>>) -> PermissionReply {
    struct Lane(Arc<Mutex<Heard>>, bool);
    impl Drop for Lane {
        fn drop(&mut self) {
            if !self.1 {
                self.0.lock().unwrap().answers.push("dropped");
            }
        }
    }
    let mut lane = Lane(Arc::clone(heard), false);
    PermissionReply::new(Box::new(move |decision| {
        lane.1 = true;
        let word = match decision {
            PermissionDecision::AllowOnce => "allow_once",
            _ => "deny",
        };
        lane.0.lock().unwrap().answers.push(word);
    }))
}

impl futures_core::Stream for Playback {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if this.beats.is_empty() {
                return Poll::Ready(None);
            }
            let event = match this.beats.remove(0) {
                Beat::Stop => {
                    let stop = this.stop.as_ref().expect("the request carries the stop");
                    this.serving = Some(stop.serve());
                    assert!(stop.request(), "this seat serves the turn");
                    continue;
                }
                Beat::Ask => HarnessEvent::PermissionAsked {
                    question: "think it over".to_owned(),
                    reply: recorded(&this.heard),
                    kind: Some("think".to_owned()),
                    locations: Vec::new(),
                    command: Vec::new(),
                    url: None,
                },
                Beat::Ended(text) => {
                    let heard = Arc::clone(&this.heard);
                    HarnessEvent::TurnEnded {
                        outcome: Box::new(HarnessOutcome::new(text)),
                        follow_up: FollowUpReply::new(Box::new(move |prompt| {
                            heard.lock().unwrap().prompts.push(prompt);
                        })),
                    }
                }
                Beat::Completed(text, stop) => {
                    let mut outcome = HarnessOutcome::new(text);
                    outcome.stop_reason = stop;
                    HarnessEvent::Completed {
                        outcome: Box::new(outcome),
                    }
                }
            };
            return Poll::Ready(Some(Ok(event)));
        }
    }
}

impl DynAgentBackend for Script {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<
        Box<dyn std::future::Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>,
    > {
        let playback = Playback {
            beats: self.beats.clone(),
            stop: request.stop.clone(),
            serving: None,
            heard: Arc::clone(&self.heard),
        };
        self.requests.lock().unwrap().push(request);
        Box::pin(async move { Ok(Box::pin(playback) as HarnessEventStream) })
    }
}

/// A recording observer.
#[derive(Default)]
struct Seen(Mutex<Vec<AgentEvent>>);

impl AgentObserver for Seen {
    fn on_event(&self, event: &AgentEvent) {
        AgentEvent::record_into(&mut self.0.lock().unwrap(), event);
    }
}

type Verb = AgentVerb<MockProvider, MockToolExecutor, MockToolDefinitionProvider>;

fn seated(beats: Vec<Beat>) -> (Verb, Arc<Script>) {
    let script = Arc::new(Script {
        beats,
        requests: Mutex::new(Vec::new()),
        heard: Arc::new(Mutex::new(Heard::default())),
    });
    let tools = Arc::new(MockToolExecutor::new());
    let verb = AgentVerb::new(
        Arc::new(MockProvider::new("mock")),
        Arc::new(nika_verb_invoke::InvokeVerb::new(tools)),
        Arc::new(MockToolDefinitionProvider::new()),
        "openai/gpt-6-luna",
    )
    .with_harness_seat(HarnessSeat::new(script.clone(), "/tmp"));
    (verb, script)
}

fn stoppable(prompt: &str, stop: &HarnessStop) -> AgentInput {
    let mut input = AgentInput::new(prompt);
    input.seat_stop = Some(stop.clone());
    input
}

fn typed(stop: &HarnessStop) -> AgentInput {
    let mut input = stoppable("research", stop);
    input.schema = Some(serde_json::json!({
        "type": "object", "required": ["title"],
        "properties": {"title": {"type": "string"}}
    }));
    input
}

/// Every decision journaled for an ask, in order.
fn decisions(seen: &Seen) -> Vec<(&'static str, &'static str)> {
    let log = seen.0.lock().unwrap();
    (log.iter())
        .filter_map(|event| match event {
            AgentEvent::PermissionJudged {
                plane, decision, ..
            } => Some((*plane, *decision)),
            _ => None,
        })
        .collect()
}

/// The stop travels on the request; an ask before it is judged and granted as always, one after
/// it is journaled refused and never granted; the turn fails with the agent's word and every
/// message it received.
#[tokio::test]
async fn a_stopped_turn_fails_with_its_text_and_grants_nothing_after_the_stop() {
    let stop = HarnessStop::new();
    let (verb, script) = seated(vec![
        Beat::Ask,
        Beat::Stop,
        Beat::Ask,
        Beat::Completed("so far", Some(HarnessStopReason::Cancelled)),
    ]);
    let seen = Seen::default();
    let err = (verb.run_observed(stoppable("work", &stop), &seen).await).expect_err("stopped");
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(
        VerbAgentError::details_of(&err),
        Some(serde_json::json!({"partial_output": "so far", "stop_reason": "cancelled"}))
    );
    assert_eq!(
        script.requests.lock().unwrap()[0].stop.as_ref(),
        Some(&stop),
        "the seat request carries the runtime's stop"
    );
    assert_eq!(
        script.heard.lock().unwrap().answers,
        ["allow_once", "dropped"]
    );
    assert_eq!(
        decisions(&seen),
        [("agent", "allow"), ("agent", "deny")],
        "the ask after the stop is journaled refused"
    );
}

/// A turn the agent did not end within the stop bound (no stop reason) reads `unanswered`.
#[tokio::test]
async fn an_unanswered_stop_reads_unanswered() {
    let stop = HarnessStop::new();
    let (verb, _) = seated(vec![Beat::Stop, Beat::Completed("half", None)]);
    let err = (verb.run(stoppable("work", &stop)).await).expect_err("stopped");
    assert_eq!(
        VerbAgentError::details_of(&err),
        Some(serde_json::json!({"partial_output": "half", "stop_reason": "unanswered"}))
    );
    assert!(
        err.to_string()
            .contains("did not end it within the stop bound"),
        "{err}"
    );
}

/// A stop before a repair sends none: the lane drops, the terminal beat is waited for, and the
/// first message is the failure's text, whatever the schema says of it.
#[tokio::test]
async fn a_stop_before_the_repair_sends_no_repair() {
    let stop = HarnessStop::new();
    let (verb, script) = seated(vec![
        Beat::Stop,
        Beat::Ended(r#"{"note": "first"}"#),
        Beat::Completed(r#"{"note": "first"}"#, Some(HarnessStopReason::EndTurn)),
    ]);
    let err = (verb.run(typed(&stop)).await).expect_err("stopped");
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(
        VerbAgentError::details_of(&err),
        Some(
            serde_json::json!({"partial_output": r#"{"note": "first"}"#, "stop_reason": "end_turn"})
        )
    );
    assert!(script.requests.lock().unwrap()[0].follow_up);
    assert_eq!(
        script.heard.lock().unwrap().prompts,
        Vec::<String>::new(),
        "no repair prompt"
    );
}

/// A stop during the repair turn fails `NIKA-INFER-002` with the FIRST turn's message, which
/// the stopped repair turn never replaces.
#[tokio::test]
async fn a_stop_during_the_repair_keeps_the_first_message() {
    let stop = HarnessStop::new();
    let (verb, script) = seated(vec![
        Beat::Ended(r#"{"note": "first"}"#),
        Beat::Stop,
        Beat::Completed(r#"{"tit"#, Some(HarnessStopReason::Cancelled)),
    ]);
    let err = (verb.run(typed(&stop)).await).expect_err("stopped");
    assert_eq!(err.spec_code(), "NIKA-INFER-002");
    let details = VerbAgentError::details_of(&err).expect("details");
    assert_eq!(details["partial_output"], r#"{"note": "first"}"#);
    assert_eq!(
        script.heard.lock().unwrap().prompts.len(),
        1,
        "one repair sent"
    );
    assert!(err.to_string().contains("the repair turn failed"), "{err}");
}

/// Without a stop asked, a carried stop changes nothing: the turn completes as before.
#[tokio::test]
async fn a_stop_never_asked_changes_nothing() {
    let stop = HarnessStop::new();
    let (verb, _) = seated(vec![Beat::Completed(
        "done",
        Some(HarnessStopReason::EndTurn),
    )]);
    let out = (verb.run(stoppable("work", &stop)).await).expect("completes");
    assert_eq!(out.output, AgentValue::Text("done".to_owned()));
}
