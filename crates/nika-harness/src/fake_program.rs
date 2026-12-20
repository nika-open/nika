// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The fake programs the tests start, written so that Linux starts them (#2497).
//!
//! Under `cargo test` every test is a thread of one process. A test that writes a program
//! holds a write descriptor on it for a moment, and a `fork` by another test in that moment
//! copies the descriptor into a child that has not reached `exec` yet. Until that child
//! execs, the file still counts as open for writing, so starting it fails with
//! `Text file busy` (ETXTBSY), from whichever code starts it. Those starts belong to the
//! code under test (a seat's spawn, its version probe, its login check), so no retry in a
//! test could reach them.
//!
//! [`write`] closes the window where it opens: a short-lived `sh` writes the file, so the
//! test process never holds a write descriptor on it, and a fork elsewhere has none to copy.
//! The program is a fresh file each time, so a descriptor an earlier write of the same path
//! left behind does not count against it either.

use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Stdio;

/// Write `script` to `path` with `mode`, from a child process (see the module).
#[allow(
    clippy::disallowed_types,
    reason = "the test's own writer process; the code under test starts the program through its seams"
)]
pub(crate) fn write(path: &Path, script: &str, mode: u32) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => panic!("cannot replace {}: {error}", path.display()),
    }
    let mut writer = std::process::Command::new("/bin/sh")
        .args(["-c", r#"cat > "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the writer starts");
    let mut handed = writer.stdin.take().expect("the writer's stdin");
    handed
        .write_all(script.as_bytes())
        .expect("the script reaches the writer");
    drop(handed);
    let status = writer.wait().expect("the writer ends");
    assert!(status.success(), "writing {}: {status}", path.display());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("mode");
}

/// [`write`] with the executable mode every fake program but one uses.
pub(crate) fn executable(path: &Path, script: &str) {
    write(path, script, 0o755);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// The witness: programs written here start while other threads fork without pause, the
    /// condition that made a plain write fail with `Text file busy` on Linux. Writing the same
    /// programs with `std::fs::write` instead fails this test there.
    #[test]
    #[allow(
        clippy::disallowed_types,
        clippy::disallowed_methods,
        reason = "the witness forks from OS threads, as the test runner's threads do"
    )]
    fn a_program_written_here_starts_while_other_threads_fork() {
        let dir = tempfile::tempdir().expect("dir");
        let done = Arc::new(AtomicBool::new(false));
        let forkers: Vec<_> = (0..4)
            .map(|_| {
                let done = Arc::clone(&done);
                std::thread::spawn(move || {
                    while !done.load(Ordering::Relaxed) {
                        let _ = std::process::Command::new("true").status();
                    }
                })
            })
            .collect();
        let writers: Vec<_> = (0..8)
            .map(|writer| {
                let dir = dir.path().to_path_buf();
                std::thread::spawn(move || -> Result<(), String> {
                    for round in 0..25 {
                        let program = dir.join(format!("program-{writer}-{round}"));
                        executable(&program, "#!/bin/sh\nexit 0\n");
                        let status = std::process::Command::new(&program)
                            .status()
                            .map_err(|error| format!("{}: {error}", program.display()))?;
                        if !status.success() {
                            return Err(format!("{}: {status}", program.display()));
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        let failures: Vec<String> = writers
            .into_iter()
            .filter_map(|writer| match writer.join() {
                Ok(Ok(())) => None,
                Ok(Err(failure)) => Some(failure),
                Err(_) => Some("a writer panicked".to_owned()),
            })
            .collect();
        done.store(true, Ordering::Relaxed);
        for forker in forkers {
            forker.join().expect("a forker ends");
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// A program written over an existing file is a new file with the new script and mode.
    #[test]
    #[allow(
        clippy::disallowed_types,
        reason = "the rewritten program is started to read what it says"
    )]
    fn a_rewrite_replaces_the_file_and_its_mode() {
        let dir = tempfile::tempdir().expect("dir");
        let program = dir.path().join("codex");
        std::fs::write(&program, "old").expect("an earlier file");
        write(&program, "#!/bin/sh\necho new\n", 0o644);
        assert_eq!(
            std::fs::read_to_string(&program).expect("read"),
            "#!/bin/sh\necho new\n"
        );
        let mode = std::fs::metadata(&program)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644);
        executable(&program, "#!/bin/sh\necho newer\n");
        let mode = std::fs::metadata(&program)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        let out = std::process::Command::new(&program)
            .output()
            .expect("it starts");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "newer\n");
    }
}
