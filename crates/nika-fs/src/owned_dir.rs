// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Descriptor-rooted synchronous filesystem ownership.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::os::fd::AsFd;
use std::path::{Component, Path, PathBuf};

use nix::dir::Dir;
use nix::fcntl::{AT_FDCWD, AtFlags, OFlag, openat, renameat};
use nix::sys::stat::{Mode, SFlag, fstatat, mkdirat};
use nix::unistd::{UnlinkatFlags, linkat, unlinkat};

const DIR_MODE: Mode = Mode::from_bits_truncate(0o700);
const FILE_MODE: Mode = Mode::from_bits_truncate(0o600);

/// How a folder is opened to go through it and nothing else: for search alone, which reads none
/// of its names. Elsewhere there is no such open, and a folder that refuses reading stays refused.
#[cfg(target_os = "macos")]
const TO_CROSS: OFlag = OFlag::O_SEARCH;
#[cfg(target_os = "linux")]
const TO_CROSS: OFlag = OFlag::O_PATH;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
const TO_CROSS: OFlag = OFlag::O_RDONLY;

mod reserved_log;
pub use reserved_log::ReservedLog;

/// An opened directory whose child I/O stays relative to a held descriptor.
///
/// Replacing any visible ancestor after construction cannot redirect later
/// operations. Every component and child name is one contained normal path
/// component; directory and file opens refuse symlinks.
#[derive(Debug)]
pub struct OwnedDir {
    fd: File,
    display: PathBuf,
}

impl OwnedDir {
    /// Walk every normalized component through held descriptors, refusing
    /// symlinks. macOS's inherited `/var`, `/tmp`, and `/etc` aliases are
    /// expanded to their fixed `/private/*` targets before the walk. The
    /// folder itself is opened for reading; a folder above it that refuses
    /// reading, as under a host sandbox that hides it, is only crossed.
    ///
    /// # Errors
    /// The path is inaccessible or any named component is a symlink.
    pub fn open(path: &Path) -> io::Result<Self> {
        let named = normalize_named_path(path)?;
        let anchor = if named.is_absolute() { "/" } else { "." };
        let mut components = (named.components())
            .filter(|part| !matches!(part, Component::RootDir | Component::CurDir))
            .peekable();
        let mut fd = enter(&AT_FDCWD, OsStr::new(anchor), components.peek().is_none())?;
        let mut absolute_depth = named.is_absolute().then_some(0usize);
        let mut walked = PathBuf::from(anchor);
        while let Some(component) = components.next() {
            let last = components.peek().is_none();
            match component {
                Component::RootDir | Component::CurDir => {}
                Component::ParentDir => {
                    walked.push("..");
                    fd = enter(&fd, OsStr::new(".."), last)?;
                    if let Some(depth) = &mut absolute_depth {
                        *depth = depth.saturating_sub(1);
                    }
                }
                Component::Normal(name) => {
                    #[cfg(target_os = "macos")]
                    if absolute_depth == Some(0)
                        && matches!(name.to_str(), Some("var" | "tmp" | "etc"))
                    {
                        fd = enter(&fd, OsStr::new("private"), false)?;
                        fd = enter(&fd, name, last)?;
                        absolute_depth = Some(2);
                        walked.push(name);
                        continue;
                    }
                    walked.push(name);
                    fd = enter(&fd, name, last)
                        .map_err(|error| link_named(&fd, name, &walked, error))?;
                    if let Some(depth) = &mut absolute_depth {
                        *depth += 1;
                    }
                }
                Component::Prefix(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "owned directory: path prefix is not supported",
                    ));
                }
            }
        }
        Ok(Self { fd, display: named })
    }

    /// Open the root and create/open each contained directory component below it.
    ///
    /// # Errors
    /// The root is inaccessible, a component is invalid, or a component is not
    /// a real directory owned beneath the previously opened descriptor.
    pub fn create(root: &Path, components: &[&str]) -> io::Result<Self> {
        Self::open(root)?.create_below(components)
    }

    /// Create/open contained directories below this held capability.
    ///
    /// # Errors
    /// A component is invalid or is not a real contained directory.
    pub fn create_below(&self, components: &[&str]) -> io::Result<Self> {
        let mut fd = self.fd.try_clone()?;
        let mut display = self.display.clone();
        for component in components {
            validate_component(component)?;
            fd = open_or_create_dir(&fd, component)?;
            display.push(component);
        }
        Ok(Self { fd, display })
    }

    /// Open existing contained directories below this held capability.
    ///
    /// # Errors
    /// A component is absent, invalid, or is not a real contained directory.
    pub fn open_below(&self, components: &[&str]) -> io::Result<Self> {
        let mut fd = self.fd.try_clone()?;
        let mut display = self.display.clone();
        for component in components {
            validate_component(component)?;
            fd = open_dir(&fd, OsStr::new(component))?;
            display.push(component);
        }
        Ok(Self { fd, display })
    }

    /// Open a contained regular file, refusing symlinks at every component
    /// and special files without waiting for a FIFO peer.
    ///
    /// # Errors
    /// The relative path is empty, escaping, inaccessible, or redirected.
    pub fn open_relative(&self, relative: &Path) -> io::Result<File> {
        let mut parent = self.fd.try_clone()?;
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "owned directory: relative path is not contained",
                ));
            };
            if components.peek().is_none() {
                return open_regular_file(&parent, name);
            }
            parent = cross_dir(&parent, name)?;
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "owned directory: relative path is empty",
        ))
    }

    /// Read at most `limit` bytes of the contained regular file `relative`, refusing a symbolic
    /// link at every component (spec 02 §Project files: a project file is read under the
    /// project root, never through a link).
    ///
    /// # Errors
    /// [`ContainedRead`]: a link on the way, a missing or unreadable file, or another node.
    pub fn read_contained(&self, relative: &Path, limit: u64) -> Result<Vec<u8>, ContainedRead> {
        let file = match self.open_relative(relative) {
            Ok(file) => file,
            Err(_) if self.names_a_link(relative) => return Err(ContainedRead::Linked),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                return Err(ContainedRead::NotRegular);
            }
            // A socket or a device that refuses to open is another node, never a missing file.
            Err(_) if self.names_another_node(relative) => return Err(ContainedRead::NotRegular),
            Err(_) => return Err(ContainedRead::Missing),
        };
        let mut bytes = Vec::new();
        file.take(limit)
            .read_to_end(&mut bytes)
            .map_err(|_| ContainedRead::Missing)?;
        Ok(bytes)
    }

    /// Whether a component of `relative` is a symbolic link. A no-follow open refuses one with
    /// ELOOP or ENOTDIR depending on the platform and the component, so a look names it.
    fn names_a_link(&self, relative: &Path) -> bool {
        let Ok(mut parent) = self.fd.try_clone() else {
            return false;
        };
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return false;
            };
            match fstatat(&parent, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
                Ok(stat) if stat.st_mode & SFlag::S_IFMT.bits() == SFlag::S_IFLNK.bits() => {
                    return true;
                }
                Ok(_) => {}
                Err(_) => return false,
            }
            match cross_dir(&parent, name) {
                Ok(dir) => parent = dir,
                Err(_) => return false,
            }
        }
        false
    }

    /// Whether the last component of `relative` is a node that is neither a regular file nor a
    /// link nor a folder (a socket, a device, a FIFO), looked at without following a link.
    fn names_another_node(&self, relative: &Path) -> bool {
        let Some(name) = relative.file_name() else {
            return false;
        };
        let parent = match relative.parent() {
            Some(dirs) if !dirs.as_os_str().is_empty() => {
                let Ok(mut parent) = self.fd.try_clone() else {
                    return false;
                };
                for component in dirs.components() {
                    let Component::Normal(part) = component else {
                        return false;
                    };
                    match cross_dir(&parent, part) {
                        Ok(dir) => parent = dir,
                        Err(_) => return false,
                    }
                }
                parent
            }
            _ => match self.fd.try_clone() {
                Ok(fd) => fd,
                Err(_) => return false,
            },
        };
        let Ok(stat) = fstatat(&parent, name, AtFlags::AT_SYMLINK_NOFOLLOW) else {
            return false;
        };
        let kind = stat.st_mode & SFlag::S_IFMT.bits();
        ![SFlag::S_IFREG, SFlag::S_IFLNK, SFlag::S_IFDIR]
            .iter()
            .any(|regular| kind == regular.bits())
    }

    /// Whether `error`, from opening a child as a folder, says the child is no folder (a file,
    /// another node) or a link: the child is then judged as a file, never followed.
    #[must_use]
    pub fn not_a_folder(error: &io::Error) -> bool {
        matches!(
            error.raw_os_error().map(nix::errno::Errno::from_raw),
            Some(nix::errno::Errno::ENOTDIR | nix::errno::Errno::ELOOP)
        )
    }

    /// Borrow the held directory descriptor.
    #[must_use]
    pub fn as_file(&self) -> &File {
        &self.fd
    }

    /// Whether the held folder belongs to the effective user and nobody else may read, write or
    /// enter it (no group or other permission bit).
    ///
    /// # Errors
    /// The held folder cannot be examined.
    pub fn is_private(&self) -> io::Result<bool> {
        Ok(private(&self.fd.metadata()?))
    }

    /// Read at most `cap` bytes of the contained regular file `name`, opened once without
    /// following a link, when that file belongs to the effective user with no group or other
    /// permission bit: the file judged is the file read. `None` when it is absent.
    ///
    /// # Errors
    /// `PermissionDenied` when the file is shared with another user · `InvalidData` when it is
    /// over `cap` or not UTF-8 · any open or read error, a link or another node included.
    pub fn read_private_capped(&self, name: &str, cap: u64) -> io::Result<Option<String>> {
        validate_component(name)?;
        let file = match open_regular_file(&self.fd, OsStr::new(name)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if !private(&file.metadata()?) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "owned directory: the file is shared with another user",
            ));
        }
        let mut bytes = Vec::new();
        file.take(cap.saturating_add(1)).read_to_end(&mut bytes)?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > cap {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "owned directory: the file is over its cap",
            ));
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "owned directory: not UTF-8"))
    }

    /// Write `body` whole under a fresh spare name, then link it in as `name`, so that `name`
    /// never names a part of a file; the spare is removed whatever happens.
    ///
    /// # Errors
    /// `AlreadyExists` when `name` exists (the first whole file is kept) · any write, sync or
    /// link error.
    pub fn write_once_linked(&self, name: &str, body: &[u8]) -> io::Result<()> {
        validate_component(name)?;
        let (spare, mut file) = self.create_spare(name)?;
        let written = file.write_all(body).and_then(|()| file.sync_all());
        drop(file);
        let linked = written.and_then(|()| self.hard_link(&spare, name));
        let removed = self.remove(&spare);
        linked.and(removed)
    }

    /// The path this capability was opened as. It is an identity for display
    /// and comparison only, never reopened ambiently.
    #[must_use]
    pub fn display_path(&self) -> &Path {
        &self.display
    }

    /// Duplicate the held directory capability.
    ///
    /// # Errors
    /// Returns an error when the directory descriptor cannot be duplicated.
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            fd: self.fd.try_clone()?,
            display: self.display.clone(),
        })
    }

    /// Open or create a regular lock file without following a symlink.
    ///
    /// # Errors
    /// Returns an error for an invalid name or when the child cannot be opened safely.
    pub fn open_lock(&self, name: &str) -> io::Result<File> {
        self.open_file(
            name,
            OFlag::O_CREAT
                | OFlag::O_RDWR
                | OFlag::O_NOFOLLOW
                | OFlag::O_NONBLOCK
                | OFlag::O_CLOEXEC,
        )
    }

    /// [`Self::open_lock`], then take its exclusive lock, waiting at most `grace` while it only
    /// looks held: a sibling thread spawning a child duplicates this process's descriptors until
    /// the child's exec closes them, and a BSD `flock` rides the duplicate for that window. A
    /// lock still held after `grace` belongs to another owner and is refused. The lock lasts as
    /// long as the returned file.
    ///
    /// # Errors
    /// [`Self::open_lock`]'s errors; another owner holds the lock; the lock call fails.
    pub fn hold_lock(&self, name: &str, grace: std::time::Duration) -> io::Result<File> {
        const STEP: std::time::Duration = std::time::Duration::from_millis(5);
        let lock = self.open_lock(name)?;
        let mut waited = std::time::Duration::ZERO;
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(std::fs::TryLockError::WouldBlock) if waited < grace => {
                    std::thread::sleep(STEP);
                    waited += STEP;
                }
                Err(error) => return Err(io::Error::other(error.to_string())),
            }
        }
    }

    /// The UTF-8 text of `name` below the directories `components` of this one, read from one
    /// descriptor and never through a symlink: `None` when a directory on the way or the file
    /// is absent. A file holding more than `cap` bytes is refused with `over`, never cut.
    ///
    /// # Errors
    /// An unsafe child, a failed read, more than `cap` bytes (`over`), or bytes that are not
    /// UTF-8.
    pub fn read_capped_below(
        &self,
        components: &[&str],
        name: &str,
        cap: u64,
        over: &str,
    ) -> io::Result<Option<String>> {
        let file = self
            .open_below(components)
            .and_then(|dir| dir.open_relative(Path::new(name)));
        let mut file = match file {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let capped = crate::read_capped(&mut file, cap)?;
        let invalid = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_owned());
        if capped.over {
            return Err(invalid(over));
        }
        String::from_utf8(capped.bytes.to_vec())
            .map(Some)
            .map_err(|_| invalid("stream did not contain valid UTF-8"))
    }

    /// Read an optional UTF-8 regular file without following a symlink.
    ///
    /// # Errors
    /// Returns an error for an invalid name, unsafe child, or invalid UTF-8.
    pub fn read_optional(&self, name: &str) -> io::Result<Option<String>> {
        match self.open_file(name, OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC) {
            Ok(mut file) => {
                let mut text = String::new();
                file.read_to_string(&mut text)?;
                Ok(Some(text))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Read a required UTF-8 regular file without following a symlink.
    ///
    /// # Errors
    /// Returns an error when the child is absent or cannot be read safely.
    pub fn read(&self, name: &str) -> io::Result<String> {
        self.read_optional(name)?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    /// Durably append one line to a regular file.
    ///
    /// # Errors
    /// Returns an error when the child cannot be opened, written, or synchronized safely.
    pub fn append_line(&self, name: &str, line: &str) -> io::Result<()> {
        let flags = OFlag::O_APPEND | OFlag::O_WRONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
        let mut file = match self.open_file(name, flags | OFlag::O_CREAT) {
            // Some filesystems report ENOENT when another creator wins the race.
            // Reopen the now-existing child once, without creating it or writing
            // anything yet. Never retry an uncertain write or change exclusivity.
            Err(error) if error.kind() == io::ErrorKind::NotFound => self.open_file(name, flags)?,
            result => result?,
        };
        // One append operation includes the terminator. A short write is an
        // uncertain partial effect, never a successful line or an automatic retry.
        let framed = format!("{line}\n");
        if file.write(framed.as_bytes())? != framed.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "incomplete appended line",
            ));
        }
        file.sync_all()
    }

    /// Durably append one line to a regular file whose durable content ends at byte `at`.
    /// Bytes after it, left by a write that did not complete, are cut first, so they never join
    /// the line. Returns the file's new durable length. The caller is the file's only writer:
    /// bytes after `at` are cut whoever wrote them.
    ///
    /// # Errors
    /// The file is shorter than `at` ([`io::ErrorKind::InvalidData`]: bytes it held are gone),
    /// or it cannot be opened, cut, written or synchronized safely.
    pub fn append_line_at(&self, name: &str, line: &str, at: u64) -> io::Result<u64> {
        let flags = OFlag::O_APPEND | OFlag::O_WRONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
        let mut file = match self.open_file(name, flags | OFlag::O_CREAT) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => self.open_file(name, flags)?,
            result => result?,
        };
        let held = file.metadata()?.len();
        if held < at {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "owned directory: the file is shorter than its durable content",
            ));
        }
        if held > at {
            file.set_len(at)?;
        }
        let framed = format!("{line}\n");
        if file.write(framed.as_bytes())? != framed.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "incomplete appended line",
            ));
        }
        file.sync_all()?;
        let added = u64::try_from(framed.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "line too long"))?;
        Ok(at.saturating_add(added))
    }

    /// A new file at a fresh random temporary name beside `name`, created
    /// exclusively and without following a link. Only a name this call
    /// created is handed back, so a cleanup never removes another's entry.
    fn create_spare(&self, name: &str) -> io::Result<(String, File)> {
        let mut last = None;
        for _ in 0..8 {
            let (_, spare) = crate::tmp_sibling(Path::new(name));
            let Some(tmp) = spare
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
            else {
                return Err(io::Error::other("owned directory: no temporary name"));
            };
            match self.open_file(
                &tmp,
                OFlag::O_CREAT
                    | OFlag::O_EXCL
                    | OFlag::O_WRONLY
                    | OFlag::O_NOFOLLOW
                    | OFlag::O_CLOEXEC,
            ) {
                Ok(file) => return Ok((tmp, file)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists)))
    }

    /// Durably replace a regular file through a descriptor-relative rename.
    ///
    /// # Errors
    /// Returns an error when the replacement cannot be written, renamed, or synchronized.
    pub fn write_atomic(&self, name: &str, body: &str) -> io::Result<()> {
        validate_component(name)?;
        if self.read_optional(name)?.as_deref() == Some(body) {
            return Ok(());
        }
        self.write_atomic_bytes(name, body.as_bytes())
    }

    /// Replace the entry `name` with `body` through a descriptor-relative rename: a new
    /// temporary entry is created exclusively beside it (never opening a planted entry or
    /// following a link), written and synchronized, then renamed over `name` on the same held
    /// descriptor, which is synchronized too. A link or a hard link at `name` is replaced,
    /// never written through.
    ///
    /// # Errors
    /// Returns an error when the replacement cannot be written, renamed, or synchronized; the
    /// temporary entry is then removed.
    pub fn write_atomic_bytes(&self, name: &str, body: &[u8]) -> io::Result<()> {
        self.replace_entry(name, body, true)
    }

    /// The replacement of [`OwnedDir::write_atomic_bytes`], held to the folder and private like
    /// it, that does not wait for the disk: after a power failure the entry may be missing,
    /// empty or its earlier self.
    ///
    /// # Errors
    /// Returns an error when the replacement cannot be written or renamed; the temporary entry
    /// is then removed.
    pub fn write_atomic_bytes_unsynced(&self, name: &str, body: &[u8]) -> io::Result<()> {
        self.replace_entry(name, body, false)
    }

    fn replace_entry(&self, name: &str, body: &[u8], synced: bool) -> io::Result<()> {
        validate_component(name)?;
        // A random temporary name (`tmp_sibling`'s), never the pid: a
        // predictable name lets an entry planted there refuse every write.
        let (tmp, mut file) = self.create_spare(name)?;
        let result = (|| {
            file.write_all(body)?;
            if synced {
                file.sync_all()?;
            }
            renameat(&self.fd, tmp.as_str(), &self.fd, name).map_err(io_error)?;
            if synced { self.fd.sync_all() } else { Ok(()) }
        })();
        if result.is_err() {
            let _ = self.remove(&tmp);
        }
        result
    }

    /// Create one regular file exactly once and synchronize both the file
    /// and its containing directory.
    ///
    /// This is the durable compare-and-set primitive for consumed
    /// capabilities: concurrent callers race on `O_EXCL`, so exactly one
    /// can publish the marker. Existing files and symlinks are refused.
    ///
    /// # Errors
    /// Returns [`io::ErrorKind::AlreadyExists`] when the name was already
    /// claimed, or another I/O error when the contained file cannot be
    /// created, written, or synchronized safely.
    pub fn write_once(&self, name: &str, body: &str) -> io::Result<()> {
        self.write_once_bytes(name, body.as_bytes())
    }

    /// [`OwnedDir::write_once`] with any bytes, kept exactly as given: bytes that are not UTF-8
    /// (a line cut inside a character) are written as they are.
    ///
    /// # Errors
    /// As [`OwnedDir::write_once`].
    pub fn write_once_bytes(&self, name: &str, body: &[u8]) -> io::Result<()> {
        let mut file = self.open_file(
            name,
            OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_WRONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        )?;
        file.write_all(body)?;
        file.sync_all()?;
        self.fd.sync_all()
    }

    /// List child names relative to the held directory.
    ///
    /// # Errors
    /// Returns an error when the held directory cannot be read.
    pub fn names(&self) -> io::Result<Vec<String>> {
        self.names_up_to(usize::MAX)
    }

    /// List at most `max` child names relative to the held directory, in the order the directory
    /// yields them, and stop reading there: a caller that refuses a directory past a bound asks
    /// for one name more than the bound, so a directory of any size costs it that many names.
    ///
    /// # Errors
    /// Returns an error when the held directory cannot be read, or a name it reads is not UTF-8.
    pub fn names_up_to(&self, max: usize) -> io::Result<Vec<String>> {
        let mut dir = Dir::openat(
            &self.fd,
            ".",
            OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
            Mode::empty(),
        )
        .map_err(io_error)?;
        let mut names = Vec::new();
        for entry in dir.iter() {
            if names.len() >= max {
                break;
            }
            let entry = entry.map_err(io_error)?;
            let name = entry.file_name().to_str().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "owned directory: name is not UTF-8",
                )
            })?;
            if name != "." && name != ".." {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }

    /// List real child directories without following child symlinks.
    ///
    /// # Errors
    /// The held directory cannot be read or contains a non-UTF-8 name.
    pub fn directory_names(&self) -> io::Result<Vec<String>> {
        let mut directories = Vec::new();
        for name in self.names()? {
            match open_dir(&self.fd, OsStr::new(&name)) {
                Ok(_) => directories.push(name),
                Err(error)
                    if matches!(
                        error.raw_os_error(),
                        Some(code)
                            if code == nix::errno::Errno::ENOTDIR as i32
                                || code == nix::errno::Errno::ELOOP as i32
                    ) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(directories)
    }

    /// Test whether a regular child file exists, refusing other node kinds.
    ///
    /// # Errors
    /// Returns an error for an invalid name or unsafe child node.
    pub fn exists(&self, name: &str) -> io::Result<bool> {
        self.read_optional(name).map(|value| value.is_some())
    }

    /// Create and sync a descriptor-relative hard link.
    ///
    /// # Errors
    /// Returns an error for invalid names or when the link cannot be created or synchronized.
    pub fn hard_link(&self, from: &str, to: &str) -> io::Result<()> {
        validate_component(from)?;
        validate_component(to)?;
        linkat(&self.fd, from, &self.fd, to, AtFlags::empty()).map_err(io_error)?;
        self.fd.sync_all()
    }

    /// Remove a non-directory child and sync the held directory.
    ///
    /// # Errors
    /// Returns an error for an invalid name or when removal or synchronization fails.
    pub fn remove(&self, name: &str) -> io::Result<()> {
        validate_component(name)?;
        match unlinkat(&self.fd, name, UnlinkatFlags::NoRemoveDir) {
            Ok(()) => self.fd.sync_all(),
            Err(nix::errno::Errno::ENOENT) => Ok(()),
            Err(error) => Err(io_error(error)),
        }
    }

    fn open_file(&self, name: &str, flags: OFlag) -> io::Result<File> {
        validate_component(name)?;
        // Reject special files after descriptor validation without blocking
        // first on a FIFO. O_NONBLOCK does not change regular-file I/O.
        let fd = openat(&self.fd, name, flags | OFlag::O_NONBLOCK, FILE_MODE).map_err(io_error)?;
        let file = File::from(fd);
        if !file.metadata()?.file_type().is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} is not a regular file",
                    self.display.join(name).display()
                ),
            ));
        }
        Ok(file)
    }
}

fn normalize_named_path(path: &Path) -> io::Result<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::ParentDir | Component::Normal(_) => {
                normalized.push(component.as_os_str());
            }
            Component::CurDir => {}
            Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "owned directory: path is not contained",
                ));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        normalized.push(".");
    }
    Ok(normalized)
}

fn open_or_create_dir(parent: &File, name: &str) -> io::Result<File> {
    match mkdirat(parent, name, DIR_MODE) {
        Ok(()) | Err(nix::errno::Errno::EEXIST) => {}
        Err(error) => return Err(io_error(error)),
    }
    open_dir(parent, OsStr::new(name))
}

/// The walk's refusal of a component that is a symbolic link, named with the path it resolves to:
/// the bare `ENOTDIR`/`ELOOP` read « Not a directory » and pointed nowhere (NIK-249: a HOME
/// reached through a link stopped the Session). Any other refusal is returned as it was.
fn link_named(parent: &File, name: &OsStr, walked: &Path, error: io::Error) -> io::Error {
    let is_link = fstatat(parent, name, AtFlags::AT_SYMLINK_NOFOLLOW)
        .is_ok_and(|stat| stat.st_mode & SFlag::S_IFMT.bits() == SFlag::S_IFLNK.bits());
    if !is_link {
        return error;
    }
    let resolved = std::fs::canonicalize(walked).map_or_else(
        |_| "unresolved".to_owned(),
        |real| real.display().to_string(),
    );
    io::Error::new(
        error.kind(),
        format!(
            "`{}` is a symbolic link: this directory is opened through real directories only · use its resolved path `{resolved}`",
            walked.display()
        ),
    )
}

pub(crate) fn open_dir(parent: &impl AsFd, name: &OsStr) -> io::Result<File> {
    folder(parent, name, OFlag::O_RDONLY)
}

/// Open a folder on the way to another one: for reading as [`open_dir`] does, and when that is
/// refused, for search alone ([`TO_CROSS`]). Both opens refuse a link, and the refusal reported
/// is the first one.
pub(crate) fn cross_dir(parent: &impl AsFd, name: &OsStr) -> io::Result<File> {
    match open_dir(parent, name) {
        Err(refused) if refused.kind() == io::ErrorKind::PermissionDenied => {
            folder(parent, name, TO_CROSS).map_err(|_| refused)
        }
        opened => opened,
    }
}

/// The next folder of a walk: the `last` one is held for reading, the others are crossed.
fn enter(parent: &impl AsFd, name: &OsStr, last: bool) -> io::Result<File> {
    if last {
        open_dir(parent, name)
    } else {
        cross_dir(parent, name)
    }
}

fn folder(parent: &impl AsFd, name: &OsStr, access: OFlag) -> io::Result<File> {
    openat(
        parent,
        name,
        access | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map(File::from)
    .map_err(io_error)
}

/// Why [`OwnedDir::read_contained`] handed over no bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContainedRead {
    /// A component of the path is a symbolic link.
    Linked,
    /// The file is missing or unreadable.
    Missing,
    /// The path names another kind of node than a regular file.
    NotRegular,
}

/// Whether `meta` belongs to the effective user with no group or other permission bit.
#[allow(
    clippy::verbose_bit_mask,
    reason = "a permission mask reads as the bits it names"
)]
fn private(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    meta.uid() == nix::unistd::geteuid().as_raw() && meta.mode() & 0o077 == 0
}

/// A reader of the contained regular files under the folder `base` (an empty `base` is the
/// working folder): the folder resolves once to its real path, then each read is
/// [`OwnedDir::read_contained`] under `limit`. A folder that does not open reads nothing.
pub fn contained_reader(
    base: &Path,
    limit: u64,
) -> impl FnMut(&str) -> Result<Vec<u8>, ContainedRead> + use<> {
    let base = if base.as_os_str().is_empty() {
        Path::new(".")
    } else {
        base
    };
    let root = std::fs::canonicalize(base).and_then(|real| OwnedDir::open(&real));
    move |relative: &str| match &root {
        Ok(dir) => dir.read_contained(Path::new(relative), limit),
        Err(_) => Err(ContainedRead::Missing),
    }
}

pub(crate) fn open_regular_file(parent: &File, name: &OsStr) -> io::Result<File> {
    let fd = openat(
        parent,
        name,
        OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK,
        FILE_MODE,
    )
    .map_err(io_error)?;
    let file = File::from(fd);
    if file.metadata()?.file_type().is_file() {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "owned directory: child is not a regular file",
        ))
    }
}

fn validate_component(value: &str) -> io::Result<()> {
    let mut components = Path::new(value).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(name)), None) if name != OsStr::new(".") => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "owned directory: path component is not contained",
        )),
    }
}

/// Open the file `path` names, without holding a root first: the parent the
/// caller selected is resolved once (links above the final name are the
/// caller's own), then held, and the final name is opened as a regular file,
/// never through a link, without waiting for a FIFO peer; nothing is created.
/// `None` when the parent or the file is absent; any other failure is
/// returned, never an absence.
///
/// It is not for a root joined to an untrusted, multi-component relative
/// path: every directory of that path would be resolved, links included.
/// Open such descendants with [`OwnedDir::open_relative`] below a held root.
///
/// # Errors
/// The path names no file, the parent cannot be resolved or held, or the
/// final name is a link, a special file or cannot be opened.
pub fn open_owned(path: &Path) -> io::Result<Option<File>> {
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "owned file: the path names no file",
        )
    })?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let resolved = match std::fs::canonicalize(parent.unwrap_or(Path::new("."))) {
        Ok(resolved) => resolved,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    match OwnedDir::open(&resolved).and_then(|dir| dir.open_relative(Path::new(name))) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        opened => opened.map(Some),
    }
}

/// [`open_owned`], then at most `cap` bytes of UTF-8 from that one
/// descriptor (`cap + 1` probed): a file holding more is refused, never cut.
///
/// # Errors
/// [`open_owned`]'s errors, a failed read, more than `cap` bytes, or bytes
/// that are not UTF-8.
pub fn read_owned(path: &Path, cap: u64) -> io::Result<Option<String>> {
    let Some(mut file) = open_owned(path)? else {
        return Ok(None);
    };
    let capped = crate::read_capped(&mut file, cap)?;
    let invalid = |why| io::Error::new(io::ErrorKind::InvalidData, why);
    if capped.over {
        return Err(invalid("over its byte cap"));
    }
    String::from_utf8(capped.bytes.to_vec())
        .map(Some)
        .map_err(|_| invalid("not UTF-8"))
}

fn io_error(error: nix::errno::Errno) -> io::Error {
    io::Error::from_raw_os_error(error as i32)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// The name of a file written once and linked in names it whole: a second write finds it
    /// and keeps the first bytes, no spare is left, and the file is the owner's alone.
    #[test]
    fn a_linked_file_is_whole_and_kept_first() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().expect("root");
        let dir = OwnedDir::open(root.path()).expect("dir");
        dir.write_once_linked("key", b"first\n").expect("first");
        let again = dir.write_once_linked("key", b"second\n").expect_err("kept");
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(root.path().join("key")).unwrap(), b"first\n");
        let mut names = dir.names().unwrap();
        names.sort();
        assert_eq!(names, ["key"], "no spare is left behind");
        let mode = std::fs::metadata(root.path().join("key"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    /// A private read judges the file it reads: a shared file, a file over its cap and a link
    /// are refused, an absent file is none.
    #[test]
    fn a_private_read_judges_the_file_it_reads() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().expect("root");
        let dir = OwnedDir::open(root.path()).expect("dir");
        assert_eq!(dir.read_private_capped("absent", 8).unwrap(), None);
        dir.write_once_linked("mine", b"secret").unwrap();
        assert_eq!(
            dir.read_private_capped("mine", 8).unwrap().as_deref(),
            Some("secret")
        );
        let over = dir
            .read_private_capped("mine", 5)
            .expect_err("over its cap");
        assert_eq!(over.kind(), io::ErrorKind::InvalidData);
        let shared = root.path().join("shared");
        std::fs::write(&shared, b"x").unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o644)).unwrap();
        let refused = dir.read_private_capped("shared", 8).expect_err("shared");
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        std::os::unix::fs::symlink(root.path().join("mine"), root.path().join("link")).unwrap();
        assert!(
            dir.read_private_capped("link", 8).is_err(),
            "a link is never read, nor none"
        );
    }

    /// A directory reached through a symbolic link is still refused, and the refusal names the
    /// link and the path it resolves to, never a bare « Not a directory » (NIK-249).
    #[test]
    fn a_link_on_the_way_is_refused_by_name_with_its_resolved_path() {
        let root = tempfile::tempdir().expect("root");
        let real = root.path().join("real");
        std::fs::create_dir_all(real.join("home")).expect("real home");
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("link");
        let refused = OwnedDir::open(&link.join("home")).expect_err("a link on the way");
        let said = refused.to_string();
        assert!(
            said.contains(&format!("`{}` is a symbolic link", link.display())),
            "{said}"
        );
        let resolved = std::fs::canonicalize(&link).expect("resolves");
        assert!(
            said.contains(&format!("`{}`", resolved.display())),
            "{said}"
        );
        assert!(
            OwnedDir::open(&resolved.join("home")).is_ok(),
            "the resolved path opens"
        );
    }

    /// `hidden/project/seen`, and `hidden/link` to that project.
    fn below_a_hidden_folder(root: &Path) -> PathBuf {
        let hidden = root.join("hidden");
        std::fs::create_dir_all(hidden.join("project")).expect("project");
        std::fs::write(hidden.join("project/seen"), "seen").expect("file");
        std::os::unix::fs::symlink("project", hidden.join("link")).expect("link");
        hidden
    }

    /// What a process that may not list `hidden` opens below it: the project by its path, and a
    /// file from above; a link stays refused by name, and `hidden` itself stays unread.
    fn assert_crossed(root: &Path) {
        let hidden = root.join("hidden");
        let project = OwnedDir::open(&hidden.join("project")).expect("the project opens");
        assert_eq!(project.names().expect("listed"), ["seen"]);
        let above = OwnedDir::open(root).expect("the folder above opens");
        for held in [
            project.open_relative(Path::new("seen")),
            above.open_relative(Path::new("hidden/project/seen")),
        ] {
            let mut text = String::new();
            held.expect("opened")
                .read_to_string(&mut text)
                .expect("read");
            assert_eq!(text, "seen");
        }
        let linked = OwnedDir::open(&hidden.join("link")).expect_err("a link");
        assert!(
            linked.to_string().contains("is a symbolic link"),
            "{linked}"
        );
        assert!(above.open_relative(Path::new("hidden/link/seen")).is_err());
        assert_eq!(
            above.read_contained(Path::new("hidden/link/seen"), 8),
            Err(ContainedRead::Linked)
        );
        let refused = OwnedDir::open(&hidden).expect_err("read for itself");
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
    }

    /// A folder above the project that this process may enter and not list does not stop the
    /// project from opening. The superuser lists every folder: nothing is hidden from it.
    #[test]
    fn a_project_opens_below_a_folder_that_cannot_be_listed() {
        use std::os::unix::fs::PermissionsExt as _;
        if nix::unistd::geteuid().is_root() {
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let hidden = below_a_hidden_folder(root.path());
        let mode = |bits| std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(bits));
        mode(0o311).expect("hidden");
        let judged = std::panic::catch_unwind(|| assert_crossed(root.path()));
        mode(0o755).expect("restored");
        judged.expect("crossed");
    }

    /// The same under the sandbox a host runs commands in, which hides the folder from this very
    /// test, started again inside it.
    #[cfg(target_os = "macos")]
    #[test]
    #[allow(
        clippy::disallowed_types,
        clippy::disallowed_methods,
        reason = "the test starts itself again inside the sandbox"
    )]
    fn a_project_opens_below_a_folder_a_host_sandbox_hides() {
        const INSIDE: &str = "NIKA_FS_TEST_HIDDEN_ROOT";
        if let Some(root) = std::env::var_os(INSIDE) {
            assert_crossed(Path::new(&root));
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let real = std::fs::canonicalize(root.path()).expect("real");
        let hidden = below_a_hidden_folder(&real);
        let inside = std::process::Command::new("/usr/bin/sandbox-exec")
            .arg("-p")
            .arg(format!(
                "(version 1)(allow default)(deny file-read-data (literal \"{}\"))",
                hidden.display()
            ))
            .arg(std::env::current_exe().expect("this test"))
            .args([
                "--exact",
                "owned_dir::tests::a_project_opens_below_a_folder_a_host_sandbox_hides",
            ])
            .env(INSIDE, &real)
            .output()
            .expect("sandbox-exec starts");
        let said = String::from_utf8_lossy(&inside.stdout);
        assert!(
            inside.status.success() && said.contains("1 passed"),
            "{said}"
        );
    }

    /// A file opened by its path: a link above it is the caller's own, an
    /// absent parent or file is `None`, the final name is never followed, a
    /// special file never waited on, a read never cut.
    #[test]
    fn a_named_file_is_opened_below_its_resolved_parent_and_never_through_a_final_link() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir(root.path().join("real")).expect("real");
        let link = root.path().join("link");
        std::os::unix::fs::symlink(root.path().join("real"), &link).expect("ancestor link");
        std::fs::write(link.join("key.pub"), "box").expect("file");
        assert_eq!(
            read_owned(&link.join("key.pub"), 3)
                .expect("read")
                .as_deref(),
            Some("box")
        );
        assert!(
            read_owned(&link.join("gone/key.pub"), 3)
                .expect("absent parent")
                .is_none()
        );
        assert!(
            open_owned(&link.join("gone.pub"))
                .expect("absent file")
                .is_none()
        );
        std::os::unix::fs::symlink(link.join("key.pub"), link.join("alias.pub"))
            .expect("final link");
        assert!(
            open_owned(&link.join("alias.pub")).is_err(),
            "a final link is refused, not absent"
        );
        nix::unistd::mkfifo(&link.join("pipe"), Mode::from_bits_truncate(0o600)).expect("fifo");
        assert!(
            open_owned(&link.join("pipe")).is_err(),
            "a special file, never waited on"
        );
        assert!(
            read_owned(&link.join("key.pub"), 2).is_err(),
            "over its cap"
        );
        std::fs::write(link.join("bytes.bin"), [0xff, 0xfe]).expect("bytes");
        assert!(read_owned(&link.join("bytes.bin"), 8).is_err(), "not UTF-8");
        assert!(open_owned(Path::new("/")).is_err(), "no file named");
    }

    #[test]
    fn concurrent_appenders_keep_each_line_and_terminator_together() {
        let root = tempfile::tempdir().expect("root");
        let dir = OwnedDir::open(root.path()).expect("directory");
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for worker in 0..4 {
                let dir = &dir;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for row in 0..32 {
                        let line = format!("{worker}:{row}:{}", "x".repeat(2048));
                        dir.append_line("rows.ndjson", &line).expect("whole row");
                    }
                });
            }
        });
        let text = dir.read("rows.ndjson").expect("all rows");
        let actual: std::collections::BTreeSet<_> = text.lines().map(str::to_owned).collect();
        let expected: std::collections::BTreeSet<_> = (0..4)
            .flat_map(|worker| {
                (0..32).map(move |row| format!("{worker}:{row}:{}", "x".repeat(2048)))
            })
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(text.lines().count(), 128);
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn owned_directory_operations_round_trip() {
        use nix::fcntl::{FcntlArg, FdFlag, fcntl};

        let root = tempfile::tempdir().expect("root");
        let dir = OwnedDir::create(root.path(), &["arm", "daily"]).expect("owned");
        let clone = dir.try_clone().expect("clone");

        assert_eq!(dir.read_optional("history.ndjson").expect("missing"), None);
        assert!(!dir.exists("history.ndjson").expect("missing existence"));

        dir.append_line("history.ndjson", "claim").expect("claim");
        clone
            .append_line("history.ndjson", "receipt")
            .expect("receipt");
        assert_eq!(
            dir.read("history.ndjson").expect("history"),
            "claim\nreceipt\n"
        );
        assert!(dir.exists("history.ndjson").expect("history existence"));

        dir.write_atomic("last.json", "first")
            .expect("first projection");
        dir.write_atomic("last.json", "first")
            .expect("stable projection");
        dir.write_atomic("last.json", "second")
            .expect("next projection");
        assert_eq!(dir.read("last.json").expect("projection"), "second");

        dir.hard_link("history.ndjson", "archive.ndjson")
            .expect("archive link");
        assert_eq!(
            dir.read("archive.ndjson").expect("archive"),
            "claim\nreceipt\n"
        );
        let mut names = dir.names().expect("names");
        names.sort();
        assert_eq!(names, ["archive.ndjson", "history.ndjson", "last.json"]);
        assert!(dir.names_up_to(0).expect("none").is_empty());
        let first_two = dir.names_up_to(2).expect("two");
        assert_eq!(first_two.len(), 2, "reading stops at the bound");
        assert!(first_two.iter().all(|name| names.contains(name)));
        let mut every = dir.names_up_to(5).expect("every");
        every.sort();
        assert_eq!(every, names, "a bound above the count lists every name");

        dir.remove("archive.ndjson").expect("remove archive");
        dir.remove("archive.ndjson").expect("idempotent remove");
        assert!(!dir.exists("archive.ndjson").expect("archive existence"));

        let lock = dir.open_lock("ledger.lock").expect("lock");
        assert!(lock.metadata().expect("lock metadata").is_file());
        let descriptor_flags = FdFlag::from_bits_truncate(
            fcntl(&lock, FcntlArg::F_GETFD).expect("lock descriptor flags"),
        );
        assert!(descriptor_flags.contains(FdFlag::FD_CLOEXEC));
        let status_flags =
            OFlag::from_bits_truncate(fcntl(&lock, FcntlArg::F_GETFL).expect("lock status flags"));
        assert!(status_flags.contains(OFlag::O_NONBLOCK));
        assert!(dir.exists("ledger.lock").expect("lock existence"));

        std::fs::create_dir(root.path().join("arm/daily/nested")).expect("nested child");
        assert!(dir.read("nested").is_err());
    }

    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "the synchronous O_EXCL race needs two OS threads at one deterministic barrier"
    )]
    fn write_once_is_an_atomic_single_winner() {
        use std::sync::{Arc, Barrier};

        let root = tempfile::tempdir().expect("tempdir");
        let owned = Arc::new(OwnedDir::open(root.path()).expect("owned"));
        let barrier = Arc::new(Barrier::new(3));
        let mut threads = Vec::new();
        for body in ["first", "second"] {
            let owned = Arc::clone(&owned);
            let barrier = Arc::clone(&barrier);
            threads.push(std::thread::spawn(move || {
                barrier.wait();
                owned.write_once("claim", body)
            }));
        }
        barrier.wait();
        let results: Vec<_> = threads
            .into_iter()
            .map(|thread| thread.join().expect("thread"))
            .collect();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| {
                    result
                        .as_ref()
                        .is_err_and(|error| error.kind() == io::ErrorKind::AlreadyExists)
                })
                .count(),
            1
        );
        assert!(matches!(
            owned.read("claim").as_deref(),
            Ok("first" | "second")
        ));
    }

    #[test]
    fn components_and_child_names_stay_contained() {
        let root = tempfile::tempdir().expect("root");
        for component in ["", ".", "..", "../escape", "nested/escape"] {
            assert!(OwnedDir::create(root.path(), &[component]).is_err());
        }
        let dir = OwnedDir::create(root.path(), &["held"]).expect("owned");
        assert!(dir.write_atomic("../escape", "no").is_err());
        assert!(!root.path().join("escape").exists());

        std::fs::write(root.path().join("not-a-directory"), "file").expect("regular file");
        assert!(OwnedDir::create(root.path(), &["not-a-directory"]).is_err());

        std::fs::create_dir(root.path().join("sibling")).expect("sibling");
        let parent_relative = root.path().join("sibling/../held");
        assert!(OwnedDir::open(&parent_relative).is_ok());

        #[cfg(target_os = "macos")]
        for alias_after_parent in ["/Users/../tmp", "/../etc"] {
            assert!(OwnedDir::open(Path::new(alias_after_parent)).is_ok());
        }
    }

    #[cfg(unix)]
    #[test]
    fn file_and_directory_symlinks_fail_closed() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().expect("root");
        let outside = root.path().join("outside");
        std::fs::create_dir(&outside).expect("outside");
        std::fs::create_dir(outside.join("project")).expect("outside project");
        symlink(&outside, root.path().join("redirect")).expect("directory symlink");
        assert!(OwnedDir::create(root.path(), &["redirect"]).is_err());
        assert!(OwnedDir::open(&root.path().join("redirect/project/.")).is_err());

        let dir = OwnedDir::create(root.path(), &["held"]).expect("owned");
        let target = root.path().join("outside.txt");
        std::fs::write(&target, "sentinel").expect("target");
        symlink(&target, root.path().join("held/history.ndjson")).expect("file symlink");
        assert!(dir.append_line("history.ndjson", "escaped").is_err());
        assert!(dir.read_optional("history.ndjson").is_err());

        symlink(&target, root.path().join("held/ledger.lock")).expect("lock symlink");
        assert!(dir.open_lock("ledger.lock").is_err());
        assert_eq!(std::fs::read_to_string(target).expect("target"), "sentinel");

        symlink(root.path(), root.path().join("root-link")).expect("root symlink");
        assert!(OwnedDir::open(&root.path().join("root-link")).is_err());
        assert!(OwnedDir::open(&root.path().join("root-link/.")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn contained_file_open_and_directory_listing_refuse_redirects() {
        use std::io::Read as _;
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().expect("root");
        let project = OwnedDir::open(root.path()).expect("project");
        std::fs::create_dir_all(root.path().join("workflows/nested")).expect("directories");
        std::fs::write(root.path().join("workflows/nested/a.nika"), "nika: a\n").expect("workflow");
        std::fs::write(root.path().join("plain"), "file").expect("plain file");
        symlink(root.path().join("workflows"), root.path().join("redirect"))
            .expect("child symlink");

        let mut source = project
            .open_relative(Path::new("workflows/nested/a.nika"))
            .expect("contained workflow");
        let mut text = String::new();
        source.read_to_string(&mut text).expect("read workflow");
        assert_eq!(text, "nika: a\n");
        assert!(
            project
                .open_relative(Path::new("redirect/nested/a.nika"))
                .is_err()
        );
        assert_eq!(
            project.directory_names().expect("directories"),
            ["workflows"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn visible_path_replacement_cannot_redirect_a_held_descriptor() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().expect("root");
        let dir = OwnedDir::create(root.path(), &["held"]).expect("owned");
        dir.append_line("history.ndjson", "claim").expect("claim");
        std::fs::rename(root.path().join("held"), root.path().join("original")).expect("rename");
        let outside = root.path().join("outside");
        std::fs::create_dir(&outside).expect("outside");
        symlink(&outside, root.path().join("held")).expect("replacement");
        dir.append_line("history.ndjson", "receipt")
            .expect("receipt");
        assert_eq!(
            std::fs::read_to_string(root.path().join("original/history.ndjson")).expect("history"),
            "claim\nreceipt\n"
        );
        assert!(!outside.join("history.ndjson").exists());
    }

    /// A held lock is exclusive between two holders past the grace; a release lets the next one
    /// take it.
    #[test]
    fn a_held_lock_refuses_a_second_holder_until_it_is_released() {
        let root = tempfile::tempdir().expect("root");
        let dir = OwnedDir::create(root.path(), &["held"]).expect("owned");
        let grace = std::time::Duration::from_millis(50);
        let first = dir.hold_lock("x.lock", grace).expect("first holder");
        let refused = dir.hold_lock("x.lock", grace).expect_err("held elsewhere");
        assert_eq!(refused.kind(), io::ErrorKind::Other, "{refused}");
        drop(first);
        dir.hold_lock("x.lock", grace).expect("released");
    }

    /// A capped text read below a held directory: absent is `None` (directory or file), the cap
    /// refuses a larger file with the caller's words, never cuts it, and a link is never followed.
    #[test]
    fn a_capped_read_below_is_none_when_absent_and_refuses_beyond_its_cap() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().expect("root");
        let dir = OwnedDir::create(root.path(), &["held"]).expect("owned");
        assert_eq!(
            dir.read_capped_below(&["sub"], "f", 4, "big")
                .expect("no dir"),
            None
        );
        std::fs::create_dir(root.path().join("held/sub")).expect("sub");
        assert_eq!(
            dir.read_capped_below(&["sub"], "f", 4, "big")
                .expect("no file"),
            None
        );
        std::fs::write(root.path().join("held/sub/f"), "abcd").expect("four");
        assert_eq!(
            dir.read_capped_below(&["sub"], "f", 4, "big")
                .expect("at the cap")
                .as_deref(),
            Some("abcd")
        );
        std::fs::write(root.path().join("held/sub/f"), "abcde").expect("five");
        let over = dir
            .read_capped_below(&["sub"], "f", 4, "big")
            .expect_err("over");
        assert_eq!(over.to_string(), "big");
        assert_eq!(
            std::fs::read_to_string(root.path().join("held/sub/f")).expect("kept"),
            "abcde"
        );
        symlink(
            root.path().join("held/sub/f"),
            root.path().join("held/link"),
        )
        .expect("link");
        assert!(
            dir.read_capped_below(&[], "link", 9, "big").is_err(),
            "a link is refused"
        );
    }

    /// A line appended at the durable end cuts what a write that did not complete left after
    /// it, so those bytes never join the line; a file shorter than its durable end is refused
    /// unwritten.
    #[test]
    fn a_line_appended_at_the_durable_end_cuts_an_unfinished_write() {
        use std::io::Write as _;

        let root = tempfile::tempdir().expect("tempdir");
        let dir = OwnedDir::open(root.path()).expect("owned");
        let path = root.path().join("log.jsonl");
        let first = dir.append_line_at("log.jsonl", "{}", 0).expect("first");
        assert_eq!(first, 3);
        let mut torn = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open");
        torn.write_all(b"{\"cut\":\"caf\xC3").expect("partial");
        let second = dir
            .append_line_at("log.jsonl", "[]", first)
            .expect("second");
        assert_eq!(second, 6);
        assert_eq!(std::fs::read(&path).expect("read"), b"{}\n[]\n");
        let short = dir.append_line_at("log.jsonl", "{}", 99);
        assert!(short.is_err_and(|error| error.kind() == io::ErrorKind::InvalidData));
        assert_eq!(std::fs::read(&path).expect("read"), b"{}\n[]\n");
    }

    /// Bytes written once are kept exactly, a cut UTF-8 sequence included, and never twice.
    #[test]
    fn bytes_written_once_are_kept_exactly() {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = OwnedDir::open(root.path()).expect("owned");
        let cut: &[u8] = b"{\"text\":\"caf\xC3";
        dir.write_once_bytes("torn-1", cut).expect("written");
        let kept = std::fs::read(root.path().join("torn-1")).expect("read");
        assert_eq!(kept, cut);
        let again = dir.write_once_bytes("torn-1", b"other");
        assert!(again.is_err_and(|error| error.kind() == io::ErrorKind::AlreadyExists));
    }

    /// A contained read refuses a link at any component and another node than a file, and
    /// stops at its limit.
    #[test]
    fn a_contained_read_refuses_links_and_stops_at_its_limit() {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(root.path().join("prompts")).expect("dir");
        std::fs::write(root.path().join("prompts/brief.md"), b"0123456789").expect("file");
        let target = root.path().join("prompts/brief.md");
        std::os::unix::fs::symlink(&target, root.path().join("prompts/link.md")).expect("link");
        std::os::unix::fs::symlink(root.path().join("prompts"), root.path().join("linked"))
            .expect("directory link");
        let dir = OwnedDir::open(root.path()).expect("owned");
        let read = |path: &str, limit| dir.read_contained(Path::new(path), limit);
        assert_eq!(read("prompts/brief.md", 4), Ok(b"0123".to_vec()));
        assert_eq!(read("prompts/brief.md", 64), Ok(b"0123456789".to_vec()));
        assert_eq!(read("prompts/link.md", 64), Err(ContainedRead::Linked));
        assert_eq!(read("linked/brief.md", 64), Err(ContainedRead::Linked));
        assert_eq!(read("prompts/none.md", 64), Err(ContainedRead::Missing));
        assert_eq!(read("prompts/brief.md/x", 64), Err(ContainedRead::Missing));
        assert_eq!(read("prompts", 64), Err(ContainedRead::NotRegular));
    }

    /// A contained reader resolves its folder once: a project reached through a link reads, a
    /// link inside it is refused, and a folder that does not open reads nothing.
    #[test]
    fn a_contained_reader_resolves_its_folder_once() {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(root.path().join("real/prompts")).expect("dirs");
        std::fs::write(root.path().join("real/prompts/brief.md"), b"hi").expect("file");
        let target = root.path().join("real/prompts/brief.md");
        std::os::unix::fs::symlink(&target, root.path().join("real/prompts/link.md"))
            .expect("link");
        std::os::unix::fs::symlink(root.path().join("real"), root.path().join("project"))
            .expect("folder link");
        let mut read = contained_reader(&root.path().join("project"), 64);
        assert_eq!(read("prompts/brief.md"), Ok(b"hi".to_vec()));
        assert_eq!(read("prompts/link.md"), Err(ContainedRead::Linked));
        let mut nowhere = contained_reader(&root.path().join("missing"), 64);
        assert_eq!(nowhere("prompts/brief.md"), Err(ContainedRead::Missing));
    }
}
