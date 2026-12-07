// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The hidden `session` clap surface: the native machine door's help page and the refusal of a
//! line clap reads that the door does not take. Split from `main.rs` under its line budget (the
//! `try_args` · `init_args` precedent).

use clap::Args;

use crate::verbs;

/// The hidden `session` arm's flags. They give the native machine door its `--help`; the door
/// itself opens in [`front_door`](crate::front_door), before clap, on its exact line.
#[derive(Args)]
pub(crate) struct SessionArgs {
    /// Speak NDJSON on stdio: one JSON frame per line out, one command per line in.
    #[arg(long, required = true)]
    json: bool,
    /// This conversation's intelligence, never saved, in the first screen's words: a number
    /// from 1 to 4, and after 1, 2 or 3 at most one name (`1 <app>/<model>` ·
    /// `1 acp:<app>/<model>` · `2 <provider>/<model>`).
    #[arg(long, value_name = "WORDS")]
    intelligence: Option<String>,
}

/// `nika session --help`'s exit codes (the `help_card::RUN_EXITS` form).
pub(crate) const SESSION_EXITS: &str = "exit codes · 0 the Session's log closed · 2 the command line is not the door's: `nika session --json [--intelligence <WORDS>]`, display flags aside · 3 the Session could not open (one `refused` frame on stdout says why) or stdio failed";

/// A `session` line clap reads that the native machine door did not take (a trailing `--`):
/// the door opens in [`front_door`](crate::front_door) on its exact line only, so this names
/// that line, with the words it was given, and opens no Session. Exit 2, as every line that is
/// not the door's. Clap requires `--json` before this runs, so the line always carries it.
pub(crate) fn session_refusal(args: &SessionArgs) -> u8 {
    use std::fmt::Write as _;
    let mut door = String::from("nika session --json");
    if let Some(words) = &args.intelligence {
        let _ = write!(door, " --intelligence '{}'", words.replace('\'', r"'\''"));
    }
    eprintln!(
        "nika session: this command line opens no Session\n  the door: {door} (display flags aside, nothing else) · `nika session --help`"
    );
    verbs::exit::FILE
}
