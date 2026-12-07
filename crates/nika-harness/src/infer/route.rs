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

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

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

/// The Codex seat's native route as a selection reads it: the version alone, judged as a run
/// judges it before its prompt (`--version` names the product, on a minor the tool-free
/// profile was measured on). The selection judges the version only; the run still judges
/// everything (its features, its catalog) before its prompt, and never reads this.
///
/// `Some(reason)`, in the run's own words, when this machine's `codex` answers a version the
/// engine refuses. `None` when it answers a measured minor, when no answer came within
/// `limit` (unknown is never refused), when no `codex` is on `PATH`, and when host programs
/// are switched off: nothing is spawned then.
#[must_use]
pub fn codex_native_refusal(limit: Duration) -> Option<String> {
    if crate::hosts_switched_off() {
        return None;
    }
    reading_of(&codex_on_path()?, limit).ok().flatten()
}

/// The first `codex` file on `PATH`.
fn codex_on_path() -> Option<PathBuf> {
    #[allow(clippy::disallowed_methods)] // PATH walk · presence only, as the probe's
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join("codex"))
        .find(|candidate| candidate.is_file())
}

/// One binary's version judged within `limit`: `Ok(Some(reason))` refused, `Ok(None)` a
/// measured minor, `Err(())` no answer (a binary that does not start, too slow).
fn reading_of(binary: &Path, limit: Duration) -> Result<Option<String>, ()> {
    let answer = version_answer(binary, limit).ok_or(())?;
    let judged = super::judge_identity(binary, &answer)
        .and_then(|version| super::tool_free::admit_version(version).map(|_| ()));
    match judged {
        Ok(()) => Ok(None),
        Err(InferGradeError::Refused { witness }) => Ok(Some(crate::quote::quoted(&witness))),
        Err(_) => Err(()),
    }
}

/// The most a version answer may weigh on each stream before it is read as no answer.
const MAX_VERSION_BYTES: usize = 64 * 1024;

/// `binary --version` in its own process group, bounded by `limit`: past it the whole group
/// (the native binary an npm launcher starts included) is killed and nothing is answered. An
/// answer heavier than [`MAX_VERSION_BYTES`] is no answer either.
fn version_answer(binary: &Path, limit: Duration) -> Option<String> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()?;
                runtime.block_on(async {
                    let child = tokio::process::Command::new(binary)
                        .arg("--version")
                        .env_clear()
                        .envs(super::codex_env())
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .kill_on_drop(true)
                        .process_group(0)
                        .spawn()
                        .ok()?;
                    let group = child.id();
                    match tokio::time::timeout(limit, child.wait_with_output()).await {
                        Ok(Ok(output))
                            if output.stdout.len() <= MAX_VERSION_BYTES
                                && output.stderr.len() <= MAX_VERSION_BYTES =>
                        {
                            Some(format!(
                                "{}\n{}",
                                String::from_utf8_lossy(&output.stdout),
                                String::from_utf8_lossy(&output.stderr)
                            ))
                        }
                        _ => {
                            crate::spawn::kill_probe_group(group);
                            None
                        }
                    }
                })
            })
            .join()
            .ok()
            .flatten()
    })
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

    /// A minor that was never measured is read as refused, in the run's own words, one
    /// bounded line.
    #[test]
    fn the_selection_reads_an_unmeasured_minor_as_refused() {
        let prelude =
            "if [ \"${1:-}\" = --version ]; then printf '%s\\n' 'codex-cli 0.175.0'; exit 0; fi";
        let (_dir, bin) = scripted_codex_with(prelude, CAPTURING_BODY);
        let refusal = reading_of(&bin, Duration::from_secs(10))
            .expect("the version answered")
            .expect("0.175 is not measured");
        for term in ["0.175", "0.160, 0.162, 0.174", "no prompt is sent"] {
            assert!(refusal.contains(term), "missing {term:?} in {refusal}");
        }
        assert!(!refusal.contains('\n'), "{refusal}");
    }

    /// A measured minor is no refusal.
    #[test]
    fn the_selection_reads_a_measured_minor_as_open() {
        let (_dir, bin) = scripted_codex(CAPTURING_BODY);
        assert_eq!(reading_of(&bin, Duration::from_secs(10)), Ok(None));
    }

    /// Whether `pid` is a process that still runs: gone, or a zombie waiting to be reaped,
    /// is not running.
    fn still_runs(pid: &str) -> bool {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        // `output()` spawns at once: it is built inside the runtime it needs.
        let stat = runtime
            .block_on(async {
                tokio::process::Command::new("ps")
                    .args(["-o", "stat=", "-p", pid])
                    .output()
                    .await
            })
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .unwrap_or_default();
        !stat.is_empty() && !stat.starts_with('Z')
    }

    /// A binary slower than the bound is unknown, never refused; the reading does not wait
    /// for it, and the whole process group it started stops running after it.
    #[test]
    fn a_binary_slower_than_the_bound_is_unknown_and_its_group_is_killed() {
        let prelude = "if [ \"${1:-}\" = --version ]; then /bin/sleep 30 & echo $! > \"$(dirname \"$0\")/grandchild.pid\"; wait; fi";
        let (dir, bin) = scripted_codex_with(prelude, CAPTURING_BODY);
        let started = std::time::Instant::now();
        assert_eq!(
            reading_of(&bin, Duration::from_secs(1)),
            Err(()),
            "too slow is unknown, never refused"
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        let pid_file = dir.path().join("grandchild.pid");
        let pid = (0..20)
            .find_map(|_| {
                let read = std::fs::read_to_string(&pid_file).ok();
                if read.is_none() {
                    std::thread::sleep(Duration::from_millis(100));
                }
                read
            })
            .expect("the grandchild started");
        let stopped = (0..30).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            !still_runs(pid.trim())
        });
        assert!(stopped, "the grandchild outlived the bound");
    }

    /// With host programs switched off nothing is spawned and nothing is refused.
    #[test]
    fn the_host_switch_keeps_the_selection_from_spawning() {
        assert!(
            crate::hosts_switched_off(),
            "the workspace's test environment keeps host programs off"
        );
        assert_eq!(codex_native_refusal(Duration::from_secs(1)), None);
    }
}
