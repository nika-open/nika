// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The stop a session's consumer asks of its turn ([`HarnessRequest::stop`]), apart from
//! dropping the stream, which ends the session at once and loses the turn.
//!
//! The driver serves the stop from the moment it is about to write the session's first prompt
//! until it returns, however it returns ([`serving`](crate::client::stop::serving)). A stop
//! asked before that prompt is written sends none: the session is closed when the agent can
//! close one, and the stream fails with the driver's own refusal
//! ([`before_the_prompt`](crate::client::stop::before_the_prompt)), no turn having run. Seen
//! during a turn, the stop:
//!
//! - writes `session/cancel` once;
//! - answers every permission ask still pending on the wire with the protocol's `cancelled`
//!   outcome: never through the refusal rule, so a stop never selects an option. An answer
//!   the engine had already given is written first (the pump reads replies before the stop),
//!   so what the agent hears is what the engine decided; any answer that reaches the driver
//!   for an ask the stop answered is passed over;
//! - keeps reading for
//!   [`HarnessStop::TURN_BOUND`](nika_kernel::ai::harness::HarnessStop::TURN_BOUND): text
//!   keeps arriving and is kept, an ask that arrives is answered `cancelled` at once (and still
//!   handed to the consumer, which journals it refused, unless it is about the engine's own
//!   tool, `mount.rs`), any other client call is refused as before, and the prompt's answer ends
//!   the turn with the stop reason the agent gave;
//! - an error answer, a closed pipe, a frame this driver cannot read or the bound end the turn
//!   with the text received so far and no stop reason.
//!
//! The turn so ended is the session's last: no follow-up prompt is sent after a stop (a
//! follow-up the consumer had not sent yet is never sent), the session is closed when the agent
//! can close one (`close.rs`), and the outcome rides the terminal beat.

use nika_kernel::ai::harness::{
    HarnessError, HarnessOutcome, HarnessRequest, HarnessServing, HarnessStop,
};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};

use super::{Driver, parse_payload, read_bounded_line, title};
use crate::wire::{self, Incoming, PermissionResult, PromptResult};

/// The request's stop, served while the guard lives: held by the driver until it returns, so
/// it is released on completion, on an error, when its task is dropped and while a panic
/// unwinds.
pub(super) fn serving(request: &HarnessRequest) -> Option<HarnessServing> {
    request.stop.as_ref().map(HarnessStop::serve)
}

/// Resolves once the request's stop is asked; never for a request that carries none.
pub(super) async fn asked(stop: Option<&HarnessStop>) {
    match stop {
        Some(stop) => stop.requested().await,
        None => std::future::pending().await,
    }
}

/// Whether the request's stop was asked.
pub(super) fn is_asked(request: &HarnessRequest) -> bool {
    request.stop.as_ref().is_some_and(HarnessStop::is_requested)
}

/// The failure of a session whose stop was asked before its first prompt was written: this
/// driver's own refusal, which no retry heals once the stop is asked.
pub(super) fn before_the_prompt() -> HarnessError {
    HarnessError::Refused {
        reason: "the stop was asked before the session's first prompt was written: no prompt \
                 was sent and no turn ran"
            .to_owned(),
    }
}

/// The prompt the consumer sends on the follow-up lane, unless the stop is asked first, or the
/// lane drops: `None` sends no follow-up.
pub(super) async fn follow_up_or_stop(
    lane: oneshot::Receiver<String>,
    stop: Option<&HarnessStop>,
) -> Option<String> {
    tokio::select! {
        biased;
        () = asked(stop) => None,
        prompt = lane => prompt.ok(),
    }
}

/// The permission asks of one turn handed to the consumer and not answered on the wire yet.
#[derive(Default)]
pub(super) struct Pending(Vec<Value>);

impl Pending {
    /// The ask `id` was handed to the consumer.
    pub(super) fn asked(&mut self, id: Value) {
        self.0.push(id);
    }

    /// The ask `id` is answered: a stop does not answer it again.
    pub(super) fn answered(&mut self, id: &Value) {
        if let Some(at) = self.0.iter().position(|pending| pending == id) {
            self.0.swap_remove(at);
        }
    }
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// Stop the turn `prompt_id` (see the module documentation): always an outcome, the agent's
    /// stop reason on it when the agent ended the turn within [`HarnessStop::TURN_BOUND`].
    pub(super) async fn stop_turn(
        &mut self,
        session_id: &str,
        request: &HarnessRequest,
        prompt_id: u64,
        pending: Pending,
    ) -> HarnessOutcome {
        let called_off = self.call_off(session_id, request, prompt_id, pending);
        match tokio::time::timeout(HarnessStop::TURN_BOUND, called_off).await {
            Ok(Some(outcome)) => outcome,
            Ok(None) | Err(_) => self.unanswered_turn(),
        }
    }

    /// The stop's own exchange: `None` when the turn did not end with the prompt's answer.
    async fn call_off(
        &mut self,
        session_id: &str,
        request: &HarnessRequest,
        prompt_id: u64,
        pending: Pending,
    ) -> Option<HarnessOutcome> {
        let params = wire::CancelParams {
            session_id: session_id.to_owned(),
        };
        let cancel = wire::notification_line(wire::METHOD_SESSION_CANCEL, &params).ok()?;
        self.write_line(&cancel).await.ok()?;
        for id in pending.0 {
            self.answer_cancelled(&id).await?;
        }
        // An ask that arrives now is answered here; the consumer's answer, if any, is dropped.
        let (passed_over, _) = mpsc::unbounded_channel();
        loop {
            let line = read_bounded_line(&mut self.reader, &mut self.pending, self.idle).await;
            match wire::parse_line(&line.ok()?).ok()? {
                Incoming::Response { id, result } if id == prompt_id => {
                    if self.failed_turn(&result).is_some() {
                        return None;
                    }
                    let usage = wire::prompt_usage(&result);
                    let done: PromptResult = parse_payload(result, "session/prompt").ok()?;
                    return Some(self.close_turn(&done, usage));
                }
                Incoming::ErrorResponse { id, .. } if id == title::ID_SESSION_TITLE => {}
                Incoming::ErrorResponse { .. } => return None,
                Incoming::Notification { method, params }
                    if method == wire::METHOD_SESSION_UPDATE =>
                {
                    self.on_update(session_id, params).await.ok()?;
                }
                Incoming::Response { .. } | Incoming::Notification { .. } => {}
                Incoming::Request { id, method, params }
                    if method == wire::METHOD_REQUEST_PERMISSION =>
                {
                    // An ask about the engine's own tool is never handed over: its refusal is
                    // sent instead (`mount.rs`).
                    match self.engine_ask(session_id, &params).ok().flatten() {
                        Some(ask) => self.refuse_engine_ask(&ask).await,
                        None if self.completion.is_none() => {
                            let ask = self.on_permission_ask(
                                id.clone(),
                                params,
                                &request.cwd,
                                &passed_over,
                            );
                            ask.await.ok()?;
                        }
                        None => {}
                    }
                    self.answer_cancelled(&id).await?;
                }
                Incoming::Request { id, method, .. } => {
                    self.refuse_client_call(&id, method).await.ok()?;
                }
            }
        }
    }

    /// Answer the ask `id` with the protocol's `cancelled` outcome.
    async fn answer_cancelled(&mut self, id: &Value) -> Option<()> {
        let line = wire::response_line(id, &PermissionResult::cancelled()).ok()?;
        self.write_line(&line).await.ok()
    }

    /// The turn the agent did not end after the stop: its text so far, no stop reason.
    fn unanswered_turn(&mut self) -> HarnessOutcome {
        let none = PromptResult {
            stop_reason: String::new(),
        };
        let mut outcome = self.close_turn(&none, None);
        outcome.stop_reason = None;
        outcome
    }
}

#[cfg(test)]
mod tests;
