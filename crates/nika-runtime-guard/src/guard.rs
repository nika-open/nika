// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The project and MCP files a run starts with stay as they were until it ends.
//!
//! A root run reads, at its start, the project file (`nika.yaml`) in every folder up from each of
//! its roots, the two MCP state files (`.nika/mcp_servers.json` and `.nika/mcp_pins.json`) at each
//! root and beside each project file found, and the project file and the MCP state files at the
//! top of each folder a `permits.fs.write` grant binds. It reads them again at its terminal, once
//! its MCP sessions have ended: a file created, removed, rewritten, replaced or given another hard
//! link in between, or one read at the start that can no longer be read, fails the run
//! (`NIKA-1713`). A name whose content could be read neither time (a link that names nothing)
//! changes only when its own node does: another node, kind, size or status change time. A seal
//! hashes up to 16 MiB of a file. Within that, a new modification time alone is no change, and
//! neither is the same bytes saved again under the name. A larger file is also judged by its size
//! and by when its status last changed (a write, a new modification time, new permissions).

use std::collections::BTreeSet;
use std::fs::{File, FileType, Metadata};
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};

use nika_schema::raw::RawWorkflow;
use nika_vocab::project::{FILE_NAME, MCP_STATE_FILES, PROJECT_FILE_BOUND};

use crate::guard_ledger::{SealKind, SealRecord};

/// How many bytes of a guarded file a seal hashes.
const READ_BOUND: u64 = 16 * PROJECT_FILE_BOUND;

/// `O_NONBLOCK`, which `std` does not name, for exactly the targets whose value is written here
/// (as `nika_vocab::project::read_project_file` opens a project file): Linux and Android on `x86`,
/// `x86_64`, `arm`, `aarch64` and `riscv64` (`0o4000`), and macOS, iOS, FreeBSD, OpenBSD and
/// NetBSD (`0x0004`). Any other unix target opens without the flag; the type of what it opened is
/// still judged on the handle.
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "arm",
        target_arch = "aarch64",
        target_arch = "riscv64"
    )
))]
const OPEN_NONBLOCK: Option<i32> = Some(0o4000);
/// See the Linux value above.
#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
))]
const OPEN_NONBLOCK: Option<i32> = Some(0x0004);
/// See the Linux value above: no flag on a target this list does not name.
#[cfg(all(
    unix,
    not(any(
        all(
            any(target_os = "linux", target_os = "android"),
            any(
                target_arch = "x86",
                target_arch = "x86_64",
                target_arch = "arm",
                target_arch = "aarch64",
                target_arch = "riscv64"
            )
        ),
        any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd"
        )
    ))
))]
const OPEN_NONBLOCK: Option<i32> = None;

/// The files a root run guards, by path, each spelling once.
#[derive(Debug, Clone, Default)]
pub struct GuardedFiles {
    files: Vec<PathBuf>,
}

impl GuardedFiles {
    /// The project file in every folder up from each of `roots`, each root walked as written
    /// (made absolute) and at its canonical place, as the withheld stores walk them
    /// ([`crate::connections::WithheldStores::around`]); the two MCP state files at each root and
    /// beside each project file found on the way.
    #[must_use]
    pub fn around(roots: &[&Path]) -> Self {
        let mut guarded = Self::default();
        for root in roots {
            for start in spellings(root) {
                guarded.add(MCP_STATE_FILES.iter().map(|state| start.join(state)));
                for dir in start.ancestors() {
                    let project = dir.join(FILE_NAME);
                    if exists(&project) {
                        guarded.add(MCP_STATE_FILES.iter().map(|state| dir.join(state)));
                    }
                    guarded.add([project]);
                }
            }
        }
        guarded
    }

    /// These files and `extra`, each kept once.
    #[must_use]
    pub fn with_files(mut self, extra: impl IntoIterator<Item = PathBuf>) -> Self {
        self.add(extra);
        self
    }

    /// Keep each of `files` not kept yet, in order.
    fn add(&mut self, files: impl IntoIterator<Item = PathBuf>) {
        for file in files {
            if !self.files.contains(&file) {
                self.files.push(file);
            }
        }
    }

    /// Every file as it is now, for a run rooted at `root`: what [`SealedFiles::breaches`]
    /// compares against.
    #[must_use]
    pub fn seal(&self, root: &Path) -> SealedFiles {
        let files = (self.files.iter())
            .map(|path| (path.clone(), FileSeal::of(path)))
            .collect();
        SealedFiles {
            files,
            root: spellings(root),
        }
    }
}

/// The project file and the MCP state files at the top of each folder a `permits.fs.write` grant
/// of `wf` binds, for an `exec:` task or a builtin alike: the literal prefix of each grant as the
/// exec jail reads it (`~/` expanded against `home`, a relative grant under `root`, so a bare
/// `**` binds `root`), as written and at its canonical place.
#[must_use]
pub fn write_mounts(wf: &RawWorkflow, root: &Path, home: Option<&str>) -> Vec<PathBuf> {
    let Some(permits) = wf.permits.as_ref().map(|p| &p.value) else {
        return Vec::new();
    };
    let Some(fs) = permits.fs.as_ref() else {
        return Vec::new();
    };
    // Each grant as the jail lists it (`exec_sandbox_spec`), whether or not the jail admits its
    // identity: a grant it refuses spawns nothing, and is guarded all the same.
    let grants =
        (fs.write.iter()).map(|grant| nika_exec_runner::sandbox_spec::jail_glob(root, grant, home));
    let mut files = Vec::new();
    for grant in grants {
        let Some(prefix) = nika_cap::jail_prefix(&grant) else {
            continue;
        };
        for mount in spellings(Path::new(prefix)) {
            files.extend(mount_top(&mount));
        }
    }
    files
}

/// The guarded files at the top of `mount`: its project file and its MCP state files, the state
/// files in it when it is a project's own `.nika` folder, and only itself when it names one.
fn mount_top(mount: &Path) -> Vec<PathBuf> {
    let named = (MCP_STATE_FILES.iter()).any(|state| mount.ends_with(state));
    if named || mount.ends_with(FILE_NAME) {
        return vec![mount.to_path_buf()];
    }
    let mut files = vec![mount.join(FILE_NAME)];
    for state in MCP_STATE_FILES.iter().map(Path::new) {
        files.push(mount.join(state));
        let folder = state
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty());
        let in_folder = folder.filter(|folder| mount.ends_with(folder));
        if let Some(name) = in_folder.and(state.file_name()) {
            files.push(mount.join(name));
        }
    }
    files
}

/// The guarded files as a run found them at its start.
#[derive(Debug, Default)]
pub struct SealedFiles {
    files: Vec<(PathBuf, FileSeal)>,
    /// The run's root, at each spelling: a changed file under it is named from it.
    root: Vec<PathBuf>,
}

impl SealedFiles {
    /// Whether the run guards no file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Every guarded file that is no longer as it was sealed, in seal order, with how it changed;
    /// a node reached by several guarded names (two spellings of one folder) that changed the
    /// same way is named once.
    #[must_use]
    pub fn breaches(&self) -> Vec<Breach> {
        let mut nodes = BTreeSet::new();
        let mut breaches = Vec::new();
        for (path, sealed) in &self.files {
            let now = FileSeal::of(path);
            let Some(change) = sealed.change_to(&now) else {
                continue;
            };
            let node = now.identity().or_else(|| sealed.identity());
            if node.is_some_and(|node| !nodes.insert((node, change))) {
                continue;
            }
            breaches.push(Breach {
                path: path.clone(),
                change,
                now,
            });
        }
        breaches
    }

    /// Each project file (`nika.yaml`) the run sealed, as its start found it: the file, the name a
    /// refusal shows it by (from the run's root when it sits under it) and its record.
    pub(crate) fn project_files(&self) -> Vec<(PathBuf, PathBuf, SealRecord)> {
        (self.files.iter())
            .filter(|(path, _)| is_project_file(path))
            .map(|(path, seal)| (path.clone(), self.shown(path).to_path_buf(), seal.record()))
            .collect()
    }

    /// `None` while every guarded file is as it was sealed; otherwise
    /// [`crate::RuntimeError::GuardedFileChanged`], naming each file that changed (from the run's
    /// root when it sits under it) and how, and `ended_with`, the code of the error the run ended
    /// with before its files were read again, when there is one.
    #[cfg(test)]
    pub(crate) fn refusal(&self, ended_with: Option<&str>) -> Option<crate::RuntimeError> {
        self.refusal_of(&self.breaches(), ended_with)
    }

    /// [`crate::RuntimeError::GuardedFileChanged`] naming each file of `breaches` (what
    /// [`Self::breaches`] found) from the run's root when it sits under it, how it changed, and
    /// `ended_with`; `None` when `breaches` is empty.
    #[must_use]
    pub fn refusal_of(
        &self,
        breaches: &[Breach],
        ended_with: Option<&str>,
    ) -> Option<crate::RuntimeError> {
        if breaches.is_empty() {
            return None;
        }
        let changed: Vec<String> = (breaches.iter())
            .map(|breach| {
                format!(
                    "`{}` {}",
                    self.shown(&breach.path).display(),
                    breach.change.said()
                )
            })
            .collect();
        let ended = ended_with
            .map(|code| format!(" · the run's own error was {code}"))
            .unwrap_or_default();
        Some(crate::RuntimeError::GuardedFileChanged {
            detail: format!(
                "a project file or an MCP state file changed while the run ran: {}{ended} · \
                 review the change, then run again",
                changed.join(" · ")
            ),
        })
    }

    /// `path` from the run's root when it sits under it, as the guard named it otherwise.
    pub(crate) fn shown<'a>(&self, path: &'a Path) -> &'a Path {
        (self.root.iter())
            .find_map(|root| path.strip_prefix(root).ok())
            .filter(|under| !under.as_os_str().is_empty())
            .unwrap_or(path)
    }
}

/// One guarded file that changed while the run ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breach {
    /// The file, as the guard named it.
    pub(crate) path: PathBuf,
    /// How it changed.
    pub(crate) change: FileChange,
    /// What the name holds now.
    now: FileSeal,
}

impl Breach {
    /// When this breach is a project file (`nika.yaml`) that holds content now (created,
    /// rewritten, replaced, or given another name), the file and its record as it is now: what a
    /// refused run holds. A removed file, or one that can no longer be read, holds nothing.
    pub(crate) fn held(&self) -> Option<(PathBuf, SealRecord)> {
        let holds = matches!(
            self.change,
            FileChange::Created | FileChange::Rewritten | FileChange::Replaced | FileChange::Linked
        );
        (holds && is_project_file(&self.path) && matches!(self.now, FileSeal::Present(_)))
            .then(|| (self.path.clone(), self.now.record()))
    }
}

/// Whether `path` names a project file (`nika.yaml`).
fn is_project_file(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == FILE_NAME)
}

/// What `path` holds now, as a record: its kind, its node's size, its number of names, where a
/// link points, and the digest of the content read through it.
pub(crate) fn seal_record(path: &Path) -> SealRecord {
    FileSeal::of(path).record()
}

/// How a guarded file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum FileChange {
    /// Nothing was under the name; something is.
    Created,
    /// Something was under the name; nothing is.
    Removed,
    /// The same file holds other bytes or another size, or, over the bytes a seal hashes, its
    /// status changed.
    Rewritten,
    /// Another kind of node, a link that points elsewhere, or another file that does not hold the
    /// same bytes under as many names, is under the name.
    Replaced,
    /// The file has more names than it had.
    Linked,
    /// The file, or the file its link names, read at the run's start, could not be read at its
    /// end.
    Unread,
}

impl FileChange {
    /// The words a refusal says it with.
    const fn said(self) -> &'static str {
        match self {
            Self::Created => "was created",
            Self::Removed => "was removed",
            Self::Rewritten => "was rewritten",
            Self::Replaced => "was replaced",
            Self::Linked => "gained a hard link",
            Self::Unread => "could not be read at the run's end",
        }
    }
}

/// What a guarded name held when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FileSeal {
    /// Nothing under the name, or a folder on its way is not one.
    Absent,
    /// The name could not be looked at: why.
    Unreadable(ErrorKind),
    /// Something under the name.
    Present(Shape),
}

impl FileSeal {
    /// What `path` holds now; its node is looked at without following a link.
    fn of(path: &Path) -> Self {
        let looked = std::fs::symlink_metadata(path); // seam-bypass-ok: a guarded name's own node
        match looked {
            Ok(meta) => Self::Present(Shape::of(path, &meta)),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                Self::Absent
            }
            Err(e) => Self::Unreadable(e.kind()),
        }
    }

    /// This seal as a record: no device, inode or status time, so the same bytes saved again
    /// under as many names give the same record.
    fn record(&self) -> SealRecord {
        match self {
            Self::Absent => SealRecord::bare(SealKind::Absent),
            Self::Unreadable(_) => SealRecord::bare(SealKind::Unreadable),
            Self::Present(shape) => shape.record(),
        }
    }

    /// The device and inode of the node under the name, when there is one and the volume gives it.
    const fn identity(&self) -> Option<(u64, u64)> {
        match self {
            Self::Present(shape) => shape.identity,
            Self::Absent | Self::Unreadable(_) => None,
        }
    }

    /// How this seal became `now`, or `None` when it did not change. A name that could not be
    /// looked at either time, for the same reason, did not change; one that can no longer be
    /// looked at did.
    fn change_to(&self, now: &Self) -> Option<FileChange> {
        match (self, now) {
            (Self::Present(start), Self::Present(now)) => start.change_to(now),
            (start, now) if start == now => None,
            (Self::Absent, _) => Some(FileChange::Created),
            (_, Self::Absent) => Some(FileChange::Removed),
            (Self::Present(_), Self::Unreadable(_)) => Some(FileChange::Unread),
            _ => Some(FileChange::Rewritten),
        }
    }
}

/// A name that exists: its own node (never followed), then what reading through it gives.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shape {
    /// What the node is: a regular file, a symbolic link, a folder, a FIFO.
    kind: FileType,
    /// The node's device and inode, when the volume gives one.
    identity: Option<(u64, u64)>,
    /// How many names the node has.
    names: u64,
    /// The node's own size: a file's length, a link's target path length.
    size: u64,
    /// Where a symbolic link points, as written in it.
    target: Option<PathBuf>,
    /// When the node's own status last changed, seconds and nanoseconds: compared only when
    /// the content could be read neither time.
    changed_at: (i64, i64),
    /// What reading through the name gives, or why it gives nothing.
    content: Result<Content, ErrorKind>,
}

impl Shape {
    /// The node `meta` describes, and the content read through `path`.
    fn of(path: &Path, meta: &Metadata) -> Self {
        let (identity, names) = node(meta);
        Self {
            kind: meta.file_type(),
            identity,
            names,
            size: meta.len(),
            target: meta.is_symlink().then(|| link_target(path)).flatten(),
            changed_at: status_changed(meta),
            content: Content::read(path),
        }
    }

    /// How this shape became `now`, or `None` when nothing a run may not change changed: another
    /// kind of node, or a link that points elsewhere, is a replacement; content read at the start
    /// that cannot be read now is a change; content read neither time changes with its node only
    /// ([`Self::node_moved`]); another node, or another file read through the name, is a
    /// replacement unless it holds the same bytes under as many names (the same content saved
    /// again); a new name for the node is a link; another size, other bytes, or for a file over
    /// [`READ_BOUND`] another status change time, a rewrite. A name the file lost is no change of
    /// the guarded name.
    fn change_to(&self, now: &Self) -> Option<FileChange> {
        if self.kind != now.kind || self.target != now.target {
            return Some(FileChange::Replaced);
        }
        match (&self.content, &now.content) {
            (Ok(_), Err(_)) => return Some(FileChange::Unread),
            (Err(_), Err(_)) => return self.node_moved(now),
            _ => {}
        }
        let read_elsewhere = matches!(
            (&self.content, &now.content),
            (Ok(start), Ok(end)) if start.identity != end.identity
        );
        if self.identity != now.identity || read_elsewhere {
            let saved_again = self.names == now.names
                && self.size == now.size
                && matches!(
                    (&self.content, &now.content),
                    (Ok(start), Ok(end)) if start.same_bytes(end)
                );
            return (!saved_again).then_some(FileChange::Replaced);
        }
        if now.names > self.names {
            return Some(FileChange::Linked);
        }
        (self.size != now.size || self.content != now.content).then_some(FileChange::Rewritten)
    }

    /// Between two reads that could read the content neither time (a link that names nothing, a
    /// file no one may read), how the node itself moved, its kind already the same: another node
    /// is a replacement, another size or status change time a rewrite.
    fn node_moved(&self, now: &Self) -> Option<FileChange> {
        if self.identity != now.identity {
            return Some(FileChange::Replaced);
        }
        (self.size != now.size || self.changed_at != now.changed_at)
            .then_some(FileChange::Rewritten)
    }

    /// This shape as a record (see [`FileSeal::record`]).
    fn record(&self) -> SealRecord {
        let kind = if self.kind.is_file() {
            SealKind::File
        } else if self.kind.is_symlink() {
            SealKind::Link
        } else if self.kind.is_dir() {
            SealKind::Folder
        } else {
            SealKind::Other
        };
        SealRecord {
            kind,
            size: self.size,
            names: self.names,
            target: (self.target.as_ref()).map(|target| target.display().to_string()),
            blake3: (self.content.as_ref().ok())
                .map(|content| blake3::Hash::from(content.digest).to_hex().to_string()),
        }
    }
}

/// What a regular file holds, read through a name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Content {
    /// The file read (a link's target): its device and inode, when the volume gives one.
    identity: Option<(u64, u64)>,
    /// Its size.
    size: u64,
    /// The digest of its first [`READ_BOUND`] bytes and one more.
    digest: [u8; 32],
    /// For a file over [`READ_BOUND`], whose bytes past it no digest covers, when its status last
    /// changed: seconds and nanoseconds. `None` within the bound, where the bytes decide.
    changed_at: Option<(i64, i64)>,
}

impl Content {
    /// Whether `other` holds these very bytes: the same size, all of it hashed, the same digest.
    fn same_bytes(&self, other: &Self) -> bool {
        self.size <= READ_BOUND && self.size == other.size && self.digest == other.digest
    }

    /// Read the regular file `path` names, a link followed, opened without waiting (a FIFO under
    /// the name never holds the run), its type judged on the open handle.
    fn read(path: &Path) -> Result<Self, ErrorKind> {
        let file = open(path).map_err(|error| error.kind())?;
        let meta = file.metadata().map_err(|error| error.kind())?;
        if !meta.is_file() {
            return Err(ErrorKind::InvalidData);
        }
        let mut hasher = blake3::Hasher::new();
        let mut bounded = (&file).take(READ_BOUND + 1);
        std::io::copy(&mut bounded, &mut hasher).map_err(|error| error.kind())?;
        Ok(Self {
            identity: node(&meta).0,
            size: meta.len(),
            digest: *hasher.finalize().as_bytes(),
            changed_at: (meta.len() > READ_BOUND).then(|| status_changed(&meta)),
        })
    }
}

/// When the status of the file `meta` describes last changed (a write, a new name, new
/// permissions): seconds and nanoseconds.
#[cfg(unix)]
fn status_changed(meta: &Metadata) -> (i64, i64) {
    use std::os::unix::fs::MetadataExt as _;
    (meta.ctime(), meta.ctime_nsec())
}

/// Off unix, when the file was last written: seconds and nanoseconds (zero when the volume does
/// not say).
#[cfg(not(unix))]
fn status_changed(meta: &Metadata) -> (i64, i64) {
    let since = (meta.modified().ok())
        .and_then(|written| written.duration_since(std::time::UNIX_EPOCH).ok());
    since.map_or((0, 0), |since| {
        let seconds = i64::try_from(since.as_secs()).unwrap_or(i64::MAX);
        (seconds, i64::from(since.subsec_nanos()))
    })
}

/// Open `path` read-only without waiting for a peer.
fn open(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new(); // seam-bypass-ok: a guarded file, read-only
    options.read(true);
    #[cfg(unix)]
    if let Some(flag) = OPEN_NONBLOCK {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(flag);
    }
    options.open(path)
}

/// A node's device and inode (none for inode 0, which names nothing), and how many names it has.
#[cfg(unix)]
fn node(meta: &Metadata) -> (Option<(u64, u64)>, u64) {
    use std::os::unix::fs::MetadataExt as _;
    let identity = (meta.ino() != 0).then_some((meta.dev(), meta.ino()));
    (identity, meta.nlink())
}

/// No device, inode or name count off unix: a seal compares the kind, the size and the bytes.
#[cfg(not(unix))]
fn node(_meta: &Metadata) -> (Option<(u64, u64)>, u64) {
    (None, 0)
}

/// `path` made absolute, then at its canonical place when that differs (a symlinked folder, the
/// `/var` of macOS).
fn spellings(path: &Path) -> Vec<PathBuf> {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let canonical = std::fs::canonicalize(path).ok(); // seam-bypass-ok: path identity only
    match canonical {
        Some(canonical) if canonical != absolute => vec![absolute, canonical],
        _ => vec![absolute],
    }
}

/// Where the symbolic link at `path` points, as written in it.
fn link_target(path: &Path) -> Option<PathBuf> {
    std::fs::read_link(path).ok() // seam-bypass-ok: a guarded link's own text
}

/// Whether a name exists at `path`, a link included.
fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok() // seam-bypass-ok: a name's presence only
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    /// A fresh folder under the temp dir, at its canonical place, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("nika-guard-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("dir");
            Self(std::fs::canonicalize(&dir).expect("canonical"))
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Seal a project's `nika.yaml` (holding `nika: aaa`) and `.nika/mcp_pins.json` (absent),
    /// apply `act` to its folder, then name each breach by its path under the folder.
    fn breaches_after(tag: &str, act: impl FnOnce(&Path)) -> Vec<(String, FileChange)> {
        let dir = Dir::new(tag);
        std::fs::create_dir_all(dir.0.join("out")).expect("out");
        std::fs::write(dir.0.join("nika.yaml"), "nika: aaa\n").expect("project file");
        let guarded = GuardedFiles::default()
            .with_files([dir.0.join("nika.yaml"), dir.0.join(".nika/mcp_pins.json")]);
        let sealed = guarded.seal(&dir.0);
        act(&dir.0);
        (sealed.breaches().into_iter())
            .map(|breach| {
                let path = breach.path.strip_prefix(&dir.0).expect("under the folder");
                (path.display().to_string(), breach.change)
            })
            .collect()
    }

    fn named(name: &str, change: FileChange) -> Vec<(String, FileChange)> {
        vec![(name.to_owned(), change)]
    }

    /// The project file in every folder up from a root, the MCP state files at the root and
    /// beside each project file found; none beside a folder that has no project file.
    #[test]
    fn around_names_the_project_and_mcp_files_up_from_a_root() {
        let dir = Dir::new("around");
        let root = dir.0.join("proj/w");
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(dir.0.join("nika.yaml"), "nika: top\n").expect("project above");
        let guarded = GuardedFiles::around(&[root.as_path()]);
        let has = |path: &Path| guarded.files.iter().any(|file| file == path);
        let mcp_files = [
            root.join(".nika/mcp_servers.json"),
            root.join(".nika/mcp_pins.json"),
            dir.0.join(".nika/mcp_servers.json"),
            dir.0.join(".nika/mcp_pins.json"),
        ];
        for file in &mcp_files {
            assert!(has(file), "{} in {guarded:?}", file.display());
        }
        for folder in root.ancestors() {
            let project = folder.join("nika.yaml");
            assert!(has(&project), "{} in {guarded:?}", project.display());
        }
        let beside_none = dir.0.join("proj/.nika/mcp_pins.json");
        assert!(!has(&beside_none), "{guarded:?}");
        let unique: std::collections::BTreeSet<&PathBuf> = guarded.files.iter().collect();
        assert_eq!(unique.len(), guarded.files.len(), "each file once");
    }

    /// A root reached through a symbolic link is walked as written and at its canonical place.
    #[cfg(unix)]
    #[test]
    fn around_walks_a_linked_root_at_both_spellings() {
        let dir = Dir::new("spellings");
        std::fs::create_dir_all(dir.0.join("real")).expect("real");
        std::os::unix::fs::symlink(dir.0.join("real"), dir.0.join("link")).expect("link");
        let written = dir.0.join("link");
        let guarded = GuardedFiles::around(&[written.as_path()]);
        for at in ["link", "real"] {
            for name in ["nika.yaml", ".nika/mcp_servers.json", ".nika/mcp_pins.json"] {
                let file = dir.0.join(at).join(name);
                assert!(
                    guarded.files.contains(&file),
                    "{} in {guarded:?}",
                    file.display()
                );
            }
        }
    }

    fn parse(yaml: &str) -> RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses")
    }

    /// The project file and the MCP state files at the top of each folder a write grant binds
    /// are guarded, as the jail binds it: a relative grant under the root (a bare `**` binds the
    /// root itself), a `~/` grant under the home, the state files in a project's own `.nika`
    /// folder, and a grant that names a guarded file guards that file only. A workflow without an
    /// `exec:` task is judged the same, and one without a write grant binds nothing.
    #[test]
    fn the_top_of_each_write_mount_is_guarded() {
        let grants = "fs: { write: [\"./out/**\", \"~/notes/**\", \"**\", \"p/.nika/**\", \
                      \"sub/.nika/mcp_pins.json\"] }";
        let write = parse(&format!(
            "nika: w\npermits:\n  tools: [\"nika:write\"]\n  {grants}\ntasks:\n  t:\n    \
             invoke: {{ tool: \"nika:write\", args: {{ path: \"out/a.txt\", content: \"a\" }} }}\n"
        ));
        let top = |folder: &str| {
            [
                format!("{folder}/nika.yaml"),
                format!("{folder}/.nika/mcp_servers.json"),
                format!("{folder}/.nika/mcp_pins.json"),
            ]
        };
        let mut expected: Vec<String> = [top("/r/out"), top("/h/notes"), top("/r")].concat();
        expected.extend([
            "/r/p/.nika/nika.yaml".to_owned(),
            "/r/p/.nika/.nika/mcp_servers.json".to_owned(),
            "/r/p/.nika/mcp_servers.json".to_owned(),
            "/r/p/.nika/.nika/mcp_pins.json".to_owned(),
            "/r/p/.nika/mcp_pins.json".to_owned(),
            "/r/sub/.nika/mcp_pins.json".to_owned(),
        ]);
        let files = write_mounts(&write, Path::new("/r"), Some("/h"));
        assert_eq!(
            files,
            expected.iter().map(PathBuf::from).collect::<Vec<_>>()
        );
        let exec = parse(
            "nika: w\npermits:\n  exec: [\"put\"]\n  fs: { write: [\"./out/**\"] }\ntasks:\n  \
             t:\n    exec: { command: [\"put\"] }\n",
        );
        let files = write_mounts(&exec, Path::new("/r"), Some("/h"));
        assert_eq!(files, top("/r/out").map(PathBuf::from));
        let unbound = parse("nika: w\ntasks:\n  t:\n    infer: { prompt: \"hi\" }\n");
        assert!(write_mounts(&unbound, Path::new("/r"), Some("/h")).is_empty());
    }

    #[test]
    fn a_rewrite_of_the_same_length_is_a_rewrite() {
        let breaches = breaches_after("rewrite", |dir| {
            std::fs::write(dir.join("nika.yaml"), "nika: bbb\n").expect("rewrite");
        });
        assert_eq!(breaches, named("nika.yaml", FileChange::Rewritten));
    }

    #[test]
    fn a_created_mcp_pins_file_is_a_creation() {
        let breaches = breaches_after("create", |dir| {
            std::fs::create_dir_all(dir.join(".nika")).expect(".nika");
            std::fs::write(dir.join(".nika/mcp_pins.json"), "{}").expect("pins");
        });
        assert_eq!(breaches, named(".nika/mcp_pins.json", FileChange::Created));
    }

    #[test]
    fn a_removed_project_file_is_a_removal() {
        let breaches = breaches_after("remove", |dir| {
            std::fs::remove_file(dir.join("nika.yaml")).expect("remove");
        });
        assert_eq!(breaches, named("nika.yaml", FileChange::Removed));
    }

    /// An atomic save of the same bytes (another file renamed over the name) is no change.
    #[test]
    fn a_rename_over_the_file_with_the_same_bytes_changes_nothing() {
        let breaches = breaches_after("rename-same", |dir| {
            std::fs::write(dir.join("n2"), "nika: aaa\n").expect("same bytes");
            std::fs::rename(dir.join("n2"), dir.join("nika.yaml")).expect("rename over");
        });
        assert_eq!(breaches, Vec::new());
    }

    #[test]
    fn a_rename_over_the_file_with_other_bytes_is_a_replacement() {
        let breaches = breaches_after("rename-other", |dir| {
            std::fs::write(dir.join("n2"), "nika: bbb\n").expect("other bytes");
            std::fs::rename(dir.join("n2"), dir.join("nika.yaml")).expect("rename over");
        });
        assert_eq!(breaches, named("nika.yaml", FileChange::Replaced));
    }

    /// The same bytes under a name that already holds them with another name are a replacement.
    #[cfg(unix)]
    #[test]
    fn a_rename_over_the_file_of_a_linked_copy_is_a_replacement() {
        let breaches = breaches_after("rename-linked", |dir| {
            std::fs::write(dir.join("n2"), "nika: aaa\n").expect("same bytes");
            std::fs::hard_link(dir.join("n2"), dir.join("out/n2")).expect("second name");
            std::fs::rename(dir.join("n2"), dir.join("nika.yaml")).expect("rename over");
        });
        assert_eq!(breaches, named("nika.yaml", FileChange::Replaced));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_became_a_link_to_the_same_bytes_is_a_replacement() {
        let breaches = breaches_after("relink", |dir| {
            std::fs::write(dir.join("out/n2"), "nika: aaa\n").expect("same bytes");
            std::fs::remove_file(dir.join("nika.yaml")).expect("remove");
            std::os::unix::fs::symlink(dir.join("out/n2"), dir.join("nika.yaml")).expect("link");
        });
        assert_eq!(breaches, named("nika.yaml", FileChange::Replaced));
    }

    /// A link pointed at another copy of the same bytes is a replacement.
    #[cfg(unix)]
    #[test]
    fn a_link_pointed_elsewhere_is_a_replacement() {
        let dir = Dir::new("repoint");
        std::fs::create_dir_all(dir.0.join("out")).expect("out");
        for copy in ["out/a", "out/b"] {
            std::fs::write(dir.0.join(copy), "nika: aaa\n").expect("copy");
        }
        let link = dir.0.join("nika.yaml");
        std::os::unix::fs::symlink(dir.0.join("out/a"), &link).expect("link");
        let sealed = GuardedFiles::default()
            .with_files([link.clone()])
            .seal(&dir.0);
        std::fs::remove_file(&link).expect("unlink");
        std::os::unix::fs::symlink(dir.0.join("out/b"), &link).expect("relink");
        let changes: Vec<FileChange> = (sealed.breaches().into_iter())
            .map(|breach| breach.change)
            .collect();
        assert_eq!(changes, [FileChange::Replaced]);
    }

    #[cfg(unix)]
    #[test]
    fn a_hard_link_to_the_file_is_a_new_link() {
        let breaches = breaches_after("hardlink", |dir| {
            std::fs::hard_link(dir.join("nika.yaml"), dir.join("out/x")).expect("hard link");
        });
        assert_eq!(breaches, named("nika.yaml", FileChange::Linked));
    }

    #[test]
    fn a_new_modification_time_alone_changes_nothing() {
        let breaches = breaches_after("touch", |dir| {
            let file = File::options()
                .write(true)
                .open(dir.join("nika.yaml"))
                .expect("open");
            let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
            file.set_modified(when).expect("touch");
        });
        assert_eq!(breaches, Vec::new());
    }

    /// A file over the bytes a seal hashes, rewritten in place past them with its size kept, is a
    /// rewrite: its status changed.
    #[test]
    fn a_file_over_the_bound_rewritten_past_it_is_a_rewrite() {
        use std::io::{Seek as _, SeekFrom, Write as _};
        let dir = Dir::new("over-bound");
        let path = dir.0.join("nika.yaml");
        let size = READ_BOUND + 2;
        let bytes = vec![b'a'; usize::try_from(size).expect("fits")];
        std::fs::write(&path, bytes).expect("a large file");
        let sealed = GuardedFiles::default()
            .with_files([path.clone()])
            .seal(&dir.0);
        assert_eq!(sealed.breaches(), Vec::new(), "read again, nothing changed");
        // A coarse clock moves the status change time once a tick has passed.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut file = File::options().write(true).open(&path).expect("open");
        file.seek(SeekFrom::Start(READ_BOUND + 1))
            .expect("past the bound");
        file.write_all(b"b").expect("a write in place");
        drop(file);
        let len = std::fs::metadata(&path).expect("metadata").len();
        assert_eq!(len, size, "the size is kept");
        let changes: Vec<FileChange> = (sealed.breaches().into_iter())
            .map(|breach| breach.change)
            .collect();
        assert_eq!(changes, [FileChange::Rewritten]);
    }

    /// A file read at the start whose content cannot be read at the run's end is a change, and
    /// so is a name that can no longer be looked at. Content read neither time changes only with
    /// its node: another node, size or status change time. A name that could not be looked at
    /// either time did not change.
    #[test]
    fn a_file_that_cannot_be_read_at_the_end_is_a_change() {
        let dir = Dir::new("unread");
        let path = dir.0.join("nika.yaml");
        std::fs::write(&path, "nika: aaa\n").expect("project file");
        let FileSeal::Present(read) = FileSeal::of(&path) else {
            panic!("a file is under the name");
        };
        let mut unread = read.clone();
        unread.content = Err(ErrorKind::PermissionDenied);
        let moved = |change: fn(&mut Shape)| {
            let mut now = unread.clone();
            change(&mut now);
            FileSeal::Present(now)
        };
        let (other_node, other_size, other_time) = (
            moved(|shape| shape.identity = Some((0, u64::MAX))),
            moved(|shape| shape.size += 1),
            moved(|shape| shape.changed_at.1 += 1),
        );
        let (read, unread) = (FileSeal::Present(read), FileSeal::Present(unread));
        let unlooked = FileSeal::Unreadable(ErrorKind::PermissionDenied);
        assert_eq!(read.change_to(&read), None);
        assert_eq!(read.change_to(&unread), Some(FileChange::Unread));
        assert_eq!(read.change_to(&unlooked), Some(FileChange::Unread));
        assert_eq!(unread.change_to(&unread), None, "nothing moved");
        assert_eq!(unread.change_to(&other_node), Some(FileChange::Replaced));
        assert_eq!(unread.change_to(&other_size), Some(FileChange::Rewritten));
        assert_eq!(unread.change_to(&other_time), Some(FileChange::Rewritten));
        assert_eq!(unlooked.change_to(&unlooked), None);
    }

    /// A link that names nothing under a guarded name, left as it was, is no change; the same
    /// link put there again over it is a replacement.
    #[cfg(unix)]
    #[test]
    fn a_dangling_link_changes_only_when_its_node_does() {
        let dir = Dir::new("dangling");
        std::fs::create_dir_all(dir.0.join(".nika")).expect(".nika");
        let pins = dir.0.join(".nika/mcp_pins.json");
        let missing = dir.0.join("missing.json");
        std::os::unix::fs::symlink(&missing, &pins).expect("a dangling link");
        let sealed = GuardedFiles::default()
            .with_files([pins.clone()])
            .seal(&dir.0);
        assert_eq!(sealed.breaches(), Vec::new(), "nothing moved");
        let again = dir.0.join(".nika/again");
        std::os::unix::fs::symlink(&missing, &again).expect("the same link again");
        std::fs::rename(&again, &pins).expect("put over the name");
        let changes: Vec<FileChange> = (sealed.breaches().into_iter())
            .map(|breach| breach.change)
            .collect();
        assert_eq!(changes, [FileChange::Replaced]);
    }

    /// A FIFO at `path`, made by the system's `mkfifo`.
    #[cfg(unix)]
    #[expect(
        clippy::disallowed_types,
        reason = "Create a FIFO fixture to verify a guarded name is read without waiting"
    )]
    fn fifo(path: &Path) {
        let made = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .expect("mkfifo runs");
        assert!(made.success(), "mkfifo {}", path.display());
    }

    /// A FIFO under a guarded name is looked at without waiting for a writer, and named.
    #[cfg(unix)]
    #[test]
    fn a_fifo_under_the_name_is_named_without_waiting() {
        let breaches = breaches_after("fifo", |dir| {
            std::fs::remove_file(dir.join("nika.yaml")).expect("remove");
            fifo(&dir.join("nika.yaml"));
        });
        assert_eq!(breaches, named("nika.yaml", FileChange::Replaced));
    }

    /// The refusal names each file and how it changed (from the run's root under it, whole
    /// elsewhere), the run's own error when there is one, and what to do.
    #[test]
    fn the_refusal_names_each_changed_file() {
        let dir = Dir::new("refusal");
        let root = dir.0.join("w");
        std::fs::create_dir_all(&root).expect("root");
        let (inside, outside) = (root.join("nika.yaml"), dir.0.join("nika.yaml"));
        let guarded = GuardedFiles::default().with_files([inside.clone(), outside.clone()]);
        let sealed = guarded.seal(&root);
        assert!(sealed.refusal(None).is_none(), "nothing changed yet");
        std::fs::write(&inside, "nika: new\n").expect("create inside");
        std::fs::write(&outside, "nika: new\n").expect("create outside");
        let refused = sealed.refusal(None).expect("a changed file is refused");
        let said = refused.to_string();
        let expected = format!(
            "NIKA-1713 · a project file or an MCP state file changed while the run ran: \
             `nika.yaml` was created · `{}` was created · review the change, then run again",
            outside.display()
        );
        assert_eq!(said, expected);
        let after = sealed.refusal(Some("NIKA-1701")).expect("still refused");
        let said = after.to_string();
        assert!(
            said.ends_with(
                "was created · the run's own error was NIKA-1701 · review the change, then run again"
            ),
            "{said}"
        );
    }

    /// One node seen at two guarded spellings (a root reached through a link) is named once.
    #[cfg(unix)]
    #[test]
    fn a_file_seen_at_two_spellings_is_named_once() {
        let dir = Dir::new("twice");
        std::fs::create_dir_all(dir.0.join("real")).expect("real");
        std::os::unix::fs::symlink(dir.0.join("real"), dir.0.join("link")).expect("link");
        let sealed = GuardedFiles::around(&[dir.0.join("link").as_path()]).seal(&dir.0);
        std::fs::write(dir.0.join("real/nika.yaml"), "nika: new\n").expect("create");
        let breaches = sealed.breaches();
        let paths: Vec<&Path> = breaches
            .iter()
            .map(|breach| breach.path.as_path())
            .collect();
        assert_eq!(paths, [dir.0.join("link/nika.yaml")]);
    }
}
