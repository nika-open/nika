// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The text a seat reported for a call that made an image, and the reference images the call
//! names when its recognizer reads them (spec 17 §Harness image requests): the seat's own report,
//! never proof of the prompt its image model received, nor of the reference images it used. A
//! recognizer bound to the seat's route (the harness client's, closed per minor) says which
//! reported calls are image requests and which text a record keeps; every other
//! call keeps its row alone ([`HarnessToolCall`]), and a row never holds a raw input.
//!
//! The text is RECEIVED text. It is judged whole against the prompts the engine sent on the
//! session ([`HarnessImageRequest::in_sent_prompt`], [`HarnessImageRequest::verbatim`],
//! [`HarnessImageRequest::matched_prefix_bytes`]), then bounded in bytes as received
//! ([`HarnessImageRequest::MAX_PROMPT_BYTES`]), and only its bounded head is kept. It is never
//! folded, never cut for display and never digested: a digest of a text that held a secret would
//! let a guess of the secret be checked. Whatever records it masks the run's secrets in it, and
//! in the call's id by a row's id rule, before any lane sees it. It stays in the trace and never
//! enters a task's `.output`, where a later task's prompt would receive it.

use std::collections::BTreeMap;

use super::{HarnessToolCall, ToolCallStatus};

/// Which recognizer read a call as an image request, and so which text its record keeps. Closed
/// per minor, each bound to one route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageRequestRecognizer {
    /// `codex.image_generation`: on the `codex` route, the call titled `Image generation`. Its
    /// text is the prompt as the image service rewrote it, which the call's end reports as
    /// `revisedPrompt` (read from the adapter's source, pending a measurement).
    CodexImageGeneration,
    /// `antigravity.image_subagent`: on the `antigravity` route, the call whose raw input names
    /// `TypeName: "image-generator"` (measured on 1.5.22). Its text is the brief the seat's agent
    /// gave its image subagent, the raw input's `Prompt`.
    AntigravityImageSubagent,
    /// `antigravity.generate_image`: on the `antigravity` route, the call titled
    /// `Run generate_image` (measured on 1.5.24, in a session opened with an agent profile, where
    /// the seat's agent calls its image tool itself). Its text is the prompt the agent gave the
    /// tool, the raw input's `Prompt`; its references are the raw input's `ImagePaths`.
    AntigravityGenerateImage,
    /// `nika.draw`: on any seat route whose task declares `images.draw:`, a call of the
    /// engine's own tool `draw_image`. The record is the engine's own (`engine_served`, only in
    /// `@3`): its text is the prompt the engine sent the image model, its references the call's
    /// `references` argument.
    NikaDraw,
}

impl ImageRequestRecognizer {
    /// The spec's word: `codex.image_generation`, `antigravity.image_subagent`,
    /// `antigravity.generate_image` or `nika.draw`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CodexImageGeneration => "codex.image_generation",
            Self::AntigravityImageSubagent => "antigravity.image_subagent",
            Self::AntigravityGenerateImage => "antigravity.generate_image",
            Self::NikaDraw => "nika.draw",
        }
    }

    /// The recognizer a word names; `None` for any other word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "codex.image_generation" => Some(Self::CodexImageGeneration),
            "antigravity.image_subagent" => Some(Self::AntigravityImageSubagent),
            "antigravity.generate_image" => Some(Self::AntigravityGenerateImage),
            "nika.draw" => Some(Self::NikaDraw),
            _ => None,
        }
    }

    /// The role of the text it keeps: `revised_prompt`, `subagent_brief` or `tool_prompt`.
    #[must_use]
    pub const fn prompt_role(self) -> &'static str {
        match self {
            Self::CodexImageGeneration => "revised_prompt",
            Self::AntigravityImageSubagent => "subagent_brief",
            Self::AntigravityGenerateImage | Self::NikaDraw => "tool_prompt",
        }
    }

    /// Whether it reads the reference images a call names: `antigravity.generate_image` and
    /// `nika.draw`.
    #[must_use]
    pub const fn reads_references(self) -> bool {
        matches!(self, Self::AntigravityGenerateImage | Self::NikaDraw)
    }

    /// The record's `source`: `engine_served` for `nika.draw`, the engine's own record of a
    /// call it served; `harness_reported` for every other, a seat's report.
    #[must_use]
    pub const fn source(self) -> &'static str {
        match self {
            Self::NikaDraw => "engine_served",
            _ => "harness_reported",
        }
    }
}

/// One reference image a call names, as the client judged it against the session directory
/// (spec 17 §Session paths): a session path, or one counted outside and never written.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageReference {
    /// A session path: relative to the session directory, components joined by `/`, no leading
    /// `./` and no trailing `/`.
    Inside(String),
    /// Not a session path: outside the session directory, through a symbolic link or a read that
    /// failed below it, or not a path.
    Outside,
}

/// The reference images a call names that a request records: at most
/// [`ImageReferences::MAX_LISTED`] session paths, each of at most
/// [`ImageReferences::MAX_PATH_BYTES`] bytes, in the order the call names them, and the count of
/// those it leaves out and of those outside the session directory. Only the first
/// [`ImageReferences::MAX_JUDGED`] references a call names are judged, except one longer than
/// [`ImageReferences::MAX_NAMED_BYTES`] as named: any other is counted with those left out,
/// never outside, so the listed paths and the two counts add up to the references named.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ImageReferences {
    listed: Vec<String>,
    more: u64,
    outside: u64,
}

impl ImageReferences {
    /// The most session paths a record lists.
    pub const MAX_LISTED: usize = 16;
    /// The longest session path a record lists, in bytes as judged, before the mask; a longer one
    /// is left out.
    pub const MAX_PATH_BYTES: usize = 512;
    /// The most references of a call that are judged, the first ones it names; no path of a later
    /// one is read.
    pub const MAX_JUDGED: usize = 64;
    /// The longest reference that is judged, in bytes as named, before any lexical step; no path
    /// of a longer one is read.
    pub const MAX_NAMED_BYTES: usize = 1024;

    /// The references a call names, as judged, in its order.
    #[must_use]
    pub fn from_judged(references: impl IntoIterator<Item = ImageReference>) -> Self {
        let mut kept = Self::default();
        for reference in references {
            match reference {
                ImageReference::Outside => kept.outside = kept.outside.saturating_add(1),
                ImageReference::Inside(path)
                    if path.len() <= Self::MAX_PATH_BYTES
                        && kept.listed.len() < Self::MAX_LISTED =>
                {
                    kept.listed.push(path);
                }
                ImageReference::Inside(_) => kept.more = kept.more.saturating_add(1),
            }
        }
        kept
    }

    /// The same, with `unjudged` more references the call names that were not judged (past
    /// [`Self::MAX_JUDGED`], or longer than [`Self::MAX_NAMED_BYTES`]): left out, never outside.
    #[must_use]
    pub const fn with_unjudged(mut self, unjudged: u64) -> Self {
        self.more = self.more.saturating_add(unjudged);
        self
    }

    /// The session paths listed, in the order the call names them.
    #[must_use]
    pub fn listed(&self) -> &[String] {
        &self.listed
    }

    /// How many references the list leaves out without counting them outside: session paths past
    /// its 16th or longer than 512 bytes, and the references that were not judged.
    #[must_use]
    pub const fn more(&self) -> u64 {
        self.more
    }

    /// How many judged references are not session paths.
    #[must_use]
    pub const fn outside(&self) -> u64 {
        self.outside
    }
}

/// One call a recognizer read as an image request, and the text its seat reported for it: the
/// record of an `agent_image_request_observed` frame (spec 17 §Harness image requests). Its id
/// and its status are its row's.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessImageRequest {
    tool_call_id: String,
    recognizer: ImageRequestRecognizer,
    prompt: Option<String>,
    prompt_bytes: Option<u64>,
    prompt_cut: bool,
    in_sent_prompt: bool,
    verbatim: bool,
    matched_prefix_bytes: Option<u64>,
    references: Option<ImageReferences>,
    status: ToolCallStatus,
    /// Whether a served call's request was sent (`nika.draw` alone); `None` for a seat's.
    request_sent: Option<bool>,
}

impl HarnessImageRequest {
    /// The schema a record a harness reported names (`nika/harness-image-request-observation@2`).
    pub const SCHEMA: &'static str = "nika/harness-image-request-observation@2";
    /// The schema a `nika.draw` record names (`nika/harness-image-request-observation@3`): the
    /// keys of `@2` and `request_sent`, the one schema that admits `nika.draw` and
    /// `engine_served` (spec 17 §Harness image requests).
    pub const SERVED_SCHEMA: &'static str = "nika/harness-image-request-observation@3";
    /// The most bytes of the text kept as received, its marker included.
    pub const MAX_PROMPT_BYTES: usize = 32_768;
    /// The last character of a text the receive bound cut ([`HarnessToolCall::MARKER`]).
    pub const MARKER: char = HarnessToolCall::MARKER;
    /// The longest `harness_image_request` text a reader accepts; a longer one is malformed. A
    /// record holds under 250,000 bytes: each byte of its text and of its listed paths grows to
    /// at most 6 in its JSON text (`***` for a short hit, an escaped control character).
    pub const MAX_RECORD_BYTES: usize = 262_144;
    /// The most bytes of request text one attempt records, across its requests: past it, a
    /// request records its size alone ([`Self::withhold_prompt`]).
    pub const MAX_ATTEMPT_PROMPT_BYTES: usize = 262_144;

    /// The request `call` made, as `recognizer` reads it: the call's id, under a row's receive
    /// bound, and its status, with no text yet (the call reported none).
    #[must_use]
    pub fn new(call: &HarnessToolCall, recognizer: ImageRequestRecognizer) -> Self {
        Self {
            tool_call_id: call.tool_call_id().to_owned(),
            recognizer,
            prompt: None,
            prompt_bytes: None,
            prompt_cut: false,
            in_sent_prompt: false,
            verbatim: false,
            matched_prefix_bytes: None,
            references: None,
            status: call.status(),
            request_sent: None,
        }
    }

    /// The record of a call of the engine's own tool, `nika-draw-<n>` (`tool_call_id`), with
    /// the recognizer `nika.draw`, no text yet, no references and the status `failed` until the
    /// engine says it drew ([`Self::set_status`]).
    #[must_use]
    pub fn served(tool_call_id: impl Into<String>) -> Self {
        Self {
            tool_call_id: tool_call_id.into(),
            recognizer: ImageRequestRecognizer::NikaDraw,
            prompt: None,
            prompt_bytes: None,
            prompt_cut: false,
            in_sent_prompt: false,
            verbatim: false,
            matched_prefix_bytes: None,
            references: None,
            status: ToolCallStatus::Failed,
            request_sent: Some(false),
        }
    }

    /// Say whether the served call's request was sent to the image model (`request_sent`, a
    /// `nika.draw` record's alone): a call then counts against `max:`.
    pub const fn set_request_sent(&mut self, sent: bool) {
        self.request_sent = Some(sent);
    }

    /// The text the seat reported, which replaces an earlier one. It is judged first, whole and
    /// as the harness sent it, against each prompt the engine sent on the session (`sent`):
    ///
    /// - the request is in a sent prompt when the text is not empty and appears byte for byte as
    ///   one contiguous part of one of them (an empty text is in none);
    /// - it is verbatim when the text is not empty and appears unchanged, line-aligned, in one
    ///   of them ([`Self::verbatim`]);
    /// - its matched prefix is the longest prefix of the text one of them holds from a line's
    ///   start ([`Self::matched_prefix_bytes`]).
    ///
    /// Then the text is bounded to [`Self::MAX_PROMPT_BYTES`] as received: a longer one keeps its
    /// longest head that ends on a character boundary and leaves room for [`Self::MARKER`], then
    /// the marker, and the request says it was cut. Its size as sent is kept
    /// ([`Self::prompt_bytes`]).
    pub fn set_prompt<'s>(&mut self, text: &str, sent: impl IntoIterator<Item = &'s str>) {
        let sent: Vec<&str> = sent.into_iter().collect();
        self.in_sent_prompt = !text.is_empty() && sent.iter().any(|p| p.contains(text));
        self.verbatim = line_aligned(text, &sent);
        self.matched_prefix_bytes = Some(to_u64(matched_prefix(text, &sent)));
        self.prompt_bytes = Some(to_u64(text.len()));
        self.prompt_cut = text.len() > Self::MAX_PROMPT_BYTES;
        self.prompt = Some(bounded(text, Self::MAX_PROMPT_BYTES));
    }

    /// The attempt's budget of request text is spent ([`Self::MAX_ATTEMPT_PROMPT_BYTES`]): the
    /// text is left out whole and the request says it was cut, its text the marker alone. Its
    /// size as sent and whether it was in a sent prompt are kept. A request with no text is
    /// unchanged.
    pub fn withhold_prompt(&mut self) {
        if self.prompt.is_some() {
            self.prompt = Some(Self::MARKER.to_string());
            self.prompt_cut = true;
        }
    }

    /// The seat's later report of the call carries no text: the request reports none.
    pub fn clear_prompt(&mut self) {
        self.prompt = None;
        self.prompt_bytes = None;
        self.prompt_cut = false;
        self.in_sent_prompt = false;
        self.verbatim = false;
        self.matched_prefix_bytes = None;
    }

    /// The reference images the call names, as judged, which replace earlier ones; `None` when
    /// the call's report holds no list of them. A recognizer that reads no references never
    /// sets any ([`ImageRequestRecognizer::reads_references`]).
    pub fn set_references(&mut self, references: Option<ImageReferences>) {
        self.references = references.filter(|_| self.recognizer.reads_references());
    }

    /// The recognizer that reads the call, decided when the call is sent, from its last title
    /// and its last raw value (spec 17: on the `antigravity` route the title alone decides the
    /// image tool's match). The text and its judgement stay; a recognizer that reads no
    /// references drops any set.
    pub fn set_recognizer(&mut self, recognizer: ImageRequestRecognizer) {
        self.recognizer = recognizer;
        if !recognizer.reads_references() {
            self.references = None;
        }
    }

    /// The call's last status, its row's.
    pub fn set_status(&mut self, status: ToolCallStatus) {
        self.status = status;
    }

    /// The call's id as received, its row's: at most [`HarnessToolCall::MAX_ID_BYTES`] bytes.
    #[must_use]
    pub fn tool_call_id(&self) -> &str {
        &self.tool_call_id
    }

    /// The recognizer that read the call as an image request.
    #[must_use]
    pub const fn recognizer(&self) -> ImageRequestRecognizer {
        self.recognizer
    }

    /// The text as received, at most [`Self::MAX_PROMPT_BYTES`] bytes; `None` when the call
    /// reported none.
    #[must_use]
    pub fn prompt(&self) -> Option<&str> {
        self.prompt.as_deref()
    }

    /// The size of the text as the harness sent it, in bytes; `None` when it reported none.
    #[must_use]
    pub const fn prompt_bytes(&self) -> Option<u64> {
        self.prompt_bytes
    }

    /// Whether the receive bound left bytes of the text out.
    #[must_use]
    pub const fn prompt_cut(&self) -> bool {
        self.prompt_cut
    }

    /// Whether the whole text, as the harness sent it, appears as one contiguous part of a prompt
    /// the engine sent on the session; `false` when the call reported none or an empty one.
    #[must_use]
    pub const fn in_sent_prompt(&self) -> bool {
        self.in_sent_prompt
    }

    /// Whether the text is whole lines of what the engine sent (spec 17 §Lines and bytes): its
    /// lines, each with its trailing whitespace removed, equal in order a run of consecutive lines
    /// of one prompt sent on the session, each with its trailing whitespace removed; a final line
    /// feed opens no further line. `false` when the call reported none, or a text whose lines are
    /// all blank. It never says the text was the image prompt a workflow meant: on the `codex`
    /// route the text is the image service's revised prompt.
    #[must_use]
    pub const fn verbatim(&self) -> bool {
        self.verbatim
    }

    /// The size in bytes of the longest prefix of the text, as the harness sent it, that one
    /// prompt sent on the session holds byte for byte from the start of one of its lines, cut
    /// back to a character boundary of the text; `None` when the call reported no text.
    #[must_use]
    pub const fn matched_prefix_bytes(&self) -> Option<u64> {
        self.matched_prefix_bytes
    }

    /// The reference images the call names, as judged; `None` when its recognizer reads none
    /// or its report holds no list of them.
    #[must_use]
    pub const fn references(&self) -> Option<&ImageReferences> {
        self.references.as_ref()
    }

    /// The call's last status.
    #[must_use]
    pub const fn status(&self) -> ToolCallStatus {
        self.status
    }

    /// The record a trace keeps ([`Self::SCHEMA`], a `nika.draw` record [`Self::SERVED_SCHEMA`]
    /// with `request_sent`), with exactly the spec's keys, its text and its listed paths as
    /// received: the run's sink masks them, and
    /// the id by a row's id rule, before any lane sees the record. The text is empty, its size
    /// and its matched prefix `null`, when the call reported none; the references and both their
    /// counts are `null` when the call reported no list of them.
    #[must_use]
    pub fn record(&self) -> serde_json::Value {
        let references = self.references.as_ref();
        let served = self.recognizer == ImageRequestRecognizer::NikaDraw;
        let schema = if served {
            Self::SERVED_SCHEMA
        } else {
            Self::SCHEMA
        };
        let mut record = serde_json::json!({
            "schema": schema,
            "source": self.recognizer.source(),
            "tool_call_id": self.tool_call_id,
            "recognizer": self.recognizer.as_str(),
            "prompt_role": self.recognizer.prompt_role(),
            "prompt": self.prompt.as_deref().unwrap_or_default(),
            "prompt_bytes": self.prompt_bytes,
            "prompt_cut": self.prompt_cut,
            "in_sent_prompt": self.in_sent_prompt,
            "status": self.status.as_str(),
            "verbatim": self.verbatim,
            "matched_prefix_bytes": self.matched_prefix_bytes,
            "references": references.map(ImageReferences::listed),
            "references_more": references.map(ImageReferences::more),
            "references_outside": references.map(ImageReferences::outside),
        });
        // Written when the record holds it, from `served` on: never a "not sent" it was not told.
        if let Some(sent) = self.request_sent {
            record["request_sent"] = serde_json::Value::Bool(sent);
        }
        record
    }
}

fn to_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// The lines of `text`, each ended by a line feed or the text's end (a final line feed ends the
/// last line), each with its trailing spaces, tabs and carriage returns removed.
fn trimmed_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_terminator('\n')
        .map(|line| line.trim_end_matches([' ', '\t', '\r']))
}

/// Whether one of `text`'s trimmed lines is not empty and its trimmed lines equal, in order, a
/// run of whole consecutive trimmed lines of one of `sent` (spec 17 §Lines and bytes).
///
/// Each distinct trimmed line of `text` gets a number, in an ordered map (no hash a crafted text
/// could make collide), and the run is searched (Knuth-Morris-Pratt) over the prompt's lines as
/// numbers, a line `text` does not hold matching none: in the bytes of `text` and `sent` times
/// the logarithm of the number of lines, never their product.
fn line_aligned(text: &str, sent: &[&str]) -> bool {
    let lines: Vec<&str> = trimmed_lines(text).collect();
    if lines.iter().all(|line| line.is_empty()) {
        return false;
    }
    let mut numbers: BTreeMap<&str, usize> = BTreeMap::new();
    let want: Vec<usize> = (lines.iter())
        .map(|line| {
            let next = numbers.len();
            *numbers.entry(*line).or_insert(next)
        })
        .collect();
    let fallback = fallbacks(&want);
    sent.iter().any(|prompt| {
        let mut held = 0;
        for line in trimmed_lines(prompt) {
            let number = numbers.get(line).copied();
            while held > 0 && number != want.get(held).copied() {
                held = fallback.get(held - 1).copied().unwrap_or(0);
            }
            if number == want.get(held).copied() {
                held += 1;
                if held == want.len() {
                    return true;
                }
            }
        }
        false
    })
}

/// The Knuth-Morris-Pratt table of `run`: at each position, the length of the longest proper
/// prefix of `run` that ends there.
fn fallbacks(run: &[usize]) -> Vec<usize> {
    let mut table = vec![0; run.len()];
    let mut held = 0;
    for (at, item) in run.iter().enumerate().skip(1) {
        while held > 0 && run.get(held) != Some(item) {
            held = table.get(held - 1).copied().unwrap_or(0);
        }
        if run.get(held) == Some(item) {
            held += 1;
        }
        if let Some(slot) = table.get_mut(at) {
            *slot = held;
        }
    }
    table
}

/// The size in bytes of the longest prefix of `text` that one of `sent` holds byte for byte from
/// the start of one of its lines (its start, or the byte after a line feed), ending on a
/// character boundary of `text`: two texts that differ inside a character share its lead byte,
/// never the character.
///
/// Linear in the bytes of `text` and each prompt, in memory linear in `text` alone: with the
/// Z-array of the text, a pass over each prompt's line starts keeps the rightmost span of the
/// prompt known to equal a prefix of the text, and a start inside it begins from what the
/// Z-array says of that offset, so no byte past the span is compared twice.
fn matched_prefix(text: &str, sent: &[&str]) -> usize {
    let wanted = text.as_bytes();
    let own = z_array(wanted);
    let mut best = 0;
    for prompt in sent {
        if best == wanted.len() {
            break;
        }
        let held_in = prompt.as_bytes();
        // `held_in[left..right]` equals `wanted[..right - left]`.
        let (mut left, mut right) = (0, 0);
        let starts = std::iter::once(0).chain(
            (held_in.iter().enumerate())
                .filter(|(_, byte)| **byte == b'\n')
                .map(|(at, _)| at + 1),
        );
        for start in starts {
            let mut held = if start < right {
                (right - start).min(z_at(&own, start - left))
            } else {
                0
            };
            while wanted.get(held).is_some() && wanted.get(held) == held_in.get(start + held) {
                held += 1;
            }
            if start + held > right {
                left = start;
                right = start + held;
            }
            best = best.max(held);
        }
    }
    while !text.is_char_boundary(best) {
        best -= 1;
    }
    best
}

/// The Z-array of `bytes`: at each position, how many bytes from there equal the first ones
/// (the whole size at the first position).
fn z_array(bytes: &[u8]) -> Vec<u32> {
    let mut held = vec![0_u32; bytes.len()];
    if let Some(first) = held.first_mut() {
        *first = narrow(bytes.len());
    }
    let (mut left, mut right) = (0, 0);
    for at in 1..bytes.len() {
        let mut common = if at < right {
            (right - at).min(z_at(&held, at - left))
        } else {
            0
        };
        while bytes.get(common).is_some() && bytes.get(common) == bytes.get(at + common) {
            common += 1;
        }
        if let Some(slot) = held.get_mut(at) {
            *slot = narrow(common);
        }
        if at + common > right {
            left = at;
            right = at + common;
        }
    }
    held
}

/// A Z-array value held in 32 bits, half the memory of a word. A text read here is one ACP
/// frame's at most, far below `u32::MAX` bytes; a longer one would hold `u32::MAX`, which only
/// makes a scan compare more bytes, never judge otherwise.
fn narrow(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// The Z-array value at `at`, 0 past its end. A value a word could not hold reads 0, a lower
/// bound like [`narrow`]'s: a scan compares more bytes then, and judges the same.
fn z_at(held: &[u32], at: usize) -> usize {
    held.get(at)
        .map_or(0, |&value| usize::try_from(value).unwrap_or(0))
}

/// `text` when it holds at most `max` bytes; otherwise its longest head that ends on a character
/// boundary and leaves room for the marker, then the marker, at most `max` bytes in all.
fn bounded(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max.saturating_sub(HarnessImageRequest::MARKER.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}", &text[..end], HarnessImageRequest::MARKER)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call `id` at `status`, as a row folds it.
    fn call(id: &str, status: &str) -> HarnessToolCall {
        let mut call = HarnessToolCall::new(id);
        call.set_status(status);
        call
    }

    /// Spec 17 §Harness image requests · the engine's own record of a call of its tool, as
    /// fixture 043 holds it: `nika.draw`, `engine_served`, the engine's id, the prompt judged
    /// against the prompt the engine sent, no `references` argument read as `null`.
    #[test]
    fn the_engine_served_record_is_fixture_043s() {
        let prompt = "A small red paper boat on calm blue water, soft morning light.";
        let sent = format!("Draw one image with the draw_image tool.\n{prompt}\n");
        let mut request = HarnessImageRequest::served("nika-draw-1");
        assert_eq!(request.status(), ToolCallStatus::Failed);
        request.set_prompt(prompt, [sent.as_str()]);
        request.set_status(ToolCallStatus::Completed);
        assert_eq!(
            request.record()["request_sent"],
            false,
            "not sent until said"
        );
        request.set_request_sent(true);
        assert_eq!(
            request.record(),
            serde_json::json!({"in_sent_prompt": true, "matched_prefix_bytes": 62,
                "prompt": prompt, "prompt_bytes": 62, "prompt_cut": false,
                "prompt_role": "tool_prompt", "recognizer": "nika.draw", "references": null,
                "references_more": null, "references_outside": null,
                "request_sent": true,
                "schema": "nika/harness-image-request-observation@3",
                "source": "engine_served", "status": "completed",
                "tool_call_id": "nika-draw-1", "verbatim": true})
        );
        assert_eq!(
            ImageRequestRecognizer::parse("nika.draw"),
            Some(ImageRequestRecognizer::NikaDraw)
        );
        assert!(ImageRequestRecognizer::NikaDraw.reads_references());
        assert_eq!(
            ImageRequestRecognizer::CodexImageGeneration.source(),
            "harness_reported"
        );
    }

    /// Spec 17 §Harness image requests · the record holds exactly the spec's fifteen keys, the
    /// recognizer's word and its role, the call's id and status, and the text as received with
    /// its line breaks (never folded). Without this type there is no record at all.
    #[test]
    fn a_record_holds_exactly_the_spec_keys() {
        let mut request = HarnessImageRequest::new(
            &call("call_img", "completed"),
            ImageRequestRecognizer::CodexImageGeneration,
        );
        request.set_prompt("A red paper boat,\nflat style", ["Draw a boat"]);
        assert_eq!(
            request.record(),
            serde_json::json!({"schema": "nika/harness-image-request-observation@2",
                "source": "harness_reported", "tool_call_id": "call_img",
                "recognizer": "codex.image_generation", "prompt_role": "revised_prompt",
                "prompt": "A red paper boat,\nflat style", "prompt_bytes": 28,
                "prompt_cut": false, "in_sent_prompt": false, "status": "completed",
                "verbatim": false, "matched_prefix_bytes": 0, "references": null,
                "references_more": null, "references_outside": null})
        );
        let brief = HarnessImageRequest::new(
            &call("call_sub", "in_progress"),
            ImageRequestRecognizer::AntigravityImageSubagent,
        );
        let record = brief.record();
        assert_eq!(record["recognizer"], "antigravity.image_subagent");
        assert_eq!(record["prompt_role"], "subagent_brief");
        assert_eq!(record["status"], "in_progress");
        assert_eq!(
            (record["prompt"].clone(), record["prompt_bytes"].clone()),
            (serde_json::json!(""), serde_json::Value::Null),
            "a call that reported no text: empty, its size null"
        );
        assert_eq!(record["in_sent_prompt"], false);
        assert_eq!(
            (
                record["verbatim"].clone(),
                record["matched_prefix_bytes"].clone()
            ),
            (serde_json::json!(false), serde_json::Value::Null),
            "no text: never verbatim, no matched prefix"
        );
        assert_eq!(record.as_object().map(serde_json::Map::len), Some(15));
    }

    /// The recognizers' words and roles are closed: each word reads back as itself, any other
    /// word is none.
    #[test]
    fn recognizer_words_are_closed() {
        for recognizer in [
            ImageRequestRecognizer::CodexImageGeneration,
            ImageRequestRecognizer::AntigravityImageSubagent,
            ImageRequestRecognizer::AntigravityGenerateImage,
        ] {
            assert_eq!(
                ImageRequestRecognizer::parse(recognizer.as_str()),
                Some(recognizer)
            );
        }
        for other in [
            "codex",
            "Codex.image_generation",
            "x.image_subagent",
            "antigravity.generate",
            "",
        ] {
            assert_eq!(ImageRequestRecognizer::parse(other), None, "{other:?}");
        }
        let roles: Vec<(&str, bool)> = [
            ImageRequestRecognizer::CodexImageGeneration,
            ImageRequestRecognizer::AntigravityImageSubagent,
            ImageRequestRecognizer::AntigravityGenerateImage,
        ]
        .map(|r| (r.prompt_role(), r.reads_references()))
        .to_vec();
        assert_eq!(
            roles,
            [
                ("revised_prompt", false),
                ("subagent_brief", false),
                ("tool_prompt", true)
            ]
        );
    }

    /// `verbatim` is line-aligned: the text's lines, trailing whitespace removed, are a run of
    /// whole consecutive lines of one sent prompt. A dropped sentence, a text inside a line, a
    /// case change or lines from two prompts are not; trailing spaces, tabs, carriage returns
    /// and a final line feed do not count. `matched_prefix_bytes` is how far the text matches
    /// from a line's start, on the bytes as sent.
    #[test]
    fn verbatim_is_line_aligned_and_the_prefix_counts_from_a_line_start() {
        let sent = "Draw one image.\n\nImage (3:2): a paper boat, soft light. Use the reference.\n\
                    Boat on a pond\nmorning light  \r\nNo text.\n";
        let mut request = HarnessImageRequest::new(
            &call("c", "completed"),
            ImageRequestRecognizer::CodexImageGeneration,
        );
        let judge = |request: &mut HarnessImageRequest, text: &str| {
            request.set_prompt(text, [sent]);
            (
                request.in_sent_prompt(),
                request.verbatim(),
                request.matched_prefix_bytes(),
            )
        };
        let dropped = "Image (3:2): a paper boat, soft light.";
        assert_eq!(
            judge(&mut request, dropped),
            (true, false, Some(38)),
            "a dropped sentence is inside the line, not the line"
        );
        assert_eq!(
            judge(&mut request, "Boat on a pond\nmorning light\nNo text."),
            (false, true, Some(28)),
            "two lines and a third, trailing whitespace aside"
        );
        assert_eq!(
            judge(&mut request, "Boat on a pond\nmorning light  \r\n"),
            (true, true, Some(32)),
            "a final line feed ends the last line"
        );
        assert_eq!(
            judge(&mut request, "a paper boat, soft light."),
            (true, false, Some(0)),
            "inside a line, from no line's start"
        );
        assert_eq!(
            judge(&mut request, "boat on a pond"),
            (false, false, Some(0)),
            "a case change is a change"
        );
        request.set_prompt("No text.\nDraw one image.", [sent, "Draw one image."]);
        assert!(!request.verbatim(), "lines of two prompts are no run");
        request.set_prompt("  \n", [sent, "  \n\n"]);
        assert!(!request.verbatim(), "a blank text is verbatim nowhere");
        request.set_prompt("abc\n", ["abc\nmore"]);
        assert!(request.verbatim(), "a final line feed opens no line");
        request.set_prompt("abc\n", ["abc"]);
        assert_eq!(
            (request.verbatim(), request.matched_prefix_bytes()),
            (true, Some(3)),
            "verbatim, yet not every byte held"
        );
        request.set_prompt("A small", ["A small boat"]);
        assert_eq!(
            (request.verbatim(), request.matched_prefix_bytes()),
            (false, Some(7)),
            "every byte held, yet not verbatim"
        );
        request.set_prompt("café", ["cafè"]);
        assert_eq!(
            request.matched_prefix_bytes(),
            Some(3),
            "a shared lead byte is not a shared character"
        );
        request.set_prompt("", [sent]);
        assert_eq!(
            (request.verbatim(), request.matched_prefix_bytes()),
            (false, Some(0))
        );
        request.clear_prompt();
        assert_eq!(
            (request.verbatim(), request.matched_prefix_bytes()),
            (false, None)
        );
    }

    /// The judgements as spec 17 §Lines and bytes words them, compared run by run and byte by
    /// byte: quadratic, kept here as the oracle of the linear ones.
    fn line_aligned_by_the_letter(text: &str, sent: &[&str]) -> bool {
        let want: Vec<&str> = trimmed_lines(text).collect();
        want.iter().any(|line| !line.is_empty())
            && sent.iter().any(|prompt| {
                let have: Vec<&str> = trimmed_lines(prompt).collect();
                have.windows(want.len()).any(|run| run == want.as_slice())
            })
    }

    fn matched_prefix_by_the_letter(text: &str, sent: &[&str]) -> usize {
        let mut best = 0;
        for prompt in sent {
            let starts = std::iter::once(0).chain(
                (prompt.bytes().enumerate())
                    .filter(|(_, byte)| *byte == b'\n')
                    .map(|(at, _)| at + 1),
            );
            for start in starts {
                let rest = prompt.as_bytes().get(start..).unwrap_or_default();
                let mut common = (text.bytes().zip(rest))
                    .take_while(|(a, b)| a == *b)
                    .count();
                while !text.is_char_boundary(common) {
                    common -= 1;
                }
                best = best.max(common);
            }
        }
        best
    }

    /// Every text of at most `longest` characters over `alphabet`.
    fn every_text(alphabet: &[char], longest: usize) -> Vec<String> {
        let mut all = vec![String::new()];
        let mut last = vec![String::new()];
        for _ in 0..longest {
            last = (last.iter())
                .flat_map(|head| alphabet.iter().map(move |c| format!("{head}{c}")))
                .collect();
            all.extend(last.iter().cloned());
        }
        all
    }

    /// Every text and prompt of at most three characters over an alphabet with a line feed,
    /// trailing whitespace and two characters that share their lead byte; and of at most eight
    /// over a letter and a line feed, where a line start falls inside an earlier match.
    #[test]
    fn the_linear_judgements_agree_with_the_letter_of_the_spec() {
        let short = every_text(&['a', '\u{e9}', '\u{e8}', '\n', ' ', '\r'], 3);
        let lines = every_text(&['a', '\n'], 8);
        for all in [short, lines] {
            agree_on_every_pair(&all);
        }
        let two = ["b\na", "a\n\u{e9}"];
        assert!(line_aligned("a\n\u{e9}", &two) && !line_aligned("a\nb", &two));
        assert_eq!(matched_prefix("a\n\u{e8}", &two), 2);
    }

    fn agree_on_every_pair(all: &[String]) {
        for first in all {
            for second in all {
                let (text, sent) = (first.as_str(), [second.as_str()]);
                assert_eq!(
                    line_aligned(text, &sent),
                    line_aligned_by_the_letter(text, &sent),
                    "verbatim, {first:?} against {second:?}"
                );
                assert_eq!(
                    matched_prefix(text, &sent),
                    matched_prefix_by_the_letter(text, &sent),
                    "prefix, {first:?} against {second:?}"
                );
            }
        }
    }

    #[test]
    fn a_recognizer_set_as_the_call_is_sent_keeps_the_text_and_drops_unread_references() {
        let mut request = HarnessImageRequest::new(
            &call("c", "completed"),
            ImageRequestRecognizer::AntigravityGenerateImage,
        );
        request.set_prompt("a boat", ["a boat"]);
        let inside = ImageReference::Inside("a.png".to_owned());
        request.set_references(Some(ImageReferences::from_judged([inside])));
        request.set_recognizer(ImageRequestRecognizer::AntigravityImageSubagent);
        let subagent = ImageRequestRecognizer::AntigravityImageSubagent;
        assert_eq!(request.recognizer(), subagent);
        assert_eq!(
            (request.prompt(), request.verbatim()),
            (Some("a boat"), true)
        );
        assert_eq!(request.references(), None);
        assert_eq!(request.record()["prompt_role"], "subagent_brief");
    }

    #[test]
    fn a_long_prompt_of_short_lines_is_judged_in_linear_time() {
        // One mebibyte of two-byte lines, sent back with one byte more: by the letter, every
        // line start compares up to the whole text, about 10^11 byte comparisons.
        let prompt = "a\n".repeat(512 * 1024);
        let text = format!("{prompt}b");
        let sent = [prompt.as_str()];
        assert!(!line_aligned(&text, &sent));
        assert_eq!(matched_prefix(&text, &sent), prompt.len());
        let lines = "a\n".repeat(512 * 1024 - 1) + "b";
        assert!(!line_aligned(&lines, &sent));
        assert!(line_aligned(&"a\n".repeat(1024), &sent));
    }

    /// The largest record the kernel writes, a whole text and 16 paths of the longest whose every
    /// byte JSON escapes to 6, holds under 250,000 bytes: under the reader's bound, with room for
    /// the frame around it.
    #[test]
    fn the_largest_record_holds_under_the_bound_the_spec_names() {
        let control = "\u{1}";
        let mut request = HarnessImageRequest::new(
            &call("c", "completed"),
            ImageRequestRecognizer::AntigravityGenerateImage,
        );
        request.set_prompt(
            &control.repeat(HarnessImageRequest::MAX_PROMPT_BYTES),
            ["x"],
        );
        assert!(!request.prompt_cut(), "a whole text");
        let path = control.repeat(ImageReferences::MAX_PATH_BYTES);
        request.set_references(Some(ImageReferences::from_judged(
            (0..ImageReferences::MAX_LISTED).map(|_| ImageReference::Inside(path.clone())),
        )));
        let written = request.record().to_string().len();
        assert!(
            written > 6 * 32_768 + 6 * 16 * 512,
            "every byte escaped: {written}"
        );
        assert!(written < 250_000, "{written}");
        assert!(written < HarnessImageRequest::MAX_RECORD_BYTES);
    }

    /// The references a request records: session paths in the call's order, at most 16 and each
    /// of at most 512 bytes, the rest counted; references outside counted apart. Only a
    /// recognizer that reads references keeps them, and the record says `null` for all three
    /// when there are none to say.
    #[test]
    fn references_list_session_paths_and_count_the_rest() {
        let mut judged: Vec<ImageReference> = (0..18)
            .map(|n| ImageReference::Inside(format!("refs/{n}.png")))
            .collect();
        judged.insert(1, ImageReference::Outside);
        judged.insert(2, ImageReference::Inside("x".repeat(513)));
        judged.push(ImageReference::Outside);
        let references = ImageReferences::from_judged(judged);
        assert_eq!(references.listed().len(), 16);
        assert_eq!(references.listed()[0], "refs/0.png");
        assert_eq!(references.listed()[15], "refs/15.png");
        assert_eq!((references.more(), references.outside()), (3, 2));

        let mut request = HarnessImageRequest::new(
            &call("g", "completed"),
            ImageRequestRecognizer::AntigravityGenerateImage,
        );
        request.set_references(Some(ImageReferences::from_judged([
            ImageReference::Inside("style/boat.png".to_owned()),
            ImageReference::Outside,
        ])));
        let record = request.record();
        assert_eq!(record["references"], serde_json::json!(["style/boat.png"]));
        assert_eq!(
            (
                record["references_more"].clone(),
                record["references_outside"].clone()
            ),
            (serde_json::json!(0), serde_json::json!(1))
        );
        request.set_references(Some(ImageReferences::from_judged([])));
        assert_eq!(request.record()["references"], serde_json::json!([]));
        request.set_references(None);
        assert_eq!(
            request.record()["references_outside"],
            serde_json::Value::Null
        );

        let mut brief = HarnessImageRequest::new(
            &call("b", "completed"),
            ImageRequestRecognizer::AntigravityImageSubagent,
        );
        brief.set_references(Some(ImageReferences::from_judged([
            ImageReference::Outside,
        ])));
        assert_eq!(
            brief.references(),
            None,
            "a recognizer that reads no references keeps none"
        );
    }

    /// `in_sent_prompt` is judged on the whole text, before the bound: a text past 32 KiB that the
    /// engine sent whole is in a sent prompt, though its record keeps only its head; one that
    /// differs only past the cut is not, though its kept head is the same. A text the engine
    /// sent nowhere, or sent only in part, is not; the judgment spans every sent prompt.
    #[test]
    fn in_sent_prompt_is_judged_on_the_whole_text_before_the_bound() {
        let head = "b".repeat(HarnessImageRequest::MAX_PROMPT_BYTES);
        let long = format!("{head}TAIL");
        let sent = format!("Draw this: {long} please");
        let mut request = HarnessImageRequest::new(
            &call("c", "completed"),
            ImageRequestRecognizer::AntigravityImageSubagent,
        );
        request.set_prompt(&long, [sent.as_str()]);
        assert!(request.in_sent_prompt(), "sent whole, judged whole");
        assert!(request.prompt_cut());

        let changed_past_the_cut = format!("{head}TAIX");
        request.set_prompt(&changed_past_the_cut, [sent.as_str()]);
        assert!(
            !request.in_sent_prompt(),
            "a change past the bound is seen: the kept head alone would match"
        );

        request.set_prompt("a red boat", ["Draw a red", "a red boat, flat"]);
        assert!(request.in_sent_prompt(), "found in the second prompt");
        request.set_prompt("a red boat, flat style", ["Draw a red", "a red boat, flat"]);
        assert!(!request.in_sent_prompt(), "only a part of it was sent");
        request.set_prompt("a red boat", std::iter::empty());
        assert!(!request.in_sent_prompt(), "no prompt was sent");
        request.set_prompt("A Red Boat", ["a red boat"]);
        assert!(!request.in_sent_prompt(), "byte for byte, never folded");

        request.set_prompt("", ["Draw a red boat"]);
        assert!(!request.in_sent_prompt(), "an empty text is in no prompt");
        assert_eq!(
            (request.prompt(), request.prompt_bytes()),
            (Some(""), Some(0))
        );

        request.clear_prompt();
        assert!(!request.in_sent_prompt(), "none reported, never in");
        assert_eq!((request.prompt(), request.prompt_bytes()), (None, None));
    }

    /// Past the attempt's budget a request records its size alone: its text is the marker, cut,
    /// and its size and judgement stay; a request that reported no text is unchanged.
    #[test]
    fn a_withheld_text_keeps_its_size_and_judgement() {
        let mut request = HarnessImageRequest::new(
            &call("c", "completed"),
            ImageRequestRecognizer::AntigravityImageSubagent,
        );
        request.set_prompt("a red boat", ["Draw a red boat"]);
        request.withhold_prompt();
        assert_eq!(request.prompt(), Some("…"));
        assert!(request.prompt_cut());
        assert_eq!(request.prompt_bytes(), Some(10));
        assert!(request.in_sent_prompt());
        let mut silent = HarnessImageRequest::new(
            &call("s", "completed"),
            ImageRequestRecognizer::AntigravityImageSubagent,
        );
        silent.withhold_prompt();
        assert_eq!((silent.prompt(), silent.prompt_cut()), (None, false));
    }

    /// The receive bound: a text of at most 32 KiB is kept whole and not cut; a longer one keeps
    /// its longest head of whole characters that leaves room for `…`, then `…`, 32 KiB at most,
    /// and says it was cut; its size as sent is kept.
    #[test]
    fn the_text_is_bounded_to_32_kib_on_a_character_boundary() {
        let mut request = HarnessImageRequest::new(
            &call("c", "completed"),
            ImageRequestRecognizer::CodexImageGeneration,
        );
        let exact = "x".repeat(HarnessImageRequest::MAX_PROMPT_BYTES);
        request.set_prompt(&exact, std::iter::empty());
        assert_eq!(request.prompt(), Some(exact.as_str()));
        assert!(!request.prompt_cut());

        // 'é' is 2 bytes: 16,385 of them hold 32,770 bytes.
        let wide = "é".repeat(16_385);
        request.set_prompt(&wide, std::iter::empty());
        let kept = request.prompt().unwrap_or_default();
        assert!(request.prompt_cut());
        assert_eq!(request.prompt_bytes(), Some(32_770));
        assert!(kept.ends_with('…'));
        assert_eq!(
            kept.len(),
            32_764 + 3,
            "the longest head of whole characters under 32,765 bytes, then …"
        );
        assert_eq!(request.record()["prompt_cut"], true);
    }
}
