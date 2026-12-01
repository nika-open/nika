// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The stop the runtime asks of a seat's turn when the task's `timeout:` expires
//! ([`AgentInput::seat_stop`]), instead of dropping the session and the turn with it.
//!
//! The seat path carries the stop on its session request; the runtime asks it and keeps polling
//! this task for a bounded grace ([`nika_kernel::ai::harness::HarnessStop::GRACE`]). From the
//! moment it is asked:
//!
//! - no ask is judged any more: each one the session hands over is journaled `deny` on the
//!   plane it would have exercised and its reply dropped, so the harness hears `cancelled` and
//!   nothing is granted; an operator's bound verdict is not spent on it;
//! - no repair prompt is sent: a first turn that ends with its lane open drops the lane, and
//!   the session's terminal beat is waited for, so the session is closed before it is dropped;
//! - the terminal turn is never a value: the task fails with the turn's normal failure,
//!   [`VerbAgentError::HarnessStopped`], carrying the agent's stop reason and every message the
//!   turn received, or [`UNANSWERED`] when the agent did not end its turn within the stop
//!   bound. During a repair turn the repair's failure keeps the first turn's message instead
//!   (`harness_repair`); an answer already settled when the stop came, its session still
//!   closing, fails the same way with that answer's text (`harness_path::settle`). The runtime
//!   turns either into the task's timeout failure, which keeps the text as its partial output;
//! - no session opens: an attempt that starts once the stop was asked (a `retry:` after a
//!   backoff the timer fired in) fails at once, [`VerbAgentError::HarnessStoppedBeforeTurn`],
//!   with no text and no stop reason, before anything reaches the seat; a session that fails
//!   under the asked stop before any sign of a prompt came back (the ACP client's refusal to
//!   write its first prompt, or a session that failed once it was written) fails the same way,
//!   never as the seat's own failure.

use nika_cap::HarnessGate;
use nika_kernel::ai::harness::HarnessOutcome;

use crate::{AgentEvent, AgentInput, VerbAgentError};

/// The stop reason of a stopped turn the agent did not end within the stop bound: no word of
/// the agent's, and no protocol word.
pub(crate) const UNANSWERED: &str = "unanswered";

/// Whether the runtime asked the seat's turn to stop.
pub(crate) fn asked(input: &AgentInput) -> bool {
    (input.seat_stop.as_ref()).is_some_and(nika_kernel::ai::harness::HarnessStop::is_requested)
}

/// The failure a turn stopped at the runtime's request is: the turn's own, with its text.
pub(crate) fn stopped(outcome: &HarnessOutcome) -> VerbAgentError {
    let stop_reason = (outcome.stop_reason.as_ref()).map_or(UNANSWERED, |stop| stop.as_str());
    VerbAgentError::HarnessStopped {
        stop_reason: stop_reason.to_owned(),
        partial_output: outcome.output.clone(),
        spend: Box::default(),
    }
}

/// The failure of an attempt stopped before its turn: one that would open a session once the stop
/// was asked, or a session that failed under the asked stop before any sign of a prompt came
/// back.
pub(crate) fn before_the_turn() -> VerbAgentError {
    VerbAgentError::HarnessStoppedBeforeTurn {
        spend: Box::default(),
    }
}

/// Why an ask handed over after the stop is refused: what the verb guarantees on any backend, a
/// refusal with its reply dropped, which the kernel's contract reads as a deny.
const AFTER_THE_STOP: &str = "a permission asked after the seat's stop was asked is refused, its \
                              reply dropped (the ACP client answers it `cancelled`): nothing is \
                              granted once the stop is asked";

/// The witness of an ask handed over after the stop: refused on the plane the judge names,
/// never judged against the grants and never granted.
pub(crate) fn refused_ask(
    gate: String,
    judged: &HarnessGate,
    tool_call_id: Option<&str>,
) -> AgentEvent {
    refused(gate, judged, AFTER_THE_STOP, tool_call_id)
}

/// The witness of an ask refused without being judged against the grants, for `why`: `deny` on
/// the plane the judge names, with the id of the tool call the ask was about.
pub(crate) fn refused(
    gate: String,
    judged: &HarnessGate,
    why: &str,
    tool_call_id: Option<&str>,
) -> AgentEvent {
    let plane = match *judged {
        HarnessGate::Inside { plane, .. } | HarnessGate::Outside { plane, .. } => plane,
    };
    AgentEvent::PermissionJudged {
        plane,
        gate,
        decision: "deny",
        why: why.to_owned(),
        tool_call_id: tool_call_id.map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_kernel::ai::harness::{HarnessStop, HarnessStopReason};

    /// A stop is asked only through the input's own stop, once the runtime asked it.
    #[test]
    fn a_stop_is_asked_only_once_the_runtime_asked_it() {
        let mut input = AgentInput::new("p");
        assert!(!asked(&input), "no stop carried");
        let stop = HarnessStop::new();
        input.seat_stop = Some(stop.clone());
        assert!(!asked(&input), "carried, not asked");
        let _ = stop.request();
        assert!(asked(&input));
    }

    /// The stopped turn keeps the agent's word and its whole text; a turn the agent did not end
    /// reads `unanswered`, never a protocol word.
    #[test]
    fn a_stopped_turn_keeps_its_word_and_its_text() {
        let answered =
            HarnessOutcome::new("first. second").with_stop_reason(HarnessStopReason::Cancelled);
        let unanswered = HarnessOutcome::new("first.");
        for (outcome, word, text) in [
            (answered, "cancelled", "first. second"),
            (unanswered, UNANSWERED, "first."),
        ] {
            match stopped(&outcome) {
                VerbAgentError::HarnessStopped {
                    stop_reason,
                    partial_output,
                    ..
                } => assert_eq!(
                    (stop_reason.as_str(), partial_output.as_str()),
                    (word, text)
                ),
                other => panic!("a stopped turn is HarnessStopped: {other:?}"),
            }
        }
        assert_ne!(HarnessStopReason::parse(UNANSWERED).as_str(), "cancelled");
    }
}
