// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the journal of a resumed run answered for, and the bytes no one holds.
//!
//! A person may change a file between two legs of a run. Before a resumed run
//! writes over a file, the ledger compares what stands there with what the
//! run's lineage recorded of it: the text a served `nika:read` answered, what
//! the served writes and edits of the earlier leg left, the digest the
//! quarantine recorded, what this leg read itself. Other bytes are copied aside
//! first, and the teardown keeps the copy however the run ends. One rule holds
//! whoever writes: a task the journal did not serve, a task that runs again, a
//! row of a `for_each:` the earlier leg left half done.
//!
//! A file the run was served, or put back, is watched: a removal of it is
//! copied first too, and where no copy can be made that one task is refused,
//! the only case where this ledger holds a task back. A file the lineage
//! recorded nothing of is removed as asked, and written over all the same: the
//! end of the run then says that what stood there has no copy.
//!
//! The ledger knows what `nika:read`, `nika:write` and `nika:edit` leave in a
//! file. What a program the run launched, a child workflow of an earlier leg or
//! a task that did not end made of it is not told from a person's work, and is
//! copied like it: one copy too many costs a little disk, a lost correction
//! costs a person's work.
//!
//! A path is one file whatever its spelling: everything here is known by the
//! place a path leads to.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use bytes::Bytes;
use nika_kernel::io::fs::{FsMetaDyn, FsReadDyn, FsWriteDyn};
use sha2::Digest as _;

use super::{WriteOrigin, WriteOrigins};
use crate::Args;

/// The sha256 of some bytes.
type Digest = [u8; 32];

/// What a resumed run knows of the files its earlier leg touched, and what its
/// own tasks replaced beside it.
#[derive(Debug, Default)]
pub(super) struct Served {
    /// Whether this run continues another one: only then may what stands where
    /// it writes be newer than what it was asked for.
    pub(super) resumed: bool,
    /// What was said of each file, by its path as spelled ([`spelled`]), until
    /// a task of the run looks.
    heard: BTreeMap<PathBuf, Vec<(usize, Said)>>,
    /// The same from then on, by the place the path leads to.
    known: BTreeMap<PathBuf, Vec<(usize, Said)>>,
    /// How many times something was said: the order of the sayings.
    said: usize,
    /// The places the run wrote itself: what stands there is its own.
    ours: BTreeSet<PathBuf>,
    /// The bytes the run replaced or removed that it did not know, by place.
    unseen: BTreeMap<PathBuf, Unseen>,
}

/// What the run is told of a file's content.
#[derive(Debug)]
pub(super) enum Said {
    /// A served `nika:read` answered these bytes.
    Read(Vec<u8>),
    /// A served `nika:write` left these bytes.
    Wrote(Vec<u8>),
    /// A served `nika:edit` with these arguments changed the bytes before it.
    Edited(Args),
    /// The run left bytes of this digest in the file a resume put back.
    Left(Digest),
    /// Bytes of this digest are no news: this run read them itself, or the
    /// resume copied them aside when it started.
    Seen(Digest),
}

/// What the run's lineage recorded of one file.
#[derive(Debug, Default)]
struct Recorded {
    /// The contents it knows the file to have held.
    digests: Vec<Digest>,
    /// Whether it answers for the file: a read or a write of it was served, or
    /// a resume put it back.
    watched: bool,
}

/// Bytes a task of the resumed run replaced or removed, or was about to.
#[derive(Debug)]
struct Unseen {
    /// Their path, as that task named it.
    path: String,
    /// The number of their copy, which its record carries too.
    number: usize,
    /// Their copy in the staging directory, or why there is none.
    copy: Result<PathBuf, String>,
    /// Their digest, `None` when they could not be read.
    digest: Option<Digest>,
    /// They still stand at the path: the task failed before it changed the
    /// file, or the run wrote the same bytes again.
    standing: bool,
}

/// What a task finds at its path, before it changes it.
pub(super) enum Standing {
    /// The whole bytes of a regular file.
    Bytes(Bytes),
    /// No file whose bytes a write there replaces: a directory or a special
    /// node, which the write refuses itself, or a link, which it replaces
    /// without touching the file the link leads to.
    NoFile(String),
    /// A file whose bytes were not read, and why.
    Unread(String),
}

impl WriteOrigins {
    /// This run continues another one: what stands at a path is compared with
    /// what was recorded of it, and copied when it is something else, before the
    /// run first writes there.
    pub fn resumes(&self) {
        self.lock().served.resumed = true;
    }

    /// The bytes of this `sha256`, spelled in hex, that stand at `path` have a
    /// copy already: a resume took it before the run started.
    pub fn copied(&self, path: &str, sha256: &str) {
        if let Some(digest) = crate::standing_listing::unhex(sha256) {
            self.lock().served.say(path, Said::Seen(digest));
        }
    }

    /// A `nika:read` this run made itself answered `output` for the file at
    /// `path`: it knows those bytes when it writes there next.
    pub(crate) fn has_read(&self, path: &str, output: &serde_json::Value) {
        let ledger = self.caller.as_deref().unwrap_or(self);
        let resumed = ledger.lock().served.resumed;
        if let Some(bytes) = resumed.then(|| read_bytes(output)).flatten() {
            let digest = sha2::Sha256::digest(&bytes).into();
            ledger.lock().served.say(path, Said::Seen(digest));
        }
    }

    /// A resumed run took this call of `tool` from the journal it continues
    /// instead of making it: `args` are its rendered arguments, `output` what
    /// the journal answered. A served `nika:read` names a file and the bytes
    /// the run believes it holds, a served `nika:write` the bytes the earlier
    /// leg left there, and both watch it; a served `nika:edit` names what it
    /// made of bytes known by then. Any other tool says nothing.
    pub fn served(&self, tool: &str, args: &serde_json::Value, output: &serde_json::Value) {
        let Some(args) = args.as_object() else {
            return;
        };
        let said = match tool {
            "nika:read" => read_bytes(output).map(Said::Read),
            "nika:write" => (crate::file::write_content(args, "").ok()).map(Said::Wrote),
            "nika:edit" => Some(Said::Edited(args.clone())),
            _ => return,
        };
        if let (Some(path), Some(said)) = (args.get("path").and_then(|path| path.as_str()), said) {
            self.lock().served.say(path, said);
        }
    }

    /// The bytes this run replaced or removed although it did not know them:
    /// each path as the task named it, with the copy taken before.
    #[must_use]
    pub fn unseen(&self) -> Vec<(String, PathBuf)> {
        (self.lock().served.unseen.values())
            .filter(|unseen| !unseen.standing)
            .filter_map(|unseen| Some((unseen.path.clone(), unseen.copy.clone().ok()?)))
            .collect()
    }

    /// The bytes this run wrote over although it did not know them and no copy
    /// of them could be made: each path as the task named it, with why.
    #[must_use]
    pub fn uncopied(&self) -> Vec<(String, String)> {
        (self.lock().served.unseen.values())
            .filter(|unseen| !unseen.standing)
            .filter_map(|unseen| Some((unseen.path.clone(), unseen.copy.clone().err()?)))
            .collect()
    }

    /// Whether a resume put the file at `path` back.
    pub(crate) fn was_put_back(&self, path: &str) -> bool {
        let ledger = self.caller.as_deref().unwrap_or(self);
        (ledger.adopted().iter()).any(|adopted| spelled(adopted) == spelled(path))
    }

    /// What the run's lineage recorded of the file at `place`
    /// ([`Served::recorded_at`]). One task looks at a time: the rows of a loop
    /// that run together would each look every path up.
    async fn recorded<F: FsReadDyn>(&self, fs: &F, place: &Path) -> Option<Recorded> {
        let _turn = self.looking.lock().await;
        loop {
            let next = self.lock().served.heard.keys().next().cloned();
            let Some(path) = next else {
                return self.lock().served.recorded_at(place);
            };
            let real = place_of(fs, &path).await;
            let served = &mut self.lock().served;
            if let Some(said) = served.heard.remove(&path) {
                served.known.entry(real).or_default().extend(said);
            }
        }
    }

    /// Before the run writes over the file at `path`, or takes it away
    /// (`removal`): the copy of the bytes that stand there, or why there is
    /// none, with its number, when they are not what its lineage recorded.
    /// `None` when they are, when the run wrote there or replaced them already,
    /// and in a run that continues no other. A removal is what the workflow asks
    /// for: only a file the run watches is copied before one.
    ///
    /// # Errors
    /// Why no copy of the bytes of a watched file could be made: it must stay
    /// as it is.
    pub(super) async fn hold_unseen<F>(
        &self,
        fs: &F,
        path: &str,
        removal: bool,
    ) -> Result<Option<(usize, WriteOrigin)>, String>
    where
        F: FsReadDyn + FsWriteDyn + FsMetaDyn,
    {
        if !self.lock().served.resumed {
            return Ok(None);
        }
        let place = place_of(fs, Path::new(path)).await;
        let held = (self.lock().served.unseen.get(&place)).map(|unseen| {
            let copied = unseen.digest.filter(|_| unseen.copy.is_ok());
            (copied, unseen.standing)
        });
        if held.is_some_and(|(_, standing)| !standing) {
            return Ok(None);
        }
        let Some(recorded) = self.recorded(fs, &place).await else {
            return Ok(None);
        };
        if (removal && !recorded.watched) || !fs.exists(Path::new(path)).await {
            return Ok(None);
        }
        let bytes = match self.standing(fs, path, None).await {
            Standing::Bytes(bytes) => Ok(bytes),
            Standing::Unread(why) => Err(why),
            Standing::NoFile(_) => return Ok(None),
        };
        let digest: Option<Digest> =
            (bytes.as_ref().ok()).map(|bytes| sha2::Sha256::digest(bytes).into());
        if digest.is_some() && held.is_some_and(|(copied, _)| copied == digest) {
            // Until this task answers they count as replaced, so one cut short loses nothing.
            return Ok((self.lock().served.unseen.get_mut(&place)).map(|unseen| {
                unseen.standing = false;
                path.clone_into(&mut unseen.path);
                let original = unseen.copy.clone();
                (unseen.number, WriteOrigin::Existed { original })
            }));
        }
        if digest.is_some_and(|digest| recorded.digests.contains(&digest)) {
            return Ok(None);
        }
        let number = self.number();
        let copy = match bytes {
            Ok(bytes) => self.keep_copy(fs, path, number, &bytes).await,
            Err(why) => Err(why),
        };
        if let (Err(why), true) = (&copy, recorded.watched) {
            return Err(why.clone());
        }
        let mut ledger = self.lock();
        let served = &mut ledger.served;
        // Another task may have changed the file meanwhile: the first copy is the one that counts.
        if served.ours.contains(&place) || (served.unseen.get(&place)).is_some_and(|u| !u.standing)
        {
            return Ok(None);
        }
        let unseen = Unseen {
            path: path.to_owned(),
            number,
            copy: copy.clone(),
            digest,
            standing: false,
        };
        served.unseen.insert(place, unseen);
        Ok(Some((number, WriteOrigin::Existed { original: copy })))
    }

    /// Before a task of the run removes the file at `path` (`removal`) or
    /// writes one its resume put back, or a child workflow changes it: the
    /// bytes the run does not know are copied aside and recorded as a person's
    /// file, and nothing else is. The record says when a child changes it.
    ///
    /// # Errors
    /// Why the file must stay as it is ([`Self::hold_unseen`]).
    pub(crate) async fn note_unseen<F>(
        &self,
        fs: &F,
        path: &str,
        removal: bool,
    ) -> Result<(), String>
    where
        F: FsReadDyn + FsWriteDyn + FsMetaDyn,
    {
        let ledger = self.caller.as_deref().unwrap_or(self);
        if let Some((number, origin)) = ledger.hold_unseen(fs, path, removal).await? {
            let child = self.caller.is_some();
            ledger
                .write_record(fs, path, number, (&origin, None), true, child)
                .await;
        }
        Ok(())
    }

    /// A write of `path` landed: what stands there is the run's own from here,
    /// and so are the bytes held for it when that first write left them there
    /// ([`Self::tried`] says so before). Only a resumed run ever asks.
    pub(super) async fn now_ours<F: FsReadDyn>(&self, fs: &F, path: &str) {
        if !self.lock().served.resumed {
            return;
        }
        let place = place_of(fs, Path::new(path)).await;
        let served = &mut self.lock().served;
        if served.ours.insert(place.clone())
            && (served.unseen.get(&place)).is_some_and(|unseen| unseen.standing)
        {
            served.unseen.remove(&place);
        }
    }

    /// A change of `path` was tried, and `landed` or not: whether the bytes
    /// held for it still stand there. Read back only for such a path, and before
    /// the landing is noted. Bytes nobody could read stand there while no write
    /// landed.
    pub(crate) async fn tried<F: FsReadDyn>(&self, fs: &F, path: &str, landed: bool) {
        let ledger = self.caller.as_deref().unwrap_or(self);
        if ledger.lock().served.unseen.is_empty() {
            return;
        }
        let place = place_of(fs, Path::new(path)).await;
        let held = (ledger.lock().served.unseen.get(&place)).map(|unseen| unseen.digest);
        let Some(digest) = held else {
            return;
        };
        let standing = match digest {
            Some(digest) => (fs.read_pinned(&place).await)
                .is_ok_and(|bytes| <[u8; 32]>::from(sha2::Sha256::digest(&bytes)) == digest),
            None => !landed,
        };
        if let Some(unseen) = ledger.lock().served.unseen.get_mut(&place) {
            unseen.standing = standing;
        }
    }
}

impl Served {
    /// Hear what is said of the file at `path`.
    pub(super) fn say(&mut self, path: &str, said: Said) {
        self.said += 1;
        let heard = self.heard.entry(spelled(path)).or_default();
        heard.push((self.said, said));
    }

    /// What was recorded of the file at `place`, `None` once the run wrote
    /// there itself. A served edit alone watches nothing: the journal does not
    /// say what it made of a text the run was never served.
    fn recorded_at(&self, place: &Path) -> Option<Recorded> {
        if self.ours.contains(place) {
            return None;
        }
        let mut said: Vec<&(usize, Said)> = self.known.get(place).into_iter().flatten().collect();
        said.sort_by_key(|(order, _)| *order);
        let mut recorded = Recorded::default();
        let mut latest: Option<Cow<'_, [u8]>> = None;
        for (_, said) in said {
            recorded.watched |= !matches!(said, Said::Edited(_) | Said::Seen(_));
            latest = match said {
                Said::Left(digest) | Said::Seen(digest) => {
                    recorded.digests.push(*digest);
                    continue;
                }
                Said::Read(bytes) | Said::Wrote(bytes) => Some(Cow::Borrowed(bytes)),
                Said::Edited(args) => (latest.and_then(|text| edited(&text, args))).map(Cow::Owned),
            };
            recorded.digests.extend(
                (latest.as_deref()).map(|bytes| -> Digest { sha2::Sha256::digest(bytes).into() }),
            );
        }
        Some(recorded)
    }
}

/// What a served `nika:edit` made of `text`; `None` when it was applied to
/// something else.
fn edited(text: &[u8], args: &Args) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(text).ok()?;
    crate::file::edited(text, args).ok().map(String::into_bytes)
}

/// The place `path` leads to, its one name whatever its spelling: the folders
/// and links that exist resolved, what does not exist yet as it is written.
async fn place_of<F: FsReadDyn>(fs: &F, path: &Path) -> PathBuf {
    for existing in path.ancestors() {
        let at = if existing.as_os_str().is_empty() {
            Path::new(".")
        } else {
            existing
        };
        if let Ok(real) = fs.canonicalize(at).await {
            return match path.strip_prefix(existing) {
                Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
                _ => real,
            };
        }
    }
    path.to_path_buf()
}

/// The bytes a journaled `nika:read` answered: the text it returned, or the
/// bytes of its binary form. `None` for an answer that holds no bytes.
fn read_bytes(output: &serde_json::Value) -> Option<Vec<u8>> {
    match output {
        serde_json::Value::String(text) => Some(text.clone().into_bytes()),
        binary => crate::data::base64_decode(binary.get("bytes_base64")?.as_str()?).ok(),
    }
}

/// `path` without its `.` components and doubled separators: one name for the
/// ways a workflow spells one path. Links and `..` stay as they are.
fn spelled(path: &str) -> PathBuf {
    (Path::new(path).components())
        .filter(|part| *part != Component::CurDir)
        .collect()
}

#[cfg(test)]
mod tests;
