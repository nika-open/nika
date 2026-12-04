// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a seat's session folder gave (spec 02 §Harness images · spec 17 §Harness image folder
//! reads): some applications send no image bytes on the session and write the images a session
//! makes in a folder of their own, named by the session's id. The client that reads it says what
//! it found once per attempt ([`HarnessFolderRead`], the `agent_image_folder_read` frame), and
//! each image it took carries where it came from ([`HarnessFolderImage`], on its observation).
//!
//! Neither holds the folder's path, the session's id or the home the folder lies in. The names
//! of the folder's entries are received text: each is bounded here
//! ([`HarnessFolderRead::MAX_ENTRY_BYTES`]) and masked by whatever records it, as a tool call's
//! id is.

use super::HarnessToolCall;

/// Why a session folder was read, or why nothing was (`state` · spec 17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderReadState {
    /// The folder was listed after the turns and its new entries examined.
    Read,
    /// A turn of the attempt did not run (it failed, was stopped, or ended otherwise than
    /// `end_turn`, or the route reads its answer as a turn not run): that turn's code wins.
    TurnNotRun,
    /// The session's id is not one plain path component, judged when the session opened.
    SessionIdRefused,
    /// No folder once the turns ended.
    Absent,
    /// A symbolic link on the folder's path below the home.
    Linked,
    /// The folder's path names something other than a directory.
    NotADirectory,
    /// The folder could not be opened or listed.
    Unreadable,
    /// The folder lists more than [`HarnessFolderRead::MAX_ENTRIES`] entries.
    TooManyEntries,
}

impl FolderReadState {
    /// The spec's word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::TurnNotRun => "turn_not_run",
            Self::SessionIdRefused => "session_id_refused",
            Self::Absent => "absent",
            Self::Linked => "linked",
            Self::NotADirectory => "not_a_directory",
            Self::Unreadable => "unreadable",
            Self::TooManyEntries => "too_many_entries",
        }
    }

    /// Why a read in this state gave no image, in words a failure's message carries.
    #[must_use]
    pub const fn why(self) -> &'static str {
        match self {
            Self::Read => "its session folder held no new image",
            Self::TurnNotRun => "a turn did not run, so its session folder was not read",
            Self::SessionIdRefused => {
                "its session id is not one plain path component, so its session folder was not \
                 read"
            }
            Self::Absent => "its session folder was absent after the turns",
            Self::Linked => {
                "a symbolic link lies on its session folder's path, so the folder was not read"
            }
            Self::NotADirectory => "its session folder's path is not a directory",
            Self::Unreadable => "its session folder could not be read",
            Self::TooManyEntries => {
                "its session folder lists more than 512 entries, so the folder was not read"
            }
        }
    }
}

/// Why a new entry of a session folder is no image of the task (`skipped[].reason` · spec 17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderSkipReason {
    /// A subfolder: never entered.
    Directory,
    /// A symbolic link (never followed), or a file whose link count is not 1.
    Linked,
    /// Neither a regular file, a directory nor a link.
    NotAFile,
    /// Its first 12 bytes start with no PNG, JPEG or WebP signature.
    NotAnImage,
    /// A PNG, JPEG or WebP that is not whole.
    Incomplete,
    /// More than 6 MiB.
    TooLarge,
    /// It could not be opened or read.
    Unreadable,
    /// The bytes of an image the session delivered on this attempt.
    Delivered,
    /// The bytes of an image the engine sent on this session.
    Sent,
}

impl FolderSkipReason {
    /// The spec's word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Directory => "directory",
            Self::Linked => "linked",
            Self::NotAFile => "not_a_file",
            Self::NotAnImage => "not_an_image",
            Self::Incomplete => "incomplete",
            Self::TooLarge => "too_large",
            Self::Unreadable => "unreadable",
            Self::Delivered => "delivered",
            Self::Sent => "sent",
        }
    }
}

/// One new entry the read examined that is no image of the task.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FolderSkip {
    /// The entry's name, under [`HarnessFolderRead::MAX_ENTRY_BYTES`].
    pub entry: String,
    /// Why it is no image of the task.
    pub reason: FolderSkipReason,
}

impl FolderSkip {
    /// The entry `name` (bounded here) skipped for `reason`.
    #[must_use]
    pub fn new(name: &str, reason: FolderSkipReason) -> Self {
        Self {
            entry: HarnessFolderRead::entry_name(name),
            reason,
        }
    }
}

/// What the read of a seat's session folder found, once per attempt (spec 17 §Harness image
/// folder reads). `images + not_examined + skipped.len() + skipped_more = new_entries` and
/// `listed ≥ new_entries + stale`; a state other than [`FolderReadState::Read`] read nothing,
/// so its counts are 0 and `skipped` is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessFolderRead {
    /// The route whose folder it is (`antigravity`).
    pub seat: String,
    /// Read, or why nothing was.
    pub state: FolderReadState,
    /// How many entries the listing after the turns held.
    pub listed: usize,
    /// How many of them were new to the turn, by name and by time.
    pub new_entries: usize,
    /// How many were new by name only (their time earlier than the time noted before the first
    /// prompt): never opened.
    pub stale: usize,
    /// How many images of the task the read found.
    pub images: usize,
    /// How many new entries were left when the read stopped: never opened.
    pub not_examined: usize,
    /// The first [`Self::MAX_SKIPPED`] examined entries that are no images of the task, in
    /// name order.
    pub skipped: Vec<FolderSkip>,
    /// How many more examined entries are no images of the task.
    pub skipped_more: usize,
}

impl HarnessFolderRead {
    /// The schema the frame names.
    pub const SCHEMA: &'static str = "nika/harness-image-folder@1";
    /// The receive bound of an entry's name, its marker included.
    pub const MAX_ENTRY_BYTES: usize = 255;
    /// The most skipped entries the frame names; it counts the others.
    pub const MAX_SKIPPED: usize = 16;
    /// The most entries a folder may list and still be read.
    pub const MAX_ENTRIES: usize = 512;

    /// A read of `seat`'s folder that read nothing, for `state`: every count 0.
    #[must_use]
    pub fn unread(seat: impl Into<String>, state: FolderReadState) -> Self {
        Self {
            seat: seat.into(),
            state,
            listed: 0,
            new_entries: 0,
            stale: 0,
            images: 0,
            not_examined: 0,
            skipped: Vec::new(),
            skipped_more: 0,
        }
    }

    /// An entry's name under the receive bound: whole when it holds at most
    /// [`Self::MAX_ENTRY_BYTES`] bytes, otherwise its longest head that ends on a character
    /// boundary and leaves room for the marker, then the marker.
    #[must_use]
    pub fn entry_name(name: &str) -> String {
        if name.len() <= Self::MAX_ENTRY_BYTES {
            return name.to_owned();
        }
        let mut end = Self::MAX_ENTRY_BYTES - HarnessToolCall::MARKER.len_utf8();
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}{}", &name[..end], HarnessToolCall::MARKER)
    }

    /// The frame's `harness_image_folder` object, with exactly the spec's keys.
    #[must_use]
    pub fn record(&self) -> serde_json::Value {
        let skipped: Vec<serde_json::Value> = (self.skipped.iter())
            .map(|skip| serde_json::json!({"entry": skip.entry, "reason": skip.reason.as_str()}))
            .collect();
        serde_json::json!({
            "schema": Self::SCHEMA,
            "seat": self.seat,
            "state": self.state.as_str(),
            "listed": self.listed,
            "new_entries": self.new_entries,
            "stale": self.stale,
            "images": self.images,
            "not_examined": self.not_examined,
            "skipped": skipped,
            "skipped_more": self.skipped_more,
        })
    }
}

/// Where an image taken from a session folder came from: the keys its observation holds of its
/// own (spec 17 §Harness image observations).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessFolderImage {
    /// The route whose folder it is (`antigravity`).
    pub seat: String,
    /// The file's name in the folder, under [`HarnessFolderRead::MAX_ENTRY_BYTES`].
    pub entry: String,
    /// The file's modification time, in whole milliseconds since the Unix epoch.
    pub mtime_ms: u64,
    /// The id of the attempt's image request when it made exactly one. `None` until the request
    /// linking lands: no route reports its image requests yet, so nothing sets it, and the
    /// observation writes `null`.
    pub request_tool_call_id: Option<String>,
}

impl HarnessFolderImage {
    /// The file `name` (bounded here) of `seat`'s folder, modified at `mtime_ms`.
    #[must_use]
    pub fn new(seat: impl Into<String>, name: &str, mtime_ms: u64) -> Self {
        Self {
            seat: seat.into(),
            entry: HarnessFolderRead::entry_name(name),
            mtime_ms,
            request_tool_call_id: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_holds_exactly_the_spec_keys() {
        let mut read = HarnessFolderRead::unread("antigravity", FolderReadState::Read);
        read.listed = 3;
        read.new_entries = 2;
        read.images = 1;
        read.skipped = vec![FolderSkip::new("notes.txt", FolderSkipReason::NotAnImage)];
        assert_eq!(
            read.record(),
            serde_json::json!({"schema": "nika/harness-image-folder@1", "seat": "antigravity",
                "state": "read", "listed": 3, "new_entries": 2, "stale": 0, "images": 1,
                "not_examined": 0, "skipped": [{"entry": "notes.txt", "reason": "not_an_image"}],
                "skipped_more": 0})
        );
        let refused = HarnessFolderRead::unread("antigravity", FolderReadState::SessionIdRefused);
        assert_eq!(refused.record()["state"], "session_id_refused");
        assert_eq!(refused.record()["skipped"], serde_json::json!([]));
    }

    #[test]
    fn an_entry_name_is_cut_to_the_receive_bound_on_a_character_boundary() {
        assert_eq!(HarnessFolderRead::entry_name("a.png"), "a.png");
        let long = "é".repeat(200);
        let cut = HarnessFolderRead::entry_name(&long);
        assert!(
            cut.len() <= HarnessFolderRead::MAX_ENTRY_BYTES,
            "{}",
            cut.len()
        );
        assert!(cut.ends_with('…'));
        assert_eq!(
            cut.len(),
            252 + 3,
            "the longest head of whole characters, then …"
        );
        let exact = "x".repeat(HarnessFolderRead::MAX_ENTRY_BYTES);
        assert_eq!(HarnessFolderRead::entry_name(&exact), exact);
    }
}
