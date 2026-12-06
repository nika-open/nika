// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The Codex seat's spawn-time attestation, made with no request behind
//! it.
//!
//! The runtime row `nika doctor` prints for a seat tells its ACP speaker,
//! which is another program at another version. It says nothing of
//! `codex exec`, the command an `infer:` task rides, and that command is
//! admitted only on the minors where its tool-free profile was measured.
//! This is the attestation a run makes before its prompt
//! ([`CodexExec::probe_identity`]), made alone: the binary's version, the
//! profile measured on that minor, its feature states read back, and on a
//! minor whose profile carries one, the model catalog handed over and read
//! back. No request exists, so nothing is sent.
//!
//! An attestation that passes is not a promise of an answer: a run attests
//! again, and the seat may still refuse it (its sign-in, a model it does
//! not carry).

use super::{CodexExec, InferGradeError, control_dir, execution};

/// Make the Codex seat's spawn-time attestation ahead of any request, for
/// a sync caller (the doctor surface is sync by design). It answers the
/// `MAJOR.MINOR` the binary's own `--version` gave once the profile
/// measured on that minor was read back.
///
/// The attestation runs on a one-shot runtime hosted by a scoped thread,
/// so a caller inside an async context does not panic.
///
/// # Errors
///
/// [`InferGradeError::Refused`] when the attestation refuses, in the words
/// a run refuses with before any prompt. [`InferGradeError::Execution`] or
/// [`InferGradeError::Unanswered`] when it could not be made (a binary
/// that does not start, a probe that did not answer): nothing is known of
/// the route then.
pub fn codex_preflight_sync() -> Result<(u32, u32), InferGradeError> {
    on_own_runtime(&CodexExec::new())
}

fn on_own_runtime(codex: &CodexExec) -> Result<(u32, u32), InferGradeError> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| execution(format!("attestation runtime: {e}")))?
                    .block_on(attest(codex))
            })
            .join()
            .unwrap_or_else(|_| {
                Err(execution(
                    "the attestation stopped before it answered".to_owned(),
                ))
            })
    })
}

/// The attestation of one binary. What the profile hands the seat lands in
/// a directory of its own, removed when the reading ends.
async fn attest(codex: &CodexExec) -> Result<(u32, u32), InferGradeError> {
    let control = control_dir()?;
    Ok(codex.probe_identity(control.path()).await?.version)
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::super::catalog_tests::{
        CAPTURING_BODY, EFFECTIVE_IS_THE_FILE, catalog_minor, ships,
    };
    use super::super::tests::{scripted_codex, scripted_codex_with};
    use super::*;

    /// Whether a prompt ever reached the scripted seat's body.
    fn prompted(dir: &std::path::Path) -> bool {
        dir.join("prompt-capture.txt").exists()
    }

    /// A measured minor whose profile is the flags alone attests, from a
    /// sync caller, and nothing reaches the seat's body.
    #[test]
    fn a_measured_flags_minor_attests_with_no_prompt() {
        let (dir, bin) = scripted_codex(CAPTURING_BODY);
        let version = on_own_runtime(&CodexExec::with_command(bin)).expect("0.160 is measured");
        assert_eq!(version, (0, 160));
        assert!(!prompted(dir.path()), "the attestation sent a prompt");
    }

    /// A measured minor whose profile carries a catalog attests once the
    /// catalog in effect is the one handed over, and the control directory
    /// is gone when the reading ends.
    #[test]
    fn a_measured_catalog_minor_attests_and_leaves_nothing_behind() {
        let prelude = catalog_minor(
            "false",
            &ships(),
            &format!(
                "dirname \"$catalog\" > \"$(dirname \"$0\")/control.txt\"; {EFFECTIVE_IS_THE_FILE}"
            ),
        );
        let (dir, bin) = scripted_codex_with(&prelude, CAPTURING_BODY);
        let version = on_own_runtime(&CodexExec::with_command(bin)).expect("0.174 is measured");
        assert_eq!(version, (0, 174));
        assert!(!prompted(dir.path()), "the attestation sent a prompt");
        let control = std::fs::read_to_string(dir.path().join("control.txt"))
            .expect("the catalog in effect was read back");
        let control = std::path::Path::new(control.trim());
        assert!(control.is_absolute(), "{}", control.display());
        assert!(!control.exists(), "{} was left behind", control.display());
    }

    /// A minor that was never measured refuses in the words a run refuses
    /// with: the version it saw and the minors that were measured.
    #[test]
    fn an_unmeasured_minor_refuses_in_the_runs_own_words() {
        let prelude =
            "if [ \"${1:-}\" = --version ]; then printf '%s\\n' 'codex-cli 0.175.0'; exit 0; fi";
        let (dir, bin) = scripted_codex_with(prelude, CAPTURING_BODY);
        let refused = on_own_runtime(&CodexExec::with_command(bin)).expect_err("0.175 is not");
        assert!(
            matches!(refused, InferGradeError::Refused { .. }),
            "{refused:?}"
        );
        let witness = refused.witness();
        for term in ["0.175", "0.160, 0.162, 0.174", "no prompt is sent"] {
            assert!(witness.contains(term), "missing {term:?} in {witness}");
        }
        assert!(!prompted(dir.path()), "the attestation sent a prompt");
    }

    /// A catalog that stays live after the hand-over is a refusal here as
    /// it is in a run.
    #[test]
    fn a_catalog_that_stays_live_refuses_here_too() {
        let prelude = catalog_minor("false", &ships(), &ships());
        let (dir, bin) = scripted_codex_with(&prelude, CAPTURING_BODY);
        let refused = on_own_runtime(&CodexExec::with_command(bin)).expect_err("still live");
        assert!(
            matches!(refused, InferGradeError::Refused { .. }),
            "{refused:?}"
        );
        assert!(
            refused.witness().contains("the catalog in effect keeps"),
            "{}",
            refused.witness()
        );
        assert!(!prompted(dir.path()), "the attestation sent a prompt");
    }

    /// A binary that does not start leaves the route unknown: an execution
    /// failure, never a refusal a reader would take for a judgement.
    #[test]
    fn a_binary_that_does_not_start_is_not_a_refusal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("codex");
        let failed = on_own_runtime(&CodexExec::with_command(missing)).expect_err("no binary");
        assert!(
            matches!(failed, InferGradeError::Execution { .. }),
            "{failed:?}"
        );
        assert!(
            failed.witness().contains("cannot spawn"),
            "{}",
            failed.witness()
        );
    }
}
