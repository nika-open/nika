// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A tool call a harness reported in a turn (ACP: a `tool_call` session update, then the
//! `tool_call_update`s that share its `toolCallId`): what the adapter said it did, asked or not.
//! A record of the report, never a permission and never a judgment: `permits:` stays the only
//! authority, and a harness may run what it never reports.
//!
//! Its texts (the id, the title, each path) are RECEIVED text, kept as given and only bounded
//! in bytes against a harness that sends without end. Its raw input and raw output are never
//! kept: only the size of each. Whatever records or shows a call folds each text onto one line
//! ([`crate::text::one_line`]), masks the run's secrets in the folded text, and only then cuts
//! the title to the line it shows ([`HarnessToolCall::shown_title`]): fold, mask, cut, as for a
//! notice ([`super::HarnessNotice`]).

use super::HarnessNotice;

/// What the harness says a call does: the protocol's words; any other word, or none, is
/// [`Self::Other`] (the protocol's own default), and the word itself is never kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolCallKind {
    /// `read`.
    Read,
    /// `edit`.
    Edit,
    /// `delete`.
    Delete,
    /// `move`.
    Move,
    /// `search`.
    Search,
    /// `execute`.
    Execute,
    /// `think`.
    Think,
    /// `fetch`.
    Fetch,
    /// `switch_mode`.
    SwitchMode,
    /// `other`, any other word, or none.
    Other,
}

impl ToolCallKind {
    /// The kind a wire word names; any other word is [`Self::Other`].
    #[must_use]
    pub fn parse(word: &str) -> Self {
        match word {
            "read" => Self::Read,
            "edit" => Self::Edit,
            "delete" => Self::Delete,
            "move" => Self::Move,
            "search" => Self::Search,
            "execute" => Self::Execute,
            "think" => Self::Think,
            "fetch" => Self::Fetch,
            "switch_mode" => Self::SwitchMode,
            _ => Self::Other,
        }
    }

    /// The protocol's spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Delete => "delete",
            Self::Move => "move",
            Self::Search => "search",
            Self::Execute => "execute",
            Self::Think => "think",
            Self::Fetch => "fetch",
            Self::SwitchMode => "switch_mode",
            Self::Other => "other",
        }
    }
}

/// Where the harness says a call stands: the protocol's four words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolCallStatus {
    /// `pending`: not started yet (the protocol's default for a new call).
    Pending,
    /// `in_progress`.
    InProgress,
    /// `completed`: a final status.
    Completed,
    /// `failed`: a final status.
    Failed,
}

impl ToolCallStatus {
    /// The status a wire word names; `None` for any other word, which changes nothing.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "pending" => Some(Self::Pending),
            "in_progress" => Some(Self::InProgress),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    /// The protocol's spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    /// Whether the call has ended (`completed` or `failed`).
    #[must_use]
    pub const fn is_final(self) -> bool {
        matches!(self, Self::Completed | Self::Failed)
    }
}

/// One tool call as the harness reported it, folded from its creation and its updates: a later
/// value replaces an earlier one, as the protocol says. A text over its byte bound keeps its
/// head, cut on a character boundary, and ends with [`HarnessToolCall::MARKER`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessToolCall {
    tool_call_id: String,
    kind: ToolCallKind,
    title: String,
    title_bytes: u64,
    status: ToolCallStatus,
    locations: Vec<String>,
    locations_more: u64,
    raw_input_bytes: Option<u64>,
    raw_output_bytes: Option<u64>,
    updates: u64,
    asked: bool,
}

impl HarnessToolCall {
    /// The most bytes of the call's id kept as received, its marker included.
    pub const MAX_ID_BYTES: usize = 256;
    /// The most bytes of a title kept as received, its marker included.
    pub const MAX_TITLE_BYTES: usize = 16_384;
    /// The most bytes of one path kept as received, its marker included.
    pub const MAX_PATH_BYTES: usize = 4_096;
    /// The most paths kept; the call counts the others ([`Self::locations_more`]).
    pub const MAX_LOCATIONS: usize = 8;
    /// The most bytes a shown title holds whole; a longer one shows its head and its tail
    /// ([`Self::shown_title`]).
    pub const SHOWN_TITLE_BYTES: usize = 1_024;
    /// The last character of a text the byte bound cut ([`HarnessNotice::MARKER`]).
    pub const MARKER: char = HarnessNotice::MARKER;
    /// The schema the recorded row names (`nika/harness-tool-call-observation@1`).
    pub const SCHEMA: &'static str = "nika/harness-tool-call-observation@1";

    /// A call the harness named `tool_call_id` (bounded to [`Self::MAX_ID_BYTES`]), before
    /// anything else is known of it: kind `other`, status `pending`, no title.
    #[must_use]
    pub fn new(tool_call_id: &str) -> Self {
        Self {
            tool_call_id: bounded(tool_call_id, Self::MAX_ID_BYTES),
            kind: ToolCallKind::Other,
            title: String::new(),
            title_bytes: 0,
            status: ToolCallStatus::Pending,
            locations: Vec::new(),
            locations_more: 0,
            raw_input_bytes: None,
            raw_output_bytes: None,
            updates: 0,
            asked: false,
        }
    }

    /// The kind the harness named.
    pub fn set_kind(&mut self, word: &str) {
        self.kind = ToolCallKind::parse(word);
    }

    /// The title the harness gave, bounded to [`Self::MAX_TITLE_BYTES`]; its size as sent is
    /// kept ([`Self::title_bytes`]).
    pub fn set_title(&mut self, title: &str) {
        self.title = bounded(title, Self::MAX_TITLE_BYTES);
        self.title_bytes = u64::try_from(title.len()).unwrap_or(u64::MAX);
    }

    /// The status a wire word names; any other word changes nothing.
    pub fn set_status(&mut self, word: &str) {
        if let Some(status) = ToolCallStatus::parse(word) {
            self.status = status;
        }
    }

    /// The paths the harness named, which replace the earlier ones: the first
    /// [`Self::MAX_LOCATIONS`], each bounded to [`Self::MAX_PATH_BYTES`], and the count of the
    /// others.
    pub fn set_locations<'p>(&mut self, paths: impl IntoIterator<Item = &'p str>) {
        let mut kept = Vec::new();
        let mut more = 0_u64;
        for path in paths {
            if kept.len() < Self::MAX_LOCATIONS {
                kept.push(bounded(path, Self::MAX_PATH_BYTES));
            } else {
                more = more.saturating_add(1);
            }
        }
        self.locations = kept;
        self.locations_more = more;
    }

    /// The size, in bytes, of the raw input the harness sent last (never the input itself).
    pub fn set_raw_input_bytes(&mut self, bytes: u64) {
        self.raw_input_bytes = Some(bytes);
    }

    /// The size, in bytes, of the raw output the harness sent last (never the output itself).
    pub fn set_raw_output_bytes(&mut self, bytes: u64) {
        self.raw_output_bytes = Some(bytes);
    }

    /// One more update of the call arrived.
    pub fn count_update(&mut self) {
        self.updates = self.updates.saturating_add(1);
    }

    /// The harness asked the client's permission for this call.
    pub fn mark_asked(&mut self) {
        self.asked = true;
    }

    /// The id the harness gave the call, as received: at most [`Self::MAX_ID_BYTES`] bytes.
    #[must_use]
    pub fn tool_call_id(&self) -> &str {
        &self.tool_call_id
    }

    /// What the harness says the call does.
    #[must_use]
    pub const fn kind(&self) -> ToolCallKind {
        self.kind
    }

    /// The title as received, at most [`Self::MAX_TITLE_BYTES`] bytes; empty when the harness
    /// gave none.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The size of the title as the harness sent it, in bytes.
    #[must_use]
    pub const fn title_bytes(&self) -> u64 {
        self.title_bytes
    }

    /// The size of the title as sent, as a byte count of this platform (saturated).
    fn title_bytes_kept(&self) -> usize {
        usize::try_from(self.title_bytes).unwrap_or(usize::MAX)
    }

    /// The last status the harness reported.
    #[must_use]
    pub const fn status(&self) -> ToolCallStatus {
        self.status
    }

    /// The paths the harness named last, as received: at most [`Self::MAX_LOCATIONS`].
    #[must_use]
    pub fn locations(&self) -> &[String] {
        &self.locations
    }

    /// How many more paths the harness named than [`Self::locations`] keeps.
    #[must_use]
    pub const fn locations_more(&self) -> u64 {
        self.locations_more
    }

    /// The size of the last raw input, in bytes, when the harness sent one.
    #[must_use]
    pub const fn raw_input_bytes(&self) -> Option<u64> {
        self.raw_input_bytes
    }

    /// The size of the last raw output, in bytes, when the harness sent one.
    #[must_use]
    pub const fn raw_output_bytes(&self) -> Option<u64> {
        self.raw_output_bytes
    }

    /// How many updates of the call arrived after its creation.
    #[must_use]
    pub const fn updates(&self) -> u64 {
        self.updates
    }

    /// Whether the harness asked the client's permission for this call.
    #[must_use]
    pub const fn asked(&self) -> bool {
        self.asked
    }

    /// The row a trace records (`nika/harness-tool-call-observation@1`), its texts as received:
    /// the run's sink folds, masks and cuts them before any lane sees the row. `title_cut`
    /// says here whether the byte bound cut the title; the sink also sets it when its own cut
    /// leaves bytes out. A `think` call's title is the agent's thought: the row keeps its size
    /// (`title_bytes`) and never its text (an empty title, never cut).
    #[must_use]
    pub fn observation(&self) -> serde_json::Value {
        let thought = self.kind == ToolCallKind::Think;
        let title = if thought { "" } else { self.title.as_str() };
        serde_json::json!({
            "schema": Self::SCHEMA,
            "source": "harness_reported",
            "tool_call_id": self.tool_call_id,
            "kind": self.kind.as_str(),
            "title": title,
            "title_bytes": self.title_bytes,
            "title_cut": !thought && self.title.len() < self.title_bytes_kept(),
            "status": self.status.as_str(),
            "locations": self.locations,
            "locations_more": self.locations_more,
            "raw_input_bytes": self.raw_input_bytes,
            "raw_output_bytes": self.raw_output_bytes,
            "updates": self.updates,
            "asked": self.asked,
        })
    }

    /// The line a title shows, the last step of fold, mask, cut: the text whole when it holds
    /// at most [`Self::SHOWN_TITLE_BYTES`] bytes; past it, its head and its tail, each about
    /// half of the bound and cut on a character boundary, around the number of bytes left
    /// out: `<head> … [<n> bytes not shown] … <tail>`. A caller folds the received title and
    /// masks the run's secrets in it before this cut, so the cut shows nothing the masked text
    /// did not. No digest of the text is given: one of a text that held a secret would let a
    /// guess of the secret be checked.
    #[must_use]
    pub fn shown_title(text: &str) -> String {
        if text.len() <= Self::SHOWN_TITLE_BYTES {
            return text.to_owned();
        }
        let half = Self::SHOWN_TITLE_BYTES / 2;
        let mut head = half;
        while !text.is_char_boundary(head) {
            head -= 1;
        }
        let mut tail = text.len() - half;
        while !text.is_char_boundary(tail) {
            tail += 1;
        }
        format!(
            "{} … [{} bytes not shown] … {}",
            &text[..head],
            tail - head,
            &text[tail..]
        )
    }
}

/// `text` when it holds at most `max` bytes; otherwise its head, cut on a character boundary,
/// and the marker, at most `max` bytes in all. Also the bound of a session's id (`session.rs`).
pub(super) fn bounded(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max.saturating_sub(HarnessToolCall::MARKER.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}", &text[..end], HarnessToolCall::MARKER)
}

#[cfg(test)]
mod tests;
