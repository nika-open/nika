// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a run created and what it changed. The first time a run writes a
//! path through `nika:write` or `nika:edit`, the ledger records whether a
//! file already stood there and, when one did, copies its original bytes
//! aside before the write replaces them. A failed run then moves only the
//! files it created into quarantine: a person's own file stays where they
//! keep it, and its original stays available to restore.
//!
//! Each first sighting also lands as a small record beside the copies
//! (`<n>.json`: the path, created or existed, the copy's name), written
//! before the run's write proceeds; a created file's record gains the
//! sha256 of its bytes once a write of it landed. A run killed before its
//! teardown leaves those records behind: a later run reads them to settle
//! the dead run's files the way a failed run's are, and the digest tells
//! the run's bytes from a person's later edit.
//!
//! The ledger is a record, never a gate: a copy or a record that cannot be
//! made is stated or skipped, and the write proceeds as it always did. One
//! case holds a task back: a resumed run about to replace or remove bytes it
//! does not know, when no copy of them can be made (the `served` module).
//! The copy reads through the backend's pin (the final component is never a
//! followed symlink), after the `permits.fs` gate has judged the path.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bytes::Bytes;
use nika_kernel::io::fs::{FileIdentity, FsError, FsMetaDyn, FsReadDyn, FsWriteDyn};
use sha2::Digest as _;

mod served;

use served::{Said, Served, Standing};

/// The largest original copied aside, in bytes. Past it the original is
/// not kept and the record says so: the copy holds the whole file in
/// memory once, and a workflow overwriting a large export should not pay
/// for a safety copy it never asked for. A created file past it is not
/// read back for its digest either.
pub const ORIGINAL_COPY_MAX: u64 = 64 * 1024 * 1024;

/// The file a run's last write left at a path the run created: which file
/// it is and its size. The quarantine moves the path only while this very
/// file still stands there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CreatedFile {
    /// Which file it is (device, inode, names).
    pub identity: FileIdentity,
    /// Its size in bytes after the run's last write.
    pub len: u64,
    /// The sha256 of the bytes the run's last write left, when that write was
    /// a `nika:write` marked `keep_on_failure: true`: the run's report. Any
    /// later write of the path clears it, so a failed run keeps the file only
    /// while it holds these very bytes.
    pub report: Option<[u8; 32]>,
    /// The sha256 of the bytes the run's last write left there, when it was
    /// read back: a resume that puts the file back tells by it the run's own
    /// bytes from what a person made of them in the quarantine.
    pub left: Option<[u8; 32]>,
}

impl CreatedFile {
    /// Construct (INV-019).
    #[must_use]
    pub const fn new(identity: FileIdentity, len: u64) -> Self {
        Self {
            identity,
            len,
            report: None,
            left: None,
        }
    }

    /// The same file, holding the report whose bytes hash to `digest`.
    #[must_use]
    pub const fn with_report(mut self, digest: [u8; 32]) -> Self {
        self.report = Some(digest);
        self
    }

    /// The same file, in which the run left bytes of this `sha256`, spelled in
    /// hex as a record spells it; any other text says nothing.
    #[must_use]
    pub fn leaving(mut self, sha256: &str) -> Self {
        self.left = crate::standing_listing::unhex(sha256);
        self
    }

    /// The sha256 of the bytes the run left there, as a record spells it.
    #[must_use]
    pub fn left_hex(&self) -> Option<String> {
        self.left.map(|digest| crate::data::hex_encode(&digest))
    }
}

/// What a run's first write of a path found there.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteOrigin {
    /// Nothing stood at the path: the run created this file.
    Created {
        /// The file the run's last write left there; `None` until a write
        /// landed, or when the backend could not say which file it is.
        file: Option<CreatedFile>,
    },
    /// A file stood at the path before the run first wrote it.
    Existed {
        /// Where its original bytes were copied, or why they were not.
        original: Result<PathBuf, String>,
    },
}

/// One run's write origins, shared by its builtin plane and its host.
#[derive(Debug)]
pub struct WriteOrigins {
    /// Where originals are copied, as `<n>-<file name>`, and each first
    /// sighting's record as `<n>.json`, resolved like the paths the run
    /// writes.
    staging: PathBuf,
    /// The trace folder of the run, said on each record when it is not the
    /// one beside `staging` ([`Self::traced_in`]).
    traces: Option<PathBuf>,
    /// What the run knows of the files it writes.
    known: Mutex<Known>,
    /// Held by the task that looks up the paths the resumed journal named.
    looking: tokio::sync::Mutex<()>,
    /// The next sighting's number (unique even when two writes race).
    next: AtomicUsize,
    /// Whether an entry that waited for the disk stands in `staging`, the folder by which the
    /// next run finds this one if it dies.
    lasting: AtomicBool,
    /// The root run's ledger, when this one is a child workflow's
    /// ([`Self::of_child`]).
    caller: Option<Arc<WriteOrigins>>,
}

/// What a run knows of the files it writes.
#[derive(Debug, Default)]
struct Known {
    /// The first sighting of every path the run wrote, with its number.
    seen: BTreeMap<String, (WriteOrigin, usize)>,
    /// The paths a resume put back ([`WriteOrigins::adopt`]), in order.
    adopted: Vec<String>,
    /// The paths the run's child workflows wrote.
    children: BTreeSet<String>,
    /// What the journal of a resumed run answered for.
    served: Served,
}

impl WriteOrigins {
    /// An empty ledger that copies originals under `staging`.
    #[must_use]
    pub fn new(staging: PathBuf) -> Self {
        Self {
            staging,
            traces: None,
            known: Mutex::new(Known::default()),
            looking: tokio::sync::Mutex::new(()),
            next: AtomicUsize::new(1),
            lasting: AtomicBool::new(false),
            caller: None,
        }
    }

    /// The ledger of a child workflow the run of `caller` calls. It records
    /// nothing of its own: `caller` (the root run's, however deep the call)
    /// learns which paths the child wrote, so that the end of a failed run can
    /// name the files it leaves in place, and copies aside, before a child
    /// replaces them, the bytes a served read never saw.
    #[must_use]
    pub fn of_child(caller: &Arc<Self>) -> Self {
        let root = caller.caller.as_ref().unwrap_or(caller);
        let mut child = Self::new(root.staging.clone());
        child.caller = Some(Arc::clone(root));
        child
    }

    /// The same ledger for a run whose trace is kept in `traces`, the folder
    /// of another project (#2383): each record names it, so the run that
    /// settles a crashed one's files finds the journal that proves it dead.
    #[must_use]
    pub fn traced_in(mut self, traces: PathBuf) -> Self {
        self.traces = Some(traces);
        self
    }

    /// The directory originals are copied under.
    #[must_use]
    pub fn staging(&self) -> &Path {
        &self.staging
    }

    /// The origin of `path` as this run first wrote it, `None` when the run
    /// never wrote it through `nika:write` or `nika:edit`.
    #[must_use]
    pub fn origin(&self, path: &str) -> Option<WriteOrigin> {
        (self.lock().seen.get(path)).map(|(origin, _)| origin.clone())
    }

    /// The files a resume put back ([`Self::adopt`]), in order.
    #[must_use]
    pub fn adopted(&self) -> Vec<String> {
        self.lock().adopted.clone()
    }

    /// The paths the run's child workflows wrote, sorted.
    #[must_use]
    pub fn children(&self) -> Vec<String> {
        self.lock().children.iter().cloned().collect()
    }

    fn lock(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next sighting's number.
    fn number(&self) -> usize {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Count `path` as a file this run created although it did not write
    /// it: a resumed run put it back from its failed prior run's
    /// quarantine, so it is this run's to quarantine again if this run
    /// fails too. A path already seen keeps its first origin. No record is
    /// staged for it: a crash of this run leaves it where it stands. `file`
    /// is the file the resume put back, which the quarantine checks before
    /// it moves anything; other bytes than the ones it says the run left
    /// there are a person's, copied aside before this run changes them.
    pub fn adopt(&self, path: &str, file: Option<CreatedFile>) {
        let number = self.number();
        let mut known = self.lock();
        (known.seen.entry(path.to_owned())).or_insert((WriteOrigin::Created { file }, number));
        if !known.adopted.iter().any(|adopted| adopted == path) {
            known.adopted.push(path.to_owned());
        }
        if let Some(left) = file.and_then(|file| file.left) {
            known.served.say(path, Said::Left(left));
        }
    }

    /// Record `path` before the run writes it. The first sighting decides:
    /// a later write of the same path, such as an edit after the write that
    /// created it, changes nothing. Its record lands before the write. A
    /// child workflow's write is its caller's to know, and only the bytes the
    /// run does not know are copied for it.
    ///
    /// # Errors
    /// Why the write must not land: it would replace bytes a resumed run does
    /// not know, and no copy of them could be made.
    pub(crate) async fn note<F>(&self, fs: &F, path: &str) -> Result<(), String>
    where
        F: FsReadDyn + FsWriteDyn + FsMetaDyn,
    {
        if self.caller.is_some() || self.lock().seen.contains_key(path) {
            return self.note_unseen(fs, path, false).await;
        }
        let held = self.hold_unseen(fs, path, false).await?;
        // What a resumed run replaces and does know is its own earlier work, no person's file.
        let theirs = held.is_some() || !self.lock().served.resumed;
        let (number, origin) = if let Some(held) = held {
            held
        } else {
            let number = self.number();
            let origin = if fs.exists(Path::new(path)).await {
                let bound = Some(ORIGINAL_COPY_MAX);
                let original = match self.standing(fs, path, bound).await {
                    Standing::Bytes(bytes) => self.keep_copy(fs, path, number, &bytes).await,
                    Standing::NoFile(why) | Standing::Unread(why) => Err(why),
                };
                WriteOrigin::Existed { original }
            } else {
                WriteOrigin::Created { file: None }
            };
            (number, origin)
        };
        let first = {
            let mut known = self.lock();
            let first = !known.seen.contains_key(path);
            if first {
                (known.seen).insert(path.to_owned(), (origin.clone(), number));
            }
            first
        };
        if first {
            let lasts = theirs && matches!(origin, WriteOrigin::Existed { .. });
            self.write_record(fs, path, number, (&origin, None), lasts, false)
                .await;
        }
        Ok(())
    }

    /// After a write of `path` landed: a file the run created is known by
    /// which file it now is and its size (each write replaces it, so the
    /// last one counts), and its record gains them with the sha256 of its
    /// bytes, so a later run can tell this run's bytes from a person's edit.
    /// A person's own file is never moved and needs none; a file past the
    /// copy bound is not read back, and its record proves nothing (a later
    /// run then leaves it in place). `report` is the digest of the bytes a
    /// write marked `keep_on_failure: true` wrote, `None` for any other
    /// write, so the last write decides whether the file is the run's report.
    /// A child workflow's write is only named to its caller.
    pub(crate) async fn wrote<F>(&self, fs: &F, path: &str, report: Option<[u8; 32]>)
    where
        F: FsReadDyn + FsWriteDyn + FsMetaDyn,
    {
        if let Some(caller) = &self.caller {
            caller.now_ours(fs, path).await;
            caller.lock().children.insert(path.to_owned());
            return;
        }
        self.now_ours(fs, path).await;
        let sighting = self.lock().seen.get(path).cloned();
        let Some((WriteOrigin::Created { .. }, number)) = sighting else {
            return;
        };
        let source = Path::new(path);
        let Ok(meta) = fs.metadata(source).await else {
            return;
        };
        let left: Option<[u8; 32]> = if meta.is_file && meta.len <= ORIGINAL_COPY_MAX {
            let bytes = fs.read_pinned(source).await.ok();
            bytes.map(|bytes| sha2::Sha256::digest(&bytes).into())
        } else {
            None
        };
        let file = (meta.identity.filter(|_| meta.is_file)).map(|identity| CreatedFile {
            report,
            left,
            ..CreatedFile::new(identity, meta.len)
        });
        if let Some((WriteOrigin::Created { file: known }, _)) = self.lock().seen.get_mut(path) {
            *known = file;
        }
        let Some(left) = left else {
            return;
        };
        let origin = WriteOrigin::Created { file };
        let digest = crate::data::hex_encode(&left);
        self.write_record(fs, path, number, (&origin, Some(&digest)), false, false)
            .await;
    }

    /// What stands at `path` before a write replaces it, at most `bound`
    /// bytes of it when there is one.
    async fn standing<F>(&self, fs: &F, path: &str, bound: Option<u64>) -> Standing
    where
        F: FsReadDyn + FsMetaDyn,
    {
        let source = Path::new(path);
        let meta = match fs.metadata(source).await {
            Ok(meta) => meta,
            Err(error) => return Standing::Unread(error.to_string()),
        };
        if !meta.is_file {
            return Standing::NoFile("not a regular file".to_owned());
        }
        if let Some(bound) = bound.filter(|bound| meta.len > *bound) {
            return Standing::Unread(format!(
                "{} bytes, over the {bound}-byte copy bound",
                meta.len
            ));
        }
        match fs.read_pinned(source).await {
            Ok(bytes) => Standing::Bytes(bytes),
            Err(link @ FsError::SymlinkRefused { .. }) => Standing::NoFile(link.to_string()),
            Err(error) => Standing::Unread(error.to_string()),
        }
    }

    /// Keep the original `bytes` of `path` under the staging directory, as
    /// sighting `number`'s copy.
    async fn keep_copy<F>(
        &self,
        fs: &F,
        path: &str,
        number: usize,
        bytes: &Bytes,
    ) -> Result<PathBuf, String>
    where
        F: FsReadDyn + FsWriteDyn,
    {
        let name = (Path::new(path).file_name())
            .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
        let name = format!("{number}-{name}");
        self.keep(fs, &name, bytes).await?;
        Ok(self.staging.join(name))
    }

    /// Keep `bytes` as the entry `name` of the staging directory, `0600` in folders made `0700`
    /// ([`FsWriteDyn::write_in_folder`]). That write follows no link, and a project is often
    /// reached through one, so the folder is named under the root's real place.
    async fn keep<F>(&self, fs: &F, name: &str, bytes: &[u8]) -> Result<(), String>
    where
        F: FsReadDyn + FsWriteDyn,
    {
        let folder = self.real_staging(fs).await;
        (fs.write_in_folder(&folder, name, bytes, false).await).map_err(|e| e.to_string())?;
        self.lasting.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// The staging directory under the project root's real place: only the root's own path may
    /// hold a link, never the folders the engine keeps its records in.
    async fn real_staging<F: FsReadDyn>(&self, fs: &F) -> PathBuf {
        fs.canonicalize(Path::new("."))
            .await
            .map_or_else(|_| self.staging.clone(), |root| root.join(&self.staging))
    }

    /// Write sighting `number`'s record (`<n>.json`): the path, `created`
    /// or `existed`, the copy's file name or why there is none, and a
    /// created file's digest once known. Best effort, like the copy: a
    /// record that cannot be written leaves a later run less to settle,
    /// never a wrong move. The run's first entry here waits for the disk, and
    /// so does the record of a person's own file (`lasts`), without which its
    /// copy names no original. The records of the run's own work, which may be
    /// thousands of files, do not: a power failure may take one, and the run
    /// that settles this one then names the file from the journal and leaves
    /// it where it stands. The file a `child` workflow changed is marked: no
    /// journal of this run says that a task was allowed to write it.
    async fn write_record<F>(
        &self,
        fs: &F,
        path: &str,
        number: usize,
        (origin, sha256): (&WriteOrigin, Option<&str>),
        lasts: bool,
        child: bool,
    ) where
        F: FsReadDyn + FsWriteDyn,
    {
        let mut record = serde_json::Map::new();
        record.insert("path".to_owned(), path.into());
        match origin {
            WriteOrigin::Created { file } => {
                record.insert("origin".to_owned(), "created".into());
                if let Some(file) = file {
                    record.insert("device".to_owned(), file.identity.device.into());
                    record.insert("inode".to_owned(), file.identity.inode.into());
                    record.insert("len".to_owned(), file.len.into());
                }
            }
            WriteOrigin::Existed { original } => {
                record.insert("origin".to_owned(), "existed".into());
                match original {
                    Ok(copy) => {
                        let name = copy.file_name().map(|n| n.to_string_lossy().into_owned());
                        record.insert("original".to_owned(), name.into());
                    }
                    Err(reason) => {
                        record.insert("original_error".to_owned(), reason.as_str().into());
                    }
                }
            }
        }
        if let Some(digest) = sha256 {
            record.insert("sha256".to_owned(), digest.into());
        }
        if child {
            record.insert("child".to_owned(), true.into());
        }
        if let Some(traces) = &self.traces {
            let traces = traces.to_string_lossy().into_owned();
            record.insert("traces".to_owned(), traces.into());
        }
        let Ok(bytes) = serde_json::to_vec(&serde_json::Value::Object(record)) else {
            return;
        };
        let name = format!("{number}.json");
        if !lasts && self.lasting.load(Ordering::Relaxed) {
            let folder = self.real_staging(fs).await;
            let _ = (fs.write_in_folder_unsynced(&folder, &name, &bytes)).await;
        } else {
            let _ = self.keep(fs, &name, &bytes).await;
        }
    }
}

#[cfg(test)]
mod tests;
