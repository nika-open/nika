// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A permission ask on the bridge path: read on the union of its own facts and every fact its
//! call announced ([`reach`]), placed in the workflow's vocabulary ([`anchor`], [`state_walk`]),
//! and handed to the engine with what it reaches beyond its kind. The engine's judge decides;
//! nothing here allows.

use nika_kernel::ai::harness::{
    HarnessError, HarnessEscalation, HarnessEvent, HarnessToolCall, PermissionDecision,
    PermissionReply,
};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;

use super::{Driver, ReplyGuard, anchor, parse_payload, reach, state_walk, tool_calls};
use crate::wire::{self, PermissionRequestIn};

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    pub(super) async fn on_permission_ask(
        &mut self,
        (session_id, id, params): (&str, Value, Value),
        root: &std::path::Path,
        ptx: &mpsc::UnboundedSender<(Value, PermissionDecision, Vec<wire::PermissionOptionIn>)>,
    ) -> Result<(), HarnessError> {
        // The request-level `_meta` (codex-acp's `Allow network access?`) is read before the
        // typed payload drops it (NIK-266).
        let meta = params.get("_meta").cloned();
        let ask: PermissionRequestIn = parse_payload(params, "session/request_permission")?;
        // B5: the judgeable facts ride beside the question, read on the union of the ask's own
        // facts and every fact its call announced (`reach`), never on one side alone.
        let mut judged = self.judged(&ask.tool_call);
        // An ask of another session is judged here as one no grant can judge, as the engine's own
        // tool path reads it only for this session.
        if ask.session_id != session_id {
            judged.unverifiable = Some("is an ask of another session".to_owned());
        }
        let about = tool_calls::id_of(&ask.tool_call).map(str::to_owned);
        // The call the ask is about is marked asked; the reply lane carries its id.
        let pushed_out = self.tool_calls.asked(&ask.tool_call);
        self.note_image_request(&ask.tool_call, &pushed_out);
        self.send_tool_calls(pushed_out).await;
        let mut escalation = self.ask_escalation(&ask.tool_call, meta.as_ref(), &judged);
        // The question's head: the ask's tool and kind, each named. The facts the gate judges
        // ride beside it, and the bridge shows them; the agent's own words (its title, its
        // command, its URL) are never shown or kept.
        let question = judged.head();
        let reach::Judged {
            kind,
            locations,
            command,
            command_prose,
            url,
            search,
            move_ends,
            ..
        } = judged;
        let locations = self
            .located(locations, kind.as_deref(), root, &mut escalation)
            .await;
        // A move's two ends, each placed on its own (a link or a `..` may land both on one
        // file), ride apart from its locations: a context path never stands for one.
        if let Some((source, destination)) = move_ends {
            let source = anchor::anchor(vec![source], root, &mut self.walks).await;
            let destination = anchor::anchor(vec![destination], root, &mut self.walks).await;
            escalation = escalation.with_move(source, destination);
        }
        // The drop-reads-as-Deny guard: if the engine never answers,
        // the closure is DROPPED, the guard fires with no options, the
        // agent hears `cancelled` — fail-closed, never a hang (A-5 twin).
        let reply = {
            let mut guard = ReplyGuard {
                tx: Some(ptx.clone()),
                id,
                options: ask.options,
            };
            let reply = PermissionReply::new(Box::new(move |decision| guard.answer(decision)));
            match &about {
                Some(id) => reply.about(id),
                None => reply,
            }
        };
        let event = if escalation.is_empty() {
            HarnessEvent::PermissionAsked {
                question,
                reply,
                kind,
                locations,
                command,
                url,
                search,
                command_prose,
            }
        } else {
            HarnessEvent::EscalationAsked {
                question,
                reply,
                kind,
                command,
                command_prose,
                url,
                locations,
                escalation,
            }
        };
        let _ = self.event_tx.send(Ok(event)).await;
        Ok(())
    }

    /// Where an ask reaches, in the workflow's vocabulary (NIK-266): root-relative inside the
    /// session `root`, absolute outside, plus each path's physical identity when a link or `..`
    /// moves it. A search reads every folder under its roots: each state folder found there is
    /// judged beside them, and a subtree that cannot be looked through refuses the ask.
    async fn located(
        &mut self,
        locations: Vec<String>,
        kind: Option<&str>,
        root: &std::path::Path,
        escalation: &mut HarnessEscalation,
    ) -> Vec<String> {
        let mut locations = anchor::anchor(locations, root, &mut self.walks).await;
        if kind == Some("search") {
            match state_walk::found(&locations, root, &mut self.walks).await {
                Ok(found) => locations.extend(found),
                Err(why) if escalation.refusal.is_none() => {
                    *escalation = std::mem::take(escalation).with_refusal(why);
                }
                Err(_) => {}
            }
        }
        locations
    }

    /// What the ask `tool_call` is judged with ([`reach::judged`]): its own facts and every fact
    /// its call announced, read before the ask is followed. A kind-less ask takes its call's one
    /// effect kind only on a release measured asking so ([`Self::asks_as_measured_air`]); a web
    /// search is read only on the Claude Code adapter.
    pub(super) fn judged(&self, tool_call: &Value) -> reach::Judged {
        let own = reach::Reach::of(tool_call);
        let about = tool_calls::id_of(tool_call);
        // `None`: a call the session no longer follows; an ask that names no call is read as
        // one about a call never announced.
        let basis = match about {
            Some(id) => self.tool_calls.announced(id),
            None => Some(reach::AskBasis::default()),
        };
        let seat = (self.agent_name.as_deref())
            .and_then(nika_types::access::HarnessBoundary::for_agent)
            .map(|row| row.seat);
        let gates = reach::Gates {
            inherit: self.asks_as_measured_air(),
            seat: match seat {
                Some("claude-code") => reach::Seat::Claude,
                Some("codex") => reach::Seat::Codex,
                _ => reach::Seat::Other,
            },
            over_long: about.is_some_and(|id| id.len() > HarnessToolCall::MAX_ID_BYTES),
        };
        let mut judged = reach::judged(&own, basis.as_ref(), gates);
        // A call no longer followed keeps whether it announced a command: an ask about it still
        // names one.
        if basis.is_none() && about.is_some_and(|id| self.tool_calls.named_a_command(id)) {
            judged.names_a_command = true;
        }
        judged
    }

    /// What an ask reaches beyond its kind, read on the union it is judged with (`judged`):
    /// what its own words reach (NIK-266: network access, a wider harness sandbox, one of the
    /// harness's own MCP tool calls), then every sandbox widening, network title target and MCP
    /// marker its call or it stated; then, on a command (NIK-274: under a mode that runs ordinary
    /// commands sandboxed unasked, any command ask asks to leave that sandbox; beside a widening,
    /// the witness names the command it is for), the command judged; last, why no grant can
    /// judge the ask, whose call then stands for none of its later asks.
    fn ask_escalation(
        &mut self,
        tool_call: &Value,
        meta: Option<&Value>,
        judged: &reach::Judged,
    ) -> HarnessEscalation {
        let of = (judged.kind.as_deref(), judged.url.as_deref());
        let mut escalation = wire::escalation_beyond_kind(tool_call, meta, of);
        // The union holds every widening the ask and its call stated, the ask's own among them.
        if let Some(widens) = &judged.widens {
            escalation = escalation.with_widens(widens.clone());
        }
        // Every target the ask and its call name shows: the ask's own first, then its call's.
        if let Some(network) = merged(escalation.network.as_deref(), judged.network.as_deref()) {
            escalation = escalation.with_network(network);
        }
        // An approval the marker alone flags is named by what else the ask or its call names of
        // the harness's own MCP servers and tools, when anything does.
        if let Some(mcp) = merged(escalation.mcp.as_deref(), judged.mcp.as_deref()) {
            let named: Vec<&str> = (mcp.split(" · "))
                .filter(|call| *call != wire::MCP_UNNAMED)
                .collect();
            let mcp = if named.is_empty() {
                mcp.clone()
            } else {
                named.join(" · ")
            };
            escalation = escalation.with_mcp(mcp);
        }
        if let Some(why) = &judged.refusal {
            escalation = escalation.with_refusal(why.clone());
        }
        // A command no single text holds (two of them, one of another shape) still marks the
        // ask: it is refused as the command it is.
        if judged.names_a_command && judged.command.is_empty() && judged.command_prose.is_none() {
            escalation = escalation.with_escalated_command("a command Nika could not read as one");
        }
        if of.0 == Some("execute") {
            let leaves = escalation.is_empty() && self.commands_escalate();
            if leaves || escalation.widens.is_some() {
                // The command itself, held for the bridge, which shows only its program and
                // the hosts it reaches.
                let named = (judged.command_text())
                    .or_else(|| leaves.then(|| "an unnamed command".to_owned()));
                if let Some(command) = named {
                    escalation = escalation.with_escalated_command(command);
                }
            }
        }
        // An MCP approval is put to a person only when it names a server and a tool, both read
        // whole, and nothing else but the generic elicitation marker; anything less is unnamed.
        let unnamed = (escalation.mcp.as_deref()).is_some_and(|calls| {
            let whole = |call: &&str| wire::names_server_and_tool(call);
            let calls: Vec<&str> = calls.split(" · ").collect();
            !calls.iter().any(whole)
                || (calls.iter()).any(|call| !whole(call) && *call != wire::MCP_ELICITATION)
        });
        let unverifiable = (judged.unverifiable.clone()).or_else(|| {
            unnamed.then(|| {
                "approves an MCP tool call whose server and tool it does not name whole".to_owned()
            })
        });
        if let Some(what) = &unverifiable {
            escalation = escalation.with_unverifiable(what.clone());
            if let Some(id) = tool_calls::id_of(tool_call) {
                self.tool_calls.conflict(id);
            }
        }
        escalation
    }
}

/// The targets `own` and `union` name (each joined with ` · `), `own`'s first, each once: held
/// for the bridge, which shows only the hosts they reach.
fn merged(own: Option<&str>, union: Option<&str>) -> Option<String> {
    let mut targets: Vec<&str> = Vec::new();
    for target in own
        .into_iter()
        .chain(union)
        .flat_map(|joined| joined.split(" · "))
    {
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    (!targets.is_empty()).then(|| targets.join(" · "))
}
