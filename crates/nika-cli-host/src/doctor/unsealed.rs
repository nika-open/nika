// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Why a run that kept a journal left it unsealed, and what makes the next
//! run seal. The seal path names its own reason first ([`SealOutcome`](nika_dap::journal::SealOutcome): no
//! semantic hash, a secret that does not open, a public half that is not its
//! own, a signature that did not mint). Only where no key was handed over is
//! custody read, and then quietly ([`nika_dap::seal::quiet_custody`]:
//! configuration, file metadata and the keychain item's attributes, never its
//! data, never a prompt). Beside a keychain key this process does not open,
//! the fix is the command that mints a key in the files, since the bare
//! `nika key init` refuses there; where the keychain was not asked or did not
//! answer, the note never says « on this machine » and names, for Linux, the
//! command that copies the keychain's key as well.

use std::path::PathBuf;

use nika_dap::journal::SealOutcome;
use nika_dap::seal::{Custody, KeyFile, KeyMiss, KeychainUse};

/// Why a journal stayed unsealed, and what seals the next run.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct UnsealedNote {
    /// One word of a closed set: `no-key` (no run key this process reads:
    /// the keychain holds none, or whether it does is unknown and `fix` says
    /// what to do either way) · `keychain-not-opened` (the OS keychain holds
    /// the run key and this process does not open it) · `key-refused` (a key
    /// is there and custody refuses it, or the keychain did not hand it
    /// over) · `not-minted` (no key changes it: the workflow has no semantic
    /// hash, or the signature did not mint).
    pub why: &'static str,
    /// The same reason in words, for the human line.
    pub words: &'static str,
    /// What makes later runs seal. It never carries an absolute path: a key
    /// file is named `~/.nika/keys/run-signing.key` or `"$NIKA_RUN_KEY_FILE"`.
    pub fix: String,
}

impl UnsealedNote {
    /// A note from its three parts: `why` is one word of the closed set.
    #[must_use]
    pub fn new(why: &'static str, words: &'static str, fix: impl Into<String>) -> Self {
        Self {
            why,
            words,
            fix: fix.into(),
        }
    }
}

const NO_KEY: &str = "no-key";
const KEYCHAIN_NOT_OPENED: &str = "keychain-not-opened";
const KEY_REFUSED: &str = "key-refused";
const NOT_MINTED: &str = "not-minted";
const KEY_INIT: &str = "nika key init";
/// Mints a key in the 0600 files whatever the keychain holds, and never
/// replaces one that is there: it works on every copy.
const KEY_FILES: &str = "NIKA_KEYCHAIN=off nika key init";
/// The 0600 fallback's secret file, named from the home whatever it is.
const FALLBACK_KEY: &str = "~/.nika/keys/run-signing.key";
/// The explicit pair's secret file, named by its variable.
const EXPLICIT_KEY: &str = "\"$NIKA_RUN_KEY_FILE\"";
const UNREAD: &str = "the run key file cannot be read by this user";

/// Why a run whose seal path ended in `outcome` kept its journal unsealed:
/// the seal path's own reason when it has one; else, when no key was handed
/// over, custody as `probe` reads it (called then only). `None` when the
/// journal sealed or no journal was kept.
#[must_use]
pub fn unsealed_note(
    outcome: SealOutcome,
    probe: impl FnOnce() -> Custody,
) -> Option<UnsealedNote> {
    let note = match outcome {
        SealOutcome::Sealed | SealOutcome::NoJournal => return None,
        SealOutcome::NoHash => UnsealedNote::new(
            NOT_MINTED,
            "this workflow has no semantic hash for a seal to bind",
            "no run key changes it: one of its tasks has a form this engine cannot hash",
        ),
        SealOutcome::NoKey(KeyMiss::Unopened) => UnsealedNote::new(
            KEY_REFUSED,
            "the run key does not open with NIKA_RUN_KEY_PASSWORD, or is damaged",
            "set NIKA_RUN_KEY_PASSWORD to the password the key was minted with, or restore the key",
        ),
        SealOutcome::NoKey(KeyMiss::NotOwn) => UnsealedNote::new(
            KEY_REFUSED,
            "the run key's public half is missing or is not its own",
            "restore the public half minted with that key",
        ),
        // No secret this process reads (or a miss newer than this host).
        SealOutcome::NoKey(_) => custody_note(&probe()),
        SealOutcome::NotMinted => UnsealedNote::new(
            NOT_MINTED,
            "the run key opened, but its signature did not mint",
            "run it again",
        ),
        // An outcome newer than this host: said as unknown, never guessed.
        _ => UnsealedNote::new(NOT_MINTED, "this run minted no seal", "nika doctor"),
    };
    Some(note)
}

/// Why custody handed over no key, in the doctor's order: the explicit pair
/// is the whole custody, a fallback file custody refuses comes next, then
/// what the keychain is known (or not known) to hold.
fn custody_note(custody: &Custody) -> UnsealedNote {
    if let Some(explicit) = &custody.explicit {
        return explicit_note(explicit);
    }
    match &custody.fallback {
        Some((_, KeyFile::Exposed(_))) => UnsealedNote::new(
            KEY_REFUSED,
            "the run key file is readable by others",
            format!("chmod 600 {FALLBACK_KEY}"),
        ),
        Some((_, KeyFile::Absent)) | None => keychain_note(custody.keychain, custody.keychain_key),
        // A file is there that the signing loader could not read.
        Some(_) => UnsealedNote::new(
            KEY_REFUSED,
            UNREAD,
            format!("make {FALLBACK_KEY} this user's own, mode 600"),
        ),
    }
}

/// No explicit pair and no key file: what the keychain is known to hold
/// decides, and a keychain that was not asked or did not answer is never
/// read as an empty one.
fn keychain_note(keychain: KeychainUse, holds: Option<bool>) -> UnsealedNote {
    match (holds, keychain == KeychainUse::Opened) {
        (Some(false), _) => UnsealedNote::new(NO_KEY, "no run key on this machine", KEY_INIT),
        (Some(true), false) => UnsealedNote::new(
            KEYCHAIN_NOT_OPENED,
            "the run key is in the OS keychain, which this process does not open",
            format!("{KEY_FILES} (a new key in ~/.nika/keys, the keychain's left as it is)"),
        ),
        (Some(true), true) => UnsealedNote::new(
            KEY_REFUSED,
            "the OS keychain holds a run key this run could not read",
            "unlock the OS keychain and let nika read it",
        ),
        (None, false) => UnsealedNote::new(
            NO_KEY,
            "no run key this process reads, and it does not open the OS keychain",
            format!(
                "{KEY_FILES}, or, on Linux, nika key align on a terminal when the OS keychain holds one"
            ),
        ),
        (None, true) => UnsealedNote::new(
            NO_KEY,
            "no run key this run could read, and the OS keychain did not say whether it holds one",
            format!("{KEY_INIT}, or unlock the OS keychain when it holds one"),
        ),
    }
}

/// The explicit pair is the whole custody: it signs, or the run stays
/// unsealed (it never falls through to another key).
fn explicit_note(explicit: &Result<(PathBuf, KeyFile), String>) -> UnsealedNote {
    match explicit {
        // The doctor's run-key row names why the pair is refused.
        Err(_) => UnsealedNote::new(
            KEY_REFUSED,
            "the pair NIKA_RUN_KEY_FILE and NIKA_RUN_PUB_FILE name is refused",
            "nika doctor",
        ),
        // `nika key init` writes the pair the two variables name.
        Ok((_, KeyFile::Absent)) => UnsealedNote::new(
            NO_KEY,
            "the pair NIKA_RUN_KEY_FILE names holds no key",
            KEY_INIT,
        ),
        Ok((_, KeyFile::Exposed(_))) => UnsealedNote::new(
            KEY_REFUSED,
            "the run key file is readable by others",
            format!("chmod 600 {EXPLICIT_KEY}"),
        ),
        Ok(_) => UnsealedNote::new(
            KEY_REFUSED,
            UNREAD,
            format!("make {EXPLICIT_KEY} this user's own, mode 600"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> PathBuf {
        PathBuf::from("/home/u/.nika/keys/run-signing.key")
    }

    fn custody(keychain: KeychainUse, fallback: KeyFile) -> Custody {
        Custody::new(None, keychain, Some((key(), fallback)))
    }

    /// No key file, and what the keychain's attributes say it holds.
    fn holding(keychain: KeychainUse, keychain_key: Option<bool>) -> Custody {
        custody(keychain, KeyFile::Absent).with_keys(None, keychain_key, None, None)
    }

    /// The explicit pair as custody finds it.
    fn explicit(pair: Result<KeyFile, &str>) -> Custody {
        let pair = pair
            .map(|state| (PathBuf::from("/etc/nika/run.key"), state))
            .map_err(str::to_owned);
        Custody::new(Some(pair), KeychainUse::Off, None)
    }

    /// Each row's custody gives that `why` and `fix`, in the closed set, on
    /// one human line, with no absolute path; a keychain not known to be
    /// empty is never « on this machine » nor the bare `nika key init`, which
    /// refuses beside a keychain key, and nothing sends the person to another
    /// copy: the published macOS release does not open the keychain either.
    fn check(rows: Vec<(&str, Custody, &str, &str)>) {
        let closed = [NO_KEY, KEYCHAIN_NOT_OPENED, KEY_REFUSED, NOT_MINTED];
        for (row, held, why, fix) in rows {
            let note = custody_note(&held);
            assert_eq!((note.why, note.fix.as_str()), (why, fix), "{row}");
            assert!(closed.contains(&note.why), "{row}: {note:?}");
            // The words sit between two ` · ` on one human line.
            assert!(
                note.words.len() > 16 && !note.words.contains(['\n', '·']),
                "{row}: {note:?}"
            );
            assert!(
                !note.fix.contains("/home/") && !note.fix.contains("/etc/"),
                "no absolute path rides the frame: {row}: {note:?}"
            );
            if held.explicit.is_none() && held.keychain_key != Some(false) {
                assert!(!note.words.contains("on this machine"), "{row}: {note:?}");
                assert_ne!(note.fix, KEY_INIT, "never key init alone: {row}");
            }
            assert!(!note.fix.contains("signed release"), "{row}: {note:?}");
            if held.keychain_key == Some(true) {
                assert!(!note.fix.contains("key align"), "{row}: {note:?}");
            }
        }
    }

    /// No key file and no explicit pair: a keychain known to be empty is
    /// the only « on this machine » and the only bare `nika key init`; one
    /// known to hold a key this process does not open is the command that mints
    /// one in the files; one not asked (keychain off, a test binary, a resident,
    /// no probe off macOS) or that did not answer (a locked keychain) names
    /// that command and, for Linux, the one that copies the keychain's key.
    #[test]
    fn a_keychain_not_known_to_be_empty_is_never_told_key_init_alone() {
        use KeychainUse::{AdHoc, NoTerminal, Off, Opened, Resident, TestBinary};
        let files = "NIKA_KEYCHAIN=off nika key init (a new key in ~/.nika/keys, the keychain's left as it is)";
        let both = "NIKA_KEYCHAIN=off nika key init, or, on Linux, nika key align on a terminal when the OS keychain holds one";
        let unlock = "nika key init, or unlock the OS keychain when it holds one";
        let unread = "unlock the OS keychain and let nika read it";
        check(vec![
            (
                "piped, empty",
                holding(NoTerminal, Some(false)),
                NO_KEY,
                KEY_INIT,
            ),
            (
                "opened, empty",
                holding(Opened, Some(false)),
                NO_KEY,
                KEY_INIT,
            ),
            (
                "ad-hoc, held",
                holding(AdHoc, Some(true)),
                KEYCHAIN_NOT_OPENED,
                files,
            ),
            (
                "piped, held",
                holding(NoTerminal, Some(true)),
                KEYCHAIN_NOT_OPENED,
                files,
            ),
            ("keychain off", holding(Off, None), NO_KEY, both),
            (
                "piped, locked or no probe",
                holding(NoTerminal, None),
                NO_KEY,
                both,
            ),
            ("ad-hoc, locked", holding(AdHoc, None), NO_KEY, both),
            ("a test binary", holding(TestBinary, None), NO_KEY, both),
            ("a resident", holding(Resident, None), NO_KEY, both),
            ("opened, no answer", holding(Opened, None), NO_KEY, unlock),
            (
                "opened, held, unread",
                holding(Opened, Some(true)),
                KEY_REFUSED,
                unread,
            ),
        ]);
    }

    /// A key file custody refuses, or the explicit pair, names its fix
    /// portably: `~/.nika/keys/...` or `"$NIKA_RUN_KEY_FILE"`, never the
    /// absolute path a frame would carry off the machine.
    #[test]
    fn a_refused_key_file_or_pair_names_its_portable_fix() {
        let chmod = "chmod 600 ~/.nika/keys/run-signing.key";
        let own = "make ~/.nika/keys/run-signing.key this user's own, mode 600";
        let chmod_named = "chmod 600 \"$NIKA_RUN_KEY_FILE\"";
        let own_named = "make \"$NIKA_RUN_KEY_FILE\" this user's own, mode 600";
        let loose = custody(KeychainUse::Off, KeyFile::Exposed(0o644));
        let unread = custody(KeychainUse::AdHoc, KeyFile::Unreadable);
        check(vec![
            ("a key file others can read", loose, KEY_REFUSED, chmod),
            ("a key file this user cannot read", unread, KEY_REFUSED, own),
            (
                "explicit, no key yet",
                explicit(Ok(KeyFile::Absent)),
                NO_KEY,
                KEY_INIT,
            ),
            (
                "explicit, refused",
                explicit(Err("one alone")),
                KEY_REFUSED,
                "nika doctor",
            ),
            (
                "explicit, loose",
                explicit(Ok(KeyFile::Exposed(0o640))),
                KEY_REFUSED,
                chmod_named,
            ),
            (
                "explicit, unread",
                explicit(Ok(KeyFile::Private)),
                KEY_REFUSED,
                own_named,
            ),
        ]);
    }

    /// The seal path's own reason wins: custody is read only where no key
    /// was handed over, and a sealed or journal-less run gets no note. No
    /// seal-path reason sends to `nika doctor`, which reads custody and
    /// would find the key fine.
    #[test]
    fn the_seal_path_names_its_reason_and_custody_is_read_only_without_a_key() {
        let asked = std::cell::Cell::new(0_u8);
        let probe = || {
            asked.set(asked.get() + 1);
            holding(KeychainUse::NoTerminal, Some(false))
        };
        assert_eq!(unsealed_note(SealOutcome::Sealed, probe), None);
        assert_eq!(unsealed_note(SealOutcome::NoJournal, probe), None);
        let reasons = [
            (SealOutcome::NoHash, NOT_MINTED, "no run key changes it"),
            (
                SealOutcome::NoKey(KeyMiss::Unopened),
                KEY_REFUSED,
                "NIKA_RUN_KEY_PASSWORD",
            ),
            (
                SealOutcome::NoKey(KeyMiss::NotOwn),
                KEY_REFUSED,
                "the public half",
            ),
            (SealOutcome::NotMinted, NOT_MINTED, "run it again"),
        ];
        for (outcome, why, fix) in reasons {
            let note = unsealed_note(outcome, probe).expect("an unsealed note");
            assert_eq!(note.why, why, "{outcome:?}");
            assert!(note.fix.contains(fix), "{outcome:?}: {note:?}");
            assert!(!note.fix.contains("nika doctor"), "{outcome:?}: {note:?}");
            assert!(!note.words.contains(['\n', '·']), "{outcome:?}: {note:?}");
        }
        assert_eq!(asked.get(), 0, "the seal path's reason never reads custody");
        let keyless =
            unsealed_note(SealOutcome::NoKey(KeyMiss::Absent), probe).expect("a keyless note");
        assert_eq!((keyless.why, keyless.fix.as_str()), (NO_KEY, KEY_INIT));
        assert_eq!(asked.get(), 1, "no key handed over: custody read once");
    }
}
