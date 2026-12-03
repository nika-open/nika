// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The error of a jq evaluation that got no answer from a helper process.
//!
//! The `nika` binary evaluates a run's jq programs in helper processes. An evaluation that gets
//! no answer fails with a [`JqNoAnswer`], under its seam's own code: `NIKA-VAR-004` for an
//! `extract:` binding, `NIKA-BUILTIN-JQ-001` for `nika:jq`. Every variant reads as the same
//! message, which this crate holds.

/// Why a jq evaluation sent to a helper process got no answer. Every variant displays the same
/// message; the variants are for the code that handles them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum JqNoAnswer {
    /// No helper process could be started, so the evaluation did not run.
    NotStarted,
    /// The helper process closed its output before a whole answer.
    Closed,
    /// The helper process wrote bytes that are no answer, and was closed.
    Unreadable,
    /// The evaluation was cancelled while a helper process ran it, and that helper was closed.
    Cancelled,
    /// The evaluation was cancelled before a helper process was free to run it.
    CancelledWaiting,
}

/// The message every [`JqNoAnswer`] displays.
const NO_ANSWER: &str = "jq helper: no answer came back";

impl std::fmt::Display for JqNoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(NO_ANSWER)
    }
}

impl std::error::Error for JqNoAnswer {}

#[cfg(test)]
mod tests;
