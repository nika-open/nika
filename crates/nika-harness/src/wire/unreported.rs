// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A turn an adapter ends as finished without running it.
//!
//! Antigravity's ACP server does not report a turn it could not run. Measured on 1.5.22, with
//! the typed failure advertised ([`crate::wire::client_capabilities`]): a missing licence, a
//! provider quota (429) and an overloaded model (503) each answered the prompt
//! `{"stopReason":"end_turn"}`, with no error, no `sessionFailure`
//! ([`crate::wire::turn_failure`]) and no `usage`, after one message that is the server's own
//! notice. A turn it ran answers with its `usage` counts: every measured one did (a plain
//! answer, the second prompt of a session, a turn that called a tool).
//!
//! So the reading is the result's, never the text's: on this adapter a turn that ends
//! `end_turn` and counts no token did not run. The turn's text is quoted and decides nothing,
//! neither by its words nor by the mark the notice opens with. The context the session reports
//! decides nothing either: it read 0 on each measured failure, a session's first turn, and
//! stays in use on a later one. The failure names no category and offers no retry, since the
//! adapter states neither.

use nika_kernel::ai::harness::{HarnessError, TurnFailureCategory};
use serde_json::Value;

use super::one_line;

/// The id of the row that launches Antigravity's ACP server (`registry.rs`).
const SEAT: &str = "antigravity";

/// The `agentInfo.name` Antigravity's ACP server answers `initialize` with.
const AGENT: &str = "Antigravity ACP Server";

/// The release this reading was measured on.
const MEASURED_ON: &str = "1.5.22";

/// A turn as its prompt's answer leaves it: who answered, with what, after which text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EndedTurn<'a> {
    /// The id of the row the spawner launched, when a spawner opened the session.
    pub(crate) seat: Option<&'a str>,
    /// The name the adapter gave on `initialize`, when it gave one.
    pub(crate) agent: Option<&'a str>,
    /// The release it gave beside its name.
    pub(crate) release: Option<&'a str>,
    /// The `session/prompt` result.
    pub(crate) result: &'a Value,
    /// The turn's text so far.
    pub(crate) text: &'a str,
}

/// The failed turn `ended` is, when Antigravity ended it as finished without running it: its
/// result says `end_turn` and carries no `usage`. Antigravity is the seat the spawner
/// launched, or an adapter that names itself as its server does. `None` for any other seat,
/// any other stop reason and any result that counts its tokens, whatever the turn's text says.
///
/// The reason is Nika's words around the turn's text, on one bounded line. On a release other
/// than the one measured it says so: the reading is applied there too, since an unreported
/// failure read as an answer is the worse error, and the seat's pin bounds the releases it
/// reaches.
pub(crate) fn unreported_failure(ended: &EndedTurn<'_>) -> Option<HarnessError> {
    let finished = ended.result.get("stopReason").and_then(Value::as_str) == Some("end_turn");
    let counted = (ended.result.get("usage")).is_some_and(|usage| !usage.is_null());
    // The seat that was started decides, whatever its adapter says of itself: the row admits a
    // release on its version, and one that renames its server must not switch the reading off.
    // The measured name brings it too, for an Antigravity reached under another row.
    let antigravity = ended.seat == Some(SEAT) || ended.agent == Some(AGENT);
    if !antigravity || !finished || counted {
        return None;
    }
    // What the quote leaves empty (a path alone) is said as no text at all.
    let shown = crate::quote::quoted(&one_line(ended.text));
    let left = if shown.is_empty() {
        "it left no text".to_owned()
    } else {
        format!("its text: \"{shown}\"")
    };
    let carried = match ended.release.map(one_line).filter(|r| !r.is_empty()) {
        Some(release) if release == MEASURED_ON => String::new(),
        release => match release
            .map(|r| crate::quote::quoted(&r))
            .filter(|r| !r.is_empty())
        {
            Some(shown) => format!(
                " (this reading was measured on Antigravity {MEASURED_ON}; the adapter reports \
                 {shown})"
            ),
            None => format!(
                " (this reading was measured on Antigravity {MEASURED_ON}; the adapter reports \
                 no release)"
            ),
        },
    };
    Some(HarnessError::TurnFailed {
        category: TurnFailureCategory::Unknown,
        retry_offered: false,
        reason: format!(
            "the harness ended the turn as finished and counted no token for it, where a turn \
             it ran reports its counts, so the turn did not run; {left}{carried}"
        ),
        quota: None,
    })
}

#[cfg(test)]
mod tests;
