// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The session's own `initialize` — the one handshake of a session — and
//! the `session/new` that follows it.
//!
//! A wrapper-class adapter (codex-acp, claude-agent-acp …) has no version
//! flag: its identity is the `agentInfo` it reports on `initialize`. A
//! spawner used to learn it from a standalone probe, which launched the
//! session argv, asked `initialize` and ended the process, before launching
//! the same argv again for the session. The session asks the same question
//! as its first frame, so the spawner now lends its judgment
//! ([`StartJudge`]) and the answer is judged here, before `session/new`:
//! identity before dialect, on one process.
//!
//! A judged start keeps the standalone probe's failure classes, so a task's
//! retry policy reads the same facts as before. An adapter that closes its
//! pipe before answering, answers as another program or sits outside its pin
//! is [`HarnessError::Unavailable`], which no retry heals. An adapter that
//! does not answer within the probe deadline ([`crate::probe::deadline`]) is
//! unanswered, like every probe past it: a transient
//! [`HarnessError::Session`], as the same silence already is under a shorter
//! frame deadline. A transport error
//! stays a session death. Without a judge (a lent transport, a scripted
//! peer) nothing changes: the answer is awaited under the idle deadline.

use std::time::Duration;

use nika_kernel::ai::harness::{HarnessError, HarnessRequest};
use nika_types::access::HarnessBoundary;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::{
    Driver, ID_INITIALIZE, ID_SESSION_NEW, PIPE_CLOSED, parse_payload, prompt, session_err,
};
use crate::authoring::acp::Milestone;
use crate::wire::{self, InitializeParams, NewSessionParams};

/// How long a judged session waits for its `initialize` answer: the probe
/// deadline the standalone probe gives the same question (a cold wrapper
/// resolve fits in it; a silent adapter is unanswered, never a hang).
pub(crate) fn start_timeout() -> Duration {
    crate::probe::deadline()
}

/// A judgment of an `initialize` result: admitted, or the refusal.
type Judgment = dyn Fn(&Value) -> Result<(), HarnessError> + Send;

/// What a spawner lends the session it opens: the adapter it launched and, when that adapter's
/// identity is its `initialize` answer, what that answer must say.
pub(crate) struct StartJudge {
    adapter: String,
    judge: Option<Box<Judgment>>,
    /// Where the row's application keeps a session's images, under the home its process runs
    /// with, when the row names such a folder (`crate::session_folder`).
    session_folder: Option<crate::session_folder::SessionFolder>,
    /// The named profile the spawner launched the process with: the seat's launch option and
    /// the name sent (spec 01 §run). The session records both; it reads no profile back.
    named_profile: Option<(&'static str, String)>,
}

impl StartJudge {
    /// Judge the `initialize` result of the adapter `adapter` with `judge`.
    pub(crate) fn new(
        adapter: impl Into<String>,
        judge: impl Fn(&Value) -> Result<(), HarnessError> + Send + 'static,
    ) -> Self {
        Self {
            adapter: adapter.into(),
            judge: Some(Box::new(judge)),
            session_folder: None,
            named_profile: None,
        }
    }

    /// The adapter `adapter` was launched and its identity was proven before the spawn: its
    /// `initialize` answer is awaited like any other session's, and the session still knows
    /// which row it runs.
    pub(crate) fn launched(adapter: impl Into<String>) -> Self {
        Self {
            adapter: adapter.into(),
            judge: None,
            session_folder: None,
            named_profile: None,
        }
    }

    /// The session's application keeps the images a session makes in `folder`: a task that
    /// declares `images:` reads it after its turns.
    #[must_use]
    pub(crate) fn with_session_folder(
        mut self,
        folder: Option<crate::session_folder::SessionFolder>,
    ) -> Self {
        self.session_folder = folder;
        self
    }

    /// The session folder the spawner named, handed to the session once.
    pub(crate) fn take_session_folder(&mut self) -> Option<crate::session_folder::SessionFolder> {
        self.session_folder.take()
    }

    /// The process was launched with the named profile `named`: its launch option and name.
    #[must_use]
    pub(crate) fn with_named_profile(mut self, named: Option<(&'static str, String)>) -> Self {
        self.named_profile = named;
        self
    }

    /// The named profile the spawner launched with, handed to the session once.
    pub(crate) fn take_named_profile(&mut self) -> Option<(&'static str, String)> {
        self.named_profile.take()
    }

    /// The id of the row the spawner launched.
    pub(crate) fn adapter(&self) -> &str {
        &self.adapter
    }

    /// Whether the `initialize` answer is judged with the spawner's judgment.
    #[cfg(test)]
    pub(crate) fn judges(&self) -> bool {
        self.judge.is_some()
    }

    fn unavailable(&self, what: &str) -> HarnessError {
        HarnessError::Unavailable {
            reason: format!("adapter `{}`: {what}", self.adapter),
        }
    }
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// Send `initialize`, await its answer and admit the agent: the
    /// spawner's judgment when it lent one, the completion profile's own
    /// identity, the image prompts the request needs, the engine's tool
    /// server it mounts (`mount.rs`) and protocol v1. The adapter's name and
    /// release are kept for the measured rows that key on them, and whether
    /// it lets a client set the session's title.
    pub(super) async fn initialize(
        &mut self,
        request: &HarnessRequest,
    ) -> Result<(), HarnessError> {
        self.send_request(
            ID_INITIALIZE,
            wire::METHOD_INITIALIZE,
            &InitializeParams {
                protocol_version: wire::PROTOCOL_V1,
                client_capabilities: wire::client_capabilities(),
                client_info: wire::ClientInfo::NIKA,
            },
        )
        .await?;
        let value = self.initialize_answer().await?;
        if let Some(completion) = self.completion {
            crate::authoring::acp::admit(&value, completion)?;
        }
        prompt::admit_images(&value, &request.images)?;
        self.record_agent(&value);
        self.mount = self.admit_mount(&value, request)?;
        self.title_offered = super::title::advertised(&value);
        self.known_models_offered = super::known::advertised(&value);
        self.close_offered = super::close::advertised(&value);
        let init: wire::InitializeResult = parse_payload(value, "initialize")?;
        if init.protocol_version != wire::PROTOCOL_V1 {
            return Err(HarnessError::Refused {
                reason: format!(
                    "agent settled on protocol v{} — this client speaks v1 only \
                     (the schema-diff gate's runtime twin)",
                    init.protocol_version
                ),
            });
        }
        Milestone::InitializeAccepted.reached(self.progress.as_ref());
        Ok(())
    }

    /// The handshake and `session/new`, the same for a run and for an offer: the agent is
    /// admitted on its `initialize` answer, then the session is opened at the request's root
    /// with the options this seat's sessions send and the engine's tool server it admitted, if
    /// any (`mount.rs`).
    pub(super) async fn open_session(
        &mut self,
        request: &HarnessRequest,
    ) -> Result<wire::NewSessionResult, HarnessError> {
        self.initialize(request).await?;
        self.follow_the_reported_agent();

        let mut params = serde_json::to_value(NewSessionParams {
            cwd: request.cwd.clone(),
            mcp_servers: self.mcp_servers(),
        })
        .map_err(session_err)?;
        let (meta, one_shot) = (self.meta.take(), self.completion.is_some());
        let meta = crate::authoring::acp::carry_max_turns(meta, request.max_turns, one_shot)?;
        if let Some(meta) = meta {
            params["_meta"] = meta;
        }
        // The project a request's references are judged against is the directory sent here.
        self.image_requests.open_in(&request.cwd);
        self.send_request(ID_SESSION_NEW, wire::METHOD_SESSION_NEW, &params)
            .await?;
        let session: wire::NewSessionResult =
            self.await_response(ID_SESSION_NEW, "session/new").await?;
        Milestone::SessionCreated.reached(self.progress.as_ref());
        Ok(session)
    }

    /// An agent session's options follow the adapter that answered `initialize`, the name its
    /// boundary row is found by: a row declared under another id opens the session that
    /// row's `permit_checked` text describes. Options the spawner chose are kept as given,
    /// and a one-shot keeps its audited profile.
    fn follow_the_reported_agent(&mut self) {
        if self.meta.is_some() || self.completion.is_some() {
            return;
        }
        self.meta = (self.agent_name.as_deref())
            .and_then(HarnessBoundary::for_agent)
            .and_then(|row| crate::authoring::acp::agent_meta(row.seat));
    }

    /// The `initialize` result, judged by the spawner when it lent a judge.
    async fn initialize_answer(&mut self) -> Result<Value, HarnessError> {
        let Some((start, judge)) = (self.start.take())
            .and_then(|mut start| start.judge.take().map(|judge| (start, judge)))
        else {
            return self.await_response(ID_INITIALIZE, "initialize").await;
        };
        let (probe, idle) = (start_timeout(), self.idle);
        let answer = self.await_response::<Value>(ID_INITIALIZE, "initialize");
        let value = match tokio::time::timeout(probe.min(idle), answer).await {
            Err(_) if probe <= idle => {
                return Err(crate::probe::unanswered(&format!(
                    "adapter `{}`: the initialize handshake",
                    start.adapter
                )));
            }
            // The call's own deadline came first (#2305): whichever timer fires, the start ends
            // on that deadline, never on the probe's.
            Err(_) => {
                return Err(HarnessError::Session {
                    reason: format!(
                        "transport: the agent did not answer `initialize` within {}s (idle \
                         deadline) — the session is abandoned",
                        idle.as_secs_f32()
                    ),
                });
            }
            Ok(Err(HarnessError::Session { reason })) if reason == PIPE_CLOSED => {
                return Err(
                    start.unavailable("the adapter closed its pipe without answering initialize")
                );
            }
            Ok(answered) => answered?,
        };
        judge(&value)?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests;
