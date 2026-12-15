// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The paths that take a regular file and nothing else
//! ([`SandboxSpec::fs_write_file_only`]) in the bwrap argv. These fixtures
//! build the argv; they never launch bwrap, so they run on every host.

use super::*;

/// A folder that stands at a file-only path under a write bind is bound over
/// itself after every write bind, as a denied folder is, shallowest first
/// among the denied folders, so it can be neither renamed nor removed while
/// its contents stay writable.
#[test]
fn a_folder_at_a_file_only_path_is_bound_over_itself() {
    let top = Scratch::new("file-only-folder");
    std::fs::create_dir_all(top.0.join("out/sub/.nika")).unwrap();
    let at = top.0.display();
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![format!("{at}/out"), format!("{at}/out/sub")];
    spec.fs_write_denied = vec![format!("{at}/out/sub/.nika")];
    spec.fs_write_file_only = vec![format!("{at}/out/sub")];
    let args = build_jail_args(&spec).unwrap();
    assert_eq!(
        binds(&args),
        vec![
            format!("{at}/out"),
            format!("{at}/out/sub"),
            format!("{at}/out/sub"),
            format!("{at}/out/sub/.nika"),
        ],
        "{args:?}"
    );
    assert!(
        !args.windows(3).any(denied_mount),
        "no folder is mounted read-only: {args:?}"
    );
}

/// A regular file that stands at a file-only path is bound over itself
/// read-write after every write bind, whatever the order of the grants: it
/// stays writable in place and, a mount point, it is neither removed nor
/// replaced, though a wider write bind listed after its own grant covers that
/// grant's bind. It is never mounted read-only, as a file named by
/// [`SandboxSpec::fs_write_denied`] is.
#[test]
fn a_file_at_a_file_only_path_is_bound_writable_after_every_write_bind() {
    let top = Scratch::new("file-only-file");
    std::fs::create_dir_all(top.0.join("out")).unwrap();
    std::fs::write(top.0.join("out/x.png"), "one\n").unwrap();
    let at = top.0.display();
    let (out, file) = (format!("{at}/out"), format!("{at}/out/x.png"));
    for writes in [
        vec![file.clone(), out.clone()],
        vec![out.clone(), file.clone()],
    ] {
        let mut spec = SandboxSpec::new();
        spec.fs_write.clone_from(&writes);
        spec.fs_write_file_only = vec![file.clone()];
        let args = build_jail_args(&spec).unwrap();
        let mut expected = writes.clone();
        expected.push(file.clone());
        assert_eq!(binds(&args), expected, "{writes:?}: {args:?}");
        let bound = |path: &str| {
            (args.windows(3))
                .rposition(|w| w[0] == "--bind" && w[1] == path)
                .unwrap()
        };
        assert!(bound(&file) > bound(&out), "{writes:?}: {args:?}");
        assert!(!args.windows(3).any(denied_mount), "{writes:?}: {args:?}");
    }
}

/// A file-only path where nothing stands, one where a link stands, and a
/// folder or a file that lies under no write bind add no mount.
#[cfg(unix)]
#[test]
fn a_missing_file_only_path_a_link_or_one_outside_the_binds_is_left_out() {
    let top = Scratch::new("file-only-left-out");
    let other = Scratch::new("file-only-other");
    std::fs::create_dir_all(top.0.join("out/y")).unwrap();
    std::fs::create_dir_all(other.0.join("sub")).unwrap();
    std::fs::write(other.0.join("file.txt"), "kept\n").unwrap();
    std::os::unix::fs::symlink(top.0.join("out/y"), top.0.join("out/link")).unwrap();
    std::os::unix::fs::symlink(top.0.join("out/gone"), top.0.join("out/dangling")).unwrap();
    let at = top.0.display();
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![format!("{at}/out")];
    spec.fs_write_file_only = vec![
        format!("{at}/out/x"),
        format!("{at}/out/link"),
        format!("{at}/out/dangling"),
        other.0.join("sub").display().to_string(),
        other.0.join("file.txt").display().to_string(),
    ];
    let args = build_jail_args(&spec).unwrap();
    assert_eq!(binds(&args), vec![format!("{at}/out")], "{args:?}");
    assert!(!args.windows(3).any(denied_mount), "{args:?}");
}
