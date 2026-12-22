// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika-fs` — the production filesystem implementation for the Nika diamond.
//!
//! This crate sits at **L1** (effect crate): it implements the L0.5
//! `nika_kernel::fs` trait family (`FsRead` · `FsWrite` · `FsMeta` ·
//! `FsList`) using real filesystem I/O via `tokio::fs`. Every crate that
//! touches files injects the kernel traits and receives [`TokioFs`] in
//! production, `MockFs` in tests — the kernel contract keeps the engine
//! hermetic (Invariant #27).
//!
//! [`TokioFs`] implements the **`*Dyn` trait-variant companions**
//! (`FsReadDyn` etc. — the `Send`-future forms), so the base traits come
//! for free via the `trait_variant` blanket impls AND the futures are
//! `Send`: consumers may `tokio::spawn` filesystem work directly.
//!
//! ```rust,no_run
//! use nika_fs::TokioFs;
//! use nika_kernel::FsRead;
//! use nika_kernel::fs::FsError;
//! use std::path::Path;
//!
//! # async fn example() -> Result<(), FsError> {
//! let fs = TokioFs;
//! let content = fs.read_to_string(Path::new("workflow.nika")).await?;
//! println!("{content}");
//! # Ok(())
//! # }
//! ```
//!
//! # Atomic writes (the Diamond upgrade vs brouillon)
//!
//! [`FsWrite::write`](nika_kernel::FsWrite) targets atomic semantics per
//! the kernel CANCEL SAFETY contract: contents land in a hidden temp file
//! in the destination directory, then a single `rename` makes them
//! visible (POSIX guarantees rename atomicity within one filesystem).
//! Readers never observe a half-written file. A future dropped between
//! the temp write and the rename may leave a stale `.nika-tmp.*` or `..nika-tmp.*` file —
//! exactly the failure mode the kernel trait documents — and the error
//! path cleans its temp file best-effort. `FsWrite::write` adds no
//! `fsync`: callers needing crash-durability gate it at the
//! policy/engine layer. [`replace_file`] syncs only when its caller asks
//! ([`Durability`]), so each writer keeps the durability it had.
//!
//! **Rename-replace semantics** (differ from a plain in-place write):
//! a replaced regular file's permission bits are kept, and its group and
//! owner where the process may set them ([`ReplaceMode::KeepOr`]); its
//! set-id bits, ACLs and xattrs are not; other hardlinks to the old inode
//! keep the OLD content; a symlink destination is REPLACED by a regular
//! file with a new file's mode, not followed. Callers needing
//! follow-symlink writes gate that at the policy layer.
//!
//! # Security posture
//!
//! `nika-fs` is a **mechanism** crate: it performs exactly the I/O it is
//! asked to perform. Path capability gating (allow-lists, sandbox roots,
//! traversal policy) is the job of `nika-policy` (L1.5) — keeping the
//! effect crate policy-free is what lets the policy layer reason about
//! ALL filesystem access in one place.
//!
//! [`OwnedDir`] is the synchronous crash-durable exception for state machines:
//! it holds a directory descriptor, admits only contained child components,
//! and refuses symlinks at every directory and file open. Callers still choose
//! the root, names, and lifecycle policy.
//!
//! [`RootedFs`] serves one such owned room through the kernel traits, every
//! component walked without following a symlink, every blocking operation
//! registered in the room's [`EffectLedger`] (phases, seal then drain,
//! budgets, write evidence). It is the backend whose pin covers every
//! component; [`TokioFs`]'s pin covers the final component only.
//!
//! [`AnchoredFs`] is [`TokioFs`] with relative paths resolved at a root its
//! caller selected (a run's launch directory or admitted project) instead of
//! the process working directory, which one process cannot hold for several
//! runs at once. It moves coordinates only: no grant, no containment, the same
//! symlink and pin semantics, and the caller's own spelling in what it reports.
//!
//! [`resolve_beneath`] finds where a path below a folder really is one name
//! at a time, reading every link on the way, and reports a way that passes
//! outside the folder even when it ends inside. The caller decides what that
//! means; the walk looks by path, without holding descriptors.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use globset::GlobMatcher;
use nika_kernel::fs::{
    BoundedRead, FileMetadata, FsError, FsListDyn, FsMetaDyn, FsReadDyn, FsWriteDyn,
};

mod contained;
mod owned_dir;
pub use owned_dir::{
    ContainedRead, OwnedDir, ReservedLog, contained_reader, open_owned, read_owned,
};
mod ledger;
pub use ledger::{Drain, Drained, EffectLedger, LedgerRefusal, Phase, Reservation, RoomLimits};
mod rooted;
pub use rooted::{Capped, RootedFs, read_capped};
mod anchored;
pub use anchored::AnchoredFs;
mod beneath;
pub use beneath::{Beneath, Escape, MAX_LINKS, resolve_beneath};
mod remove;
mod replace;
pub use replace::{Durability, ReplaceMode, replace_file};
mod write_new;

#[cfg(test)]
mod write_new_tests;

#[cfg(test)]
mod remove_tests;

#[cfg(test)]
mod room_harness;

#[cfg(test)]
mod ledger_tests;

#[cfg(test)]
mod rooted_tests;

#[cfg(test)]
mod pin_tests;

#[cfg(test)]
#[cfg(unix)]
mod contained_tests;

#[cfg(test)]
mod replace_tests;

#[cfg(test)]
#[cfg(unix)]
mod beneath_tests;

/// Monotonic input of the temp-file discriminator: two writes in one
/// process never hash the same value.
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// An unpredictable discriminator for a temporary name: the per-process
/// counter, hashed by std's randomly keyed `SipHash` (`RandomState` takes
/// its keys from the operating system's random source). The counter keeps
/// names distinct within the process; the keys keep them unguessable from
/// outside it, so no entry can be planted at a temporary name in advance.
fn spare_discriminator() -> u64 {
    use std::hash::BuildHasher as _;
    std::hash::RandomState::new().hash_one(TMP_COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Production filesystem backed by `tokio::fs`.
///
/// Zero-size — no allocation, no state, trivially `Copy`/`Default`. The
/// only production site touching `tokio::fs`; pure crates (L0) and the
/// kernel (L0.5) stay filesystem-free.
///
/// Implements the four `*Dyn` kernel companions (`Send` futures), which
/// blanket-provide the base `FsRead`/`FsWrite`/`FsMeta`/`FsList` — and
/// therefore the umbrella `Fs` super-trait.
#[derive(Debug, Clone, Copy, Default)]
pub struct TokioFs;

impl FsReadDyn for TokioFs {
    /// Read a file's entire contents as bytes.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn read(&self, path: &Path) -> Result<Bytes, FsError> {
        let data = tokio::fs::read(path)
            .await
            .map_err(|e| FsError::from_io(&e, path))?;
        Ok(Bytes::from(data))
    }

    /// Read a file's entire contents as a UTF-8 string.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn read_to_string(&self, path: &Path) -> Result<String, FsError> {
        tokio::fs::read_to_string(path)
            .await
            .map_err(|e| FsError::from_io(&e, path))
    }

    /// Check whether a path exists. I/O errors (permission, broken
    /// symlink) report `false` — existence is a query, not an assertion.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn exists(&self, path: &Path) -> bool {
        tokio::fs::try_exists(path).await.unwrap_or(false)
    }

    /// Canonicalize a path (resolve symlinks and relative components).
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError> {
        tokio::fs::canonicalize(path)
            .await
            .map_err(|e| FsError::from_io(&e, path))
    }

    /// Read a file through the host pin: the final component is opened with
    /// `O_NOFOLLOW`, so the kernel refuses a symlinked name inside the open
    /// itself (`SymlinkRefused`). An ancestor symlink is still followed: only
    /// a boundary judgment made before the open covers the ancestors, and
    /// [`RootedFs`] is the backend that pins every component.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only); the blocking open and read run
    /// to completion in the background when the future is dropped.
    async fn read_pinned(&self, path: &Path) -> Result<Bytes, FsError> {
        self.read_pinned_identified(path)
            .await
            .map(|(bytes, _)| bytes)
    }

    /// The host pin's read, with the device and inode `fstat` gives for the handle it opened.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only); as [`Self::read_pinned`].
    async fn read_pinned_identified(
        &self,
        path: &Path,
    ) -> Result<(Bytes, Option<(u64, u64)>), FsError> {
        let owned = path.to_path_buf();
        tokio::task::spawn_blocking(move || read_final_nofollow(&owned))
            .await
            .map_err(|error| FsError::Io {
                reason: format!("pinned read worker failed: {error}"),
            })?
    }

    /// The contained read from the working directory (`contained` module docs): a relative path
    /// below it, and any other path from the filesystem root, with no link followed at any
    /// component.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only); the blocking walk and read run to completion in
    /// the background when the future is dropped.
    async fn read_contained(&self, path: &Path, limit: u64) -> Result<BoundedRead, FsError> {
        let read = contained_off_worker(PathBuf::from("."), path, limit).await;
        read.map(|(read, _)| read)
    }

    /// [`Self::read_contained`], with the identity of the file the walk opened, read from its
    /// handle.
    ///
    /// CANCEL SAFETY: as [`Self::read_contained`].
    async fn read_contained_identified(
        &self,
        path: &Path,
        limit: u64,
    ) -> Result<(BoundedRead, Option<(u64, u64)>), FsError> {
        contained_off_worker(PathBuf::from("."), path, limit).await
    }
}

/// [`contained::read_contained_identified_at`] on a blocking worker, never on the async one.
async fn contained_off_worker(
    anchor: PathBuf,
    path: &Path,
    limit: u64,
) -> Result<contained::Identified, FsError> {
    let owned = path.to_path_buf();
    let read = move || contained::read_contained_identified_at(&anchor, &owned, limit);
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|error| FsError::Io {
            reason: format!("contained read worker failed: {error}"),
        })?
}

/// The identity of the open handle `file`: its device and inode from `fstat`, the device reported
/// as [`nika_kernel::fs::PROCFS_DEVICE`] when `fstatfs` says the handle lives on procfs (Linux).
/// `None` for inode 0, which names nothing.
///
/// # Errors
/// The `fstat` of the handle.
pub fn handle_identity(file: &std::fs::File) -> std::io::Result<Option<(u64, u64)>> {
    use std::os::unix::fs::MetadataExt as _;
    let meta = file.metadata()?;
    if meta.ino() == 0 {
        return Ok(None);
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use nix::sys::statfs::{PROC_SUPER_MAGIC, fstatfs};
        if fstatfs(file).is_ok_and(|fs| fs.filesystem_type() == PROC_SUPER_MAGIC) {
            return Ok(Some((nika_kernel::fs::PROCFS_DEVICE, meta.ino())));
        }
    }
    Ok(Some((meta.dev(), meta.ino())))
}

/// The host pin's open and read as one blocking unit: `O_NOFOLLOW` on the
/// final component only (its `ELOOP` is the typed `SymlinkRefused`), without
/// `O_NONBLOCK`, the same open the judged read has always made. The opened file's device and
/// inode come from `fstat` on that same handle (`None` for inode 0, which names nothing).
fn read_final_nofollow(path: &Path) -> Result<(Bytes, Option<(u64, u64)>), FsError> {
    use nix::fcntl::OFlag;

    let opened = nix::fcntl::open(
        path,
        OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::empty(),
    );
    let fd = match opened {
        Ok(fd) => fd,
        Err(nix::errno::Errno::ELOOP) => {
            return Err(FsError::SymlinkRefused {
                path: path.display().to_string(),
            });
        }
        Err(errno) => return Err(FsError::from_io(&std::io::Error::from(errno), path)),
    };
    let mut file = std::fs::File::from(fd);
    let identity = handle_identity(&file).map_err(|error| FsError::from_io(&error, path))?;
    let mut contents = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut contents)
        .map_err(|error| FsError::from_io(&error, path))?;
    Ok((Bytes::from(contents), identity))
}

/// `folder`, held by a descriptor: its deepest existing ancestor is walked from the root refusing
/// a link at every component ([`OwnedDir::open`]), then each missing folder below it is made and
/// opened through the held descriptor ([`OwnedDir::create_below`], owner-only). A folder swapped
/// for a link is refused before anything is made where the link leads.
///
/// # Errors
/// A component is a link or not a folder, a name is not UTF-8, or a folder cannot be made.
fn held_folder(folder: &Path) -> std::io::Result<OwnedDir> {
    let mut existing = folder;
    let mut missing = Vec::new();
    // A look at names only: nothing is opened or followed here.
    while std::fs::symlink_metadata(existing).is_err() {
        let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
            break;
        };
        missing.push(name.to_str().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a folder name is not UTF-8",
            )
        })?);
        existing = parent;
    }
    let existing = if existing.as_os_str().is_empty() {
        Path::new(".")
    } else {
        existing
    };
    let held = OwnedDir::open(existing)?;
    if missing.is_empty() {
        return Ok(held);
    }
    missing.reverse();
    held.create_below(&missing)
}

/// `write` the entry `name` in `folder`, held as [`held_folder`] holds it, off the async worker.
async fn in_held_folder(
    folder: &Path,
    name: &str,
    contents: &[u8],
    write: fn(&OwnedDir, &str, &[u8]) -> std::io::Result<()>,
) -> Result<(), FsError> {
    let (folder, name, contents) = (folder.to_path_buf(), name.to_owned(), contents.to_vec());
    tokio::task::spawn_blocking(move || {
        let dir = held_folder(&folder).map_err(|e| FsError::from_io(&e, &folder))?;
        write(&dir, &name, &contents).map_err(|e| FsError::from_io(&e, &folder.join(&name)))
    })
    .await
    .map_err(|error| FsError::Io {
        reason: format!("folder write worker failed: {error}"),
    })?
}

impl FsWriteDyn for TokioFs {
    /// A write held to its folder: its deepest existing ancestor is walked refusing a link at
    /// every component and each missing folder is made through the held descriptor, owner-only;
    /// then the entry is replaced through the folder's descriptor
    /// ([`OwnedDir::write_atomic_bytes`]), or created only where absent
    /// ([`OwnedDir::write_once_bytes`]).
    async fn write_in_folder(
        &self,
        folder: &Path,
        name: &str,
        contents: &[u8],
        exclusive: bool,
    ) -> Result<(), FsError> {
        let write = if exclusive {
            OwnedDir::write_once_bytes
        } else {
            OwnedDir::write_atomic_bytes
        };
        in_held_folder(folder, name, contents, write).await
    }

    /// [`OwnedDir::write_atomic_bytes_unsynced`] in the same held folder.
    async fn write_in_folder_unsynced(
        &self,
        folder: &Path,
        name: &str,
        contents: &[u8],
    ) -> Result<(), FsError> {
        let write = OwnedDir::write_atomic_bytes_unsynced;
        in_held_folder(folder, name, contents, write).await
    }

    /// Publish a completed sibling file with an exclusive hard link.
    /// No fsync is added. The owned blocking operation can finish after its
    /// future is dropped; cleanup of the temporary name is best-effort.
    async fn write_new(&self, path: &Path, contents: &[u8]) -> Result<(), FsError> {
        let path = path.to_path_buf();
        let contents = contents.to_vec();
        tokio::task::spawn_blocking(move || {
            let staged = write_new::StagedFile::create(&path, &contents)?;
            staged.publish(&path)
        })
        .await
        .map_err(|error| FsError::Io {
            reason: format!("exclusive write worker failed: {error}"),
        })?
    }

    /// Write contents to a file atomically (creates or overwrites).
    ///
    /// Parent directories are created automatically (brouillon parity).
    /// Contents land in a temp file beside the destination, then one
    /// `rename` publishes them — readers never see a partial file.
    /// Rename-replace keeps a replaced file's permission bits but not its
    /// xattrs, diverges other hardlinks, and replaces (does not follow) a
    /// symlink destination — see the crate docs.
    ///
    /// # Errors
    ///
    /// `InvalidInput` when `path` has no file name (e.g. `/`); otherwise
    /// any underlying I/O error. On error the temp file is removed
    /// best-effort.
    ///
    /// CANCEL SAFETY: the blocking write detaches (not aborts) on drop —
    /// a cancelled write may still complete in the background, either
    /// leaving a stale `.nika-tmp.*` or `..nika-tmp.*` file or fully publishing the
    /// destination, but NEVER a partial destination (the
    /// kernel-documented trade).
    async fn write(&self, path: &Path, contents: &[u8]) -> Result<(), FsError> {
        if path.file_name().is_none() {
            return Err(FsError::InvalidData {
                path: path.display().to_string(),
                reason: "write path has no file name".to_owned(),
            });
        }

        if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            tokio::fs::create_dir_all(p)
                .await
                .map_err(|e| FsError::from_io(&e, p))?;
        }

        // A new temporary under a random name (`replace`: created
        // exclusively, so it never opens a planted entry or follows a link
        // there), then one rename. Any failure removes the temporary at a
        // single site; on success it no longer exists. A replaced file's
        // permission bits are kept; a new file gets the default mode, as
        // `tokio::fs::write` gave.
        let owned = path.to_path_buf();
        let body = contents.to_vec();
        tokio::task::spawn_blocking(move || {
            replace_file(
                &owned,
                &body,
                ReplaceMode::KeepOr(0o666),
                Durability::Unsynced,
            )
        })
        .await
        .map_err(|error| FsError::Io {
            reason: format!("write worker failed: {error}"),
        })?
        .map_err(|e| FsError::from_io(&e, path))
    }

    /// Create a directory and all parent directories (idempotent).
    ///
    /// CANCEL SAFETY: partial cancel-safe — each mkdir is atomic; a drop
    /// mid-chain may leave a partial prefix. Idempotent retry OK.
    async fn create_dir_all(&self, path: &Path) -> Result<(), FsError> {
        tokio::fs::create_dir_all(path)
            .await
            .map_err(|e| FsError::from_io(&e, path))
    }

    /// Remove a file.
    ///
    /// CANCEL SAFETY: cancel-safe — single unlink syscall.
    async fn remove_file(&self, path: &Path) -> Result<(), FsError> {
        tokio::fs::remove_file(path)
            .await
            .map_err(|e| FsError::from_io(&e, path))
    }

    /// Remove the regular file `path` names on the host: its existing parent
    /// is held through [`OwnedDir::open`] (no symlink at any component of it,
    /// nothing created; a bare name's parent is `.`), then the final name is
    /// classified without following it and unlinked relative to that held
    /// parent. The host backend is not a sandbox: it acts on the path its
    /// caller chose.
    ///
    /// CANCEL SAFETY: the blocking classification and unlink run to completion
    /// in the background when the future is dropped; dropping it does not
    /// prove the removal stopped.
    async fn remove_regular_file(&self, path: &Path) -> Result<(), FsError> {
        let path = path.to_path_buf();
        tokio::task::spawn_blocking(move || remove_regular_host(&path))
            .await
            .map_err(|error| FsError::Io {
                reason: format!("regular removal worker failed: {error}"),
            })?
    }
}

/// The host's regular removal as one blocking unit: the raw spelling must name
/// a final file, its existing parent is held, then the shared helper acts.
fn remove_regular_host(path: &Path) -> Result<(), FsError> {
    remove::final_name(path)?;
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(FsError::InvalidData {
            path: path.display().to_string(),
            reason: "the path names no final file".to_owned(),
        });
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let held = OwnedDir::open(parent).map_err(|error| FsError::from_io(&error, path))?;
    remove::remove_regular_at(held.as_file(), name, path)
}

impl FsMetaDyn for TokioFs {
    /// Get metadata for a path (follows symlinks, like `stat`), with the
    /// entry's identity (device, inode, names).
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn metadata(&self, path: &Path) -> Result<FileMetadata, FsError> {
        use std::os::unix::fs::MetadataExt as _;
        let meta = tokio::fs::metadata(path)
            .await
            .map_err(|e| FsError::from_io(&e, path))?;
        Ok(
            FileMetadata::new(meta.len(), meta.is_file(), meta.is_dir()).with_identity(
                nika_kernel::fs::FileIdentity::new(meta.dev(), meta.ino(), meta.nlink()),
            ),
        )
    }
}

impl FsListDyn for TokioFs {
    /// List entries in a directory as full paths, deterministically
    /// sorted (byte order) so downstream DAG planning is reproducible.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn list_dir(&self, path: &Path) -> Result<Vec<PathBuf>, FsError> {
        let mut entries = tokio::fs::read_dir(path)
            .await
            .map_err(|e| FsError::from_io(&e, path))?;
        let mut results = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| FsError::from_io(&e, path))?
        {
            results.push(entry.path());
        }
        results.sort();
        Ok(results)
    }

    /// Find files matching a glob pattern relative to a root directory.
    ///
    /// Pattern semantics (brouillon parity): `literal_separator(true)`,
    /// so `*` never crosses `/` while `**` matches zero or more
    /// components. Matching runs against the path RELATIVE to `root`.
    /// Hidden directories (name starting with `.`) are not traversed;
    /// symlinked directories are not followed (`file_type` does not
    /// follow links), so cycles terminate. Results are sorted.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an invalid glob pattern; otherwise any
    /// underlying I/O error (e.g. `NotFound` for a missing root).
    ///
    /// CANCEL SAFETY: cancel-safe (read-only directory walk).
    async fn glob(&self, root: &Path, pattern: &str) -> Result<Vec<PathBuf>, FsError> {
        let matcher = globset::GlobBuilder::new(pattern)
            .literal_separator(true)
            .build()
            .map_err(|e| FsError::InvalidData {
                path: root.display().to_string(),
                reason: format!("invalid glob pattern '{pattern}': {e}"),
            })?
            .compile_matcher();

        let mut results = walk_matches(root, &matcher).await?;
        results.sort();
        Ok(results)
    }
}

/// Compute the parent directory to create (None when the destination is
/// a bare relative name — the cwd already exists) and the unique temp
/// sibling path for an atomic write. Pure — unit-testable without cwd.
fn tmp_sibling(path: &Path) -> (Option<&Path>, PathBuf) {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let dir = parent.unwrap_or_else(|| Path::new("."));
    // Discriminator-derived temp name: embedding the file name
    // would risk ENAMETOOLONG near the 255-byte limit and lossy
    // collisions on non-UTF-8 names (review swarm P2 · 2026-06-10). The
    // discriminator is random, never the pid and a counter: a name an
    // outsider can predict is a name they can plant a link at.
    // A destination may itself look like a temporary name. Distinguish it
    // with punctuation, so case folding cannot alias staging to destination.
    let name = path.file_name().map(std::ffi::OsStr::as_encoded_bytes);
    let prefix = if name.is_some_and(|name| name.starts_with(b".") && !name.starts_with(b"..")) {
        "..nika-tmp"
    } else {
        ".nika-tmp"
    };
    let tmp = dir.join(format!("{prefix}.{:016x}", spare_discriminator()));
    (parent, tmp)
}

/// Iteratively walk `root`, collecting non-directory entries whose
/// root-relative path matches `matcher`. A stack replaces recursion: no
/// `Box::pin` per directory, no recursion-depth concern on deep trees.
///
/// Fail-closed: any `read_dir`/`file_type` error mid-walk (e.g. EACCES
/// on one subdirectory) aborts the WHOLE glob — a workflow engine must
/// not silently return partial file sets.
async fn walk_matches(root: &Path, matcher: &GlobMatcher) -> Result<Vec<PathBuf>, FsError> {
    let mut results = Vec::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let mut entries = tokio::fs::read_dir(&dir)
            .await
            .map_err(|e| FsError::from_io(&e, &dir))?;
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| FsError::from_io(&e, &dir))?
        {
            let path = entry.path();
            if entry
                .file_type()
                .await
                .map_err(|e| FsError::from_io(&e, &path))?
                .is_dir()
            {
                // `file_type` does not follow symlinks, so a symlinked
                // dir reports !is_dir and is treated as a leaf below —
                // cycles cannot occur.
                //
                // Byte-level hidden check: `.`-prefixed names hide even
                // when the rest of the name is not valid UTF-8 (the
                // ASCII prefix byte survives WTF-8 on Windows too) —
                // a `to_str()`-based check would fail OPEN (review P2).
                let hidden = entry.file_name().as_encoded_bytes().first() == Some(&b'.');
                if !hidden {
                    stack.push(path);
                }
            } else {
                // Structurally, every entry descends from `root` by
                // construction (paths are built by join from the stack),
                // so strip_prefix cannot fail — but if it ever did,
                // silently matching against an ABSOLUTE path would be
                // wrong. Skip explicitly instead (review swarm P2).
                let Ok(relative) = path.strip_prefix(root) else {
                    continue;
                };
                if matcher.is_match(relative) {
                    results.push(path);
                }
            }
        }
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Type-level assertions on the public type live in
    // `tests/fs_contract.rs` — here only crate-private invariants.

    #[test]
    fn tmp_counter_is_monotonic() {
        let a = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let b = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        assert!(b > a, "temp discriminator must never repeat in-process");
    }

    #[test]
    fn tmp_sibling_bare_relative_maps_to_cwd() {
        let (parent, tmp) = tmp_sibling(Path::new("bare.txt"));
        assert!(parent.is_none(), "bare name: nothing to create");
        assert_eq!(tmp.parent(), Some(Path::new(".")));
        assert!(
            tmp.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".nika-tmp.")),
            "temp must be a hidden .nika-tmp sibling, got {tmp:?}"
        );
    }

    #[test]
    fn tmp_sibling_nested_path_stays_beside_destination() {
        let dest = Path::new("/abs/dir/file.txt");
        let (parent, tmp) = tmp_sibling(dest);
        assert_eq!(parent, Some(Path::new("/abs/dir")));
        assert_eq!(
            tmp.parent(),
            dest.parent(),
            "temp and destination must share a directory (same-fs rename)"
        );
    }

    #[test]
    fn tmp_sibling_never_repeats() {
        let a = tmp_sibling(Path::new("/d/f")).1;
        let b = tmp_sibling(Path::new("/d/f")).1;
        assert_ne!(a, b, "two writes to one destination need distinct temps");
    }
}
