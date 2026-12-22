// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat task that fails after a prompt went out reports what its adapter reported of its
//! prompts (`AgentEvent::HarnessTurnFailed`), once, before the failure: a stopped turn, a turn
//! the client failed with or without counts, a prompted turn that reported nothing, both
//! prompts of a repair, a repair refused by the token budget, a turn paused at the permission
//! gate. A task refused before any prompt, and a task that succeeds, report none. The failures
//! themselves are unchanged.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use nika_error::traits::NikaErrorCode as _;
use nika_kernel::ai::harness::{
    AdapterReport, DynAgentBackend, FollowUpReply, HarnessContext, HarnessError, HarnessEvent,
    HarnessEventStream, HarnessImage, HarnessOutcome, HarnessRequest, HarnessStopReason,
    ModelProvenance, PermissionReply,
};
use nika_kernel_mock::{MockProvider, MockToolDefinitionProvider, MockToolExecutor};
use nika_types::TokenUsage;
use nika_types::access::{AccessFallback, AccessProtocol, AccessRequirement};
use serde_json::json;

use super::*;
use crate::harness_path::HarnessSeat;

/// One beat the scripted seat plays.
#[derive(Clone)]
enum Beat {
    /// An answer chunk: a beat only a prompted turn sends.
    Chunk,
    /// An ask to run a command no grant covers: a beat only a prompted turn sends.
    Ask,
    /// An image operation starting: a beat only a prompted turn sends.
    ImageActivity,
    /// An image reported without its bytes: a beat only a prompted turn sends.
    Image,
    /// The client's record of a turn that failed after its prompt.
    Failed(HarnessOutcome),
    /// A turn that ended with its session open; the next beats play once a prompt is sent.
    Open(HarnessOutcome),
    /// The terminal turn.
    Closed(HarnessOutcome),
    /// The stream's error: the client refused the turn, in these words.
    Refused(&'static str),
    /// The stream's error: the adapter reported the turn as failed at a limit, with no retry
    /// offered, in these words.
    Limit(&'static str),
    /// The stream's error: the session died, in these words.
    Died(&'static str),
    /// The stream's error: the app's sign-in is gone, so the harness is unavailable.
    SignedOut,
}

struct Seat(Vec<Beat>);

struct Playback {
    beats: VecDeque<Beat>,
    lane: Option<Arc<Mutex<Option<String>>>>,
}

impl futures_core::Stream for Playback {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if let Some(lane) = this.lane.take()
            && lane.lock().unwrap().take().is_none()
        {
            return Poll::Ready(None);
        }
        let Some(beat) = this.beats.pop_front() else {
            return Poll::Ready(None);
        };
        Poll::Ready(Some(match beat {
            Beat::Chunk => Ok(HarnessEvent::MessageChunk {
                text: "working".to_owned(),
            }),
            // The one ask the grants cannot settle (one of the harness's own MCP tool calls):
            // it pauses.
            Beat::Ask => Ok(HarnessEvent::EscalationAsked {
                question: "no tool named · execute".to_owned(),
                reply: PermissionReply::new(Box::new(|_| {})),
                kind: Some("execute".to_owned()),
                command: Vec::new(),
                command_prose: None,
                url: None,
                locations: Vec::new(),
                escalation: nika_kernel::ai::harness::HarnessEscalation::new()
                    .with_mcp("server `docs`, tool `search`"),
            }),
            Beat::ImageActivity => Ok(HarnessEvent::ImageActivityObserved {
                tool_call_id: "img-1".to_owned(),
            }),
            Beat::Image => Ok(HarnessEvent::ImageObserved {
                image: Box::new(HarnessImage::new("img-1")),
            }),
            Beat::Failed(outcome) => Ok(HarnessEvent::TurnFailed {
                outcome: Box::new(outcome),
            }),
            Beat::Closed(outcome) => Ok(HarnessEvent::Completed {
                outcome: Box::new(outcome),
            }),
            Beat::Refused(reason) => Err(HarnessError::Refused {
                reason: reason.to_owned(),
            }),
            Beat::Limit(reason) => Err(HarnessError::TurnFailed {
                category: nika_kernel::ai::harness::TurnFailureCategory::Limit,
                retry_offered: false,
                reason: reason.to_owned(),
                quota: None,
            }),
            Beat::Died(reason) => Err(HarnessError::Session {
                reason: reason.to_owned(),
            }),
            Beat::SignedOut => Err(HarnessError::Unavailable {
                reason: SIGNED_OUT.to_owned(),
            }),
            Beat::Open(outcome) => {
                let slot = Arc::new(Mutex::new(None));
                let sent = Arc::clone(&slot);
                this.lane = Some(slot);
                let follow_up = FollowUpReply::new(Box::new(move |prompt| {
                    *sent.lock().unwrap() = Some(prompt);
                }));
                Ok(HarnessEvent::TurnEnded {
                    outcome: Box::new(outcome),
                    follow_up,
                })
            }
        }))
    }
}

impl DynAgentBackend for Seat {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<
        Box<dyn std::future::Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>,
    > {
        let playback = Playback {
            beats: self.0.clone().into(),
            lane: None,
        };
        Box::pin(async move { Ok(Box::pin(playback) as HarnessEventStream) })
    }
}

#[derive(Default)]
struct Recording(Mutex<Vec<AgentEvent>>);

impl AgentObserver for Recording {
    fn on_event(&self, event: &AgentEvent) {
        self.0.lock().unwrap().push(event.clone());
    }
}

impl Recording {
    /// The failed-turn reports, in order.
    fn reports(&self) -> Vec<AgentEvent> {
        (self.0.lock().unwrap().iter())
            .filter(|event| matches!(event, AgentEvent::HarnessTurnFailed { .. }))
            .cloned()
            .collect()
    }
}

/// The task's failure and every failed-turn report, on a seat that plays `beats`.
async fn failed(input: AgentInput, beats: Vec<Beat>) -> (VerbAgentError, Vec<AgentEvent>) {
    let verb = AgentVerb::new(
        Arc::new(MockProvider::new("mock")),
        Arc::new(nika_verb_invoke::InvokeVerb::new(Arc::new(
            MockToolExecutor::new(),
        ))),
        Arc::new(MockToolDefinitionProvider::new()),
        "openai/gpt-6-luna",
    )
    .with_harness_seat(
        HarnessSeat::new(Arc::new(Seat(beats)) as Arc<dyn DynAgentBackend>, "/tmp")
            .applying_max_turns(true),
    );
    let recording = Recording::default();
    let err = verb
        .run_observed(input, &recording)
        .await
        .expect_err("the task fails");
    (err, recording.reports())
}

/// ACP counts as the client reads them (`inputTokens` plus the cache, in `input_tokens`).
fn counts(input: u64, output: u64, read: u64, write: u64) -> TokenUsage {
    let mut usage = TokenUsage::new(input + read + write, output);
    usage.cache_read_tokens = Some(read);
    usage.cache_write_tokens = Some(write);
    usage.total_tokens = Some(input + output + read + write);
    usage
}

const ATTESTED: &str = "claude-opus-4-5-20251101";

/// A turn's outcome: its text, its stop reason when it named one, its counts when reported,
/// and the model the adapter reported.
fn turn(text: &str, stop: Option<&str>, usage: Option<TokenUsage>) -> HarnessOutcome {
    let mut outcome = HarnessOutcome::new(text);
    if let Some(stop) = stop {
        outcome = outcome.with_stop_reason(HarnessStopReason::parse(stop));
    }
    outcome.usage_source = usage.as_ref().map(|_| AdapterReport::PromptResult);
    outcome.usage = usage;
    outcome.context = Some(HarnessContext::new(1300, 200_000));
    outcome.observed_model = Some(ATTESTED.to_owned());
    outcome.observed_model_source = Some(ModelProvenance::AdapterUsageUpdate);
    outcome
}

/// The report the task's failure carries.
fn report(usage: Option<TokenUsage>, stop: Option<&str>, notices: u32) -> AgentEvent {
    let mut seat = SeatReport::new();
    seat.stop_reason = stop.map(str::to_owned);
    seat.usage_source = usage.as_ref().map(|_| "adapter_prompt_result");
    seat.context = Some(HarnessContext::new(1300, 200_000));
    seat.notices = notices;
    AgentEvent::HarnessTurnFailed {
        usage,
        seat: Box::new(seat),
        model_reported: Some(ATTESTED.to_owned()),
        model_reported_source: Some(ModelProvenance::AdapterUsageUpdate),
    }
}

fn declared() -> AccessRequirement {
    AccessRequirement::new()
        .with_via(Some("claude-code".into()))
        .with_protocol(Some(AccessProtocol::Acp))
        .with_fallback(Some(AccessFallback::None))
}

/// The ACP client's words for a lost sign-in.
const SIGNED_OUT: &str = "the app refused this account: its sign-in has expired or was revoked, or its plan or client is not served";

/// The client's words for a turn claude-agent-acp failed at its turn limit.
const LIMIT: &str = "the harness reported a limit it reached and does not say which (turns, \
     budget, context or retries); its report: \"Reached maximum number of turns (1)\"";

/// A turn stopped at its limit, with counts: the report keeps them, their source, the stop, the
/// context and the model, beside the failure as it was.
#[tokio::test]
async fn a_stopped_turn_reports_its_counts_and_model() {
    let stopped = turn(
        "half",
        Some("max_turn_requests"),
        Some(counts(200, 80, 1000, 0)),
    );
    let (err, reports) = failed(AgentInput::new("audit"), vec![Beat::Closed(stopped)]).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(
        reports,
        [report(
            Some(counts(200, 80, 1000, 0)),
            Some("max_turn_requests"),
            0
        )]
    );
}

/// The turn the client failed under a declared access, after its record with the counts sent
/// beside the failure: the report keeps them; the failure is the limit the adapter reported,
/// under the code a workflow names and its diagnostic number.
#[tokio::test]
async fn a_turn_the_client_failed_reports_the_counts_sent_with_it() {
    let mut input = AgentInput::new("audit");
    input.requirement = Some(declared());
    let mut left = turn(
        "{\"partial\": true}",
        None,
        Some(counts(336, 150, 2000, 64)),
    );
    left.notices = 2;
    let beats = vec![Beat::Chunk, Beat::Failed(left), Beat::Limit(LIMIT)];
    let (err, reports) = failed(input, beats).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(err.nika_code().to_string(), "NIKA-1805");
    assert!(!err.to_string().contains("refused"), "{err}");
    assert!(
        err.to_string()
            .contains("Reached maximum number of turns (1)")
    );
    assert_eq!(reports, [report(Some(counts(336, 150, 2000, 64)), None, 2)]);
}

/// A prompted turn that failed without any record of itself: one call of unknown counts, a
/// declared ceiling unjudged, no model.
#[tokio::test]
async fn a_prompted_turn_without_a_record_is_one_call_of_unknown_counts() {
    let mut input = AgentInput::new("audit");
    input.max_tokens_total = Some(500);
    let dead = Beat::Died("transport: the agent closed its output");
    let (err, reports) = failed(input, vec![Beat::Chunk, dead]).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    let mut seat = SeatReport::new();
    seat.token_ceiling = Some(SeatReport::CEILING_UNJUDGED);
    assert_eq!(
        reports,
        [AgentEvent::HarnessTurnFailed {
            usage: None,
            seat: Box::new(seat),
            model_reported: None,
            model_reported_source: None,
        }]
    );
}

/// A session that failed before its prompt, and a task the verb refused before its session:
/// no call, no report.
#[tokio::test]
async fn a_task_refused_before_its_prompt_reports_no_call() {
    let unopened = Beat::Refused("this session cannot be opened");
    let (err, reports) = failed(AgentInput::new("audit"), vec![unopened]).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(reports, Vec::<AgentEvent>::new());
    let mut input = AgentInput::new("audit");
    input.temperature = Some(0.2);
    let (err, reports) = failed(input, vec![Beat::Chunk]).await;
    assert_eq!(err.spec_code(), "NIKA-465");
    assert_eq!(reports, Vec::<AgentEvent>::new());
}

/// `input` under a `permits:` block that grants nothing: an MCP approval pauses only where a
/// block is declared (an absent one is zero authority).
fn permitted(mut input: AgentInput) -> AgentInput {
    input.permits = Some(nika_schema::types::Permits::new());
    input
}

fn typed() -> AgentInput {
    let mut input = AgentInput::new("research");
    input.schema = Some(json!({"type": "object", "required": ["title"],
        "properties": {"title": {"type": "string"}}}));
    input
}

/// Both prompts of a repair that failed: the counts add up, as a repaired output's do, by a
/// stop, by the client's failure, or by a second miss; a second turn without counts leaves the
/// session's counts unknown.
#[tokio::test]
async fn a_failed_repair_reports_the_counts_of_both_prompts() {
    let first = || {
        let mut first = turn(
            "not an object",
            Some("end_turn"),
            Some(counts(100, 40, 900, 0)),
        );
        first.notices = 1;
        Beat::Open(first)
    };
    let second = Some(counts(90, 30, 1000, 10));
    let summed = Some(counts(190, 70, 1900, 10));
    for (n, (beats, usage, stop)) in [
        (
            vec![Beat::Closed(turn(
                "still not",
                Some("refusal"),
                second.clone(),
            ))],
            summed.clone(),
            Some("refusal"),
        ),
        (
            vec![
                Beat::Failed(turn("still", None, second.clone())),
                Beat::Limit(LIMIT),
            ],
            summed.clone(),
            None,
        ),
        (
            vec![Beat::Closed(turn("still not", Some("end_turn"), second))],
            summed,
            Some("end_turn"),
        ),
        (
            vec![Beat::Closed(turn("still not", Some("end_turn"), None))],
            None,
            Some("end_turn"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (err, reports) = failed(typed(), [vec![first()], beats].concat()).await;
        assert_eq!(err.spec_code(), "NIKA-INFER-002", "case {n}");
        assert_eq!(reports, [report(usage, stop, 1)], "case {n}");
    }
}

/// A repair prompt that never went out (the session failed with no sign of a second turn),
/// and a repair the token budget refused: the first turn's counts alone.
#[tokio::test]
async fn a_repair_that_never_went_out_reports_the_first_turn_alone() {
    let first = turn(
        "not an object",
        Some("end_turn"),
        Some(counts(100, 40, 900, 0)),
    );
    let dead = Beat::Died("transport: the agent stopped reading its input");
    let beats = vec![Beat::Open(first.clone()), dead];
    let (err, reports) = failed(typed(), beats).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-002");
    let alone = report(Some(counts(100, 40, 900, 0)), Some("end_turn"), 0);
    assert_eq!(reports, std::slice::from_ref(&alone));

    let mut input = typed();
    input.max_tokens_total = Some(140);
    let (err, reports) = failed(input, vec![Beat::Open(first)]).await;
    assert_eq!(err.spec_code(), "NIKA-AGENT-002");
    assert_eq!(reports, [alone]);
}

/// A task whose only prompt met a lost sign-in (the harness unavailable) after an answer chunk,
/// with no counts reported: such a turn counts no call, so the task reports none, and its
/// failure is unchanged.
#[tokio::test]
async fn a_lost_sign_in_without_counts_reports_no_call() {
    let (err, reports) = failed(AgentInput::new("audit"), vec![Beat::Chunk, Beat::SignedOut]).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(reports, Vec::<AgentEvent>::new());
}

/// A task whose only prompt met a lost sign-in after the client's record of the turn with
/// counts that show output: the lost sign-in keeps them and counts one call.
#[tokio::test]
async fn a_lost_sign_in_with_counts_reports_them() {
    let reported = turn("working", None, Some(counts(336, 150, 2000, 64)));
    let beats = vec![Beat::Chunk, Beat::Failed(reported), Beat::SignedOut];
    let (err, reports) = failed(AgentInput::new("audit"), beats).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(reports, [report(Some(counts(336, 150, 2000, 64)), None, 0)]);
}

/// A task whose only prompt met a lost sign-in after a record of the turn whose counts show
/// no output (claude-agent-acp reports 3 in, 0 out beside its typed failures): a lost sign-in
/// counts no call unless the seat reported output with it, so the task reports none.
#[tokio::test]
async fn a_lost_sign_in_without_output_reports_no_call() {
    let reported = turn("working", None, Some(counts(3, 0, 0, 0)));
    let beats = vec![Beat::Chunk, Beat::Failed(reported), Beat::SignedOut];
    let (err, reports) = failed(AgentInput::new("audit"), beats).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(reports, Vec::<AgentEvent>::new());
}

/// A schema repair whose second prompt met a lost sign-in with counts that show output: both
/// prompts' counts add up, as a repair that failed any other way.
#[tokio::test]
async fn a_repair_that_lost_its_sign_in_with_counts_reports_both_prompts() {
    let mut first = turn(
        "not an object",
        Some("end_turn"),
        Some(counts(100, 40, 900, 0)),
    );
    first.notices = 1;
    let second = turn("still", None, Some(counts(90, 30, 1000, 10)));
    let beats = vec![Beat::Open(first), Beat::Failed(second), Beat::SignedOut];
    let (err, reports) = failed(typed(), beats).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-002");
    assert_eq!(reports, [report(Some(counts(190, 70, 1900, 10)), None, 1)]);
}

/// A schema repair whose second prompt met a lost sign-in with no counts: the first prompt was
/// answered, a real call, so the task reports that prompt's exact counts alone, as a repair that
/// failed any other way after it; the prompt that met the lost sign-in adds nothing.
#[tokio::test]
async fn a_repair_that_lost_its_sign_in_reports_the_first_prompt() {
    let first = turn(
        "not an object",
        Some("end_turn"),
        Some(counts(100, 40, 900, 0)),
    );
    let (err, reports) = failed(
        typed(),
        vec![Beat::Open(first), Beat::Chunk, Beat::SignedOut],
    )
    .await;
    assert_eq!(err.spec_code(), "NIKA-INFER-002");
    assert_eq!(
        reports,
        [report(Some(counts(100, 40, 900, 0)), Some("end_turn"), 0)]
    );
}

/// A pause at the permission gate (`NIKA-1806`), an MCP tool approval with no answer bound: the ask is a beat only a prompted turn sends, so the paused turn is one call of
/// unknown counts, reported once, after an answer chunk or with the ask alone; a declared
/// ceiling reads unjudged. The attempt that runs once the person answers counts its own call.
#[tokio::test]
async fn a_pause_at_the_permission_gate_is_one_call_of_unknown_counts() {
    let unknown = |ceiling: Option<&'static str>| {
        let mut seat = SeatReport::new();
        seat.token_ceiling = ceiling;
        AgentEvent::HarnessTurnFailed {
            usage: None,
            seat: Box::new(seat),
            model_reported: None,
            model_reported_source: None,
        }
    };
    for (n, beats) in [vec![Beat::Chunk, Beat::Ask], vec![Beat::Ask]]
        .into_iter()
        .enumerate()
    {
        let (err, reports) = failed(permitted(AgentInput::new("audit")), beats).await;
        assert_eq!(err.spec_code(), "NIKA-1806", "case {n}");
        assert_eq!(reports, [unknown(None)], "case {n}");
    }
    let mut input = permitted(AgentInput::new("audit"));
    input.max_tokens_total = Some(500);
    let (err, reports) = failed(input, vec![Beat::Ask]).await;
    assert_eq!(err.spec_code(), "NIKA-1806");
    assert_eq!(reports, [unknown(Some(SeatReport::CEILING_UNJUDGED))]);
}

/// A schema repair whose second prompt pauses at the permission gate: the first prompt was
/// answered and the repair prompt went out, so the task reports both as one call, as a repair
/// that failed any other way; the paused prompt reported no counts, so the counts are unknown,
/// and the context, the notices and the model are the first prompt's.
#[tokio::test]
async fn a_repair_paused_at_the_permission_gate_is_one_call_of_unknown_counts() {
    let mut first = turn(
        "not an object",
        Some("end_turn"),
        Some(counts(100, 40, 900, 0)),
    );
    first.notices = 1;
    let (err, reports) = failed(permitted(typed()), vec![Beat::Open(first), Beat::Ask]).await;
    assert_eq!(err.spec_code(), "NIKA-1806");
    assert_eq!(reports, [report(None, None, 1)]);
}

/// A turn that failed after only an ask the operator's bound answer decided, only an image
/// operation starting, or only an image received: each is a beat only a prompted turn sends,
/// so each is one call of unknown counts.
#[tokio::test]
async fn a_turn_that_failed_after_only_an_ask_or_an_image_is_one_call() {
    let unknown = AgentEvent::HarnessTurnFailed {
        usage: None,
        seat: Box::new(SeatReport::new()),
        model_reported: None,
        model_reported_source: None,
    };
    for (n, beat) in [Beat::Ask, Beat::ImageActivity, Beat::Image]
        .into_iter()
        .enumerate()
    {
        let mut input = permitted(AgentInput::new("audit"));
        input.gate_answer = Some(crate::GateAnswer::to_any_ask(false));
        let dead = Beat::Died("transport: the agent closed its output");
        let (err, reports) = failed(input, vec![beat, dead]).await;
        assert_eq!(err.spec_code(), "NIKA-INFER-001", "case {n}");
        assert_eq!(reports, std::slice::from_ref(&unknown), "case {n}");
    }
}

/// A turn that completes reports no failure.
#[tokio::test]
async fn a_completed_turn_reports_no_failure() {
    let verb = AgentVerb::new(
        Arc::new(MockProvider::new("mock")),
        Arc::new(nika_verb_invoke::InvokeVerb::new(Arc::new(
            MockToolExecutor::new(),
        ))),
        Arc::new(MockToolDefinitionProvider::new()),
        "openai/gpt-6-luna",
    )
    .with_harness_seat(HarnessSeat::new(
        Arc::new(Seat(vec![Beat::Closed(turn(
            "done",
            Some("end_turn"),
            Some(counts(1, 1, 0, 0)),
        ))])) as Arc<dyn DynAgentBackend>,
        "/tmp",
    ));
    let recording = Recording::default();
    let out = verb
        .run_observed(AgentInput::new("audit"), &recording)
        .await
        .expect("the turn completes");
    assert_eq!(out.output, AgentValue::Text("done".to_owned()));
    assert_eq!(recording.reports(), Vec::<AgentEvent>::new());
}

/// A schema repair whose second prompt met a lost sign-in with counts that show no output: that
/// prompt counts no call, so the task reports the answered first prompt's exact counts alone.
#[tokio::test]
async fn a_repair_that_lost_its_sign_in_without_output_reports_the_first_prompt() {
    let first = turn(
        "not an object",
        Some("end_turn"),
        Some(counts(100, 40, 900, 0)),
    );
    let second = turn("still", None, Some(counts(3, 0, 0, 0)));
    let beats = vec![Beat::Open(first), Beat::Failed(second), Beat::SignedOut];
    let (err, reports) = failed(typed(), beats).await;
    assert_eq!(err.spec_code(), "NIKA-INFER-002");
    assert_eq!(
        reports,
        [report(Some(counts(100, 40, 900, 0)), Some("end_turn"), 0)]
    );
}
