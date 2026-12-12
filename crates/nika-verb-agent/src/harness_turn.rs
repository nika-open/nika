// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a seat's turn said about itself, judged before its value is: how it ended, the counts,
//! context and cost its adapter reported, the model it reported having answered with, and the
//! last message, which is the value of a task without `schema:` and what a `schema:` judges.
//!
//! - `end_turn` completes, and so does a backend that reports no stop reason. `max_tokens` is a
//!   cut final message (`NIKA-AGENT-006`). `refusal`, `max_turn_requests`, `cancelled` and a
//!   word this engine does not know fail the task (`NIKA-INFER-001`) with the text received.
//!   This path sends `session/cancel` only when the runtime stops the turn at the task's
//!   `timeout:` (`harness_stop`), which judges that turn before this does. Otherwise it refuses
//!   a request with the harness's first `reject_once`, after which the harness lets the agent
//!   go on or ends the turn, as that option does. So a turn that ends `cancelled` here was
//!   called off by the harness, on its own or after such a refusal, or stopped on a request
//!   Nika could only cancel because no way to refuse it was offered: not finished.
//! - The counts are the adapter's (`adapter_prompt_result`); the budget weighs them as it
//!   weighs a native turn. No counts, or counts whose weight overflows a count, is unknown: the
//!   task's tokens stay unknown, and a declared `max_tokens_total` reads `unjudged`.
//! - The configured model, the transmitted one and the requested one are the selection's; the
//!   model the adapter reported for its answer is the responder, with its own evidence.
//! - A task that fails after a prompt went out keeps what the adapter reported of its prompts
//!   (`AgentEvent::HarnessTurnFailed`): a turn stopped, a turn the adapter failed with or
//!   without counts, a schema missed after the repair, a repair refused by the token budget,
//!   images that could not be delivered, a turn paused at the permission gate (`NIKA-1806`,
//!   whose ask shows its prompt went out). The counts are read as a completed turn's are, and
//!   the two prompts of a repair add up as a repaired output's do. A turn that was prompted
//!   and reported nothing is one call of unknown counts; a task whose session failed before
//!   any prompt went out reports no call. For a turn that met an unavailable harness (a lost
//!   sign-in) the rule is: a lost sign-in counts no call unless the seat reported output with
//!   it (`TokenUsage::shows_output`); then it keeps its counts and counts one call. A repair
//!   prompt that met one without output adds nothing to the answered first prompt, which is
//!   reported alone. A terminal turn equal to the first is the first handed back, the repair
//!   prompt never written (a stop the backend saw before it wrote it), and is not counted again.

use nika_kernel::ai::harness::{
    AdapterReport, HarnessOutcome, HarnessStopReason, ModelProvenance, TokenUsage,
};

use crate::{AgentEvent, AgentInput, AgentOutput, SeatReport, VerbAgentError};

/// The source of counts a backend reported without naming the report they came from.
const UNNAMED_REPORT: &str = "harness_reported";

/// The failure a seat's stop reason is, or `None` when the turn completed.
pub(crate) fn stopped(outcome: &HarnessOutcome) -> Option<VerbAgentError> {
    let stop = outcome.stop_reason.as_ref()?;
    match stop {
        HarnessStopReason::EndTurn => None,
        HarnessStopReason::MaxTokens => Some(VerbAgentError::FinalCut {
            partial_output: outcome.output.clone(),
            stop_reason: stop.as_str().to_owned(),
            spend: Box::default(),
        }),
        _ => Some(VerbAgentError::HarnessStopped {
            stop_reason: stop.as_str().to_owned(),
            partial_output: outcome.output.clone(),
            spend: Box::default(),
        }),
    }
}

/// The seat's report of a completed turn.
pub(crate) fn report(outcome: &HarnessOutcome, input: &AgentInput) -> SeatReport {
    let mut seat = SeatReport::new();
    seat.stop_reason = outcome
        .stop_reason
        .as_ref()
        .map(|stop| stop.as_str().to_owned());
    // A backend that reports counts without naming their shape is still their reporter.
    seat.usage_source = outcome.usage.as_ref().map(|_| {
        outcome
            .usage_source
            .map_or(UNNAMED_REPORT, AdapterReport::as_str)
    });
    seat.token_ceiling = unjudged(input, seat.usage_source);
    seat.context = outcome.context;
    seat.cost_estimate.clone_from(&outcome.cost_estimate);
    seat.last_message.clone_from(&outcome.last_message);
    seat.notices = outcome.notices;
    seat.adapter = (outcome.agent_info.as_ref()).map(|info| {
        nika_types::access::AdapterIdentity::received(info.name.as_deref(), info.version.as_deref())
    });
    seat
}

/// The text a completed turn gives its task. Without a `schema:` it is the turn's last message,
/// the one a `schema:` would judge, and when the turn held several messages its whole text
/// stays beside it for the record (`seat.transcript`). With a `schema:` it is the whole text,
/// which the schema judges on its last message (`crate::harness_repair`).
pub(crate) fn value_of(whole: String, seat: &mut SeatReport, schema: bool) -> String {
    match (&seat.last_message, schema) {
        (Some(last), false) => {
            let last = last.clone();
            seat.transcript = Some(whole);
            last
        }
        _ => whole,
    }
}

/// `unjudged` when the task declares a token ceiling the seat's missing counts cannot judge.
pub(crate) fn unjudged(input: &AgentInput, usage_source: Option<&str>) -> Option<&'static str> {
    (input.max_tokens_total.is_some() && usage_source.is_none())
        .then_some(SeatReport::CEILING_UNJUDGED)
}

/// The budget weight of the counts the seat reported, fresh input and output as a native
/// turn's ([`crate::turn::budget_weight`]), by checked arithmetic: `None` when the seat reported
/// none, when its cache reads exceed its input, or when the sum overflows a count. Unknown,
/// never a saturated number the ceiling would under-count.
pub(crate) fn weight_of(usage: Option<&TokenUsage>) -> Option<u64> {
    let usage = usage?;
    usage
        .input_tokens
        .checked_sub(usage.cache_read_tokens.unwrap_or(0))?
        .checked_add(usage.output_tokens)
}

/// The model the session confirmed and how, kept apart from the one the adapter reported for
/// its answer. A backend that fills no configured model reports its session model as the
/// observed one, which then stands for the configured model unless the adapter reported it.
pub(crate) fn configured(outcome: &HarnessOutcome) -> (Option<String>, Option<ModelProvenance>) {
    let selection = &outcome.selection;
    if selection.configured_model.is_some() {
        return (
            selection.configured_model.clone(),
            selection.configured_model_source,
        );
    }
    match outcome.observed_model_source {
        Some(ModelProvenance::AdapterUsageUpdate) => (None, None),
        source => (outcome.observed_model.clone(), source),
    }
}

/// The model the adapter reported having answered with, when it did.
pub(crate) fn attested(outcome: &HarnessOutcome) -> Option<String> {
    (outcome.observed_model_source == Some(ModelProvenance::AdapterUsageUpdate))
        .then(|| outcome.observed_model.clone())
        .flatten()
}

/// What one seat turn's adapter reported of it, as the record of a task that failed after it
/// carries it: the counts when they can be weighed, the seat's report without the turn's text,
/// and the model it reported.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TurnSpent {
    usage: Option<TokenUsage>,
    /// The counts the adapter reported show output ([`TokenUsage::shows_output`]), read before
    /// they are weighed.
    shows_output: bool,
    seat: SeatReport,
    model_reported: Option<String>,
    model_reported_source: Option<ModelProvenance>,
}

impl TurnSpent {
    /// A turn's outcome, read as a completed turn's output reads it: counts that cannot be
    /// weighed are no counts.
    pub(crate) fn of(outcome: &HarnessOutcome, input: &AgentInput) -> Self {
        let weighed = weight_of(outcome.usage.as_ref()).is_some();
        let mut seat = without_text(&report(outcome, input));
        if !weighed {
            seat.usage_source = None;
            seat.token_ceiling = unjudged(input, None);
        }
        Self {
            usage: outcome.usage.clone().filter(|_| weighed),
            shows_output: outcome.usage.as_ref().is_some_and(TokenUsage::shows_output),
            seat,
            model_reported: outcome.observed_model.clone(),
            model_reported_source: outcome.observed_model_source,
        }
    }

    /// The output of a turn that completed, when the task failed after it.
    pub(crate) fn of_output(output: &AgentOutput) -> Self {
        let seat = output.seat.as_ref().map(without_text).unwrap_or_default();
        Self {
            usage: seat.usage_source.map(|_| output.usage.clone()),
            shows_output: seat.usage_source.is_some() && output.usage.shows_output(),
            seat,
            model_reported: output.model_reported.clone(),
            model_reported_source: output.model_reported_source,
        }
    }

    /// A turn that was prompted and reported nothing of itself: unknown counts.
    fn unreported(input: &AgentInput) -> Self {
        let mut seat = SeatReport::new();
        seat.token_ceiling = unjudged(input, None);
        Self {
            usage: None,
            shows_output: false,
            seat,
            model_reported: None,
            model_reported_source: None,
        }
    }

    /// This turn, the session's second (a schema repair), counted with its `first`, by the
    /// law a repaired output is counted by: the counts add up only when both turns reported
    /// theirs and the sums fit a count, else they are unknown; the notices add up; the
    /// context, the estimate and the model are this turn's, or the first's when this one
    /// reported none.
    fn after(mut self, first: Self, input: &AgentInput) -> Self {
        self.seat.notices = self.seat.notices.saturating_add(first.seat.notices);
        let summed = match (self.usage.take(), first.usage) {
            (Some(mut usage), Some(earlier))
                if crate::harness_repair::adds_up(&usage, &earlier) =>
            {
                usage.absorb(&earlier);
                weight_of(Some(&usage)).map(|_| usage)
            }
            _ => None,
        };
        if summed.is_none() {
            self.seat.usage_source = None;
            self.seat.token_ceiling = unjudged(input, None);
        }
        self.usage = summed;
        self.seat.context = self.seat.context.or(first.seat.context);
        if self.seat.cost_estimate.is_none() {
            self.seat.cost_estimate = first.seat.cost_estimate;
        }
        if self.model_reported.is_none() {
            self.model_reported = first.model_reported;
            self.model_reported_source = first.model_reported_source;
        }
        self
    }

    /// The observer's event of a task that failed after this turn.
    pub(crate) fn event(self) -> AgentEvent {
        AgentEvent::HarnessTurnFailed {
            usage: self.usage,
            seat: Box::new(self.seat),
            model_reported: self.model_reported,
            model_reported_source: self.model_reported_source,
        }
    }
}

/// A seat's report without the turn's text: the failure carries the text.
fn without_text(seat: &SeatReport) -> SeatReport {
    let mut bare = SeatReport::new();
    bare.stop_reason.clone_from(&seat.stop_reason);
    bare.usage_source = seat.usage_source;
    bare.token_ceiling = seat.token_ceiling;
    bare.context = seat.context;
    bare.cost_estimate.clone_from(&seat.cost_estimate);
    bare.notices = seat.notices;
    bare
}

/// What one seat session's prompts reported as its beats are read, for the record of a task
/// that fails after one went out. A turn shows it was prompted by its outcome (a completed or
/// a failed one) or by a beat only a prompted turn sends: an answer chunk, an ask, an image.
/// A failure with no such sign of its turn had no prompt out: the backend failed before it,
/// or could not write it.
#[derive(Debug, Default)]
pub(crate) struct SessionSpent {
    /// The first turn, once the repair prompt went out after it.
    first: Option<TurnSpent>,
    /// The first turn's outcome, once the repair prompt went out after it: a backend that wrote
    /// no repair prompt (it saw the stop first) hands this very outcome back as its terminal
    /// beat, where a turn the prompt ran is a new one, whose counts and context grew.
    first_outcome: Option<HarnessOutcome>,
    /// The turn in flight, once it has an outcome.
    current: Option<TurnSpent>,
    /// The turn in flight sent a beat only a prompted turn sends.
    prompted: bool,
    /// The harness became unavailable during the turn in flight.
    unavailable: bool,
}

impl SessionSpent {
    /// A beat only a prompted turn sends.
    pub(crate) fn prompted(&mut self) {
        self.prompted = true;
    }

    /// No prompt of the session showed itself yet: no turn's outcome, no repair, and no beat only
    /// a prompted turn sends.
    pub(crate) fn unprompted(&self) -> bool {
        self.current.is_none() && self.first.is_none() && !self.prompted
    }

    /// The turn in flight's outcome, completed or failed. The first turn's outcome handed back
    /// after its repair prompt is no turn of its own: the backend never wrote that prompt, so
    /// the session ran one turn, already counted as the first.
    pub(crate) fn turn(&mut self, outcome: &HarnessOutcome, input: &AgentInput) {
        if self.first_outcome.as_ref() == Some(outcome) {
            self.current = None;
            self.prompted = false;
            return;
        }
        self.current = Some(TurnSpent::of(outcome, input));
        self.prompted = true;
    }

    /// The harness became unavailable during the turn in flight: a lost sign-in, as the ACP
    /// client reports it. A lost sign-in counts no call unless the seat reported output with
    /// it; then it keeps its counts and counts one call. So that turn adds nothing unless its
    /// outcome's counts show output; an answered first prompt still counts.
    pub(crate) fn unavailable(&mut self) {
        self.unavailable = true;
    }

    /// The repair prompt went out on the lane after the turn in flight, whose outcome was
    /// `first`: that turn is now the first.
    pub(crate) fn repaired(&mut self, first: HarnessOutcome) {
        self.first = self.current.take();
        self.first_outcome = Some(first);
        self.prompted = false;
    }

    /// The session's task failed, whatever with: what its prompts reported rides `observer`,
    /// once, unless no prompt went out. A turn that met an unavailable harness adds nothing
    /// unless its counts show output, so a task whose only prompt met it reports nothing, and
    /// a repair whose second prompt met it reports the first prompt alone; with output it
    /// counts as any failed turn does. A pause at the permission gate is read the same way:
    /// its ask is a beat only a prompted turn sends, and a turn asks before it has an outcome,
    /// so the paused attempt is one call of unknown counts (the attempt that runs when the
    /// person answers counts its own).
    pub(crate) fn failed(&mut self, input: &AgentInput, observer: &dyn crate::AgentObserver) {
        let current = match (self.current.take(), self.prompted) {
            (Some(turn), _) if !self.unavailable || turn.shows_output => Some(turn),
            (None, true) if !self.unavailable => Some(TurnSpent::unreported(input)),
            _ => None,
        };
        let spent = match (current, self.first.take()) {
            (Some(turn), Some(first)) => turn.after(first, input),
            (Some(turn), None) | (None, Some(turn)) => turn,
            (None, None) => return,
        };
        observer.on_event(&spent.event());
    }
}
