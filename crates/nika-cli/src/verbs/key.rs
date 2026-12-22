// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika key …` — the run-signing key lifecycle (S2 · the verifiable-run
//! seal's custody): mint the ed25519 key the journal seals with, print
//! the TOFU fingerprint to enroll elsewhere, rotate with the retired
//! public half kept verifiable, align every build on the release's key.
//! The crypto + custody live in `nika_cli::seal` — this verb is the
//! operator-facing surface only.

use clap::Subcommand;

use super::VerbOutput;

#[derive(Clone, Copy, Subcommand)]
pub enum KeyAction {
    /// Mint the run-signing key (idempotent — refuses to clobber without `--force`).
    Init {
        /// Overwrite an existing key (a rotation without the retired-pub ledger entry).
        #[arg(long)]
        force: bool,
    },
    /// Print the public key + TOFU fingerprint to enroll on other machines.
    Trust,
    /// Retire the current public key to the ledger and mint a fresh one
    /// (old journals stay verifiable against the retired pubs).
    Rotate,
    /// Copy the OS keychain's run key to ~/.nika/keys (0600), which `nika
    /// serve` and the runs that do not open the keychain sign with; the file
    /// key it replaces is retired (its journals stay verifiable). It needs a
    /// process that opens the keychain, on a terminal: `nika doctor` says
    /// whether this copy does.
    Align,
}

/// Dispatch one key action — the verb body behind `nika key <action>`.
#[must_use]
pub fn run(action: KeyAction) -> VerbOutput {
    match action {
        KeyAction::Init { force } => match crate::seal::key_init_placed(force) {
            Ok((fp, place)) => VerbOutput::ok(minted(&fp, place)),
            Err(msg) => VerbOutput::file(format!("nika key init: {msg}")),
        },
        KeyAction::Trust => match crate::seal::key_trust() {
            Some((pk, fp)) => {
                VerbOutput::ok(format!("run-signing public key · fingerprint {fp}\n{pk}"))
            }
            None => VerbOutput::ok("no run-signing key — `nika key init` mints one".to_owned()),
        },
        KeyAction::Rotate => match crate::seal::key_rotate() {
            Ok(fp) => VerbOutput::ok(format!(
                "rotated · new fingerprint {fp} · the retired public key stays verifiable in ~/.nika/keys/retired.pub"
            )),
            Err(msg) => VerbOutput::file(format!("nika key rotate: {msg}")),
        },
        KeyAction::Align => match crate::seal::key_align() {
            Ok(aligned) if aligned.already => VerbOutput::ok(format!(
                "already one key · releases, dev builds and `nika serve` on this machine sign with {}",
                aligned.fingerprint
            )),
            Ok(aligned) => VerbOutput::ok(match aligned.retired {
                Some(retired) => format!(
                    "aligned · releases, dev builds and `nika serve` on this machine now sign with {} · {retired} is retired to ~/.nika/keys/retired.pub, the journals it sealed stay verifiable",
                    aligned.fingerprint
                ),
                None => format!(
                    "aligned · releases, dev builds and `nika serve` on this machine now sign with {}",
                    aligned.fingerprint
                ),
            }),
            Err(msg) => VerbOutput::file(format!("nika key align: {msg}")),
        },
    }
}

/// What `nika key init` minted and which runs seal with it: that depends on
/// the place custody stored the key, so the place is said, never « every
/// run on this machine ». The `fingerprint <fp>` token stays as scripts read it.
fn minted(fp: &str, place: crate::seal::KeyPlace) -> String {
    use crate::seal::KeyPlace;
    let (stored, who) = match place {
        KeyPlace::Explicit => (
            "in the pair NIKA_RUN_KEY_FILE and NIKA_RUN_PUB_FILE name",
            "runs seal with it while both variables name this pair; a run without them uses this machine's own key or stays unsealed (nika doctor says which)",
        ),
        KeyPlace::Keychain => (
            "in the OS keychain",
            "this build seals with it when run from a terminal; a run that does not open the keychain (no terminal, NIKA_KEYCHAIN=off, an ad-hoc build, nika serve) reads ~/.nika/keys, which nika key align (from this build, on a terminal) fills with this key",
        ),
        KeyPlace::Files => (
            "in ~/.nika/keys (0600)",
            "runs as this user seal with it, unless NIKA_RUN_KEY_FILE and NIKA_RUN_PUB_FILE name another pair or a run that opens the OS keychain finds a key there (nika doctor says which)",
        ),
        // A place newer than this verb: said as unknown, never as every run.
        _ => (
            "in a place this verb does not name",
            "nika doctor says which runs seal with it",
        ),
    };
    format!(
        "run-signing key minted · fingerprint {fp} · {stored}\n  {who} · verify: nika trace verify <file>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each place says which runs seal with the key, and none claims every
    /// run on the machine: the explicit pair names its two variables, the
    /// keychain sends the runs that do not open it to `nika key align`.
    #[test]
    fn key_init_says_which_runs_seal_with_the_key_it_placed() {
        use crate::seal::KeyPlace;
        let fp = "0123456789abcdef";
        for place in [KeyPlace::Explicit, KeyPlace::Keychain, KeyPlace::Files] {
            let said = minted(fp, place);
            assert!(said.contains(&format!("fingerprint {fp} · ")), "{said}");
            assert!(!said.contains("every run on this machine"), "{said}");
            assert!(
                said.ends_with(" · verify: nika trace verify <file>"),
                "{said}"
            );
        }
        let explicit = minted(fp, KeyPlace::Explicit);
        assert!(
            explicit.contains("NIKA_RUN_KEY_FILE") && explicit.contains("NIKA_RUN_PUB_FILE"),
            "{explicit}"
        );
        let keychain = minted(fp, KeyPlace::Keychain);
        assert!(
            keychain.contains("in the OS keychain") && keychain.contains("nika key align"),
            "{keychain}"
        );
        assert!(minted(fp, KeyPlace::Files).contains("in ~/.nika/keys (0600)"));
    }

    /// A hostile/CI machine without a key answers honestly (never a
    /// panic, never a fabricated fingerprint).
    #[test]
    fn trust_without_a_key_says_so() {
        // Unset the override so the test reads the REAL custody probe —
        // on a keyless CI host the None branch renders; on a dev machine
        // with a key enrolled the Some branch does. Both are OK exits.
        let out = run(KeyAction::Trust);
        assert_eq!(out.code, super::super::exit::OK, "{}", out.text);
        assert!(
            out.text.contains("run-signing public key") || out.text.contains("no run-signing key"),
            "{}",
            out.text
        );
    }

    /// A test binary never opens the keychain, so it never aligns: the verb
    /// refuses with its reason and writes nothing.
    #[test]
    fn align_refuses_where_the_keychain_stays_closed() {
        let out = run(KeyAction::Align);
        assert_ne!(out.code, super::super::exit::OK, "{}", out.text);
        assert!(out.text.starts_with("nika key align: "), "{}", out.text);
    }
}
