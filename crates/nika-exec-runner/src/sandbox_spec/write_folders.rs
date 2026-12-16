// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The folders a run's write grants name, made just before a command starts.
//!
//! This first version names and makes none: its tests say what it is to do.

use std::path::Path;

use nika_kernel::process::SandboxSpec;

/// A folder a write grant names that is not made: where the walk from the run
/// root stopped, and what stands there or what kept the folder from being
/// made.
#[derive(Debug)]
pub struct FolderRefusal {
    /// The path the walk stopped at: the folder itself or a folder above it,
    /// under the run root.
    pub path: String,
    /// What stands at `path` (`a symbolic link`, `a file`, `an entry that is
    /// not a folder`, the same folder as a name no write reaches), or what kept
    /// it from being read, judged or made (`not made: …`), worded to follow
    /// "`path` is".
    pub found: String,
}

/// What making the folders a write grant names did.
#[derive(Debug)]
#[non_exhaustive]
pub struct MadeFolders {
    /// Each folder made, parents first, named where it stands once the walk
    /// ends: made whatever comes after it.
    pub made: Vec<String>,
    /// Each folder not made, with why: `a link on the way`, `a path no write
    /// reaches`, or `the run root is not read: …` (the run root then).
    pub not_made: Vec<(String, String)>,
    /// What stopped the making, if anything: the command is not to start.
    pub refused: Option<FolderRefusal>,
}

/// Make each folder the write grants of `spec` name under `root` that does
/// not stand yet, just before a command starts under `spec`. This first
/// version makes none.
#[must_use]
pub fn make_write_folders(root: &Path, spec: &SandboxSpec) -> MadeFolders {
    let _ = (root, spec);
    MadeFolders {
        made: Vec::new(),
        not_made: Vec::new(),
        refused: None,
    }
}

/// The folders the write grants of `spec` name strictly under `root`.
#[cfg(test)]
pub(crate) fn named_folders(_root: &Path, _spec: &SandboxSpec) -> Vec<String> {
    Vec::new()
}

/// Where the walk stands in a test hook: a folder just made, or a folder just
/// held.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkPoint {
    /// `mkdirat` made the folder; it is not opened yet.
    Made,
    /// The folder is held; the next step has not begun.
    Held,
}

/// Test only: what runs at a point of the walk.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
type WalkHook = Box<dyn FnMut(WalkPoint, &Path)>;

/// Test only: run `hook` at each point of the walk. This first version walks
/// nothing.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(crate) fn set_walk_hook(hook: Option<WalkHook>) {
    drop(hook);
}
