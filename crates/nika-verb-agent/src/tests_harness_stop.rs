// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The stop the runtime asks of a seat's turn at the task's `timeout:`, against a scripted
//! seat that asks it between two of its beats, as the runtime does between two polls of the
//! task: the seat request carries the stop; after it no ask is judged or granted, each is
//! journaled refused; no repair prompt is sent; the turn fails with its stop reason and its
//! text, `unanswered` when the agent gave none, and a stop during the repair turn keeps the
//! first turn's message. An answer settled at its turn's end is read on to the terminal beat
//! (the session closes first), an ask during the close is never granted, an attempt under an
//! asked stop opens no session, and a repair the stop kept the backend from writing does not
//! count the first turn twice.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use nika_error::traits::NikaErrorCode as _;
use nika_kernel::ai::harness::{
    AdapterReport, DynAgentBackend, FollowUpReply, HarnessError, HarnessEvent, HarnessEventStream,
    HarnessOutcome, HarnessRequest, HarnessServing, HarnessStop, HarnessStopReason,
    PermissionDecision, PermissionReply, TokenUsage,
};
use nika_kernel_mock::{MockProvider, MockToolDefinitionProvider, MockToolExecutor};
use nika_types::access::{AccessFallback, AccessProtocol, AccessRequirement};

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
    /// The turn ends with its lane open, the agent having refused to go on.
    Refuses(&'static str),
    /// The session's terminal beat, with the agent's stop reason if it gave one.
    Completed(&'static str, Option<HarnessStopReason>),
    /// The turn ends with its lane open, on this whole outcome.
    EndedOn(Box<HarnessOutcome>),
    /// The session's terminal beat, on this whole outcome.
    CompletedOn(Box<HarnessOutcome>),
    /// The backend starts closing the session.
    Closing,
    /// The backend refused a permission itself (a pre-prompt or a close-time ask).
    Refused,
    /// The session fails.
    Fails,
    /// The backend refuses to write the first prompt, its stop asked (the ACP client's words).
    RefusesToPrompt,
}

/// What the seat heard back: each ask's answer, each follow-up prompt, and how many beats the
/// task read.
#[derive(Default)]
struct Heard {
    answers: Vec<&'static str>,
    prompts: Vec<String>,
    read: usize,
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

/// A turn that ended on `outcome` with its lane open: a follow-up prompt on it is recorded.
fn ended(outcome: Box<HarnessOutcome>, heard: &Arc<Mutex<Heard>>) -> HarnessEvent {
    let heard = Arc::clone(heard);
    HarnessEvent::TurnEnded {
        outcome,
        follow_up: FollowUpReply::new(Box::new(move |prompt| {
            heard.lock().unwrap().prompts.push(prompt);
        })),
    }
}

impl futures_core::Stream for Playback {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if this.beats.is_empty() {
                return Poll::Ready(None);
            }
            let beat = this.beats.remove(0);
            this.heard.lock().unwrap().read += 1;
            let event = match beat {
                Beat::Stop => {
                    let stop = this.stop.as_ref().expect("the request carries the stop");
                    this.serving = Some(stop.serve());
                    assert!(stop.request(), "this seat serves the turn");
                    continue;
                }
                Beat::Closing => HarnessEvent::SessionClosing,
                Beat::Refused => HarnessEvent::ClientCallRefused {
                    method: "session/request_permission".to_owned(),
                },
                Beat::Fails => {
                    let reason = "the pipe closed".to_owned();
                    return Poll::Ready(Some(Err(HarnessError::Session { reason })));
                }
                Beat::RefusesToPrompt => {
                    let reason = "the stop was asked before the session's first prompt was \
                                  written: no prompt was sent and no turn ran"
                        .to_owned();
                    return Poll::Ready(Some(Err(HarnessError::Refused { reason })));
                }
                Beat::Ask => HarnessEvent::PermissionAsked {
                    question: "think it over".to_owned(),
                    reply: recorded(&this.heard),
                    kind: Some("think".to_owned()),
                    locations: Vec::new(),
                    command: Vec::new(),
                    url: None,
                    search: None,
                    command_prose: None,
                },
                Beat::Ended(text) => ended(HarnessOutcome::new(text).into(), &this.heard),
                Beat::Refuses(text) => {
                    let mut outcome = HarnessOutcome::new(text);
                    outcome.stop_reason = Some(HarnessStopReason::Refusal);
                    ended(outcome.into(), &this.heard)
                }
                Beat::EndedOn(outcome) => ended(outcome, &this.heard),
                Beat::CompletedOn(outcome) => HarnessEvent::Completed { outcome },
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

/// Why each refusal journaled for an ask was refused, in order.
fn refusals(seen: &Seen) -> Vec<String> {
    let log = seen.0.lock().unwrap();
    (log.iter())
        .filter_map(|event| match event {
            AgentEvent::PermissionJudged { decision, why, .. } if *decision == "deny" => {
                Some(why.clone())
            }
            _ => None,
        })
        .collect()
}

/// The words of a turn that ended (`end_turn`) once its stop was asked: during the turn, or
/// while its session closed.
const ENDED_AFTER_THE_STOP: &str = "agent harness ended its turn (stop reason `end_turn`), and \
                                    its stop was asked before its session completed, so the \
                                    task returns no value; recover the text received through \
                                    on_error:";

/// Why an ask handed over after the turn is refused: the verb drops its reply, on any backend.
const DROPPED_AFTER_THE_TURN: &str = "a permission asked after the turn ended is refused, its \
                                      reply dropped: nothing is granted once the task's turn is \
                                      over";

/// Why a permission the backend refused itself after the turn is journaled refused.
const REFUSED_AFTER_THE_TURN: &str = "a permission asked after the turn ended was refused by \
                                      the backend itself: nothing is granted once the task's \
                                      turn is over";

/// A first answer that meets the schema at once.
const SETTLED: &str = r#"{"title": "first"}"#;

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
    assert_eq!(
        refusals(&seen),
        [
            "a permission asked after the seat's stop was asked is refused, its reply dropped (the \
          ACP client answers it `cancelled`): nothing is granted once the stop is asked"
        ]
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
    assert_eq!(
        err.to_string(),
        "agent harness did not answer its stop (stop reason `unanswered`): the stop was asked \
         before its session completed and the agent did not end the turn within the stop bound, \
         so the task returns no value; recover the text received through on_error:"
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

/// A first answer that meets the schema is settled at its turn's end, but read on to the
/// terminal beat: the backend closes the session before the stream is dropped. An ask during
/// the close is never judged or granted (its lane drops) and, like a permission the backend
/// refused itself, is journaled as one that came after the turn. The value is the first answer.
#[tokio::test]
async fn a_settled_answer_is_returned_after_the_session_completes() {
    let stop = HarnessStop::new();
    let beats = vec![
        Beat::Ended(SETTLED),
        Beat::Closing,
        Beat::Ask,
        Beat::Refused,
        Beat::Completed(SETTLED, Some(HarnessStopReason::EndTurn)),
    ];
    let count = beats.len();
    let (verb, script) = seated(beats);
    let seen = Seen::default();
    let out = (verb.run_observed(typed(&stop), &seen).await).expect("the answer is settled");
    assert_eq!(
        out.output,
        AgentValue::Structured(serde_json::json!({"title": "first"}))
    );
    let heard = script.heard.lock().unwrap();
    assert_eq!(heard.read, count, "every beat to the terminal one was read");
    assert_eq!(
        heard.answers,
        ["dropped"],
        "the close-time ask is never granted"
    );
    assert_eq!(heard.prompts, Vec::<String>::new(), "no repair prompt");
    assert_eq!(
        refusals(&seen),
        [DROPPED_AFTER_THE_TURN, REFUSED_AFTER_THE_TURN]
    );
}

/// A failed or a cut stream after the answer was settled is the close's, never the task's: the
/// task returns its first answer.
#[tokio::test]
async fn a_close_that_fails_still_returns_the_settled_answer() {
    for tail in [vec![Beat::Fails], vec![]] {
        let stop = HarnessStop::new();
        let mut beats = vec![Beat::Ended(SETTLED), Beat::Closing];
        beats.extend(tail);
        let (verb, _) = seated(beats);
        let out = (verb.run(typed(&stop)).await).expect("the answer is settled");
        assert_eq!(
            out.output,
            AgentValue::Structured(serde_json::json!({"title": "first"}))
        );
    }
}

/// A stop asked while the settled answer's session closes still holds: the task returns no
/// value, and fails with the turn's word and its whole text.
#[tokio::test]
async fn a_stop_while_the_session_closes_returns_no_value() {
    let stop = HarnessStop::new();
    let (verb, script) = seated(vec![
        Beat::Ended(SETTLED),
        Beat::Closing,
        Beat::Stop,
        Beat::Completed(SETTLED, Some(HarnessStopReason::EndTurn)),
    ]);
    let err = (verb.run(typed(&stop)).await).expect_err("stopped");
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(
        VerbAgentError::details_of(&err),
        Some(serde_json::json!({"partial_output": SETTLED, "stop_reason": "end_turn"}))
    );
    assert_eq!(err.to_string(), ENDED_AFTER_THE_STOP);
    assert_eq!(script.heard.lock().unwrap().prompts, Vec::<String>::new());
}

/// An agent that answers a stop asked during its turn with `end_turn` fails in the same words:
/// the turn ended, and the task returns no value.
#[tokio::test]
async fn a_stop_the_agent_answered_with_end_turn_returns_no_value() {
    let stop = HarnessStop::new();
    let (verb, _) = seated(vec![
        Beat::Stop,
        Beat::Completed("so far", Some(HarnessStopReason::EndTurn)),
    ]);
    let err = (verb.run(stoppable("work", &stop)).await).expect_err("stopped");
    assert_eq!(
        VerbAgentError::details_of(&err),
        Some(serde_json::json!({"partial_output": "so far", "stop_reason": "end_turn"}))
    );
    assert_eq!(err.to_string(), ENDED_AFTER_THE_STOP);
}

/// On a task without `schema:`, an ask the backend hands over once the session closes is never
/// judged against the grants, even one they cover: its lane drops and it is journaled as asked
/// after the turn.
#[tokio::test]
async fn an_ask_during_the_close_is_never_granted() {
    let stop = HarnessStop::new();
    let (verb, script) = seated(vec![
        Beat::Ask,
        Beat::Closing,
        Beat::Ask,
        Beat::Completed("done", Some(HarnessStopReason::EndTurn)),
    ]);
    let seen = Seen::default();
    let out = (verb.run_observed(stoppable("work", &stop), &seen).await).expect("completes");
    assert_eq!(out.output, AgentValue::Text("done".to_owned()));
    assert_eq!(
        script.heard.lock().unwrap().answers,
        ["allow_once", "dropped"],
        "the ask before the close is granted, the one during it is not"
    );
    assert_eq!(decisions(&seen), [("agent", "allow"), ("agent", "deny")]);
    assert_eq!(refusals(&seen), [DROPPED_AFTER_THE_TURN]);
}

/// A turn's outcome with the counts its adapter reported.
fn counted(text: &str, stop: HarnessStopReason, input: u64, output: u64) -> Box<HarnessOutcome> {
    let mut outcome = HarnessOutcome::new(text).with_usage(TokenUsage::new(input, output));
    outcome.stop_reason = Some(stop);
    outcome.usage_source = Some(AdapterReport::PromptResult);
    Box::new(outcome)
}

/// The counts each failed-turn report carries, in order.
fn failed_counts(seen: &Seen) -> Vec<Option<(u64, u64)>> {
    let log = seen.0.lock().unwrap();
    (log.iter())
        .filter_map(|event| match event {
            AgentEvent::HarnessTurnFailed { usage, .. } => {
                Some((usage.as_ref()).map(|usage| (usage.input_tokens, usage.output_tokens)))
            }
            _ => None,
        })
        .collect()
}

/// A repair the verb sent that the backend never wrote (it saw the stop first) hands the first
/// turn back as the terminal beat: the task counts that one turn once. A repair that did go out
/// and came back stopped counts both turns.
#[tokio::test]
async fn a_repair_the_stop_kept_from_the_wire_counts_the_first_turn_once() {
    let missed = || counted(r#"{"note": "first"}"#, HarnessStopReason::EndTurn, 1000, 40);
    let second = counted(r#"{"tit"#, HarnessStopReason::Cancelled, 1300, 7);
    for (n, (terminal, counts)) in [(missed(), (1000, 40)), (second, (2300, 47))]
        .into_iter()
        .enumerate()
    {
        let stop = HarnessStop::new();
        let (verb, script) = seated(vec![
            Beat::EndedOn(missed()),
            Beat::Stop,
            Beat::CompletedOn(terminal),
        ]);
        let seen = Seen::default();
        let err = (verb.run_observed(typed(&stop), &seen).await).expect_err("stopped");
        assert_eq!(err.spec_code(), "NIKA-INFER-002", "case {n}");
        let details = VerbAgentError::details_of(&err).expect("details");
        assert_eq!(
            details["partial_output"], r#"{"note": "first"}"#,
            "case {n}"
        );
        assert_eq!(script.heard.lock().unwrap().prompts.len(), 1, "case {n}");
        assert_eq!(failed_counts(&seen), [Some(counts)], "case {n}");
    }
}

/// On a task without `schema:` the backend closes the session before its terminal beat: a
/// permission it refused itself during the close reads as one asked after the turn, and one
/// before the closing beat as one asked before the prompt.
#[tokio::test]
async fn a_refusal_during_the_close_reads_after_the_turn() {
    let stop = HarnessStop::new();
    let (verb, _) = seated(vec![
        Beat::Refused,
        Beat::Closing,
        Beat::Refused,
        Beat::Completed("done", Some(HarnessStopReason::EndTurn)),
    ]);
    let seen = Seen::default();
    let out = (verb.run_observed(stoppable("work", &stop), &seen).await).expect("completes");
    assert_eq!(out.output, AgentValue::Text("done".to_owned()));
    let refusals = refusals(&seen);
    assert_eq!(refusals.len(), 2, "{refusals:?}");
    assert!(
        refusals[0].contains("asked before the prompt"),
        "{}",
        refusals[0]
    );
    assert_eq!(refusals[1], REFUSED_AFTER_THE_TURN);
}

/// An attempt that starts once the stop was asked opens no session: nothing reaches the seat,
/// and the task fails at once with no text and no stop reason, which no retry reruns.
#[tokio::test]
async fn an_asked_stop_opens_no_session() {
    let stop = HarnessStop::new();
    let _ = stop.request();
    let (verb, script) = seated(vec![Beat::Completed("done", None)]);
    let err = (verb.run(stoppable("work", &stop)).await).expect_err("stopped");
    assert!(
        matches!(err, VerbAgentError::HarnessStoppedBeforeTurn { .. }),
        "{err:?}"
    );
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(
        VerbAgentError::details_of(&err),
        None,
        "no text, no stop reason"
    );
    assert!(!err.is_transient(), "a retry does not rerun it");
    assert_eq!(
        err.to_string(),
        "the seat's stop was asked before the seat answered anything: no turn came back"
    );
    assert!(
        script.requests.lock().unwrap().is_empty(),
        "no backend call"
    );
    assert_eq!(script.heard.lock().unwrap().read, 0);
}

/// A failure settled at the turn's end is read on to the terminal beat too, so the session
/// closes before its stream is dropped; an ask during the close is refused after the turn, and
/// the failure is the turn's own.
#[tokio::test]
async fn a_failure_settled_at_the_turn_end_waits_for_the_session_to_complete() {
    let stop = HarnessStop::new();
    let beats = vec![
        Beat::Refuses("no"),
        Beat::Closing,
        Beat::Ask,
        Beat::Completed("no", Some(HarnessStopReason::Refusal)),
    ];
    let count = beats.len();
    let (verb, script) = seated(beats);
    let seen = Seen::default();
    let err = (verb.run_observed(typed(&stop), &seen).await).expect_err("refused");
    assert_eq!(
        VerbAgentError::details_of(&err),
        Some(serde_json::json!({"partial_output": "no", "stop_reason": "refusal"}))
    );
    let heard = script.heard.lock().unwrap();
    assert_eq!(heard.read, count, "every beat to the terminal one was read");
    assert_eq!(heard.answers, ["dropped"]);
    assert_eq!(
        heard.prompts,
        Vec::<String>::new(),
        "no repair after a refusal"
    );
    assert_eq!(refusals(&seen), [DROPPED_AFTER_THE_TURN]);
}

/// A session that fails under the asked stop before any prompt of it showed itself (the ACP
/// client refuses to write its first prompt once the stop is asked) ran no turn: the attempt
/// fails stopped before its turn, on a typed task or not, whatever the backend said, and
/// reports no call. A failure after a prompted beat stays the session's own.
#[tokio::test]
async fn a_failure_before_any_prompt_under_the_stop_is_stopped_before_the_turn() {
    for typed_task in [false, true] {
        for failure in [Beat::RefusesToPrompt, Beat::Fails] {
            let stop = HarnessStop::new();
            let mut input = stoppable("work", &stop);
            if typed_task {
                input.requirement = Some(
                    AccessRequirement::new()
                        .with_via(Some("claude-code".into()))
                        .with_protocol(Some(AccessProtocol::Acp))
                        .with_fallback(Some(AccessFallback::None)),
                );
            }
            let (verb, _) = seated(vec![Beat::Stop, Beat::Closing, failure]);
            let seen = Seen::default();
            let err = (verb.run_observed(input, &seen).await).expect_err("stopped");
            assert!(
                matches!(err, VerbAgentError::HarnessStoppedBeforeTurn { .. }),
                "typed {typed_task}: {err:?}"
            );
            assert_eq!(err.spec_code(), "NIKA-INFER-001");
            assert_eq!(VerbAgentError::details_of(&err), None);
            assert_eq!(failed_counts(&seen), Vec::new(), "no call is reported");
        }
    }
    let stop = HarnessStop::new();
    let (verb, _) = seated(vec![Beat::Ask, Beat::Stop, Beat::Fails]);
    let seen = Seen::default();
    let err = (verb.run_observed(stoppable("work", &stop), &seen).await).expect_err("fails");
    assert!(
        !matches!(err, VerbAgentError::HarnessStoppedBeforeTurn { .. }),
        "{err:?}"
    );
    assert_eq!(
        failed_counts(&seen),
        [None],
        "the prompted turn is one call"
    );
}
