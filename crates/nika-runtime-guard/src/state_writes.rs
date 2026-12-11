// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's record of closed runs' writes into a project's state folders, kept in the
//! project's guard folder (`~/.nika/guard/<root key>/state-writes.json`, spec 10 §The state
//! folder). A run reads it when it starts; a closed run that is not resumed saves the files it
//! wrote after each write it lands, merged under the folder's lock over what the record holds,
//! so a write another run saved is neither dropped nor undone.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use nika_builtin::{StateFiles, StateRecord, StateRecordStore, StateWrites};
use serde::{Deserialize, Serialize};

use crate::guard_ledger::{GuardFolder, GuardHome, LedgerError};

/// The body of `state-writes.json`: each file, relative to the canonical project root, with the
/// sha256 of the bytes a closed run wrote there, in hex.
#[derive(Serialize, Deserialize, Default)]
struct Body {
    files: BTreeMap<String, String>,
}

impl Body {
    fn of(files: &StateFiles) -> Self {
        let files = (files.iter())
            .map(|(path, digest)| (path.clone(), hex(digest)))
            .collect();
        Self { files }
    }

    /// The files, or `None` when a digest is not 64 hex digits: a record that does not read
    /// back whole serves nothing.
    fn files(&self) -> Option<StateFiles> {
        (self.files.iter())
            .map(|(path, digest)| Some((path.clone(), unhex(digest)?)))
            .collect()
    }
}

/// The record's store in a project's guard folder.
#[derive(Debug)]
struct GuardStore {
    folder: GuardFolder,
}

impl StateRecordStore for GuardStore {
    fn save(&self, written: &StateFiles) -> std::io::Result<()> {
        let io = |error: LedgerError| std::io::Error::other(error.to_string());
        let _held = self.folder.lock().map_err(io)?;
        let mut merged = load(&self.folder).map_err(io)?;
        merged.extend(written.iter().map(|(path, digest)| (path.clone(), *digest)));
        self.folder
            .write_state_writes(&Body::of(&merged))
            .map_err(io)
    }
}

/// What a guard folder's record holds: empty when nothing is recorded.
fn load(folder: &GuardFolder) -> Result<StateFiles, LedgerError> {
    let Some(body) = folder.state_writes::<Body>()? else {
        return Ok(StateFiles::new());
    };
    body.files().ok_or_else(|| LedgerError::Corrupt {
        path: folder.path().join("state-writes.json"),
        why: "a digest is not 64 hex digits".to_owned(),
    })
}

/// The record a run of the project at `root` judges its state folder reads and writes against:
/// what the guard folder holds, and, for a `closed` workflow's run, a store that saves each write
/// it lands there. A run that is not closed opens no guard folder and records nothing.
///
/// # Errors
///
/// The guard folder cannot be opened, or its record does not read back as one of this project.
pub fn state_record(
    home: &GuardHome,
    root: &Path,
    closed: bool,
) -> Result<StateRecord, LedgerError> {
    if !closed {
        let files = match home.existing(root)? {
            Some(folder) => load(&folder)?,
            None => StateFiles::new(),
        };
        return Ok(StateRecord::new(files, StateWrites::Unrecorded, None));
    }
    let folder = home.open(root)?;
    let files = load(&folder)?;
    let store: Arc<dyn StateRecordStore> = Arc::new(GuardStore { folder });
    Ok(StateRecord::new(files, StateWrites::Recorded, Some(store)))
}

fn hex(digest: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    digest
        .iter()
        .fold(String::with_capacity(64), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (slot, pair) in out.iter_mut().zip(text.as_bytes().chunks(2)) {
        let pair = std::str::from_utf8(pair).ok()?;
        *slot = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
