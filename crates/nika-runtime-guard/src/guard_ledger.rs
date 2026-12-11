// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a project's guarded files are approved or held as, kept outside the project.
//!
//! Each project keeps one folder, `~/.nika/guard/<sha256 of its canonical root>/`, written
//! owner-only through held descriptors (`nika_fs::OwnedDir`, each write a whole new file renamed
//! into place). A symbolic link at `~/.nika` itself is followed, the operator's own setup, when it
//! names its folder where that folder is (no further link on the way); none below it is. Reading
//! a folder never creates one: only an approval and a hold do.
//!
//! - `approved.json` holds what `nika mcp approve` recorded (`nika_mcp::approvals`, which owns
//!   its body). A run reaches a server only while it still holds.
//! - `held.json` holds a project file (`nika.yaml`) as a run refused with `NIKA-1713` found it at
//!   its terminal: no run starts while the file holds that content. Other content in a plain
//!   file of its own lifts the hold.
//!
//! A door that runs workflows for an operator ([`GuardHome::from_env`]) passes the home to the
//! runtime and to the MCP plane; a library runtime or plane given no home keeps neither record.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::guard::{Breach, SealedFiles};

/// The format every record of the folder declares.
const GUARD_FORMAT: u32 = 1;
/// The record `nika mcp approve` writes.
const APPROVED: &str = "approved.json";
/// The record a refused run writes.
const HELD: &str = "held.json";
/// The operator's copy of the project's standing consent records.
const STANDING: &str = "standing.json";
/// The key the project's standing consent records hash their values with.
const STANDING_KEY: &str = "standing.key";
/// The digest of every file a closed run wrote into one of the project's state folders (spec 10
/// §The state folder): a file, never a folder named `state`.
const STATE_WRITES: &str = "state-writes.json";
/// The most state records the guard folders hold before a listing of them is refused.
pub const STATE_ROOTS_CAP: usize = 10_000;
/// What a standing consent folder or key shared with another user is told.
const ALONE: &str = "must belong to you alone (no group or other permission)";
/// The lock every read-modify-write of the folder holds.
const LOCK: &str = "guard.lock";
/// The largest record read: a record over it is refused, never cut.
const RECORD_CAP: u64 = 4 * 1024 * 1024;
/// How long a write waits for the lock while another writer holds it.
const LOCK_GRACE: Duration = Duration::from_secs(2);

/// The operator's home folder, at its canonical place: where each project's guard folder lives.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GuardHome {
    home: PathBuf,
}

impl GuardHome {
    /// The home `HOME` names, when it is set, absolute and exists.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        #[allow(clippy::disallowed_methods)] // the operator's home, as the exec jail reads it
        let home = std::env::var_os("HOME")?;
        Self::at(Path::new(&home))
    }

    /// The home at `home`, when it is absolute and exists (an embedder's or a test's own).
    #[must_use]
    pub fn at(home: &Path) -> Option<Self> {
        if !home.is_absolute() {
            return None;
        }
        let home = std::fs::canonicalize(home).ok()?; // seam-bypass-ok: the home's identity
        Some(Self { home })
    }

    /// The home folder.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.home
    }

    /// The engine's own folder in the home (`~/.nika`): no workflow writes there.
    #[must_use]
    pub fn engine_folder(&self) -> PathBuf {
        self.home.join(".nika")
    }

    /// The project roots whose guard folder holds the record of closed runs' writes into state
    /// folders (`state-writes.json`), each as its record names it: a listing of the guard
    /// folders, never a walk of a project. A guard folder with no such record names none.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when the guard folder cannot be listed · [`LedgerError::Corrupt`]
    /// naming the file when a record cannot be read whole, is not a record of this format, or
    /// when there are more than [`STATE_ROOTS_CAP`] of them: a root left out would be a state
    /// folder left in reach, so the caller refuses rather than skips.
    pub fn state_write_roots(&self) -> Result<Vec<PathBuf>, LedgerError> {
        let guard = self.engine_folder().join("guard");
        let listing = std::fs::read_dir(&guard); // seam-bypass-ok: the engine's own folder
        let folders = match listing {
            Ok(folders) => folders,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(LedgerError::io(&guard, "cannot be listed", &error)),
        };
        let mut roots = Vec::new();
        for folder in folders {
            let folder =
                folder.map_err(|error| LedgerError::io(&guard, "cannot be listed", &error))?;
            let record = folder.path().join(STATE_WRITES);
            if let Some(root) = named_root(&record)? {
                if roots.len() == STATE_ROOTS_CAP {
                    return Err(LedgerError::Corrupt {
                        path: guard,
                        why: format!("more than {STATE_ROOTS_CAP} state records"),
                    });
                }
                roots.push(root);
            }
        }
        Ok(roots)
    }

    /// Each place the engine's own folder is at: `~/.nika` itself, then, when it is a symbolic
    /// link, the folder it names, at its canonical place (or its canonical folder and its name,
    /// when it does not exist). A write grant (`NIKA-AUTH-012`) or a server boundary
    /// (`NIKA-MCP-005`) that reaches either is refused.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] naming `~/.nika` when it is a symbolic link that cannot be read or
    /// followed, or that leads through a further link: the folder it names, as written with its
    /// `..` folded, is not where it resolves. A write grant or a server boundary is then refused
    /// too, since neither can be judged.
    pub fn engine_places(&self) -> Result<Vec<PathBuf>, LedgerError> {
        let at = self.engine_folder();
        let target = self.link_target()?;
        Ok(std::iter::once(at.clone())
            .chain(target.filter(|target| *target != at))
            .collect())
    }

    /// Where the symbolic link at `~/.nika` leads, the one link the engine follows: `None` when
    /// `~/.nika` is no link (or cannot be looked at, which opening it says), else the folder it
    /// names at its canonical place (its canonical folder and its name, when it does not exist).
    /// The folder must be where the link names it, compared in any letter case as every place of
    /// the engine's folder is: a further link on the way is refused.
    fn link_target(&self) -> Result<Option<PathBuf>, LedgerError> {
        let at = self.engine_folder();
        let looked = std::fs::symlink_metadata(&at); // seam-bypass-ok: the one link followed
        if !looked.is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Ok(None);
        }
        let named = std::fs::read_link(&at); // seam-bypass-ok: the one link followed
        let named = named.map_err(|error| {
            LedgerError::io(&at, "is a symbolic link that cannot be read", &error)
        })?;
        let written = folded(&self.home.join(&named));
        let canonical = std::fs::canonicalize(&at); // seam-bypass-ok: the one link followed
        let resolved = match canonical {
            Ok(resolved) => resolved,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // The folder it names is itself a link whose target does not exist: a folder
                // made there later would be reached through a second link, never reserved.
                let looked = std::fs::symlink_metadata(&written); // seam-bypass-ok: a look only
                if looked.is_ok_and(|meta| meta.file_type().is_symlink()) {
                    let why = format!(
                        "is a symbolic link to `{}`, itself a link whose target does not exist: \
                         the engine follows the one link at `~/.nika` and none past it, so it \
                         must name a folder",
                        named.display()
                    );
                    return Err(LedgerError::Io { path: at, why });
                }
                nika_builtin::WithheldFile::of(&written)
                    .path()
                    .to_path_buf()
            }
            Err(error) => {
                return Err(LedgerError::io(
                    &at,
                    "is a symbolic link that cannot be followed",
                    &error,
                ));
            }
        };
        let lower = |path: &Path| path.display().to_string().to_lowercase();
        if lower(&resolved) != lower(&written) {
            let why = format!(
                "is a symbolic link to `{}`, which resolves through a further link to `{}`: the \
                 engine follows the one link at `~/.nika` and none past it, so it must name `{}` \
                 itself",
                named.display(),
                resolved.display(),
                resolved.display()
            );
            return Err(LedgerError::Io { path: at, why });
        }
        Ok(Some(resolved))
    }

    /// The guard folder of the project rooted at `root`, created owner-only when absent.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when `root` has no canonical place, or a folder on the way cannot be
    /// opened or created (a symbolic link below `~/.nika` included).
    pub fn open(&self, root: &Path) -> Result<GuardFolder, LedgerError> {
        let root = canonical_root(root)?;
        let key = folder_key(&root);
        let link = self.link_target()?;
        let made = self
            .engine_dir(link.as_deref(), true)
            .and_then(|engine| match engine {
                Some(engine) => engine.create_below(&["guard", &key]),
                None => Err(std::io::ErrorKind::NotFound.into()),
            });
        let dir = made.map_err(|error| self.unreachable(&key, &error))?;
        let at = self.folder_path(&key);
        Ok(GuardFolder { dir, root, at })
    }

    /// The guard folder of the project rooted at `root` when it exists; never creates one, nor
    /// any folder on the way. A root that does not exist has none, nor does a home with no
    /// `~/.nika` (or one that is a link to nothing).
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when a folder on the way cannot be opened for another reason than its
    /// absence (a symbolic link below `~/.nika` included).
    pub fn existing(&self, root: &Path) -> Result<Option<GuardFolder>, LedgerError> {
        let canonical = std::fs::canonicalize(root); // seam-bypass-ok: a root's identity
        let root = match canonical {
            Ok(root) => root,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(LedgerError::io(root, "cannot be resolved", &error)),
        };
        let key = folder_key(&root);
        let link = self.link_target()?;
        let opened = self.engine_dir(link.as_deref(), false).and_then(|engine| {
            (engine.map(|engine| engine.open_below(&["guard", &key]))).transpose()
        });
        match opened {
            Ok(Some(dir)) => {
                let at = self.folder_path(&key);
                Ok(Some(GuardFolder { dir, root, at }))
            }
            Ok(None) => Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(self.unreachable(&key, &error)),
        }
    }

    /// The engine's own folder, held open. A symbolic link at `~/.nika` itself is followed, once,
    /// to `link` ([`Self::link_target`]): it is the operator's own setup, and no workflow writes
    /// there (`NIKA-AUTH-012`). None below it is, nor one that appears in its place since. `None`
    /// when it does not exist, a link to nothing included, and `create` is not asked; asked, a
    /// missing folder is made owner-only.
    fn engine_dir(
        &self,
        link: Option<&Path>,
        create: bool,
    ) -> std::io::Result<Option<nika_fs::OwnedDir>> {
        let missing = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
        if let Some(target) = link {
            return match nika_fs::OwnedDir::open(target) {
                Ok(dir) => Ok(Some(dir)),
                Err(error) if missing(&error) && !create => Ok(None),
                Err(error) => Err(error),
            };
        }
        let at = self.engine_folder();
        let looked = std::fs::symlink_metadata(&at); // seam-bypass-ok: the engine's own folder
        match looked {
            Ok(_) => (nika_fs::OwnedDir::open(&self.home)?)
                .open_below(&[".nika"])
                .map(Some),
            Err(error) if missing(&error) && create => {
                nika_fs::OwnedDir::create(&self.home, &[".nika"]).map(Some)
            }
            Err(error) if missing(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// `error` as the operator reads it, a path under the home named from `~`
    /// (`` `~/.nika` is not a folder ``): what a refusal says to fix.
    #[must_use]
    pub fn said(&self, error: &LedgerError) -> String {
        let shown = |path: &Path| match path.strip_prefix(&self.home) {
            Ok(below) => Path::new("~").join(below).display().to_string(),
            Err(_) => path.display().to_string(),
        };
        match error {
            LedgerError::Io { path, why } => format!("`{}` {why}", shown(path)),
            LedgerError::Corrupt { path, why } => {
                format!("`{}` is not a guard record: {why}", shown(path))
            }
        }
    }

    /// Where the guard folder named `key` sits.
    fn folder_path(&self, key: &str) -> PathBuf {
        self.home.join(".nika").join("guard").join(key)
    }

    /// Why the guard folder named `key` could not be opened or made (`error`), said at the first
    /// folder on the way that explains it: a link at `~/.nika` that names no folder, a symbolic
    /// link below it or another kind of node in place of a folder, or a name that cannot be
    /// looked at; otherwise at the guard folder itself. Said only: the held walk that refused
    /// already decided.
    fn unreachable(&self, key: &str, error: &std::io::Error) -> LedgerError {
        let mut at = self.home.clone();
        for component in [".nika", "guard", key] {
            at.push(component);
            let looked = std::fs::symlink_metadata(&at); // seam-bypass-ok: says why a walk refused
            let why = match looked {
                Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => break,
                Err(unseen) => format!("cannot be looked at: {unseen}"),
                Ok(meta) if meta.file_type().is_symlink() && component == ".nika" => {
                    let followed = std::fs::metadata(&at); // seam-bypass-ok: the one link followed
                    match followed {
                        Ok(target) if target.is_dir() => continue,
                        Ok(_) => "is a symbolic link to something that is not a folder".to_owned(),
                        Err(lost) => format!("is a symbolic link that cannot be followed: {lost}"),
                    }
                }
                Ok(meta) if meta.file_type().is_symlink() => {
                    "is a symbolic link, and the engine follows none below `~/.nika`".to_owned()
                }
                Ok(meta) if !meta.is_dir() => "is not a folder".to_owned(),
                Ok(_) => continue,
            };
            return LedgerError::Io { path: at, why };
        }
        LedgerError::io(&self.folder_path(key), "cannot be opened", error)
    }
}

/// `path` with each `.` dropped and each `..` folded into the folder before it, as written: no
/// link on the way is followed.
fn folded(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// `root` at its canonical place.
fn canonical_root(root: &Path) -> Result<PathBuf, LedgerError> {
    let canonical = std::fs::canonicalize(root); // seam-bypass-ok: a root's identity
    canonical.map_err(|error| LedgerError::io(root, "cannot be resolved", &error))
}

/// The name of the guard folder of the project at the canonical `root`: the SHA-256 of its bytes.
fn folder_key(root: &Path) -> String {
    nika_event::source_id::sha256_hex(root.as_os_str().as_encoded_bytes())
}

/// One project's guard folder, held open.
#[derive(Debug)]
#[non_exhaustive]
pub struct GuardFolder {
    dir: nika_fs::OwnedDir,
    root: PathBuf,
    /// Where it sits as the operator names it, below `~/.nika` even when that is a link.
    at: PathBuf,
}

/// The folder's lock, held until dropped.
#[derive(Debug)]
#[non_exhaustive]
pub struct GuardLock {
    _file: File,
}

impl GuardFolder {
    /// The project root this folder belongs to, at its canonical place.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where the folder sits, below `~/.nika` as the operator names it.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.at
    }

    /// Take the folder's lock: every read-modify-write of a record holds it.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when the lock cannot be opened, or another writer still holds it.
    pub fn lock(&self) -> Result<GuardLock, LedgerError> {
        let file = (self.dir.hold_lock(LOCK, LOCK_GRACE)).map_err(|error| {
            LedgerError::io(&self.path().join(LOCK), "cannot be locked", &error)
        })?;
        Ok(GuardLock { _file: file })
    }

    /// What `nika mcp approve` recorded for this project (`approved.json`), read as `T`, the
    /// body its owner defines; `None` when nothing is recorded.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when the record cannot be read · [`LedgerError::Corrupt`] when it is
    /// not a record of this project in this format, or not a `T`.
    pub fn approved<T: DeserializeOwned>(&self) -> Result<Option<T>, LedgerError> {
        self.read::<T>(APPROVED)
    }

    /// Replace what `nika mcp approve` recorded for this project with `body`, as one new file.
    /// Hold [`Self::lock`] around the read and the write.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when it cannot be written.
    pub fn write_approved<T: Serialize>(&self, body: &T) -> Result<(), LedgerError> {
        self.write(APPROVED, body)
    }

    /// The engine's record of closed runs' writes into this project's state folders
    /// (`state-writes.json`), read as `T`, the body its owner defines; `None` when nothing is
    /// recorded.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when the record cannot be read · [`LedgerError::Corrupt`] when it is
    /// not a record of this project in this format, or not a `T`.
    pub fn state_writes<T: DeserializeOwned>(&self) -> Result<Option<T>, LedgerError> {
        self.read::<T>(STATE_WRITES)
    }

    /// Replace the engine's record of closed runs' writes into this project's state folders
    /// with `body`, as one new file. Hold [`Self::lock`] around the read and the write.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when it cannot be written.
    pub fn write_state_writes<T: Serialize>(&self, body: &T) -> Result<(), LedgerError> {
        self.write(STATE_WRITES, body)
    }

    /// The operator's copy of this project's standing consent records (`standing.json`), read as
    /// `T`, the body its owner defines; `None` when nothing is recorded.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when the record cannot be read · [`LedgerError::Corrupt`] when it is
    /// not a record of this project in this format, or not a `T`.
    pub fn standing<T: DeserializeOwned>(&self) -> Result<Option<T>, LedgerError> {
        self.read::<T>(STANDING)
    }

    /// Replace the operator's copy of this project's standing consent records with `body`, as
    /// one new owner-only file. Hold [`Self::lock`] around the read and the write.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when it cannot be written.
    pub fn write_standing<T: Serialize>(&self, body: &T) -> Result<(), LedgerError> {
        self.write(STANDING, body)
    }

    /// Refuse this folder when it is shared with another user: it must belong to the effective
    /// user, with no group or other permission bit.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when it is shared, or cannot be examined.
    pub fn private(&self) -> Result<(), LedgerError> {
        match self.dir.is_private() {
            Ok(true) => Ok(()),
            Ok(false) => Err(LedgerError::Io {
                path: self.path().to_path_buf(),
                why: ALONE.to_owned(),
            }),
            Err(error) => Err(LedgerError::io(self.path(), "cannot be examined", &error)),
        }
    }

    /// The project's standing key when one was made, read only: `None` when there is none yet.
    ///
    /// # Errors
    ///
    /// As [`Self::standing_key`], when the folder or the key is shared, unreadable or corrupt.
    pub fn existing_standing_key(&self) -> Result<Option<[u8; 32]>, LedgerError> {
        self.private()?;
        let path = self.path().join(STANDING_KEY);
        match self.read_key(&path)? {
            Some(text) => parse_key(text.trim())
                .map(Some)
                .ok_or_else(|| LedgerError::Corrupt {
                    path,
                    why: "a standing key is 64 hex digits".to_owned(),
                }),
            None => Ok(None),
        }
    }

    /// The key this project's standing consent records hash their values with
    /// (`standing.key`, an owner-only file of 64 hex digits): read when it exists, otherwise
    /// made once from `fresh`, written whole before it bears its name (when another writer
    /// named one first, that key is kept). The folder and the key must belong to the effective
    /// user alone; the key judged is the key read.
    ///
    /// # Errors
    ///
    /// [`LedgerError::Io`] when the folder or the key is shared, or cannot be read or made ·
    /// [`LedgerError::Corrupt`] when the file holds anything but 64 hex digits.
    pub fn standing_key(&self, fresh: impl FnOnce() -> [u8; 32]) -> Result<[u8; 32], LedgerError> {
        self.private()?;
        let path = self.path().join(STANDING_KEY);
        let text = if let Some(text) = self.read_key(&path)? {
            text
        } else {
            let hex = fresh().iter().fold(String::new(), |mut hex, byte| {
                use std::fmt::Write as _;
                let _ = write!(hex, "{byte:02x}");
                hex
            });
            let made = self
                .dir
                .write_once_linked(STANDING_KEY, format!("{hex}\n").as_bytes());
            // Another writer named a whole key first: that key is kept.
            if let Err(error) = made
                && error.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(LedgerError::io(&path, "cannot be made", &error));
            }
            self.read_key(&path)?.unwrap_or_default()
        };
        parse_key(text.trim()).ok_or_else(|| LedgerError::Corrupt {
            path,
            why: "a standing consent key is 64 hex digits".to_owned(),
        })
    }

    /// The key file's text, read from the one descriptor its privacy is judged on.
    fn read_key(&self, path: &Path) -> Result<Option<String>, LedgerError> {
        match self.dir.read_private_capped(STANDING_KEY, 1024) {
            Ok(text) => Ok(text),
            // Shared with another user, or closed to its owner: either way not a key to use.
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                Err(LedgerError::Io {
                    path: path.to_path_buf(),
                    why: format!("{ALONE}, and readable by you"),
                })
            }
            Err(error) => Err(LedgerError::io(path, "cannot be read", &error)),
        }
    }

    /// The project files held in this folder, by name.
    pub(crate) fn held(&self) -> Result<BTreeMap<String, SealRecord>, LedgerError> {
        let held = self.read::<Held>(HELD)?;
        Ok(held.map(|held| held.held).unwrap_or_default())
    }

    /// Replace the holds of this folder with `held`.
    pub(crate) fn write_held(&self, held: BTreeMap<String, SealRecord>) -> Result<(), LedgerError> {
        self.write(HELD, &Held { held })
    }

    /// The record `name`, `None` when absent.
    fn read<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, LedgerError> {
        let path = self.path().join(name);
        let read = self
            .dir
            .read_capped_below(&[], name, RECORD_CAP, "a record over 4 MiB");
        let text = read.map_err(|error| LedgerError::io(&path, "cannot be read", &error))?;
        let Some(text) = text else {
            return Ok(None);
        };
        let corrupt = |why: String| LedgerError::Corrupt {
            path: path.clone(),
            why,
        };
        let record: Record<T> = serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?;
        if record.guard_format != GUARD_FORMAT {
            return Err(corrupt(format!(
                "guard_format {} · this engine reads format {GUARD_FORMAT}",
                record.guard_format
            )));
        }
        if Path::new(&record.root) != self.root {
            return Err(corrupt(format!(
                "it records the project `{}`, not `{}`",
                record.root,
                self.root.display()
            )));
        }
        Ok(Some(record.body))
    }

    /// Write `body` as the record `name`, one new owner-only file renamed into place.
    fn write<T: Serialize>(&self, name: &str, body: &T) -> Result<(), LedgerError> {
        let path = self.path().join(name);
        let record = Record {
            guard_format: GUARD_FORMAT,
            root: self.root.display().to_string(),
            body,
        };
        let mut text = serde_json::to_string_pretty(&record).map_err(|error| LedgerError::Io {
            path: path.clone(),
            why: format!("cannot be written: {error}"),
        })?;
        text.push('\n');
        let written = self.dir.write_atomic(name, &text);
        written.map_err(|error| LedgerError::io(&path, "cannot be written", &error))
    }
}

/// The 32 bytes 64 hex digits spell, `None` for anything else.
fn parse_key(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut key = [0_u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(key)
}

/// The root the guard record at `path` names: `None` when there is no such file.
///
/// # Errors
///
/// [`LedgerError::Io`] when it cannot be read · [`LedgerError::Corrupt`] when it is larger than
/// the record cap, does not parse, or is of another format.
fn named_root(path: &Path) -> Result<Option<PathBuf>, LedgerError> {
    use std::io::Read as _;
    #[derive(Deserialize)]
    struct Named {
        guard_format: u32,
        root: String,
    }
    let corrupt = |why: String| LedgerError::Corrupt {
        path: path.to_path_buf(),
        why,
    };
    let opened = std::fs::File::open(path); // seam-bypass-ok: a guard record, read whole
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(LedgerError::io(path, "cannot be read", &error)),
    };
    let mut text = String::new();
    file.take(RECORD_CAP + 1)
        .read_to_string(&mut text)
        .map_err(|error| LedgerError::io(path, "cannot be read", &error))?;
    if text.len() as u64 > RECORD_CAP {
        return Err(corrupt(format!("larger than {RECORD_CAP} bytes")));
    }
    let named: Named =
        serde_json::from_str(&text).map_err(|error| corrupt(format!("does not parse: {error}")))?;
    if named.guard_format != GUARD_FORMAT {
        return Err(corrupt(format!(
            "guard_format {} · this engine reads format {GUARD_FORMAT}",
            named.guard_format
        )));
    }
    Ok(Some(PathBuf::from(named.root)))
}

/// A record on disk: its format, the project it belongs to, then its body.
#[derive(Serialize, Deserialize)]
struct Record<T> {
    guard_format: u32,
    root: String,
    #[serde(flatten)]
    body: T,
}

/// The body of `held.json`: each held project file by name.
#[derive(Serialize, Deserialize)]
struct Held {
    held: BTreeMap<String, SealRecord>,
}

/// What a guarded name held, as a record: no device, inode or status time, so the same bytes
/// saved again under as many names give the same record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SealRecord {
    /// What was under the name.
    pub kind: SealKind,
    /// The node's own size: a file's length, a link's target path length.
    pub size: u64,
    /// How many names the node had.
    pub names: u64,
    /// Where a symbolic link pointed, as written in it.
    pub target: Option<String>,
    /// The BLAKE3 digest (hex) of the content read through the name, when it could be read.
    pub blake3: Option<String>,
}

/// What was under a guarded name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SealKind {
    /// Nothing, or a folder on the way is not one.
    Absent,
    /// The name could not be looked at.
    Unreadable,
    /// A regular file.
    File,
    /// A symbolic link.
    Link,
    /// A folder.
    Folder,
    /// Another kind of node (a FIFO, a socket, a device).
    Other,
}

impl SealRecord {
    /// A record of `kind` with nothing else known.
    pub(crate) const fn bare(kind: SealKind) -> Self {
        Self {
            kind,
            size: 0,
            names: 0,
            target: None,
            blake3: None,
        }
    }

    /// What `path` holds now.
    #[must_use]
    pub fn of(path: &Path) -> Self {
        crate::guard::seal_record(path)
    }

    /// How the node under the name moved from this record to `now`, in the words a refusal
    /// says it with, or `None` when it is the same kind of node, a link points where it pointed,
    /// and it has no more names. The content is judged apart.
    #[must_use]
    pub fn node_change(&self, now: &Self) -> Option<&'static str> {
        match (self.kind, now.kind) {
            (SealKind::Absent, SealKind::Absent) => None,
            (SealKind::Absent, _) => Some("was created"),
            (_, SealKind::Absent) => Some("was removed"),
            (start, end) if start != end || self.target != now.target => Some("was replaced"),
            _ if now.names > self.names => Some("gained a hard link"),
            _ => None,
        }
    }

    /// Whether the name holds a plain file of its own: a regular file with one name (off unix,
    /// where no name is counted, any regular file), reached through no link.
    fn is_plain(&self) -> bool {
        self.kind == SealKind::File && self.names <= 1 && self.target.is_none()
    }
}

/// Why a guard record could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LedgerError {
    /// A folder on the way to the project's guard folder, or a record in it, could not be
    /// opened, made, read or written.
    #[non_exhaustive]
    Io {
        /// What could not be used.
        path: PathBuf,
        /// What is wrong with it, said after its name (`is not a folder`).
        why: String,
    },
    /// A record is not a record of this project in this format.
    #[non_exhaustive]
    Corrupt {
        /// The record.
        path: PathBuf,
        /// Why.
        why: String,
    },
}

impl LedgerError {
    /// `path` that `doing` failed on with `error` (`cannot be read: …`).
    fn io(path: &Path, doing: &str, error: &std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            why: format!("{doing}: {error}"),
        }
    }
}

impl std::fmt::Display for LedgerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { path, why } => write!(f, "`{}` {why}", path.display()),
            Self::Corrupt { path, why } => {
                write!(f, "`{}` is not a guard record: {why}", path.display())
            }
        }
    }
}

impl std::error::Error for LedgerError {}

/// The refusal of a run that would start while a project file it guards holds what it held when
/// a refused run held it (`NIKA-1713`), or is still not a plain file of its own since, or while
/// its hold cannot be checked, naming the folder or the record and what is wrong with it; `None`
/// otherwise.
#[must_use]
pub fn held_refusal(home: &GuardHome, sealed: &SealedFiles) -> Option<crate::RuntimeError> {
    for (path, shown, now) in sealed.project_files() {
        let detail = match held_now(home, &path, &now) {
            Ok(Standing::Free) => continue,
            Ok(Standing::AsHeld) => format!(
                "`{}` is as it was when a run was refused because it changed: no run starts \
                 while it stays so · review it; once it holds other content, runs start again",
                shown.display()
            ),
            Ok(Standing::NotPlain) => format!(
                "`{}` is held since a run was refused because it changed, and it is not a plain \
                 file of its own (one name, no symbolic link): no run starts until it is one · \
                 make it a plain file, review it, then run again",
                shown.display()
            ),
            Err(error @ LedgerError::Corrupt { .. }) => format!(
                "the hold on `{}` cannot be checked: {} · review that record, then remove it",
                shown.display(),
                home.said(&error)
            ),
            Err(error) => format!(
                "the hold on `{}` cannot be checked: {} · no run that guards this file starts \
                 until its guard folder can be read: fix it, then run again",
                shown.display(),
                home.said(&error)
            ),
        };
        return Some(crate::RuntimeError::GuardedFileChanged { detail });
    }
    None
}

/// Where a project file stands against the hold its folder's guard record keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// No hold refuses it: none is on record, the file is gone, or the hold was lifted.
    Free,
    /// It holds the content it held when the run was refused.
    AsHeld,
    /// It holds other content, but not as a plain file of its own (a symbolic link, one name of
    /// a file that has others, another kind of node): the hold stays until it is one.
    NotPlain,
}

/// Where `file`, holding `now`, stands against the hold of the guard folder of its folder. The
/// hold is lifted, as far as it can be, only once the file is a plain file of its own whose
/// content differs from the held one, so content changed through another name lifts nothing. A
/// file that is gone matches no hold and keeps it; so a guard folder that cannot be reached
/// refuses only a file that holds content.
fn held_now(home: &GuardHome, file: &Path, now: &SealRecord) -> Result<Standing, LedgerError> {
    let Some(parent) = file.parent() else {
        return Ok(Standing::Free);
    };
    if now.kind == SealKind::Absent {
        return Ok(Standing::Free);
    }
    let Some(folder) = home.existing(parent)? else {
        return Ok(Standing::Free);
    };
    let name = nika_vocab::project::FILE_NAME;
    Ok(match folder.held()?.get(name) {
        None => Standing::Free,
        Some(held) if held == now => Standing::AsHeld,
        Some(_) if !now.is_plain() => Standing::NotPlain,
        Some(held) if held.blake3 == now.blake3 => Standing::AsHeld,
        Some(_) => {
            // A lift that cannot be written leaves the hold, which the next run lifts again.
            let _ = lift(&folder, name, now);
            Standing::Free
        }
    })
}

/// Whether a hold of `held` is lifted by a file now holding `now`: a plain file of its own with
/// other content.
fn lifts(held: &SealRecord, now: &SealRecord) -> bool {
    now.is_plain() && held.blake3 != now.blake3
}

/// Remove the hold on `name` under the lock, when `now` still lifts it.
fn lift(folder: &GuardFolder, name: &str, now: &SealRecord) -> Result<(), LedgerError> {
    let _lock = folder.lock()?;
    let mut held = folder.held()?;
    if held.get(name).is_some_and(|held| lifts(held, now)) {
        held.remove(name);
        folder.write_held(held)?;
    }
    Ok(())
}

/// `refusal` with each project file among `breaches` (what `sealed` found) that holds content now
/// held in its folder's guard record; a hold that cannot be written is said at the end of the
/// refusal's detail, the file named as the refusal names it.
#[must_use]
pub fn hold(
    home: Option<&GuardHome>,
    sealed: &SealedFiles,
    breaches: &[Breach],
    refusal: crate::RuntimeError,
) -> crate::RuntimeError {
    let Some(home) = home else {
        return refusal;
    };
    let unheld: Vec<String> = (breaches.iter())
        .filter_map(Breach::held)
        .filter_map(|(file, record)| {
            let failed = record_hold(home, &file, record).err()?;
            Some(format!(
                "the hold on `{}` could not be recorded: {}",
                sealed.shown(&file).display(),
                home.said(&failed)
            ))
        })
        .collect();
    match refusal {
        crate::RuntimeError::GuardedFileChanged { detail } if !unheld.is_empty() => {
            crate::RuntimeError::GuardedFileChanged {
                detail: format!("{detail} · {}", unheld.join(" · ")),
            }
        }
        other => other,
    }
}

/// Hold `file` as `record` in its folder's guard record, under the lock. A record that does not
/// read is replaced.
fn record_hold(home: &GuardHome, file: &Path, record: SealRecord) -> Result<(), LedgerError> {
    let parent = file.parent().unwrap_or(file);
    let folder = home.open(parent)?;
    let _lock = folder.lock()?;
    let mut held = folder.held().unwrap_or_default();
    held.insert(nika_vocab::project::FILE_NAME.to_owned(), record);
    folder.write_held(held)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;
