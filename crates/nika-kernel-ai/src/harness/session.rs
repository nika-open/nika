// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The session an agent application opened for an attempt (spec 17 §Harness sessions): the id
//! it answered the opening with, which names the session in the application's own records (its
//! transcript, and on the `antigravity` route its session folder). The id is received text:
//! bounded here as a tool call's id is ([`HarnessToolCall::MAX_ID_BYTES`]), never folded, and
//! masked by whatever records it by the id rule. Opening none of those records, and no
//! permission decision.

use super::HarnessToolCall;

/// The session an attempt opened with an agent application (the `harness_session` record).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessSession {
    /// The id the application answered the opening with, under the id's receive bound.
    pub session_id: String,
}

impl HarnessSession {
    /// The schema the frame names.
    pub const SCHEMA: &'static str = "nika/harness-session@1";

    /// The session the application named `session_id`: whole when it holds at most
    /// [`HarnessToolCall::MAX_ID_BYTES`] bytes, otherwise its longest head that ends on a
    /// character boundary and leaves room for the marker, then the marker.
    #[must_use]
    pub fn new(session_id: &str) -> Self {
        Self {
            session_id: super::tool_call::bounded(session_id, HarnessToolCall::MAX_ID_BYTES),
        }
    }

    /// The frame's `harness_session` object, with exactly the spec's two keys.
    #[must_use]
    pub fn record(&self) -> serde_json::Value {
        serde_json::json!({"schema": Self::SCHEMA, "session_id": self.session_id})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The record holds exactly `schema` and `session_id`; an id past the receive bound keeps
    /// its longest head of whole characters, then the marker, 256 bytes at most.
    #[test]
    fn a_session_record_holds_its_bounded_id_and_nothing_else() {
        let session = HarnessSession::new("01JD7-agy");
        assert_eq!(
            session.record(),
            serde_json::json!({"schema": "nika/harness-session@1", "session_id": "01JD7-agy"})
        );
        let exact = "s".repeat(HarnessToolCall::MAX_ID_BYTES);
        assert_eq!(HarnessSession::new(&exact).session_id, exact);
        let long = "é".repeat(200);
        let cut = HarnessSession::new(&long).session_id;
        assert_eq!(
            cut.len(),
            252 + 3,
            "the longest head of whole characters, then …"
        );
        assert!(cut.ends_with('…'), "the cut id ends with the marker");
        assert!(long.starts_with(cut.trim_end_matches('…')));
    }
}
