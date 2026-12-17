// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A write grant beside a wider one. The path a write grant written without
//! `*`, without a trailing `/` and holding no other grant names, held inside
//! a wider write mount, takes a regular file and nothing else
//! (`SandboxSpec::fs_write_file_only`):
//! a file granted beside its folder is created, written in place and appended
//! to, and it is never removed or replaced, nor made a folder, a link or a
//! pipe, whatever stands on disk when the jail is derived. Everything else
//! stays held in `SandboxSpec::fs_write_denied`: the project paths of every
//! mount, the folder a grant written with `*` or a trailing `/` or holding
//! another grant names, the
//! folders between a grant and the wider mount, the run root and the folders
//! above it.
//!
//! The `/repo/app` paths are made up: nothing stands there on the host.

use super::*;

/// The two hold lists the derivation gives `writes` from the folder `root`:
/// the paths no write opens, then the paths that take a regular file only.
fn holds_for(writes: &[&str], root: &Path) -> FixtureResult<(Vec<String>, Vec<String>)> {
    let spec = fixture("derive the jail", spec_of(&permits(&[], writes, &[]), root))?;
    Ok((spec.fs_write_denied, spec.fs_write_file_only))
}

/// Whether nothing stands at `path`, a link included: the path is not found,
/// or a file stands where one of the folders above it would be.
fn absent(path: &Path) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(
        std::fs::symlink_metadata(path),
        Err(error) if matches!(error.kind(), NotFound | NotADirectory)
    )
}

/// A file granted beside its folder takes a regular file only, however the
/// grant spells its path; the project paths of the run root, of the folder and
/// under the file's own path stay denied.
#[test]
fn a_file_granted_beside_its_folder_takes_a_regular_file_only() -> FixtureResult {
    let mut denied = project_files("/repo/app");
    denied.extend(project_files("/repo/app/out"));
    denied.extend(project_files("/repo/app/out/x.png"));
    let file_only = vec!["/repo/app/out/x.png".to_owned()];
    for grant in [
        "out/x.png",
        "./out/x.png",
        "/repo/app/out/./x.png",
        "/repo/app/out//x.png",
    ] {
        let held = holds_for(&["out", grant], Path::new("/repo/app"))?;
        assert_eq!(held, (denied.clone(), file_only.clone()), "{grant}");
    }
    Ok(())
}

/// A grant written with a trailing `/` names a folder: held inside a wider
/// mount, its folder stays denied and takes no file. Written without it, a
/// grant that another grant passes through names a folder all the same.
#[test]
fn a_grant_with_a_trailing_slash_names_a_folder_that_stays_held() -> FixtureResult {
    let root = Path::new("/repo/app");
    for grant in ["out/a/", "/repo/app/out/a/", "out/./a/"] {
        let mut denied = project_files("/repo/app");
        denied.extend(project_files("/repo/app/out"));
        denied.extend(project_files("/repo/app/out/a"));
        denied.push("/repo/app/out/a".to_owned());
        assert_eq!(
            holds_for(&["out", grant], root)?,
            (denied, Vec::new()),
            "{grant}"
        );
    }

    let mut as_folder = project_files("/repo/app");
    for folder in ["out", "out/a", "out/a/b/x.png", "out/a/b"] {
        as_folder.extend(project_files(&format!("/repo/app/{folder}")));
    }
    as_folder.extend(["/repo/app/out/a".to_owned(), "/repo/app/out/a/b".to_owned()]);
    let file_only = vec!["/repo/app/out/a/b/x.png".to_owned()];
    for grant in ["out/a", "out/a/"] {
        let held = holds_for(&["out", grant, "out/a/b/x.png"], root)?;
        assert_eq!(held, (as_folder.clone(), file_only.clone()), "{grant}");
    }
    Ok(())
}

/// A grant whose last component is `.` or `..` names a folder, written
/// absolute as written relative: held inside a wider mount, its folder stays
/// denied and takes no file.
#[test]
fn a_grant_that_ends_in_a_dot_names_a_folder_that_stays_held() -> FixtureResult {
    let root = Path::new("/repo/app");
    for grant in [
        "/repo/app/out/a/.",
        "/repo/app/out/a/b/..",
        "out/a/.",
        "out/a/b/..",
    ] {
        let mut denied = project_files("/repo/app");
        denied.extend(project_files("/repo/app/out"));
        denied.extend(project_files("/repo/app/out/a"));
        denied.push("/repo/app/out/a".to_owned());
        assert_eq!(
            holds_for(&["out", grant], root)?,
            (denied, Vec::new()),
            "{grant}"
        );
    }
    Ok(())
}

/// The derivation reads nothing at the granted path: absent, a regular file, a
/// folder or a link that leads nowhere, the lists are the same.
#[cfg(unix)]
#[test]
fn what_stands_at_the_granted_path_changes_nothing() -> FixtureResult {
    let root = security_scratch("grant-kinds")?;
    let out = root.join("out");
    let x = out.join("x");
    let at = root.display().to_string();
    let mut denied = project_files(&at);
    denied.extend(project_files(&format!("{at}/out")));
    denied.extend(project_files(&format!("{at}/out/x")));
    let expected = (denied, vec![format!("{at}/out/x")]);
    fixture("create the granted folder", std::fs::create_dir_all(&out))?;
    let kinds: [(&str, &dyn Fn() -> std::io::Result<()>); 4] = [
        ("nothing", &|| Ok(())),
        ("a regular file", &|| std::fs::write(&x, b"one\n")),
        ("a folder", &|| std::fs::create_dir(&x)),
        ("a link that leads nowhere", &|| {
            std::os::unix::fs::symlink(out.join("gone"), &x)
        }),
    ];
    for (kind, make) in kinds {
        fixture("place the entry", make())?;
        assert_eq!(holds_for(&["out", "out/x"], &root)?, expected, "{kind}");
        if std::fs::symlink_metadata(&x).is_ok_and(|entry| entry.is_dir()) {
            fixture("remove the folder", std::fs::remove_dir(&x))?;
        } else if !absent(&x) {
            fixture("remove the entry", std::fs::remove_file(&x))?;
        }
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// The project paths of a write mount are denied although nothing stands
/// there yet.
#[test]
fn the_project_paths_of_a_write_mount_are_denied_before_they_exist() -> FixtureResult {
    assert!(absent(Path::new("/repo/app/out")), "a made-up path");
    let mut denied = project_files("/repo/app");
    denied.extend(project_files("/repo/app/out"));
    let held = holds_for(&["out"], Path::new("/repo/app"))?;
    assert_eq!(held, (denied, Vec::new()));
    Ok(())
}

/// A file granted inside the `.nika` folder of a write mount takes a regular
/// file only; the folder itself stays denied.
#[test]
fn a_file_granted_inside_a_nika_folder_leaves_the_folder_denied() -> FixtureResult {
    let mut denied = project_files("/repo/app");
    denied.extend(project_files("/repo/app/out"));
    denied.extend(project_files("/repo/app/out/.nika/notes.txt"));
    denied.extend(project_files("/repo/app/out/.nika"));
    let file_only = vec!["/repo/app/out/.nika/notes.txt".to_owned()];
    let held = holds_for(&["out", "out/.nika/notes.txt"], Path::new("/repo/app"))?;
    assert!(held.0.contains(&"/repo/app/out/.nika".to_owned()));
    assert_eq!(held, (denied, file_only));
    Ok(())
}

/// A grant that names a project path of a write mount stays denied: the
/// `.nika` folder and the project file are in the list whatever a grant
/// names, and never take a file.
#[test]
fn a_grant_that_names_a_project_path_of_a_mount_stays_denied() -> FixtureResult {
    let root = Path::new("/repo/app");
    let mut denied = project_files("/repo/app");
    denied.extend(project_files("/repo/app/out"));
    let held = holds_for(&["out", "out/nika.yaml"], root)?;
    assert_eq!(held, (denied.clone(), Vec::new()), "the project file");
    denied.extend(project_files("/repo/app/out/.nika"));
    let held = holds_for(&["out", "out/.nika"], root)?;
    assert!(held.0.contains(&"/repo/app/out/.nika".to_owned()));
    assert_eq!(held, (denied, Vec::new()), "the `.nika` folder");
    Ok(())
}

/// The folder of a mount that comes from a pattern stays held inside another,
/// although nothing stands there, and also when a grant without `*` names it.
#[test]
fn a_pattern_mount_inside_another_stays_held() -> FixtureResult {
    let root = Path::new("/repo/app");
    let mut denied = project_files("/repo/app");
    denied.extend(project_files("/repo/app/h"));
    denied.extend(project_files("/repo/app/h/sub"));
    denied.push("/repo/app/h/sub".to_owned());
    let held = holds_for(&["h", "h/sub/**"], root)?;
    assert_eq!(held, (denied.clone(), Vec::new()));
    let held = holds_for(&["h", "h/sub", "h/sub/**"], root)?;
    assert_eq!(held, (denied, Vec::new()), "named by both grants");
    Ok(())
}

/// The folders between a deep grant and the wider mount stay held, although
/// nothing stands there; the grant's own path takes a regular file only.
#[test]
fn the_folders_between_a_deep_grant_and_the_wider_mount_stay_held() -> FixtureResult {
    let mut denied = project_files("/repo/app");
    denied.extend(project_files("/repo/app/out"));
    denied.extend(project_files("/repo/app/out/a/b/x.png"));
    denied.extend(project_files("/repo/app/out/a/b"));
    denied.extend(project_files("/repo/app/out/a"));
    denied.extend(["/repo/app/out/a/b".to_owned(), "/repo/app/out/a".to_owned()]);
    let file_only = vec!["/repo/app/out/a/b/x.png".to_owned()];
    let held = holds_for(&["out", "out/a/b/x.png"], Path::new("/repo/app"))?;
    assert_eq!(held, (denied, file_only));
    Ok(())
}

/// The run root and each folder above it stay held when a grant without `*`
/// names them inside a wider mount.
#[test]
fn the_run_root_and_the_folders_above_it_stay_held_when_a_grant_names_them() -> FixtureResult {
    let mut denied = project_files("/repo/app");
    denied.extend(project_files("/repo"));
    denied.push("/repo/app".to_owned());
    let held = holds_for(&["..", "."], Path::new("/repo/app"))?;
    assert_eq!(held, (denied, Vec::new()), "the run root");

    let mut denied = project_files("/w/a/b");
    denied.extend(project_files("/w/a"));
    denied.extend(project_files("/w"));
    denied.extend(["/w/a/b".to_owned(), "/w/a".to_owned()]);
    let held = holds_for(&["/w", "/w/a"], Path::new("/w/a/b"))?;
    assert_eq!(held, (denied, Vec::new()), "a folder above the run root");
    Ok(())
}

/// On macOS, where a volume reads another letter case as the same name by
/// default, a grant written in another case than the mount it meets takes a
/// regular file the same way, and the folder of a pattern mount stays held
/// under every spelling a grant without `*` gives it.
#[test]
fn a_grant_in_another_letter_case_is_judged_as_the_volume_reads_it() -> FixtureResult {
    let root = Path::new("/repo/app");
    let mut denied = project_files("/repo/app");
    denied.extend(project_files("/repo/app/out"));
    denied.extend(project_files("/repo/app/OUT/x.png"));
    let mut file_only = Vec::new();
    if cfg!(target_os = "macos") {
        denied.extend(project_files("/repo/app/OUT"));
        file_only.push("/repo/app/OUT/x.png".to_owned());
    }
    assert_eq!(holds_for(&["out", "OUT/x.png"], root)?, (denied, file_only));

    let mut denied = project_files("/repo/app");
    denied.extend(project_files("/repo/app/out"));
    denied.extend(project_files("/repo/app/out/x"));
    denied.extend(project_files("/repo/app/out/X"));
    denied.push("/repo/app/out/x".to_owned());
    let mut file_only = Vec::new();
    if cfg!(target_os = "macos") {
        denied.push("/repo/app/out/X".to_owned());
    } else {
        file_only.push("/repo/app/out/X".to_owned());
    }
    let held = holds_for(&["out", "out/x/**", "out/X"], root)?;
    assert_eq!(held, (denied, file_only));
    Ok(())
}

/// Whether this host runs the live Seatbelt jail. When it does not, the test
/// names the reason on stderr and stops without a verdict.
#[cfg(target_os = "macos")]
fn seatbelt_runs(test: &str) -> bool {
    let runs = nika_sandbox_seatbelt::SeatbeltSandbox::available();
    if !runs {
        #[allow(
            clippy::disallowed_macros,
            clippy::print_stderr,
            reason = "a skipped test names its reason on the test's own stderr"
        )]
        {
            eprintln!("skip · {test}: /usr/bin/sandbox-exec absent, no live Seatbelt jail");
        }
    }
    runs
}

/// The status and stderr of `line`, run through the shell at `root` in a real
/// Seatbelt jail derived from `writes` as each exec dispatch derives it. The
/// runner judges the operands of a file command (`mkdir`, `mv`) against the
/// grants before any jail starts: a line below names a granted path there,
/// writes through a redirection, or does its file work in perl, whose calls
/// only the jail judges.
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

/// A shell line that runs `body` in perl, with two helpers: `$w` writes a file
/// and `$md` makes a folder, each dying with the system's reason.
#[cfg(target_os = "macos")]
fn perl(body: &str) -> String {
    format!(
        "perl -e '$w=sub{{open(my $f,\">\",$_[0]) or die \"write $_[0]: $!\"; \
         print $f \"planted\\n\"; close $f}}; \
         $md=sub{{mkdir($_[0]) or die \"mkdir $_[0]: $!\"}}; {body}'"
    )
}

/// Under a real Seatbelt jail, a file granted beside its folder is created by
/// one child and overwritten by the next.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_file_granted_beside_its_folder_is_created_then_overwritten() -> FixtureResult {
    if !seatbelt_runs("a_file_granted_beside_its_folder_is_created_then_overwritten") {
        return Ok(());
    }
    let root = security_scratch("live-beside")?;
    fixture(
        "create the granted folder",
        std::fs::create_dir_all(root.join("out")),
    )?;
    for text in ["one", "two"] {
        let line = format!("echo {text} > out/x.png");
        let (status, stderr) = jailed(&root, &["out", "out/x.png"], &line).await?;
        assert_eq!(status, 0, "{line}: {stderr}");
        let written = fixture(
            "read the granted file",
            std::fs::read(root.join("out/x.png")),
        )?;
        assert_eq!(written, format!("{text}\n").into_bytes(), "{line}");
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// Under a real Seatbelt jail, a file renamed onto the granted path while
/// nothing stands there lands and is appended to; once it stands there, a
/// rename onto it and its removal are refused, and it keeps its bytes.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_granted_file_is_renamed_into_place_once_then_kept() -> FixtureResult {
    if !seatbelt_runs("a_granted_file_is_renamed_into_place_once_then_kept") {
        return Ok(());
    }
    let root = security_scratch("live-kept")?;
    let out = root.join("out");
    fixture("create the granted folder", std::fs::create_dir_all(&out))?;
    let writes = ["out", "out/x.png"];
    let rename = r#"perl -e 'rename("out/t","out/x.png") or die "rename: $!\n"'"#;
    for (line, kept) in [
        (format!("echo one > out/t && {rename}"), "one\n"),
        ("echo two >> out/x.png".to_owned(), "one\ntwo\n"),
    ] {
        let (status, stderr) = jailed(&root, &writes, &line).await?;
        assert_eq!(status, 0, "{line}: {stderr}");
        let written = fixture("read the granted file", std::fs::read(out.join("x.png")))?;
        assert_eq!(written, kept.as_bytes(), "{line}");
    }
    assert!(
        absent(&out.join("t")),
        "the new file was renamed into place"
    );
    for (line, refusal) in [
        (
            format!("echo three > out/t && {rename}"),
            "rename: Operation not permitted",
        ),
        // By its path: a wrapper of `rm` first on the caller's PATH (a coding
        // agent's shell adds one) is what the jail would refuse to start instead.
        (
            "/bin/rm out/x.png".to_owned(),
            "out/x.png: Operation not permitted",
        ),
    ] {
        let (status, stderr) = jailed(&root, &writes, &line).await?;
        assert_ne!(status, 0, "{line}: refused");
        assert!(
            stderr.contains(refusal),
            "{line}: the jail refused that step: {stderr}"
        );
        let written = fixture("read the granted file", std::fs::read(out.join("x.png")))?;
        assert_eq!(written, b"one\ntwo\n", "{line}: the file keeps its bytes");
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// Under a real Seatbelt jail derived from `writes` at a fresh root holding
/// the folder `out` (and the file `out/x` when `file_first`), the perl `body`
/// is refused by the jail at the step whose `die` prints `refusal`, and
/// `planted` never appears; `out/x` is never a folder or a link afterwards.
#[cfg(target_os = "macos")]
async fn no_project_is_planted_at_the_granted_path(
    tag: &str,
    writes: &[&str],
    file_first: bool,
    body: &str,
    refusal: &str,
    planted: &str,
) -> FixtureResult {
    let root = security_scratch(tag)?;
    let out = root.join("out");
    fixture("create the granted folder", std::fs::create_dir_all(&out))?;
    if file_first {
        fixture(
            "write the granted file",
            std::fs::write(out.join("x"), b"granted\n"),
        )?;
    }
    let line = perl(body);
    let (status, stderr) = jailed(&root, writes, &line).await?;
    assert_ne!(status, 0, "{tag}: the child's operation was refused");
    assert!(
        stderr.contains(refusal),
        "{tag}: the jail refused that step: {stderr}"
    );
    assert!(absent(&root.join(planted)), "{tag}: {planted} was planted");
    let kind = std::fs::symlink_metadata(out.join("x")).map(|entry| entry.file_type());
    assert!(
        !kind.is_ok_and(|kind| kind.is_dir() || kind.is_symlink()),
        "{tag}: out/x is a folder or a link"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// A folder holding a project, prepared beside the granted path, is not
/// renamed onto it.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_folder_is_not_renamed_onto_a_granted_file_path() -> FixtureResult {
    if !seatbelt_runs("a_folder_is_not_renamed_onto_a_granted_file_path") {
        return Ok(());
    }
    no_project_is_planted_at_the_granted_path(
        "live-rename-folder",
        &["out", "out/x"],
        false,
        r#"$md->("out/s"); $md->("out/s/.nika"); $w->("out/s/nika.yaml");
           $w->("out/s/.nika/mcp_servers.json");
           rename("out/s","out/x") or die "rename: $!";"#,
        "rename: Operation not permitted",
        "out/x/.nika/mcp_servers.json",
    )
    .await
}

/// The same under a pattern grant inside the granted path.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_folder_is_not_renamed_onto_a_granted_path_under_a_pattern_grant() -> FixtureResult {
    if !seatbelt_runs("a_folder_is_not_renamed_onto_a_granted_path_under_a_pattern_grant") {
        return Ok(());
    }
    no_project_is_planted_at_the_granted_path(
        "live-rename-pattern",
        &["out", "out/x", "out/x/p/**"],
        false,
        r#"$md->("out/s"); $md->("out/s/p"); $w->("out/s/p/nika.yaml");
           rename("out/s","out/x") or die "rename: $!";"#,
        "rename: Operation not permitted",
        "out/x/p/nika.yaml",
    )
    .await
}

/// No link is made at a granted file path, to a folder holding a project.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn no_link_is_made_at_a_granted_file_path() -> FixtureResult {
    if !seatbelt_runs("no_link_is_made_at_a_granted_file_path") {
        return Ok(());
    }
    no_project_is_planted_at_the_granted_path(
        "live-link",
        &["out", "out/x"],
        false,
        r#"$md->("out/y"); $w->("out/y/nika.yaml");
           symlink("y","out/x") or die "symlink: $!";"#,
        "symlink: Operation not permitted",
        "out/x/nika.yaml",
    )
    .await
}

/// A granted file that stands when the jail is derived is not replaced by a
/// folder holding a project.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_granted_file_is_not_replaced_by_a_folder() -> FixtureResult {
    if !seatbelt_runs("a_granted_file_is_not_replaced_by_a_folder") {
        return Ok(());
    }
    no_project_is_planted_at_the_granted_path(
        "live-file-then-folder",
        &["out", "out/x"],
        true,
        r#"$md->("out/s"); $md->("out/s/.nika"); $w->("out/s/.nika/mcp_servers.json");
           unlink("out/x") or die "unlink: $!";
           rename("out/s","out/x") or die "rename: $!";"#,
        "unlink: Operation not permitted",
        "out/x/.nika/mcp_servers.json",
    )
    .await
}

/// A folder holding a project is not swapped with a granted file that stands
/// there (`renameatx_np` with `RENAME_SWAP`: syscall 488 on macOS, `-2` is
/// `AT_FDCWD`, the form `renamex_np` calls, and `2` is `RENAME_SWAP`).
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_folder_is_not_swapped_with_a_granted_file() -> FixtureResult {
    if !seatbelt_runs("a_folder_is_not_swapped_with_a_granted_file") {
        return Ok(());
    }
    no_project_is_planted_at_the_granted_path(
        "live-swap",
        &["out", "out/x"],
        true,
        r#"$md->("out/s"); $md->("out/s/.nika"); $w->("out/s/.nika/mcp_servers.json");
           my ($f, $t) = ("out/s", "out/x");
           syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!";"#,
        "swap: Operation not permitted",
        "out/x/.nika/mcp_servers.json",
    )
    .await
}

/// Beside a granted file, a real Seatbelt jail still refuses the project
/// paths of the folder: a child creates neither the project file nor the
/// `.nika` folder, under a grant that names that folder either, while
/// another file lands.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn the_project_paths_of_the_folder_stay_refused_beside_a_granted_file() -> FixtureResult {
    if !seatbelt_runs("the_project_paths_of_the_folder_stay_refused_beside_a_granted_file") {
        return Ok(());
    }
    let root = security_scratch("live-project-paths")?;
    let out = root.join("out");
    fixture("create the granted folder", std::fs::create_dir_all(&out))?;
    let (file, folder) = (["out", "out/x.png"], ["out", "out/.nika"]);
    let (yaml, nika) = (
        "out/nika.yaml: Operation not permitted",
        "out/.nika: Operation not permitted",
    );
    for (writes, line, refusal) in [
        (file, "echo x > out/nika.yaml", yaml),
        (file, "echo x > out/.nika", nika),
        (folder, "echo x > out/nika.yaml", yaml),
        (folder, "echo x > out/.nika", nika),
        (folder, "mkdir out/.nika", nika),
    ] {
        let (status, stderr) = jailed(&root, &writes, line).await?;
        assert_ne!(status, 0, "{writes:?}: {line}: {stderr}");
        assert!(stderr.contains(refusal), "{writes:?}: {line}: {stderr}");
        for name in ["nika.yaml", ".nika"] {
            assert!(absent(&out.join(name)), "{writes:?}: {line}: out/{name}");
        }
    }
    for writes in [file, folder] {
        let (status, stderr) = jailed(&root, &writes, "echo ok >> out/beside.txt").await?;
        assert_eq!(status, 0, "{writes:?}: a file beside them lands: {stderr}");
    }
    let written = fixture(
        "read the file beside",
        std::fs::read(out.join("beside.txt")),
    )?;
    assert_eq!(written, b"ok\nok\n");
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// A granted folder that holds a project stays in place under a real Seatbelt
/// jail: its project file is not written and the folder is not renamed, to
/// another granted name either, while a file inside it lands.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_granted_folder_that_holds_a_project_stays_in_place() -> FixtureResult {
    if !seatbelt_runs("a_granted_folder_that_holds_a_project_stays_in_place") {
        return Ok(());
    }
    let root = security_scratch("live-folder")?;
    let sub = root.join("out/sub");
    fixture("create the granted folder", std::fs::create_dir_all(&sub))?;
    fixture(
        "write its project file",
        std::fs::write(sub.join("nika.yaml"), b"kept\n"),
    )?;
    for (line, refusal) in [
        (
            "echo x > out/sub/nika.yaml",
            Some("out/sub/nika.yaml: Operation not permitted"),
        ),
        (
            "mv out/sub out/aside",
            Some("out/aside: Operation not permitted"),
        ),
        ("echo ok > out/sub/data.txt", None),
    ] {
        let (status, stderr) = jailed(&root, &["out", "out/sub", "out/aside"], line).await?;
        assert_eq!(status != 0, refusal.is_some(), "{line}: {stderr}");
        assert!(
            refusal.is_none_or(|refusal| stderr.contains(refusal)),
            "{line}: {stderr}"
        );
        assert!(sub.is_dir(), "{line}: the folder stays in place");
    }
    assert!(absent(&root.join("out/aside")), "the folder was renamed");
    for (file, kept) in [("nika.yaml", "kept\n"), ("data.txt", "ok\n")] {
        let read = fixture("read a file of the folder", std::fs::read(sub.join(file)))?;
        assert_eq!(read, kept.as_bytes(), "{file}");
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// Two shapes stay refused under a real Seatbelt jail: where nothing stands,
/// a child creates neither the folder of a pattern mount held inside another
/// nor the first folder between a deep grant and the wider mount. A file
/// beside them lands.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_pattern_mount_and_the_folders_above_a_deep_grant_are_not_created() -> FixtureResult {
    if !seatbelt_runs("a_pattern_mount_and_the_folders_above_a_deep_grant_are_not_created") {
        return Ok(());
    }
    let root = security_scratch("live-refused")?;
    for folder in ["h", "out"] {
        fixture(
            "create a granted folder",
            std::fs::create_dir_all(root.join(folder)),
        )?;
    }
    let (pattern, deep) = (["h", "h/sub/**"], ["out", "out/a/b/x.png"]);
    for (writes, line, refusal) in [
        (
            pattern,
            "mkdir h/sub",
            Some("h/sub: Operation not permitted"),
        ),
        (pattern, "echo ok > h/beside.txt", None),
        (
            deep,
            "echo x > out/a",
            Some("out/a: Operation not permitted"),
        ),
        (deep, "echo ok > out/beside.txt", None),
    ] {
        let (status, stderr) = jailed(&root, &writes, line).await?;
        let refused = status != 0;
        assert_eq!(refused, refusal.is_some(), "{writes:?}: {line}: {stderr}");
        assert!(
            refusal.is_none_or(|refusal| stderr.contains(refusal)),
            "{writes:?}: {line}: {stderr}"
        );
    }
    for held in ["h/sub", "out/a"] {
        assert!(absent(&root.join(held)), "{held} was created");
    }
    for file in ["h/beside.txt", "out/beside.txt"] {
        let written = fixture("read a file beside", std::fs::read(root.join(file)))?;
        assert_eq!(written, b"ok\n", "{file}");
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// `out/a`, written bare, holds the grant `out/a/b/x.png`: it names a folder,
/// made before the command starts, and it gets what every write grant's
/// folder gets inside a wider one: its project paths and its own entry are
/// denied, and it takes no regular file.
#[test]
fn a_bare_grant_holding_a_deeper_grant_is_held_as_a_write_grant_folder() -> FixtureResult {
    let root = Path::new("/repo/app");
    let writes = ["out", "out/a", "out/a/b/x.png"];
    let spec = fixture(
        "derive the jail",
        spec_of(&permits(&[], &writes, &[]), root),
    )?;
    assert_eq!(
        spec.fs_write,
        [
            "/repo/app/out",
            "/repo/app/out/a",
            "/repo/app/out/a/b/x.png"
        ]
    );
    let mut denied = project_files("/repo/app");
    for folder in ["out", "out/a", "out/a/b/x.png", "out/a/b"] {
        denied.extend(project_files(&format!("/repo/app/{folder}")));
    }
    denied.extend(["/repo/app/out/a".to_owned(), "/repo/app/out/a/b".to_owned()]);
    assert_eq!(spec.fs_write_denied, denied);
    assert_eq!(spec.fs_write_file_only, ["/repo/app/out/a/b/x.png"]);
    assert_eq!(
        super::super::write_folders::named_folders(root, &spec),
        ["/repo/app/out", "/repo/app/out/a"]
    );
    Ok(())
}
