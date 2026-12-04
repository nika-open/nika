// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat's session folder (spec 02 §Harness images): some applications send no image bytes on
//! the session and write the images a session makes in a folder of their own, named by the
//! session's id. The registry names such a folder for a route only when it holds the files of
//! one session ([`crate::HarnessAdapter`]'s session image folder: today `antigravity`'s
//! `.gemini/antigravity-cli/brain/<session id>/`, under the home its process runs with).
//!
//! This module is the read, under that rule and no other:
//!
//! - the session's id is one plain path component ([`plain_component`]), judged when the session
//!   opens;
//! - the folder is opened as a handle below the home, never through a symbolic link on any
//!   component below it ([`nika_fs::OwnedDir`]), and listed through that handle; a listing of
//!   more than 512 entries refuses the read;
//! - just before the first prompt the folder is listed and the time noted ([`Before`]); an
//!   absent folder lists as empty;
//! - after the turns, an entry is new when its name was not listed before and its time is not
//!   earlier than the noted time, both in whole seconds; new by name only is stale, counted and
//!   never opened;
//! - the new entries are examined in the order of their times, then names: a subfolder, a link,
//!   another node or a file whose link count is not 1 is skipped unopened; a file is opened
//!   relative to the handle, without following a link and without blocking, judged on the opened
//!   file, its first 12 bytes read, and only a PNG, JPEG or WebP signature reads on, to at most
//!   6 MiB and one byte; only a whole image of at most 6 MiB is one, its bytes kept as read;
//! - an image whose digest is that of an image the session delivered, or of one sent with the
//!   prompt, is skipped;
//! - the read stops at the fourth image of a task without `save:`, and under `save:` at the image
//!   that makes the delivery hold five: what is left is counted, never opened.
//!
//! What the read found is a [`HarnessFolderRead`]: it holds no path of the folder, no session
//! id and no home. Each image it took is a [`HarnessImage`] whose bytes were read here, with its
//! [`HarnessFolderImage`] provenance.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::{self, Read as _};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use nika_fs::OwnedDir;
use nika_kernel::ai::harness::{
    DeclaredImages, FolderReadState, FolderSkip, FolderSkipReason, HarnessFolderImage,
    HarnessFolderRead, HarnessImage, HarnessPromptImage,
};
use nika_types::media::{IMAGE_MAX_BYTES, ImageType, sniff};
use nix::fcntl::AtFlags;
use nix::sys::stat::{FileStat, SFlag, fstatat};
use sha2::{Digest as _, Sha256};

/// How many leading bytes judge whether an entry may be an image.
const SIGNATURE_BYTES: u64 = 12;
/// The images a delivery holds before a save refuses it (the fifth-image law).
const SAVE_REFUSES_AT: usize = nika_types::access::MAX_HARNESS_IMAGES + 1;

/// Where a route's application keeps the images of one session: `below_home`/`<session id>/`
/// under `home`, the home directory the application's process runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionFolder {
    /// The route whose folder it is.
    pub(crate) seat: String,
    /// The application's home (its process's `HOME`).
    pub(crate) home: PathBuf,
    /// The folder of the sessions below the home, `/`-separated plain components.
    pub(crate) below_home: &'static str,
}

/// Whether `id` names one plain path component: 1 to 128 bytes of ASCII letters, digits, `.`,
/// `_` and `-`, and neither `.` nor `..`.
pub(crate) fn plain_component(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// The listing before the first prompt and the time noted with it.
#[derive(Debug, Clone)]
pub(crate) struct Before {
    names: BTreeSet<String>,
    noted_secs: i64,
    /// Why the folder could not be listed then (an absent folder lists as empty).
    refused: Option<FolderReadState>,
}

impl SessionFolder {
    /// List the folder of session `id` and note the time, just before the first prompt.
    pub(crate) fn before(&self, id: &str) -> Before {
        let noted_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        let listed = self.open(id).and_then(|dir| listing(&dir));
        match listed {
            Ok(names) => Before {
                names,
                noted_secs,
                refused: None,
            },
            Err(FolderReadState::Absent) => Before {
                names: BTreeSet::new(),
                noted_secs,
                refused: None,
            },
            Err(state) => Before {
                names: BTreeSet::new(),
                noted_secs,
                refused: Some(state),
            },
        }
    }

    /// Read the folder of session `id` after its turns ran: what the read found, and the images
    /// of the task it took, in the order it took them. `delivered` are the images the session
    /// delivered on this attempt, `sent` those sent with its prompt.
    pub(crate) fn read(
        &self,
        id: &str,
        before: &Before,
        declared: DeclaredImages,
        delivered: &[HarnessImage],
        sent: &[HarnessPromptImage],
    ) -> (HarnessFolderRead, Vec<HarnessImage>) {
        let refused = |state| {
            (
                HarnessFolderRead::unread(self.seat.clone(), state),
                Vec::new(),
            )
        };
        let dir = match self.open(id) {
            Ok(dir) => dir,
            Err(state) => return refused(state),
        };
        let names = match listing(&dir) {
            Ok(names) => names,
            Err(state) => return refused(state),
        };
        if let Some(state) = before.refused {
            return refused(state);
        }
        let mut read = HarnessFolderRead::unread(self.seat.clone(), FolderReadState::Read);
        read.listed = names.len();
        let mut new = Vec::new();
        for name in &names {
            if before.names.contains(name) {
                continue;
            }
            let entry = Entry::of(&dir, name);
            if entry.mtime_secs < before.noted_secs {
                read.stale += 1;
            } else {
                new.push(entry);
            }
        }
        new.sort_by(|a, b| {
            (a.mtime_secs, a.mtime_nsec, &a.name).cmp(&(b.mtime_secs, b.mtime_nsec, &b.name))
        });
        read.new_entries = new.len();
        let known = Known::of(delivered, sent);
        let keep = if declared == DeclaredImages::Save {
            SAVE_REFUSES_AT.saturating_sub(known.delivered_images)
        } else {
            nika_types::access::MAX_HARNESS_IMAGES
        };
        let mut images = Vec::new();
        let mut skipped = Vec::new();
        for (at, entry) in new.iter().enumerate() {
            if images.len() >= keep {
                read.not_examined = new.len() - at;
                break;
            }
            match entry.examine(&dir, &known) {
                Ok(bytes) => images.push(self.image(entry, bytes, images.len())),
                Err(reason) => skipped.push(FolderSkip::new(&entry.name, reason)),
            }
        }
        read.images = images.len();
        skipped.sort_by(|a, b| a.entry.cmp(&b.entry));
        read.skipped_more = skipped.len().saturating_sub(HarnessFolderRead::MAX_SKIPPED);
        skipped.truncate(HarnessFolderRead::MAX_SKIPPED);
        read.skipped = skipped;
        (read, images)
    }

    /// The folder of session `id`, opened as a handle: the home resolved to its real path (a
    /// link above or at the home is the user's own), then each component below it opened as a
    /// real directory, never through a symbolic link.
    fn open(&self, id: &str) -> Result<OwnedDir, FolderReadState> {
        let home = std::fs::canonicalize(&self.home).map_err(|error| absent_or(&error))?;
        let mut dir = OwnedDir::open(&home).map_err(|error| absent_or(&error))?;
        for component in self.below_home.split('/').chain(std::iter::once(id)) {
            dir = match dir.open_below(&[component]) {
                Ok(below) => below,
                Err(error) => return Err(refusal(&dir, component, &error)),
            };
        }
        Ok(dir)
    }

    /// One image of the task: its bytes as read, their type and digest, and where it came from.
    /// Its key correlates its storage and its write within the task and is never written out:
    /// its observation names no call.
    fn image(&self, entry: &Entry, bytes: Vec<u8>, index: usize) -> HarnessImage {
        let mut image = HarnessImage::new(format!("\u{0}session-folder-image-{index}"));
        image.mime_type = sniff(&bytes).map(|info| info.image_type.mime().to_owned());
        image.received_bytes = u64::try_from(bytes.len()).ok();
        image.sha256 = Some(digest(&bytes));
        image.data = Some(bytes.into());
        image.folder = Some(HarnessFolderImage::new(
            self.seat.clone(),
            &entry.name,
            entry.mtime_ms(),
        ));
        image
    }
}

/// The digests the read skips: of the images the session delivered on this attempt, and of
/// the images sent with its prompt.
struct Known {
    delivered: BTreeSet<String>,
    delivered_images: usize,
    sent: BTreeSet<String>,
}

impl Known {
    fn of(delivered: &[HarnessImage], sent: &[HarnessPromptImage]) -> Self {
        let received: Vec<&HarnessImage> = (delivered.iter())
            .filter(|image| image.data.is_some())
            .collect();
        Self {
            delivered: (received.iter())
                .filter_map(|image| image.sha256.clone())
                .collect(),
            delivered_images: received.len(),
            sent: (sent.iter())
                .filter_map(|image| STANDARD.decode(&image.data).ok())
                .map(|bytes| digest(&bytes))
                .collect(),
        }
    }
}

/// What a listed entry is, as its own node (a link never followed), and its time.
#[derive(Debug)]
struct Entry {
    name: String,
    node: Node,
    mtime_secs: i64,
    mtime_nsec: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Node {
    File {
        one_link: bool,
    },
    Directory,
    Link,
    Other,
    /// The entry could not be looked at (gone since the listing, say).
    Unknown,
}

impl Entry {
    /// The entry `name` of `dir`, looked at without following a link. An entry that cannot be
    /// looked at is new by its time, and unreadable when examined.
    fn of(dir: &OwnedDir, name: &str) -> Self {
        match fstatat(
            dir.as_file(),
            OsStr::new(name),
            AtFlags::AT_SYMLINK_NOFOLLOW,
        ) {
            Ok(stat) => Self {
                name: name.to_owned(),
                node: node_of(&stat),
                mtime_secs: stat.st_mtime,
                mtime_nsec: stat.st_mtime_nsec,
            },
            Err(_) => Self {
                name: name.to_owned(),
                node: Node::Unknown,
                mtime_secs: i64::MAX,
                mtime_nsec: 0,
            },
        }
    }

    /// Its time in whole milliseconds since the Unix epoch (0 before it).
    fn mtime_ms(&self) -> u64 {
        let ms = i128::from(self.mtime_secs) * 1_000 + i128::from(self.mtime_nsec) / 1_000_000;
        u64::try_from(ms).unwrap_or(0)
    }

    /// The bytes of an image of the task, or why the entry is none.
    fn examine(&self, dir: &OwnedDir, known: &Known) -> Result<Vec<u8>, FolderSkipReason> {
        match self.node {
            Node::Directory => return Err(FolderSkipReason::Directory),
            Node::Link | Node::File { one_link: false } => return Err(FolderSkipReason::Linked),
            Node::Other => return Err(FolderSkipReason::NotAFile),
            Node::Unknown => return Err(FolderSkipReason::Unreadable),
            Node::File { one_link: true } => {}
        }
        let bytes = read_image(dir, &self.name)?;
        let sha = digest(&bytes);
        if known.delivered.contains(&sha) {
            return Err(FolderSkipReason::Delivered);
        }
        if known.sent.contains(&sha) {
            return Err(FolderSkipReason::Sent);
        }
        Ok(bytes)
    }
}

/// Open the file `name` relative to the folder's handle, without following a link and without
/// blocking, judge the opened file (a regular file, one link, at most 6 MiB), read its first 12
/// bytes, and read on, to at most 6 MiB and one byte, only after a PNG, JPEG or WebP signature.
fn read_image(dir: &OwnedDir, name: &str) -> Result<Vec<u8>, FolderSkipReason> {
    let file = dir.open_relative(Path::new(name)).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData {
            FolderSkipReason::NotAFile
        } else if error.raw_os_error() == Some(nix::errno::Errno::ELOOP as i32) {
            FolderSkipReason::Linked
        } else {
            FolderSkipReason::Unreadable
        }
    })?;
    let meta = file.metadata().map_err(|_| FolderSkipReason::Unreadable)?;
    if !meta.file_type().is_file() {
        return Err(FolderSkipReason::NotAFile);
    }
    if meta.nlink() != 1 {
        return Err(FolderSkipReason::Linked);
    }
    if meta.len() > IMAGE_MAX_BYTES {
        return Err(FolderSkipReason::TooLarge);
    }
    let mut bytes = Vec::new();
    (&file)
        .take(SIGNATURE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|_| FolderSkipReason::Unreadable)?;
    if !matches!(
        ImageType::sniff(&bytes),
        Some(ImageType::Png | ImageType::Jpeg | ImageType::Webp)
    ) {
        return Err(FolderSkipReason::NotAnImage);
    }
    (&file)
        .take(IMAGE_MAX_BYTES + 1 - SIGNATURE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|_| FolderSkipReason::Unreadable)?;
    let read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if read > IMAGE_MAX_BYTES {
        return Err(FolderSkipReason::TooLarge);
    }
    if !nika_types::access::image_is_complete(&bytes) {
        return Err(FolderSkipReason::Incomplete);
    }
    Ok(bytes)
}

/// The folder's names through its handle, refused past 512 entries: it reads one name past the
/// bound and stops, so a folder of any size costs 513 names.
fn listing(dir: &OwnedDir) -> Result<BTreeSet<String>, FolderReadState> {
    let names = dir
        .names_up_to(HarnessFolderRead::MAX_ENTRIES + 1)
        .map_err(|_| FolderReadState::Unreadable)?;
    if names.len() > HarnessFolderRead::MAX_ENTRIES {
        return Err(FolderReadState::TooManyEntries);
    }
    Ok(names.into_iter().collect())
}

/// Why the component `name` of `dir` did not open as a real directory: absent, a link, another
/// node, or unreadable.
fn refusal(dir: &OwnedDir, name: &str, error: &io::Error) -> FolderReadState {
    if error.kind() == io::ErrorKind::NotFound {
        return FolderReadState::Absent;
    }
    match fstatat(
        dir.as_file(),
        OsStr::new(name),
        AtFlags::AT_SYMLINK_NOFOLLOW,
    ) {
        Ok(stat) => match node_of(&stat) {
            Node::Link => FolderReadState::Linked,
            Node::Directory => FolderReadState::Unreadable,
            _ => FolderReadState::NotADirectory,
        },
        Err(nix::errno::Errno::ENOENT) => FolderReadState::Absent,
        Err(_) => FolderReadState::Unreadable,
    }
}

fn absent_or(error: &io::Error) -> FolderReadState {
    if error.kind() == io::ErrorKind::NotFound {
        FolderReadState::Absent
    } else {
        FolderReadState::Unreadable
    }
}

fn node_of(stat: &FileStat) -> Node {
    let format = stat.st_mode & SFlag::S_IFMT.bits();
    if format == SFlag::S_IFLNK.bits() {
        Node::Link
    } else if format == SFlag::S_IFDIR.bits() {
        Node::Directory
    } else if format == SFlag::S_IFREG.bits() {
        Node::File {
            one_link: stat.st_nlink == 1,
        }
    } else {
        Node::Other
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
pub(crate) mod tests;
