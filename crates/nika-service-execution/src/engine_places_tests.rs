// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's folder a run never reaches: an absent `~/.nika` is reserved at its spelling and
//! a run still reaches the rest of the disk, while a `~/.nika` link that cannot be followed to
//! its folder reserves the root of the file system.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use nika_runtime::guard_ledger::GuardHome;

use super::reserved_engine_places;

/// A canonical scratch folder holding `home/` (on macOS `/var` is a link to `/private/var`).
fn scratch() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(base.join("home")).unwrap();
    (dir, base)
}

fn reserved(base: &Path) -> Vec<PathBuf> {
    let home = GuardHome::at(&base.join("home")).expect("an absolute home");
    reserved_engine_places(Some(&home))
}

#[test]
fn an_absent_engine_folder_is_reserved_at_its_spelling_alone() {
    let (_dir, base) = scratch();
    assert_eq!(reserved(&base), vec![base.join("home/.nika")]);
}

#[test]
fn a_link_to_a_folder_not_made_yet_reserves_both_places() {
    let (_dir, base) = scratch();
    std::os::unix::fs::symlink(base.join("later"), base.join("home/.nika")).unwrap();
    assert_eq!(
        reserved(&base),
        vec![base.join("home/.nika"), base.join("later")]
    );
}

#[test]
fn a_link_that_cannot_be_followed_to_its_folder_reserves_the_root() {
    let (_dir, base) = scratch();
    std::fs::create_dir_all(base.join("real")).unwrap();
    std::os::unix::fs::symlink(base.join("real"), base.join("hop")).unwrap();
    std::os::unix::fs::symlink(base.join("hop"), base.join("home/.nika")).unwrap();
    assert_eq!(reserved(&base), vec![PathBuf::from("/")]);
}

#[test]
fn no_home_reserves_nothing() {
    assert!(reserved_engine_places(None).is_empty());
}
