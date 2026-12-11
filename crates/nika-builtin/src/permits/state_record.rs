// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the engine keeps at run (spec 10 §The state folder · `NIKA-AUTH-013`): the digest of
//! every file a closed run wrote into a state folder. Only a closed run that is not resumed adds
//! to the record. Every read of a state folder, the one inside `nika:edit` included, refuses
//! bytes whose digest the record does not hold, so a file a person, a program or an older engine
//! put there is never read as state. A resumed run never writes a state folder.
//!
//! The record is keyed by the path of each file relative to the canonical project root, as the
//! backend resolves it (a link included). The engine keeps it in its own folder, never in a
//! folder named `state`; [`StateRecordStore`] is the seam that saves it there.

use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nika_kernel::io::fs::{FsError, FsReadDyn};
use sha2::{Digest, Sha256};

use super::state_folder::in_state_folder;
use super::{AUTH_STATE, lexical_only, resolve_effective};

/// The files of a state folder the record holds: each path relative to the canonical project
/// root, `/`-separated, with the sha256 of the bytes a closed run wrote there.
pub type StateFiles = BTreeMap<String, [u8; 32]>;

/// Where the record lives between runs: the engine's own folder for the project root.
pub trait StateRecordStore: Send + Sync + std::fmt::Debug {
    /// Save `written`, the files this run wrote and their digests, into the record of the project
    /// root, atomically: each entry replaces the record's entry of its file, and every other
    /// entry of the record stays as the store holds it, so a write another run saved since this
    /// run read the record is never undone.
    ///
    /// # Errors
    /// The engine's folder cannot be written.
    fn save(&self, written: &StateFiles) -> std::io::Result<()>;
}

/// What this run may do in a state folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateWrites {
    /// A closed run that is not resumed: each write it lands adds its digest to the record.
    Recorded,
    /// A resumed run: a write into a state folder is refused.
    Refused,
    /// Any other run: its grants reach no state folder, and a write it lands there is never
    /// recorded, so no later read is served its bytes.
    Unrecorded,
}

/// The record of closed runs' writes into the state folders of one project root.
#[derive(Debug)]
pub struct StateRecord {
    files: Mutex<StateFiles>,
    /// The files this run wrote, with their digests: all it ever saves.
    written: Mutex<StateFiles>,
    writes: StateWrites,
    /// Set once the run is known to be resumed: its writes there are refused from then on.
    resumed: AtomicBool,
    store: Option<Arc<dyn StateRecordStore>>,
}

impl StateRecord {
    /// The record holding `files`, for a run whose writes into a state folder are `writes`,
    /// saved through `store` after each write it records (`None`: kept for this run only).
    #[must_use]
    pub fn new(
        files: StateFiles,
        writes: StateWrites,
        store: Option<Arc<dyn StateRecordStore>>,
    ) -> Self {
        Self {
            files: Mutex::new(files),
            written: Mutex::new(StateFiles::new()),
            writes,
            resumed: AtomicBool::new(writes == StateWrites::Refused),
            store,
        }
    }

    /// The run is a resumed run: from now on its writes into a state folder are refused, and
    /// none is recorded.
    pub fn refuse_writes(&self) {
        self.resumed.store(true, Ordering::SeqCst);
    }

    fn resumed(&self) -> bool {
        self.resumed.load(Ordering::SeqCst)
    }

    /// The files the record holds now.
    #[must_use]
    pub fn files(&self) -> StateFiles {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, StateFiles> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `Ok` when `bytes`, read at `path`, may be handed to the workflow: `path` lies in no state
    /// folder, or the record holds exactly these bytes for it.
    pub(crate) async fn check_read<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &Path,
        bytes: &[u8],
    ) -> Result<(), FsError> {
        let Some(key) = state_key(fs, path).await else {
            return Ok(());
        };
        let digest: [u8; 32] = Sha256::digest(bytes).into();
        if self.lock().get(&key) == Some(&digest) {
            return Ok(());
        }
        Err(refusal(&format!(
            "`{}` lies in a state folder and the engine's record of closed runs' writes does not \
             hold these bytes: a file a closed run did not write there is never read as state",
            path.display()
        )))
    }

    /// `Ok` when this run may write `path`: a resumed run never writes a state folder.
    pub(crate) async fn check_write<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &Path,
    ) -> Result<(), FsError> {
        if !self.resumed() || state_key(fs, path).await.is_none() {
            return Ok(());
        }
        Err(refusal(&format!(
            "`{}` lies in a state folder and a resumed run never writes one",
            path.display()
        )))
    }

    /// A write of `bytes` landed at `path`: a closed run that is not resumed records their
    /// digest and saves the record. A record that cannot be saved refuses the write's outcome:
    /// the file is then unrecorded, and no later read is served its bytes.
    pub(crate) async fn landed<F: FsReadDyn>(
        &self,
        fs: &F,
        path: &Path,
        bytes: &[u8],
    ) -> Result<(), FsError> {
        if self.writes != StateWrites::Recorded || self.resumed() {
            return Ok(());
        }
        let Some(key) = state_key(fs, path).await else {
            return Ok(());
        };
        let digest: [u8; 32] = Sha256::digest(bytes).into();
        self.lock().insert(key.clone(), digest);
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        written.insert(key, digest);
        let Some(store) = &self.store else {
            return Ok(());
        };
        store.save(&written).map_err(|error| {
            refusal(&format!(
                "the engine's record of `{}` could not be saved ({error}): the file is not \
                 recorded",
                path.display()
            ))
        })
    }
}

/// The record's key of `path` when it lies in a state folder: its resolved path relative to the
/// canonical project root, `/`-separated, or the whole resolved path when it lies outside the
/// root (such a path is never recorded, so its bytes are never served). `None` off every state
/// folder.
async fn state_key<F: FsReadDyn>(fs: &F, path: &Path) -> Option<String> {
    if !in_state_folder(fs, &path.to_string_lossy()).await {
        return None;
    }
    let resolved = lexical_only(&resolve_effective(fs, path).await);
    let root = fs
        .canonicalize(Path::new("."))
        .await
        .ok()
        .map(|root| lexical_only(&root));
    let under = root
        .as_deref()
        .and_then(|root| resolved.strip_prefix(root).ok());
    let Some(rel) = under else {
        return Some(resolved.to_string_lossy().into_owned());
    };
    let parts: Vec<String> = (rel.components())
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    Some(parts.join("/"))
}

/// The judged view's carrier of an `NIKA-AUTH-013` refusal: `judged_refusal` reads it back under
/// its code.
fn refusal(message: &str) -> FsError {
    FsError::Io {
        reason: format!("{AUTH_STATE} · {message}"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
