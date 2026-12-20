// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The agent-loop telemetry adapter — `AgentObserver` → the canonical
//! event stream (ADR-096 · INV-024: this adapter is the ONE emission
//! site for the agent path's events).
//!
//! Topology: the dispatch pass is PEN-FREE (the settle pass owns the
//! stamper + sink), and a wave dispatches tasks CONCURRENTLY — so the
//! verb's decisions are BUFFERED per dispatch (`BufferingObserver`,
//! handed to [`nika_verb_agent::AgentVerb::run_observed`]), ride the
//! task's outcome to the settle pass, and are emitted there with the
//! task id stamped. Buffering trades sub-second liveness for exact
//! per-task attribution + the pen discipline; events keep their true
//! ORDER (the display contract folds on order, not wall time).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use nika_event::EventKind;
use nika_types::resource::Value as FieldValue;
use nika_verb_agent::{AgentEvent, AgentObserver, NudgeReason};

use crate::stamp::{EventSink, Stamper};
use crate::{emit, i, s};

/// Collects one dispatch's agent decisions (cheap: lock + push — the
/// observer contract). Drained by the dispatch that created it.
#[derive(Debug, Default)]
pub(crate) struct BufferingObserver {
    events: Mutex<Vec<AgentEvent>>,
    /// The tool-call rows buffered so far: past [`TOOL_CALLS_RECORDED`], a call only counts.
    calls: AtomicUsize,
    /// Where the count of the calls left out stands in `events`, once one was.
    left_out_at: AtomicUsize,
    /// Whether a seat reported an image request, recorded or left out with its row: its image
    /// tool may have billed or drawn, so no attempt is replayed after it (spec 17 §Harness image
    /// requests).
    image_requested: AtomicBool,
}

/// The most tool calls a task records (`agent_tool_call_observed`, one row each, in arrival
/// order across its attempts and items); past it, the calls are only counted, and one last row
/// gives how many were not recorded.
pub(crate) const TOOL_CALLS_RECORDED: usize = 256;

impl BufferingObserver {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Events buffered so far (the attempt-boundary marks read this
    /// between awaits — never concurrently with a push). Poisoning
    /// recovers the events, as [`Self::failed_seat_turn`] reads them, so
    /// an attempt's mark never reaches back into an earlier attempt.
    pub(crate) fn len(&self) -> usize {
        (self.events.lock())
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Whether an earlier attempt of this task spent the operator's bound `--answer` (B5): one
    /// answer decides one ask, so a replayed attempt must never receive it again (the NIK-275
    /// review: a typed harness failure became retryable, and the replay's first ask outside
    /// the grants, a different command, was approved by the same answer). Poisoned evidence
    /// reads as spent: the ask then pauses, fail-closed.
    pub(crate) fn gate_answer_spent(&self) -> bool {
        self.events.lock().map_or(true, |events| {
            events
                .iter()
                .any(|event| matches!(event, AgentEvent::GateAnswerSpent))
        })
    }

    /// A newly retryable connection fault must not restart an agent's tools.
    /// Until effect-aware replay is proven, any completed tool vetoes replay,
    /// including `on_codes`; poisoned evidence fails closed too. A reported
    /// image operation, or an image request with no image after it, vetoes
    /// the replay of any failure, which keeps its own code and words.
    pub(crate) fn block_connection_replay(
        &self,
        error: &mut nika_verb_agent::VerbAgentError,
    ) -> bool {
        let image = |events: &[AgentEvent]| events.iter().any(AgentEvent::is_harness_image);
        // An image request is an effect as an image is, even with no image after it.
        if self.image_requested.load(Ordering::Relaxed)
            || self.events.lock().map_or(true, |events| image(&events))
        {
            return true; // an explicit retry code must not replay a reported image operation
        }
        let nika_verb_agent::VerbAgentError::Inference { source, .. } = error else {
            return false;
        };
        // A dispatched call's failure arrives wrapped with its cost observations
        // (`ProviderError::Observed`, the provider registry's seam): the transport cause
        // is the wrapped one, exactly as retry classification reads it.
        let nika_kernel::provider::ProviderError::Connection { reason } = unobserved_mut(source)
        else {
            return false;
        };
        let tool_ran = self.events.lock().map_or(true, |events| {
            events
                .iter()
                .any(|event| matches!(event, AgentEvent::ToolCompleted { .. }))
        });
        if tool_ran {
            reason.push_str(" Prior agent effects cannot be safely replayed; automatic task replay is suppressed.");
        }
        tool_ran
    }

    /// What a seat task's adapter reported of its prompts when the task failed after one went
    /// out (`AgentEvent::HarnessTurnFailed`), among the events buffered from `start` on: the
    /// attempt's own. `None` when no prompt of the attempt went out. Poisoning recovers the
    /// events, so a call is never dropped from the ledger.
    pub(crate) fn failed_seat_turn(&self, start: usize) -> Option<AgentEvent> {
        let events = (self.events.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        (events.get(start..)?.iter().rev())
            .find(|event| matches!(event, AgentEvent::HarnessTurnFailed { .. }))
            .cloned()
    }

    /// Whether an event buffered from `start` on (the attempt's own) is one `seen` names.
    /// Poisoned evidence reads as seen: what it guards fails closed.
    pub(crate) fn any_since(&self, start: usize, seen: impl Fn(&AgentEvent) -> bool) -> bool {
        (self.events.lock()).map_or(true, |e| e.get(start..).is_some_and(|e| e.iter().any(seen)))
    }

    /// Take the buffered events (poisoning recovers the inner state —
    /// telemetry must never panic a run).
    pub(crate) fn into_events(self) -> Vec<AgentEvent> {
        self.events
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The original error behind any observation wrappers, mutably: the twin of
/// `ProviderError::unobserved`, so the veto can explain itself in the typed cause.
fn unobserved_mut(
    error: &mut nika_kernel::provider::ProviderError,
) -> &mut nika_kernel::provider::ProviderError {
    match error {
        nika_kernel::provider::ProviderError::Observed { source, .. } => unobserved_mut(source),
        other => other,
    }
}

impl AgentObserver for BufferingObserver {
    fn on_event(&self, event: &AgentEvent) {
        if let Ok(mut events) = self.events.lock() {
            // A seat can report thousands of calls: past the bound, a call is only counted.
            if matches!(event, AgentEvent::HarnessToolCallObserved { .. }) {
                if self.calls.load(Ordering::Relaxed) >= TOOL_CALLS_RECORDED {
                    self.leave_out(&mut events);
                    return;
                }
                self.calls.fetch_add(1, Ordering::Relaxed);
            }
            // A call's image request comes right after its row: a call whose row the bound
            // left out has no request either (spec 17 §Harness image requests). The engine's
            // own record of a call it served (`nika.draw`) is written whether or not the seat
            // reports a row. Recorded or not, the request vetoes a replay.
            if let AgentEvent::HarnessImageRequestObserved { request } = event {
                self.image_requested.store(true, Ordering::Relaxed);
                if !served_by_the_engine(request)
                    && !follows_its_row(events.last(), request.tool_call_id())
                {
                    return;
                }
            }
            AgentEvent::record_into(&mut events, event); // a storage answer settles in place
        }
    }
}

/// Whether `request` is the engine's own record of a call of its tool (`nika.draw`), which
/// follows no row.
fn served_by_the_engine(request: &nika_kernel::ai::harness::HarnessImageRequest) -> bool {
    request.recognizer() == nika_kernel::ai::harness::ImageRequestRecognizer::NikaDraw
}

/// Whether `last`, the event recorded just before a request, is the row of the call `id`.
fn follows_its_row(last: Option<&AgentEvent>, id: &str) -> bool {
    matches!(last, Some(AgentEvent::HarnessToolCallObserved { call }) if call.tool_call_id() == id)
}

impl BufferingObserver {
    /// Count one more call left out, in the count the buffer holds where the first one was.
    fn leave_out(&self, events: &mut Vec<AgentEvent>) {
        let at = self.left_out_at.load(Ordering::Relaxed);
        if let Some(AgentEvent::HarnessToolCallsNotRecorded { count }) = events.get_mut(at) {
            *count = count.saturating_add(1);
            return;
        }
        self.left_out_at.store(events.len(), Ordering::Relaxed);
        events.push(AgentEvent::HarnessToolCallsNotRecorded { count: 1 });
    }
}

/// One buffered decision with its provenance: which attempt produced it
/// (1-based · the `TaskRetrying` frames carry the same counter) and, for
/// `for_each` tasks, which iteration — without these two stamps a
/// retried agent and a 2-iteration fan-out produce indistinguishable
/// flat streams (the wiring review's F3).
#[derive(Debug, Clone)]
pub(crate) struct StampedAgentEvent {
    pub attempt: u32,
    pub iteration: Option<u32>,
    pub event: AgentEvent,
}

/// Stamp a drained buffer with attempt provenance. `marks[i]` is the
/// buffer length after attempt `i+1` returned; events past the last
/// mark belong to the in-flight attempt a timeout/cancel cut short —
/// exactly the evidence worth keeping (the wiring review's F1).
pub(crate) fn stamp_attempts(events: Vec<AgentEvent>, marks: &[usize]) -> Vec<StampedAgentEvent> {
    events
        .into_iter()
        .enumerate()
        .map(|(idx, event)| {
            let settled = marks.iter().filter(|&&m| idx >= m).count();
            #[allow(clippy::cast_possible_truncation)] // attempts ≤ u32 by spec
            StampedAgentEvent {
                attempt: settled as u32 + 1,
                iteration: None,
                event,
            }
        })
        .collect()
}

/// The task's received-image rows, each with its attempt/iteration provenance:
/// the embedder's copy of what the `agent_image_observed` frames carry.
pub(crate) fn image_rows(events: &[StampedAgentEvent]) -> Vec<serde_json::Value> {
    let row = |e: &StampedAgentEvent| e.event.image_row(e.attempt, e.iteration);
    events.iter().filter_map(row).collect()
}

/// The most notices a terminal frame lists, the latest: two turns at the per-turn bound, a task
/// and the repair of its `schema:`. The count says how many there were in all.
pub(crate) const NOTICES_LISTED: usize = 32;

/// What a seat's harness told the person apart from its answer, across the task's attempts, as
/// its terminal frame records it: the latest [`NOTICES_LISTED`] notices it surfaced, in arrival
/// order, each with its `attempt` (and its item's index, `iteration`, under `for_each`), and
/// how many it received. `counted` is the count the settling attempt's report gives (every
/// notice of its turns, those past the per-turn bound included), a failure after a prompt went
/// out included; an earlier attempt, a failure whose seat reported nothing, a `for_each` item
/// and a recovery that waited on another task count only what they surfaced,
/// so the count is at least the notices that arrived there. `None` when no notice arrived. The
/// words are received text: the sink folds, masks and cuts them into their lines.
pub(crate) fn seat_notices(
    events: &[StampedAgentEvent],
    settling: u32,
    counted: u32,
) -> Option<crate::usage::SeatNotices> {
    let notices = || {
        events.iter().filter_map(|stamped| match &stamped.event {
            AgentEvent::HarnessNotice { notice } => Some((stamped, notice)),
            _ => None,
        })
    };
    let as_count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    let settled = notices()
        .filter(|(stamped, _)| stamped.attempt == settling)
        .count();
    let surfaced = notices().count();
    let past_the_bound = u64::from(counted).saturating_sub(as_count(settled));
    let count = as_count(surfaced).saturating_add(past_the_bound);
    if count == 0 {
        return None;
    }
    let listed: Vec<serde_json::Value> = notices()
        .skip(surfaced.saturating_sub(NOTICES_LISTED))
        .map(|(stamped, notice)| {
            let mut row = serde_json::json!({
                "attempt": stamped.attempt,
                "severity": notice.severity().as_str(),
                "title": notice.title(),
            });
            if let Some(iteration) = stamped.iteration {
                row["iteration"] = serde_json::Value::from(iteration);
            }
            if let Some(description) = notice.description() {
                row["description"] = serde_json::Value::from(description);
            }
            row
        })
        .collect();
    Some(crate::usage::SeatNotices {
        count,
        listed: serde_json::Value::Array(listed).to_string(),
    })
}

/// Emit one task's buffered agent decisions onto the canonical stream
/// (settle pass · the pens are the caller's).
///
/// Mapping (additive cohort 2026-06-12 · `nika-event` agent kinds):
/// routing → `agent_tools_selected` · dispatched tool → `tool_invoked`
/// (the agent path's one emission site) · compose → `agent_compose_checked`
/// · nudge → `agent_nudge` · stall → `agent_stalled` · budget →
/// `agent_budget_checkpoint` — each stamped with `task` + `attempt` (+
/// `iteration` on fan-out lanes). Loop lifecycle (`RunStarted` ·
/// `TurnStarted` · `Finished`) is intentionally NOT re-emitted — the
/// task lifecycle events already bracket the run (`TaskStarted` carries
/// the `agent · …` note · `TaskCompleted` carries turns + tokens).
pub(crate) fn emit_agent_events(
    task: &str,
    events: &[StampedAgentEvent],
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) {
    let mut calls = LeftOut::default();
    for stamped in events {
        if calls.leaves_out(stamped) {
            continue; // past the task's bound: counted on its last row
        }
        let Some((kind, fields)) = fields_of(&stamped.event) else {
            continue; // lifecycle — bracketed by the task frames
        };
        put_stamped(task, stamped, (kind, fields), stamper, sink);
    }
    if let Some((count, stamped)) = calls.first {
        let row = vec![(
            "harness_tool_calls_not_recorded",
            i(i64::try_from(count).unwrap_or(i64::MAX)),
        )];
        put_stamped(
            task,
            stamped,
            (EventKind::AgentToolCallObserved, row),
            stamper,
            sink,
        );
    }
}

/// One decision's frame, stamped with its task and with the attempt and the item's index of
/// the `origin` event.
fn put_stamped(
    task: &str,
    origin: &StampedAgentEvent,
    (kind, mut fields): (EventKind, Vec<(&'static str, FieldValue)>),
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) {
    fields.insert(0, ("task", s(task)));
    fields.push(("attempt", i(i64::from(origin.attempt))));
    if let Some(iteration) = origin.iteration {
        fields.push(("iteration", i(i64::from(iteration))));
    }
    put(stamper, sink, kind, &fields);
}

/// The task's tool calls past [`TOOL_CALLS_RECORDED`], across every buffer its events came
/// from (a `for_each` item has its own): how many, and the first one's provenance, which the
/// row that counts them carries. A call's image request follows its row and is left out with
/// it, uncounted: a call with no row has no request (spec 17 §Harness image requests).
#[derive(Default)]
struct LeftOut<'e> {
    recorded: usize,
    first: Option<(u64, &'e StampedAgentEvent)>,
    /// The id of the call whose row came last, when that row is recorded.
    last_row: Option<&'e str>,
}

impl<'e> LeftOut<'e> {
    /// Whether `stamped` is a call this task does not record, counted here, or the image
    /// request of a call whose row it does not record.
    fn leaves_out(&mut self, stamped: &'e StampedAgentEvent) -> bool {
        let count = match &stamped.event {
            AgentEvent::HarnessToolCallObserved { call } if self.recorded < TOOL_CALLS_RECORDED => {
                self.recorded += 1;
                self.last_row = Some(call.tool_call_id());
                return false;
            }
            AgentEvent::HarnessToolCallObserved { .. } => 1,
            AgentEvent::HarnessToolCallsNotRecorded { count } => *count,
            AgentEvent::HarnessImageRequestObserved { request } => {
                return !served_by_the_engine(request)
                    && self.last_row != Some(request.tool_call_id());
            }
            _ => return false,
        };
        self.last_row = None;
        let first = self.first.get_or_insert((0, stamped));
        first.0 = first.0.saturating_add(count);
        true
    }
}

/// A paused task never settles, so its frames never ride the settle pass; but the decisions
/// its agent loop took before the pause (the harness session's confinement, every ask judged,
/// the one that escalated) are authority exercised, journaled beside the pause and before it
/// (NIK-266 · the gate question alone named no decision). A resume reads only settled tasks,
/// so these frames never change what it replays. Returns the notices its seat sent, which the
/// pause frame records.
pub(crate) fn emit_paused_decisions(
    finish: &crate::task::Finish,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) -> Option<crate::usage::SeatNotices> {
    let crate::task::SettleAs::Ran(ran) = &finish.settle else {
        return None;
    };
    emit_agent_events(&finish.id, &ran.agent_events, stamper, sink);
    let counted = (ran.usage.as_ref())
        .and_then(|usage| usage.seat.as_ref())
        .map_or(0, |seat| seat.notices);
    seat_notices(&ran.agent_events, ran.attempts(), counted)
}

/// A reference image a seat was sent (spec 17 §Agent vision records): the record as the
/// runtime wrote it, its path masked by the sink like any field.
fn vision_sent(vision_image: &str) -> (EventKind, Vec<(&'static str, FieldValue)>) {
    (
        EventKind::AgentVisionSent,
        vec![("vision_image", s(vision_image))],
    )
}

/// An `infer:` task's validated classification (spec 17 §Classification records): the record
/// as the verb wrote it.
fn infer_classified(classification: &str) -> (EventKind, Vec<(&'static str, FieldValue)>) {
    (
        EventKind::InferClassified,
        vec![("classification", s(classification))],
    )
}

/// Map ONE agent decision onto its canonical kind + specific fields
/// (`None` for loop lifecycle — `RunStarted` · `TurnStarted` ·
/// `Finished` are bracketed by the task frames; `#[non_exhaustive]`: a
/// future decision kind lands here silently-skipped until this adapter
/// learns its mapping).
#[allow(clippy::type_complexity)] // one private call site · the tuple IS the contract
fn fields_of(event: &AgentEvent) -> Option<(EventKind, Vec<(&'static str, FieldValue)>)> {
    match event {
        // A seat's own observations, each one record (extracted · the fn-length law).
        AgentEvent::HarnessImageObserved { .. }
        | AgentEvent::HarnessImageFolderRead { .. }
        | AgentEvent::HarnessToolCallObserved { .. }
        | AgentEvent::HarnessSessionOpened { .. }
        | AgentEvent::HarnessImageRequestObserved { .. } => harness_fields(event),
        AgentEvent::VisionSent { vision_image } => Some(vision_sent(vision_image)),
        AgentEvent::InferClassified { classification } => Some(infer_classified(classification)),
        AgentEvent::ToolsSelected {
            turn,
            offered,
            universe,
            by_source,
        } => Some((
            EventKind::AgentToolsSelected,
            vec![
                ("turn", i(i64::from(*turn))),
                ("offered", i(i64::from(*offered))),
                ("universe", i(i64::from(*universe))),
                ("builtin", i(i64::from(by_source.builtin))),
                ("mcp", i(i64::from(by_source.mcp))),
                ("other", i(i64::from(by_source.other))),
            ],
        )),
        AgentEvent::ToolCompleted {
            turn,
            name,
            is_error,
        } => Some((
            EventKind::ToolInvoked,
            vec![
                ("turn", i(i64::from(*turn))),
                ("tool", s(name)),
                ("error", FieldValue::Bool(*is_error)),
            ],
        )),
        AgentEvent::ComposeChecked {
            turn,
            valid,
            violations,
        } => Some((
            EventKind::AgentComposeChecked,
            vec![
                ("turn", i(i64::from(*turn))),
                ("valid", FieldValue::Bool(*valid)),
                ("violations", i(i64::from(*violations))),
            ],
        )),
        AgentEvent::Nudged {
            turn,
            reason,
            period,
        } => Some((
            EventKind::AgentNudge,
            vec![
                ("turn", i(i64::from(*turn))),
                ("reason", s(reason_slug(*reason))),
                ("period", i(i64::from(*period))),
            ],
        )),
        AgentEvent::Stalled {
            turn,
            period,
            repeats,
        } => Some((
            EventKind::AgentStalled,
            vec![
                ("turn", i(i64::from(*turn))),
                ("period", i(i64::from(*period))),
                ("repeats", i(i64::from(*repeats))),
            ],
        )),
        AgentEvent::BudgetCheckpoint {
            turn,
            total_tokens,
            budget,
        } => {
            let mut fields = vec![
                ("turn", i(i64::from(*turn))),
                (
                    "total_tokens",
                    i(i64::try_from(*total_tokens).unwrap_or(i64::MAX)),
                ),
            ];
            if let Some(b) = budget {
                fields.push(("budget", i(i64::try_from(*b).unwrap_or(i64::MAX))));
            }
            Some((EventKind::AgentBudgetCheckpoint, fields))
        }
        // P3 B5 · the harness bridge speaks the NEP-0007 witness frame
        // (extracted — the fn-length law).
        AgentEvent::PermissionJudged { .. } => permission_judged_fields(event),
        _ => None,
    }
}

/// A seat's observation → its frame, the record whole in one field: an image it gave; what the
/// read of its session folder found (spec 17 §Harness image folder reads: its entries are
/// received names, which the sink masks by the id rule); a call as the seat reported it (the
/// sink folds, masks and cuts its texts); the session it opened (spec 17 §Harness sessions: its
/// id is received text, which the sink masks by the id rule); the text it reported for a call
/// that made an image (spec 17 §Harness image requests: the sink masks it, never folds or cuts
/// it again).
#[allow(clippy::type_complexity)] // one private call site · the tuple IS the contract
fn harness_fields(event: &AgentEvent) -> Option<(EventKind, Vec<(&'static str, FieldValue)>)> {
    let (kind, field, record) = match event {
        AgentEvent::HarnessImageObserved { image } => (
            EventKind::AgentImageObserved,
            "harness_image",
            image.observation(),
        ),
        AgentEvent::HarnessImageFolderRead { read } => (
            EventKind::AgentImageFolderRead,
            "harness_image_folder",
            read.record(),
        ),
        AgentEvent::HarnessToolCallObserved { call } => (
            EventKind::AgentToolCallObserved,
            "harness_tool_call",
            call.observation(),
        ),
        AgentEvent::HarnessSessionOpened { session } => (
            EventKind::AgentSessionOpened,
            "harness_session",
            session.record(),
        ),
        AgentEvent::HarnessImageRequestObserved { request } => (
            EventKind::AgentImageRequestObserved,
            "harness_image_request",
            request.record(),
        ),
        _ => return None,
    };
    let mut fields = vec![(field, s(&record.to_string()))];
    // How the application named itself on `initialize` rides beside the session's record, as
    // the record a completed task's terminal carries (`access_adapter`): the same bytes.
    if let AgentEvent::HarnessSessionOpened { session } = event
        && let Some(info) = &session.agent_info
    {
        let adapter = nika_types::access::AdapterIdentity::received(
            info.name.as_deref(),
            info.version.as_deref(),
        );
        fields.push(("access_adapter", s(&adapter.to_json().to_string())));
    }
    Some((kind, fields))
}

/// `PermissionJudged` → the `permit_checked` frame fields (SAME kind +
/// field names as the dispatch boundary's witness emission — one frame
/// shape for every authority decision, wherever taken), and the id of the
/// tool call the ask was about when it named one: the key that joins the
/// decision to the call's row. `None` for any other event.
#[allow(clippy::type_complexity)] // one private call site · the tuple IS the contract
fn permission_judged_fields(
    event: &AgentEvent,
) -> Option<(EventKind, Vec<(&'static str, FieldValue)>)> {
    let AgentEvent::PermissionJudged {
        plane,
        gate,
        decision,
        why,
        tool_call_id,
    } = event
    else {
        return None;
    };
    let mut fields = vec![
        ("plane", s(plane)),
        ("gate", s(gate)),
        ("decision", s(decision)),
        ("why", s(why)),
    ];
    if let Some(id) = tool_call_id {
        fields.push(("tool_call_id", s(id)));
    }
    Some((EventKind::PermitChecked, fields))
}

/// Emit-and-discard (the settle pass tracks timestamps only for the
/// lifecycle frames; decision events don't feed the record).
fn put(
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
    kind: EventKind,
    fields: &[(&str, FieldValue)],
) {
    let _ = emit(stamper, sink, kind, fields);
}

/// The wire slug for a nudge reason (closed vocabulary · stable).
fn reason_slug(reason: NudgeReason) -> &'static str {
    match reason {
        NudgeReason::RepeatedActions => "repeated_actions",
        NudgeReason::ErrorStreak => "error_streak",
        NudgeReason::SchemaRepair => "schema_repair",
        // `#[non_exhaustive]` upstream — a future reason keeps a stable
        // fallback rather than breaking the runtime build.
        _ => "other",
    }
}

#[cfg(test)]
#[allow(clippy::panic, clippy::expect_used)]
mod tests {
    use super::*;

    /// A seat's notices across its attempts: the frame lists those surfaced in arrival order (the
    /// latest [`NOTICES_LISTED`]), each with its attempt, and counts them, plus those the settling
    /// attempt's report counted past the per-turn bound. A failure, with no report, counts what it
    /// surfaced; no notice, no record.
    #[test]
    fn seat_notices_list_every_attempt_and_count_past_the_bound() {
        use nika_kernel::ai::harness::{HarnessNotice, NoticeSeverity};
        let stamped = |attempt: u32, title: &str| StampedAgentEvent {
            attempt,
            iteration: None,
            event: AgentEvent::HarnessNotice {
                notice: HarnessNotice::new(NoticeSeverity::Warning, title)
                    .expect("a notice")
                    .with_description("compacted"),
            },
        };
        let mut events = vec![stamped(1, "first attempt")];
        events.extend((1..=16).map(|n| stamped(2, &format!("notice {n}"))));
        let notices = seat_notices(&events, 2, 20).expect("notices");
        assert_eq!(notices.count, 21, "seventeen surfaced, four past the bound");
        let listed: serde_json::Value = serde_json::from_str(&notices.listed).expect("JSON");
        assert_eq!(listed.as_array().map(Vec::len), Some(17));
        assert_eq!(
            listed[0],
            serde_json::json!({"attempt": 1, "severity": "warning", "title": "first attempt",
                "description": "compacted"})
        );
        assert_eq!(listed[16]["title"], "notice 16");
        assert_eq!(seat_notices(&events[..1], 1, 0).map(|n| n.count), Some(1));
        assert_eq!(seat_notices(&[], 1, 0), None);
        let many: Vec<_> = (1..=40)
            .map(|n| stamped(1, &format!("notice {n}")))
            .collect();
        let notices = seat_notices(&many, 1, 40).expect("notices");
        let listed: serde_json::Value = serde_json::from_str(&notices.listed).expect("JSON");
        assert_eq!(
            (notices.count, listed.as_array().map(Vec::len)),
            (40, Some(NOTICES_LISTED))
        );
        assert_eq!(
            (listed[0]["title"].clone(), listed[31]["title"].clone()),
            (
                serde_json::json!("notice 9"),
                serde_json::json!("notice 40")
            ),
            "the latest 32, in arrival order"
        );
    }

    /// P3 B5 — the harness bridge's judgment rides the NEP-0007 witness
    /// frame: SAME kind, SAME field names as the dispatch boundary's
    /// `PermitWitness` emission (settle.rs), so an auditor reads one
    /// frame shape for every authority decision.
    #[test]
    fn a_permission_judgment_maps_to_the_permit_witness_frame() {
        let (kind, fields) = fields_of(&AgentEvent::PermissionJudged {
            plane: "exec",
            gate: "execute · git".to_owned(),
            decision: "allow",
            why: "permits.exec covers `git`".to_owned(),
            tool_call_id: None,
        })
        .expect("the judgment maps to a frame");
        assert_eq!(kind, EventKind::PermitChecked);
        let keys: Vec<&str> = fields.iter().map(|(k, _)| *k).collect();
        assert_eq!(
            keys,
            ["plane", "gate", "decision", "why"],
            "field parity with the dispatch-side witness frame"
        );
        let FieldValue::String(gate) = &fields[1].1 else {
            panic!("the gate rides as a string");
        };
        assert_eq!(gate, "execute · git");
    }

    /// Spec 17 §Harness image folder reads · the read's frame carries its record whole under
    /// `harness_image_folder`, and nothing else of its own: the task, attempt and iteration
    /// are stamped like every agent frame's.
    #[test]
    fn a_folder_read_rides_its_own_frame() {
        use nika_kernel::ai::harness::{FolderReadState, HarnessFolderRead};
        let read = HarnessFolderRead::unread("antigravity", FolderReadState::Absent);
        let (kind, fields) = fields_of(&AgentEvent::HarnessImageFolderRead {
            read: Box::new(read.clone()),
        })
        .expect("a frame");
        assert_eq!(kind, EventKind::AgentImageFolderRead);
        let [("harness_image_folder", FieldValue::String(record))] = fields.as_slice() else {
            panic!("one field: {fields:?}");
        };
        let record: serde_json::Value = serde_json::from_str(record).expect("JSON");
        assert_eq!(record, read.record());
        assert_eq!(record["state"], "absent");
    }

    /// Spec 17 §Harness sessions · the session's frame carries `harness_session` alone, a
    /// compact JSON object with exactly `schema` and `session_id`; the task, attempt and
    /// iteration are stamped like every agent frame's.
    #[test]
    fn a_session_rides_its_own_frame_with_exactly_two_keys() {
        let session = nika_kernel::ai::harness::HarnessSession::new("01JD7-agy");
        let event = AgentEvent::HarnessSessionOpened { session };
        let (kind, fields) = fields_of(&event).expect("a frame");
        assert_eq!(kind, EventKind::AgentSessionOpened);
        let [("harness_session", FieldValue::String(record))] = fields.as_slice() else {
            panic!("one field: {fields:?}");
        };
        assert_eq!(
            record, r#"{"schema":"nika/harness-session@1","session_id":"01JD7-agy"}"#,
            "compact JSON text, its two keys only"
        );
    }

    /// A session whose application answered `initialize` carries, beside its two-key record,
    /// how it named itself (`access_adapter`), as a completed task's terminal does: a member
    /// its answer did not carry is `null`.
    #[test]
    fn a_session_names_the_adapter_beside_its_record() {
        use nika_kernel::ai::harness::{AgentInfo, HarnessSession};
        for (info, adapter) in [
            (
                AgentInfo::new(
                    Some("Antigravity ACP Server".to_owned()),
                    Some("1.5.29".to_owned()),
                ),
                r#"{"name":"Antigravity ACP Server","schema":"nika/access-adapter@1","version":"1.5.29"}"#,
            ),
            (
                AgentInfo::new(None, None),
                r#"{"name":null,"schema":"nika/access-adapter@1","version":null}"#,
            ),
        ] {
            let session = HarnessSession::new("01JD7-agy").with_agent_info(Some(info));
            let event = AgentEvent::HarnessSessionOpened { session };
            let (kind, fields) = fields_of(&event).expect("a frame");
            assert_eq!(kind, EventKind::AgentSessionOpened);
            let [
                ("harness_session", FieldValue::String(record)),
                ("access_adapter", FieldValue::String(named)),
            ] = fields.as_slice()
            else {
                panic!("two fields: {fields:?}");
            };
            assert_eq!(
                record,
                r#"{"schema":"nika/harness-session@1","session_id":"01JD7-agy"}"#
            );
            assert_eq!(named, adapter);
        }
    }

    /// Spec 17 §Harness image requests · a request's frame carries its record whole under
    /// `harness_image_request`, one compact JSON text, and nothing else of its own; emitted, it
    /// comes right after its call's row, with the same task and attempt and the same call id.
    #[test]
    fn an_image_request_rides_its_own_frame_after_its_row() {
        use nika_kernel::ai::harness::{HarnessImageRequest, ImageRequestRecognizer};
        let AgentEvent::HarnessToolCallObserved { call: row } = call(7) else {
            panic!("a row");
        };
        let recognizer = ImageRequestRecognizer::AntigravityImageSubagent;
        let mut request = HarnessImageRequest::new(&row, recognizer);
        request.set_prompt("a red paper boat", ["draw a red paper boat"]);
        let event = AgentEvent::HarnessImageRequestObserved {
            request: Box::new(request.clone()),
        };
        let (kind, fields) = fields_of(&event).expect("a frame");
        assert_eq!(kind, EventKind::AgentImageRequestObserved);
        let [("harness_image_request", FieldValue::String(text))] = fields.as_slice() else {
            panic!("one field: {fields:?}");
        };
        assert_eq!(text, &request.record().to_string(), "the compact record");
        let record: serde_json::Value = serde_json::from_str(text).expect("JSON");
        assert_eq!(
            (
                record["tool_call_id"].clone(),
                record["in_sent_prompt"].clone()
            ),
            (serde_json::json!("call-7"), serde_json::json!(true))
        );

        let row = AgentEvent::HarnessToolCallObserved { call: row };
        let stamped = [row, event].map(|event| StampedAgentEvent {
            attempt: 2,
            iteration: None,
            event,
        });
        let mut sink = crate::VecSink::new();
        emit_agent_events(
            "seat",
            &stamped,
            &mut crate::DeterministicStamper::new(),
            &mut sink,
        );
        let frames = sink.into_events();
        let kinds: Vec<EventKind> = frames.iter().map(|f| f.kind).collect();
        assert_eq!(
            kinds,
            [
                EventKind::AgentToolCallObserved,
                EventKind::AgentImageRequestObserved
            ]
        );
        for frame in &frames {
            assert_eq!(
                (frame.str_field("task"), frame.int_field("attempt")),
                (Some("seat"), Some(2))
            );
        }
        assert_eq!(
            frames[1].str_field("harness_image_request"),
            Some(text.as_str())
        );
    }

    #[test]
    fn a_store_answer_settles_its_receipt_and_a_missing_one_stays_unconfirmed() {
        let mut image = nika_kernel::ai::harness::HarnessImage::new("image-1");
        image.received_bytes = Some(8);
        let observed = AgentEvent::HarnessImageObserved { image };
        let stored = |stored| AgentEvent::HarnessImageStored {
            tool_call_id: "image-1".into(),
            stored,
        };
        let blob = nika_kernel::BlobMetadata::new("blake3:ab", "image/png", 8);
        for (answer, storage) in [
            (Some(stored(Ok(blob))), "stored"),
            (Some(stored(Err("refused".into()))), "failed"),
            (None, "unconfirmed"),
        ] {
            let buffer = BufferingObserver::new();
            buffer.on_event(&observed);
            if let Some(answer) = &answer {
                buffer.on_event(answer);
            }
            assert_eq!(buffer.len(), 1, "one row per image");
            let events = stamp_attempts(buffer.into_events(), &[]);
            assert_eq!(image_rows(&events)[0]["image"]["storage"], storage);
        }
        let orphan = BufferingObserver::new();
        orphan.on_event(&stored(Err("late".into())));
        let events = stamp_attempts(orphan.into_events(), &[]);
        assert!(
            image_rows(&events).is_empty(),
            "an answer never invents a receipt"
        );
    }

    #[test]
    fn reported_image_activity_forbids_replay_even_for_a_non_connection_error() {
        let buffer = BufferingObserver::new();
        buffer.on_event(&AgentEvent::HarnessImageActivity {
            tool_call_id: "image-1".into(),
        });
        let mut error = nika_verb_agent::VerbAgentError::Inference {
            source: nika_kernel::provider::ProviderError::Api {
                status: 503,
                message: "wire ended".into(),
            },
            spend: Box::default(),
        };
        assert!(
            buffer.block_connection_replay(&mut error),
            "explicit retry codes cannot erase observed activity"
        );
    }

    /// A connection failure as the provider registry returns a dispatched call's error:
    /// wrapped with its cost observation (`ProviderError::Observed`).
    fn observed_connection() -> nika_verb_agent::VerbAgentError {
        nika_verb_agent::VerbAgentError::Inference {
            source: nika_kernel::provider::ProviderError::Connection {
                reason: "http://127.0.0.1:1: connection closed before the response completed"
                    .to_owned(),
            }
            .with_inference_calls(vec![nika_types::cost::InferenceCall::new()]),
            spend: Box::default(),
        }
    }

    /// A completed tool vetoes the task replay of an observed connection failure, and the
    /// typed cause says so (the wrapper once hid the cause and the task was replayed).
    #[test]
    fn an_observed_connection_failure_after_a_tool_vetoes_task_replay() {
        let buffer = BufferingObserver::new();
        buffer.on_event(&AgentEvent::ToolCompleted {
            turn: 1,
            name: "nika:write".to_owned(),
            is_error: false,
        });
        let mut error = observed_connection();
        assert!(
            matches!(
                &error,
                nika_verb_agent::VerbAgentError::Inference {
                    source: nika_kernel::provider::ProviderError::Observed { .. },
                    ..
                }
            ),
            "the case exercises the observation wrapper"
        );
        assert!(buffer.block_connection_replay(&mut error));
        assert!(
            matches!(
                &error,
                nika_verb_agent::VerbAgentError::Inference {
                    source: nika_kernel::provider::ProviderError::Observed { calls, .. },
                    ..
                } if calls.len() == 1
            ),
            "the veto preserves the dispatched call's cost observation"
        );
        assert!(
            error
                .to_string()
                .contains("automatic task replay is suppressed"),
            "{error}"
        );
    }

    /// Without a completed tool the same observed failure stays retryable, unchanged.
    #[test]
    fn an_observed_connection_failure_without_tools_stays_retryable() {
        let buffer = BufferingObserver::new();
        let mut error = observed_connection();
        assert!(!buffer.block_connection_replay(&mut error));
        assert!(
            !error
                .to_string()
                .contains("automatic task replay is suppressed"),
            "{error}"
        );
    }

    /// Spec 17 §Harness image requests · an image request is an effect: with no image after it,
    /// recorded right after its row or left out with a row past the bound, it vetoes the replay
    /// of a failure that would otherwise be retried, and leaves the failure's words as they are.
    /// A row alone vetoes nothing.
    #[test]
    fn an_image_request_vetoes_replay_recorded_or_left_out() {
        let recorded = BufferingObserver::new();
        recorded.on_event(&call(1));
        recorded.on_event(&request_of(1));
        let left_out = BufferingObserver::new();
        for n in 0..=TOOL_CALLS_RECORDED {
            left_out.on_event(&call(n));
        }
        left_out.on_event(&request_of(TOOL_CALLS_RECORDED));
        for (case, buffer) in [("recorded", recorded), ("left out", left_out)] {
            let mut error = observed_connection();
            let before = error.to_string();
            assert!(buffer.block_connection_replay(&mut error), "{case}");
            assert_eq!(
                error.to_string(),
                before,
                "{case}: the failure keeps its words"
            );
        }
        let rows_only = BufferingObserver::new();
        rows_only.on_event(&call(1));
        assert!(!rows_only.block_connection_replay(&mut observed_connection()));
    }

    /// A reported call, as the verb hands it to the buffer.
    fn call(n: usize) -> AgentEvent {
        let mut call = nika_kernel::ai::harness::HarnessToolCall::new(&format!("call-{n}"));
        call.set_status("completed");
        AgentEvent::HarnessToolCallObserved {
            call: Box::new(call),
        }
    }

    /// Past the bound, the buffer keeps no more rows: one marker counts the calls it left out,
    /// whatever else arrives between them.
    #[test]
    fn the_buffer_keeps_the_bound_and_counts_the_rest() {
        let buffer = BufferingObserver::new();
        for n in 0..300 {
            buffer.on_event(&call(n));
            if n == 280 {
                buffer.on_event(&AgentEvent::GateAnswerSpent);
            }
        }
        let events = buffer.into_events();
        let rows = (events.iter())
            .filter(|e| matches!(e, AgentEvent::HarnessToolCallObserved { .. }))
            .count();
        let counts: Vec<u64> = (events.iter())
            .filter_map(|e| match e {
                AgentEvent::HarnessToolCallsNotRecorded { count } => Some(*count),
                _ => None,
            })
            .collect();
        assert_eq!((rows, counts), (TOOL_CALLS_RECORDED, vec![44]));
        assert_eq!(
            events.len(),
            TOOL_CALLS_RECORDED + 2,
            "the rows, the count, the other event"
        );
    }

    /// A `for_each` task's items each have their own buffer, under the bound alone; the task's
    /// frames still hold 256 rows, then one row counting the rest, stamped with the first call
    /// it counts.
    #[test]
    fn the_emission_bounds_a_task_across_its_item_buffers() {
        let item = |iteration: u32| {
            (0..200).map(move |n| StampedAgentEvent {
                attempt: 1,
                iteration: Some(iteration),
                event: call(n),
            })
        };
        let events: Vec<_> = item(0).chain(item(1)).collect();
        let mut sink = crate::VecSink::new();
        emit_agent_events(
            "fan",
            &events,
            &mut crate::DeterministicStamper::new(),
            &mut sink,
        );
        let frames = sink.into_events();
        assert!(
            frames
                .iter()
                .all(|f| f.kind == EventKind::AgentToolCallObserved)
        );
        assert_eq!(frames.len(), TOOL_CALLS_RECORDED + 1);
        let last = frames.last().expect("the count row");
        assert_eq!(last.int_field("harness_tool_calls_not_recorded"), Some(144));
        assert_eq!(last.str_field("harness_tool_call"), None);
        assert_eq!(
            (last.int_field("attempt"), last.int_field("iteration")),
            (Some(1), Some(1))
        );
        let kept_last = &frames[TOOL_CALLS_RECORDED - 1];
        assert_eq!(
            kept_last.int_field("iteration"),
            Some(1),
            "item 1's 56th call is the last kept"
        );
    }

    /// The image request of `call(n)`, as the verb hands it to the buffer right after its row.
    fn request_of(n: usize) -> AgentEvent {
        use nika_kernel::ai::harness::{HarnessImageRequest, ImageRequestRecognizer};
        let AgentEvent::HarnessToolCallObserved { call: row } = call(n) else {
            panic!("a row");
        };
        let recognizer = ImageRequestRecognizer::CodexImageGeneration;
        let mut request = HarnessImageRequest::new(&row, recognizer);
        request.set_prompt("a red paper boat", std::iter::empty());
        AgentEvent::HarnessImageRequestObserved {
            request: Box::new(request),
        }
    }

    /// The ids of the requests among `events`, in order.
    fn request_ids(events: &[AgentEvent]) -> Vec<String> {
        (events.iter())
            .filter_map(|event| match event {
                AgentEvent::HarnessImageRequestObserved { request } => {
                    Some(request.tool_call_id().to_owned())
                }
                _ => None,
            })
            .collect()
    }

    /// A request is kept only right after its call's row: past the bound the row is counted and
    /// its request dropped, uncounted; a request after another call's row, or after any other
    /// event, has no row and is dropped too.
    #[test]
    fn the_buffer_keeps_a_request_only_right_after_its_row() {
        let buffer = BufferingObserver::new();
        for n in 0..=TOOL_CALLS_RECORDED {
            buffer.on_event(&call(n));
            buffer.on_event(&request_of(n));
        }
        let events = buffer.into_events();
        let ids = request_ids(&events);
        assert_eq!(ids.len(), TOOL_CALLS_RECORDED);
        assert_eq!(ids.last().map(String::as_str), Some("call-255"));
        assert_eq!(
            events.last(),
            Some(&AgentEvent::HarnessToolCallsNotRecorded { count: 1 }),
            "the row left out is counted, its request is not"
        );

        let buffer = BufferingObserver::new();
        buffer.on_event(&call(1));
        buffer.on_event(&request_of(2));
        buffer.on_event(&call(3));
        buffer.on_event(&AgentEvent::GateAnswerSpent);
        buffer.on_event(&request_of(3));
        assert_eq!(request_ids(&buffer.into_events()), Vec::<String>::new());
    }

    /// Spec 17 §Harness image requests · the engine's own record of a call of its tool
    /// (`nika.draw`) follows no row, and is kept wherever it falls, past the rows' bound too;
    /// it still vetoes a replay.
    #[test]
    fn the_buffer_keeps_an_engine_served_record_without_a_row() {
        use nika_kernel::ai::harness::HarnessImageRequest;
        let served = || AgentEvent::HarnessImageRequestObserved {
            request: Box::new(HarnessImageRequest::served("nika-draw-1")),
        };
        let buffer = BufferingObserver::new();
        buffer.on_event(&AgentEvent::GateAnswerSpent);
        buffer.on_event(&served());
        for n in 0..=TOOL_CALLS_RECORDED {
            buffer.on_event(&call(n));
        }
        buffer.on_event(&served());
        let events = buffer.into_events();
        assert_eq!(request_ids(&events), vec!["nika-draw-1", "nika-draw-1"]);
    }

    /// Across a task's item buffers, each request follows its row into the trace; a row past
    /// the task's bound takes its request with it, and the count of the rows left out counts
    /// rows only.
    #[test]
    fn the_emission_leaves_out_the_request_of_a_row_past_the_bound() {
        let item = |iteration: u32| {
            (0..200)
                .flat_map(|n| [call(n), request_of(n)])
                .map(move |event| StampedAgentEvent {
                    attempt: 1,
                    iteration: Some(iteration),
                    event,
                })
        };
        let events: Vec<_> = item(0).chain(item(1)).collect();
        let mut sink = crate::VecSink::new();
        emit_agent_events(
            "fan",
            &events,
            &mut crate::DeterministicStamper::new(),
            &mut sink,
        );
        let frames = sink.into_events();
        assert_eq!(frames.len(), 2 * TOOL_CALLS_RECORDED + 1);
        let id = |frame: &nika_event::Event, field: &str| -> serde_json::Value {
            let text = frame.str_field(field).expect("a record");
            let record: serde_json::Value = serde_json::from_str(text).expect("JSON");
            record["tool_call_id"].clone()
        };
        for pair in frames[..2 * TOOL_CALLS_RECORDED].chunks(2) {
            let [row, request] = pair else {
                panic!("a row and its request");
            };
            assert_eq!(
                (row.kind, request.kind),
                (
                    EventKind::AgentToolCallObserved,
                    EventKind::AgentImageRequestObserved
                )
            );
            assert_eq!(
                id(row, "harness_tool_call"),
                id(request, "harness_image_request")
            );
            assert_eq!(row.int_field("iteration"), request.int_field("iteration"));
        }
        let last = frames.last().expect("the count row");
        assert_eq!(last.int_field("harness_tool_calls_not_recorded"), Some(144));
    }

    /// Two items of a `for_each` task whose seats both name their call `call_0`: each ask's
    /// decision and each call's row carry the task, the attempt and the item, so the pairs join
    /// by (attempt, iteration, id) and never across items.
    #[test]
    fn two_items_naming_the_same_call_never_join_across() {
        let item = |iteration: u32| {
            let mut asked = nika_kernel::ai::harness::HarnessToolCall::new("call_0");
            asked.set_kind("execute");
            asked.set_title(&format!("git push item {iteration}"));
            asked.mark_asked();
            [
                AgentEvent::PermissionJudged {
                    plane: "exec",
                    gate: format!("execute · git push item {iteration}"),
                    decision: if iteration == 0 { "allow" } else { "deny" },
                    why: "permits.exec".to_owned(),
                    tool_call_id: Some("call_0".to_owned()),
                },
                AgentEvent::HarnessToolCallObserved {
                    call: Box::new(asked),
                },
            ]
            .map(|event| StampedAgentEvent {
                attempt: 1,
                iteration: Some(iteration),
                event,
            })
        };
        let events: Vec<_> = item(0).into_iter().chain(item(1)).collect();
        let mut sink = crate::VecSink::new();
        emit_agent_events(
            "fan",
            &events,
            &mut crate::DeterministicStamper::new(),
            &mut sink,
        );
        let frames = sink.into_events();
        let key = |f: &nika_event::Event| {
            (
                f.str_field("task").map(str::to_owned),
                f.int_field("attempt"),
                f.int_field("iteration"),
            )
        };
        let decisions: Vec<_> = (frames.iter())
            .filter(|f| f.kind == EventKind::PermitChecked)
            .collect();
        let rows: Vec<_> = (frames.iter())
            .filter(|f| f.kind == EventKind::AgentToolCallObserved)
            .collect();
        assert_eq!((decisions.len(), rows.len()), (2, 2));
        for (decision, row) in decisions.iter().zip(&rows) {
            assert_eq!(
                key(decision),
                key(row),
                "a decision and its row share their keys"
            );
            assert_eq!(decision.str_field("tool_call_id"), Some("call_0"));
            let call: serde_json::Value =
                serde_json::from_str(row.str_field("harness_tool_call").expect("a row"))
                    .expect("JSON");
            assert_eq!(call["tool_call_id"], "call_0");
        }
        assert_ne!(
            key(decisions[0]),
            key(decisions[1]),
            "the two items' decisions differ by their item"
        );
        assert_eq!(
            (
                decisions[0].int_field("iteration"),
                decisions[1].int_field("iteration")
            ),
            (Some(0), Some(1))
        );
    }
}
