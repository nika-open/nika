// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's own tool server on an agent session (spec 02 §Harness images, `draw:`): the
//! request's `HarnessToolMount`, admitted on the session's `initialize` answer, named in its
//! `session/new`, the asks about its tools answered by the client itself, and the session's
//! idle deadline held off while a call of one of them is open.
//!
//! - **Admission.** Only an agent session on the `claude-code` seat mounts the server, and only
//!   over HTTP: its `initialize` answer must advertise `agentCapabilities.mcpCapabilities.http`.
//!   Another seat, a one-shot completion profile or a session without that capability refuses
//!   before `session/new` with the client's own refusal (`HarnessError::Refused`), as a session
//!   that does not advertise image prompts does (`prompt.rs`): the mount is never dropped. The
//!   seat is the row the spawner launched, else the seat of the adapter that answered
//!   `initialize`.
//! - **The mount.** `session/new` names exactly this one server, in the entry a conversation
//!   sends Claude Code (`crate::conversation::mounts`): `type: http`, the server's name, its URL
//!   and the bearer in an `Authorization` header. The bearer goes nowhere else.
//! - **Asks.** A `session/request_permission` of this session about one of the offered tools,
//!   read exactly (`crate::conversation::engine_tool_ask`: its `_meta.claudeCode.mcpServer.name`
//!   is this attempt's server name and its `_meta.claudeCode.toolName` is
//!   `mcp__<server>__<tool>`, the two keys claude-agent-acp 0.81.1 sets; claude-agent-acp
//!   0.118.1 asks with the server alone, about a call whose announcement named the tool that
//!   way, `crate::conversation::claude_update_ask`; any other ask is any other ask), is answered by the client with the first `allow_once` option the harness
//!   offers,
//!   `cancelled` when it offers none, never `allow_always` (`crate::conversation::answer`). The
//!   ask is not handed to the caller and no permits bridge judges it: the client sends the
//!   caller its decision instead, one `HarnessEvent::EngineToolAllowed` naming the call the ask
//!   named and the offered tool, before the call's row, which records that it was asked (spec
//!   02 §Harness images, *The permission*: the consumer writes that decision as a frame). Every
//!   other ask reaches the caller as before. After a stop such an ask is answered `cancelled`,
//!   like every ask then, and is still not handed over: the client sends its refusal instead,
//!   one `HarnessEvent::EngineToolRefused`, before the call's row, so that row too joins a
//!   decision.
//! - **Idle.** While a call of an offered tool is open (reported by a `tool_call` the looser
//!   `crate::conversation::nika_tool` reads as one, neither
//!   `completed` nor `failed` since), the next frame read waits up to `OPEN_CALL_WAIT` instead
//!   of the session's idle deadline, when that deadline is shorter: a render takes minutes and
//!   the seat may send nothing meanwhile. The server bounds each call itself; the ceiling only
//!   ends a seat that never reports the end of a call. Once no such call is open the idle
//!   deadline applies again, and a turn's end closes every call it left open.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use nika_kernel::ai::harness::{
    HarnessError, HarnessEvent, HarnessRequest, HarnessToolCall, HarnessToolMount,
    PermissionDecision,
};
use nika_types::access::HarnessBoundary;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;

use super::{Driver, parse_payload, session_err, tool_calls};
use crate::authoring::acp::{Profile, refusal};
use crate::conversation::{self as law, ToolOffer, Transport};
use crate::wire::{self, PermissionRequestIn};

/// How long the next frame read waits while a call of an offered tool is open, when the
/// session's idle deadline is shorter: far above a render (60 to 180 s), so that only a seat
/// that never reports the end of a call meets it.
pub(super) const OPEN_CALL_WAIT: Duration = Duration::from_secs(15 * 60);

/// The refusal of a mount on a session that is not an agent session of the `claude-code` seat.
const NOT_THIS_SEAT: &str = "the engine's tool server (`images.draw`) is mounted only on an \
    agent session of the `claude-code` seat, so this session cannot carry it; no session was \
    opened";

/// The refusal of a mount on a session that does not advertise HTTP MCP servers.
const NO_HTTP: &str = "the agent does not advertise HTTP MCP servers (initialize \
    agentCapabilities.mcpCapabilities.http), so the engine's tool server (`images.draw`) cannot \
    be mounted on its session; no session was opened";

/// The engine's tool server as one admitted session mounts it, and the open calls of its tools.
pub(super) struct Mount {
    /// The server in the conversation's terms: its name, its tools and its HTTP endpoint.
    offer: ToolOffer,
    /// The ids of the open calls of an offered tool, each under the id's receive bound, at
    /// most `tool_calls::MAX_OPEN`: a call past it is not held open, so the idle deadline
    /// applies to it.
    open: BTreeSet<String>,
    /// The offered tool each open call was announced as, read exactly
    /// ([`law::announced_engine_tool`]), by the same bounded id: what a claude-agent-acp 0.118.1
    /// ask, which names only the server, is about ([`law::claude_update_ask`]).
    announced: BTreeMap<String, String>,
}

impl Mount {
    /// The `mcpServers` of `session/new`: exactly this server, over HTTP, as Claude Code
    /// mounts it.
    fn servers(&self) -> Vec<Value> {
        law::mounts(&self.offer, Transport::Http, Profile::ClaudeCode)
    }

    /// Whether `ask` is this session's and about one of the offered tools ([`Self::tool`]).
    fn serves(&self, ask: &PermissionRequestIn, session_id: &str) -> bool {
        ask.session_id == session_id && self.tool(ask).is_some()
    }

    /// The offered tool `ask` is about, read exactly: its `_meta` names this attempt's server
    /// and the tool ([`law::engine_tool_ask`], claude-agent-acp 0.81.1), or names this server
    /// and no tool, about a call announced as one of them ([`law::claude_update_ask`],
    /// claude-agent-acp 0.118.1).
    fn tool(&self, ask: &PermissionRequestIn) -> Option<String> {
        law::engine_tool_ask(&ask.tool_call, &self.offer).or_else(|| {
            let call = law::claude_update_ask(&ask.tool_call, &self.offer.name)?;
            let id = HarnessToolCall::new(call).tool_call_id().to_owned();
            self.announced.get(&id).cloned()
        })
    }

    /// Follow the call a session update reports: a call that names an offered tool is open
    /// until it reports `completed` or `failed`; a frame that names another tool closes it; a
    /// frame that names none keeps what the call was. A call reported without a status is
    /// pending (the protocol's default); an update without one changes nothing.
    fn track(&mut self, update: &Value) {
        let word = update.get("sessionUpdate").and_then(Value::as_str);
        if !matches!(word, Some("tool_call" | "tool_call_update")) {
            return;
        }
        let Some(id) = tool_calls::id_of(update) else {
            return;
        };
        let id = HarnessToolCall::new(id).tool_call_id().to_owned();
        let status = update.get("status").and_then(Value::as_str);
        if matches!(status, Some("completed" | "failed")) {
            self.open.remove(&id);
            self.announced.remove(&id);
            return;
        }
        if (status.is_none() && word == Some("tool_call_update")) || !law::names_tool(update) {
            return;
        }
        match law::announced_engine_tool(update, &self.offer) {
            Some(tool) if self.announced.len() < tool_calls::MAX_OPEN => {
                self.announced.insert(id.clone(), tool);
            }
            _ => {
                self.announced.remove(&id);
            }
        }
        if law::nika_tool(update, &self.offer).is_some() {
            self.opened(id);
        } else {
            self.open.remove(&id);
        }
    }

    /// Hold the call `id` open, while the bound leaves room.
    fn opened(&mut self, id: String) {
        if self.open.len() < tool_calls::MAX_OPEN {
            self.open.insert(id);
        }
    }

    /// Whether a call of an offered tool is open.
    fn holds_open_call(&self) -> bool {
        !self.open.is_empty()
    }
}

/// The mount `mount` for a session whose `initialize` answered `init`, on the registry seat
/// `seat` (`None`: no seat could be placed), under a one-shot completion profile when
/// `one_shot` (the module's admission).
fn admit(
    init: &Value,
    seat: Option<&str>,
    one_shot: bool,
    mount: &HarnessToolMount,
) -> Result<Mount, HarnessError> {
    if one_shot || seat.and_then(Profile::for_seat) != Some(Profile::ClaudeCode) {
        return Err(refusal(NOT_THIS_SEAT));
    }
    if !law::advertises_http(init) {
        return Err(refusal(NO_HTTP));
    }
    let offer = ToolOffer::new(mount.server.clone(), mount.tools.clone())
        .with_http(mount.url.clone(), mount.bearer());
    Ok(Mount {
        offer,
        open: BTreeSet::new(),
        announced: BTreeMap::new(),
    })
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// The request's mount, admitted on the `initialize` answer `init` once the adapter that
    /// gave it is recorded (the module's admission); `None` when the request carries none.
    pub(super) fn admit_mount(
        &self,
        init: &Value,
        request: &HarnessRequest,
    ) -> Result<Option<Mount>, HarnessError> {
        let Some(mount) = &request.tool_mount else {
            return Ok(None);
        };
        let reported = (self.agent_name.as_deref())
            .and_then(HarnessBoundary::for_agent)
            .map(|row| row.seat);
        let seat = self.seat.as_deref().or(reported);
        admit(init, seat, self.completion.is_some(), mount).map(Some)
    }

    /// The `mcpServers` of `session/new`: the mounted server, or none.
    pub(super) fn mcp_servers(&self) -> Vec<Value> {
        self.mount.as_ref().map_or_else(Vec::new, Mount::servers)
    }

    /// How long the next frame read of a turn may wait: the idle deadline, or up to
    /// `OPEN_CALL_WAIT` while a call of an offered tool is open.
    pub(super) fn frame_wait(&self) -> Duration {
        match &self.mount {
            Some(mount) if mount.holds_open_call() => self.idle.max(OPEN_CALL_WAIT),
            _ => self.idle,
        }
    }

    /// Follow the calls of the offered tools that an agent-path update reports.
    pub(super) fn track_mounted(&mut self, update: &Value) {
        if let Some(mount) = &mut self.mount {
            mount.track(update);
        }
    }

    /// A turn ended: every call of an offered tool it left open ends with it.
    pub(super) fn end_mounted_calls(&mut self) {
        if let Some(mount) = &mut self.mount {
            mount.open.clear();
            mount.announced.clear();
        }
    }

    /// The ask `params` when it is this session's and about one of the mounted server's
    /// offered tools; `None` for every other ask, and on a session that mounts nothing.
    ///
    /// # Errors
    /// The ask is not a permission request this client reads, on a session that mounts a
    /// server: the same refusal the caller's own path gives it.
    pub(super) fn engine_ask(
        &self,
        session_id: &str,
        params: &Value,
    ) -> Result<Option<PermissionRequestIn>, HarnessError> {
        let Some(mount) = &self.mount else {
            return Ok(None);
        };
        let ask: PermissionRequestIn = parse_payload(params.clone(), "session/request_permission")?;
        let served = mount.serves(&ask, session_id)
            && (mount.tool(&ask)).is_some_and(|tool| self.agrees_with_its_call(&ask, &tool));
        Ok(served.then_some(ask))
    }

    /// Whether the call `ask` is about announced the offered tool `tool` and nothing else: a
    /// call the session follows (or one never announced), never left unjudged, that names no
    /// command (nor does the ask), whose announcements named no tool or `mcp__<server>__<tool>`
    /// alone. A call announced as another
    /// tool, or renamed, is judged on the bridge like any other ask.
    fn agrees_with_its_call(&self, ask: &PermissionRequestIn, tool: &str) -> bool {
        let Some(mount) = &self.mount else {
            return false;
        };
        let named = format!("mcp__{}__{tool}", mount.offer.name);
        let basis = match tool_calls::id_of(&ask.tool_call) {
            Some(id) => self.tool_calls.announced(id),
            None => Some(super::reach::AskBasis::default()),
        };
        // A call or an ask that names a command is a command, judged and refused on the bridge.
        let own = super::reach::Reach::of(&ask.tool_call);
        !own.commanded
            && basis.is_some_and(|basis| {
                !basis.conflicted
                    && !basis.reach.commanded
                    && basis
                        .reach
                        .tools
                        .iter()
                        .all(|announced| *announced == named)
            })
    }

    /// The call `ask` is about is marked asked, as the caller's path marks it: its row says
    /// the harness asked.
    pub(super) async fn note_engine_ask(&mut self, ask: &PermissionRequestIn) {
        let pushed_out = self.tool_calls.asked(&ask.tool_call);
        self.note_image_request(&ask.tool_call, &pushed_out);
        self.send_tool_calls(pushed_out).await;
    }

    /// One permission ask of the turn: an ask about the engine's own tool is answered here
    /// ([`Self::answer_engine_ask`]); any other is counted pending, then judged by the bridge.
    pub(super) async fn on_ask(
        &mut self,
        session_id: &str,
        (id, params): (Value, Value),
        request: &HarnessRequest,
        ptx: &mpsc::UnboundedSender<(Value, PermissionDecision, Vec<wire::PermissionOptionIn>)>,
        asks: &mut super::stop::Pending,
    ) -> Result<(), HarnessError> {
        if !self.answer_engine_ask(session_id, &id, &params).await? {
            asks.asked(id.clone());
            self.on_permission_ask((session_id, id, params), &request.cwd, ptx)
                .await?;
        }
        Ok(())
    }

    /// Answer the ask `id` (its `params`) during a turn, when it is about one of the mounted
    /// server's offered tools: `allow_once`, its call held open, the ask never handed to the
    /// caller, which receives its decision instead (`HarnessEvent::EngineToolAllowed`, sent
    /// before anything else of the ask). Returns whether it was answered here.
    pub(super) async fn answer_engine_ask(
        &mut self,
        session_id: &str,
        id: &Value,
        params: &Value,
    ) -> Result<bool, HarnessError> {
        let Some(ask) = self.engine_ask(session_id, params)? else {
            return Ok(false);
        };
        let (tool_call_id, tool) = self.engine_ask_names(&ask);
        if let (Some(mount), Some(call)) = (self.mount.as_mut(), &tool_call_id) {
            mount.opened(call.clone());
        }
        // The ask's decision, before its call's row (spec 02 §Harness images, *The permission*):
        // best effort, as every beat.
        let decision = HarnessEvent::EngineToolAllowed { tool_call_id, tool };
        let _ = self.event_tx.send(Ok(decision)).await;
        self.note_engine_ask(&ask).await;
        let result = law::answer(true, &ask.options);
        let line = wire::response_line(id, &result).map_err(session_err)?;
        self.write_line(&line).await?;
        Ok(true)
    }

    /// An ask about one of the mounted server's offered tools after the stop: its refusal sent
    /// to the caller (`HarnessEvent::EngineToolRefused`) before its call is marked asked, the
    /// ask never handed over. The caller of this answers it `cancelled`, as every ask then.
    pub(super) async fn refuse_engine_ask(&mut self, ask: &PermissionRequestIn) {
        let (tool_call_id, tool) = self.engine_ask_names(ask);
        let decision = HarnessEvent::EngineToolRefused { tool_call_id, tool };
        let _ = self.event_tx.send(Ok(decision)).await;
        self.note_engine_ask(ask).await;
    }

    /// The call an ask about an offered tool names, bounded like a row's id, and the tool.
    fn engine_ask_names(&self, ask: &PermissionRequestIn) -> (Option<String>, String) {
        let tool_call_id = tool_calls::id_of(&ask.tool_call)
            .map(|call| HarnessToolCall::new(call).tool_call_id().to_owned());
        let tool = (self.mount.as_ref())
            .and_then(|mount| mount.tool(ask))
            .unwrap_or_default();
        (tool_call_id, tool)
    }
}

#[cfg(test)]
mod tests;
