// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The close of an agent session after its last turn (`session/close`, ACP v1), sent only to
//! an adapter whose `initialize` answer advertises `agentCapabilities.sessionCapabilities.close`
//! as an object, as the protocol requires before a client calls it.
//!
//! The close asks the agent to end what the session still runs and to free it. It is written
//! after the session's last turn (the first turn, its follow-up, or a turn the consumer's stop
//! ended) and before the terminal beat, so it comes before the session's process group is
//! ended. Writing it and waiting for its answer are bounded together by
//! [`HarnessStop::CLOSE_BOUND`](nika_kernel::ai::harness::HarnessStop::CLOSE_BOUND): an error
//! answer, a closed pipe, a frame refused on the way or no answer in that time is passed over,
//! and the session completes as it would have. A close never fails a task. The group kill
//! still ends what the agent left running in the session's process group, which holds what the
//! adapter starts unless a process moved itself to a group of its own.
//!
//! The consumer hears [`HarnessEvent::SessionClosing`] before the close is written, so an ask
//! the agent sends during the close (answered `cancelled` by the pre-prompt rule of
//! `await_answer`) reads as one that came after the turn.
//!
//! A one-shot completion (authoring, `infer:`) sends none: its answer is judged inside its
//! call's own deadline, which a close would only spend, and its group is ended the moment its
//! answer is read. Neither does an offer reading (no turn) or a conversation (its own driver).

use nika_kernel::ai::harness::{HarnessEvent, HarnessStop};
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::Driver;

/// The request id of the close: clear of the handshake's, the selections', the title's and the
/// turns'.
const ID_SESSION_CLOSE: u64 = 11;

/// `session/close`.
const METHOD_SESSION_CLOSE: &str = "session/close";

/// `session/close` params.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CloseParams<'a> {
    /// The session to close.
    session_id: &'a str,
}

/// Whether an `initialize` answer advertises the close capability: an object, as ACP states a
/// capability.
pub(super) fn advertised(initialize: &Value) -> bool {
    (initialize.pointer("/agentCapabilities/sessionCapabilities/close"))
        .is_some_and(Value::is_object)
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// Close the agent session `session_id` when its adapter advertised the capability; nothing
    /// otherwise. Whether the agent answered is passed over (see the module documentation).
    pub(super) async fn close_session(&mut self, session_id: &str) {
        if !self.close_offered || self.completion.is_some() {
            return;
        }
        // What the agent asks from here comes after the turn: the consumer words it so.
        let _ = self.event_tx.send(Ok(HarnessEvent::SessionClosing)).await;
        let closing = async {
            let params = CloseParams { session_id };
            (self.send_request(ID_SESSION_CLOSE, METHOD_SESSION_CLOSE, &params)).await?;
            self.await_answer(ID_SESSION_CLOSE).await
        };
        let _ = tokio::time::timeout(HarnessStop::CLOSE_BOUND, closing).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Only an object advertises the capability; any other value, or none, does not.
    #[test]
    fn only_an_object_advertises_the_close() {
        let caps = |close: Value| json!({"agentCapabilities": {"sessionCapabilities": close}});
        assert!(advertised(&caps(json!({"close": {}}))));
        assert!(!advertised(&caps(json!({"close": true}))));
        assert!(!advertised(&caps(json!({"close": null}))));
        assert!(!advertised(&caps(json!({"title": {}}))));
        assert!(!advertised(&json!({"protocolVersion": 1})));
    }

    /// The close names its session as v1 spells it.
    #[test]
    fn the_close_names_its_session() {
        let params = CloseParams { session_id: "s-1" };
        assert_eq!(
            serde_json::to_value(params).ok(),
            Some(json!({"sessionId": "s-1"}))
        );
        assert_eq!(METHOD_SESSION_CLOSE, "session/close");
    }
}
