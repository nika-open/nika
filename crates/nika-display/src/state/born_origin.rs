// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The words for where a task's untrusted value was born (F-O1): one voice
//! for the storyboard, `nika trace outputs`, `nika trace peek`
//! ([`super::RunView::integrity_note`]) and the terminal UI's task card
//! ([`super::RunView::input_origin_note`]).
//!
//! The integrity label names the born origin of an untrusted value and
//! rides along unchanged to every task the value reaches, so the words
//! say where the value is *from*, never that this task read the origin
//! itself. A row carries ONE origin: the runtime's join keeps the first
//! untrusted origin the row's references met, so a row that read an input
//! and then a fetched page names the input and says nothing of the page,
//! and the two references swapped name the page. "First" is the first
//! reference read within one text; across the arguments of a call it is
//! the order of their names (a sorted map), not the order they are
//! written in. The words name that first origin; they do not say the row
//! met no other.
//!
//! Two kinds of origin exist, and they read differently:
//!
//! - **content from outside the file**: an ingress task (a fetch, an exec,
//!   a tool result, a recovered fallback) or a `group.<name>` fold. The
//!   words stay `untrusted input from <origin>`.
//! - **a declared input** (`inputs.<name>`): a value bound at launch. The
//!   integrity lattice holds every input as untrusted unless a `lift:`
//!   entry of the task trusts it, whoever supplied the value, the file's
//!   own default included. The words name the input and say that fact:
//!   `inputs.<name> (<who supplied it>, untrusted)`, short enough for a
//!   settled row of the live frame to stay on one line. Who supplied it is
//!   what the run's opening frame recorded (its `inputs` map, one origin
//!   per bound input): `file default`, `command line`, `command line in
//!   CI`, `environment` or `calling program`. An input the frame does not
//!   name is `launch input`, never a guess. That is every input of a child
//!   run, its own defaults included (a child binds its inputs with no
//!   origin), and every input of a trace from an older engine.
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
/// Each is short enough for the row of a one-letter task that reads
/// `inputs.flag` to fit 80 columns (the tests pin the six widths).
const SUPPLIED: [(InputOrigin, &str); 5] = [
    (InputOrigin::File, "file default"),
    (InputOrigin::CliOperator, "command line"),
    (InputOrigin::CiContext, "command line in CI"),
    (InputOrigin::Env, "environment"),
    (InputOrigin::ApiCaller, "calling program"),
];

/// What an input reads as when the frame recorded no origin for it, or
/// one this reader does not know.
const UNRECORDED: &str = "launch input";

/// The words for a value born at a declared input, and `None` for any
/// other source. A task id holds no dot, so only `inputs.<name>` names a
/// declared input.
pub(super) fn input_words(source: &str, origins: &InputOrigins) -> Option<String> {
    let name = source
        .strip_prefix("inputs.")
        .filter(|name| !name.is_empty())?;
    let supplied = origins
        .0
        .get(name)
        .and_then(|wire| SUPPLIED.iter().find(|(origin, _)| origin.as_str() == wire))
        .map_or(UNRECORDED, |(_, supplied)| supplied);
    Some(format!("{source} ({supplied}, untrusted)"))
}

/// The words for an untrusted value born at `source`: an input's own, or
/// the label of content from outside.
pub(super) fn words(source: &str, origins: &InputOrigins) -> String {
    input_words(source, origins).unwrap_or_else(|| format!("untrusted input from {source}"))
}

#[cfg(test)]
mod tests;
