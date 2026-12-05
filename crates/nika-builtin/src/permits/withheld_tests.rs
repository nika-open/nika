// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A project connection's credential file is withheld by FILE IDENTITY (ADR-157 · spec 10): a
//! link to it, a symlinked parent, a `..` spelling and an undeclared boundary all reach the same
//! `NIKA-AUTH-012`, for reads and writes alike; `/proc/<pid>/environ` is withheld when a
//! connection reads its credential from the environment.

use std::path::{Path, PathBuf};

use nika_fs::TokioFs;

use super::{AUTH_STORE, FsAccess, FsBoundary, WithheldFile};

/// A temp project `root/proj` holding `keys/api`, a link `proj/alias` to it, a symlinked parent
/// `root/plink → proj`, and an unrelated `proj/notes.md`.
fn world(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("nika-withheld-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("proj/keys")).expect("dirs");
    std::fs::write(root.join("proj/keys/api"), "operator-key").expect("key");
    std::fs::write(root.join("proj/notes.md"), "notes").expect("notes");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("proj/keys/api"), root.join("proj/alias"))
            .expect("link");
        std::os::unix::fs::symlink(root.join("proj"), root.join("plink")).expect("dir link");
    }
    std::fs::canonicalize(&root).expect("canonical root")
}

fn boundary(root: &Path, declared: bool) -> FsBoundary {
    let all = format!("{}/**", root.display());
    let base = if declared {
        FsBoundary::declared(vec![all.clone()], vec![all])
    } else {
        FsBoundary::unbounded()
    };
    base.withholding(vec![WithheldFile::of(&root.join("proj/keys/api"))], false)
}

async fn code(boundary: &FsBoundary, path: &Path, access: FsAccess) -> Option<&'static str> {
    (boundary
        .enforce(&TokioFs, &path.display().to_string(), access)
        .await)
        .err()
        .map(|failure| failure.code)
}

#[cfg(unix)]
#[tokio::test]
async fn every_spelling_of_the_credential_file_is_withheld() {
    let root = world("spellings");
    for declared in [true, false] {
        let fence = boundary(&root, declared);
        for path in [
            root.join("proj/keys/api"),
            root.join("proj/alias"),
            root.join("plink/keys/api"),
            root.join("proj/keys/../keys/api"),
        ] {
            for access in [FsAccess::Read, FsAccess::Write] {
                assert_eq!(
                    code(&fence, &path, access).await,
                    Some(AUTH_STORE),
                    "{} ({declared})",
                    path.display()
                );
            }
        }
        assert_eq!(
            code(&fence, &root.join("proj/notes.md"), FsAccess::Read).await,
            None
        );
        assert_eq!(
            code(&fence, &root.join("proj/keys/new"), FsAccess::Write).await,
            None
        );
    }
    std::fs::remove_dir_all(&root).expect("cleanup");
}

/// A credential file not written yet stays withheld: no workflow creates it either.
#[tokio::test]
async fn a_missing_credential_file_is_withheld_from_creation() {
    let root = world("missing");
    let fence = FsBoundary::unbounded().withholding(
        vec![WithheldFile::of(&root.join("proj/keys/absent"))],
        false,
    );
    assert_eq!(
        code(&fence, &root.join("proj/keys/absent"), FsAccess::Write).await,
        Some(AUTH_STORE)
    );
    std::fs::remove_dir_all(&root).expect("cleanup");
}

/// A process environment is withheld when a connection reads its credential from it.
#[tokio::test]
async fn a_process_environment_is_withheld_for_an_env_credential() {
    let fence = FsBoundary::unbounded().withholding(Vec::new(), true);
    let granted =
        FsBoundary::declared(vec!["/proc/**".to_owned()], Vec::new()).withholding(Vec::new(), true);
    // Linux serves one environment at several paths: every `environ` under `/proc` is withheld.
    for path in [
        "/proc/self/environ",
        "/proc/1/environ",
        "/proc/1/task/1/environ",
        "/proc/thread-self/environ",
        "/proc/self/task/7/environ",
    ] {
        for boundary in [&fence, &granted] {
            assert_eq!(
                code(boundary, Path::new(path), FsAccess::Read).await,
                Some(AUTH_STORE),
                "{path}"
            );
        }
    }
    let open = FsBoundary::unbounded().withholding(Vec::new(), false);
    assert_eq!(
        code(&open, Path::new("/proc/self/environ"), FsAccess::Read).await,
        None
    );
}

/// A volume that reports inode 0 gives no identity: such a file is compared by canonical path
/// only, so two unrelated files on it are never one.
#[test]
fn an_inode_zero_gives_no_identity() {
    assert_eq!(super::identity_of(42, 0), None);
    assert_eq!(super::identity_of(42, 7), Some((42, 7)));
}

/// While the environment is withheld, a file OPENED on procfs is refused whatever name led to it
/// (a parent folder swapped to `/proc/self` after the name check): judged on the identity the open
/// handle reports, procfs by its filesystem type, so every procfs mount reads the same.
#[test]
fn an_opened_procfs_file_is_refused_while_the_environment_is_withheld() {
    let path = Path::new("work/d/environ");
    let procfs = nika_kernel::fs::PROCFS_DEVICE;
    let withholding = FsBoundary::unbounded().withholding(Vec::new(), true);
    let refused = withholding.refuse_opened(path, Some((procfs, 5)));
    assert_eq!(refused.map_err(|f| f.code), Err(AUTH_STORE));
    assert!(
        withholding.refuse_opened(path, Some((78, 5))).is_ok(),
        "another device reads"
    );
    let open = FsBoundary::unbounded().withholding(Vec::new(), false);
    assert!(open.refuse_opened(path, Some((procfs, 5))).is_ok());
}

/// Linux: a procfs file opened through a symlinked parent folder (`d -> /proc/self`) is refused
/// on its handle while the environment is withheld, though its name is no `environ`.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_procfs_file_opened_through_a_symlinked_parent_is_refused() {
    use crate::judged_fs::JudgedFs;
    let dir = std::env::temp_dir().join(format!("nika-procfs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    std::os::unix::fs::symlink("/proc/self", dir.join("d")).expect("link");
    let boundary = FsBoundary::declared(
        vec![format!("{}/**", dir.display()), "/proc/**".to_owned()],
        Vec::new(),
    )
    .withholding(Vec::new(), true);
    let fs = nika_fs::TokioFs;
    let read =
        nika_kernel::io::fs::FsReadDyn::read(&JudgedFs::new(&fs, &boundary), &dir.join("d/status"))
            .await;
    assert!(
        matches!(&read, Err(nika_kernel::io::fs::FsError::Io { reason }) if reason.contains(AUTH_STORE)),
        "{read:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn a_project_file_that_declares_a_connection_is_never_written() {
    let root = world("kept");
    std::fs::write(root.join("proj/nika.yaml"), "connections: {}\n").expect("project file");
    std::os::unix::fs::symlink(root.join("proj/nika.yaml"), root.join("proj/project-alias"))
        .expect("link");
    let kept = vec![WithheldFile::of(&root.join("proj/nika.yaml"))];
    for declared in [true, false] {
        let fence = boundary(&root, declared).keeping(kept.clone());
        for path in [
            root.join("proj/nika.yaml"),
            root.join("proj/project-alias"),
            root.join("plink/nika.yaml"),
        ] {
            assert_eq!(
                code(&fence, &path, FsAccess::Write).await,
                Some(AUTH_STORE),
                "a write of {} (declared {declared})",
                path.display()
            );
            assert_eq!(
                code(&fence, &path, FsAccess::Read).await,
                None,
                "a read stays open"
            );
        }
        let notes = root.join("proj/notes.md");
        assert_eq!(
            code(&fence, &notes, FsAccess::Write).await,
            None,
            "another file"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn no_project_file_is_created_while_connections_are_kept() {
    let root = world("named");
    std::fs::write(root.join("proj/nika.yaml"), "connections: {}\n").expect("project file");
    std::fs::create_dir_all(root.join("proj/sub")).expect("sub");
    let kept = vec![WithheldFile::of(&root.join("proj/nika.yaml"))];
    for declared in [true, false] {
        let fence = boundary(&root, declared).keeping(kept.clone());
        for path in [
            root.join("proj/nika.yaml"),
            root.join("proj/sub/nika.yaml"),
            root.join("proj/sub/NIKA.YAML"),
            root.join("proj/sub/ni\u{212A}a.yaml"),
        ] {
            assert_eq!(
                code(&fence, &path, FsAccess::Write).await,
                Some(AUTH_STORE),
                "a write of {} (declared {declared})",
                path.display()
            );
        }
        for path in [
            root.join("proj/nika.yaml.bak"),
            root.join("proj/sub/nika.yml.txt"),
        ] {
            assert_eq!(
                code(&fence, &path, FsAccess::Write).await,
                None,
                "{}",
                path.display()
            );
        }
    }
    // With nothing kept, the guard refuses nothing by name here; the write path refuses the
    // project file in every project (`file/project_file_tests.rs`).
    let open = boundary(&root, false);
    assert_eq!(
        code(&open, &root.join("proj/sub/nika.yaml"), FsAccess::Write).await,
        None
    );
    let _ = std::fs::remove_dir_all(&root);
}
