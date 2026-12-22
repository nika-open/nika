// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A write held to its folder: the entry is replaced through a descriptor held on the folder, so a
//! link or a hard link at the name is replaced, never written through, and a folder reached
//! through a link at any component is refused with nothing written where the link leads.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use nika_fs::{AnchoredFs, TokioFs};
use nika_kernel::fs::FsWriteDyn;

/// A canonical scratch folder (on macOS `/var` is a link to `/private/var`).
fn scratch() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn canonical(dir: &tempfile::TempDir) -> std::path::PathBuf {
    std::fs::canonicalize(dir.path()).unwrap()
}

#[tokio::test]
async fn a_link_or_a_hard_link_at_the_name_is_replaced_never_written_through() {
    let dir = scratch();
    let root = canonical(&dir);
    let folder = root.join("state/me");
    std::fs::create_dir_all(&folder).unwrap();
    let outside = root.join("outside.txt");
    std::fs::write(&outside, b"kept\n").unwrap();
    std::fs::hard_link(&outside, folder.join("hard")).unwrap();
    std::os::unix::fs::symlink(&outside, folder.join("soft")).unwrap();
    for name in ["hard", "soft"] {
        TokioFs
            .write_in_folder(&folder, name, b"new\n", false)
            .await
            .unwrap();
        let entry = folder.join(name);
        assert!(
            !entry.symlink_metadata().unwrap().file_type().is_symlink(),
            "{name}"
        );
        assert_eq!(std::fs::read(&entry).unwrap(), b"new\n", "{name}");
        assert_eq!(
            std::fs::read(&outside).unwrap(),
            b"kept\n",
            "{name}: the target is untouched"
        );
    }
}

#[tokio::test]
async fn an_exclusive_write_leaves_an_existing_entry_as_it_was() {
    let dir = scratch();
    let folder = canonical(&dir);
    std::fs::write(folder.join("cursor.json"), b"{}").unwrap();
    let refused = TokioFs
        .write_in_folder(&folder, "cursor.json", b"x", true)
        .await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(std::fs::read(folder.join("cursor.json")).unwrap(), b"{}");
    TokioFs
        .write_in_folder(&folder, "fresh.json", b"x", true)
        .await
        .unwrap();
    assert_eq!(std::fs::read(folder.join("fresh.json")).unwrap(), b"x");
}

#[tokio::test]
async fn a_folder_reached_through_a_link_is_refused_and_nothing_lands_where_it_leads() {
    // The state folder, or one of its parents under the root, swapped for a link after the
    // folder was judged: the held walk refuses the link, so the write never lands beyond it.
    let dir = scratch();
    let root = canonical(&dir);
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("me")).unwrap();
    std::fs::create_dir_all(root.join("project/.nika")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("project/.nika/state")).unwrap();
    let anchored = AnchoredFs::new(root.join("project"));
    for folder in [
        root.join("project/.nika/state/me"),
        Path::new("./.nika/state/me").to_path_buf(),
    ] {
        let refused = if folder.is_absolute() {
            TokioFs
                .write_in_folder(&folder, "out.json", b"x", false)
                .await
        } else {
            anchored
                .write_in_folder(&folder, "out.json", b"x", false)
                .await
        };
        assert!(refused.is_err(), "{}: {refused:?}", folder.display());
        assert!(
            !elsewhere.join("me/out.json").exists(),
            "{}",
            folder.display()
        );
    }
}

#[tokio::test]
async fn a_missing_folder_behind_a_swapped_link_is_never_made_where_the_link_leads() {
    // `.nika/state` swapped for a link to a folder that holds no `me`: the walk refuses the link
    // before any folder is made, so the link's target stays empty.
    let dir = scratch();
    let root = canonical(&dir);
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::create_dir_all(root.join("project/.nika")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("project/.nika/state")).unwrap();
    let folder = root.join("project/.nika/state/me");
    let refused = TokioFs
        .write_in_folder(&folder, "out.json", b"x", false)
        .await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(
        std::fs::read_dir(&elsewhere).unwrap().count(),
        0,
        "nothing made at the target"
    );
}

#[tokio::test]
async fn missing_folders_are_made_through_the_held_ancestor() {
    let dir = scratch();
    let root = canonical(&dir);
    let folder = root.join("project/.nika/state/me");
    TokioFs
        .write_in_folder(&folder, "out.json", b"x", false)
        .await
        .unwrap();
    assert_eq!(std::fs::read(folder.join("out.json")).unwrap(), b"x");
}

#[tokio::test]
async fn a_write_that_does_not_wait_for_the_disk_is_held_and_private_all_the_same() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = scratch();
    let root = canonical(&dir);
    let project = root.join("project");
    let outside = root.join("outside.txt");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(&outside, b"kept\n").unwrap();
    let anchored = AnchoredFs::new(project.clone());
    let folder = Path::new(".nika/originals/run");

    // Missing folders are made, and the entry is its owner's only.
    anchored
        .write_in_folder_unsynced(folder, "2.json", b"first")
        .await
        .unwrap();
    let entry = project.join(folder).join("2.json");
    assert_eq!(std::fs::read(&entry).unwrap(), b"first");
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(&entry), 0o600);
    assert_eq!(mode(&project.join(folder)), 0o700);

    // A link at the name is replaced, never written through; no spare entry is left.
    std::fs::remove_file(&entry).unwrap();
    std::os::unix::fs::symlink(&outside, &entry).unwrap();
    anchored
        .write_in_folder_unsynced(folder, "2.json", b"second")
        .await
        .unwrap();
    assert!(!entry.symlink_metadata().unwrap().file_type().is_symlink());
    assert_eq!(std::fs::read(&entry).unwrap(), b"second");
    assert_eq!(std::fs::read(&outside).unwrap(), b"kept\n");
    assert_eq!(
        std::fs::read_dir(project.join(folder)).unwrap().count(),
        1,
        "only the entry stands there"
    );

    // A folder swapped for a link is refused, and nothing lands where it leads.
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("run")).unwrap();
    std::fs::remove_dir_all(project.join(".nika/originals")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, project.join(".nika/originals")).unwrap();
    let refused = anchored
        .write_in_folder_unsynced(folder, "3.json", b"x")
        .await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(!elsewhere.join("run/3.json").exists());
}
