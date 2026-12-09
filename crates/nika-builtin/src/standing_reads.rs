// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The reads of a run that holds a standing consent record (spec 10, standing consent (b)).
//!
//! A record binds an inventory of every file `permits.fs.read` can reach, each by its size and
//! sha256. Every builtin read goes through [`crate::judged_fs::JudgedFs`], which checks here the
//! bytes it is about to hand the workflow, before any decoding. A read, an existence probe or a
//! listing that disagrees with the inventory is a mismatch:
//!
//! - before a gate has passed on the record, the record is dropped for this run (the state
//!   becomes `Broken`, and the gate asks as it would without a record);
//! - once a gate has passed on it, the read is refused and the run is latched to stop
//!   ([`StandingReads::halted`]): every later builtin call refuses.
//!
//! One atomic state orders the two: a mismatch moves `Open → Broken` and a gate moves
//! `Open → Passed`; every mismatch is therefore either before the pass or after it, never
//! accepted under a record. In witness mode (the run that may later be granted) nothing is
//! refused: a mismatch only clears [`StandingReads::reads_matched`].
//!
//! A read is judged whatever its spelling: a read that reaches the judged view already passed
//! the read boundary, which admits a path on its resolved target, so an alias (a symlinked
//! folder, another letter case) of a held file is judged under its own name and, the record not
//! holding that name, is a mismatch. Existence probes and listings are judged only inside the
//! read reach. The paths the run itself wrote (the record's state paths) are never judged; in
//! witness mode a write that lands with bytes other than the inventory's makes its path the
//! run's own state for the rest of the run, and a write of the inventory's own bytes leaves it
//! judged.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use nika_kernel::io::fs::FsError;
use nika_types::cancel::CancelCtx;
use sha2::{Digest, Sha256};

use crate::BuiltinFailure;

/// How the judged view spells a world-changed refusal inside an `Io` error: its code and why,
/// then ` · `, then the path and what differed.
pub(crate) const WORLD_CHANGED: &str = "NIKA-SEC-010 · approval.world_changed · ";

/// The code a world-changed refusal carries.
pub(crate) const WORLD_CHANGED_CODE: &str = "NIKA-SEC-010";

const OPEN: u8 = 0;
const BROKEN: u8 = 1;
const PASSED: u8 = 2;

/// Whether a mismatch refuses (a record in force) or is only recorded (the run a record may be
/// granted from).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// A record applies to this run: mismatches drop it or stop the run.
    Enforce,
    /// No record applies yet: mismatches are recorded, never refused.
    Witness,
}

/// How a checksum is keyed before a journal holds it (witness only).
pub(crate) type Keyer = std::sync::Arc<dyn Fn(&[u8; 32]) -> [u8; 32] + Send + Sync>;

/// One path a witness run wrote: the keyed checksum of its bytes at its last landing (`None`:
/// not judged), and whether it is the run's own state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Landing {
    pub(crate) checksum: Option<[u8; 32]>,
    /// The path is the run's own state: its reads are no longer judged.
    pub(crate) state: bool,
    /// The path is spelled as the run gave it (it climbs or leaves the root): never a folder
    /// another path lies under.
    spelled: bool,
}

/// One inventoried file: its size and sha256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) len: u64,
    pub(crate) sha256: [u8; 32],
}

impl Entry {
    /// The entry of `bytes`.
    pub(crate) fn of(bytes: &[u8]) -> Self {
        Self {
            len: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            sha256: Sha256::digest(bytes).into(),
        }
    }
}

/// The reads of one run under a standing consent record, or in witness of one.
pub(crate) struct StandingReads {
    root: PathBuf,
    reach: GlobSet,
    /// The reach and the held names compared without case: a volume that folds case opens
    /// another spelling of a held name, and that spelling is judged (and refused) too.
    reach_folded: GlobSet,
    folded: BTreeSet<String>,
    files: BTreeMap<String, Entry>,
    dirs: BTreeSet<String>,
    state: BTreeSet<String>,
    mode: Mode,
    phase: AtomicU8,
    halt: OnceLock<String>,
    /// Every cancel token handed to the latch (the run's own, never the embedder's): the
    /// latch cancels them all, so no token handed later can disarm an earlier one.
    stop: Mutex<Vec<CancelCtx>>,
    matched: AtomicBool,
    /// The run's landed writes, in witness only, by path (project-relative, or as the run
    /// spelled it when it climbs or leaves the root).
    landed: Mutex<BTreeMap<String, Landing>>,
    keyer: Option<Keyer>,
}

/// Whether the read reach `reach` (the effective `permits.fs.read` globs, project-relative) holds
/// `path` (project-relative), matched as the run's reads are, a letter-case spelling included, so
/// it errs towards holding. `None` when a reach glob does not compile. A record that admits agents
/// is not offered where a file the granting run wrote lies inside the reach (spec 10 (l)).
#[must_use]
pub fn reach_holds(reach: &[String], path: &str) -> Option<bool> {
    let mut builder = GlobSetBuilder::new();
    for glob in reach {
        let spelled = glob.strip_prefix("./").unwrap_or(glob);
        let built = GlobBuilder::new(spelled)
            .literal_separator(true)
            .case_insensitive(true)
            .build()
            .ok()?;
        builder.add(built);
    }
    let set = builder.build().ok()?;
    Some(set.is_match(path.strip_prefix("./").unwrap_or(path)))
}

impl StandingReads {
    /// The reads of a run rooted at `root` whose read reach is `reach` (the effective
    /// `permits.fs.read` globs, project-relative), holding `files` (project-relative paths), and
    /// whose own state is `state`.
    ///
    /// # Errors
    ///
    /// A reach glob the matcher cannot compile.
    pub(crate) fn new(
        root: PathBuf,
        reach: &[String],
        files: BTreeMap<String, Entry>,
        state: impl IntoIterator<Item = String>,
        mode: Mode,
    ) -> Result<Self, globset::Error> {
        let (mut builder, mut folded_builder) = (GlobSetBuilder::new(), GlobSetBuilder::new());
        for glob in reach {
            let spelled = glob.strip_prefix("./").unwrap_or(glob);
            builder.add(GlobBuilder::new(spelled).literal_separator(true).build()?);
            folded_builder.add(
                GlobBuilder::new(spelled)
                    .literal_separator(true)
                    .case_insensitive(true)
                    .build()?,
            );
        }
        let state: BTreeSet<String> = state.into_iter().collect();
        let dirs: BTreeSet<String> = (files.keys().chain(state.iter()))
            .flat_map(|file| {
                Path::new(file)
                    .ancestors()
                    .skip(1)
                    .filter(|dir| !dir.as_os_str().is_empty())
                    .map(|dir| dir.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            })
            .collect();
        let folded = (files.keys().chain(dirs.iter()))
            .map(|name| name.to_lowercase())
            .collect();
        Ok(Self {
            root,
            reach: builder.build()?,
            reach_folded: folded_builder.build()?,
            folded,
            files,
            dirs,
            state,
            mode,
            phase: AtomicU8::new(OPEN),
            halt: OnceLock::new(),
            stop: Mutex::new(Vec::new()),
            matched: AtomicBool::new(true),
            landed: Mutex::new(BTreeMap::new()),
            keyer: None,
        })
    }

    /// Hold `folders` too (project-relative): a folder the record holds with no file in it.
    #[must_use]
    pub(crate) fn with_folders(mut self, folders: impl IntoIterator<Item = String>) -> Self {
        for folder in folders {
            self.folded.insert(folder.to_lowercase());
            self.dirs.insert(folder);
        }
        self
    }

    /// Let a gate pass on the record: `true` unless a mismatch already dropped it. A second gate
    /// finds the record passed and passes too.
    pub(crate) fn try_pass(&self) -> bool {
        match (self.phase).compare_exchange(OPEN, PASSED, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) | Err(PASSED) => true,
            Err(_) => false,
        }
    }

    /// Hand a cancel token the latch cancels: every token handed is kept and cancelled with
    /// the others, and one handed once the run is latched is cancelled at once (read under the
    /// same lock the latch cancels under, so no token slips between the two).
    pub(crate) fn stop_with(&self, run: CancelCtx) {
        let Ok(mut tokens) = self.stop.lock() else {
            // A poisoned lock cannot keep the token: it stops at once (fail closed).
            run.cancel();
            return;
        };
        if self.halted().is_some() {
            run.cancel();
        }
        tokens.push(run);
    }

    /// Cancel every token handed, once the latch is set.
    fn stop_every_token(&self) {
        // A poisoned lock still holds the tokens: they stop all the same (fail closed).
        let tokens = self
            .stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tokens.iter().for_each(CancelCtx::cancel);
    }

    /// Why the run is latched to stop, once a mismatch was found after a gate passed.
    pub(crate) fn halted(&self) -> Option<&str> {
        self.halt.get().map(String::as_str)
    }

    /// The refusal every builtin call answers once the run is latched.
    pub(crate) fn halt_refusal(&self) -> Option<BuiltinFailure> {
        self.halted().map(|why| {
            BuiltinFailure::new(
                WORLD_CHANGED_CODE,
                format!(
                    "approval.world_changed · {why} · a standing consent record let a gate through \
                     and the world it bound changed since: the run stops here"
                ),
            )
        })
    }

    /// Whether a record is in force on these reads, rather than witnessed for a later one.
    pub(crate) fn enforces(&self) -> bool {
        self.mode == Mode::Enforce
    }

    /// Whether every judged read so far agreed with the inventory (witness mode).
    pub(crate) fn reads_matched(&self) -> bool {
        self.matched.load(Ordering::Acquire)
    }

    /// Key the checksums of landed writes with `keyer` (witness only).
    pub(crate) fn with_keyer(mut self, keyer: Keyer) -> Self {
        self.keyer = Some(keyer);
        self
    }

    /// A write landed at `path` with `bytes` (`None`: its bytes are not known); in witness only.
    ///
    /// Bytes equal to the inventory's leave the path judged, and its checksum is the
    /// inventory's. Other bytes make it the run's own state for the rest of the run. A path that
    /// was state and lands back on the inventory's bytes is kept unjudged: some of its reads went
    /// unjudged, so no record may bind it. A path that climbs (`..`) or lies outside the root is
    /// kept under its spelling, unjudged.
    pub(crate) fn landed(&self, path: &Path, bytes: Option<&[u8]>) {
        if self.mode != Mode::Witness {
            return;
        }
        let climbs = path.components().any(|part| part == Component::ParentDir);
        let Some(rel) = self.rel(path).filter(|rel| !climbs && !rel.is_empty()) else {
            let spelled = Landing {
                checksum: None,
                state: true,
                spelled: true,
            };
            self.landed_lock()
                .insert(path.to_string_lossy().into_owned(), spelled);
            return;
        };
        let sha: Option<[u8; 32]> = bytes.map(|bytes| Sha256::digest(bytes).into());
        let held = sha.is_some() && sha == self.files.get(&rel).map(|entry| entry.sha256);
        let mut landed = self.landed_lock();
        let was_state = landed.get(&rel).is_some_and(|landing| landing.state);
        let keyed = sha.and_then(|sha| self.keyer.as_ref().map(|keyer| keyer(&sha)));
        let landing = match (held, was_state) {
            (true, false) => Landing {
                checksum: keyed,
                state: false,
                spelled: false,
            },
            (true, true) => Landing {
                checksum: None,
                state: true,
                spelled: false,
            },
            (false, _) => Landing {
                checksum: keyed,
                state: true,
                spelled: false,
            },
        };
        landed.insert(rel, landing);
    }

    /// The landed writes, each path with the keyed checksum of its bytes at its last landing
    /// (`None`: not judged).
    pub(crate) fn written(&self) -> BTreeMap<String, Option<[u8; 32]>> {
        (self.landed_lock().iter())
            .map(|(path, landing)| (path.clone(), landing.checksum))
            .collect()
    }

    fn landed_lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Landing>> {
        self.landed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether `rel` is the run's own state, never judged: a state path, or in witness a landed
    /// write, or a folder the admission did not hold above one.
    fn is_state(&self, rel: &str) -> bool {
        if self.state.contains(rel) {
            return true;
        }
        if self.mode != Mode::Witness || rel.is_empty() {
            return false;
        }
        let landed = self.landed_lock();
        landed.get(rel).is_some_and(|landing| landing.state)
            || (!self.dirs.contains(rel)
                && !self.files.contains_key(rel)
                && landed.iter().any(|(path, landing)| {
                    landing.state
                        && !landing.spelled
                        && under(path, rel).is_some_and(|tail| !tail.is_empty())
                }))
    }

    /// Whether the record was dropped by a mismatch before any gate passed on it.
    #[cfg(test)]
    pub(crate) fn is_broken(&self) -> bool {
        self.phase.load(Ordering::Acquire) == BROKEN
    }

    /// The refusal of every judged operation once the run is latched.
    pub(crate) fn refuse_if_halted(&self) -> Result<(), FsError> {
        match self.halted() {
            Some(why) => Err(FsError::Io {
                reason: format!("{WORLD_CHANGED}{why}"),
            }),
            None => Ok(()),
        }
    }

    /// A read form this build does not judge: fail closed.
    pub(crate) fn unknown_read(&self, path: &Path) -> Result<(), FsError> {
        self.mismatch(path, "a read this build does not judge")
    }

    /// A read that failed (not found, refused at open or by the boundary, any other error): a file
    /// or a folder the record holds that cannot be read is a difference; a path the record does
    /// not hold that cannot be read agrees with it (there is nothing there for the record
    /// either). A transient failure on a held file (a descriptor limit under a wide fan-out, say)
    /// is a difference too: after a gate it stops a run whose world did not change. Fail closed,
    /// by choice.
    pub(crate) fn check_failed(&self, path: &Path) -> Result<(), FsError> {
        let Some(rel) = self.read_path(path) else {
            return Ok(());
        };
        if self.files.contains_key(&rel) || self.dirs.contains(&rel) {
            self.mismatch(path, "a file or folder the record holds cannot be read")
        } else {
            Ok(())
        }
    }

    /// The bytes a read is about to hand the workflow.
    pub(crate) fn check_read(&self, path: &Path, bytes: &[u8]) -> Result<(), FsError> {
        let Some(rel) = self.read_path(path) else {
            return Ok(());
        };
        match self.files.get(&rel) {
            Some(entry) if *entry == Entry::of(bytes) => Ok(()),
            Some(_) => self.mismatch(path, "its bytes differ from the record's"),
            None => self.mismatch(path, "the record holds no such file"),
        }
    }

    /// A bounded read that found the file larger than its limit: only its size reached the
    /// workflow.
    pub(crate) fn check_over(&self, path: &Path, len: u64) -> Result<(), FsError> {
        let Some(rel) = self.read_path(path) else {
            return Ok(());
        };
        match self.files.get(&rel) {
            // The size the open handle reported; a file that grew while read reports what the
            // read met, which differs, and so is a mismatch, as it should be.
            Some(entry) if len == entry.len => Ok(()),
            Some(_) => self.mismatch(path, "its size differs from the record's"),
            None => self.mismatch(path, "the record holds no such file"),
        }
    }

    /// An existence probe (`exists`, `metadata`, `canonicalize`) and what it found.
    pub(crate) fn check_exists(&self, path: &Path, exists: bool) -> Result<(), FsError> {
        let Some(rel) = self.judged_path(path) else {
            return Ok(());
        };
        if is_engine_folder(&rel) {
            return Ok(());
        }
        let known = rel.is_empty() || self.files.contains_key(&rel) || self.dirs.contains(&rel);
        if known == exists {
            Ok(())
        } else if exists {
            self.mismatch(path, "the record holds no such file")
        } else {
            self.mismatch(path, "a file the record holds is gone")
        }
    }

    /// A directory listing: exactly the direct children the inventory holds under `dir`.
    pub(crate) fn check_listing(&self, dir: &Path, entries: &[PathBuf]) -> Result<(), FsError> {
        let Some(dir_rel) = self.judged_path(dir) else {
            return Ok(());
        };
        let listed: BTreeSet<String> = entries
            .iter()
            .filter_map(|entry| self.rel(entry).or_else(|| self.rel(&dir.join(entry))))
            .filter(|rel| !self.is_state(rel) && !is_engine_folder(rel))
            .collect();
        let held: BTreeSet<String> = (self.files.keys().chain(self.dirs.iter()))
            .filter(|rel| parent_of(rel) == dir_rel && !self.is_state(rel))
            .cloned()
            .collect();
        if listed == held {
            Ok(())
        } else {
            self.mismatch(dir, "its listing differs from the record's")
        }
    }

    /// A glob's matches under `root`: exactly the inventoried files the same pattern matches.
    pub(crate) fn check_glob(
        &self,
        root: &Path,
        pattern: &str,
        matches: &[PathBuf],
    ) -> Result<(), FsError> {
        let Some(root_rel) = self.judged_path(root) else {
            return Ok(());
        };
        let Ok(glob) = globset::GlobBuilder::new(pattern)
            .literal_separator(true)
            .build()
        else {
            // A pattern this matcher cannot read is a walk this build cannot judge.
            return self.unknown_read(root);
        };
        let compiled = glob.compile_matcher();
        let found: BTreeSet<String> = matches
            .iter()
            .filter_map(|m| self.rel(m).or_else(|| self.rel(&root.join(m))))
            .filter(|rel| self.files.contains_key(rel) || !self.dirs.contains(rel))
            .filter(|rel| !self.is_state(rel))
            .collect();
        // The walker never enters a hidden directory (a `.`-prefixed name): a held file below one
        // is never a match.
        let held: BTreeSet<String> = (self.files.keys())
            .filter(|rel| !self.is_state(rel))
            .filter(|rel| {
                under(rel, &root_rel).is_some_and(|tail| {
                    !below_a_hidden_directory(tail) && compiled.is_match(Path::new(tail))
                })
            })
            .cloned()
            .collect();
        if found.is_subset(&held) && held.is_subset(&found) {
            Ok(())
        } else {
            self.mismatch(root, "its matches differ from the record's")
        }
    }

    /// The project-relative path a READ is judged under, or `None` for one the run itself wrote.
    /// Every other read is judged, whatever its spelling: it already passed the read boundary.
    fn read_path(&self, path: &Path) -> Option<String> {
        let rel = self.rel(path).unwrap_or_else(|| OUTSIDE.to_owned());
        (!self.is_state(&rel)).then_some(rel)
    }

    /// The project-relative path a PROBE or a listing is judged under, or `None` when it is not
    /// judged: one the run itself wrote, or one outside the read reach (outside the root is
    /// judged, and is a mismatch: the record binds no file there).
    fn judged_path(&self, path: &Path) -> Option<String> {
        let rel = self.rel(path).unwrap_or_else(|| OUTSIDE.to_owned());
        if self.is_state(&rel) {
            return None;
        }
        let reached = rel == OUTSIDE
            || rel.is_empty()
            || self.reach.is_match(Path::new(&rel))
            || self.reach_folded.is_match(Path::new(&rel))
            || self.dirs.contains(&rel)
            || self.files.contains_key(&rel)
            || self.folded.contains(&rel.to_lowercase());
        reached.then_some(rel)
    }

    /// `path` relative to the root, lexically: the root stripped, `.` dropped, `..` resolved.
    /// `None` outside the root.
    fn rel(&self, path: &Path) -> Option<String> {
        let tail = if path.is_absolute() {
            path.strip_prefix(&self.root).ok()?
        } else {
            path
        };
        let mut parts: Vec<String> = Vec::new();
        for component in tail.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    parts.pop()?;
                }
                Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
                Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        Some(parts.join("/"))
    }

    /// A disagreement with the inventory: recorded in witness mode; before a pass, the record is
    /// dropped; after one, the read is refused and the run latched to stop.
    fn mismatch(&self, path: &Path, why: &str) -> Result<(), FsError> {
        if self.mode == Mode::Witness {
            self.matched.store(false, Ordering::Release);
            return Ok(());
        }
        match (self.phase).compare_exchange(OPEN, BROKEN, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) | Err(BROKEN) => Ok(()),
            Err(_) => {
                let said = format!("`{}`: {why}", path.display());
                let _ = self.halt.set(said.clone());
                // The run's seams stop with it: no task, attempt or item starts after this read.
                self.stop_every_token();
                Err(FsError::Io {
                    reason: format!("{WORLD_CHANGED}{said}"),
                })
            }
        }
    }
}

/// Counts only: an inventory's paths and digests never reach a log.
impl std::fmt::Debug for StandingReads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StandingReads")
            .field("files", &self.files.len())
            .field("dirs", &self.dirs.len())
            .field("state", &self.state.len())
            .field("mode", &self.mode)
            .field("phase", &self.phase.load(Ordering::Acquire))
            .field("halted", &self.halt.get().is_some())
            .finish_non_exhaustive()
    }
}

/// The engine's own folder at the project root: its state, never a part of the world a record
/// binds. Neither the inventory nor a listing of the root counts it; a read below it is judged.
pub(crate) fn is_engine_folder(rel: &str) -> bool {
    rel == ".nika"
}

/// The name a path outside the root is judged under (never a project-relative path).
const OUTSIDE: &str = "\0outside";

/// The directory part of a project-relative path (`""` at the root).
fn parent_of(rel: &str) -> String {
    Path::new(rel)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Whether a path below a walk root passes through a hidden directory (any component but the
/// last starting with `.`), which the walker never enters.
fn below_a_hidden_directory(tail: &str) -> bool {
    let mut parts: Vec<&str> = tail.split('/').collect();
    parts.pop();
    parts.iter().any(|part| part.starts_with('.'))
}

/// `rel` below `dir`, as the rest of its path (`dir` `""` is the root).
fn under<'a>(rel: &'a str, dir: &str) -> Option<&'a str> {
    if dir.is_empty() {
        return Some(rel);
    }
    rel.strip_prefix(dir)?.strip_prefix('/')
}

/// A world-changed refusal the judged view carried inside an `Io` error, back under its code.
pub(crate) fn world_changed_refusal(error: &FsError) -> Option<BuiltinFailure> {
    let FsError::Io { reason } = error else {
        return None;
    };
    let message = reason.strip_prefix("NIKA-SEC-010 · ")?;
    message
        .starts_with("approval.world_changed")
        .then(|| BuiltinFailure::new(WORLD_CHANGED_CODE, message))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
