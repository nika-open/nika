// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The words for where a task's untrusted value was born (F-O1): one voice
//! for the storyboard, `nika trace outputs` and `nika trace peek`
//! ([`super::RunView::integrity_note`]).
//!
//! The integrity label names the born origin of an untrusted value and
//! rides along unchanged to every task the value reaches, so the words
//! say where the value is *from*, never that this task read the origin
//! itself. Two kinds of origin exist, and they read differently:
//!
//! - **content from outside the file**: an ingress task (a fetch, an exec,
//!   a tool result, a recovered fallback) or a `group.<name>` fold. The
//!   words stay `untrusted input from <origin>`.
//! - **a declared input** (`inputs.<name>`): a value bound at launch. The
//!   integrity lattice holds every input as untrusted unless a `lift:`
//!   entry of the task trusts it, whoever supplied the value, the file's
//!   own default included. The words say that fact and name the input:
//!   `from inputs.<name> (<who supplied it>, treated as untrusted)`. Who
//!   supplied it is what the run's opening frame recorded (its `inputs`
//!   map, one origin per bound input); an input the frame does not name
//!   (a child run, an older trace) is `a launch input`, never a guess.
//!
//! The trust rule is not this module's: it only chooses the words. The
//! trace's JSON keeps the bare `integrity_source`.

use std::collections::BTreeMap;

use nika_types::InputOrigin;

use super::{Event, str_field};

/// Who supplied each bound input, as the run's opening frame recorded it:
/// the input's name and the wire word of its origin. Empty when the frame
/// recorded none.
#[derive(Debug, Default)]
pub(super) struct InputOrigins(BTreeMap<String, String>);

impl InputOrigins {
    /// The map of an opening frame. A field that is not a JSON map of
    /// words records nothing.
    pub(super) fn of(event: &Event) -> Self {
        Self(
            str_field(event, "inputs")
                .and_then(|json| serde_json::from_str(json).ok())
                .unwrap_or_default(),
        )
    }
}

/// What each recorded origin reads as. The wire words are the enum's own.
const SUPPLIED: [(InputOrigin, &str); 5] = [
    (InputOrigin::File, "the file's default"),
    (InputOrigin::CliOperator, "given on the command line"),
    (InputOrigin::CiContext, "given on the command line in CI"),
    (InputOrigin::Env, "read from the environment"),
    (InputOrigin::ApiCaller, "given by the calling program"),
];

/// What an input reads as when the frame recorded no origin for it, or
/// one this reader does not know.
const UNRECORDED: &str = "a launch input";

/// The words for an untrusted value born at `source`. A task id holds no
/// dot, so only `inputs.<name>` names a declared input.
pub(super) fn words(source: &str, origins: &InputOrigins) -> String {
    let input = source
        .strip_prefix("inputs.")
        .filter(|name| !name.is_empty());
    let Some(name) = input else {
        return format!("untrusted input from {source}");
    };
    let supplied = origins
        .0
        .get(name)
        .and_then(|wire| SUPPLIED.iter().find(|(origin, _)| origin.as_str() == wire))
        .map_or(UNRECORDED, |(_, supplied)| supplied);
    format!("from {source} ({supplied}, treated as untrusted)")
}

#[cfg(test)]
mod tests;
