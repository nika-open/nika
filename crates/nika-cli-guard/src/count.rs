// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What one line may cost the guard. A wrapper's words are read once for
//! every command they may hold ([`super::wrap`]), and a body after a
//! header is read again, so a line can be written to double its readings
//! at each word. Two things keep the answer prompt: every reading is
//! counted against one share ([`MAX_READ`]), and what a reading asks of
//! the disk is asked once a line, however many readings end on it.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::ask::Ask;
use super::lex::Tok;
use super::{MAX_PAYLOAD, Verdict};

/// How much of one line the guard reads before it stops, every reading
/// counted: the bytes of the line, of each string in it that is read as a
/// line or split into words and of each workflow file a run names, the
/// entries of each folder walked for a bare run, and for each command
/// [`ONE_READING`], its words and, when the guard reads on from its own
/// words, their bytes. A line that asks for more gets a reason, never a
/// guard that does not answer. Four times the largest payload: a quarter
/// of a million commands, each read once.
pub(super) const MAX_READ: u64 = 4 * MAX_PAYLOAD;

/// What one reading of a command costs beyond its words.
pub(super) const ONE_READING: usize = 64;

/// One question a line asks of a workflow file. The answer names the file
/// as the line wrote it, and turns on the folder the run starts in and on
/// what the run asks.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Asked {
    path: PathBuf,
    display: String,
    cwd: Option<PathBuf>,
    ask: Ask,
}

/// What the line being judged already asked of the disk.
#[derive(Default)]
struct Answers {
    files: BTreeMap<Asked, Verdict>,
    folders: BTreeMap<(PathBuf, Ask), Verdict>,
}

thread_local! {
    /// What the line being judged has cost so far ([`MAX_READ`]).
    static READ: Cell<u64> = const { Cell::new(0) };
    static ANSWERS: RefCell<Answers> = RefCell::default();
}

/// A new line: nothing read, nothing asked.
pub(super) fn start() {
    READ.set(0);
    ANSWERS.set(Answers::default());
}

/// Count `size` more bytes or words read: `false` once the line has had
/// its share.
pub(super) fn reads_on(size: usize) -> bool {
    let size = u64::try_from(size).unwrap_or(u64::MAX);
    let read = READ.get().saturating_add(size);
    READ.set(read);
    read <= MAX_READ
}

/// What the line being judged has cost so far.
#[cfg(test)]
pub(super) fn read() -> u64 {
    READ.get()
}

pub(super) fn too_long() -> Verdict {
    Verdict::Unavailable(
        "the line is too long to read: it asks for more readings than the guard gives one line — write it as simpler commands"
            .to_owned(),
    )
}

/// The bytes of a command's words.
pub(super) fn bytes(words: &[&Tok]) -> usize {
    words
        .iter()
        .fold(0, |sum, word| sum.saturating_add(word.text.len()))
}

/// The verdict on the file a run names, `check`ed once a line.
pub(super) fn file_once(
    path: &Path,
    display: &str,
    (cwd, ask): (Option<&Path>, &Ask),
    check: impl FnOnce() -> Verdict,
) -> Verdict {
    let asked = Asked {
        path: path.to_path_buf(),
        display: display.to_owned(),
        cwd: cwd.map(Path::to_path_buf),
        ask: ask.clone(),
    };
    if let Some(known) = ANSWERS.with_borrow(|answers| answers.files.get(&asked).cloned()) {
        return known;
    }
    let verdict = check();
    ANSWERS.with_borrow_mut(|answers| answers.files.insert(asked, verdict.clone()));
    verdict
}

/// The verdict on a bare run started in `dir`, `walk`ed once a line.
pub(super) fn folder_once(dir: &Path, ask: &Ask, walk: impl FnOnce() -> Verdict) -> Verdict {
    let asked = (dir.to_path_buf(), ask.clone());
    if let Some(known) = ANSWERS.with_borrow(|answers| answers.folders.get(&asked).cloned()) {
        return known;
    }
    let verdict = walk();
    ANSWERS.with_borrow_mut(|answers| answers.folders.insert(asked, verdict.clone()));
    verdict
}
