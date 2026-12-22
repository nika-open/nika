// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The folders a write grant names are made before a command starts: which
//! ones, from the grants alone; what a real run root gets, including what is
//! refused; and, on macOS, what a real Seatbelt jail then does with them.

use super::*;

/// The folders the write grants `writes` name for a run rooted at `/r`, a
/// root that does not exist, so nothing is read on disk.
fn named(writes: &[&str]) -> Vec<String> {
    let root = Path::new("/r");
    let spec = spec_of(&permits(&[], writes, &[]), root).expect("derive the jail");
    super::super::write_folders::named_folders(root, &spec)
}

#[test]
fn each_spelling_that_names_a_folder_names_it() {
    for (writes, folders) in [
        (&["out/**"][..], &["/r/out"][..]),
        (&["out/*"], &["/r/out"]),
        (&["out/*.json"], &["/r/out"]),
        (&["out/sub/**"], &["/r/out/sub"]),
        (&["out/"], &["/r/out"]),
        (&["out/."], &["/r/out"]),
        (&["./out/"], &["/r/out"]),
        (&["/r/abs/**"], &["/r/abs"]),
        (&["out", "out/report.json"], &["/r/out"]),
        (&["a", "a/b/"], &["/r/a/b", "/r/a"]),
        (&["out/**", "out/"], &["/r/out"]),
    ] {
        assert_eq!(named(writes), folders, "{writes:?}");
    }
}

#[test]
fn a_spelling_that_names_no_folder_under_the_root_makes_nothing() {
    for writes in [
        &["out"][..],
        &["report.json"],
        &["out", "report.json"],
        &["**"],
        &["*.log"],
        &["./"],
        &["."],
        &["../x/**"],
        &["out/.."],
        &["/elsewhere/**"],
        &["/r"],
        &["~/x/**"],
        &[".nika/"],
        &[".nika/cache/**"],
        &["sub/.nika/cache/"],
        &["nika.yaml/"],
    ] {
        assert_eq!(named(writes), Vec::<String>::new(), "{writes:?}");
    }
}

#[test]
fn a_folder_at_or_under_a_state_folder_is_never_made() {
    let root = Path::new("/r");
    let mut spec =
        spec_of(&permits(&[], &["kept/out/**", "free/**"], &[]), root).expect("derive the jail");
    spec.fs_denied.push("/r/kept".to_owned());
    assert_eq!(
        super::super::write_folders::named_folders(root, &spec),
        vec!["/r/free".to_owned()]
    );
}

/// A bare grant that holds another grant names a folder: it is made, and it
/// is never a path that takes a regular file only.
#[test]
fn a_bare_grant_that_holds_another_is_a_folder_for_the_held_paths_too() {
    let root = Path::new("/r");
    let writes = ["./", "out", "out/report.json"];
    let spec = spec_of(&permits(&[], &writes, &[]), root).expect("derive the jail");
    assert!(
        !spec.fs_write_file_only.contains(&"/r/out".to_owned()),
        "{:?}",
        spec.fs_write_file_only
    );
    assert_eq!(named(&writes), vec!["/r/out".to_owned()]);
}

/// A trailing `..` names the folder it comes back to.
#[test]
fn a_trailing_dot_dot_names_the_folder_it_comes_back_to() {
    assert_eq!(named(&["a/b/.."]), vec!["/r/a".to_owned()]);
}

/// What stands at `path`, its link included: `None` when nothing does.
fn standing_at(path: &Path) -> Option<std::fs::FileType> {
    std::fs::symlink_metadata(path)
        .ok()
        .map(|meta| meta.file_type())
}

fn made_at(root: &Path, writes: &[&str]) -> FixtureResult<MadeFolders> {
    let spec = fixture("derive the jail", spec_of(&permits(&[], writes, &[]), root))?;
    Ok(make_write_folders(root, &spec))
}

/// The folders made, when nothing refused the making.
fn made_only(done: MadeFolders) -> FixtureResult<Vec<String>> {
    match done.refused {
        Some(refusal) => Err(format!("refused: {refusal:?}")),
        None => Ok(done.made),
    }
}

#[test]
fn each_missing_folder_is_made_parents_first_and_said() -> FixtureResult {
    let root = security_scratch("make-folders")?;
    let at = |path: &str| root.join(path).display().to_string();
    let made = made_only(made_at(
        &root,
        &["out/", "deep/a/b/**", "kept", "kept/x.txt"],
    )?)?;
    assert_eq!(
        made,
        vec![
            at("out"),
            at("deep"),
            at("deep/a"),
            at("deep/a/b"),
            at("kept")
        ]
    );
    for folder in &made {
        assert!(Path::new(folder).is_dir(), "{folder} is a folder");
    }
    assert!(
        standing_at(&root.join("kept/x.txt")).is_none(),
        "a file grant makes no file"
    );
    let again = made_at(&root, &["out/", "deep/a/b/**", "kept", "kept/x.txt"])?;
    assert_eq!(
        made_only(again)?,
        Vec::<String>::new(),
        "a folder that stands is left as it is, and not said again"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

#[test]
fn a_bare_grant_or_a_missing_root_makes_nothing() -> FixtureResult {
    let root = security_scratch("make-nothing")?;
    let made = made_at(&root, &["out", "report.json", ".nika/x/"])?;
    assert_eq!(made_only(made)?, Vec::<String>::new());
    for name in ["out", "report.json", ".nika"] {
        assert!(
            standing_at(&root.join(name)).is_none(),
            "{name} stays absent"
        );
    }
    let gone = root.join("gone");
    let made = made_at(&gone, &["out/"])?;
    assert_eq!(made_only(made)?, Vec::<String>::new());
    assert!(
        standing_at(&gone).is_none(),
        "a missing run root stays missing"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// A link at the folder a grant names, which the grant rules accept when it
/// points nowhere, refuses the making; a link above it, which they accept in a
/// grant written whole, makes nothing for that folder and refuses nothing.
/// Nothing is made through either.
#[cfg(unix)]
#[test]
fn a_link_at_the_folder_is_refused_and_nothing_is_made_through_a_link() -> FixtureResult {
    let root = security_scratch("make-through-link")?;
    let elsewhere = security_scratch("make-through-link-elsewhere")?;
    fixture(
        "make the link",
        std::os::unix::fs::symlink(&elsewhere, root.join("link")),
    )?;
    fixture(
        "make the dangling link",
        std::os::unix::fs::symlink(elsewhere.join("absent"), root.join("out")),
    )?;
    let refused = (made_at(&root, &["out/**"])?.refused).expect("a link at the folder");
    assert_eq!(refused.path, root.join("out").display().to_string());
    assert_eq!(refused.found, "a symbolic link");
    let whole = format!("{}/link/out/", root.display());
    let above = made_at(&root, &[&whole])?;
    assert!(above.refused.is_none(), "{:?}", above.refused);
    assert!(above.made.is_empty(), "{:?}", above.made);
    assert_eq!(
        above.not_made,
        vec![(
            root.join("link/out").display().to_string(),
            "a link on the way".to_owned()
        )]
    );
    assert!(
        standing_at(&elsewhere.join("out")).is_none(),
        "nothing made through link"
    );
    assert!(
        standing_at(&elsewhere.join("absent")).is_none(),
        "nothing made through out"
    );
    assert!(
        standing_at(&root.join("out")).is_some_and(|kind| kind.is_symlink()),
        "the link stays as it is"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    fixture("remove fixture tree", std::fs::remove_dir_all(&elsewhere))
}

#[test]
fn a_file_on_the_way_is_refused_and_stays() -> FixtureResult {
    let root = security_scratch("make-over-file")?;
    fixture("write out", std::fs::write(root.join("out"), b"kept\n"))?;
    fixture("write a", std::fs::write(root.join("a"), b"kept\n"))?;
    for (writes, stops_at) in [(&["out/"][..], "out"), (&["a/b/**"], "a")] {
        let refused = (made_at(&root, writes)?.refused).expect("a file on the way is refused");
        assert_eq!(refused.path, root.join(stops_at).display().to_string());
        assert_eq!(refused.found, "a file", "{writes:?}");
        let kept = fixture("read the file", std::fs::read(root.join(stops_at)))?;
        assert_eq!(kept, b"kept\n", "{stops_at} is not replaced");
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// The status and stderr of `line`, run through the shell at `root` in a real
/// Seatbelt jail derived from `writes`, after the folders those grants name
/// are made, as each exec dispatch does.
#[cfg(target_os = "macos")]
async fn made_and_jailed(root: &Path, writes: &[&str], line: &str) -> FixtureResult<(i32, String)> {
    use std::sync::Arc;

    use nika_kernel::process::{ShellCommand, ShellRunDyn};
    use nika_sandbox_seatbelt::SeatbeltSandbox;

    let spec = fixture("derive the jail", spec_of(&permits(&[], writes, &[]), root))?;
    made_only(make_write_folders(root, &spec))?;
    let shell = crate::TokioShell::with_sandbox(Arc::new(SeatbeltSandbox::new()));
    let mut command = ShellCommand::new(line);
    command.shell = true;
    command.pre_validated = true;
    command.cwd = Some(root.to_path_buf());
    command.sandbox = Some(spec);
    let out = fixture("run the jailed line", shell.run(command).await)?;
    Ok((out.status, out.stderr))
}

/// With `out` absent when the run starts, a grant spelled `out/` or `out/**`
/// lets the command write inside `out`, and the jail holds `out` where it is:
/// a folder renamed onto it is refused and its project file never appears.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_folder_grant_absent_at_the_start_is_written_and_held() -> FixtureResult {
    if !nika_sandbox_seatbelt::SeatbeltSandbox::available() {
        #[allow(
            clippy::disallowed_macros,
            clippy::print_stderr,
            reason = "a skipped test names its reason on the test's own stderr"
        )]
        {
            eprintln!(
                "skip · a_folder_grant_absent_at_the_start_is_written_and_held: \
                 /usr/bin/sandbox-exec absent, no live Seatbelt jail"
            );
        }
        return Ok(());
    }
    let onto = r#"perl -e 'mkdir("stash/e") or die "mkdir: $!\n"; open(my $p, ">", "stash/e/nika.yaml") or die "write: $!\n"; close($p); rename("stash/e", "out") or die "rename onto: $!\n"'"#;
    for (tag, grant) in [("slash", "out/"), ("pattern", "out/**")] {
        let root = security_scratch(&format!("made-{tag}"))?;
        let (status, stderr) =
            made_and_jailed(&root, &[grant, "stash/"], "echo new > out/a.txt").await?;
        assert_eq!(status, 0, "{grant}: the write inside out lands: {stderr}");
        let written = fixture("read out/a.txt", std::fs::read(root.join("out/a.txt")))?;
        assert_eq!(written, b"new\n", "{grant}");
        fixture("empty out", std::fs::remove_file(root.join("out/a.txt")))?;
        let (status, stderr) = made_and_jailed(&root, &[grant, "stash/"], onto).await?;
        assert_ne!(status, 0, "{grant}: the rename is refused: {stderr}");
        assert!(
            stderr.contains("rename onto: Operation not permitted"),
            "{grant}: the jail refused the rename: {stderr}"
        );
        assert!(
            standing_at(&root.join("out/nika.yaml")).is_none(),
            "{grant}: out/nika.yaml appeared"
        );
        assert!(root.join("out").is_dir(), "{grant}: out stays a folder");
        fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    }
    Ok(())
}

/// The Seatbelt profile of `["out", "out/a", "out/a/b/x.png"]`, built as each
/// exec dispatch builds it, once the folders are made, its run root spelled
/// through the system's `/var` link: every rule that names `out/a` or one of
/// its project paths. `out/a` is opened for writing, its project paths and its
/// own entry are denied in both spellings, its entry is held against removal,
/// and no rule makes it a path that takes a regular file only.
#[cfg(target_os = "macos")]
#[test]
fn the_profile_holds_a_bare_grant_that_holds_another_as_a_write_grant_folder() -> FixtureResult {
    use nika_kernel::command_sandbox::CommandSandbox as _;
    use nika_kernel::process::ShellCommand;
    use nika_sandbox_seatbelt::SeatbeltSandbox;

    let canonical = security_scratch("profile-out-a")?;
    let name = fixture(
        "name the case folder",
        canonical.file_name().ok_or("no name"),
    )?;
    let spelled = std::env::temp_dir().join(name);
    let (c, s) = (
        canonical.display().to_string(),
        spelled.display().to_string(),
    );
    if c == s {
        return Err(format!("the temp folder has one spelling only here: {c}"));
    }
    let spec = fixture(
        "derive the jail",
        spec_of(
            &permits(&[], &["out", "out/a", "out/a/b/x.png"], &[]),
            &spelled,
        ),
    )?;
    let made = made_only(make_write_folders(&spelled, &spec))?;
    assert_eq!(
        made,
        [format!("{c}/out"), format!("{c}/out/a")],
        "the folders are made, and said where they stand"
    );
    let wrapped = fixture(
        "confine",
        SeatbeltSandbox::new().confine(&spec, ShellCommand::new("true")),
    )?;
    let at = fixture(
        "find the profile",
        wrapped
            .args
            .iter()
            .position(|arg| arg == "-p")
            .ok_or("no -p"),
    )?;
    let profile = fixture(
        "read the profile",
        wrapped.args.get(at + 1).ok_or("no profile"),
    )?;
    let names_out_a = |line: &&str| {
        [
            "/out/a\"",
            "/out/a/nika.yaml\"",
            "/out/a/.nika\"",
            "/out/a/.nika/",
        ]
        .iter()
        .any(|tail| line.contains(tail))
    };
    let rules: Vec<&str> = profile.lines().filter(names_out_a).collect();
    let mut expected = vec![format!(
        "(allow file-write* file-read* (subpath \"{c}/out/a\"))"
    )];
    for root in [&c, &s] {
        for path in [
            "out/a",
            "out/a/.nika",
            "out/a/.nika/mcp_pins.json",
            "out/a/.nika/mcp_servers.json",
            "out/a/nika.yaml",
        ] {
            expected.push(format!("(deny file-write* (literal \"{root}/{path}\"))"));
        }
    }
    expected.push(format!("(deny file-write-unlink (literal \"{c}/out/a\"))"));
    assert_eq!(rules, expected);
    fixture("remove fixture tree", std::fs::remove_dir_all(&canonical))
}

/// Live, with `out/a` absent at the start: the engine makes `out` and `out/a`;
/// the command writes inside `out/a` and `mkdir -p out/a` lands, while writing
/// `out/a/nika.yaml`, swapping `out/a` or `out` with a folder of `stash` (one
/// holding a `nika.yaml`), and making `out/a/.ni\u{212A}a`, a spelling the
/// volume reads as `out/a/.nika`, are refused.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_bare_grant_that_holds_another_is_made_and_held_live() -> FixtureResult {
    if !nika_sandbox_seatbelt::SeatbeltSandbox::available() {
        #[allow(
            clippy::disallowed_macros,
            clippy::print_stderr,
            reason = "a skipped test names its reason on the test's own stderr"
        )]
        {
            eprintln!(
                "skip · a_bare_grant_that_holds_another_is_made_and_held_live: \
                 /usr/bin/sandbox-exec absent, no live Seatbelt jail"
            );
        }
        return Ok(());
    }
    let root = security_scratch("live-out-a")?;
    let writes = ["out", "out/a", "out/a/b/x.png", "stash/"];
    let swap = r#"perl -e 'mkdir("stash/e") or die "mkdir: $!\n"; my ($f, $t) = ("stash/e", "out/a"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n"'"#;
    // `.ni\u{212A}a` written as its UTF-8 bytes: the Kelvin sign is E2 84 AA.
    let folded = r#"perl -e 'my $d = "out/a/.ni\xE2\x84\xAAa"; mkdir($d) or die "mkdir: $!\n"; open(my $f, ">", "$d/mcp_servers.json") or die "write: $!\n"; close($f)'"#;
    let swap_out = r#"perl -e 'mkdir("stash/f") or die "mkdir: $!\n"; open(my $p, ">", "stash/f/nika.yaml") or die "write: $!\n"; close($p); my ($f, $t) = ("stash/f", "out"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap out: $!\n"'"#;
    for (line, refusal) in [
        ("echo new > out/a/new.txt && mkdir -p out/a", None),
        (
            r#"perl -e 'open(my $f, ">", "out/a/nika.yaml") or die "direct: $!\n"'"#,
            Some("direct: Operation not permitted"),
        ),
        (swap, Some("swap: Operation not permitted")),
        (swap_out, Some("swap out: Operation not permitted")),
        (folded, Some(": Operation not permitted")),
    ] {
        let (status, stderr) = made_and_jailed(&root, &writes, line).await?;
        match refusal {
            None => assert_eq!(status, 0, "{line}: {stderr}"),
            Some(text) => {
                assert_ne!(status, 0, "{line}: refused");
                assert!(stderr.contains(text), "{line}: {stderr}");
            }
        }
    }
    assert!(root.join("out/a").is_dir(), "out/a is a folder");
    let written = fixture(
        "read out/a/new.txt",
        std::fs::read(root.join("out/a/new.txt")),
    )?;
    assert_eq!(written, b"new\n");
    assert!(
        standing_at(&root.join("out/a/nika.yaml")).is_none(),
        "out/a/nika.yaml never appears"
    );
    assert!(
        standing_at(&root.join("out/nika.yaml")).is_none(),
        "out/nika.yaml never appears"
    );
    assert!(
        standing_at(&root.join("out/a/.nika")).is_none(),
        "no spelling of out/a/.nika is made"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}
