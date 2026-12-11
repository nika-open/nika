// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The record in the guard folder: what a closed run saves reads back in the next run, a save
//! merges with what another run saved, a run that is not closed opens no folder, and a record
//! that does not read back whole is refused.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use nika_builtin::{StateFiles, StateRecordStore};

use super::{Body, GuardStore, load, state_record};
use crate::guard_ledger::GuardHome;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// An operator home and a project root, both removed on drop.
struct World {
    home: PathBuf,
    root: PathBuf,
}

impl World {
    fn new() -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let base =
            std::env::temp_dir().join(format!("nika-state-writes-{}-{n}", std::process::id()));
        let (home, root) = (base.join("home"), base.join("project"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(root.join(".nika/state/me")).unwrap();
        Self {
            home: std::fs::canonicalize(home).unwrap(),
            root: std::fs::canonicalize(root).unwrap(),
        }
    }

    fn guard(&self) -> GuardHome {
        GuardHome::at(&self.home).expect("an absolute home")
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(base) = self.home.parent() {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

fn files(entries: &[(&str, u8)]) -> StateFiles {
    (entries.iter())
        .map(|(path, byte)| ((*path).to_owned(), [*byte; 32]))
        .collect()
}

#[test]
fn what_a_closed_run_saves_reads_back_in_the_next_run() {
    let w = World::new();
    let home = w.guard();
    let record = state_record(&home, &w.root, true).unwrap();
    assert!(record.files().is_empty());
    let store = GuardStore {
        folder: home.open(&w.root).unwrap(),
    };
    store
        .save(&files(&[(".nika/state/me/cursor.json", 7)]))
        .unwrap();

    let next = state_record(&home, &w.root, true).unwrap();
    assert_eq!(next.files(), files(&[(".nika/state/me/cursor.json", 7)]));
    let other = state_record(&home, &w.root, false).unwrap();
    assert_eq!(
        other.files(),
        files(&[(".nika/state/me/cursor.json", 7)]),
        "a run that is not closed reads the record too"
    );
}

#[test]
fn a_save_merges_with_what_another_run_saved() {
    let w = World::new();
    let home = w.guard();
    let first = GuardStore {
        folder: home.open(&w.root).unwrap(),
    };
    let second = GuardStore {
        folder: home.open(&w.root).unwrap(),
    };
    first.save(&files(&[(".nika/state/a/x.json", 1)])).unwrap();
    second.save(&files(&[(".nika/state/b/y.json", 2)])).unwrap();
    first.save(&files(&[(".nika/state/a/x.json", 3)])).unwrap();
    let folder = home.open(&w.root).unwrap();
    assert_eq!(
        load(&folder).unwrap(),
        files(&[(".nika/state/a/x.json", 3), (".nika/state/b/y.json", 2)])
    );
}

#[test]
fn a_run_that_is_not_closed_opens_no_guard_folder() {
    let w = World::new();
    let home = w.guard();
    let record = state_record(&home, &w.root, false).unwrap();
    assert!(record.files().is_empty());
    assert!(home.existing(&w.root).unwrap().is_none());
}

#[test]
fn a_record_that_does_not_read_back_whole_is_refused() {
    let w = World::new();
    let home = w.guard();
    let folder = home.open(&w.root).unwrap();
    let mut body = Body::default();
    body.files.insert(
        ".nika/state/me/cursor.json".to_owned(),
        "not-hex".to_owned(),
    );
    folder.write_state_writes(&body).unwrap();
    assert!(state_record(&home, &w.root, true).is_err());
    assert!(state_record(&home, &w.root, false).is_err());
}

#[test]
fn the_roots_the_engine_keeps_a_state_record_for_are_listed() {
    let w = World::new();
    let home = w.guard();
    assert!(
        home.state_write_roots().unwrap().is_empty(),
        "no guard folder yet"
    );
    let store = GuardStore {
        folder: home.open(&w.root).unwrap(),
    };
    store
        .save(&files(&[(".nika/state/me/cursor.json", 7)]))
        .unwrap();
    assert_eq!(home.state_write_roots().unwrap(), vec![w.root.clone()]);
}

#[test]
fn a_state_record_that_does_not_read_back_refuses_the_listing() {
    // A root left out would be a state folder left in reach: the listing refuses, never skips.
    let w = World::new();
    let home = w.guard();
    let folder = home.open(&w.root).unwrap();
    std::fs::write(folder.path().join("state-writes.json"), b"{ not json").unwrap();
    let refused = home
        .state_write_roots()
        .expect_err("a malformed record refuses");
    assert!(
        home.said(&refused).contains("state-writes.json"),
        "{}",
        home.said(&refused)
    );
}
