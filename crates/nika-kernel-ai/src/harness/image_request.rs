// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The text a seat reported for a call that made an image (spec 17 §Harness image requests): the
//! seat's own report, never proof of the prompt its image model received, nor of the reference
//! images it used. A recognizer bound to the seat's route (the harness client's, closed per
//! minor) says which reported calls are image requests and which text a record keeps; every other
//! call keeps its row alone ([`HarnessToolCall`]), and a row never holds a raw input.
//!
//! The text is RECEIVED text. It is judged whole against the prompts the engine sent on the
//! session ([`HarnessImageRequest::in_sent_prompt`]), then bounded in bytes as received
//! ([`HarnessImageRequest::MAX_PROMPT_BYTES`]), and only its bounded head is kept. It is never
//! folded, never cut for display and never digested: a digest of a text that held a secret would
//! let a guess of the secret be checked. Whatever records it masks the run's secrets in it, and
//! in the call's id by a row's id rule, before any lane sees it. It stays in the trace and never
//! enters a task's `.output`, where a later task's prompt would receive it.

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
}

impl ImageRequestRecognizer {
    /// The spec's word: `codex.image_generation` or `antigravity.image_subagent`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CodexImageGeneration => "codex.image_generation",
            Self::AntigravityImageSubagent => "antigravity.image_subagent",
        }
    }

    /// The recognizer a word names; `None` for any other word.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "codex.image_generation" => Some(Self::CodexImageGeneration),
            "antigravity.image_subagent" => Some(Self::AntigravityImageSubagent),
            _ => None,
        }
    }

    /// The role of the text it keeps: `revised_prompt` or `subagent_brief`.
    #[must_use]
    pub const fn prompt_role(self) -> &'static str {
        match self {
            Self::CodexImageGeneration => "revised_prompt",
            Self::AntigravityImageSubagent => "subagent_brief",
        }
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
    status: ToolCallStatus,
}

impl HarnessImageRequest {
    /// The schema the recorded object names (`nika/harness-image-request-observation@1`).
    pub const SCHEMA: &'static str = "nika/harness-image-request-observation@1";
    /// The most bytes of the text kept as received, its marker included.
    pub const MAX_PROMPT_BYTES: usize = 32_768;
    /// The last character of a text the receive bound cut ([`HarnessToolCall::MARKER`]).
    pub const MARKER: char = HarnessToolCall::MARKER;
    /// The longest `harness_image_request` text a reader accepts; a longer one is malformed. A
    /// record holds under 200,000 bytes: each byte of its text grows to at most 6 in its JSON
    /// text (`***` for a short hit, an escaped control character).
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
            status: call.status(),
        }
    }

    /// The text the seat reported, which replaces an earlier one. It is judged first, whole and
    /// as the harness sent it, against each prompt the engine sent on the session (`sent`): the
    /// request is in a sent prompt when the text is not empty and appears byte for byte as one
    /// contiguous part of one of them (an empty text is in none). Then the text is bounded to
    /// [`Self::MAX_PROMPT_BYTES`] as received: a longer one keeps its longest head that ends on a
    /// character boundary and leaves room for [`Self::MARKER`], then the marker, and the request
    /// says it was cut. Its size as sent is kept ([`Self::prompt_bytes`]).
    pub fn set_prompt<'s>(&mut self, text: &str, sent: impl IntoIterator<Item = &'s str>) {
        self.in_sent_prompt = !text.is_empty() && sent.into_iter().any(|p| p.contains(text));
        self.prompt_bytes = Some(u64::try_from(text.len()).unwrap_or(u64::MAX));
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

    /// The call's last status.
    #[must_use]
    pub const fn status(&self) -> ToolCallStatus {
        self.status
    }

    /// The record a trace keeps (`nika/harness-image-request-observation@1`), with exactly the
    /// spec's keys, its text as received: the run's sink masks it, and the id by a row's id
    /// rule, before any lane sees the record. The text is empty, its size `null`, when the call
    /// reported none.
    #[must_use]
    pub fn record(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": Self::SCHEMA,
            "source": "harness_reported",
            "tool_call_id": self.tool_call_id,
            "recognizer": self.recognizer.as_str(),
            "prompt_role": self.recognizer.prompt_role(),
            "prompt": self.prompt.as_deref().unwrap_or_default(),
            "prompt_bytes": self.prompt_bytes,
            "prompt_cut": self.prompt_cut,
            "in_sent_prompt": self.in_sent_prompt,
            "status": self.status.as_str(),
        })
    }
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

    /// Spec 17 §Harness image requests · the record holds exactly the spec's ten keys, the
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
            serde_json::json!({"schema": "nika/harness-image-request-observation@1",
                "source": "harness_reported", "tool_call_id": "call_img",
                "recognizer": "codex.image_generation", "prompt_role": "revised_prompt",
                "prompt": "A red paper boat,\nflat style", "prompt_bytes": 28,
                "prompt_cut": false, "in_sent_prompt": false, "status": "completed"})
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
        assert_eq!(record.as_object().map(serde_json::Map::len), Some(10));
    }

    /// The recognizers' words and roles are closed: each word reads back as itself, any other
    /// word is none.
    #[test]
    fn recognizer_words_are_closed() {
        for recognizer in [
            ImageRequestRecognizer::CodexImageGeneration,
            ImageRequestRecognizer::AntigravityImageSubagent,
        ] {
            assert_eq!(
                ImageRequestRecognizer::parse(recognizer.as_str()),
                Some(recognizer)
            );
        }
        for other in ["codex", "Codex.image_generation", "x.image_subagent", ""] {
            assert_eq!(ImageRequestRecognizer::parse(other), None, "{other:?}");
        }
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
