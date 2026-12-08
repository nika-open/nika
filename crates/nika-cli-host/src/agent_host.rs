// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The variables agent hosts set in the commands they run, each named in that host's own
//! documentation or source. One is a reason to refuse what only a person may do at the
//! terminal; their absence proves nothing.

use std::ffi::OsString;

/// The variables, by host: Claude Code, Codex, Gemini CLI, `OpenCode`, GitHub Copilot CLI,
/// Cline, and Cursor (which also sets `CI`); and the one Nika sets for the seats it drives.
pub const AGENT_HOST_MARKERS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CODEX_THREAD_ID",
    "CODEX_CI",
    "CODEX_SANDBOX",
    "GEMINI_CLI",
    "OPENCODE",
    "AI_AGENT",
    "COPILOT_CLI",
    "CLINE_ACTIVE",
    "CURSOR_AGENT",
    "CI",
    "NIKA_SEAT",
];

/// The first marker this process's environment sets to a non-empty value.
#[must_use]
pub fn agent_host_marker() -> Option<&'static str> {
    #[allow(clippy::disallowed_methods)] // the markers are read by name, never printed
    fn lookup(name: &str) -> Option<OsString> {
        std::env::var_os(name)
    }
    agent_host_marker_in(lookup)
}

/// [`agent_host_marker`] over `lookup`.
#[must_use]
pub fn agent_host_marker_in(lookup: impl Fn(&str) -> Option<OsString>) -> Option<&'static str> {
    (AGENT_HOST_MARKERS.iter().copied())
        .find(|name| lookup(name).is_some_and(|value| !value.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_set_to_a_value_is_found_and_an_empty_one_is_not() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                (pairs.iter())
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| OsString::from(value))
            }
        };
        assert_eq!(agent_host_marker_in(env(&[])), None);
        assert_eq!(agent_host_marker_in(env(&[("CLAUDECODE", "")])), None);
        assert_eq!(
            agent_host_marker_in(env(&[("GEMINI_CLI", "1")])),
            Some("GEMINI_CLI")
        );
        assert_eq!(
            agent_host_marker_in(env(&[("HOME", "/h"), ("CODEX_THREAD_ID", "t")])),
            Some("CODEX_THREAD_ID")
        );
    }

    /// The marker Nika sets in a seat's environment is one of the list.
    #[cfg(feature = "access-harness")]
    #[test]
    fn the_seat_marker_is_known() {
        assert!(AGENT_HOST_MARKERS.contains(&nika_harness::SEAT_MARKER));
    }
}
