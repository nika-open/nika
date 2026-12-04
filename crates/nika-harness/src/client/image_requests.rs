// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The image requests an agent session's seat reports (spec 17 §Harness image requests): among
//! the tool calls `tool_calls.rs` folds, the ones the recognizer of the session's route reads
//! as a call that made an image, each sent once as `HarnessEvent::ImageRequestObserved` right
//! after that call's row, with the text the seat reported for it. The recognizers are closed and
//! each is bound to the route the spawner launched, never to what the adapter says of itself:
//!
//! - `codex`: the call titled `Image generation`; its text is `rawOutput.revisedPrompt`, the
//!   image service's rewrite of the prompt (read from codex-acp's source, pending a
//!   measurement). The last raw output the call reports decides it.
//! - `antigravity`: the call whose raw input names `TypeName: "image-generator"` (measured on
//!   1.5.22: `invoke_subagent`, titled `Run invoke_subagent`); its text is the raw input's
//!   `Prompt`, the brief the seat's agent gave its image subagent. The last raw input the call
//!   reports decides it.
//!
//! A text is read only from a call a recognizer recognizes, while it does: every other call
//! keeps its row alone, the sizes of its raw values and never their content, and a raw output
//! a Codex call reports before its title is not kept. Whether the text appears in a prompt the
//! client sent is judged when it is read, whole, against every prompt sent on the session so
//! far; the kernel then bounds it. The session records at most
//! `HarnessImageRequest::MAX_ATTEMPT_PROMPT_BYTES` of request text, counted as kept: a request
//! sent past it keeps its size and its judgement, and its text is the bound's marker alone. A
//! session with no recognizer, or a one-shot completion, keeps no prompt.
//!
//! An image read from the session's folder names the request when the session sent exactly one
//! (`folder.rs`): every call is sent by then, since each turn's end sends the calls still open.

use nika_kernel::ai::harness::{HarnessImageRequest, HarnessToolCall, ImageRequestRecognizer};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::Driver;

/// The title codex-acp gives a call of its image tool (`crate::media` reads the same title).
const CODEX_TITLE: &str = "Image generation";
/// The subagent type Antigravity names in the raw input of a call to its image subagent.
const ANTIGRAVITY_SUBAGENT: &str = "image-generator";

/// A route with a recognizer, by the id of the row the spawner launched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Codex,
    Antigravity,
}

impl Route {
    fn of(seat: &str) -> Option<Self> {
        match seat {
            "codex" => Some(Self::Codex),
            "antigravity" => Some(Self::Antigravity),
            _ => None,
        }
    }

    const fn recognizer(self) -> ImageRequestRecognizer {
        match self {
            Self::Codex => ImageRequestRecognizer::CodexImageGeneration,
            Self::Antigravity => ImageRequestRecognizer::AntigravityImageSubagent,
        }
    }

    /// What `fields` (a creation, an update or an ask) say of `call`, folded with them.
    fn read<'f>(self, call: &HarnessToolCall, fields: &'f Value) -> Reading<'f> {
        match self {
            Self::Codex if call.title() != CODEX_TITLE => Reading::Not,
            Self::Codex => match raw(fields, "rawOutput") {
                Some(output) => Reading::Text(output.get("revisedPrompt").and_then(Value::as_str)),
                None => Reading::Request,
            },
            Self::Antigravity => match raw(fields, "rawInput") {
                None => Reading::Silent,
                Some(input) if names_the_image_subagent(input) => {
                    Reading::Text(input.get("Prompt").and_then(Value::as_str))
                }
                Some(_) => Reading::Not,
            },
        }
    }
}

/// The raw value `key` of `fields`, when present and not `null`.
fn raw<'f>(fields: &'f Value, key: &str) -> Option<&'f Value> {
    fields.get(key).filter(|value| !value.is_null())
}

/// Whether an Antigravity call's raw input names its image subagent.
fn names_the_image_subagent(input: &Value) -> bool {
    input.get("TypeName").and_then(Value::as_str) == Some(ANTIGRAVITY_SUBAGENT)
}

/// What one report of a call says of it as an image request.
enum Reading<'f> {
    /// Not one, or no longer one: any request kept for it is dropped.
    Not,
    /// Nothing that decides: a request kept for it stays as it is, and none is made.
    Silent,
    /// One, its text unchanged (none yet when it is new).
    Request,
    /// One, with the text this report gives it (`None`: it reports none).
    Text(Option<&'f str>),
}

/// The session's image requests: the open ones, the prompts sent, and the requests sent.
#[derive(Debug, Default)]
pub(super) struct ImageRequests {
    /// The route's recognizer, when it has one.
    route: Option<Route>,
    /// Every prompt sent on the session, as sent, kept only on a route with a recognizer.
    sent: Vec<String>,
    /// The requests of calls still open, in the order they were recognized: at most one per
    /// call the session follows (`tool_calls::MAX_OPEN`).
    open: Vec<HarnessImageRequest>,
    /// The id of the first request sent.
    first: Option<String>,
    /// Whether a request with another id was sent too.
    more: bool,
    /// The bytes of request text the session's sent requests recorded, against the attempt's
    /// budget ([`HarnessImageRequest::MAX_ATTEMPT_PROMPT_BYTES`]).
    recorded: usize,
}

impl ImageRequests {
    /// The requests of a session opened on the row `seat` launched, when a spawner launched one.
    pub(super) fn new(seat: Option<&str>) -> Self {
        Self {
            route: seat.and_then(Route::of),
            ..Self::default()
        }
    }

    /// Whether the session's route has a recognizer.
    pub(super) const fn recognizes(&self) -> bool {
        self.route.is_some()
    }

    /// A prompt the client sends on the session, as it sends it.
    pub(super) fn sent(&mut self, prompt: &str) {
        if self.recognizes() {
            self.sent.push(prompt.to_owned());
        }
    }

    /// What a report of `call`, with `fields` folded into it, says of it as an image request.
    pub(super) fn note(&mut self, call: &HarnessToolCall, fields: &Value) {
        let Some(route) = self.route else {
            return;
        };
        let at = (self.open.iter()).position(|open| open.tool_call_id() == call.tool_call_id());
        let reading = route.read(call, fields);
        match (&reading, at) {
            (Reading::Not, Some(at)) => {
                self.open.remove(at);
                return;
            }
            (Reading::Not | Reading::Silent, _) | (Reading::Request, Some(_)) => return,
            (Reading::Request | Reading::Text(_), _) => {}
        }
        let at = at.unwrap_or_else(|| {
            self.open
                .push(HarnessImageRequest::new(call, route.recognizer()));
            self.open.len() - 1
        });
        let Some(request) = self.open.get_mut(at) else {
            return;
        };
        match reading {
            Reading::Text(Some(text)) => {
                request.set_prompt(text, self.sent.iter().map(String::as_str));
            }
            Reading::Text(None) => request.clear_prompt(),
            Reading::Not | Reading::Silent | Reading::Request => {}
        }
    }

    /// The request `call` made, as the call is sent, at the call's last status; `None` when it
    /// made none. Past the attempt's budget of request text, it records its size alone.
    pub(super) fn take(&mut self, call: &HarnessToolCall) -> Option<HarnessImageRequest> {
        let at = (self.open.iter()).position(|open| open.tool_call_id() == call.tool_call_id())?;
        let mut request = self.open.remove(at);
        request.set_status(call.status());
        let kept = request.prompt().map_or(0, str::len);
        match self.recorded.checked_add(kept) {
            Some(total) if total <= HarnessImageRequest::MAX_ATTEMPT_PROMPT_BYTES => {
                self.recorded = total;
            }
            _ => request.withhold_prompt(),
        }
        let id = request.tool_call_id();
        if let Some(first) = &self.first {
            self.more |= first != id;
        } else {
            self.first = Some(id.to_owned());
        }
        Some(request)
    }

    /// The id of the session's one request, when it sent exactly one.
    pub(super) fn only(&self) -> Option<&str> {
        if self.more {
            return None;
        }
        self.first.as_deref()
    }
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// A session update, once `tool_calls` folded it (`ended`: the calls it sent out): a
    /// creation or an update of a call is read as an image request report.
    pub(super) fn note_image_update(&mut self, update: &Value, ended: &[HarnessToolCall]) {
        let word = update.get("sessionUpdate").and_then(Value::as_str);
        if matches!(word, Some("tool_call" | "tool_call_update")) {
            self.note_image_request(update, ended);
        }
    }

    /// A report of the call `fields` names, once `tool_calls` folded it: the call is the one
    /// it just sent out (`ended`), or the one it still follows. A call it no longer follows
    /// (sent already) is not read.
    pub(super) fn note_image_request(&mut self, fields: &Value, ended: &[HarnessToolCall]) {
        if !self.image_requests.recognizes() {
            return;
        }
        let Some(id) = super::tool_calls::id_of(fields) else {
            return;
        };
        let bounded = HarnessToolCall::new(id);
        let id = bounded.tool_call_id();
        let call = (ended.iter())
            .find(|call| call.tool_call_id() == id)
            .or_else(|| self.tool_calls.open_call(id));
        if let Some(call) = call {
            self.image_requests.note(call, fields);
        }
    }
}

#[cfg(test)]
mod tests;
