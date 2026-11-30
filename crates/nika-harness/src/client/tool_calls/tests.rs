// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An agent turn whose harness reports tool calls, over a scripted duplex peer: each call is sent
//! once, at its final status or at the turn's end, with only the sizes of its raw values; an ask
//! about a call marks it asked and its reply lane names the call.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::pin::Pin;

use futures_core::Stream;
use nika_kernel::ai::harness::{
    HarnessError, HarnessEvent, HarnessRequest, HarnessToolCall, PermissionDecision, ToolCallKind,
    ToolCallStatus,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::{MAX_OPEN, ToolCalls};

type PeerReader = BufReader<ReadHalf<DuplexStream>>;
type PeerWriter = WriteHalf<DuplexStream>;

const SESSION: &str = "s-tools";

/// A planted value in a command's title.
const PLANTED: &str = "planted-91f0c2d4e7";
/// A planted value in a command's raw input, which no beat may hold.
const TOKEN_LIKE: &str = "token_like-5a7b3c";

async fn read(peer: &mut PeerReader) -> Value {
    let mut line = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(5), peer.read_line(&mut line))
        .await
        .expect("the client speaks within the deadline")
        .expect("read the client");
    serde_json::from_str(&line).expect("the client writes JSON lines")
}

async fn write(peer: &mut PeerWriter, message: &Value) {
    let mut bytes = serde_json::to_vec(message).expect("JSON");
    bytes.push(b'\n');
    let _ = peer.write_all(&bytes).await;
    let _ = peer.flush().await;
}

fn update(update: Value) -> Value {
    let mut frame = json!({"jsonrpc":"2.0","method":"session/update",
        "params":{"sessionId":SESSION}});
    frame["params"]["update"] = update;
    frame
}

/// A `tool_call` creation.
fn created(fields: Value) -> Value {
    let mut call = json!({"sessionUpdate":"tool_call"});
    merge(&mut call, fields);
    update(call)
}

/// A `tool_call_update`.
fn changed(fields: Value) -> Value {
    let mut call = json!({"sessionUpdate":"tool_call_update"});
    merge(&mut call, fields);
    update(call)
}

fn merge(into: &mut Value, fields: Value) {
    if let (Some(into), Value::Object(fields)) = (into.as_object_mut(), fields) {
        into.extend(fields);
    }
}

/// What the peer does in the turn.
enum Step {
    /// Send a frame.
    Send(Value),
    /// Ask permission for `toolCall`, then read the client's answer.
    Ask(Value),
}

/// What the stream showed the engine.
struct Played {
    /// Every beat's name, in order (`call` for a tool call).
    order: Vec<&'static str>,
    calls: Vec<HarnessToolCall>,
    /// The id each ask's reply lane named.
    asked_about: Vec<Option<String>>,
    /// Every beat, as debug text: what a consumer could ever read.
    seen: String,
    outcome: Result<(), HarnessError>,
}

/// One scripted agent turn: `steps` after the prompt, then the prompt is answered `answer`.
async fn play(steps: Vec<Step>, answer: Value) -> Played {
    let (ours, theirs) = tokio::io::duplex(1024 * 1024);
    let (client_read, client_write) = tokio::io::split(ours);
    let (peer_read, mut w) = tokio::io::split(theirs);
    let peer = tokio::spawn(async move {
        let mut r = BufReader::new(peer_read);
        let init = read(&mut r).await;
        let identity = json!({"protocolVersion":1,"agentCapabilities":{}});
        write(
            &mut w,
            &json!({"jsonrpc":"2.0","id":init["id"],"result":identity}),
        )
        .await;
        let new = read(&mut r).await;
        assert_eq!(new["method"], "session/new");
        let opened = json!({"sessionId": SESSION});
        write(
            &mut w,
            &json!({"jsonrpc":"2.0","id":new["id"],"result":opened}),
        )
        .await;
        let prompt = read(&mut r).await;
        assert_eq!(prompt["method"], "session/prompt");
        for (n, step) in steps.into_iter().enumerate() {
            match step {
                Step::Send(frame) => write(&mut w, &frame).await,
                Step::Ask(tool_call) => {
                    let id = format!("ask-{n}");
                    let ask = json!({"jsonrpc":"2.0","id":id,
                        "method":"session/request_permission","params":{
                        "sessionId":SESSION,"toolCall":tool_call,
                        "options":[{"optionId":"once","name":"Once","kind":"allow_once"}]}});
                    write(&mut w, &ask).await;
                    let answered = read(&mut r).await;
                    assert_eq!(answered["id"], id);
                }
            }
        }
        let mut ended = json!({"jsonrpc":"2.0","id":prompt["id"]});
        merge(&mut ended, answer);
        write(&mut w, &ended).await;
    });
    let mut stream = crate::client::drive(
        client_read,
        client_write,
        HarnessRequest::new("work", "/tmp"),
    );
    let mut played = Played {
        order: Vec::new(),
        calls: Vec::new(),
        asked_about: Vec::new(),
        seen: String::new(),
        outcome: Ok(()),
    };
    loop {
        let next = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
        if let Some(Ok(beat)) = &next {
            writeln!(played.seen, "{beat:?}").expect("a String takes the beat");
        }
        match next {
            Some(Ok(HarnessEvent::ToolCallObserved { call })) => {
                played.order.push("call");
                played.calls.push(*call);
            }
            Some(Ok(HarnessEvent::PermissionAsked { reply, .. })) => {
                played.order.push("ask");
                played
                    .asked_about
                    .push(reply.tool_call_id().map(str::to_owned));
                reply.respond(PermissionDecision::AllowOnce);
            }
            Some(Ok(HarnessEvent::TurnFailed { .. })) => played.order.push("turn_failed"),
            Some(Ok(HarnessEvent::Completed { .. })) => played.order.push("completed"),
            Some(Ok(_)) => {}
            Some(Err(error)) => {
                played.outcome = Err(error);
                break;
            }
            None => break,
        }
    }
    peer.await.expect("the scripted peer");
    played
}

fn end_turn() -> Value {
    json!({"result":{"stopReason":"end_turn"}})
}

/// A mixed session: a read, a command whose title and raw input hold planted values, an
/// edit of two files and a call still in progress at the turn's end. Each is sent once, in the
/// order it ended, the open one at the turn's end before the outcome, with its last status and
/// the sizes of its raw values only.
#[tokio::test]
async fn each_reported_call_is_sent_once_with_sizes_only() {
    let command_input = json!({"command": format!("deploy --key {TOKEN_LIKE}")});
    let steps = vec![
        Step::Send(created(
            json!({"toolCallId":"read-1","title":"Read src/lib.rs","kind":"read",
            "status":"pending","locations":[{"path":"src/lib.rs","line":3}]}),
        )),
        Step::Send(changed(json!({"toolCallId":"read-1","status":"completed",
            "rawOutput":{"text":"fn main() {}"}}))),
        Step::Send(created(
            json!({"toolCallId":"cmd-1","kind":"execute","status":"in_progress",
            "title":format!("deploy --key {PLANTED}"),"rawInput":command_input}),
        )),
        Step::Send(changed(json!({"toolCallId":"cmd-1","status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":TOKEN_LIKE}}]}))),
        Step::Send(created(
            json!({"toolCallId":"edit-1","kind":"edit","title":"Edit two files",
            "locations":[{"path":"src/a.rs"},{"path":"src/b.rs"}]}),
        )),
        Step::Send(changed(
            json!({"toolCallId":"edit-1","status":"in_progress"}),
        )),
        Step::Send(changed(json!({"toolCallId":"edit-1","status":"completed",
            "rawOutput":{"ok":true}}))),
        Step::Send(created(
            json!({"toolCallId":"open-1","kind":"search","title":"Search todo",
            "status":"in_progress"}),
        )),
    ];
    let played = play(steps, end_turn()).await;
    assert!(played.outcome.is_ok());
    assert_eq!(played.order, ["call", "call", "call", "call", "completed"]);
    let ids: Vec<&str> = played
        .calls
        .iter()
        .map(HarnessToolCall::tool_call_id)
        .collect();
    assert_eq!(ids, ["read-1", "cmd-1", "edit-1", "open-1"]);
    let [read, command, edit, open] = played.calls.as_slice() else {
        panic!("four calls");
    };
    assert_eq!(
        (read.kind(), read.status(), read.locations(), read.updates()),
        (
            ToolCallKind::Read,
            ToolCallStatus::Completed,
            &["src/lib.rs".to_owned()][..],
            1
        )
    );
    assert_eq!(
        read.raw_output_bytes(),
        Some(23),
        "the compact size of the raw output"
    );
    assert_eq!(read.raw_input_bytes(), None);
    assert_eq!(
        (command.kind(), command.status()),
        (ToolCallKind::Execute, ToolCallStatus::Completed)
    );
    assert_eq!(command.title(), format!("deploy --key {PLANTED}"));
    assert_eq!(command.raw_input_bytes(), Some(44));
    assert_eq!(edit.locations(), ["src/a.rs", "src/b.rs"]);
    assert_eq!((edit.updates(), edit.raw_output_bytes()), (2, Some(11)));
    assert_eq!(
        (open.status(), open.kind()),
        (ToolCallStatus::InProgress, ToolCallKind::Search)
    );
    assert!(played.calls.iter().all(|call| !call.asked()));
    assert!(
        !played.seen.contains(TOKEN_LIKE),
        "a raw value reached a beat"
    );
}

/// A call left open by a failed turn is sent before the turn's record, which comes before the
/// error.
#[tokio::test]
async fn a_failed_turn_sends_its_open_calls_before_its_record() {
    let steps = vec![Step::Send(created(
        json!({"toolCallId":"open-1","kind":"execute","title":"make","status":"pending"}),
    ))];
    let failed = json!({"error":{"code":-32603,"message":"internal error"}});
    let played = play(steps, failed).await;
    assert!(played.outcome.is_err());
    assert_eq!(played.order, ["call", "turn_failed"]);
    assert_eq!(played.calls[0].status(), ToolCallStatus::Pending);
}

/// An ask about a call marks it asked and its reply lane names the call; an update after the
/// call's end sends nothing more, and an update of a call never created starts one.
#[tokio::test]
async fn an_asked_call_is_marked_and_its_ask_names_it() {
    let steps = vec![
        Step::Send(created(
            json!({"toolCallId":"cmd-7","kind":"execute","title":"rm -rf build",
            "status":"pending"}),
        )),
        Step::Ask(
            json!({"toolCallId":"cmd-7","title":"rm -rf build","kind":"execute",
            "rawInput":{"command":["rm","-rf","build"]}}),
        ),
        Step::Send(changed(json!({"toolCallId":"cmd-7","status":"completed"}))),
        Step::Send(changed(json!({"toolCallId":"cmd-7","status":"failed"}))),
        Step::Send(changed(
            json!({"toolCallId":"late-1","status":"completed","title":"late"}),
        )),
    ];
    let played = play(steps, end_turn()).await;
    assert_eq!(played.order, ["ask", "call", "call", "completed"]);
    assert_eq!(played.asked_about, [Some("cmd-7".to_owned())]);
    let (asked, late) = (&played.calls[0], &played.calls[1]);
    assert!(asked.asked());
    assert_eq!(
        (asked.status(), asked.updates()),
        (ToolCallStatus::Completed, 1)
    );
    assert_eq!(
        asked.raw_input_bytes(),
        Some(32),
        "the ask's raw input counts too"
    );
    assert_eq!(
        (late.tool_call_id(), late.title(), late.asked()),
        ("late-1", "late", false)
    );
}

/// Past the bound of open calls, a new call sends the oldest one as it stands; the turn's end
/// sends the others, each once.
#[test]
fn the_open_bound_sends_the_oldest_call() {
    let mut calls = ToolCalls::default();
    for n in 0..MAX_OPEN {
        let new = json!({"sessionUpdate":"tool_call","toolCallId":format!("c{n}"),"title":"t"});
        assert!(calls.observe(&new).is_empty());
    }
    let past = json!({"sessionUpdate":"tool_call","toolCallId":"past","title":"t"});
    let sent = calls.observe(&past);
    assert_eq!(
        sent.iter()
            .map(HarnessToolCall::tool_call_id)
            .collect::<Vec<_>>(),
        ["c0"]
    );
    let again = json!({"sessionUpdate":"tool_call_update","toolCallId":"c0","status":"completed"});
    assert!(
        calls.observe(&again).is_empty(),
        "a sent call is never sent twice"
    );
    let rest = calls.drain();
    assert_eq!(rest.len(), MAX_OPEN);
    assert_eq!(rest.last().map(HarnessToolCall::tool_call_id), Some("past"));
    assert!(calls.drain().is_empty());
}

/// Updates that are not tool calls, and a call with no id, change nothing.
#[test]
fn other_updates_change_nothing() {
    let mut calls = ToolCalls::default();
    for update in [
        json!({"sessionUpdate":"plan","entries":[]}),
        json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"x"}}),
        json!({"sessionUpdate":"tool_call","title":"no id"}),
        json!({"sessionUpdate":"current_mode_update","currentModeId":"plan"}),
    ] {
        assert!(calls.observe(&update).is_empty());
    }
    assert!(calls.drain().is_empty());
    assert!(calls.asked(&json!({"title":"no id"})).is_empty());
}
