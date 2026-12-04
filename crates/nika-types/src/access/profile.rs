// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The named profile a run asks its agent application to run
//! (`run.access.profile`): the shape of a name, and the measured way each
//! seat applies one.
//!
//! A profile is the application's own configuration (an agent, with its
//! tools, instructions and defaults). The workflow names it; the engine never
//! writes, edits or synthesizes one. Only an agent application reached over
//! `acp` can run one, and only a seat with a measured binding applies a name:
//! every other route refuses a declared profile before inference, never
//! running the application's default in its place.

/// Whether `name` is a profile name the language admits (spec 01 §run): a
/// nonempty ASCII kebab-case word that starts with a lowercase letter, the
/// shape `run.access.via` has. The parser, the access plan and the seat's
/// launch read this one rule, so a name can never reach an argv as an option
/// of its own (`--help` · `--dangerously-skip-permissions`).
#[must_use]
pub fn is_profile_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// One measured way a seat runs a named profile the application defines —
/// the ONE table the seat's launch (which applies the name) and the access
/// resolver (which refuses a profile no route can run) both read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ProfileBinding {
    /// The seat token this binding serves ([`super::HarnessRuntime::id`]).
    pub seat: &'static str,
    /// The option of the application's ACP server that runs the named profile for the whole
    /// process, given before the session opens: the name follows it as its own argument.
    pub launch_option: &'static str,
    /// The application release the measurement was made on, as a person reads it.
    pub measured_on: &'static str,
}

impl ProfileBinding {
    /// Antigravity CLI 1.5.23: `agy acp --agent <name>` runs the custom agent whose definition
    /// header says `name: <name>` (a Markdown file under the project's `.agents/agents/`, as
    /// `<file>.md` or `<folder>/agent.md`). The session reports no profile, so a record keeps
    /// the name requested and the name sent, never a confirmed one. Measured on 4 December 2026
    /// with one short prompt each: a defined name served about 600 input tokens, the default
    /// agent about 23,000. A name no definition carries is NOT refused (1.5.23, and 1.5.24 in a
    /// project with no definition at all): neither `session/new` nor the prompt answers an
    /// error, and the session runs the default agent.
    pub const ANTIGRAVITY: Self = Self {
        seat: "antigravity",
        launch_option: "--agent",
        measured_on: "Antigravity CLI 1.5.23",
    };

    /// Every measured binding.
    pub const MEASURED: [Self; 1] = [Self::ANTIGRAVITY];

    /// The measured binding of the seat `id` (`antigravity`), if it runs named profiles.
    #[must_use]
    pub fn for_seat(id: &str) -> Option<Self> {
        Self::MEASURED.into_iter().find(|row| row.seat == id)
    }

    /// The seats that run a named profile, for a refusal that names the choices.
    #[must_use]
    pub fn seats() -> alloc::vec::Vec<&'static str> {
        Self::MEASURED.iter().map(|row| row.seat).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_name_is_kebab_case_that_starts_with_a_letter() {
        for name in ["draw", "brief", "draw-2", "a", "image-generator"] {
            assert!(is_profile_name(name), "{name}");
        }
        for name in [
            "",
            "Draw",
            "Draw Agent",
            "draw agent",
            "draw\n",
            "--help",
            "-draw",
            "2draw",
            "draw_agent",
            "draw.md",
            "../draw",
            "drâw",
        ] {
            assert!(!is_profile_name(name), "{name:?}");
        }
    }

    #[test]
    fn only_antigravity_binds_a_named_profile_through_its_launch() {
        let row = ProfileBinding::for_seat("antigravity").expect("antigravity binds one");
        assert_eq!(row.launch_option, "--agent");
        assert_eq!(row.measured_on, "Antigravity CLI 1.5.23");
        for seat in ["codex", "claude-code", "gemini-cli", "opencode", ""] {
            assert_eq!(ProfileBinding::for_seat(seat), None, "{seat}");
        }
        assert_eq!(ProfileBinding::seats(), ["antigravity"]);
    }
}
