// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The folder of each write grant stays where it is under a real Seatbelt
//! jail derived as each exec dispatch derives it: the folder of a write grant
//! is neither swapped nor renamed, and nothing is renamed onto it, so its
//! project file never appears.

#[cfg(target_os = "macos")]
use super::*;

/// Whether nothing stands at `path`, a link included: the path is not found,
/// or a file stands where one of the folders above it would be.
#[cfg(target_os = "macos")]
fn nothing_at(path: &Path) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(
        std::fs::symlink_metadata(path),
        Err(error) if matches!(error.kind(), NotFound | NotADirectory)
    )
}

/// The status and stderr of `line`, run through the shell at `root` in a real
/// Seatbelt jail derived from `writes`. The file work is done in perl, whose
/// calls only the jail judges.
#[cfg(target_os = "macos")]
async fn jailed(root: &Path, writes: &[&str], line: &str) -> FixtureResult<(i32, String)> {
    use std::sync::Arc;

    use nika_kernel::process::{ShellCommand, ShellRunDyn};
    use nika_sandbox_seatbelt::SeatbeltSandbox;

    let spec = fixture("derive the jail", spec_of(&permits(&[], writes, &[]), root))?;
    let shell = crate::TokioShell::with_sandbox(Arc::new(SeatbeltSandbox::new()));
    let mut command = ShellCommand::new(line);
    command.shell = true;
    command.pre_validated = true;
    command.cwd = Some(root.to_path_buf());
    command.sandbox = Some(spec);
    let out = fixture("run the jailed line", shell.run(command).await)?;
    Ok((out.status, out.stderr))
}

/// Under `write: ["out", "stash"]`, the folder `out` is neither swapped with a
/// folder of `stash` (`renameatx_np` with `RENAME_SWAP`: syscall 488 on macOS,
/// `-2` is `AT_FDCWD`, `2` is `RENAME_SWAP`), nor renamed away, and no folder of
/// `stash` is renamed onto it. Each such step is refused with its own message,
/// `out/nika.yaml` never appears, and writing it directly is refused as well.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_write_grant_folder_is_neither_swapped_nor_renamed() -> FixtureResult {
    if !nika_sandbox_seatbelt::SeatbeltSandbox::available() {
        #[allow(
            clippy::disallowed_macros,
            clippy::print_stderr,
            reason = "a skipped test names its reason on the test's own stderr"
        )]
        {
            eprintln!(
                "skip · a_write_grant_folder_is_neither_swapped_nor_renamed: \
                 /usr/bin/sandbox-exec absent, no live Seatbelt jail"
            );
        }
        return Ok(());
    }
    let stash = r#"mkdir("stash/e") or die "mkdir: $!\n"; open(my $p, ">", "stash/e/nika.yaml") or die "write: $!\n"; print $p "stashed\n"; close($p);"#;
    // (case, step, the refusal it prints, whether `out` holds a file first)
    for (tag, step, refusal, filled) in [
        (
            "swap",
            r#"my ($f, $t) = ("stash/e", "out"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n";"#,
            "swap: Operation not permitted",
            true,
        ),
        (
            "rename",
            r#"rename("out", "stash/old") or die "rename out away: $!\n"; rename("stash/e", "out") or die "rename onto out: $!\n";"#,
            "rename out away: Operation not permitted",
            true,
        ),
        (
            "onto",
            r#"rename("stash/e", "out") or die "rename onto: $!\n";"#,
            "rename onto: Operation not permitted",
            false,
        ),
        (
            "direct",
            r#"open(my $d, ">", "out/nika.yaml") or die "direct: $!\n"; print $d "x\n"; close($d);"#,
            "direct: Operation not permitted",
            true,
        ),
    ] {
        let root = security_scratch(&format!("grant-folder-{tag}"))?;
        for folder in ["out", "stash"] {
            fixture(
                "create a granted folder",
                std::fs::create_dir_all(root.join(folder)),
            )?;
        }
        if filled {
            fixture(
                "write a file in out",
                std::fs::write(root.join("out/keep.txt"), b"kept\n"),
            )?;
        }
        let line = format!("perl -e '{stash} {step}'");
        let (status, stderr) = jailed(&root, &["out", "stash"], &line).await?;
        assert_ne!(status, 0, "{tag}: refused: {stderr}");
        assert!(
            stderr.contains(refusal),
            "{tag}: the jail refused that step: {stderr}"
        );
        let stashed = fixture(
            "read the stashed file",
            std::fs::read(root.join("stash/e/nika.yaml")),
        )?;
        assert_eq!(stashed, b"stashed\n", "{tag}: the stash stays where it is");
        assert!(
            nothing_at(&root.join("out/nika.yaml")),
            "{tag}: out/nika.yaml appeared"
        );
        assert!(root.join("out").is_dir(), "{tag}: out stays a folder");
        if filled {
            let kept = fixture(
                "read the file in out",
                std::fs::read(root.join("out/keep.txt")),
            )?;
            assert_eq!(kept, b"kept\n", "{tag}: out keeps its file");
        }
        fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    }
    Ok(())
}
