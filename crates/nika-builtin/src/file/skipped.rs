// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What `nika:glob` and `nika:grep` went past without reading, said beside the value (#2440).
//!
//! The walk enters no hidden folder, and a search reads UTF-8 text. Neither said so: a job that
//! audits `.github/`, or searches old documents, reported « nothing found » on files nobody
//! opened. The value stays what it was; the result's warning names what was left out, bounded.

use std::path::Path;

use nika_kernel::io::fs::{FsError, FsReadDyn};

/// How many entries a warning names before it counts the rest: it is a line, not a listing.
const NAMED: usize = 5;

/// How far a file is read for the zero byte that tells a binary format from a text.
const PROBED: usize = 8000;

/// The hidden folders that go unnamed: a version-control store, whose objects no pattern means,
/// and the engine's own folder. A project has both, and a word about them in every run would
/// hide the one that matters.
const UNNAMED: [&str; 2] = [".git", ".nika"];

/// `a, b, c (+2 more)`.
pub(super) fn named(entries: &[String]) -> String {
    let names = entries.get(..NAMED).unwrap_or(entries).join(", ");
    match entries.len().checked_sub(NAMED) {
        Some(more) if more > 0 => format!("{names} (+{more} more)"),
        _ => names,
    }
}

/// Whether the walk passes a folder by because it is hidden, and a person would want to know.
pub(super) fn is_worth_naming(folder: &Path) -> bool {
    (folder.file_name()).is_some_and(|name| !UNNAMED.iter().any(|unnamed| name == *unnamed))
}

/// Whether `pattern` could match an entry inside `folder`, both read from the root of the walk:
/// its parts match the folder's, one by one up to a `**`, and one is left for what it holds.
/// `docs/*.md` says nothing of `.github`. A part the grammar cannot read alone (`{a/b,c}`)
/// counts as a match.
pub(super) fn may_hold_a_match(pattern: &str, folder: &Path) -> bool {
    let mut parts = pattern.split('/');
    for name in folder {
        match parts.next() {
            None => return false,
            Some(part) if part.contains("**") => return true,
            Some(part) => {
                let glob = globset::Glob::new(part).map(|glob| glob.compile_matcher());
                if glob.is_ok_and(|glob| !glob.is_match(Path::new(name))) {
                    return false;
                }
            }
        }
    }
    parts.next().is_some()
}

/// The sentence for the hidden folders a walk of `tool` did not enter.
pub(super) fn hidden_warning(tool: &str, folders: &[String]) -> Option<String> {
    let first = folders.first()?;
    let (noun, verb) = if folders.len() == 1 {
        ("folder", "was")
    } else {
        ("folders", "were")
    };
    let how = if tool == "nika:grep" {
        format!("`path: {first}`")
    } else {
        format!("a pattern that starts there, as `{first}/**`")
    };
    Some(format!(
        "{tool} does not enter hidden folders · {} {noun} {verb} skipped: {} — reach one with {how}",
        folders.len(),
        named(folders)
    ))
}

/// The sentence for a glob that starts from `folder`, which is not there, when that name holds
/// braces (#2581). They are part of it: `./notes/{a,b}/*.md` starts from one folder, and its empty
/// list read as « no file » although `./notes/a` and `./notes/b` hold some.
pub(super) fn braces_warning(folder: &str) -> Option<String> {
    folder.contains('{').then(|| {
        format!(
            "nika:glob found no folder `{folder}` · braces choose between file names, never \
             between the folders a search starts from: for several folders, write one nika:glob \
             per folder"
        )
    })
}

/// The files a search went past.
#[derive(Default)]
pub(super) struct Unread {
    other_encoding: Vec<String>,
    binary: Vec<String>,
    refused: Vec<String>,
}

impl Unread {
    /// Keep `file`, which `error` kept the search from reading as text.
    pub(super) async fn note<F: FsReadDyn>(&mut self, fs: &F, file: &Path, error: &FsError) {
        let name = file.to_string_lossy().into_owned();
        match error {
            // Gone since the walk listed it: there was nothing to read.
            FsError::NotFound { .. } => {}
            FsError::InvalidData { .. } => {
                let bytes = fs.read(file).await.unwrap_or_default();
                if bytes.iter().take(PROBED).any(|byte| *byte == 0) {
                    self.binary.push(name);
                } else {
                    self.other_encoding.push(name);
                }
            }
            _ => self.refused.push(name),
        }
    }

    /// The sentence for the files a search did not read.
    pub(super) fn warning(&self) -> Option<String> {
        let groups = [
            (&self.other_encoding, "in another encoding"),
            (&self.binary, "binary"),
            (&self.refused, "that could not be read"),
        ];
        let said: Vec<String> = (groups.iter())
            .filter(|(files, _)| !files.is_empty())
            .map(|(files, why)| format!("{} {why} ({})", files.len(), named(files)))
            .collect();
        let count: usize = groups.iter().map(|(files, _)| files.len()).sum();
        let (noun, verb) = if count == 1 {
            ("file", "was")
        } else {
            ("files", "were")
        };
        (count > 0).then(|| {
            format!(
                "nika:grep searches UTF-8 text · {count} {noun} {verb} skipped: {}",
                said.join(", ")
            )
        })
    }
}

/// One warning out of several sentences.
pub(super) fn joined(sentences: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let said: Vec<String> = sentences.into_iter().flatten().collect();
    (!said.is_empty()).then(|| said.join(" · also, "))
}
