// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The record of closed runs' writes: a read of a state folder is served only the bytes the
//! record holds, a closed run's write adds them and saves the record, a resumed run's write is
//! refused, and a path off every state folder is never judged.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use nika_fs::AnchoredFs;
use nika_kernel::io::fs::FsError;

use super::{StateFiles, StateRecord, StateRecordStore, StateWrites};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A project root with `.nika/state/me/cursor.json` and a file off every state folder.
struct Project {
    root: PathBuf,
}

impl Project {
    fn new() -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("nika-state-record-{}-{n}", std::process::id()));
        std::fs::create_dir_all(root.join(".nika/state/me")).unwrap();
        std::fs::write(root.join(".nika/state/me/cursor.json"), b"{\"seen\":1}").unwrap();
        std::fs::write(root.join("notes.txt"), b"plain").unwrap();
        Self { root }
    }

    fn fs(&self) -> AnchoredFs {
        AnchoredFs::new(self.root.clone())
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A store that keeps every saved record, or fails every save.
#[derive(Debug, Default)]
struct Kept {
    saved: Mutex<Vec<StateFiles>>,
    fails: bool,
}

impl StateRecordStore for Kept {
    fn save(&self, files: &StateFiles) -> std::io::Result<()> {
        if self.fails {
            return Err(std::io::Error::other("read-only"));
        }
        self.saved.lock().unwrap().push(files.clone());
        Ok(())
    }
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).into()
}

fn refused_with_state_code(result: &Result<(), FsError>) -> bool {
    matches!(result, Err(FsError::Io { reason }) if reason.starts_with("NIKA-AUTH-013 · "))
}

const CURSOR: &str = "./.nika/state/me/cursor.json";

#[tokio::test]
async fn a_state_read_is_served_only_the_bytes_the_record_holds() {
    let p = Project::new();
    let fs = p.fs();
    let held = StateFiles::from([(
        ".nika/state/me/cursor.json".to_owned(),
        digest(b"{\"seen\":1}"),
    )]);
    let record = StateRecord::new(held, StateWrites::Recorded, None);
    let path = Path::new(CURSOR);
    assert!(record.check_read(&fs, path, b"{\"seen\":1}").await.is_ok());
    let other = record.check_read(&fs, path, b"{\"seen\":2}").await;
    assert!(refused_with_state_code(&other), "{other:?}");

    let empty = StateRecord::new(StateFiles::new(), StateWrites::Recorded, None);
    let unheld = empty.check_read(&fs, path, b"{\"seen\":1}").await;
    assert!(
        refused_with_state_code(&unheld),
        "a file put there is never state"
    );
}

#[tokio::test]
async fn a_path_off_every_state_folder_is_never_judged() {
    let p = Project::new();
    let fs = p.fs();
    let record = StateRecord::new(StateFiles::new(), StateWrites::Refused, None);
    let path = Path::new("./notes.txt");
    assert!(record.check_read(&fs, path, b"anything").await.is_ok());
    assert!(record.check_write(&fs, path).await.is_ok());
    assert!(record.landed(&fs, path, b"anything").await.is_ok());
    assert!(record.files().is_empty());
}

#[tokio::test]
async fn a_closed_runs_write_is_recorded_and_saved() {
    let p = Project::new();
    let fs = p.fs();
    let store = Arc::new(Kept::default());
    let record = StateRecord::new(
        StateFiles::new(),
        StateWrites::Recorded,
        Some(store.clone()),
    );
    let path = Path::new(CURSOR);
    assert!(record.check_write(&fs, path).await.is_ok());
    record.landed(&fs, path, b"{\"seen\":3}").await.unwrap();
    let key = ".nika/state/me/cursor.json";
    assert_eq!(record.files().get(key), Some(&digest(b"{\"seen\":3}")));
    {
        let saved = store.saved.lock().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].get(key), Some(&digest(b"{\"seen\":3}")));
    }
    assert!(record.check_read(&fs, path, b"{\"seen\":3}").await.is_ok());
}

#[tokio::test]
async fn a_record_that_cannot_be_saved_refuses_the_write() {
    let p = Project::new();
    let fs = p.fs();
    let store = Arc::new(Kept {
        fails: true,
        ..Kept::default()
    });
    let record = StateRecord::new(StateFiles::new(), StateWrites::Recorded, Some(store));
    let landed = record.landed(&fs, Path::new(CURSOR), b"x").await;
    assert!(refused_with_state_code(&landed), "{landed:?}");
}

#[tokio::test]
async fn a_resumed_run_never_writes_a_state_folder() {
    let p = Project::new();
    let fs = p.fs();
    let record = StateRecord::new(StateFiles::new(), StateWrites::Refused, None);
    let write = record.check_write(&fs, Path::new(CURSOR)).await;
    assert!(refused_with_state_code(&write), "{write:?}");
    record.landed(&fs, Path::new(CURSOR), b"x").await.unwrap();
    assert!(record.files().is_empty(), "a resumed run records nothing");
}

#[tokio::test]
async fn a_run_that_is_not_closed_records_nothing() {
    let p = Project::new();
    let fs = p.fs();
    let record = StateRecord::new(StateFiles::new(), StateWrites::Unrecorded, None);
    record.landed(&fs, Path::new(CURSOR), b"x").await.unwrap();
    assert!(record.files().is_empty());
    let read = record.check_read(&fs, Path::new(CURSOR), b"x").await;
    assert!(refused_with_state_code(&read), "its bytes are never served");
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_into_a_state_folder_is_judged_under_the_file_it_reaches() {
    let p = Project::new();
    let fs = p.fs();
    std::os::unix::fs::symlink(
        p.root.join(".nika/state/me/cursor.json"),
        p.root.join("alias.json"),
    )
    .unwrap();
    let held = StateFiles::from([(
        ".nika/state/me/cursor.json".to_owned(),
        digest(b"{\"seen\":1}"),
    )]);
    let record = StateRecord::new(held, StateWrites::Recorded, None);
    let path = Path::new("./alias.json");
    assert!(record.check_read(&fs, path, b"{\"seen\":1}").await.is_ok());
    let planted = record.check_read(&fs, path, b"planted").await;
    assert!(refused_with_state_code(&planted), "{planted:?}");
}

#[tokio::test]
async fn a_record_told_the_run_is_resumed_refuses_its_writes_from_then_on() {
    let p = Project::new();
    let fs = p.fs();
    let record = StateRecord::new(StateFiles::new(), StateWrites::Recorded, None);
    assert!(record.check_write(&fs, Path::new(CURSOR)).await.is_ok());
    record.refuse_writes();
    let write = record.check_write(&fs, Path::new(CURSOR)).await;
    assert!(refused_with_state_code(&write), "{write:?}");
    record.landed(&fs, Path::new(CURSOR), b"x").await.unwrap();
    assert!(record.files().is_empty());
}

#[tokio::test]
async fn a_run_saves_only_the_files_it_wrote() {
    let p = Project::new();
    let fs = p.fs();
    let store = Arc::new(Kept::default());
    let read = StateFiles::from([(".nika/state/other/seen.json".to_owned(), digest(b"old"))]);
    let record = StateRecord::new(read, StateWrites::Recorded, Some(store.clone()));
    record
        .landed(&fs, Path::new(CURSOR), b"{\"seen\":4}")
        .await
        .unwrap();
    let saved = store.saved.lock().unwrap().clone();
    assert_eq!(
        saved,
        vec![StateFiles::from([(
            ".nika/state/me/cursor.json".to_owned(),
            digest(b"{\"seen\":4}")
        )])],
        "an entry the run only read is never saved over a newer one"
    );
}
