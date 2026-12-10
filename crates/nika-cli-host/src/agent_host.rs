// SPDX-License-Identifier: Apache-2.0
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

/// Who started a run, as standing consent reads it (spec 10, standing consent (k)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Starter {
    /// A beat the operator armed, fired by its schedule, with no host declaring itself.
    Beat,
    /// Any other run where no host declares itself.
    Operator,
    /// A run an agent host declares it started.
    Agent,
    /// A seat a run drives, or a continuous-integration run: no record applies.
    Neither,
}

impl Starter {
    /// The name `consent_reused` writes (`neither` never reaches it: no record applies).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Beat => "beat",
            Self::Operator => "operator",
            Self::Agent => "agent",
            Self::Neither => "neither",
        }
    }
}

/// The host that declares `CI` in every command it runs, so `CI` beside it still reads as an agent.
const CI_IN_EVERY_COMMAND: &str = "CURSOR_AGENT";

/// Who started this process's run; `beat` says the run is a beat fired by its schedule.
#[must_use]
pub fn starter(beat: bool) -> Starter {
    #[allow(clippy::disallowed_methods)] // the markers are read by name, never printed
    fn lookup(name: &str) -> Option<OsString> {
        std::env::var_os(name)
    }
    starter_in(lookup, beat)
}

/// [`starter`] over `lookup`: the seat's declaration first, then continuous integration, then any
/// host's declaration. An empty value counts as absent.
#[must_use]
pub fn starter_in(lookup: impl Fn(&str) -> Option<OsString>, beat: bool) -> Starter {
    let set = |name: &str| lookup(name).is_some_and(|value| !value.is_empty());
    if set("NIKA_SEAT") {
        return Starter::Neither;
    }
    if set("CI") && !set(CI_IN_EVERY_COMMAND) {
        return Starter::Neither;
    }
    if agent_host_marker_in(&lookup).is_some() {
        return Starter::Agent;
    }
    if beat {
        Starter::Beat
    } else {
        Starter::Operator
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name: &str| {
            (pairs.iter())
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    /// An environment, whether the run is a scheduled beat, and who started it.
    type Case = (&'static [(&'static str, &'static str)], bool, Starter);

    #[test]
    fn who_started_a_run_reads_the_seat_first_then_ci_then_any_host() {
        let cases: &[Case] = &[
            (&[], false, Starter::Operator),
            (&[], true, Starter::Beat),
            (&[("CLAUDECODE", "1")], false, Starter::Agent),
            (&[("CLAUDECODE", "1")], true, Starter::Agent),
            (
                &[("NIKA_SEAT", "1"), ("CLAUDECODE", "1")],
                false,
                Starter::Neither,
            ),
            (&[("CI", "1")], false, Starter::Neither),
            (&[("CI", "1")], true, Starter::Neither),
            (&[("CI", "1"), ("CURSOR_AGENT", "1")], false, Starter::Agent),
            (&[("CI", "1"), ("CLAUDECODE", "1")], false, Starter::Neither),
            (&[("CLAUDECODE", "")], false, Starter::Operator),
            (&[("CODEX_CI", "1")], false, Starter::Agent),
            (&[("HOME", "/h")], false, Starter::Operator),
        ];
        for (pairs, beat, want) in cases {
            assert_eq!(
                starter_in(env(pairs), *beat),
                *want,
                "{pairs:?} beat={beat}"
            );
        }
    }

    #[test]
    fn each_starter_has_the_name_the_trace_writes() {
        assert_eq!(Starter::Beat.as_str(), "beat");
        assert_eq!(Starter::Operator.as_str(), "operator");
        assert_eq!(Starter::Agent.as_str(), "agent");
        assert_eq!(Starter::Neither.as_str(), "neither");
    }

    #[test]
    fn a_marker_set_to_a_value_is_found_and_an_empty_one_is_not() {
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
