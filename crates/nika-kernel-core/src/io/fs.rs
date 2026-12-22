// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Filesystem traits — ISP decomposition of async FS operations.
//!
//! 4 atomic traits: `FsRead`, `FsWrite`, `FsMeta`, `FsList`.
//! 1 super-trait: `Fs` (blanket for all 4).

use std::path::{Path, PathBuf};

use bytes::Bytes;

#[cfg(test)]
mod legacy_write_tests;

#[cfg(test)]
mod remove_default_tests;

#[cfg(test)]
mod pin_default_tests;

/// Which file an entry is: its device and inode numbers, and how many
/// names (hard links) it has. A run records it for a file it created, so
/// that it never acts later on another file standing at the same path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileIdentity {
    /// The device the file lives on.
    pub device: u64,
    /// Its inode number on that device.
    pub inode: u64,
    /// How many names it has.
    pub links: u64,
}

impl FileIdentity {
    /// Construct (INV-019).
    #[must_use]
    pub const fn new(device: u64, inode: u64, links: u64) -> Self {
        Self {
            device,
            inode,
            links,
        }
    }
}

/// Metadata about a filesystem entry.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileMetadata {
    /// Size in bytes.
    pub len: u64,
    /// Whether the entry is a regular file.
    pub is_file: bool,
    /// Whether the entry is a directory.
    pub is_dir: bool,
    /// Which file the entry is, when the backend can say; `None` otherwise.
    pub identity: Option<FileIdentity>,
}

impl FileMetadata {
    /// Create new file metadata.
    #[must_use]
    pub fn new(len: u64, is_file: bool, is_dir: bool) -> Self {
        Self {
            len,
            is_file,
            is_dir,
            identity: None,
        }
    }

    /// Say which file the entry is.
    #[must_use]
    pub const fn with_identity(mut self, identity: FileIdentity) -> Self {
        self.identity = Some(identity);
        self
    }
}

/// Filesystem errors — the typed taxonomy the `Fs*` traits return.
///
/// Carries the NIKA `FileIo` code range (110–119, sibling of `BlobError`'s
/// 100–102) via `NikaErrorCode` in `crate::errors`. The traits return this
/// instead of `std::io::Result` so the typed Nika error survives the contract
/// boundary (forward-compat: a `std::io::Error` return would discard the code +
/// freeze the un-typed surface once an `Fs` impl is admitted). Mirror the
/// `BlobError`/`ShellError` pattern.
#[derive(Debug, thiserror::Error, miette::Diagnostic)]
#[non_exhaustive]
pub enum FsError {
    /// Path does not exist.
    #[error("path not found: {path}")]
    NotFound {
        /// The path that was not found.
        path: String,
    },

    /// Permission denied for the path.
    #[error("permission denied: {path}")]
    PermissionDenied {
        /// The path access was denied for.
        path: String,
    },

    /// Path already exists (e.g. an exclusive create).
    #[error("path already exists: {path}")]
    AlreadyExists {
        /// The path that already exists.
        path: String,
    },

    /// Content was not valid for the operation (e.g. non-UTF-8 in
    /// `read_to_string`, or an invalid glob pattern).
    #[error("invalid data for {path}: {reason}")]
    InvalidData {
        /// The path (or pattern) involved.
        path: String,
        /// What was invalid.
        reason: String,
    },

    /// A path component is a symlink the operation refuses to follow.
    #[error("symlink refused: {path}")]
    SymlinkRefused {
        /// The path whose component is a symlink.
        path: String,
    },

    /// The backend states no pin, so a pinned read is refused instead of
    /// being served unpinned.
    #[error("pinned read unavailable: {path}")]
    PinUnavailable {
        /// The path the pinned read was asked for.
        path: String,
    },

    /// The directory a contained read walks below could not be held, so
    /// nothing below it was opened ([`FsRead::read_contained`]).
    #[error("the root `{root}` cannot be held: {reason}")]
    RootUnavailable {
        /// The root, as the backend was given it.
        root: String,
        /// Why it could not be held.
        reason: String,
    },

    /// Any other I/O failure.
    #[error("filesystem I/O error: {reason}")]
    Io {
        /// Description of the I/O failure.
        reason: String,
    },
}

impl FsError {
    /// Map a `std::io::Error` (with the path the caller operated on) into the
    /// typed taxonomy. The real L1 `Fs` impl wraps `tokio::fs`/`std::fs` calls
    /// with this: `… .map_err(|e| FsError::from_io(&e, path))`.
    #[must_use]
    pub fn from_io(err: &std::io::Error, path: &Path) -> Self {
        let p = path.display().to_string();
        match err.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound { path: p },
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied { path: p },
            std::io::ErrorKind::AlreadyExists => Self::AlreadyExists { path: p },
            std::io::ErrorKind::InvalidData => Self::InvalidData {
                path: p,
                reason: err.to_string(),
            },
            _ => Self::Io {
                reason: err.to_string(),
            },
        }
    }
}

/// The device an opened file's identity reports when the handle lives on procfs (Linux, judged by
/// the filesystem type of the handle, `fstatfs`): every procfs mount, a second one included, reads
/// the same to a check that withholds a process's environment. No real device has this number.
pub const PROCFS_DEVICE: u64 = u64::MAX;

/// What a bounded read ([`FsRead::read_contained`]) handed over: the whole
/// file, or the word that it holds more than the limit. A file is never cut.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum BoundedRead {
    /// The whole file: at most the limit's bytes.
    Whole(Bytes),
    /// The file holds more than the limit, and nothing past it was read. `len`
    /// is the size its open handle reported before any byte was read, or, for
    /// a file that grew while it was read, the bytes the read met: the limit
    /// and one more.
    Over {
        /// At least this many bytes.
        len: u64,
    },
}

/// Read-only filesystem operations.
///
/// CANCEL SAFETY: every read method is cancel-safe. Read ops have no
/// side effects, so dropping the future abandons the RESULT — note
/// that `tokio::fs`-style impls detach (not abort) the underlying
/// blocking syscall, which runs to completion in the background; for
/// read-only ops that is unobservable.
#[trait_variant::make(FsReadDyn: Send)]
pub trait FsRead: Send + Sync {
    /// Read a file's entire contents as bytes.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn read(&self, path: &Path) -> Result<Bytes, FsError>;

    /// Read a file's entire contents as a UTF-8 string.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn read_to_string(&self, path: &Path) -> Result<String, FsError>;

    /// Check whether a path exists.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn exists(&self, path: &Path) -> bool;

    /// Canonicalize a path (resolve symlinks and relative components).
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError>;

    /// Read a file's entire contents through the backend's pin, so a name a
    /// boundary judged cannot be swapped for a symlink between that judgment
    /// and the open.
    ///
    /// What a pin covers is stated by each backend. The default refuses with
    /// [`FsError::PinUnavailable`] without any I/O: a backend with no pin never
    /// serves an unpinned read in its place.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    fn read_pinned(
        &self,
        path: &Path,
    ) -> impl std::future::Future<Output = Result<Bytes, FsError>> + Send {
        let refused = FsError::PinUnavailable {
            path: path.display().to_string(),
        };
        async move { Err(refused) }
    }

    /// [`Self::read_pinned`], with the identity (device, inode) of the file the pin OPENED, the
    /// device reported as [`PROCFS_DEVICE`] when the handle lives on procfs,
    /// read from the open handle: what a caller compares again when a name it judged could have
    /// been swapped (an ancestor replaced) between the judgment and the open. `None` when the
    /// backend cannot tell, which is the default.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    fn read_pinned_identified(
        &self,
        path: &Path,
    ) -> impl std::future::Future<Output = Result<(Bytes, Option<(u64, u64)>), FsError>> + Send
    {
        let pinned = self.read_pinned(path);
        async move { pinned.await.map(|bytes| (bytes, None)) }
    }

    /// Read the regular file `path` names, at most `limit` bytes of it,
    /// through held directories: a symbolic link at any component the backend
    /// walks is refused ([`FsError::SymlinkRefused`], nothing followed), and so
    /// is a node that is not a regular file, without waiting for a FIFO peer.
    /// A file holding more than `limit` bytes is [`BoundedRead::Over`], judged
    /// by its open handle's size before any byte is read and by what the read
    /// meets, so at most `limit + 1` bytes are ever read. A root the backend
    /// walks below that cannot be held is [`FsError::RootUnavailable`], never
    /// a read without it.
    ///
    /// Which components a backend walks, and from which root, is its own
    /// statement. The default refuses with [`FsError::PinUnavailable`] without
    /// any I/O: a backend with no contained walk never serves another read in
    /// its place.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    fn read_contained(
        &self,
        path: &Path,
        limit: u64,
    ) -> impl std::future::Future<Output = Result<BoundedRead, FsError>> + Send {
        let _ = limit;
        let refused = FsError::PinUnavailable {
            path: path.display().to_string(),
        };
        async move { Err(refused) }
    }

    /// [`Self::read_contained`], with the identity (device, inode) of the file the walk OPENED,
    /// read from the open handle, the device reported as [`PROCFS_DEVICE`] when the handle lives
    /// on procfs: what a caller judges again when a name it judged could have been swapped
    /// between the judgment and the open. `None` when the backend cannot tell, which is the
    /// default.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    fn read_contained_identified(
        &self,
        path: &Path,
        limit: u64,
    ) -> impl std::future::Future<Output = Result<(BoundedRead, Option<(u64, u64)>), FsError>> + Send
    {
        let read = self.read_contained(path, limit);
        async move { read.await.map(|read| (read, None)) }
    }
}

/// Write filesystem operations.
///
/// CANCEL SAFETY: NOT cancel-safe at the raw-syscall level. Impls
/// targeting atomic semantics MUST use temp-file + rename (POSIX
/// guarantees rename atomicity within the same filesystem). A
/// dropped future may leave partial writes OR a stale temp file —
/// and `tokio::fs`-style impls detach (not abort) on drop, so a
/// cancelled write may still fully PUBLISH the destination in the
/// background. Callers on non-atomic impls MUST retry cautiously.
#[trait_variant::make(FsWriteDyn: Send)]
pub trait FsWrite: Send + Sync {
    /// Write contents to a file (creates or overwrites).
    ///
    /// CANCEL SAFETY: NOT cancel-safe unless impl uses atomic
    /// temp-file + rename. Partial writes possible.
    async fn write(&self, path: &Path, contents: &[u8]) -> Result<(), FsError>;

    /// Publish complete contents only if the destination is absent at commit.
    /// An occupied name, including a symlink, returns `AlreadyExists` without
    /// replacing it. Durability is not implied. Cancellation can leave a
    /// temporary file or a completed publication; dropping a future does not
    /// prove that a detached filesystem operation has stopped.
    ///
    /// Existing backends remain source-compatible but must implement this
    /// operation before serving exclusive writes. The default refuses without
    /// I/O; it must never approximate exclusivity with `exists` then `write`.
    fn write_new(
        &self,
        path: &Path,
        contents: &[u8],
    ) -> impl std::future::Future<Output = Result<(), FsError>> + Send {
        let _ = (path, contents);
        async {
            Err(FsError::Io {
                reason: "exclusive publication unsupported by this filesystem backend".to_owned(),
            })
        }
    }

    /// Remove the regular file `path` names, and nothing else. An absent
    /// name answers `NotFound`, a symlink as the final name `SymlinkRefused`
    /// (neither the link nor its target is touched), and a directory, a
    /// special node or a path that names no final file (empty, root, `.`,
    /// `..`, a trailing separator) `InvalidData`. The file's content is never
    /// opened or read, and no parent is created. This is a separate operation
    /// from [`Self::remove_file`], whose raw unlink of any non-directory name
    /// stays as it was.
    ///
    /// Existing backends remain source-compatible but must implement this
    /// operation before serving regular-only removals. The default refuses
    /// without I/O; it must never approximate the check with `metadata` (which
    /// follows links) followed by `remove_file`.
    ///
    /// CANCEL SAFETY: the check and the unlink are two steps, not an atomic
    /// compare-and-remove of one inode: a name replaced between them may be
    /// removed in its place (a substituted link is unlinked, never followed).
    /// Dropping the future does not prove the removal stopped: a detached
    /// blocking operation can still finish in the background.
    fn remove_regular_file(
        &self,
        path: &Path,
    ) -> impl std::future::Future<Output = Result<(), FsError>> + Send {
        let _ = path;
        async {
            Err(FsError::Io {
                reason: "regular-file removal unsupported by this filesystem backend".to_owned(),
            })
        }
    }

    /// Publish `contents` as the entry `name` of the directory `folder`, through a descriptor
    /// held on `folder` and opened without following a link at any of its components: a folder
    /// replaced after the caller judged it never redirects the write. A new temporary entry is
    /// created exclusively beside `name`, synchronized, then renamed over it on the same
    /// descriptor, which is synchronized too, so a link or a hard link at `name` is replaced and
    /// never written through. With `exclusive`, the entry is created only where `name` is absent.
    ///
    /// The default refuses without I/O: a backend that cannot hold a directory descriptor never
    /// approximates this with path-based I/O.
    fn write_in_folder(
        &self,
        folder: &Path,
        name: &str,
        contents: &[u8],
        exclusive: bool,
    ) -> impl std::future::Future<Output = Result<(), FsError>> + Send {
        let _ = (folder, name, contents, exclusive);
        async {
            Err(FsError::Io {
                reason: "a write held to its folder is unsupported by this filesystem backend"
                    .to_owned(),
            })
        }
    }

    /// [`Self::write_in_folder`], not exclusive, held to its folder and replaced in the same way,
    /// that does NOT promise the entry outlives a power failure: it does not wait for the disk,
    /// so the entry may then be missing, empty or its earlier self. Only for an entry whose
    /// reader says it is missing and never guesses what it held.
    ///
    /// The default waits, as [`Self::write_in_folder`] does.
    fn write_in_folder_unsynced(
        &self,
        folder: &Path,
        name: &str,
        contents: &[u8],
    ) -> impl std::future::Future<Output = Result<(), FsError>> + Send {
        self.write_in_folder(folder, name, contents, false)
    }

    /// Create a directory and all parent directories.
    ///
    /// CANCEL SAFETY: partial cancel-safe — each mkdir is atomic, but
    /// a drop mid-chain may leave a partial prefix. Idempotent retry OK.
    async fn create_dir_all(&self, path: &Path) -> Result<(), FsError>;

    /// Remove a file.
    ///
    /// CANCEL SAFETY: cancel-safe — single unlink syscall.
    async fn remove_file(&self, path: &Path) -> Result<(), FsError>;
}

/// Filesystem metadata operations.
///
/// CANCEL SAFETY: cancel-safe (read-only stat syscall).
#[trait_variant::make(FsMetaDyn: Send)]
pub trait FsMeta: Send + Sync {
    /// Get metadata for a path.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn metadata(&self, path: &Path) -> Result<FileMetadata, FsError>;
}

/// Filesystem listing operations.
///
/// CANCEL SAFETY: cancel-safe (read-only — opendir/readdir/closedir).
#[trait_variant::make(FsListDyn: Send)]
pub trait FsList: Send + Sync {
    /// List entries in a directory.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only).
    async fn list_dir(&self, path: &Path) -> Result<Vec<PathBuf>, FsError>;

    /// Find files matching a glob pattern relative to a root directory.
    ///
    /// CANCEL SAFETY: cancel-safe (read-only directory walk).
    async fn glob(&self, root: &Path, pattern: &str) -> Result<Vec<PathBuf>, FsError>;
}

/// Full filesystem access — blanket super-trait.
///
/// Any type implementing all 4 atomic traits automatically satisfies `Fs`.
pub trait Fs: FsRead + FsWrite + FsMeta + FsList {}
impl<T: FsRead + FsWrite + FsMeta + FsList> Fs for T {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_metadata_new() {
        let meta = FileMetadata::new(1024, true, false);
        assert_eq!(meta.len, 1024);
        assert!(meta.is_file);
        assert!(!meta.is_dir);
    }

    #[test]
    fn file_metadata_directory() {
        let meta = FileMetadata::new(0, false, true);
        assert!(meta.is_dir);
        assert!(!meta.is_file);
    }

    fn _assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn file_metadata_is_send_sync() {
        _assert_send_sync::<FileMetadata>();
    }

    /// Verify blanket super-trait: a type implementing all 4 atomics gets Fs for free.
    struct DummyFs;

    impl FsRead for DummyFs {
        async fn read(&self, _: &Path) -> Result<Bytes, FsError> {
            Ok(Bytes::new())
        }
        async fn read_to_string(&self, _: &Path) -> Result<String, FsError> {
            Ok(String::new())
        }
        async fn exists(&self, _: &Path) -> bool {
            false
        }
        async fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError> {
            Ok(path.to_path_buf())
        }
    }

    impl FsWrite for DummyFs {
        async fn write(&self, _: &Path, _: &[u8]) -> Result<(), FsError> {
            Ok(())
        }
        async fn create_dir_all(&self, _: &Path) -> Result<(), FsError> {
            Ok(())
        }
        async fn remove_file(&self, _: &Path) -> Result<(), FsError> {
            Ok(())
        }
    }

    impl FsMeta for DummyFs {
        async fn metadata(&self, _: &Path) -> Result<FileMetadata, FsError> {
            Ok(FileMetadata::new(0, false, false))
        }
    }

    impl FsList for DummyFs {
        async fn list_dir(&self, _: &Path) -> Result<Vec<PathBuf>, FsError> {
            Ok(vec![])
        }
        async fn glob(&self, _: &Path, _: &str) -> Result<Vec<PathBuf>, FsError> {
            Ok(vec![])
        }
    }

    #[test]
    fn blanket_fs_impl() {
        fn _accepts_fs<T: Fs>(_: &T) {}
        let fs = DummyFs;
        _accepts_fs(&fs);
    }
}
