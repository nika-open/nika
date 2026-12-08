// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A runtime row says what told it the seat is signed in: the seat's own login command, or a
//! sign-in file found under `$HOME`, never read. A file seat never reads as if a login command
//! had answered.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::{Level, SignInWitness, harness_finding_witnessed, sign_in_witnesses};

const PACKAGE: &str = "a package line";

/// A seat witnessed by `witness`, detected at 1.5, its sign-in `authenticated`.
fn row(witness: SignInWitness, authenticated: Option<bool>) -> super::Finding {
    harness_finding_witnessed(
        "kimi-code",
        Some((1, 5)),
        authenticated,
        PACKAGE,
        true,
        None,
        witness,
    )
}

/// A file seat that is signed in names its file, never a login command, and teaches nothing.
#[test]
fn a_signed_in_file_seat_names_its_file() {
    let ready = row(SignInWitness::HomeFile, Some(true));
    assert_eq!(ready.level, Level::Ok, "{}", ready.detail);
    assert_eq!(
        ready.detail,
        "kimi-code — Kimi Code · detected (v1.5) · its sign-in file is present (never read) · \
         `--access kimi-code`"
    );
    assert_eq!(ready.fix, None);
}

/// A file seat that is not signed in says no usable file was found: the file may be absent,
/// empty or a link the probe refuses, or `$HOME` unset. It teaches the seat's own sign-in.
#[test]
fn a_signed_out_file_seat_says_no_usable_file_was_found() {
    let unsigned = row(SignInWitness::HomeFile, Some(false));
    assert_eq!(unsigned.level, Level::Warn, "{}", unsigned.detail);
    assert_eq!(
        unsigned.detail,
        "kimi-code — Kimi Code · detected (v1.5) · not signed in (no usable sign-in file found) \
         · `--access kimi-code`"
    );
    assert_eq!(
        unsigned.fix.as_deref(),
        Some("sign in to Kimi Code itself · then `--access kimi-code`")
    );
}

/// A seat whose login command answered keeps its words, signed in and signed out.
#[test]
fn a_login_command_seat_keeps_its_words() {
    let ready = row(SignInWitness::LoginCommand, Some(true));
    assert_eq!(
        ready.detail,
        "kimi-code — Kimi Code · detected (v1.5) · its login command reports signed in · \
         `--access kimi-code`"
    );
    let unsigned = row(SignInWitness::LoginCommand, Some(false));
    assert_eq!(
        unsigned.detail,
        "kimi-code — Kimi Code · detected (v1.5) · not signed in · `--access kimi-code`"
    );
}

/// A seat whose auth surface this doctor does not know claims no mechanism either way.
#[test]
fn an_unstated_witness_names_no_mechanism() {
    let ready = row(SignInWitness::Unstated, Some(true));
    assert_eq!(
        ready.detail,
        "kimi-code — Kimi Code · detected (v1.5) · signed in · `--access kimi-code`"
    );
    let unsigned = row(SignInWitness::Unstated, Some(false));
    assert_eq!(
        unsigned.detail,
        "kimi-code — Kimi Code · detected (v1.5) · not signed in · `--access kimi-code`"
    );
}

/// gemini-cli's sign-in file cannot say whether Google still serves the account: the row says
/// what it saw and what it did not judge, warns instead of calling it ready, and names what
/// serves, Antigravity for a personal account (#2165).
#[test]
fn a_gemini_cli_sign_in_file_is_not_called_ready() {
    let seen = harness_finding_witnessed(
        "gemini-cli",
        Some((0, 68)),
        Some(true),
        PACKAGE,
        true,
        None,
        SignInWitness::HomeFile,
    );
    assert_eq!(seen.level, Level::Warn, "{}", seen.detail);
    assert_eq!(
        seen.detail,
        "gemini-cli — Gemini CLI · detected (v0.68) · its sign-in file is present (never \
         read) · whether its service still serves that account is not judged · \
         `--access gemini-cli`"
    );
    let fix = seen.fix.expect("what serves");
    assert!(
        fix.contains("company licence") && fix.contains("API key"),
        "{fix}"
    );
    assert!(fix.contains("`--access antigravity`"), "{fix}");
}

/// A seat that needs no account says so, and that it is used only when named.
#[test]
fn a_seat_that_needs_no_account_says_so() {
    let ready = row(SignInWitness::NoAccount, Some(true));
    assert_eq!(ready.level, Level::Ok, "{}", ready.detail);
    assert_eq!(
        ready.detail,
        "kimi-code — Kimi Code · detected (v1.5) · needs no account · used only when named · \
         `--access kimi-code`"
    );
    assert_eq!(ready.fix, None);
}

/// The map the doctor reads its witnesses from, over the shipped table: the six seats whose
/// sign-in is a file, the two whose sign-in is a login command, the one that needs no account,
/// and no seat it cannot tell.
/// A row added to the table, or a new auth surface, changes this list on purpose.
#[test]
fn the_witness_map_covers_every_shipped_row() {
    let rows = nika_harness::registry_with(&|_| None).expect("the table loads");
    let map = sign_in_witnesses(&rows);
    let of = |witness| -> Vec<&str> {
        let mut ids: Vec<&str> = (map.iter())
            .filter(|(_, w)| **w == witness)
            .map(|(id, _)| id.as_str())
            .collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(
        of(SignInWitness::HomeFile),
        [
            "antigravity",
            "copilot",
            "gemini-cli",
            "grok-build",
            "kimi-code",
            "qwen-code"
        ]
    );
    assert_eq!(of(SignInWitness::LoginCommand), ["claude-code", "codex"]);
    assert_eq!(of(SignInWitness::NoAccount), ["opencode"]);
    assert_eq!(of(SignInWitness::Unstated), Vec::<&str>::new());
    assert_eq!(map.len(), rows.len(), "one witness per shipped row");
}
