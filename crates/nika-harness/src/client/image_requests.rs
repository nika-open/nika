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
//! - `antigravity`, `antigravity.image_subagent`: the call whose raw input names
//!   `TypeName: "image-generator"` (measured on 1.5.22: `invoke_subagent`, titled
//!   `Run invoke_subagent`); its text is the raw input's `Prompt`, the brief the seat's agent
//!   gave its image subagent. The last raw input the call reports decides it.
//! - `antigravity`, `antigravity.generate_image`: the call titled `Run generate_image`
//!   (measured on 1.5.24, in a session opened with an agent profile, where the seat's agent
//!   calls its image tool itself); its text is the raw input's `Prompt`, and its references are
//!   the paths the raw input lists as `ImagePaths`, each judged against the session directory
//!   (spec 17 §Session paths): lexically, a symbolic link or a failed read below it counting
//!   outside, never opened. The last raw input the call reports decides both.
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

use std::path::{Component, Path, PathBuf};

use nika_kernel::ai::harness::{
    HarnessImageRequest, HarnessToolCall, ImageReference, ImageReferences, ImageRequestRecognizer,
};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::Driver;

/// The title codex-acp gives a call of its image tool (`crate::media` reads the same title).
const CODEX_TITLE: &str = "Image generation";
/// The subagent type Antigravity names in the raw input of a call to its image subagent.
const ANTIGRAVITY_SUBAGENT: &str = "image-generator";
/// The title Antigravity gives a call of its image tool, made by the seat's agent itself.
const ANTIGRAVITY_IMAGE_TOOL: &str = "Run generate_image";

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

    /// What `fields` (a creation, an update or an ask) say of `call`, folded with them.
    fn read<'f>(self, call: &HarnessToolCall, fields: &'f Value) -> Reading<'f> {
        let codex = ImageRequestRecognizer::CodexImageGeneration;
        let tool = ImageRequestRecognizer::AntigravityGenerateImage;
        let subagent = ImageRequestRecognizer::AntigravityImageSubagent;
        match self {
            Self::Codex if call.title() != CODEX_TITLE => Reading::Not,
            Self::Codex => match raw(fields, "rawOutput") {
                Some(output) => {
                    Reading::Text(codex, output.get("revisedPrompt").and_then(Value::as_str))
                }
                None => Reading::Request(codex),
            },
            Self::Antigravity if call.title() == ANTIGRAVITY_IMAGE_TOOL => {
                match raw(fields, "rawInput") {
                    Some(input) => Reading::Text(tool, input.get("Prompt").and_then(Value::as_str)),
                    None => Reading::Request(tool),
                }
            }
            Self::Antigravity => match raw(fields, "rawInput") {
                None => Reading::Silent,
                Some(input) if names_the_image_subagent(input) => {
                    Reading::Text(subagent, input.get("Prompt").and_then(Value::as_str))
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

/// Each reference a raw input lists as `ImagePaths`, judged against the session directory
/// `root`; `None` when it lists none (no `ImagePaths` array).
fn references(input: &Value, root: Option<&Path>) -> Option<ImageReferences> {
    let paths = input.get("ImagePaths").and_then(Value::as_array)?;
    Some(ImageReferences::from_judged(paths.iter().map(
        |path| match (path.as_str(), root) {
            (Some(path), Some(root)) => session_path(root, path),
            _ => ImageReference::Outside,
        },
    )))
}

/// `reference` as spec 17 §Session paths judges it against the session directory `root`, both
/// taken lexically: its components in order, from `root` when it is relative, empty and `.`
/// ones dropped, `..` dropping the one before it. It leaves `root` when a `..` brings the path
/// so far above it, and counts outside then. Each component added below `root` is read without
/// following a link, those a later `..` drops included, since the image tool resolves through
/// them: a link, or a read that fails but for the path's absence, counts it outside. Nothing
/// else of it is read: it is never opened, read or followed.
fn session_path(root: &Path, reference: &str) -> ImageReference {
    let root = lexical(root);
    let path = Path::new(reference);
    let below = if path.is_absolute() {
        path.strip_prefix(&root).ok()
    } else {
        Some(path)
    };
    let Some(below) = below else {
        return ImageReference::Outside;
    };
    let mut at = root.clone();
    let mut kept: Vec<&str> = Vec::new();
    for component in below.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if kept.pop().is_none() {
                    return ImageReference::Outside;
                }
                at.pop();
            }
            Component::Normal(part) => {
                let Some(part) = part.to_str() else {
                    return ImageReference::Outside;
                };
                kept.push(part);
                at.push(part);
                if !absent_or_plain(&at) {
                    return ImageReference::Outside;
                }
            }
            Component::RootDir | Component::Prefix(_) => return ImageReference::Outside,
        }
    }
    if kept.is_empty() {
        return ImageReference::Outside;
    }
    ImageReference::Inside(kept.join("/"))
}

/// `path` taken lexically: `.` components dropped, a `..` dropping the component before it.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Whether `path`, read without following a link (`lstat`), is absent or no link: a link, or a
/// read that fails but for the path's absence (a permission refused, a component that is not a
/// directory, a loop), is neither.
fn absent_or_plain(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => !meta.file_type().is_symlink(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

/// What one report of a call says of it as an image request.
enum Reading<'f> {
    /// Not one, or no longer one: any request kept for it is dropped.
    Not,
    /// Nothing that decides: a request kept for it stays as it is, and none is made.
    Silent,
    /// One, by this recognizer, its text unchanged (none yet when it is new).
    Request(ImageRequestRecognizer),
    /// One, by this recognizer, with the text this report gives it (`None`: it reports none).
    Text(ImageRequestRecognizer, Option<&'f str>),
}

/// The session's image requests: the open ones, the prompts sent, and the requests sent.
#[derive(Debug, Default)]
pub(super) struct ImageRequests {
    /// The route's recognizer, when it has one.
    route: Option<Route>,
    /// The session directory: the working directory the client opened the session in.
    root: Option<PathBuf>,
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

    /// The session directory, the working directory the client opens the session in: the root
    /// its requests' references are judged against.
    pub(super) fn open_in(&mut self, root: &Path) {
        if self.recognizes() {
            self.root = Some(root.to_path_buf());
        }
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
        let recognizer = match (&reading, at) {
            (Reading::Not, Some(at)) => {
                self.open.remove(at);
                return;
            }
            (Reading::Not | Reading::Silent, _) | (Reading::Request(_), Some(_)) => return,
            (Reading::Request(recognizer) | Reading::Text(recognizer, _), _) => *recognizer,
        };
        let at = at.unwrap_or_else(|| {
            self.open.push(HarnessImageRequest::new(call, recognizer));
            self.open.len() - 1
        });
        let Some(request) = self.open.get_mut(at) else {
            return;
        };
        match reading {
            Reading::Text(_, Some(text)) => {
                request.set_prompt(text, self.sent.iter().map(String::as_str));
            }
            Reading::Text(_, None) => request.clear_prompt(),
            Reading::Not | Reading::Silent | Reading::Request(_) => {}
        }
        if request.recognizer().reads_references()
            && let Some(input) = raw(fields, "rawInput")
        {
            request.set_references(references(input, self.root.as_deref()));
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
