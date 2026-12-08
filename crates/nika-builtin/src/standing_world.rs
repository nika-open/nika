// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The handle a runtime holds on the reads of a run under a standing consent record (spec 10,
//! standing consent (b)).
//!
//! The record's door builds one [`StandingWorld`] per run from the record's [`Inventory`] and
//! hands it to the builtin dispatcher and to the runtime: the dispatcher judges every read
//! against it, the runtime lets a gate pass on it ([`StandingWorld::try_pass`]), asks at each
//! wave boundary whether a read found the world changed ([`StandingWorld::changed`]), and gives
//! it the run's own cancel token ([`StandingWorld::stop_with`]), which the latch cancels so that
//! the run's seams stop. The embedder's token is never the one handed here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use nika_types::cancel::CancelCtx;

use crate::standing_reads::{Entry, Mode, StandingReads};

/// The files a standing consent record binds: every file `permits.fs.read` can reach, by its
/// project-relative path, its size and its sha256.
#[derive(Clone, Default)]
pub struct Inventory {
    pub(crate) files: BTreeMap<String, Entry>,
    /// The folders the read reach holds, by project-relative path: a folder the record holds
    /// with no file in it is still one whose listing must agree.
    pub(crate) folders: BTreeSet<String>,
}

impl Inventory {
    /// An empty inventory.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Hold the file at `path` (project-relative) with its size and sha256.
    pub fn insert(&mut self, path: impl Into<String>, len: u64, sha256: [u8; 32]) {
        self.files.insert(path.into(), Entry { len, sha256 });
    }

    /// Hold the file at `path` (project-relative) with the size and sha256 of `bytes`.
    pub fn insert_bytes(&mut self, path: impl Into<String>, bytes: &[u8]) {
        self.files.insert(path.into(), Entry::of(bytes));
    }

    /// Hold the folder at `path` (project-relative).
    pub fn insert_folder(&mut self, path: impl Into<String>) {
        self.folders.insert(path.into());
    }

    /// How many files it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether it holds no file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// Counts only: an inventory's paths and digests never reach a log.
impl std::fmt::Debug for Inventory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inventory")
            .field("files", &self.files.len())
            .field("folders", &self.folders.len())
            .finish()
    }
}

/// A read reach this build cannot compile into a matcher: the record cannot be held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachRefused {
    reason: String,
}

impl std::fmt::Display for ReachRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the read reach cannot be judged: {}", self.reason)
    }
}

impl std::error::Error for ReachRefused {}

/// The reads of one run under a standing consent record (`enforce`) or in witness of one
/// (`witness`, the run a record may later be granted from). Cloning shares the same reads.
#[derive(Clone)]
pub struct StandingWorld {
    reads: Arc<StandingReads>,
}

impl StandingWorld {
    /// The reads of a run a record applies to: rooted at `root`, whose read reach is `reach`
    /// (the effective `permits.fs.read` globs, project-relative), holding `inventory`, and
    /// whose own state files are `state` (never judged).
    ///
    /// # Errors
    ///
    /// A reach glob this build cannot compile.
    pub fn enforce(
        root: PathBuf,
        reach: &[String],
        inventory: Inventory,
        state: impl IntoIterator<Item = String>,
    ) -> Result<Self, ReachRefused> {
        Ok(Self::wrap(Self::reads_of(
            root,
            reach,
            inventory,
            state,
            Mode::Enforce,
        )?))
    }

    /// The reads of a run no record applies to yet, a record may later be granted from: a
    /// difference is recorded ([`Self::reads_matched`]), never refused. Its state starts empty:
    /// each write that lands makes its path the run's own state for every later read, and
    /// `keyer` keys the checksum of its bytes ([`Self::written`]) the way the inventory a
    /// journal holds is keyed.
    ///
    /// # Errors
    ///
    /// A reach glob this build cannot compile.
    pub fn witness(
        root: PathBuf,
        reach: &[String],
        inventory: Inventory,
        keyer: impl Fn(&[u8; 32]) -> [u8; 32] + Send + Sync + 'static,
    ) -> Result<Self, ReachRefused> {
        let reads = Self::reads_of(root, reach, inventory, Vec::new(), Mode::Witness)?;
        Ok(Self::wrap(reads.with_keyer(Arc::new(keyer))))
    }

    fn reads_of(
        root: PathBuf,
        reach: &[String],
        inventory: Inventory,
        state: impl IntoIterator<Item = String>,
        mode: Mode,
    ) -> Result<StandingReads, ReachRefused> {
        let reads =
            StandingReads::new(root, reach, inventory.files, state, mode).map_err(|error| {
                ReachRefused {
                    reason: error.to_string(),
                }
            })?;
        Ok(reads.with_folders(inventory.folders))
    }

    fn wrap(reads: StandingReads) -> Self {
        Self {
            reads: Arc::new(reads),
        }
    }

    /// Whether these reads hold a run to a record ([`Self::enforce`]). A run held to one is
    /// never the run another record is granted from: the record's state paths are read
    /// unjudged, so its reads establish no world.
    #[must_use]
    pub fn holds_a_record(&self) -> bool {
        self.reads.enforces()
    }

    /// Let a gate pass on the record: `true` unless a read before it already found the world
    /// changed, in which case the record does not apply and the gate asks.
    #[must_use]
    pub fn try_pass(&self) -> bool {
        self.reads.try_pass()
    }

    /// Why the run stops, once a read after a gate passed on the record found the world the
    /// record bound changed: the path and the difference, never a file's content.
    #[must_use]
    pub fn changed(&self) -> Option<String> {
        self.reads.halted().map(str::to_owned)
    }

    /// Whether a read after a gate found the world changed ([`Self::changed`], without its
    /// reason).
    #[must_use]
    pub fn has_changed(&self) -> bool {
        self.reads.halted().is_some()
    }

    /// Whether every read so far agreed with the inventory (a witness run).
    #[must_use]
    pub fn reads_matched(&self) -> bool {
        self.reads.reads_matched()
    }

    /// The writes that landed in a witness run, in path order: each path (project-relative,
    /// or as the run spelled it when it climbs or leaves the root) with the keyed checksum of
    /// its bytes at its last landing, in hex; `None` for a path that is not judged.
    #[must_use]
    pub fn written(&self) -> Vec<(String, Option<String>)> {
        (self.reads.written().into_iter())
            .map(|(path, checksum)| {
                (
                    path,
                    checksum.map(|sum| crate::standing_inventory::hex(&sum)),
                )
            })
            .collect()
    }

    /// Hand a cancel token (a run's own): the read that finds the world changed after a gate
    /// cancels every token handed, so that the run's seams stop. A token handed later never
    /// disarms an earlier one, and one handed after the change is cancelled at once.
    pub fn stop_with(&self, run: CancelCtx) {
        self.reads.stop_with(run);
    }

    pub(crate) fn reads(&self) -> &Arc<StandingReads> {
        &self.reads
    }
}

/// Counts only, as the reads print themselves: never a path or a digest.
impl std::fmt::Debug for StandingWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("StandingWorld").field(&self.reads).finish()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn world(stop: &CancelCtx) -> StandingWorld {
        let mut inventory = Inventory::new();
        inventory.insert_bytes("data/notes.txt", b"alpha\n");
        let world = StandingWorld::enforce(
            PathBuf::from("/project"),
            &["data/**".to_owned()],
            inventory,
            Vec::<String>::new(),
        )
        .expect("a reach this build judges");
        world.stop_with(stop.clone());
        world
    }

    #[test]
    fn a_difference_after_the_gate_cancels_the_run_token_and_says_why() {
        let (operator, run) = {
            let operator = CancelCtx::new();
            let run = operator.child();
            (operator, run)
        };
        let world = world(&run);
        assert!(world.try_pass());
        assert!(world.changed().is_none() && !run.is_cancelled());
        let refused = (world.reads()).check_read(std::path::Path::new("data/notes.txt"), b"beta\n");
        assert!(refused.is_err());
        assert!(run.is_cancelled(), "the latch stops the run's seams");
        assert!(!operator.is_cancelled(), "never the embedder's token");
        let why = world.changed().unwrap_or_default();
        assert!(
            why.contains("data/notes.txt") && !why.contains("beta"),
            "{why}"
        );
    }

    #[test]
    fn a_difference_before_the_gate_drops_the_record_and_cancels_nothing() {
        let run = CancelCtx::new();
        let world = world(&run);
        let dropped = (world.reads()).check_read(std::path::Path::new("data/notes.txt"), b"beta\n");
        assert!(dropped.is_ok());
        assert!(!world.try_pass(), "the gate asks");
        assert!(world.changed().is_none() && !run.is_cancelled());
    }

    #[test]
    fn the_handle_prints_counts_only() {
        let world = world(&CancelCtx::new());
        let printed = format!("{world:?} {:?}", Inventory::new());
        assert!(
            !printed.contains("notes") && printed.contains("files"),
            "{printed}"
        );
    }

    #[test]
    fn a_reach_this_build_cannot_judge_is_refused() {
        let refused = StandingWorld::enforce(
            PathBuf::from("/project"),
            &["data/[".to_owned()],
            Inventory::new(),
            Vec::<String>::new(),
        );
        assert!(refused.is_err_and(|error| error.to_string().contains("read reach")));
    }
}
