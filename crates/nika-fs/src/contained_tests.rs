// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The contained read at the fs seam: a link at any component is refused, by the walk itself
//! and after the root is held; a FIFO never stalls the read; a root that cannot be held
//! refuses by name; and the bounded reader never reads past the limit and one byte.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::io::{self, Read};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nika_kernel::fs::{BoundedRead, FsError, FsReadDyn};

use crate::contained::{bounded, read_below, read_contained_at};
use crate::{AnchoredFs, OwnedDir};

const MIB: u64 = 1024 * 1024;

/// A root on the real filesystem, by its resolved path.
fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let real = dir.path().canonicalize().expect("canonical root");
    (dir, real)
}

fn seed(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
    std::fs::write(path, bytes).expect("seed");
}

fn whole(read: Result<BoundedRead, FsError>) -> Vec<u8> {
    match read {
        Ok(BoundedRead::Whole(bytes)) => bytes.to_vec(),
        other => panic!("a whole read, got {other:?}"),
    }
}

fn linked(read: Result<BoundedRead, FsError>) -> String {
    match read {
        Err(FsError::SymlinkRefused { path }) => path,
        other => panic!("a refused link, got {other:?}"),
    }
}

#[test]
fn a_file_of_exactly_its_limit_is_whole_and_one_byte_more_is_over_by_its_size() {
    let (_dir, root) = root();
    seed(&root, "refs/a.png", b"0123456789");
    let read = |limit| read_contained_at(&root, Path::new("./refs/a.png"), limit);
    assert_eq!(whole(read(10)), b"0123456789");
    assert_eq!(read(9).expect("read"), BoundedRead::Over { len: 10 });
}

/// The final name, a directory in the middle, and a `..` that steps back across a link are all
/// refused, each naming the link the walk met, even when the link points inside the root.
#[test]
fn a_link_at_any_component_is_refused_and_named() {
    let (_dir, root) = root();
    seed(&root, "real/a.png", b"real");
    seed(&root, "real/sub/keep", b"");
    seed(&root, "refs/sub/keep", b"");
    symlink(root.join("real/a.png"), root.join("refs/named.png")).expect("final link");
    symlink(root.join("real"), root.join("refs/mid")).expect("middle link");
    let read = |path: &str| read_contained_at(&root, Path::new(path), 64);
    assert_eq!(linked(read("refs/named.png")), "refs/named.png");
    assert_eq!(linked(read("refs/mid/a.png")), "refs/mid");
    assert_eq!(
        linked(read("refs/mid/sub/../a.png")),
        "refs/mid",
        "the `..` never steps back before the link is met"
    );
    assert_eq!(whole(read("refs/sub/../../real/a.png")), b"real");
}

/// The walk holds every directory it opens: an ancestor swapped for a link after the root is
/// held is met by the walk and refused, and the held root itself cannot be redirected.
#[test]
fn an_ancestor_swapped_for_a_link_after_the_root_is_held_is_refused() {
    let (_dir, root) = root();
    seed(&root, "project/refs/a.png", b"judged");
    seed(&root, "elsewhere/refs/a.png", b"swapped");
    let held = OwnedDir::open(&root.join("project")).expect("hold the root");
    std::fs::rename(root.join("project/refs"), root.join("project/refs-real")).expect("move");
    symlink(root.join("elsewhere/refs"), root.join("project/refs")).expect("swap");
    let read = read_below(&held, Path::new("refs/a.png"), Path::new(""), 64);
    assert_eq!(linked(read), "refs");

    std::fs::rename(root.join("project"), root.join("project-moved")).expect("move the root");
    symlink(root.join("elsewhere"), root.join("project")).expect("swap the root");
    let read = read_below(&held, Path::new("refs-real/a.png"), Path::new(""), 64);
    assert_eq!(whole(read), b"judged", "the held root is never redirected");
}

/// A FIFO is opened without waiting for a writer and refused as no regular file.
#[tokio::test]
async fn a_fifo_is_refused_without_waiting_for_a_peer() {
    let (_dir, root) = root();
    seed(&root, "refs/keep", b"");
    nix::unistd::mkfifo(&root.join("refs/pipe.png"), nix::sys::stat::Mode::S_IRWXU)
        .expect("mkfifo");
    let fs = AnchoredFs::new(root.clone());
    let read = tokio::time::timeout(
        Duration::from_secs(10),
        fs.read_contained(Path::new("refs/pipe.png"), 64),
    )
    .await
    .expect("the read returned without a peer");
    assert!(
        matches!(&read, Err(FsError::InvalidData { reason, .. }) if reason.contains("regular")),
        "{read:?}"
    );
}

#[test]
fn a_root_that_cannot_be_held_refuses_by_its_name() {
    let (_dir, root) = root();
    let missing = root.join("gone");
    match read_contained_at(&missing, Path::new("a.png"), 64) {
        Err(FsError::RootUnavailable { root: named, .. }) => {
            assert_eq!(named, missing.display().to_string());
        }
        other => panic!("the root refuses, got {other:?}"),
    }
}

/// The root's own path is resolved once: a project reached through a link reads, while the
/// path below it is still walked without following one.
#[test]
fn a_root_reached_through_a_link_is_resolved_once() {
    let (_dir, root) = root();
    seed(&root, "project/refs/a.png", b"through");
    symlink(root.join("project"), root.join("alias")).expect("alias");
    let alias = root.join("alias");
    assert_eq!(
        whole(read_contained_at(&alias, Path::new("refs/a.png"), 64)),
        b"through"
    );
    let absolute = alias.join("refs/a.png");
    assert_eq!(
        whole(read_contained_at(&alias, &absolute, 64)),
        b"through",
        "an absolute path below the root as given"
    );
}

/// A path outside the root is walked from the filesystem root: any link in it is refused,
/// and a relative path that climbs out reads through real directories.
#[test]
fn a_path_outside_the_root_is_walked_from_the_filesystem_root() {
    let (_dir, root) = root();
    seed(&root, "project/keep", b"");
    seed(&root, "shared/a.png", b"shared");
    symlink(root.join("shared"), root.join("alias")).expect("alias");
    let project = root.join("project");
    assert_eq!(
        whole(read_contained_at(&project, &root.join("shared/a.png"), 64)),
        b"shared"
    );
    assert_eq!(
        whole(read_contained_at(
            &project,
            Path::new("../shared/a.png"),
            64
        )),
        b"shared"
    );
    let refused = linked(read_contained_at(&project, &root.join("alias/a.png"), 64));
    assert!(refused.ends_with("/alias"), "{refused}");
}

/// The backend's own trait method: the read runs off the async worker, and an error names the
/// caller's spelling below the root.
#[tokio::test]
async fn the_anchored_backend_reads_contained_below_its_root() {
    let (_dir, root) = root();
    seed(&root, "refs/a.png", b"anchored");
    symlink(root.join("refs"), root.join("mid")).expect("link");
    let fs = AnchoredFs::new(root.clone());
    let read = fs.read_contained(Path::new("./refs/a.png"), 64).await;
    assert_eq!(whole(read), b"anchored");
    let read = fs.read_contained(Path::new("mid/a.png"), 64).await;
    assert_eq!(linked(read), "mid");
}

/// A reader that counts the bytes it hands over, and has `len` of them.
struct Counted {
    len: u64,
    given: u64,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.len - self.given;
        let n = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        buf[..n].fill(0);
        self.given += u64::try_from(n).unwrap_or(u64::MAX);
        Ok(n)
    }
}

/// A 7 MiB file under a 6 MiB limit: refused by its size without a byte read, and, when its
/// size said less (it grew), refused after reading exactly the limit and one byte.
#[test]
fn the_bounded_reader_never_reads_past_the_limit_and_one_byte() {
    let (seven, six) = (7 * MIB, 6 * MIB);
    let mut file = Counted {
        len: seven,
        given: 0,
    };
    let read = bounded(&mut file, seven, six).expect("read");
    assert_eq!((read, file.given), (BoundedRead::Over { len: seven }, 0));

    let mut grown = Counted {
        len: seven,
        given: 0,
    };
    let read = bounded(&mut grown, 0, six).expect("read");
    assert_eq!(
        (read, grown.given),
        (BoundedRead::Over { len: six + 1 }, six + 1)
    );

    let mut exact = Counted { len: six, given: 0 };
    match bounded(&mut exact, six, six).expect("read") {
        BoundedRead::Whole(bytes) => assert_eq!(u64::try_from(bytes.len()).ok(), Some(six)),
        other => panic!("exactly the limit is whole, got {other:?}"),
    }
    assert_eq!(exact.given, six);
}
