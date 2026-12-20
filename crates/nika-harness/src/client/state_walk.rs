// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The state folders a search reaches, found on disk.
//!
//! A search (Grep, Glob) reads every folder under its root, and a nested project's state folder
//! (`sub/.nika/state`) is one the permits keep apart: its text never shows it, so the client
//! looks. Each root a search ask names is a literal path (a folder named `[id]` is that folder:
//! the client cut a search's own glob to its literal prefix before), walked without following
//! links; every folder named `.nika` (in any letter case) under it is the state folder it holds,
//! judged beside the roots as `<folder>/state`, and the walk goes on through the `.nika` folder's
//! other folders (a project may sit inside one), never into its `state`. The walk is bounded: past
//! [`MAX_ENTRIES`] entries, or when it does not answer within the session's deadline, the
//! subtree is not looked through, and the agent is told to name a narrower path. A folder that
//! cannot be listed is one the search cannot read either, and is passed by.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use nika_types::access::HARNESS_UNRESOLVED_PATH;

use super::walk::{Reach, Walked, Walks};

/// The most entries one search's walk looks through.
const MAX_ENTRIES: usize = 20_000;

/// The state folders (`<folder>/state`, root-relative inside the session `root`, absolute
/// outside) found under the search `locations`, as anchored; `Err` says why the subtree could
/// not be looked through, with how to ask again.
pub(super) async fn found(
    locations: &[String],
    root: &Path,
    walks: &mut Walks,
) -> Result<Vec<String>, String> {
    let roots: Vec<String> = (locations.iter())
        .filter(|path| !path.starts_with(HARNESS_UNRESOLVED_PATH))
        .cloned()
        .collect();
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    let root = root.to_path_buf();
    match walks
        .run(Reach::Named, move || found_now(&roots, &root, MAX_ENTRIES))
        .await
    {
        Walked::Done(found) => found,
        Walked::Late | Walked::Failed | Walked::Skipped(_) => Err(
            "names a folder Nika could not look through in time for state folders: name a \
             narrower `path`"
                .to_owned(),
        ),
    }
}

/// [`found`]'s filesystem half, looking through at most `max` entries.
fn found_now(roots: &[String], root: &Path, max: usize) -> Result<Vec<String>, String> {
    let mut seen = 0_usize;
    let mut out = Vec::new();
    for named in roots {
        let start = if Path::new(named).is_absolute() {
            PathBuf::from(named)
        } else {
            root.join(named)
        };
        let nika = is_nika(&start);
        let mut queue = VecDeque::from([(start, nika)]);
        while let Some((folder, in_nika)) = queue.pop_front() {
            // A file, a missing path or a folder that cannot be listed holds nothing to read.
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                seen += 1;
                if seen > max {
                    // The folder is named by no path: a path is the seat's own text.
                    return Err(format!(
                        "names a folder with more than {max} entries under its search root, too \
                         many to look through for state folders: name a narrower `path`"
                    ));
                }
                // Never through a link: the search tools do not follow one either.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if !kind.is_dir() {
                    continue;
                }
                let name = folded(&entry.file_name().to_string_lossy());
                // A `.nika` folder's `state` is judged whole already; its other folders may
                // hold a project of their own.
                if in_nika && name == "state" {
                    continue;
                }
                let path = entry.path();
                let nika = name == ".nika";
                if nika {
                    let state = shown(&path.join("state"), root);
                    if !out.contains(&state) {
                        out.push(state);
                    }
                }
                queue.push_back((path, nika));
            }
        }
    }
    Ok(out)
}

/// `name` in the letter case a state folder is read in.
fn folded(name: &str) -> String {
    name.to_lowercase()
}

/// Whether `path` names a `.nika` folder itself.
fn is_nika(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| folded(&name.to_string_lossy()) == ".nika")
}

/// `path` as a search location: relative to the session `root` inside it, absolute outside.
fn shown(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).map_or_else(
        |_| path.to_string_lossy().into_owned(),
        |inside| inside.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    /// A temporary project, removed when dropped.
    struct Project(PathBuf);
    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn project(name: &str, folders: &[&str]) -> Project {
        let root =
            std::env::temp_dir().join(format!("nika-state-walk-{}-{name}", std::process::id()));
        for folder in folders {
            std::fs::create_dir_all(root.join(folder)).expect("a folder");
        }
        Project(root)
    }

    /// Every `.nika` folder under each root is found, in any letter case, once, and a root cut
    /// at its first wildcard is walked from its literal prefix; a plain subtree holds none.
    #[test]
    fn every_state_folder_under_a_root_is_found() {
        let at = project(
            "found",
            &[
                "sub/a/.nika/state",
                "sub/b/.NIKA",
                "docs/api",
                ".nika/state",
            ],
        );
        let roots = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        let mut sub = found_now(&roots(&["sub"]), &at.0, 100).expect("looked through");
        sub.sort();
        assert_eq!(sub, ["sub/a/.nika/state", "sub/b/.NIKA/state"]);
        assert_eq!(found_now(&roots(&["docs"]), &at.0, 100), Ok(Vec::new()));
        assert_eq!(
            found_now(&roots(&["docs/api/x.md"]), &at.0, 100),
            Ok(Vec::new())
        );
        assert_eq!(found_now(&roots(&["missing"]), &at.0, 100), Ok(Vec::new()));
        let everything = found_now(&roots(&["."]), &at.0, 100).expect("looked through");
        assert!(
            everything.contains(&".nika/state".to_owned()),
            "{everything:?}"
        );
        assert_eq!(everything.len(), 3, "{everything:?}");
    }

    /// A folder whose name holds brackets is walked as its name, and every `.nika` folder is
    /// looked through past its own `state` (whose whole subtree is judged already): a project
    /// nested inside a `.nika` folder is found too.
    #[test]
    fn a_bracketed_folder_and_a_project_inside_a_nika_folder_are_found() {
        let at = project(
            "literal",
            &[
                "web/[id]/.nika/state",
                "[x]/.nika/state",
                "[y]/plain",
                ".nika/state/run",
                ".nika/x/.nika/state",
            ],
        );
        let walked = |root: &str| {
            let mut found = found_now(&[root.to_owned()], &at.0, 100).expect("looked through");
            found.sort();
            found
        };
        assert_eq!(walked("[x]"), ["[x]/.nika/state"]);
        assert_eq!(walked("[y]"), Vec::<String>::new());
        assert_eq!(walked("web/[id]"), ["web/[id]/.nika/state"]);
        assert_eq!(walked(".nika"), [".nika/x/.nika/state"]);
        assert_eq!(
            walked("."),
            [
                ".nika/state",
                ".nika/x/.nika/state",
                "[x]/.nika/state",
                "web/[id]/.nika/state"
            ]
        );
    }

    /// Past the bound, the subtree is not looked through: the agent is told to narrow it, its
    /// root named by no path (a path is the seat's own text).
    #[test]
    fn a_subtree_past_the_bound_asks_for_a_narrower_path() {
        let at = project(
            "bound",
            &["big\u{1b}[2J/a", "big\u{1b}[2J/b", "big\u{1b}[2J/c"],
        );
        let why = found_now(&["big\u{1b}[2J".to_owned()], &at.0, 2).expect_err("past the bound");
        assert!(why.contains("name a narrower `path`"), "{why}");
        assert!(!why.contains("big") && !why.contains('\u{1b}'), "{why}");
    }
}
