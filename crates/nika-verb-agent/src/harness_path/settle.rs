// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A task settled at its turn's end is read on to the session's terminal beat before it
//! returns: an answer (a `schema:` it met at once, or a backend that ended the repair turn
//! open) or a failure (a turn that ended without completing, a selection it moved, a token
//! budget the repair would exceed). The backend closes the session after the turn
//! (`session/close`, bounded by
//! [`HarnessStop::CLOSE_BOUND`](nika_kernel::ai::harness::HarnessStop::CLOSE_BOUND)) and only
//! then completes, while dropping the stream ends the session's process group. Returning at the
//! turn's end would drop the stream first, and the close would reach an adapter already ended.
//!
//! While it reads on:
//!
//! - a failure or an end of the stream returns what was settled: a close that fails or comes
//!   late is never the task's failure;
//! - an ask is never judged against the grants and never granted, since the task is settled:
//!   its lane is dropped, which the kernel's contract reads as a deny (the ACP client answers
//!   it `cancelled`), and it is journaled `deny` in words that say it came after the turn
//!   ([`AFTER_THE_TURN`](crate::harness_path::settle::AFTER_THE_TURN)), as is, in its own
//!   words ([`REFUSED_AFTER_THE_TURN`](crate::harness_path::settle::REFUSED_AFTER_THE_TURN)), a
//!   permission the backend refused itself during the close. An ask the backend hands over once the session
//!   closes ([`HarnessEvent::SessionClosing`]) goes the same way when the task is settled at
//!   its terminal beat instead (a task without `schema:`, a repair turn), and counts as no
//!   sign of a prompted turn;
//! - what the read of the seat's session folder found, and each image it took, are kept as
//!   during the turn: the folder is read once the last turn ended, before the session closes
//!   (spec 02 §Harness images), so a task settled at its turn's end meets them here;
//! - a call of the engine's image tool (`images.draw:`) is refused as one after the turn, its
//!   record written and nothing drawn;
//! - anything else the session sends is passed over;
//! - a stop the runtime asks before the terminal beat still holds: the task returns no value
//!   and fails with the turn's stopped failure, whose `partial_output` is the settled turn's
//!   whole text ([`on_stop`](crate::harness_path::settle::on_stop)); a settled failure stays
//!   the task's failure.

use nika_cap::judge_harness_ask;
use nika_kernel::ai::harness::{
    FollowUpReply, HarnessEvent, HarnessEventStream, HarnessOutcome, HarnessStopReason,
};

use super::{Session, asked, gate_label, noticed, refused_call_witness};
use crate::harness_images::HarnessRun;
use crate::{AgentInput, AgentObserver, AgentOutput, VerbAgentError};

/// Why a permission asked after the turn ended is refused: what the verb guarantees on any
/// backend, a refusal with its reply dropped, which the kernel's contract reads as a deny.
pub(super) const AFTER_THE_TURN: &str = "a permission asked after the turn ended is refused, \
                                         its reply dropped: nothing is granted once the task's \
                                         turn is over";

/// Why a permission the backend refused itself after the turn ended is journaled refused: the
/// verb saw only the backend's report of its refusal, never the ask.
pub(super) const REFUSED_AFTER_THE_TURN: &str = "a permission asked after the turn ended was \
                                                 refused by the backend itself: nothing is \
                                                 granted once the task's turn is over";

impl Session<'_> {
    /// What a turn's end settles: the task's value or its failure, which then waits for the
    /// session's terminal beat, or `None` once a repair prompt went out on its lane.
    pub(super) fn settled(
        &mut self,
        outcome: HarnessOutcome,
        follow_up: FollowUpReply,
        observer: &dyn AgentObserver,
    ) -> Option<Result<AgentOutput, VerbAgentError>> {
        // Kept for the session's spend: a backend that writes no repair hands it back.
        let first = outcome.clone();
        let settled = super::turn_output(outcome, self.input, self.typed, &self.repair)
            .and_then(|ended| self.repair.ended(ended, follow_up, observer))
            .transpose();
        if settled.is_none() {
            self.spent.repaired(first);
        }
        settled
    }

    /// Read on from what was settled at the turn's end to the session's terminal beat, then
    /// return it, or `on_stop` instead of a value once the runtime asked the stop (see the
    /// module documentation).
    pub(super) async fn settle(
        &mut self,
        stream: &mut HarnessEventStream,
        settled: Result<AgentOutput, VerbAgentError>,
        on_stop: VerbAgentError,
        observer: &dyn AgentObserver,
    ) -> Result<HarnessRun, VerbAgentError> {
        // The task is settled: a call of the engine's image tool now comes after its last turn,
        // and is refused, its record written.
        self.closing = true;
        loop {
            match self.next_event(stream, observer).await? {
                Some(Ok(
                    ask @ (HarnessEvent::PermissionAsked { .. }
                    | HarnessEvent::EscalationAsked { .. }),
                )) => refuse_after_the_turn(ask, self.input, observer),
                Some(Ok(HarnessEvent::ClientCallRefused { method })) => {
                    observer.on_event(&refused_call_witness(method, true));
                }
                Some(Ok(HarnessEvent::Notice { notice })) => observer.on_event(&noticed(notice)),
                Some(Ok(HarnessEvent::ImageFolderRead { read })) => {
                    self.folder_read(*read, observer)?;
                }
                Some(Ok(HarnessEvent::ImageObserved { image })) => {
                    self.image(*image, observer).await?;
                }
                Some(Ok(HarnessEvent::Completed { outcome })) => {
                    self.spent.turn(&outcome, self.input);
                    break;
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => break,
            }
        }
        let output = settled?;
        if crate::harness_stop::asked(self.input) {
            return Err(on_stop);
        }
        Ok(self.run(output))
    }
}

/// The failure of a settled turn whose task the runtime stopped before its session completed:
/// the turn's own word (a backend that reported none completed it, `end_turn`) and its whole
/// text.
pub(super) fn on_stop(outcome: &HarnessOutcome) -> VerbAgentError {
    let stop_reason = (outcome.stop_reason.as_ref()).map_or_else(
        || HarnessStopReason::EndTurn.as_str().to_owned(),
        |stop| stop.as_str().to_owned(),
    );
    VerbAgentError::HarnessStopped {
        stop_reason,
        partial_output: outcome.output.clone(),
        spend: Box::default(),
    }
}

/// An ask handed over after the turn: its lane drops, so the harness hears `cancelled`, and its
/// witness is refused on the plane the judge names, never judged against the grants and never
/// granted.
pub(super) fn refuse_after_the_turn(
    ask: HarnessEvent,
    input: &AgentInput,
    observer: &dyn AgentObserver,
) {
    let Some((facts, _question, reply)) = asked(ask) else {
        return;
    };
    let tool_call_id = reply.tool_call_id().map(str::to_owned);
    drop(reply);
    let judged = judge_harness_ask(&facts, input.permits.as_ref());
    let gate = gate_label(&facts);
    let refused =
        crate::harness_stop::refused(gate, &judged, AFTER_THE_TURN, tool_call_id.as_deref());
    observer.on_event(&refused);
}
