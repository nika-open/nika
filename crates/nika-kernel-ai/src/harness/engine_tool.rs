// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's own tool server for one attempt of an agent task that declares `images.draw:`
//! (spec 02 §Harness images, `draw:`). [`EngineToolServer`] opens it; the session mounts it
//! through the [`HarnessToolMount`] it gives; each call of its tool reaches the engine as one
//! [`DrawCall`], answered once through its [`DrawReply`]. Dropping the [`EngineToolSession`]
//! stops the server, so it lives no longer than the attempt that opened it.
//!
//! The seam is executor-free, as the rest of this layer: the calls arrive on a `Stream` and the
//! answer lane is a boxed once-callback the implementation backs with its own channel. No type
//! here renders the bearer, a prompt or a path in its `Debug`.

use std::pin::Pin;

use futures_core::Stream;

use super::{HarnessError, HarnessToolMount, ImageReferences};

/// The start of the MCP server name the agent sees: each attempt's server is this prefix and 16
/// lowercase hexadecimal digits drawn for that attempt, so no server the seat already has bears
/// its name; Claude Code names its tool `mcp__<name>__draw_image` (spec 02 §Harness images).
pub const DRAW_SERVER_PREFIX: &str = "nika_draw_";

/// The one tool the server serves.
pub const DRAW_TOOL: &str = "draw_image";

/// The most reference images one call may name.
pub const DRAW_MAX_REFERENCES: usize = 8;

/// One `draw_image` call, its arguments as the server read them under the tool's strict input
/// schema. Its texts are the agent's: the `Debug` rendering gives their sizes alone.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DrawRequest {
    /// The prompt as the agent wrote it, not empty.
    pub prompt: String,
    /// `WIDTHxHEIGHT`; `None` for `auto` or an absent size (the builtin's default).
    pub size: Option<String>,
    /// The references the call names, each judged as a session path against the session
    /// directory; `None` when the call names no `references` argument.
    pub references: Option<ImageReferences>,
}

impl DrawRequest {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(
        prompt: impl Into<String>,
        size: Option<String>,
        references: Option<ImageReferences>,
    ) -> Self {
        Self {
            prompt: prompt.into(),
            size,
            references,
        }
    }
}

/// The sizes of the call's texts and the counts of its references, never the texts or paths.
impl core::fmt::Debug for DrawRequest {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DrawRequest")
            .field("prompt_bytes", &self.prompt.len())
            .field("size", &self.size)
            .field(
                "references",
                &self
                    .references
                    .as_ref()
                    .map(|judged| (judged.listed().len(), judged.more(), judged.outside())),
            )
            .finish()
    }
}

/// The engine's answer to one call.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DrawAnswer {
    /// The image drawn: its bytes, the type read from them, and the one line of text naming
    /// its index in the task's `images`, never a path.
    Image {
        /// The bytes the image model's provider returned.
        bytes: bytes::Bytes,
        /// `image/png` · `image/jpeg` · `image/gif` · `image/webp`.
        mime_type: String,
        /// The one line naming the image's index.
        text: String,
    },
    /// A tool error whose text states the rule alone, never a path or a provider's words.
    Refused {
        /// The rule.
        text: String,
    },
}

/// The image's type and size, never its bytes; a refusal's rule.
impl core::fmt::Debug for DrawAnswer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Image {
                bytes,
                mime_type,
                text,
            } => f
                .debug_struct("Image")
                .field("bytes", &bytes.len())
                .field("mime_type", mime_type)
                .field("text", text)
                .finish(),
            Self::Refused { text } => f.debug_struct("Refused").field("text", text).finish(),
        }
    }
}

/// One answer lane: a boxed once-callback (see the module), `Sync` so a session that holds a
/// call can be shared across its awaits. A lane dropped unanswered is answered by the server
/// with a tool error, never left open.
pub struct DrawReply {
    respond: Box<dyn FnOnce(DrawAnswer) + Send + Sync>,
}

impl DrawReply {
    /// Wrap the server's answer lane (INV-019).
    #[must_use]
    pub fn new(respond: Box<dyn FnOnce(DrawAnswer) + Send + Sync>) -> Self {
        Self { respond }
    }

    /// Deliver the engine's answer: one call, one answer.
    pub fn answer(self, answer: DrawAnswer) {
        (self.respond)(answer);
    }
}

impl core::fmt::Debug for DrawReply {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("DrawReply(..)")
    }
}

/// One call of the served tool and its answer lane.
#[derive(Debug)]
#[non_exhaustive]
pub struct DrawCall {
    /// The call's arguments.
    pub request: DrawRequest,
    /// Where its answer goes.
    pub reply: DrawReply,
}

impl DrawCall {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(request: DrawRequest, reply: DrawReply) -> Self {
        Self { request, reply }
    }
}

/// The calls of one served session, in the order they arrived; it ends when the server stops.
pub type DrawCallStream = Pin<Box<dyn Stream<Item = DrawCall> + Send + Sync>>;

/// One open server: what the session mounts and the calls it receives. Dropping it stops the
/// server: the port is closed and a call still waiting is answered with a tool error.
#[non_exhaustive]
pub struct EngineToolSession {
    /// The mount the session's request carries ([`super::HarnessRequest::with_tool_mount`]).
    pub mount: HarnessToolMount,
    /// The calls, each to be answered once.
    pub calls: DrawCallStream,
}

impl EngineToolSession {
    /// Construct (INV-019): `calls` owns the server, so dropping it stops the server.
    #[must_use]
    pub fn new(mount: HarnessToolMount, calls: DrawCallStream) -> Self {
        Self { mount, calls }
    }
}

/// The mount, its bearer left out ([`HarnessToolMount`]'s own rendering).
impl core::fmt::Debug for EngineToolSession {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("EngineToolSession")
            .field("mount", &self.mount)
            .finish_non_exhaustive()
    }
}

/// Opens the engine's tool server, once per attempt of a task that declares `images.draw:`.
pub trait EngineToolServer: Send + Sync {
    /// Start one server on the loopback interface, on a port the system picks, behind a bearer
    /// drawn fresh for it, judging each call's references as session paths of `session_dir`.
    /// Callable from any thread, inside an async runtime or not: it never waits.
    ///
    /// # Errors
    ///
    /// [`HarnessError::Session`] when no loopback port could be bound or no bearer drawn: the
    /// task fails before its first prompt.
    fn open(&self, session_dir: &std::path::Path) -> Result<EngineToolSession, HarnessError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The renderings give sizes and counts: no prompt text and no reference path.
    #[test]
    fn no_rendering_holds_a_prompt_or_a_path() {
        let judged = ImageReferences::from_judged([super::super::ImageReference::Outside]);
        let request = DrawRequest::new("a red boat", Some("64x64".to_owned()), Some(judged));
        let rendered = format!("{request:?}");
        assert_eq!(
            rendered,
            "DrawRequest { prompt_bytes: 10, size: Some(\"64x64\"), references: Some((0, 0, 1)) }"
        );
        let image = DrawAnswer::Image {
            bytes: bytes::Bytes::from_static(b"\x89PNG"),
            mime_type: "image/png".to_owned(),
            text: "image 0 of the task".to_owned(),
        };
        assert_eq!(
            format!("{image:?}"),
            "Image { bytes: 4, mime_type: \"image/png\", text: \"image 0 of the task\" }"
        );
    }

    /// The lane delivers the one answer it is given.
    #[test]
    fn a_reply_delivers_its_answer_once() {
        let (tx, rx) = std::sync::mpsc::channel();
        let reply = DrawReply::new(Box::new(move |answer| {
            let _ = tx.send(answer);
        }));
        reply.answer(DrawAnswer::Refused {
            text: "a call past max".to_owned(),
        });
        assert_eq!(
            rx.recv().ok(),
            Some(DrawAnswer::Refused {
                text: "a call past max".to_owned()
            })
        );
        assert_eq!(
            format!("{:?}", DrawReply::new(Box::new(|_| {}))),
            "DrawReply(..)"
        );
    }
}
