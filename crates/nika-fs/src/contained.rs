// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The contained read of the host backends ([`FsReadDyn::read_contained`]): one regular file, at
//! most a limit of its bytes, reached through held directory descriptors so that no symbolic
//! link on its way is ever followed.
//!
//! The walk starts at the root the backend holds: the working directory of [`TokioFs`], the
//! anchor of [`AnchoredFs`]. The root resolves once to its real path and is held; a root that
//! cannot be held refuses [`FsError::RootUnavailable`], never a read without it. A path inside
//! the root (a relative one whose `..` never climbs above it, or an absolute one below the root
//! as given or as resolved) is walked from the held root. Any other path is walked from the
//! filesystem root, past the system's own aliases on macOS (`/var`, `/tmp`, `/etc`), as
//! [`OwnedDir::open`] walks it. Each directory is opened without following it and held, and a
//! `..` steps back to the directory held before it, so a link it would cross is met first. The
//! final name is opened without following it and without waiting for a FIFO peer, and only a
//! regular file is read.
//!
//! The size is judged twice: by the open handle's size before any byte is read, then by what
//! the read meets, which is never more than the limit and one byte.
//!
//! [`FsReadDyn::read_contained`]: nika_kernel::fs::FsReadDyn::read_contained
//! [`TokioFs`]: crate::TokioFs
//! [`AnchoredFs`]: crate::AnchoredFs

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use nika_kernel::fs::{BoundedRead, FsError};
use nix::fcntl::AtFlags;
use nix::sys::stat::{SFlag, fstatat};

use crate::OwnedDir;
use crate::owned_dir::{open_dir, open_regular_file};

/// Read at most `limit` bytes of the regular file `path` names, walked from the root `anchor`
/// (module docs; an empty anchor is the working directory). Blocking: a backend runs it off its
/// async workers.
#[cfg(test)]
pub(crate) fn read_contained_at(
    anchor: &Path,
    path: &Path,
    limit: u64,
) -> Result<BoundedRead, FsError> {
    read_contained_identified_at(anchor, path, limit).map(|(read, _)| read)
}

/// The contained read of `path` below `anchor` (module docs), with the identity of the file it opened, read from the open handle
/// ([`crate::handle_identity`]): its device and inode, or the procfs device.
pub(crate) fn read_contained_identified_at(
    anchor: &Path,
    path: &Path,
    limit: u64,
) -> Result<Identified, FsError> {
    let anchor = if anchor.as_os_str().is_empty() {
        Path::new(".")
    } else {
        anchor
    };
    let unheld = |error: io::Error| FsError::RootUnavailable {
        root: anchor.display().to_string(),
        reason: error.to_string(),
    };
    let real = std::fs::canonicalize(anchor).map_err(unheld)?;
    let root = OwnedDir::open(&real).map_err(unheld)?;
    if let Some(relative) = inside(anchor, &real, path) {
        return read_below_identified(&root, &relative, Path::new(""), limit);
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        real.join(path)
    };
    let top = Path::new("/");
    let fs_root = OwnedDir::open(top).map_err(|error| FsError::from_io(&error, top))?;
    read_below_identified(&fs_root, &past_aliases(&absolute), top, limit)
}

/// A contained read and the identity of the file it opened.
pub(crate) type Identified = (BoundedRead, Option<(u64, u64)>);

/// `path` below the root, when it names a path inside it (module docs): a relative path whose
/// `..` never climbs above the root, or an absolute one below the root as given or as resolved.
fn inside(anchor: &Path, real: &Path, path: &Path) -> Option<PathBuf> {
    let relative = if path.is_absolute() {
        path.strip_prefix(real)
            .or_else(|_| path.strip_prefix(anchor))
            .ok()?
    } else {
        path
    };
    let mut depth = 0usize;
    for component in relative.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(_) => depth += 1,
            Component::ParentDir => depth = depth.checked_sub(1)?,
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(relative.to_path_buf())
}

/// An absolute path as a walk from the filesystem root. On macOS, `/var`, `/tmp` and `/etc` are
/// the system's own links into `/private`: the walk starts at their targets, as
/// [`OwnedDir::open`] does, so they are never taken for a link a caller placed.
fn past_aliases(absolute: &Path) -> PathBuf {
    let below = absolute.strip_prefix("/").unwrap_or(absolute);
    #[cfg(target_os = "macos")]
    if let Some(Component::Normal(first)) = below.components().next()
        && matches!(first.to_str(), Some("var" | "tmp" | "etc"))
    {
        return Path::new("private").join(below);
    }
    below.to_path_buf()
}

/// Walk `relative` below `base` through held descriptors and read its final regular file (module
/// docs). `from` spells where the walk starts, for the path an error names. A `..` at the walk's
/// start stays there, as `/..` is `/`; a path inside a root never climbs that far ([`inside`]).
#[cfg(test)]
pub(crate) fn read_below(
    base: &OwnedDir,
    relative: &Path,
    from: &Path,
    limit: u64,
) -> Result<BoundedRead, FsError> {
    read_below_identified(base, relative, from, limit).map(|(read, _)| read)
}

/// The walk of `relative` below `base` (module docs), with the identity of the file it opened.
fn read_below_identified(
    base: &OwnedDir,
    relative: &Path,
    from: &Path,
    limit: u64,
) -> Result<Identified, FsError> {
    let start = base
        .as_file()
        .try_clone()
        .map_err(|error| FsError::from_io(&error, from))?;
    let mut held = vec![start];
    let mut walked = from.to_path_buf();
    let mut parts = (relative.components())
        .filter(|part| !matches!(part, Component::CurDir))
        .peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        let name = match part {
            Component::Normal(name) => name,
            Component::ParentDir if !last => {
                walked.push("..");
                if held.len() > 1 {
                    held.pop();
                }
                continue;
            }
            _ => break,
        };
        walked.push(name);
        let Some(parent) = held.last() else {
            break;
        };
        if last {
            return read_file(parent, name, &walked, limit);
        }
        match open_dir(parent, name) {
            Ok(dir) => held.push(dir),
            Err(error) => return Err(refusal(parent, name, &walked, &error)),
        }
    }
    Err(FsError::InvalidData {
        path: walked.display().to_string(),
        reason: "the path names no file".to_owned(),
    })
}

/// Open the final name as a regular file without following it or waiting for a FIFO peer, then
/// read it under `limit` ([`bounded`]), with the identity of the open handle.
fn read_file(
    parent: &File,
    name: &OsStr,
    walked: &Path,
    limit: u64,
) -> Result<Identified, FsError> {
    let mut file =
        open_regular_file(parent, name).map_err(|e| refusal(parent, name, walked, &e))?;
    let identity =
        crate::handle_identity(&file).map_err(|error| FsError::from_io(&error, walked))?;
    let size = (file.metadata())
        .map_err(|error| FsError::from_io(&error, walked))?
        .len();
    let read = bounded(&mut file, size, limit).map_err(|error| FsError::from_io(&error, walked))?;
    Ok((read, identity))
}

/// A refused open: a symbolic link at `name` is [`FsError::SymlinkRefused`] naming the path
/// walked to it (a no-follow open says `ELOOP` or `ENOTDIR` by platform and component, so a look
/// without following names it); any other refusal keeps its kind.
fn refusal(parent: &File, name: &OsStr, walked: &Path, error: &io::Error) -> FsError {
    let link = fstatat(parent, name, AtFlags::AT_SYMLINK_NOFOLLOW)
        .is_ok_and(|stat| stat.st_mode & SFlag::S_IFMT.bits() == SFlag::S_IFLNK.bits());
    if link {
        return FsError::SymlinkRefused {
            path: walked.display().to_string(),
        };
    }
    FsError::from_io(error, walked)
}

/// The bounded read of an open regular file whose handle reported `size` bytes: past `limit` by
/// its size, nothing is read; otherwise at most `limit + 1` bytes are, and a file that grew past
/// `limit` while it was read is over by what the read met. Never cut.
pub(crate) fn bounded(reader: &mut impl Read, size: u64, limit: u64) -> io::Result<BoundedRead> {
    if size > limit {
        return Ok(BoundedRead::Over { len: size });
    }
    let capped = crate::read_capped(reader, limit)?;
    if capped.over {
        return Ok(BoundedRead::Over {
            len: limit.saturating_add(1),
        });
    }
    Ok(BoundedRead::Whole(capped.bytes))
}
