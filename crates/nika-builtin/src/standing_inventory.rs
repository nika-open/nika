// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The inventory a standing consent record binds (spec 10, standing consent (b)): every file
//! the read reach can reach, with a checksum each, and the folders it holds.
//!
//! The walk judges paths the way the judged reads do ([`crate::standing_reads`]): globs over
//! project-relative paths with `*` never crossing a `/`, hidden folders never entered, links
//! never followed (a link is not held, so a read through one is a difference). A withheld
//! credential store is left out: its read is refused by design, and a held file that cannot
//! be read would be a difference on every walk. Past its bounds the walk is refused whole,
//! never cut: a record cannot bind a world it did not see entirely.

use std::path::Path;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use nika_fs::{ContainedRead, OwnedDir};
use sha2::{Digest, Sha256};

use crate::permits::WithheldFile;
use crate::standing_reads::{Entry, is_engine_folder};
use crate::standing_world::Inventory;

/// How far an inventory may reach before it is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct InventoryBounds {
    /// The most files it holds.
    pub files: usize,
    /// The most bytes its files hold together.
    pub bytes: u64,
    /// The most entries the walk lists, held or not.
    pub visited: usize,
}

impl InventoryBounds {
    /// Bounds of at most `files` files, `bytes` bytes and `visited` listed entries.
    #[must_use]
    pub const fn new(files: usize, bytes: u64, visited: usize) -> Self {
        Self {
            files,
            bytes,
            visited,
        }
    }
}

impl Default for InventoryBounds {
    fn default() -> Self {
        Self::new(10_000, 256 * 1024 * 1024, 200_000)
    }
}

/// Why no inventory was made: the world cannot be bound, so no record can apply to it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum InventoryRefused {
    /// The reach holds more than the bounds allow.
    TooLarge {
        /// What was over: `files`, `bytes` or `visited`.
        over: &'static str,
    },
    /// A folder of the reach could not be listed, or a held file could not be read.
    Unreadable {
        /// Its project-relative path.
        path: String,
        /// Why.
        why: String,
    },
    /// A reach glob this build cannot compile.
    Reach(String),
}

impl std::fmt::Display for InventoryRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge { over } => write!(f, "the read reach is over its bound of {over}"),
            Self::Unreadable { path, why } => write!(f, "`{path}` cannot be read: {why}"),
            Self::Reach(why) => write!(f, "the read reach cannot be judged: {why}"),
        }
    }
}

impl std::error::Error for InventoryRefused {}

/// What a walk leaves out: the credential stores the run withholds, and the files the
/// granting run itself wrote (by project-relative path).
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct LeftOut<'a> {
    /// The withheld credential stores.
    pub withheld: &'a [WithheldFile],
    /// The files the granting run wrote.
    pub state: &'a [String],
}

impl<'a> LeftOut<'a> {
    /// Leave out the stores `withheld` and the files `state`.
    #[must_use]
    pub const fn new(withheld: &'a [WithheldFile], state: &'a [String]) -> Self {
        Self { withheld, state }
    }
}

impl Inventory {
    /// The inventory of every file and folder under `root` (canonical) that `reach` (the
    /// effective `permits.fs.read` globs, project-relative) can reach, what `left_out` names
    /// left out. A glob reaching outside the root holds nothing here: a read there is a file
    /// the record does not hold. A hidden folder is held when the reach names it, never entered
    /// unless the reach starts in it. Nothing is read through a link.
    ///
    /// # Errors
    ///
    /// [`InventoryRefused`] when the reach is over `bounds`, a folder of it cannot be listed, a
    /// held file cannot be read, or a glob cannot be compiled.
    pub fn walk(
        root: &Path,
        reach: &[String],
        left_out: LeftOut<'_>,
        bounds: InventoryBounds,
    ) -> Result<Self, InventoryRefused> {
        let reach: Vec<String> = (reach.iter())
            .map(|glob| glob.strip_prefix("./").unwrap_or(glob).to_owned())
            .filter(|glob| !nika_cap::path_leaves_workspace(glob))
            .collect();
        let globs = reach_set(&reach)?;
        let project = OwnedDir::open(root).map_err(|e| unreadable("", &e.to_string()))?;
        let mut walk = Walk {
            root,
            globs: &globs,
            left_out,
            bounds,
            inventory: Self::default(),
            bytes: 0,
            visited: 0,
        };
        for start in walk_starts(&reach) {
            walk.start(&project, &start)?;
        }
        Ok(walk.inventory)
    }

    /// The same inventory without the files `state` names and the folders that hold them: the
    /// granting run's own state, left out of what a record binds.
    #[must_use]
    pub fn without_state(&self, state: &[String]) -> Self {
        let mut kept = self.clone();
        for path in state {
            kept.files.remove(path);
            for folder in Path::new(path).ancestors().skip(1) {
                kept.folders.remove(folder.to_string_lossy().as_ref());
            }
        }
        kept
    }

    /// The sha256 of the inventory, in one canonical listing where each field is prefixed with
    /// its length: each file by path, size and checksum, then each folder by path.
    #[must_use]
    pub fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        let mut field = |bytes: &[u8]| {
            hasher.update(format!("{}:", bytes.len()).as_bytes());
            hasher.update(bytes);
        };
        for (path, entry) in &self.files {
            field(b"f");
            field(path.as_bytes());
            field(entry.len.to_string().as_bytes());
            field(hex(&entry.sha256).as_bytes());
        }
        for folder in &self.folders {
            field(b"d");
            field(folder.as_bytes());
        }
        hex(&hasher.finalize())
    }

    /// Each held file, in path order: its project-relative path, size and sha256 (hex).
    pub fn files(&self) -> impl Iterator<Item = (&str, u64, String)> {
        (self.files.iter()).map(|(path, entry)| (path.as_str(), entry.len, hex(&entry.sha256)))
    }

    /// Each held folder, in path order.
    pub fn folders(&self) -> impl Iterator<Item = &str> {
        self.folders.iter().map(String::as_str)
    }
}

/// One walk under its bounds.
struct Walk<'a> {
    root: &'a Path,
    globs: &'a GlobSet,
    left_out: LeftOut<'a>,
    bounds: InventoryBounds,
    inventory: Inventory,
    bytes: u64,
    visited: usize,
}

impl Walk<'_> {
    /// Walk one start: a folder walked whole, or one exact path.
    fn start(&mut self, project: &OwnedDir, start: &Start) -> Result<(), InventoryRefused> {
        let parts: Vec<&str> = start.path.split('/').filter(|p| !p.is_empty()).collect();
        // A reach that starts inside the engine's own folder holds nothing there, whatever its
        // spelling's letter case (spec 10, standing consent (b)): a read of it never passes.
        if parts
            .first()
            .is_some_and(|first| first.eq_ignore_ascii_case(".nika"))
        {
            return Ok(());
        }
        if !start.exact {
            // A start that does not open (absent, a link, another node) holds nothing.
            let Ok(folder) = project.open_below(&parts) else {
                return Ok(());
            };
            return self.folder(&folder, &start.path, true);
        }
        let Some((name, parent)) = parts.split_last() else {
            return Ok(());
        };
        let Ok(parent) = project.open_below(parent) else {
            return Ok(());
        };
        if let Ok(folder) = parent.open_below(&[*name]) {
            return self.folder(&folder, &start.path, false);
        }
        self.file(&parent, name, &start.path)
    }

    /// Hold the folder `rel` when the reach names it, then walk its entries when `enter`.
    fn folder(&mut self, at: &OwnedDir, rel: &str, enter: bool) -> Result<(), InventoryRefused> {
        if !rel.is_empty() && self.globs.is_match(rel) && !self.holds_state(rel) {
            self.inventory.folders.insert(rel.to_owned());
        }
        if !enter {
            return Ok(());
        }
        let room = self.bounds.visited.saturating_sub(self.visited);
        let names = at.names_up_to(room.saturating_add(1));
        let mut names = names.map_err(|e| unreadable(rel, &e.to_string()))?;
        if names.len() > room {
            return Err(InventoryRefused::TooLarge { over: "visited" });
        }
        self.visited += names.len();
        names.sort();
        for name in names {
            let child = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            // The engine's own folder is its state, never a part of the world: at the root, and
            // wherever a folder of that name sits (the operator's `~/.nika` under a wide root),
            // in any ASCII letter case.
            if is_engine_folder(&child) || name.eq_ignore_ascii_case(".nika") {
                continue;
            }
            // A folder opens without following a link. A file, another node or a link is judged
            // as a file, where a link or another node is not held. A folder that cannot be
            // opened refuses the inventory, unless it is hidden: never a silent cut.
            match at.open_below(&[&name]) {
                Ok(inner) => self.folder(&inner, &child, !name.starts_with('.'))?,
                Err(error) if OwnedDir::not_a_folder(&error) => self.file(at, &name, &child)?,
                Err(_) if name.starts_with('.') => {}
                Err(error) => return Err(unreadable(&child, &error.to_string())),
            }
        }
        Ok(())
    }

    /// Hold the file `rel` (`name` in `at`) when the reach names it and nothing leaves it out.
    /// A link or another node is not held; a file that cannot be read refuses the inventory,
    /// unless it is hidden.
    fn file(&mut self, at: &OwnedDir, name: &str, rel: &str) -> Result<(), InventoryRefused> {
        if !self.globs.is_match(rel) || self.left_out.state.iter().any(|path| path == rel) {
            return Ok(());
        }
        let full = self.root.join(rel);
        if (self.left_out.withheld.iter()).any(|store| store.is_reached_by(&full)) {
            return Ok(());
        }
        let room = self.bounds.bytes.saturating_sub(self.bytes);
        let bytes = match at.read_contained(Path::new(name), room.saturating_add(1)) {
            Ok(bytes) => bytes,
            Err(ContainedRead::Linked | ContainedRead::NotRegular) => return Ok(()),
            Err(_) if name.starts_with('.') => return Ok(()),
            Err(_) => return Err(unreadable(rel, "missing or unreadable")),
        };
        if self.inventory.files.len() >= self.bounds.files {
            return Err(InventoryRefused::TooLarge { over: "files" });
        }
        let entry = Entry::of(&bytes);
        if entry.len > room {
            return Err(InventoryRefused::TooLarge { over: "bytes" });
        }
        self.bytes = self.bytes.saturating_add(entry.len);
        self.inventory.files.insert(rel.to_owned(), entry);
        Ok(())
    }

    /// Whether the folder `rel` holds one of the granting run's own files.
    fn holds_state(&self, rel: &str) -> bool {
        let prefix = format!("{rel}/");
        self.left_out
            .state
            .iter()
            .any(|path| path.starts_with(&prefix))
    }
}

/// The reach compiled the way the judged reads compile it.
fn reach_set(reach: &[String]) -> Result<GlobSet, InventoryRefused> {
    let mut builder = GlobSetBuilder::new();
    for glob in reach {
        let compiled = GlobBuilder::new(glob).literal_separator(true).build();
        builder.add(compiled.map_err(|e| InventoryRefused::Reach(e.to_string()))?);
    }
    builder
        .build()
        .map_err(|e| InventoryRefused::Reach(e.to_string()))
}

/// Where a walk starts: a folder walked whole, or one exact path (a glob with no wildcard).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Start {
    path: String,
    exact: bool,
}

/// Each glob's start: a glob with no wildcard is its own exact path, another starts at its
/// literal folder prefix. A start below a folder start is dropped, unless the way to it
/// enters a hidden folder, which the walk from above does not enter.
fn walk_starts(reach: &[String]) -> Vec<Start> {
    let wild = |part: &str| part.contains(['*', '?', '[', '{']);
    let mut starts: Vec<Start> = reach
        .iter()
        .map(|glob| {
            let parts: Vec<&str> = glob
                .split('/')
                .filter(|p| !p.is_empty() && *p != ".")
                .collect();
            if !parts.iter().any(|part| wild(part)) {
                return Start {
                    path: parts.join("/"),
                    exact: true,
                };
            }
            let literal: Vec<&str> = parts
                .iter()
                .copied()
                .take_while(|part| !wild(part))
                .collect();
            Start {
                path: literal.join("/"),
                exact: false,
            }
        })
        .collect();
    starts.sort_by(|a, b| (a.path.as_str(), a.exact).cmp(&(b.path.as_str(), b.exact)));
    starts.dedup();
    let mut kept: Vec<Start> = Vec::new();
    for start in starts {
        let below = kept.iter().filter(|k| !k.exact).any(|k| {
            let rest = if k.path.is_empty() {
                Some(start.path.as_str())
            } else {
                (start.path.strip_prefix(k.path.as_str())).and_then(|r| r.strip_prefix('/'))
            };
            // An exact start is a file: only the folders on its way count.
            let folders = |rest: &str| {
                let parts: Vec<&str> = rest.split('/').collect();
                let way = if start.exact {
                    parts.len().saturating_sub(1)
                } else {
                    parts.len()
                };
                !parts.iter().take(way).any(|part| part.starts_with('.'))
            };
            rest.is_some_and(folders)
        });
        if !below {
            kept.push(start);
        }
    }
    kept
}

fn unreadable(rel: &str, why: &str) -> InventoryRefused {
    InventoryRefused::Unreadable {
        path: rel.to_owned(),
        why: why.to_owned(),
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
