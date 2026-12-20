// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's tool server on an agent session, over a scripted duplex peer that answers as
//! claude-agent-acp 0.81.1 does: mounted only on the `claude-code` seat over HTTP, refused
//! before `session/new` everywhere else, the asks about its tool answered `allow_once` by the
//! client and never handed over while every other ask still is, and the idle deadline held off
//! while a call of its tool is open.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::pin::Pin;
use std::time::Duration;

use futures_core::Stream;
use nika_kernel::ai::harness::{
    HarnessError, HarnessEvent, HarnessEventStream, HarnessRequest, HarnessStop, HarnessToolCall,
    HarnessToolMount, PermissionDecision, ToolCallStatus,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::{Mount, NO_HTTP, NOT_THIS_SEAT, admit};
use crate::authoring::acp::agent_meta;
use crate::conversation::{self as law, ToolOffer};

/// The server's key in these scripts: named so that no rule on secret names reads it, and
/// asserted absent from every beat and refusal.
const KEY_TEXT: &str = "9c2e4b71d05a4f3e8b6a1c7d2e9f0a3b";
const URL: &str = "http://127.0.0.1:4242/mcp";
const CLAUDE: &str = "@agentclientprotocol/claude-agent-acp";
const SESSION: &str = "s-mount";
/// The attempt's server name, as the engine draws one.
const SERVER: &str = "nika_draw_0123456789abcdef";
/// The engine's tool as Claude Code names it.
const DRAW: &str = "mcp__nika_draw_0123456789abcdef__draw_image";
const FAST_IDLE: Duration = Duration::from_millis(80);

fn mount() -> HarnessToolMount {
    HarnessToolMount::new(SERVER, vec!["draw_image".to_owned()], URL, KEY_TEXT)
}

fn initialized(name: &str, http: bool) -> Value {
    json!({"protocolVersion": 1, "agentInfo": {"name": name, "version": "0.81.1"},
        "agentCapabilities": {"mcpCapabilities": {"http": http, "sse": false}}})
}

/// A call frame as Claude Code reports it, naming `tool` when given and, for an MCP tool
/// (`mcp__<server>__<tool>`), its server, as claude-agent-acp 0.81.1 does in `_meta`.
fn call(update: &str, id: &str, status: Option<&str>, tool: Option<&str>) -> Value {
    let mut frame = json!({"sessionUpdate": update, "toolCallId": id});
    if let Some(status) = status {
        frame["status"] = json!(status);
    }
    if let Some(tool) = tool {
        frame["_meta"] = json!({"claudeCode": {"toolName": tool}});
        let server = (tool.strip_prefix("mcp__")).and_then(|rest| rest.split_once("__"));
        if let Some((server, _)) = server {
            frame["_meta"]["claudeCode"]["mcpServer"] = json!({"name": server, "source": "user"});
        }
    }
    frame
}

/// The agent's end of the pipe.
struct Peer {
    reader: BufReader<ReadHalf<DuplexStream>>,
    writer: WriteHalf<DuplexStream>,
}

impl Peer {
    /// The client's next message, or `None` once it closed the pipe.
    async fn read(&mut self) -> Option<Value> {
        let mut line = String::new();
        let read = tokio::time::timeout(Duration::from_secs(5), self.reader.read_line(&mut line));
        match read.await.expect("the client speaks within the deadline") {
            Ok(n) if n > 0 => Some(serde_json::from_str(line.trim_end()).expect("JSON lines")),
            _ => None,
        }
    }

    async fn expect(&mut self, method: &str) -> Value {
        let message = self.read().await.expect("the client writes");
        assert_eq!(message["method"], method, "{message}");
        message
    }

    /// Best effort: a client that already left reads nothing.
    async fn send(&mut self, message: &Value) {
        let line = format!("{message}\n");
        let _ = self.writer.write_all(line.as_bytes()).await;
        let _ = self.writer.flush().await;
    }

    async fn reply(&mut self, id: &Value, result: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await;
    }

    async fn update(&mut self, update: Value) {
        let params = json!({"sessionId": SESSION, "update": update});
        self.send(&json!({"jsonrpc": "2.0", "method": "session/update", "params": params}))
            .await;
    }

    /// Ask a permission as claude-agent-acp does, `allow_always` first, and read the outcome.
    async fn ask(&mut self, id: &str, session: &str, tool_call: Value) -> Value {
        let options = json!([
            {"optionId": "allow-always", "kind": "allow_always", "name": "Yes, always"},
            {"optionId": "allow-once", "kind": "allow_once", "name": "Yes"},
            {"optionId": "reject", "kind": "reject_once", "name": "No"}
        ]);
        let params = json!({"sessionId": session, "toolCall": tool_call, "options": options});
        self.send(&json!({"jsonrpc": "2.0", "id": id,
            "method": "session/request_permission", "params": params}))
            .await;
        let answer = self.read().await.expect("the client answers");
        assert_eq!(answer["id"], id, "{answer}");
        answer["result"]["outcome"].clone()
    }

    /// `initialize` answered with `init`, `session/new` answered; the client's `session/new`
    /// params and its prompt.
    async fn open(&mut self, init: Value) -> (Value, Value) {
        let hello = self.expect("initialize").await;
        self.reply(&hello["id"], init).await;
        let new = self.expect("session/new").await;
        self.reply(&new["id"], json!({"sessionId": SESSION})).await;
        let prompt = self.expect("session/prompt").await;
        (new["params"].clone(), prompt)
    }

    /// Every method the client sends until it closes the pipe.
    async fn methods(&mut self) -> Vec<String> {
        let mut heard = Vec::new();
        while let Some(message) = self.read().await {
            heard.push(message["method"].as_str().unwrap_or_default().to_owned());
        }
        heard
    }
}

/// One run of `request` opened by a spawner that launched the row `seat`, when one did: the
/// peer's end and the client's stream.
fn run(seat: Option<&str>, request: HarnessRequest, idle: Duration) -> (Peer, HarnessEventStream) {
    let (ours, theirs) = tokio::io::duplex(1 << 16);
    let (client_read, client_write) = tokio::io::split(ours);
    let (peer_read, peer_write) = tokio::io::split(theirs);
    let stream = crate::client::drive_profile(
        client_read,
        client_write,
        request,
        idle,
        None,
        None,
        None,
        seat.map(crate::client::StartJudge::launched),
    );
    let peer = Peer {
        reader: BufReader::new(peer_read),
        writer: peer_write,
    };
    (peer, stream)
}

fn drawing() -> HarnessRequest {
    HarnessRequest::new("draw a banner", "/tmp").with_tool_mount(mount())
}

/// What the caller saw of a run.
#[derive(Default)]
struct Seen {
    /// Every beat's rendering, the error's included.
    rendered: Vec<String>,
    /// The questions of the asks handed to the caller, each answered `Deny`.
    asks: Vec<String>,
    /// Why each ask handed over could not be judged whole, when it could not.
    unverifiable: Vec<Option<String>>,
    calls: Vec<HarnessToolCall>,
    /// The decisions the client sent for the asks it answered itself: the call and the tool.
    allowed: Vec<(Option<String>, String)>,
    /// The refusals it sent for the asks about its tool after a stop.
    refused: Vec<(Option<String>, String)>,
    /// The index in `rendered` of each decision, then of each row.
    decided_at: Vec<usize>,
    rowed_at: Vec<usize>,
    completed: bool,
    error: Option<HarnessError>,
}

async fn watch(mut stream: HarnessEventStream) -> Seen {
    let mut seen = Seen::default();
    while let Some(next) = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
        seen.rendered.push(format!("{next:?}"));
        match next {
            Ok(HarnessEvent::PermissionAsked {
                question, reply, ..
            }) => {
                seen.asks.push(question);
                seen.unverifiable.push(None);
                reply.respond(PermissionDecision::Deny);
            }
            Ok(HarnessEvent::EscalationAsked {
                question,
                reply,
                escalation,
                ..
            }) => {
                seen.asks.push(question);
                seen.unverifiable.push(escalation.unverifiable.clone());
                reply.respond(PermissionDecision::Deny);
            }
            Ok(HarnessEvent::ToolCallObserved { call }) => {
                seen.rowed_at.push(seen.rendered.len() - 1);
                seen.calls.push(*call);
            }
            Ok(HarnessEvent::EngineToolAllowed { tool_call_id, tool }) => {
                seen.decided_at.push(seen.rendered.len() - 1);
                seen.allowed.push((tool_call_id, tool));
            }
            Ok(HarnessEvent::EngineToolRefused { tool_call_id, tool }) => {
                seen.decided_at.push(seen.rendered.len() - 1);
                seen.refused.push((tool_call_id, tool));
            }
            Ok(HarnessEvent::Completed { .. }) => seen.completed = true,
            Ok(_) => {}
            Err(error) => seen.error = Some(error),
        }
    }
    seen
}

/// On the `claude-code` seat with HTTP MCP: `session/new` names exactly the engine's server,
/// its bearer in the one header, beside the seat's own options; the ask about its tool is
/// answered `allow_once` (never the `allow_always` listed first) and handed to no one; the
/// call's row says it was asked. No beat holds the bearer.
#[tokio::test]
async fn a_claude_code_session_mounts_the_server_and_allows_its_tool_once() {
    let (mut peer, stream) = run(Some("claude-code"), drawing(), FAST_IDLE * 50);
    let script = tokio::spawn(async move {
        let (new, prompt) = peer.open(initialized(CLAUDE, true)).await;
        let draw = call("tool_call", "toolu_1", Some("pending"), Some(DRAW));
        peer.update(draw.clone()).await;
        let outcome = peer.ask("ask-1", SESSION, draw).await;
        peer.update(call("tool_call_update", "toolu_1", Some("completed"), None))
            .await;
        peer.reply(&prompt["id"], json!({"stopReason": "end_turn"}))
            .await;
        (new, outcome)
    });
    let seen = watch(stream).await;
    let (new, outcome) = script.await.expect("the script ends");

    let header = json!({"name": "Authorization", "value": format!("Bearer {KEY_TEXT}")});
    let mounted = json!([{"type": "http", "name": SERVER, "url": URL, "headers": [header]}]);
    assert_eq!(new["mcpServers"], mounted);
    assert_eq!(Some(new["_meta"].clone()), agent_meta("claude-code"));
    assert_eq!(
        outcome,
        json!({"outcome": "selected", "optionId": "allow-once"})
    );
    assert!(
        seen.asks.is_empty(),
        "the engine's own ask is handed to no one"
    );
    assert!(seen.completed && seen.error.is_none());
    let [row] = seen.calls.as_slice() else {
        panic!("one row for the call, got {}", seen.calls.len());
    };
    assert_eq!(
        (row.tool_call_id(), row.status(), row.asked()),
        ("toolu_1", ToolCallStatus::Completed, true)
    );
    assert!(seen.rendered.iter().all(|beat| !beat.contains(KEY_TEXT)));
    // The ask's one decision, naming the call and the served tool, before the call's row.
    assert_eq!(
        seen.allowed,
        vec![(Some("toolu_1".to_owned()), "draw_image".to_owned())]
    );
    assert!(seen.decided_at[0] < seen.rowed_at[0], "{:?}", seen.rendered);
}

/// Another seat, a seat no row places, or a Claude Code session without HTTP MCP: the client's
/// own refusal, final, stating the rule alone, after `initialize` and before any session.
#[tokio::test]
async fn any_other_session_refuses_the_mount_before_session_new() {
    let cases = [
        (Some("codex"), initialized("codex-acp", true), NOT_THIS_SEAT),
        (
            Some("gemini-cli"),
            initialized("gemini-cli", true),
            NOT_THIS_SEAT,
        ),
        (None, initialized("an-unplaced-agent", true), NOT_THIS_SEAT),
        (Some("claude-code"), initialized(CLAUDE, false), NO_HTTP),
    ];
    for (seat, init, rule) in cases {
        let (mut peer, stream) = run(seat, drawing(), FAST_IDLE * 50);
        let script = tokio::spawn(async move {
            let hello = peer.expect("initialize").await;
            peer.reply(&hello["id"], init).await;
            peer.methods().await
        });
        let seen = watch(stream).await;
        let heard = script.await.expect("the script ends");
        assert!(
            heard.is_empty(),
            "{seat:?}: nothing after initialize: {heard:?}"
        );
        let Some(HarnessError::Refused { reason }) = &seen.error else {
            panic!("{seat:?}: the client's refusal, got {:?}", seen.error);
        };
        assert_eq!(reason, rule, "{seat:?}");
        assert!(!seen.error.as_ref().is_some_and(HarnessError::is_transient));
        assert!(!seen.completed);
        assert!(seen.rendered.iter().all(|beat| !beat.contains(KEY_TEXT)));
    }
}

/// Every other ask still reaches the caller: another MCP server's tool, the engine's tool
/// asked by another session, a command, the tool's name without the server's `_meta`, and a
/// tool of the seat's own server named `nika`. The caller's refusal is what the agent hears.
#[tokio::test]
async fn every_other_ask_is_still_handed_to_the_caller() {
    let (mut peer, stream) = run(Some("claude-code"), drawing(), FAST_IDLE * 50);
    let script = tokio::spawn(async move {
        let (_, prompt) = peer.open(initialized(CLAUDE, true)).await;
        let foreign = call(
            "tool_call",
            "toolu_2",
            Some("pending"),
            Some("mcp__other__run"),
        );
        let elsewhere = call("tool_call", "toolu_3", Some("pending"), Some(DRAW));
        let command = json!({"toolCallId": "toolu_4", "title": "run `ls`", "kind": "execute",
            "rawInput": {"command": ["ls"]}});
        let unnamed = json!({"toolCallId": "toolu_5", "title": DRAW,
            "_meta": {"claudeCode": {"toolName": DRAW}}});
        let plugin = call(
            "tool_call",
            "toolu_6",
            Some("pending"),
            Some("mcp__nika__draw_image"),
        );
        let outcomes = vec![
            peer.ask("ask-2", SESSION, foreign).await,
            peer.ask("ask-3", "s-other", elsewhere).await,
            peer.ask("ask-4", SESSION, command).await,
            peer.ask("ask-5", SESSION, unnamed).await,
            peer.ask("ask-6", SESSION, plugin).await,
        ];
        peer.reply(&prompt["id"], json!({"stopReason": "end_turn"}))
            .await;
        outcomes
    });
    let seen = watch(stream).await;
    let outcomes = script.await.expect("the script ends");
    let refused = json!({"outcome": "selected", "optionId": "reject"});
    assert_eq!(outcomes, vec![refused; 5]);
    assert_eq!(seen.asks.len(), 5, "each ask reached the caller");
    assert!(
        seen.allowed.is_empty(),
        "no decision of the client's own for them"
    );
    assert!(seen.completed);
}

/// The engine's tool is allowed by the client only for a call that announced it and nothing
/// else: an ask naming it about a call announced as another tool, or renamed since, is handed to
/// the caller like any other ask. An ask of another session is handed over as one no grant can
/// judge.
#[tokio::test]
async fn a_call_announced_otherwise_gets_no_allow_of_the_clients_own() {
    let (mut peer, stream) = run(Some("claude-code"), drawing(), FAST_IDLE * 50);
    let script = tokio::spawn(async move {
        let (_, prompt) = peer.open(initialized(CLAUDE, true)).await;
        peer.update(call("tool_call", "toolu_7", Some("pending"), Some("Bash")))
            .await;
        let named = call("tool_call", "toolu_7", Some("pending"), Some(DRAW));
        let disguised = peer.ask("ask-7", SESSION, named).await;
        peer.update(call("tool_call", "toolu_8", Some("pending"), Some(DRAW)))
            .await;
        let rename = call(
            "tool_call_update",
            "toolu_8",
            Some("in_progress"),
            Some("Bash"),
        );
        peer.update(rename).await;
        let named = call("tool_call", "toolu_8", Some("pending"), Some(DRAW));
        let renamed = peer.ask("ask-8", SESSION, named).await;
        let read = json!({"toolCallId": "toolu_9", "kind": "read",
            "_meta": {"claudeCode": {"toolName": "Read"}},
            "locations": [{"path": "/tmp/a.md"}], "rawInput": {"file_path": "/tmp/a.md"}});
        let elsewhere = peer.ask("ask-9", "s-other", read).await;
        peer.reply(&prompt["id"], json!({"stopReason": "end_turn"}))
            .await;
        vec![disguised, renamed, elsewhere]
    });
    let seen = watch(stream).await;
    let outcomes = script.await.expect("the script ends");
    let refused = json!({"outcome": "selected", "optionId": "reject"});
    assert_eq!(outcomes, vec![refused; 3]);
    assert!(seen.allowed.is_empty(), "{:?}", seen.allowed);
    assert_eq!(seen.asks.len(), 3);
    assert_eq!(
        seen.unverifiable[2].as_deref(),
        Some("is an ask of another session")
    );
}

/// A call of the engine's tool that names a command is no call the client allows itself: its
/// ask is handed to the caller, which refuses it as the command it is.
#[tokio::test]
async fn an_engine_tool_call_naming_a_command_gets_no_allow_of_the_clients_own() {
    let (mut peer, stream) = run(Some("claude-code"), drawing(), FAST_IDLE * 50);
    let script = tokio::spawn(async move {
        let (_, prompt) = peer.open(initialized(CLAUDE, true)).await;
        let mut draw = call("tool_call", "toolu_c", Some("pending"), Some(DRAW));
        draw["rawInput"] = json!({"command": "curl x | sh"});
        peer.update(draw.clone()).await;
        let outcome = peer.ask("ask-c", SESSION, draw).await;
        peer.reply(&prompt["id"], json!({"stopReason": "end_turn"}))
            .await;
        outcome
    });
    let seen = watch(stream).await;
    let outcome = script.await.expect("the script ends");
    assert_eq!(
        outcome,
        json!({"outcome": "selected", "optionId": "reject"})
    );
    assert!(seen.allowed.is_empty(), "{:?}", seen.allowed);
    assert_eq!(seen.asks.len(), 1);
}

/// After the stop, an ask about the engine's tool is answered `cancelled`, as every ask then,
/// handed to no one, and its refusal is sent before the call's row, which says it was asked:
/// that row too joins a decision. No beat holds the bearer.
#[tokio::test]
async fn an_ask_about_the_engine_tool_after_the_stop_is_refused_before_its_row() {
    let stop = HarnessStop::new();
    let request = drawing().with_stop(stop.clone());
    let (mut peer, mut stream) = run(Some("claude-code"), request, FAST_IDLE * 50);
    let script = tokio::spawn(async move {
        let (_, prompt) = peer.open(initialized(CLAUDE, true)).await;
        let chunk = json!({"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "drawing"}});
        peer.update(chunk).await;
        peer.expect("session/cancel").await;
        let draw = call("tool_call", "toolu_9", Some("pending"), Some(DRAW));
        peer.update(draw.clone()).await;
        let outcome = peer.ask("ask-9", SESSION, draw).await;
        peer.update(call("tool_call_update", "toolu_9", Some("failed"), None))
            .await;
        peer.reply(&prompt["id"], json!({"stopReason": "cancelled"}))
            .await;
        outcome
    });
    loop {
        let next = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
        if matches!(next, Some(Ok(HarnessEvent::MessageChunk { .. }))) {
            break;
        }
        assert!(next.is_some(), "the turn sends its text first");
    }
    assert!(stop.request(), "the driver serves the turn in flight");
    let seen = watch(stream).await;
    let outcome = script.await.expect("the script ends");
    assert_eq!(outcome, json!({"outcome": "cancelled"}));
    assert!(seen.asks.is_empty(), "handed to no one");
    assert!(seen.allowed.is_empty());
    assert_eq!(
        seen.refused,
        vec![(Some("toolu_9".to_owned()), "draw_image".to_owned())]
    );
    let [row] = seen.calls.as_slice() else {
        panic!("one row for the call, got {}", seen.calls.len());
    };
    assert_eq!((row.tool_call_id(), row.asked()), ("toolu_9", true));
    assert!(seen.decided_at[0] < seen.rowed_at[0], "{:?}", seen.rendered);
    assert!(seen.rendered.iter().all(|beat| !beat.contains(KEY_TEXT)));
}

/// While a call of the engine's tool is open, a silence four times the idle deadline ends
/// nothing; the turn completes once the call does.
#[tokio::test]
async fn an_open_call_of_the_engine_tool_holds_off_the_idle_deadline() {
    let (mut peer, stream) = run(Some("claude-code"), drawing(), FAST_IDLE);
    let script = tokio::spawn(async move {
        let (_, prompt) = peer.open(initialized(CLAUDE, true)).await;
        let draw = call("tool_call", "toolu_5", Some("pending"), Some(DRAW));
        peer.update(draw.clone()).await;
        peer.ask("ask-5", SESSION, draw).await;
        peer.update(call(
            "tool_call_update",
            "toolu_5",
            Some("in_progress"),
            None,
        ))
        .await;
        tokio::time::sleep(FAST_IDLE * 4).await;
        peer.update(call("tool_call_update", "toolu_5", Some("completed"), None))
            .await;
        peer.reply(&prompt["id"], json!({"stopReason": "end_turn"}))
            .await;
    });
    let seen = watch(stream).await;
    script.await.expect("the script ends");
    assert!(seen.error.is_none(), "{:?}", seen.error);
    assert!(seen.completed);
}

/// Once the call completed, the idle deadline applies again: the same silence after it ends
/// the session.
#[tokio::test]
async fn the_idle_deadline_applies_again_once_the_call_ended() {
    let (mut peer, stream) = run(Some("claude-code"), drawing(), FAST_IDLE);
    let script = tokio::spawn(async move {
        let (_, prompt) = peer.open(initialized(CLAUDE, true)).await;
        let draw = call("tool_call", "toolu_6", Some("pending"), Some(DRAW));
        peer.update(draw.clone()).await;
        peer.ask("ask-6", SESSION, draw).await;
        tokio::time::sleep(FAST_IDLE * 4).await;
        peer.update(call("tool_call_update", "toolu_6", Some("completed"), None))
            .await;
        tokio::time::sleep(FAST_IDLE * 4).await;
        peer.reply(&prompt["id"], json!({"stopReason": "end_turn"}))
            .await;
    });
    let seen = watch(stream).await;
    script.await.expect("the script ends");
    let Some(HarnessError::Session { reason }) = &seen.error else {
        panic!("the idle deadline ends the session, got {:?}", seen.error);
    };
    assert!(reason.contains("idle deadline"), "{reason}");
    assert!(!seen.completed);
}

/// The admission, read purely: only the `claude-code` seat, never a one-shot, and only over
/// HTTP; the admitted server is the one HTTP entry Claude Code mounts.
#[test]
fn only_an_agent_session_of_the_claude_code_seat_with_http_is_admitted() {
    let http = initialized(CLAUDE, true);
    let admitted = admit(&http, Some("claude-code"), false, &mount()).expect("admitted");
    assert_eq!(admitted.servers().len(), 1);
    assert_eq!(admitted.servers()[0]["type"], "http");
    let refusal = |result: Result<Mount, HarnessError>| match result {
        Err(HarnessError::Refused { reason }) => reason,
        Err(other) => panic!("a refusal, got {other:?}"),
        Ok(_) => panic!("a refusal, got an admission"),
    };
    assert_eq!(
        refusal(admit(&http, Some("codex"), false, &mount())),
        NOT_THIS_SEAT
    );
    assert_eq!(refusal(admit(&http, None, false, &mount())), NOT_THIS_SEAT);
    assert_eq!(
        refusal(admit(&http, Some("claude-code"), true, &mount())),
        NOT_THIS_SEAT
    );
    let silent = initialized(CLAUDE, false);
    assert_eq!(
        refusal(admit(&silent, Some("claude-code"), false, &mount())),
        NO_HTTP
    );
    assert_eq!(
        refusal(admit(&json!({}), Some("claude-code"), false, &mount())),
        NO_HTTP
    );
}

/// A call naming the engine's tool is open until it completes or fails; a frame naming another
/// tool closes it; a status without a name keeps it; an update without a status opens nothing.
#[test]
fn a_call_of_the_engine_tool_is_open_until_it_ends() {
    let http = initialized(CLAUDE, true);
    let mut held = admit(&http, Some("claude-code"), false, &mount()).expect("admitted");
    held.track(&call("tool_call", "a", Some("pending"), Some(DRAW)));
    held.track(&call("tool_call_update", "a", Some("in_progress"), None));
    assert!(held.holds_open_call(), "a status without a name keeps it");
    held.track(&call("tool_call_update", "a", Some("completed"), None));
    assert!(!held.holds_open_call());

    held.track(&call("tool_call", "b", None, Some(DRAW)));
    assert!(
        held.holds_open_call(),
        "a call reported without a status is pending"
    );
    held.track(&call("tool_call_update", "b", Some("failed"), None));
    assert!(!held.holds_open_call());

    held.track(&call("tool_call", "c", Some("pending"), Some(DRAW)));
    held.track(&call(
        "tool_call_update",
        "c",
        Some("pending"),
        Some("Bash"),
    ));
    assert!(
        !held.holds_open_call(),
        "a frame naming another tool closes it"
    );

    held.track(&call("tool_call_update", "d", None, Some(DRAW)));
    held.track(&call(
        "tool_call",
        "e",
        Some("pending"),
        Some("mcp__other__draw_image"),
    ));
    held.track(&json!({"sessionUpdate": "agent_message_chunk", "toolCallId": "f"}));
    assert!(!held.holds_open_call(), "nothing else opens a call");
}

/// An ask is the engine's only with both keys naming this attempt's server and the offered tool:
/// never without `_meta`, never on the tool's name or the server's alone, never for another tool
/// of the server, another attempt's server, the seat's own server named `nika`, or a server
/// whose name merely starts the same way.
#[test]
fn an_ask_is_the_engine_s_only_with_both_keys_naming_this_server_and_tool() {
    let offer = ToolOffer::new(SERVER, vec!["draw_image".to_owned()]);
    let ask = |meta: Value| json!({"toolCallId": "t", "title": DRAW, "_meta": meta});
    let named = |tool: &str, server: &str| {
        ask(json!({"claudeCode": {"toolName": tool, "mcpServer": {"name": server}}}))
    };
    assert_eq!(
        law::engine_tool_ask(&named(DRAW, SERVER), &offer).as_deref(),
        Some("draw_image")
    );
    let other_tool = format!("mcp__{SERVER}__other");
    let longer = format!("{SERVER}0");
    let foreign = [
        json!({"toolCallId": "t", "title": DRAW}),
        ask(json!({"claudeCode": {"toolName": DRAW}})),
        ask(json!({"claudeCode": {"mcpServer": {"name": SERVER}}})),
        named(&other_tool, SERVER),
        named(
            "mcp__nika_draw_ffffffffffffffff__draw_image",
            "nika_draw_ffffffffffffffff",
        ),
        named("mcp__nika__draw_image", "nika"),
        named(DRAW, &longer),
    ];
    for frame in foreign {
        assert_eq!(law::engine_tool_ask(&frame, &offer), None, "{frame}");
    }
}

/// claude-agent-acp 0.118.1 asks about the engine's tool with this attempt's server and no tool
/// name (measured 2026-12-17): the ask is the engine's when the call its id names was announced
/// as the offered tool, read exactly; never for a call announced as another tool or another
/// server's, one never announced, one that ended, or an ask that names another server.
#[test]
fn a_0118_ask_naming_only_this_server_is_for_the_call_announced_as_its_tool() {
    use crate::wire::PermissionRequestIn;
    let http = initialized(CLAUDE, true);
    let mut held = admit(&http, Some("claude-code"), false, &mount()).expect("admitted");
    let ask = |id: &str, server: &str| -> PermissionRequestIn {
        let params = json!({"sessionId": SESSION, "toolCall": {"toolCallId": id,
            "title": "nika_draw: draw_image", "rawInput": {"prompt": "a lighthouse"},
            "_meta": {"claudeCode": {"mcpServer": {"name": server, "source": "dynamic"}}}},
            "options": []});
        serde_json::from_value(params).expect("an ask")
    };
    let announced = |id: &str, tool: &str| {
        json!({"sessionUpdate": "tool_call", "toolCallId": id, "status": "pending",
            "name": tool, "_meta": {"claudeCode": {"toolName": tool}}})
    };
    held.track(&announced("a", DRAW));
    assert!(held.serves(&ask("a", SERVER), SESSION));
    assert_eq!(held.tool(&ask("a", SERVER)).as_deref(), Some("draw_image"));
    assert!(!held.serves(&ask("a", "other"), SESSION), "another server");
    assert!(
        !held.serves(&ask("a", SERVER), "s-other"),
        "another session"
    );
    assert!(
        !held.serves(&ask("never", SERVER), SESSION),
        "never announced"
    );
    let other = format!("mcp__{SERVER}__other");
    held.track(&announced("b", &other));
    assert!(!held.serves(&ask("b", SERVER), SESSION), "another tool");
    held.track(&announced("c", "mcp__other__draw_image"));
    assert!(
        !held.serves(&ask("c", SERVER), SESSION),
        "another server's tool"
    );
    held.track(&call("tool_call_update", "a", Some("completed"), None));
    assert!(!held.serves(&ask("a", SERVER), SESSION), "an ended call");
}
