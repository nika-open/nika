// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The tool calls an agent session's harness reports (ACP: a `tool_call` update creates one, the
//! `tool_call_update`s that share its `toolCallId` change it), each sent once as
//! `HarnessEvent::ToolCallObserved`: when it reaches a final status (`completed` or `failed`),
//! or when the turn ends with it still open, at the last status it reported. A permission ask
//! that names a call (`toolCall.toolCallId`) marks it asked, and its reply lane carries the id,
//! so the ask's record and the call's join.
//!
//! What is kept of a call is what the kernel's `HarnessToolCall` keeps: its kind, title,
//! status and paths, bounded in bytes, and the sizes of its raw input and output, never the
//! values. Its content (diffs, terminals, text) and the plan and thought updates are not read.
//!
//! Beside each open call, every fact its announcements stated (`reach::AskBasis`), for a later
//! permission ask about it to be judged on together with its own: claude-agent-acp 0.118.1 asks
//! with only what changed of the call (measured 2026-12-17: a write's ask names no path, its
//! announcements did), as ACP lets an update do. Only announcements add to it, and only add.
//!
//! Bounds against a harness that reports without end: at most `MAX_OPEN` (256) calls are
//! followed at once (a new call past it sends the oldest one as it stands), and at most
//! `MAX_DONE` (65,536) ended calls are remembered, so that an update after a call's end sends
//! nothing; past that bound a late update of a call not remembered reads as a new call. Only
//! the turn path of an agent session follows calls; a one-shot completion profile reads none of
//! this.

use std::collections::{BTreeMap, BTreeSet};

use nika_kernel::ai::harness::{HarnessEvent, HarnessToolCall};

use super::reach::{AskBasis, Reach};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::Driver;

/// The most calls followed at once.
pub(super) const MAX_OPEN: usize = 256;
/// The most ended calls remembered.
pub(super) const MAX_DONE: usize = 65_536;

/// The calls of the session, open and ended.
#[derive(Debug, Default)]
pub(super) struct ToolCalls {
    /// The open calls, in the order they were created.
    open: Vec<HarnessToolCall>,
    /// The ids of the calls already sent.
    done: BTreeSet<String>,
    /// The ask basis of each open call, by id.
    bases: BTreeMap<String, AskBasis>,
    /// The ids of the calls no longer followed whose announcements named a command: an ask about
    /// one still names it.
    commanded: BTreeSet<String>,
}

/// `id` as the session keeps it ([`HarnessToolCall::new`] bounds it).
fn bounded_id(id: &str) -> String {
    HarnessToolCall::new(id).tool_call_id().to_owned()
}

/// The id a tool call or an update names, when it names one.
pub(super) fn id_of(fields: &Value) -> Option<&str> {
    fields.get("toolCallId").and_then(Value::as_str)
}

impl ToolCalls {
    /// What a session update changes: the calls it ends, and the oldest open one when a new
    /// call is past [`MAX_OPEN`]. Any other update changes nothing.
    pub(super) fn observe(&mut self, update: &Value) -> Vec<HarnessToolCall> {
        let word = update.get("sessionUpdate").and_then(Value::as_str);
        if !matches!(word, Some("tool_call" | "tool_call_update")) {
            return Vec::new();
        }
        let Some(id) = id_of(update) else {
            return Vec::new();
        };
        let (mut sent, at) = self.follow(id);
        let Some(call) = at.and_then(|at| self.open.get_mut(at)) else {
            return sent;
        };
        if word == Some("tool_call_update") {
            call.count_update();
        }
        apply(call, update);
        let (id, ended) = (call.tool_call_id().to_owned(), call.status().is_final());
        state(self.bases.entry(id.clone()).or_default(), update);
        if ended && let Some(at) = at {
            let call = self.open.remove(at);
            self.forget(&id);
            self.remember(&call);
            sent.push(call);
        }
        sent
    }

    /// Whether the call `id` (as bounded), no longer followed, announced a command.
    pub(super) fn named_a_command(&self, id: &str) -> bool {
        self.commanded.contains(&bounded_id(id))
    }

    /// Let the basis of the call `id` go, keeping whether it named a command (while the bound
    /// leaves room; past it, no ended call is followed at all).
    fn forget(&mut self, id: &str) {
        let commanded = self
            .bases
            .remove(id)
            .is_some_and(|basis| basis.reach.commanded);
        if commanded && self.commanded.len() < MAX_DONE {
            self.commanded.insert(id.to_owned());
        }
    }

    /// What the announcements of the open call `id` (as bounded) state that its ask may leave
    /// out.
    #[cfg(test)]
    pub(super) fn basis(&self, id: &str) -> Option<&AskBasis> {
        self.bases.get(&bounded_id(id))
    }

    /// What an ask about the call `id` is read against, before the ask is followed: the call's
    /// announcements; an empty basis for a call never announced (the ask is judged on its own
    /// words); `None` for a call the session no longer follows (it ended, or was evicted past
    /// [`MAX_OPEN`], or every ended call is no longer remembered) and for a followed call with
    /// no basis: the ask is then judged on its own facts and refused, its reason beside.
    pub(super) fn announced(&self, id: &str) -> Option<AskBasis> {
        let id = bounded_id(id);
        if self.open.iter().any(|call| call.tool_call_id() == id) {
            return self.bases.get(&id).cloned();
        }
        let forgotten = self.done.contains(&id) || self.done.len() >= MAX_DONE;
        (!forgotten).then(AskBasis::default)
    }

    /// An ask about the call `id` (as bounded) could not be judged: its later asks cannot be
    /// either, though what it announced still marks them.
    pub(super) fn conflict(&mut self, id: &str) {
        let id = bounded_id(id);
        if self.open.iter().any(|call| call.tool_call_id() == id) {
            // What the call announced stays (a command it named still marks its later asks).
            self.bases.entry(id).or_default().conflicted = true;
        }
    }

    /// A permission ask about the call `tool_call` names: the call is marked asked (followed
    /// from here when it was not yet), with what the ask says of it in its row. Its basis is
    /// never changed: an ask is read against its call's announcements, never written into them.
    /// Returns the oldest open call when following this one goes past [`MAX_OPEN`].
    pub(super) fn asked(&mut self, tool_call: &Value) -> Vec<HarnessToolCall> {
        let Some(id) = id_of(tool_call) else {
            return Vec::new();
        };
        let (sent, at) = self.follow(id);
        if let Some(call) = at.and_then(|at| self.open.get_mut(at)) {
            apply(call, tool_call);
            call.mark_asked();
        }
        sent
    }

    /// The open call whose id is `id` (as bounded), when the session still follows it.
    pub(super) fn open_call(&self, id: &str) -> Option<&HarnessToolCall> {
        let id = bounded_id(id);
        self.open.iter().find(|call| call.tool_call_id() == id)
    }

    /// Every open call, in the order they were created, at the turn's end.
    pub(super) fn drain(&mut self) -> Vec<HarnessToolCall> {
        let open = std::mem::take(&mut self.open);
        self.bases.clear();
        for call in &open {
            self.remember(call);
        }
        open
    }

    /// Where the call `id` is followed (`None` once it was sent), followed from here when it
    /// is new; and the oldest open call, when a new one is past [`MAX_OPEN`].
    fn follow(&mut self, id: &str) -> (Vec<HarnessToolCall>, Option<usize>) {
        let call = HarnessToolCall::new(id);
        if self.done.contains(call.tool_call_id()) {
            return (Vec::new(), None);
        }
        if let Some(at) =
            (self.open.iter()).position(|open| open.tool_call_id() == call.tool_call_id())
        {
            return (Vec::new(), Some(at));
        }
        let mut sent = Vec::new();
        if self.open.len() >= MAX_OPEN {
            let oldest = self.open.remove(0);
            self.forget(oldest.tool_call_id());
            self.remember(&oldest);
            sent.push(oldest);
        }
        self.open.push(call);
        (sent, Some(self.open.len() - 1))
    }

    /// Remember that `call` was sent, while the bound leaves room.
    fn remember(&mut self, call: &HarnessToolCall) {
        if self.done.len() < MAX_DONE {
            self.done.insert(call.tool_call_id().to_owned());
        }
    }
}

/// Fold the fields a creation, an update or an ask carries into `call`: a field present
/// replaces the earlier value, an absent or `null` one leaves it.
fn apply(call: &mut HarnessToolCall, fields: &Value) {
    if let Some(title) = fields.get("title").and_then(Value::as_str) {
        call.set_title(title);
    }
    if let Some(kind) = fields.get("kind").and_then(Value::as_str) {
        call.set_kind(kind);
    }
    if let Some(status) = fields.get("status").and_then(Value::as_str) {
        call.set_status(status);
    }
    if let Some(locations) = fields.get("locations").and_then(Value::as_array) {
        let paths = locations
            .iter()
            .filter_map(|location| location.get("path").and_then(Value::as_str));
        call.set_locations(paths);
    }
    if let Some(bytes) = fields.get("rawInput").and_then(size_of) {
        call.set_raw_input_bytes(bytes);
    }
    if let Some(bytes) = fields.get("rawOutput").and_then(size_of) {
        call.set_raw_output_bytes(bytes);
    }
}

/// Add what an announcement (`fields`) states to its call's basis: facts only accumulate.
fn state(basis: &mut AskBasis, fields: &Value) {
    basis.reach.merge(&Reach::of(fields));
}

/// The size of `value` written as compact JSON, in bytes, counted without keeping the text;
/// `None` for `null`.
fn size_of(value: &Value) -> Option<u64> {
    if value.is_null() {
        return None;
    }
    let mut count = ByteCount(0);
    serde_json::to_writer(&mut count, value).ok()?;
    Some(count.0)
}

/// A writer that only counts the bytes written to it.
struct ByteCount(u64);

impl std::io::Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        self.0 = self.0.saturating_add(n);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// Send each call, in order, each image request a call made right after it
    /// (`image_requests.rs`), its references judged as its record is written; best effort, as
    /// every beat: a stream no one reads drops it.
    pub(super) async fn send_tool_calls(&mut self, calls: Vec<HarnessToolCall>) {
        for call in calls {
            let request = match self.image_requests.take(&call) {
                Some(taken) => Some(taken.judged(&mut self.walks).await),
                None => None,
            };
            let beat = HarnessEvent::ToolCallObserved {
                call: Box::new(call),
            };
            let _ = self.event_tx.send(Ok(beat)).await;
            if let Some(request) = request {
                let beat = HarnessEvent::ImageRequestObserved {
                    request: Box::new(request),
                };
                let _ = self.event_tx.send(Ok(beat)).await;
            }
        }
    }

    /// At a turn's end, on the agent path: send every call still open, at its last status.
    pub(super) async fn end_tool_calls(&mut self) {
        if self.completion.is_none() {
            let open = self.tool_calls.drain();
            self.send_tool_calls(open).await;
        }
    }
}

#[cfg(test)]
mod tests;
