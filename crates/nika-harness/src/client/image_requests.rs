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
//!   measurement).
//! - `antigravity`, `antigravity.generate_image`: the call titled `Run generate_image`
//!   (measured on 1.5.24, in a session opened with an agent profile, where the seat's agent
//!   calls its image tool itself); its text is the raw input's `Prompt`, and its references are
//!   the paths the raw input lists as `ImagePaths`.
//! - `antigravity`, `antigravity.image_subagent`: another call, whose raw input names
//!   `TypeName: "image-generator"` (measured on 1.5.22: `invoke_subagent`, titled
//!   `Run invoke_subagent`); its text is the raw input's `Prompt`, the brief the seat's agent
//!   gave its image subagent.
//!
//! The title alone decides the match a title names, and the last raw value a call reports (its
//! raw output on `codex`, its raw input on `antigravity`) decides its text and its references,
//! whatever recognizer reads it. So, for each call it follows, the session keeps what the call's
//! last raw value said that a request could keep, and nothing else: its text, judged whole and
//! bounded as a request's, whether it names the image subagent, and the references it names.
//! That state outlives the call's titles: the recognizer is decided once, when the call is sent,
//! from its last title and that state, and only a call a recognizer reads then has a record.
//! Every other call keeps its row alone, the sizes of its raw values and never their content.
//! Whether the text appears in a prompt the client sent is judged when it is read, whole,
//! against every prompt sent on the session so far; the kernel then bounds it. The session
//! records at most `HarnessImageRequest::MAX_ATTEMPT_PROMPT_BYTES` of request text, counted as
//! kept: a request sent past it keeps its size and its judgement, and its text is the bound's
//! marker alone. A session with no recognizer, or a one-shot completion, keeps no prompt.
//!
//! References are kept as named while the call is open, at most
//! `ImageReferences::MAX_JUDGED` of them, and judged against the session directory (spec 17
//! §Session paths) when the request is sent and its record written: lexically, a symbolic link
//! or a failed read below it counting outside, never opened. A reference past those, or longer
//! than `ImageReferences::MAX_NAMED_BYTES`, is counted, never read. The walk runs on a thread of
//! its own within the session's idle deadline. Past it nothing waits for that thread, neither
//! the session, nor the runtime as it shuts down, nor the process as it exits, and every
//! reference it was to judge counts outside, as a read that failed. The session then walks no
//! more: the references of its later requests count outside the same way, so a mount that never
//! answers costs a session one deadline at most.
//!
//! An image read from the session's folder names the request when the session sent exactly one
//! (`folder.rs`): every call is sent by then, since each turn's end sends the calls still open.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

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

    /// The raw value whose last report decides a call's text and references.
    const fn raw_key(self) -> &'static str {
        match self {
            Self::Codex => "rawOutput",
            Self::Antigravity => "rawInput",
        }
    }

    /// The key, in that raw value, of the text a request keeps.
    const fn text_key(self) -> &'static str {
        match self {
            Self::Codex => "revisedPrompt",
            Self::Antigravity => "Prompt",
        }
    }

    /// The recognizer that reads a call sent titled `title`, its last raw value naming the image
    /// subagent or not: on `antigravity` the image tool's title is read first, and only another
    /// call is read as the subagent's.
    fn recognizer(self, title: &str, names_subagent: bool) -> Option<ImageRequestRecognizer> {
        match self {
            Self::Codex => {
                (title == CODEX_TITLE).then_some(ImageRequestRecognizer::CodexImageGeneration)
            }
            Self::Antigravity if title == ANTIGRAVITY_IMAGE_TOOL => {
                Some(ImageRequestRecognizer::AntigravityGenerateImage)
            }
            Self::Antigravity => {
                names_subagent.then_some(ImageRequestRecognizer::AntigravityImageSubagent)
            }
        }
    }

    /// The recognizer a call's state is kept under until the call is sent, when its own is
    /// decided ([`HarnessImageRequest::set_recognizer`]).
    const fn kept_under(self) -> ImageRequestRecognizer {
        match self {
            Self::Codex => ImageRequestRecognizer::CodexImageGeneration,
            Self::Antigravity => ImageRequestRecognizer::AntigravityGenerateImage,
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

/// The references a raw input lists as `ImagePaths`, kept as named until the request is sent:
/// the first [`ImageReferences::MAX_JUDGED`], each to judge unless it is a string longer than
/// [`ImageReferences::MAX_NAMED_BYTES`], and the count of the others, which are never judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Named {
    /// The references to judge, in the order the call names them: `None` for one that is not a
    /// string, which counts outside.
    paths: Vec<Option<String>>,
    /// The references not judged: past the first ones, or too long as named.
    unjudged: u64,
}

impl Named {
    /// What a raw input names as `ImagePaths`; `None` when it holds no such list.
    fn of(input: &Value) -> Option<Self> {
        let named = input.get("ImagePaths").and_then(Value::as_array)?;
        let past = named.len().saturating_sub(ImageReferences::MAX_JUDGED);
        let mut unjudged = u64::try_from(past).unwrap_or(u64::MAX);
        let mut paths = Vec::new();
        for reference in named.iter().take(ImageReferences::MAX_JUDGED) {
            match reference.as_str() {
                Some(path) if path.len() > ImageReferences::MAX_NAMED_BYTES => {
                    unjudged = unjudged.saturating_add(1);
                }
                path => paths.push(path.map(str::to_owned)),
            }
        }
        Some(Self { paths, unjudged })
    }

    /// The references judged against the session directory `root` (spec 17 §Session paths),
    /// which reads the filesystem; with no root, each counts outside.
    fn judge(&self, root: Option<&Path>) -> ImageReferences {
        let judged = self.paths.iter().map(|path| match (path, root) {
            (Some(path), Some(root)) => session_path(root, path),
            _ => ImageReference::Outside,
        });
        ImageReferences::from_judged(judged).with_unjudged(self.unjudged)
    }

    /// What the references give when they are not walked: each one to judge counted outside,
    /// as a read that failed, no path listed, and the others left out as named.
    fn unread(&self) -> ImageReferences {
        let count = self.paths.len();
        ImageReferences::from_judged(std::iter::repeat_n(ImageReference::Outside, count))
            .with_unjudged(self.unjudged)
    }

    /// The references `walk` judges ([`Self::judge`] in a session), off the async executor,
    /// within `idle`, and whether the walk did not answer in time. A walk that does not answer
    /// (a mount that never does), or whose thread could not start or answer, gives
    /// [`Self::unread`]; so does every walk once the session `stalled`, which starts none.
    async fn judged<W>(
        self,
        root: Option<PathBuf>,
        idle: Duration,
        stalled: bool,
        walk: W,
    ) -> (ImageReferences, bool)
    where
        W: FnOnce(&Self, Option<&Path>) -> ImageReferences + Send + 'static,
    {
        if self.paths.is_empty() || root.is_none() {
            return (self.judge(root.as_deref()), false);
        }
        let unread = self.unread();
        if stalled {
            return (unread, false);
        }
        match off_the_executor(idle, move || walk(&self, root.as_deref())).await {
            Walked::Done(references) => (references, false),
            Walked::Late => (unread, true),
            Walked::Failed => (unread, false),
        }
    }
}

/// How work run off the executor ended.
#[derive(Debug, PartialEq, Eq)]
enum Walked<T> {
    /// It answered within the deadline.
    Done(T),
    /// It did not answer within the deadline.
    Late,
    /// Its thread could not start, or ended without answering.
    Failed,
}

/// `work` on a thread of its own, its answer awaited within `idle`. A thread that has not
/// answered by then is detached: nothing waits for it, neither this session, nor the runtime as
/// it shuts down, nor the process as it exits, and its late answer is dropped.
async fn off_the_executor<T: Send + 'static>(
    idle: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Walked<T> {
    let (answer, answered) = tokio::sync::oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("nika-image-references".to_owned())
        .spawn(move || {
            // The receiver is gone once the deadline passed: the answer is dropped then.
            let _ = answer.send(work());
        });
    if thread.is_err() {
        return Walked::Failed;
    }
    match tokio::time::timeout(idle, answered).await {
        Ok(Ok(value)) => Walked::Done(value),
        Ok(Err(_)) => Walked::Failed,
        Err(_) => Walked::Late,
    }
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

/// What the last raw value of a call still open said that its request could keep: its text,
/// judged whole and bounded as a request's (kept under the route's recognizer until the call is
/// sent), whether it names the image subagent, and the references it names.
#[derive(Debug)]
struct Open {
    request: HarnessImageRequest,
    names_subagent: bool,
    named: Option<Named>,
}

impl Open {
    fn new(call: &HarnessToolCall, route: Route) -> Self {
        Self {
            request: HarnessImageRequest::new(call, route.kept_under()),
            names_subagent: false,
            named: None,
        }
    }
}

/// A request as its call is sent: its references are judged when its record is written.
#[derive(Debug)]
pub(super) struct Taken {
    request: HarnessImageRequest,
    named: Option<Named>,
    root: Option<PathBuf>,
    /// Whether a walk of the session did not answer in time: no other is started then.
    stalled: bool,
}

/// A request judged as its call is sent, and whether its walk did not answer in time; the
/// session reads it back ([`ImageRequests::settle`]).
#[derive(Debug)]
pub(super) struct Judged {
    request: HarnessImageRequest,
    late: bool,
}

impl Taken {
    /// The request, its references judged now, off the async executor, within `idle`.
    pub(super) async fn judged(self, idle: Duration) -> Judged {
        self.walked_by(idle, Named::judge).await
    }

    /// The same, its references walked by `walk`.
    async fn walked_by<W>(self, idle: Duration, walk: W) -> Judged
    where
        W: FnOnce(&Named, Option<&Path>) -> ImageReferences + Send + 'static,
    {
        let Self {
            mut request,
            named,
            root,
            stalled,
        } = self;
        let late = match named {
            Some(named) => {
                let (references, late) = named.judged(root, idle, stalled, walk).await;
                request.set_references(Some(references));
                late
            }
            None => false,
        };
        Judged { request, late }
    }

    /// The same, judged on the calling thread.
    #[cfg(test)]
    pub(super) fn judged_now(self) -> HarnessImageRequest {
        let Self {
            mut request,
            named,
            root,
            ..
        } = self;
        if let Some(named) = named {
            request.set_references(Some(named.judge(root.as_deref())));
        }
        request
    }
}

/// The session's image requests: the open ones, the prompts sent, and the requests sent.
#[derive(Debug, Default)]
pub(super) struct ImageRequests {
    /// The route's recognizer, when it has one.
    route: Option<Route>,
    /// The session directory: the working directory the client opened the session in, when it
    /// is absolute.
    root: Option<PathBuf>,
    /// Every prompt sent on the session, as sent, kept only on a route with a recognizer.
    sent: Vec<String>,
    /// What the last raw value of each call still open said, in the order the calls first
    /// reported one: at most one per call the session follows (`tool_calls::MAX_OPEN`), each
    /// text bounded as a request's.
    open: Vec<Open>,
    /// The id of the first request sent.
    first: Option<String>,
    /// Whether a request with another id was sent too.
    more: bool,
    /// The bytes of request text the session's sent requests recorded, against the attempt's
    /// budget ([`HarnessImageRequest::MAX_ATTEMPT_PROMPT_BYTES`]).
    recorded: usize,
    /// Whether a walk of the session's references did not answer within the idle deadline:
    /// no other is started then, and the references of later requests count outside.
    stalled: bool,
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
    /// its requests' references are judged against. A relative one is no root (its lexical form
    /// could drop a `..` it starts with): every reference then counts outside.
    pub(super) fn open_in(&mut self, root: &Path) {
        if self.recognizes() && root.is_absolute() {
            self.root = Some(root.to_path_buf());
        }
    }

    /// A prompt the client sends on the session, as it sends it.
    pub(super) fn sent(&mut self, prompt: &str) {
        if self.recognizes() {
            self.sent.push(prompt.to_owned());
        }
    }

    /// A report of `call`, with `fields` folded into it. When it carries the route's raw value,
    /// what that value says replaces what an earlier one said: a value with no text empties the
    /// text kept, one that no longer names the image subagent or lists no `ImagePaths` says so.
    /// A report without it, a title alone included, changes nothing kept.
    pub(super) fn note(&mut self, call: &HarnessToolCall, fields: &Value) {
        let Some(route) = self.route else {
            return;
        };
        let Some(value) = raw(fields, route.raw_key()) else {
            return;
        };
        let text = value.get(route.text_key()).and_then(Value::as_str);
        let antigravity = route == Route::Antigravity;
        let names_subagent = antigravity && names_the_image_subagent(value);
        let named = if antigravity { Named::of(value) } else { None };
        let id = call.tool_call_id();
        let found = (self.open.iter()).position(|open| open.request.tool_call_id() == id);
        let at = match found {
            Some(at) => at,
            // Nothing to keep for a call that kept nothing yet.
            None if text.is_none() && !names_subagent && named.is_none() => return,
            None => {
                self.open.push(Open::new(call, route));
                self.open.len() - 1
            }
        };
        let Some(open) = self.open.get_mut(at) else {
            return;
        };
        match text {
            Some(text) => open
                .request
                .set_prompt(text, self.sent.iter().map(String::as_str)),
            None => open.request.clear_prompt(),
        }
        open.names_subagent = names_subagent;
        open.named = named;
    }

    /// The request `call` made, as the call is sent, at the call's last status, its references
    /// still to judge; `None` when no recognizer reads it. The recognizer is decided now, from
    /// the call's last title and what its last raw value said. Past the attempt's budget of
    /// request text, it records its size alone.
    pub(super) fn take(&mut self, call: &HarnessToolCall) -> Option<Taken> {
        let route = self.route?;
        let id = call.tool_call_id();
        let found = (self.open.iter()).position(|open| open.request.tool_call_id() == id);
        let open = found.map(|at| self.open.remove(at));
        let names_subagent = open.as_ref().is_some_and(|open| open.names_subagent);
        let recognizer = route.recognizer(call.title(), names_subagent)?;
        let (mut request, named) = match open {
            Some(Open { request, named, .. }) => (request, named),
            None => (HarnessImageRequest::new(call, recognizer), None),
        };
        request.set_recognizer(recognizer);
        let named = named.filter(|_| recognizer.reads_references());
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
        Some(Taken {
            request,
            named,
            root: self.root.clone(),
            stalled: self.stalled,
        })
    }

    /// The request `judged` holds, the session stalled from now on when its walk did not answer
    /// in time.
    pub(super) fn settle(&mut self, judged: Judged) -> HarnessImageRequest {
        self.stalled |= judged.late;
        judged.request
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
