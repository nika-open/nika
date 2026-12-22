// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Scripted conversations over a duplex pipe: the agent side is a script that asserts every
//! frame the client writes and answers as claude-agent-acp 0.81.1 does.

use std::path::PathBuf;
use std::time::Duration;

use nika_kernel::ai::harness::{HarnessError, TurnFailureCategory};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::{Opening, open};
use crate::authoring::acp::{self, Profile};
use crate::conversation::{
    ConversationSetup, ToolOffer, Transport, TurnEnd, TurnEvent, TurnStream,
};

const BEARER: &str = "5ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2";

/// The agent's end of the pipe.
struct Agent {
    reader: BufReader<ReadHalf<DuplexStream>>,
    writer: WriteHalf<DuplexStream>,
}

impl Agent {
    /// The client's next message, or `None` once the client closed the pipe.
    async fn read(&mut self) -> Option<Value> {
        let mut line = String::new();
        let read = self
            .reader
            .read_line(&mut line)
            .await
            .expect("the agent reads");
        (read > 0).then(|| serde_json::from_str(line.trim_end()).expect("one JSON message a line"))
    }

    async fn expect(&mut self, method: &str) -> Value {
        let message = self.read().await.expect("the client writes");
        assert_eq!(message["method"], method, "{message}");
        message
    }

    async fn send(&mut self, message: &Value) {
        let line = format!("{message}\n");
        self.writer
            .write_all(line.as_bytes())
            .await
            .expect("the agent writes");
    }

    async fn reply(&mut self, id: &Value, result: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await;
    }

    async fn update(&mut self, update: Value) {
        let params = json!({"sessionId": "s-1", "update": update});
        let note = json!({"jsonrpc": "2.0", "method": "session/update", "params": params});
        self.send(&note).await;
    }

    /// Ask a permission as claude-agent-acp does for `tool_call`, and read the outcome.
    async fn ask(&mut self, id: u64, tool_call: Value) -> Value {
        let options = json!([
            {"optionId": "allow-once", "kind": "allow_once", "name": "Yes"},
            {"optionId": "allow-with-updates", "kind": "allow_always", "name": "Yes, always"},
            {"optionId": "reject", "kind": "reject_once", "name": "No"}
        ]);
        let params = json!({"sessionId": "s-1", "toolCall": tool_call, "options": options});
        let asked = json!({"jsonrpc": "2.0", "id": id,
            "method": "session/request_permission", "params": params});
        self.send(&asked).await;
        let answer = self.read().await.expect("the client answers");
        assert_eq!(answer["id"], id, "{answer}");
        answer["result"]["outcome"].clone()
    }

    /// Ask a permission as codex-acp 1.13.1 does, with `options` and the ask's own `_meta`, and
    /// read the outcome.
    async fn ask_codex(&mut self, id: u64, tool_call: Value, options: Value, meta: Value) -> Value {
        let params = json!({"sessionId": "s-1", "toolCall": tool_call, "options": options,
            "_meta": meta});
        let asked = json!({"jsonrpc": "2.0", "id": id,
            "method": "session/request_permission", "params": params});
        self.send(&asked).await;
        let answer = self.read().await.expect("the client answers");
        assert_eq!(answer["id"], id, "{answer}");
        answer["result"]["outcome"].clone()
    }
}

fn pipe() -> (Agent, ReadHalf<DuplexStream>, WriteHalf<DuplexStream>) {
    let (client, agent) = tokio::io::duplex(1 << 16);
    let (client_read, client_write) = tokio::io::split(client);
    let (agent_read, agent_write) = tokio::io::split(agent);
    let agent = Agent {
        reader: BufReader::new(agent_read),
        writer: agent_write,
    };
    (agent, client_read, client_write)
}

fn offer() -> ToolOffer {
    let tools = vec!["candidate_read".to_owned(), "check".to_owned()];
    ToolOffer::new("nika", tools).with_http("http://127.0.0.1:4242/mcp", BEARER)
}

fn opening(offer: ToolOffer, setup: ConversationSetup) -> Opening {
    Opening {
        setup,
        offer,
        profile: Profile::ClaudeCode,
        cwd: PathBuf::from("/scratch/conversation"),
    }
}

fn initialized(http: bool, version: &str) -> Value {
    json!({"protocolVersion": 1,
        "agentInfo": {"name": "@agentclientprotocol/claude-agent-acp", "version": version},
        "agentCapabilities": {"loadSession": true, "mcpCapabilities": {"http": http, "sse": http}}})
}

/// `initialize` and `session/new`, answered; the client's `session/new` params.
async fn handshake(agent: &mut Agent, init: Value) -> Value {
    let hello = agent.expect("initialize").await;
    assert_eq!(
        hello["params"]["clientInfo"],
        json!({"name": "nika", "version": env!("CARGO_PKG_VERSION")})
    );
    agent.reply(&hello["id"], init).await;
    let new = agent.expect("session/new").await;
    agent.reply(&new["id"], json!({"sessionId": "s-1"})).await;
    new["params"].clone()
}

/// Every beat of a turn until it ends; an error is a test failure.
async fn beats(mut turn: TurnStream) -> Vec<TurnEvent> {
    let mut seen = Vec::new();
    while let Some(beat) = turn.next_beat().await {
        seen.push(beat.expect("the turn goes through"));
    }
    seen
}

fn text(update: &str, text: &str) -> Value {
    json!({"sessionUpdate": update, "content": {"type": "text", "text": text}})
}

fn tool(update: &str, id: &str, status: &str, tool: Option<&str>) -> Value {
    let mut frame = json!({"sessionUpdate": update, "toolCallId": id, "status": status});
    if let Some(tool) = tool {
        frame["_meta"] = json!({"claudeCode": {"toolName": tool}});
    }
    frame
}

fn ended(beat: Option<&TurnEvent>) -> (TurnEnd, Value) {
    let Some(TurnEvent::Ended { end, record }) = beat else {
        panic!("a turn ends with its record: {beat:?}");
    };
    (*end, record.clone())
}

/// The agent side of the acceptance fixture: two turns on one session (the second recalls the
/// first, the agent keeping the history), one Nika tool asked and allowed, one foreign tool
/// asked and rejected, then a third turn stopped by exactly one `session/cancel`. Its result is
/// the client's `session/new` params.
async fn acceptance_agent(mut agent: Agent) -> Value {
    let new = handshake(&mut agent, initialized(true, "0.81.1")).await;
    let first = agent.expect("session/prompt").await;
    assert_eq!(first["params"]["sessionId"], "s-1");
    let said = first["params"]["prompt"][0]["text"]
        .as_str()
        .expect("text")
        .to_owned();
    agent
        .update(text("agent_thought_chunk", "Reading the candidate."))
        .await;
    let read_call = tool(
        "tool_call",
        "toolu_1",
        "pending",
        Some("mcp__nika__candidate_read"),
    );
    agent.update(read_call.clone()).await;
    let allowed = agent.ask(900, read_call).await;
    assert_eq!(
        allowed,
        json!({"outcome": "selected", "optionId": "allow-once"})
    );
    agent
        .update(tool("tool_call_update", "toolu_1", "completed", None))
        .await;
    agent
        .update(text(
            "agent_message_chunk",
            "The candidate is at revision 3.",
        ))
        .await;
    let bash = tool("tool_call", "toolu_2", "pending", Some("Bash"));
    agent.update(bash.clone()).await;
    let refused = agent.ask(901, bash).await;
    assert_eq!(
        refused,
        json!({"outcome": "selected", "optionId": "reject"})
    );
    agent
        .update(tool("tool_call_update", "toolu_2", "failed", None))
        .await;
    agent
        .reply(&first["id"], json!({"stopReason": "end_turn"}))
        .await;

    let second = agent.expect("session/prompt").await;
    assert_eq!(second["params"]["sessionId"], "s-1", "the same session");
    assert_ne!(second["id"], first["id"]);
    let recalled = format!("You first asked: {said}");
    agent.update(text("agent_message_chunk", &recalled)).await;
    agent
        .reply(&second["id"], json!({"stopReason": "end_turn"}))
        .await;

    let third = agent.expect("session/prompt").await;
    agent
        .update(text("agent_thought_chunk", "Listing folders."))
        .await;
    let cancel = agent.expect("session/cancel").await;
    assert_eq!(cancel["params"], json!({"sessionId": "s-1"}));
    assert!(cancel.get("id").is_none(), "a notification: {cancel}");
    agent
        .reply(&third["id"], json!({"stopReason": "cancelled"}))
        .await;
    assert_eq!(
        agent.read().await,
        None,
        "one cancel, then the handle closed the pipe"
    );
    new
}

/// The first turn's beats before its end, as the acceptance agent sends them.
fn first_turn_beats() -> [TurnEvent; 8] {
    let call = |id: &str, status: &str, nika: Option<&str>| TurnEvent::Tool {
        tool_call_id: id.to_owned(),
        status: Some(status.to_owned()),
        nika_tool: nika.map(str::to_owned),
    };
    [
        TurnEvent::Thought {
            text: "Reading the candidate.".to_owned(),
        },
        call("toolu_1", "pending", Some("candidate_read")),
        TurnEvent::Permission {
            tool: Some("mcp__nika__candidate_read".to_owned()),
            nika_tool: Some("candidate_read".to_owned()),
            allowed: true,
        },
        call("toolu_1", "completed", None),
        TurnEvent::Answer {
            text: "The candidate is at revision 3.".to_owned(),
        },
        call("toolu_2", "pending", None),
        TurnEvent::Permission {
            tool: Some("Bash".to_owned()),
            nika_tool: None,
            allowed: false,
        },
        call("toolu_2", "failed", None),
    ]
}

/// The first turn's record: its permissions decided and recorded, no Stop, and the activity of
/// its frames, tool frames counted as expected activity.
fn assert_first_record(record: &Value) {
    assert_eq!(record["turn"], 1);
    assert_eq!(
        record["permissions"],
        json!({"allowed": 1, "denied": ["Bash"]})
    );
    assert_eq!(
        record["stop"],
        json!({"requested": 0, "cancel_sent": false})
    );
    let frames = json!({"answer": 1, "thought": 1, "usage": 0, "status": 0, "other_update": 4,
        "client_request": 2, "prompt_result": 1, "prompt_error": 0});
    assert_eq!(record["activity"]["session"]["frames"], frames);
    assert_eq!(
        record["activity"]["session"]["last_update"]["kind"],
        "tool_update"
    );
    assert_eq!(record["activity"]["ended_by"], "completed");
}

/// Every beat of a turn, errors included.
async fn all_beats(mut turn: TurnStream) -> Vec<Result<TurnEvent, HarnessError>> {
    let mut seen = Vec::new();
    while let Some(beat) = turn.next_beat().await {
        seen.push(beat);
    }
    seen
}

/// The acceptance fixture: two prompts on one session (the agent keeps the history), one Nika
/// tool allowed once and its result relayed into the answer, a foreign tool rejected and
/// recorded, a prompt sent mid-turn refused, and Stop sending `session/cancel` exactly once.
#[tokio::test]
async fn one_session_serves_every_turn_with_nikas_tools_alone() {
    let (agent, read, write) = pipe();
    let script = tokio::spawn(acceptance_agent(agent));
    let setup = ConversationSetup::new();
    let conversation = open(read, write, opening(offer(), setup), ())
        .await
        .expect("opens");
    assert_eq!(conversation.transport(), Transport::Http);
    assert_eq!(conversation.record()["transport"]["chosen"], "http");

    let turn = conversation.prompt("Find the latest invoices.");
    let first = beats(turn.expect("a turn")).await;
    let expected = first_turn_beats();
    assert_eq!(first.len(), expected.len() + 1, "{first:?}");
    assert_eq!(first[..expected.len()], expected[..]);
    let (end, record) = ended(first.last());
    assert_eq!(end, TurnEnd::EndTurn);
    assert_first_record(&record);

    let second = conversation.prompt("Which one did I ask for first?");
    let early = conversation.prompt("Too soon");
    let refused = all_beats(early.expect("refused on its own stream")).await;
    let busy = |beat: &Result<TurnEvent, HarnessError>| match beat {
        Err(HarnessError::Session { reason }) => reason.contains("already in flight"),
        _ => false,
    };
    assert!(refused.len() == 1 && busy(&refused[0]), "{refused:?}");
    let second = beats(second.expect("a turn")).await;
    let recalled = "You first asked: Find the latest invoices.".to_owned();
    assert_eq!(second[0], TurnEvent::Answer { text: recalled });
    let (end, record) = ended(second.get(1));
    assert_eq!((end, record["turn"].clone()), (TurnEnd::EndTurn, json!(2)));

    let mut third = conversation.prompt("Go on.").expect("a turn");
    let thought = third.next_beat().await.expect("a beat").expect("a thought");
    let listing = TurnEvent::Thought {
        text: "Listing folders.".to_owned(),
    };
    assert_eq!(thought, listing);
    conversation.stop();
    conversation.stop();
    let rest = beats(third).await;
    let (end, record) = ended(rest.first());
    assert_eq!((rest.len(), end), (1, TurnEnd::Cancelled));
    assert_eq!(record["stop"], json!({"requested": 2, "cancel_sent": true}));
    assert_eq!(record["end"], "cancelled");
    drop(conversation);

    let new = script.await.expect("the script ends");
    let header = json!({"name": "Authorization", "value": format!("Bearer {BEARER}")});
    let mounted = json!([{"type": "http", "name": "nika", "url": "http://127.0.0.1:4242/mcp",
        "headers": [header]}]);
    assert_eq!(new["mcpServers"], mounted, "exactly Nika's server");
    assert_eq!(new["_meta"], acp::conversation_profile());
    assert_eq!(new["cwd"], "/scratch/conversation");
}

/// No offered endpoint is one the agent can mount: refused after `initialize`, before any
/// session, and nothing falls back.
#[tokio::test]
async fn an_agent_without_http_mcp_is_refused_before_any_session() {
    let (mut agent, read, write) = pipe();
    let script = tokio::spawn(async move {
        let hello = agent.expect("initialize").await;
        agent
            .reply(&hello["id"], initialized(false, "0.81.1"))
            .await;
        agent.read().await
    });
    let opened = open(read, write, opening(offer(), ConversationSetup::new()), ()).await;
    let Err(HarnessError::Refused { reason }) = opened else {
        panic!("refused: {opened:?}");
    };
    assert!(reason.contains("`mcpCapabilities.http`"), "{reason}");
    assert_eq!(
        script.await.expect("the script ends"),
        None,
        "no session/new was sent"
    );
}

/// The capability decides, and the record says so: an agent without HTTP mounts the offered
/// stdio bridge.
#[tokio::test]
async fn an_agent_without_http_mcp_mounts_the_offered_stdio_bridge() {
    let (mut agent, read, write) = pipe();
    let script =
        tokio::spawn(async move { handshake(&mut agent, initialized(false, "0.81.1")).await });
    let bridge = offer().with_stdio("nika", vec!["mcp".to_owned()], Vec::new());
    let conversation = open(read, write, opening(bridge, ConversationSetup::new()), ())
        .await
        .expect("opens");
    assert_eq!(conversation.transport(), Transport::Stdio);
    let transport = &conversation.record()["transport"];
    assert_eq!(transport["chosen"], "stdio");
    assert_eq!(
        transport["advertised"],
        json!({"http": false, "sse": false})
    );
    let new = script.await.expect("the script ends");
    let stdio = json!([{"name": "nika", "command": "nika", "args": ["mcp"], "env": []}]);
    assert_eq!(new["mcpServers"], stdio);
}

/// The audited identity is admitted exactly: another adapter version opens nothing.
#[tokio::test]
async fn an_unaudited_adapter_version_is_refused_before_any_session() {
    let (mut agent, read, write) = pipe();
    let script = tokio::spawn(async move {
        let hello = agent.expect("initialize").await;
        agent.reply(&hello["id"], initialized(true, "0.82.0")).await;
        agent.read().await
    });
    let opened = open(read, write, opening(offer(), ConversationSetup::new()), ()).await;
    let Err(HarnessError::Refused { reason }) = opened else {
        panic!("refused: {opened:?}");
    };
    assert!(
        reason.contains("ACP conversation requires the audited"),
        "{reason}"
    );
    assert_eq!(script.await.expect("the script ends"), None);
}

/// An open tool call holds the silence allowance (its time is Nika's own); a turn silent for a
/// whole allowance with none open ends the conversation, and later prompts are refused.
#[tokio::test(start_paused = true)]
async fn an_open_tool_call_holds_the_silence_allowance() {
    let (mut agent, read, write) = pipe();
    let script = tokio::spawn(async move {
        handshake(&mut agent, initialized(true, "0.81.1")).await;
        let first = agent.expect("session/prompt").await;
        let call = tool("tool_call", "toolu_9", "pending", Some("mcp__nika__check"));
        agent.update(call.clone()).await;
        let allowed = agent.ask(910, call).await;
        assert_eq!(allowed["optionId"], "allow-once");
        tokio::time::sleep(Duration::from_secs(10)).await;
        agent
            .update(tool("tool_call_update", "toolu_9", "completed", None))
            .await;
        agent.update(text("agent_message_chunk", "Clean.")).await;
        agent
            .reply(&first["id"], json!({"stopReason": "end_turn"}))
            .await;
        agent.expect("session/prompt").await;
        agent.read().await
    });
    let setup = ConversationSetup::new().with_allowance(Duration::from_secs(1));
    let conversation = open(read, write, opening(offer(), setup), ())
        .await
        .expect("opens");
    let first = beats(conversation.prompt("Check it.").expect("a turn")).await;
    assert_eq!(
        first.get(3),
        Some(&TurnEvent::Answer {
            text: "Clean.".to_owned()
        })
    );
    assert_eq!(ended(first.last()).0, TurnEnd::EndTurn);
    let mut second = conversation.prompt("And now?").expect("a turn");
    let silent = second.next_beat().await.expect("the turn fails");
    let Err(HarnessError::Session { reason }) = silent else {
        panic!("a silent turn fails: {silent:?}");
    };
    assert!(reason.contains("silence allowance"), "{reason}");
    assert_eq!(
        script.await.expect("the script ends"),
        None,
        "the conversation ended"
    );
    let later = conversation.prompt("Hello?");
    assert!(
        matches!(later, Err(HarnessError::Session { .. })),
        "{later:?}"
    );
}

fn codex_offer() -> ToolOffer {
    let tools = ["candidate_read", "candidate_write", "knowledge"].map(str::to_owned);
    ToolOffer::new("nika", tools.to_vec()).with_http("http://127.0.0.1:4242/mcp", BEARER)
}

/// codex-acp 1.13.1's `mode` option (`AgentMode`); the profile applies `read-only`.
fn codex_modes(current: &str) -> Value {
    let modes = ["read-only", "agent", "agent-full-access"];
    let options: Vec<Value> = (modes.iter())
        .map(|mode| json!({"value": mode, "name": mode}))
        .collect();
    json!([{"id": "mode", "name": "Mode", "category": "mode", "type": "select",
        "currentValue": current, "options": options}])
}

/// `initialize`, `session/new` (no server: Codex mounts Nika's from its configuration) and the
/// `read-only` mode, answered as codex-acp 1.13.1 does.
async fn codex_handshake(agent: &mut Agent) {
    let hello = agent.expect("initialize").await;
    let info = json!({"name": "@agentclientprotocol/codex-acp", "title": "Codex",
        "version": "1.13.1"});
    let init = json!({"protocolVersion": 1, "agentInfo": info,
        "agentCapabilities": {"loadSession": true}});
    agent.reply(&hello["id"], init).await;
    let new = agent.expect("session/new").await;
    assert_eq!(new["params"]["mcpServers"], json!([]), "{new}");
    let configured = json!({"sessionId": "s-1", "configOptions": codex_modes("agent")});
    agent.reply(&new["id"], configured).await;
    let mode = agent.expect("session/set_config_option").await;
    assert_eq!(mode["params"]["value"], "read-only", "{mode}");
    let applied = json!({"configOptions": codex_modes("read-only")});
    agent.reply(&mode["id"], applied).await;
}

/// codex-acp 1.13.1 announcing the MCP call Codex 0.156.1 routed (`createMcpToolCallUpdate`).
fn codex_call(id: &str, tool: &str) -> Value {
    json!({"sessionUpdate": "tool_call", "toolCallId": id, "kind": "execute",
        "title": format!("mcp.nika.{tool}"), "status": "in_progress",
        "rawInput": {"server": "nika", "tool": tool, "arguments": {"source": "workflow: draft"}},
        "_meta": {"is_mcp_tool_call": true}})
}

/// codex-acp 1.13.1 updating a call: running once allowed, then completed or failed with its
/// input and output (`completeItemEvent`, no `_meta`).
fn codex_status(id: &str, tool: &str, status: &str) -> Value {
    let mut update = json!({"sessionUpdate": "tool_call_update", "toolCallId": id,
        "status": status});
    if status != "in_progress" {
        let arguments = json!({"source": "workflow: draft"});
        update["rawInput"] = json!({"server": "nika", "tool": tool, "arguments": arguments});
        update["rawOutput"] = json!({"result": {"content": []}, "error": null});
    }
    update
}

/// The options codex-acp 1.13.1 offers for Codex's approval of an MCP call, Codex asking with
/// `persist: ["session", "always"]` (`buildMcpPermissionOptions`).
fn codex_mcp_options() -> Value {
    let option = |id: &str, name: &str, kind: &str, said: &str| {
        json!({"optionId": id, "name": name, "kind": kind,
            "_meta": {"permission": {"version": 1, "description": said}}})
    };
    json!([
        option(
            "allow_once",
            "Allow",
            "allow_once",
            "Run the tool and continue."
        ),
        option(
            "allow_session",
            "Allow for this session",
            "allow_always",
            "Run the tool and remember this choice for this session."
        ),
        option(
            "allow_always",
            "Always allow",
            "allow_always",
            "Run the tool and remember this choice for future tool calls."
        ),
        option("cancel", "Cancel", "reject_once", "Cancel this tool call")
    ])
}

/// The agent side of one codex-acp 1.13.1 turn, Codex 0.156.1 behind it: a read-only tool runs
/// unasked; before any other MCP call codex-acp asks about the call it announced by its id
/// alone, or in Codex's own words when two calls are open on the server; a command is asked as
/// a command (`commandToolCall`).
async fn codex_agent(mut agent: Agent) {
    codex_handshake(&mut agent).await;
    let turn = agent.expect("session/prompt").await;
    let by_id = |id: &str| json!({"toolCallId": id, "kind": "execute", "status": "pending"});
    let approval = || json!({"is_mcp_tool_approval": true});
    let allow_once = json!({"outcome": "selected", "optionId": "allow_once"});
    let cancel = json!({"outcome": "selected", "optionId": "cancel"});

    agent
        .update(codex_call("call_read", "candidate_read"))
        .await;
    let read = codex_status("call_read", "candidate_read", "completed");
    agent.update(read).await;
    let never_announced = by_id("call_unknown");
    let asked = (agent.ask_codex(900, never_announced, codex_mcp_options(), approval())).await;
    assert_eq!(asked, cancel, "an id never announced names nothing");

    agent
        .update(codex_call("call_write", "candidate_write"))
        .await;
    let asked = (agent.ask_codex(901, by_id("call_write"), codex_mcp_options(), approval())).await;
    assert_eq!(
        asked, allow_once,
        "Nika's own candidate_write, asked by its id"
    );
    let running = codex_status("call_write", "candidate_write", "in_progress");
    agent.update(running).await;
    let written = codex_status("call_write", "candidate_write", "completed");
    agent.update(written).await;
    let asked = (agent.ask_codex(902, by_id("call_write"), codex_mcp_options(), approval())).await;
    assert_eq!(asked, cancel, "a completed call is no longer open");

    agent.update(codex_call("call_know", "knowledge")).await;
    agent
        .update(codex_call("call_write_2", "candidate_write"))
        .await;
    let question = "Allow the nika MCP server to run tool \"candidate_write\"?";
    let said = json!([{"type": "content", "content": {"type": "text", "text": question}}]);
    let standalone = json!({"toolCallId": "elicitation:s-1:nika:1", "kind": "execute",
        "status": "pending", "title": "MCP tool call approval", "content": said,
        "rawInput": {"serverName": "nika", "description": question,
            "schema": {"type": "object", "properties": {}}}});
    let asked = (agent.ask_codex(903, standalone, codex_mcp_options(), approval())).await;
    assert_eq!(
        asked, allow_once,
        "Nika's own candidate_write, in Codex's words"
    );
    let finalized = json!({"sessionUpdate": "tool_call_update",
        "toolCallId": "elicitation:s-1:nika:1", "status": "completed",
        "title": "MCP tool call approval", "content": said, "rawOutput": {"action": "accept"}});
    agent.update(finalized).await;
    let written = codex_status("call_write_2", "candidate_write", "completed");
    agent.update(written).await;
    let known = codex_status("call_know", "knowledge", "completed");
    agent.update(known).await;

    agent.update(codex_call("call_trial", "trial")).await;
    let asked = (agent.ask_codex(904, by_id("call_trial"), codex_mcp_options(), approval())).await;
    assert_eq!(asked, cancel, "a tool Nika does not offer");
    agent
        .update(codex_status("call_trial", "trial", "failed"))
        .await;

    let command = json!({"toolCallId": "call_exec", "name": "exec_command", "kind": "execute",
        "status": "pending", "title": "Run command",
        "rawInput": {"command": "rm -rf build", "cwd": "/scratch/conversation"}});
    let decisions = json!([
        {"optionId": "allow_once", "name": "Yes, proceed", "kind": "allow_once"},
        {"optionId": "decline", "name": "No, continue without running it", "kind": "reject_once"},
        {"optionId": "cancel", "name": "No, and tell Codex what to do differently",
            "kind": "reject_once"}
    ]);
    let run = json!({"permission": {"version": 1, "title": "Run command?"}});
    let asked = agent.ask_codex(905, command, decisions, run).await;
    assert_eq!(asked, json!({"outcome": "selected", "optionId": "decline"}));

    agent
        .update(text("agent_message_chunk", "The draft is saved."))
        .await;
    agent
        .reply(&turn["id"], json!({"stopReason": "end_turn"}))
        .await;
    assert_eq!(agent.read().await, None, "the handle closed the pipe");
}

/// The tool frames and decisions of a turn, as the turn told them.
type Told<'a> = (
    Vec<(&'a str, &'a str, Option<&'a str>)>,
    Vec<(Option<&'a str>, Option<&'a str>, bool)>,
);

fn told(beats: &[TurnEvent]) -> Told<'_> {
    let (mut tools, mut decided) = (Vec::new(), Vec::new());
    for beat in beats {
        match beat {
            TurnEvent::Tool {
                tool_call_id,
                status,
                nika_tool,
            } => tools.push((
                tool_call_id.as_str(),
                status.as_deref().unwrap_or_default(),
                nika_tool.as_deref(),
            )),
            TurnEvent::Permission {
                tool,
                nika_tool,
                allowed,
            } => decided.push((tool.as_deref(), nika_tool.as_deref(), *allowed)),
            _ => {}
        }
    }
    (tools, decided)
}

/// codex-acp failing a prompt on an exhausted quota: the turn fails with the final refusal it
/// is, in the adapter's own words beside the JSON-RPC code.
#[tokio::test]
async fn a_quota_failure_ends_the_turn_in_the_adapters_words() {
    let (mut agent, read, write) = pipe();
    let script = tokio::spawn(async move {
        codex_handshake(&mut agent).await;
        let prompt = agent.expect("session/prompt").await;
        let error = json!({"code": -32603, "message": "Internal error", "data": {
            "message": "You've hit your usage limit. Try again in 3 days.",
            "codexErrorInfo": "usageLimitExceeded"}});
        let answer = json!({"jsonrpc": "2.0", "id": prompt["id"], "error": error});
        agent.send(&answer).await;
        agent.read().await
    });
    let codex = Opening {
        setup: ConversationSetup::new(),
        offer: codex_offer(),
        profile: Profile::Codex,
        cwd: PathBuf::from("/scratch/conversation"),
    };
    let conversation = open(read, write, codex, ()).await.expect("opens");
    let turn = conversation.prompt("Write the invoice workflow.");
    let seen = all_beats(turn.expect("a turn")).await;
    let [Err(HarnessError::Refused { reason })] = seen.as_slice() else {
        panic!("an exhausted quota fails the turn: {seen:?}");
    };
    assert_eq!(
        reason,
        "Internal error — You've hit your usage limit. Try again in 3 days. (jsonrpc -32603)"
    );
    drop(conversation);
    let _ = script.await.expect("the script ends");
}

/// codex-acp 1.13.1's `model` option, offering `values` with `current` selected.
fn codex_models(current: &str, values: &[&str]) -> Value {
    let options: Vec<Value> = (values.iter())
        .map(|value| json!({"value": value, "name": value}))
        .collect();
    json!({"id": "model", "name": "Model", "category": "model", "type": "select",
        "currentValue": current, "options": options})
}

/// A model the sign-in cannot use: codex-acp 1.13.1 reports it as the turn's typed failure (a
/// 400 `model_not_found`, under `service`, retry offered) to a client that says it reads one.
/// The turn fails in the adapter's words with the models the session offered, never as an
/// answer, and the conversation takes the next line.
#[tokio::test]
async fn a_rejected_model_fails_the_turn_with_the_offered_models_and_the_talk_goes_on() {
    let (mut agent, read, write) = pipe();
    let rejected = "The 'gpt-6.1-sol' model is not supported when using Codex with a ChatGPT \
                    account.";
    let script = tokio::spawn(async move {
        let hello = agent.expect("initialize").await;
        let capabilities = hello["params"]["clientCapabilities"].clone();
        let info = json!({"name": "@agentclientprotocol/codex-acp", "title": "Codex",
            "version": "1.13.1"});
        let init = json!({"protocolVersion": 1, "agentInfo": info,
            "agentCapabilities": {"loadSession": true}});
        agent.reply(&hello["id"], init).await;
        let models = codex_models("gpt-6.1-sol", &["gpt-6.1-sol", "gpt-6-sol"]);
        let with_models = |mode: &str| {
            let mut options = codex_modes(mode);
            options.as_array_mut().expect("a list").push(models.clone());
            options
        };
        let new = agent.expect("session/new").await;
        let configured = json!({"sessionId": "s-1", "configOptions": with_models("agent")});
        agent.reply(&new["id"], configured).await;
        let mode = agent.expect("session/set_config_option").await;
        assert_eq!(mode["params"]["value"], "read-only", "{mode}");
        let applied = json!({"configOptions": with_models("read-only")});
        agent.reply(&mode["id"], applied).await;
        let prompt = agent.expect("session/prompt").await;
        let failure = json!({"id": "turn-1:error", "revision": 1, "category": "service",
            "severity": "error", "title": rejected, "actions": ["retry"]});
        let failed = json!({"stopReason": "end_turn", "usage": null,
            "_meta": {"jetbrains": {"air": {"version": 1, "sessionFailure": failure}}}});
        agent.reply(&prompt["id"], failed).await;
        let next = agent.expect("session/prompt").await;
        agent.update(text("agent_message_chunk", "Done.")).await;
        agent
            .reply(&next["id"], json!({"stopReason": "end_turn"}))
            .await;
        let _ = agent.read().await;
        capabilities
    });
    let codex = Opening {
        setup: ConversationSetup::new(),
        offer: codex_offer(),
        profile: Profile::Codex,
        cwd: PathBuf::from("/scratch/conversation"),
    };
    let conversation = open(read, write, codex, ()).await.expect("opens");
    let seen = all_beats(
        conversation
            .prompt("Write the invoice workflow.")
            .expect("a turn"),
    )
    .await;
    let [
        Err(HarnessError::TurnFailed {
            category,
            retry_offered,
            reason,
            ..
        }),
    ] = seen.as_slice()
    else {
        panic!("the rejection fails the turn: {seen:?}");
    };
    assert_eq!(
        (*category, *retry_offered),
        (TurnFailureCategory::Service, true)
    );
    assert_eq!(
        reason,
        &format!(
            "the harness reported a failed turn (error · service): {rejected} · the models \
             this session offers: gpt-6.1-sol, gpt-6-sol"
        )
    );
    let next = beats(conversation.prompt("Try again.").expect("the next line")).await;
    assert_eq!(
        next.first(),
        Some(&TurnEvent::Answer {
            text: "Done.".to_owned()
        })
    );
    assert_eq!(ended(next.last()).0, TurnEnd::EndTurn);
    drop(conversation);
    let capabilities = script.await.expect("the script ends");
    let read = json!({"_meta": {"jetbrains": {"air": {
        "version": 1, "capabilities": ["sessionFailure"]}}}});
    assert_eq!(capabilities, read);
}

/// A failure that rides with a turn the person stopped gives way to the stop, as on an agent
/// task's path; a turn the agent ended `cancelled` on its own, with no Stop, keeps its failure.
#[tokio::test]
async fn a_stopped_turn_ends_as_a_stop_whatever_failure_rides_with_it() {
    let (mut agent, read, write) = pipe();
    let failed = |stop: &str| {
        let failure = json!({"id": "turn-1:error", "revision": 1, "category": "service",
            "severity": "error", "title": "Turn aborted.", "actions": ["retry"]});
        json!({"stopReason": stop,
            "_meta": {"jetbrains": {"air": {"version": 1, "sessionFailure": failure}}}})
    };
    let script = tokio::spawn(async move {
        codex_handshake(&mut agent).await;
        let stopped = agent.expect("session/prompt").await;
        agent
            .update(text("agent_thought_chunk", "Reading the brief."))
            .await;
        agent.expect("session/cancel").await;
        agent.reply(&stopped["id"], failed("end_turn")).await;
        let own = agent.expect("session/prompt").await;
        agent.reply(&own["id"], failed("cancelled")).await;
        agent.read().await
    });
    let codex = Opening {
        setup: ConversationSetup::new(),
        offer: codex_offer(),
        profile: Profile::Codex,
        cwd: PathBuf::from("/scratch/conversation"),
    };
    let conversation = open(read, write, codex, ()).await.expect("opens");
    let mut first = conversation
        .prompt("Write the invoice workflow.")
        .expect("a turn");
    let thought = first.next_beat().await.expect("a beat").expect("a thought");
    assert!(matches!(thought, TurnEvent::Thought { .. }), "{thought:?}");
    conversation.stop();
    let rest = all_beats(first).await;
    let [Ok(TurnEvent::Ended { end, record })] = rest.as_slice() else {
        panic!("the stopped turn ends as a stop: {rest:?}");
    };
    assert_eq!(*end, TurnEnd::EndTurn);
    assert_eq!(record["stop"], json!({"requested": 1, "cancel_sent": true}));
    let own = all_beats(conversation.prompt("Go on.").expect("a turn")).await;
    let [Err(HarnessError::TurnFailed { reason, .. })] = own.as_slice() else {
        panic!("a cancel the agent chose keeps its failure: {own:?}");
    };
    assert_eq!(
        reason,
        "the harness reported a failed turn (error · service): Turn aborted."
    );
    drop(conversation);
    let _ = script.await.expect("the script ends");
}

/// codex-acp 1.13.1 never names the MCP call it asks about: it announces the call with the
/// server and tool Codex routed it to, then asks by the call's id alone (or in Codex's words).
/// Nika's own `candidate_write` is allowed once either way; an id never announced or no longer
/// open, a tool Nika does not offer and a command are rejected; each decision is told to the
/// turn and recorded.
#[tokio::test]
async fn codex_acp_asks_by_call_id_and_nikas_own_tool_is_allowed_once() {
    let (agent, read, write) = pipe();
    let script = tokio::spawn(codex_agent(agent));
    let codex = Opening {
        setup: ConversationSetup::new(),
        offer: codex_offer(),
        profile: Profile::Codex,
        cwd: PathBuf::from("/scratch/conversation"),
    };
    let conversation = open(read, write, codex, ()).await.expect("opens");
    assert_eq!(conversation.record()["adapter_version"], "1.13.1");
    let turn = conversation.prompt("Write the invoice workflow.");
    let seen = beats(turn.expect("a turn")).await;
    let (tools, decided) = told(&seen);
    let ours = Some("candidate_write");
    assert_eq!(
        decided,
        [
            (None, None, false),
            (None, ours, true),
            (None, None, false),
            (None, ours, true),
            (None, None, false),
            (Some("exec_command"), None, false),
        ]
    );
    assert_eq!(
        tools,
        [
            ("call_read", "in_progress", Some("candidate_read")),
            ("call_read", "completed", None),
            ("call_write", "in_progress", ours),
            ("call_write", "in_progress", None),
            ("call_write", "completed", None),
            ("call_know", "in_progress", Some("knowledge")),
            ("call_write_2", "in_progress", ours),
            ("elicitation:s-1:nika:1", "completed", None),
            ("call_write_2", "completed", None),
            ("call_know", "completed", None),
            ("call_trial", "in_progress", None),
            ("call_trial", "failed", None),
        ]
    );
    assert_eq!(
        seen.get(seen.len() - 2),
        Some(&TurnEvent::Answer {
            text: "The draft is saved.".to_owned()
        })
    );
    let (end, record) = ended(seen.last());
    assert_eq!(end, TurnEnd::EndTurn);
    let denied = ["(unnamed)", "(unnamed)", "(unnamed)", "exec_command"];
    assert_eq!(
        record["permissions"],
        json!({"allowed": 2, "denied": denied})
    );
    drop(conversation);
    script.await.expect("the script ends");
}

/// A conversation is admitted only under an audited profile, and both profiles' adapters
/// select a named model through their model option alone: a model only the session's legacy
/// list names refuses before any request follows `session/new` (no `session/set_model`, no
/// mode, no prompt).
#[tokio::test]
async fn a_conversation_never_selects_a_model_through_the_legacy_list() {
    let legacy = |current: &str, other: &str| {
        json!({"currentModelId": current, "availableModels": [
            {"modelId": current, "name": current}, {"modelId": other, "name": other}]})
    };
    let codex_info = json!({"name": "@agentclientprotocol/codex-acp", "title": "Codex",
        "version": "1.13.1"});
    let claude = (
        (Profile::ClaudeCode, offer()),
        initialized(true, "0.81.1"),
        json!({"sessionId": "s-1", "models": legacy("haiku", "opus")}),
        ("anthropic/opus", "opus"),
    );
    let codex = (
        (Profile::Codex, codex_offer()),
        json!({"protocolVersion": 1, "agentInfo": codex_info,
            "agentCapabilities": {"loadSession": true}}),
        json!({"sessionId": "s-1", "configOptions": codex_modes("agent"),
            "models": legacy("gpt-5.4", "gpt-6-astra[high]")}),
        ("openai/gpt-6-astra[high]", "gpt-6-astra[high]"),
    );
    for ((profile, tools), init, answer, (model, wanted)) in [claude, codex] {
        let (mut agent, read, write) = pipe();
        let script = tokio::spawn(async move {
            let hello = agent.expect("initialize").await;
            agent.reply(&hello["id"], init).await;
            let new = agent.expect("session/new").await;
            agent.reply(&new["id"], answer).await;
            agent.read().await
        });
        let opening = Opening {
            setup: ConversationSetup::new().with_requested_model(model),
            offer: tools,
            profile,
            cwd: PathBuf::from("/scratch/conversation"),
        };
        let opened = open(read, write, opening, ()).await;
        assert_eq!(
            script.await.expect("the script ends"),
            None,
            "nothing follows session/new on {profile:?}"
        );
        let Err(HarnessError::Selection { reason, .. }) = opened else {
            panic!("a selection refusal on {profile:?}: {opened:?}");
        };
        assert!(
            reason.contains(&format!("offers no model `{wanted}`")),
            "{reason}"
        );
        assert!(
            reason.ends_with("so its legacy model list is not used"),
            "{reason}"
        );
    }
}

/// A conversation does not say it reads notices (its `initialize` says only that it reads a
/// turn's typed failure, so an adapter writes notices in the answer the person reads), and a
/// notice sent anyway is never its answer: one before the session opens is accepted, and those
/// of a turn are status, beside the answer's own text.
#[tokio::test]
async fn a_conversation_does_not_say_it_reads_notices_and_one_is_never_its_answer() {
    let (mut agent, read, write) = pipe();
    let notice = |title: &str| {
        json!({"sessionUpdate": "notice", "severity": "warning", "title": title,
            "description": concat!("The selected model does not support Auto mode; ",
                "using Accept edits instead.")})
    };
    let script = tokio::spawn(async move {
        let hello = agent.expect("initialize").await;
        let capabilities = hello["params"]["clientCapabilities"].clone();
        agent.reply(&hello["id"], initialized(true, "0.81.1")).await;
        let new = agent.expect("session/new").await;
        agent.update(notice("Auto mode unavailable")).await;
        agent.reply(&new["id"], json!({"sessionId": "s-1"})).await;
        let prompt = agent.expect("session/prompt").await;
        agent.update(notice("Model fallback")).await;
        agent
            .update(text("agent_message_chunk", "The draft is saved."))
            .await;
        agent.update(notice("Task stopped by user")).await;
        agent
            .reply(&prompt["id"], json!({"stopReason": "end_turn"}))
            .await;
        let _ = agent.read().await;
        capabilities
    });
    let conversation = open(read, write, opening(offer(), ConversationSetup::new()), ())
        .await
        .expect("opens");
    let seen = beats(conversation.prompt("Save the draft.").expect("a turn")).await;
    assert_eq!(
        seen.first(),
        Some(&TurnEvent::Answer {
            text: "The draft is saved.".to_owned()
        })
    );
    assert_eq!(seen.len(), 2, "the answer, then the end: {seen:?}");
    let (end, record) = ended(seen.last());
    assert_eq!(end, TurnEnd::EndTurn);
    let frames = &record["activity"]["session"]["frames"];
    assert_eq!(
        (frames["answer"].clone(), frames["status"].clone()),
        (json!(1), json!(2))
    );
    assert_eq!(frames["other_update"], 0);
    drop(conversation);
    let capabilities = script.await.expect("the script ends");
    let read = json!({"_meta": {"jetbrains": {"air": {
        "version": 1, "capabilities": ["sessionFailure"]}}}});
    assert_eq!(capabilities, read, "a typed failure, no notices");
}

/// An agent message chunk, with its `messageId` when given.
fn said(text: &str, id: Option<&str>) -> Value {
    let mut chunk = json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": text}});
    if let Some(id) = id {
        chunk["messageId"] = json!(id);
    }
    chunk
}

/// A tool call `id` the agent announced and completed, as claude-agent-acp reports it.
fn wrote(id: &str) -> [Value; 2] {
    [
        tool("tool_call", id, "pending", Some("Write")),
        tool("tool_call_update", id, "completed", None),
    ]
}

/// One conversation whose agent sends `turns` (the updates of each turn, in order, each turn
/// ended with `end_turn`): the texts of the answer beats of each turn, in order.
async fn answers(turns: Vec<Vec<Value>>) -> Vec<Vec<String>> {
    let (mut agent, read, write) = pipe();
    let count = turns.len();
    let script = tokio::spawn(async move {
        handshake(&mut agent, initialized(true, "0.81.1")).await;
        for frames in turns {
            let prompt = agent.expect("session/prompt").await;
            for frame in frames {
                agent.update(frame).await;
            }
            agent
                .reply(&prompt["id"], json!({"stopReason": "end_turn"}))
                .await;
        }
        agent.read().await
    });
    let conversation = open(read, write, opening(offer(), ConversationSetup::new()), ())
        .await
        .expect("opens");
    let mut told = Vec::new();
    for turn in 1..=count {
        let prompted = conversation.prompt(format!("Turn {turn}."));
        let seen = beats(prompted.expect("a turn")).await;
        assert_eq!(ended(seen.last()).0, TurnEnd::EndTurn, "{seen:?}");
        let texts = (seen.iter()).filter_map(|beat| match beat {
            TurnEvent::Answer { text } => Some(text.clone()),
            _ => None,
        });
        told.push(texts.collect());
    }
    drop(conversation);
    assert_eq!(script.await.expect("the script ends"), None);
    told
}

/// The texts of each turn, as owned strings, to compare with [`answers`].
fn texts(turns: &[&[&str]]) -> Vec<Vec<String>> {
    (turns.iter())
        .map(|turn| turn.iter().map(|text| (*text).to_owned()).collect())
        .collect()
}

/// Modelled on a live turn: the agent said `before`, wrote a file, then said `after: written` in
/// two chunks, each chunk without a `messageId` or with the id of its own message, the second
/// chunk of a message with that id or with none. The chunk that starts the second message
/// carries the line break that sets it apart, and the chunk after it continues that message:
/// the tool call ends one message only. The turn's answer beats join into its two messages on
/// two lines.
#[tokio::test]
async fn a_message_after_a_tool_call_stands_on_a_line_of_its_own() {
    for ids in [[None, None], [Some("msg_0a1"), Some("msg_0a2")]] {
        for rest in [ids[1], None] {
            let [call, done] = wrote("toolu_w");
            let turn = vec![
                said("before", ids[0]),
                call,
                done,
                said("after", ids[1]),
                said(": written", rest),
            ];
            let told = answers(vec![turn]).await;
            let expected = texts(&[&["before", "\nafter", ": written"]]);
            assert_eq!(told, expected, "{ids:?} then {rest:?}");
            assert_eq!(told[0].concat(), "before\nafter: written", "{ids:?}");
        }
    }
}

/// A chunk whose `messageId` the current message does not carry starts a message: another id,
/// or an id after chunks that carried none. The chunks of one message, with its id or with none,
/// join with nothing between them.
#[tokio::test]
async fn a_new_message_id_starts_a_message_and_one_message_joins_as_sent() {
    let turns = vec![
        vec![
            said("Reading ", Some("msg_01")),
            said("the file.", Some("msg_01")),
            said(" Done", None),
            said("{\"a\": ", Some("msg_02")),
            said("1", None),
            said("}", Some("msg_02")),
        ],
        vec![
            said("I will check the notes. ", None),
            said("Done.", None),
            said("{\"a\": 1}", Some("msg_03")),
        ],
    ];
    let told = answers(turns).await;
    let expected = texts(&[
        &["Reading ", "the file.", " Done", "\n{\"a\": ", "1", "}"],
        &["I will check the notes. ", "Done.", "\n{\"a\": 1}"],
    ]);
    assert_eq!(told, expected);
    let joined: Vec<String> = told.iter().map(|turn| turn.concat()).collect();
    assert_eq!(
        joined,
        [
            "Reading the file. Done\n{\"a\": 1}",
            "I will check the notes. Done.\n{\"a\": 1}"
        ]
    );
}

/// No line break of Nika's where the text so far already ends with one (`\n`, which ends `\r\n`
/// too) or where the new message starts with one (`\n` or `\r\n`); a `\r` alone ends no line, so
/// a message after it gets one. Each case is one turn of the same conversation, the first the
/// case that gets one.
#[tokio::test]
async fn a_message_next_to_a_line_break_of_its_own_gets_no_other() {
    let cases = [
        ("Reading.", "{\"a\": 1}", "\n{\"a\": 1}"),
        ("Reading.\n", "{\"a\": 1}", "{\"a\": 1}"),
        ("Reading.\r\n", "{\"a\": 1}", "{\"a\": 1}"),
        ("Reading.", "\n{\"a\": 1}", "\n{\"a\": 1}"),
        ("Reading.", "\r\n{\"a\": 1}", "\r\n{\"a\": 1}"),
        ("Reading.\r", "\n{\"a\": 1}", "\n{\"a\": 1}"),
        ("Reading.\r", "{\"a\": 1}", "\n{\"a\": 1}"),
    ];
    let turns = (cases.iter())
        .map(|(first, second, _)| {
            let [call, done] = wrote("toolu_w");
            vec![said(first, None), call, done, said(second, None)]
        })
        .collect();
    let told = answers(turns).await;
    let expected: Vec<Vec<String>> = (cases.iter())
        .map(|(first, _, published)| vec![(*first).to_owned(), (*published).to_owned()])
        .collect();
    assert_eq!(told, expected);
    let joined: Vec<String> = told.iter().map(|turn| turn.concat()).collect();
    assert_eq!(
        joined,
        [
            "Reading.\n{\"a\": 1}",
            "Reading.\n{\"a\": 1}",
            "Reading.\r\n{\"a\": 1}",
            "Reading.\n{\"a\": 1}",
            "Reading.\r\n{\"a\": 1}",
            "Reading.\r\n{\"a\": 1}",
            "Reading.\r\n{\"a\": 1}"
        ]
    );
}

/// The boundaries are the turn's own: the first chunk of the next turn gets no line break, even
/// after a turn that ended on a tool call, while a later message of that turn gets one.
#[tokio::test]
async fn the_first_chunk_of_every_turn_gets_no_line_break() {
    let [call, done] = wrote("toolu_1");
    let first = vec![said("First turn.", Some("msg_1")), call, done];
    let [call, done] = wrote("toolu_2");
    let second = vec![
        said("Second turn.", Some("msg_2")),
        call,
        done,
        said("Saved.", None),
    ];
    let third = vec![said("Third turn.", Some("msg_2"))];
    let told = answers(vec![first, second, third]).await;
    let expected = texts(&[
        &["First turn."],
        &["Second turn.", "\nSaved."],
        &["Third turn."],
    ]);
    assert_eq!(told, expected);
    let joined: Vec<String> = told.iter().map(|turn| turn.concat()).collect();
    assert_eq!(
        joined,
        ["First turn.", "Second turn.\nSaved.", "Third turn."]
    );
}

/// An empty chunk starts nothing and ends nothing: it is told as sent, the tool call before it
/// still sets the next message apart, and another `messageId` on it changes no message. A
/// thought, whatever `messageId` it carries, and a notice are no chunks of the answer: the
/// chunks around them stay one message, as on the agent path.
#[tokio::test]
async fn an_empty_chunk_a_thought_or_a_notice_changes_no_message() {
    let notice = json!({"sessionUpdate": "notice", "severity": "warning",
        "title": "Model fallback", "description": "Using another model."});
    let mut thought = text("agent_thought_chunk", "Looking at it.");
    thought["messageId"] = json!("msg_think");
    let [call, done] = wrote("toolu_w");
    let turns = vec![
        vec![
            said("", Some("msg_0")),
            said("Reading ", Some("msg_1")),
            thought,
            said("the file", Some("msg_1")),
            notice,
            said(".", Some("msg_1")),
            said("", Some("msg_2")),
            said(" Still reading.", Some("msg_1")),
            call,
            done,
            said("", None),
            said("Done.", None),
        ],
        vec![said("", None), said("Hello.", None)],
    ];
    let told = answers(turns).await;
    let expected = texts(&[
        &[
            "",
            "Reading ",
            "the file",
            ".",
            "",
            " Still reading.",
            "",
            "\nDone.",
        ],
        &["", "Hello."],
    ]);
    assert_eq!(told, expected);
    let joined: Vec<String> = told.iter().map(|turn| turn.concat()).collect();
    assert_eq!(
        joined,
        ["Reading the file. Still reading.\nDone.", "Hello."]
    );
}

/// claude-agent-acp 0.118.1 and 0.119.0 announce an MCP call with its tool's name, then ask about
/// it with only what changed (its title, raw input and server), as measured on 2026-12-17 and
/// 2026-12-22. Nika's own `candidate_read` is allowed once by its announcement; an ask that names
/// another server, a call announced as a foreign tool and a call never announced are rejected.
#[tokio::test]
async fn a_0118_ask_naming_only_nikas_server_is_for_the_call_it_announced() {
    for release in ["0.118.1", "0.119.0"] {
        an_ask_naming_only_the_server(release).await;
    }
}

async fn an_ask_naming_only_the_server(release: &'static str) {
    let (mut agent, read, write) = pipe();
    let script = tokio::spawn(async move {
        handshake(&mut agent, initialized(true, release)).await;
        let turn = agent.expect("session/prompt").await;
        let announced = |id: &str, tool: &str| {
            json!({"sessionUpdate": "tool_call", "toolCallId": id, "name": tool,
                "status": "pending", "kind": "other", "title": "nika: candidate_read",
                "_meta": {"claudeCode": {"toolName": tool}, "is_mcp_tool_call": true}})
        };
        let update_ask = |id: &str, server: &str| {
            json!({"toolCallId": id, "title": "nika: candidate_read", "rawInput": {},
                "_meta": {"claudeCode": {"mcpServer": {"name": server, "source": "dynamic"}}}})
        };
        let mut outcomes = Vec::new();
        agent
            .update(announced("toolu_a", "mcp__nika__candidate_read"))
            .await;
        outcomes.push(agent.ask(1, update_ask("toolu_a", "nika")).await);
        agent
            .update(announced("toolu_b", "mcp__nika__candidate_read"))
            .await;
        outcomes.push(agent.ask(2, update_ask("toolu_b", "other")).await);
        agent.update(announced("toolu_c", "mcp__shell__run")).await;
        outcomes.push(agent.ask(3, update_ask("toolu_c", "nika")).await);
        outcomes.push(agent.ask(4, update_ask("toolu_never", "nika")).await);
        agent
            .reply(&turn["id"], json!({"stopReason": "end_turn"}))
            .await;
        outcomes
    });
    let conversation = open(read, write, opening(offer(), ConversationSetup::new()), ())
        .await
        .expect("a measured release opens a conversation");
    assert_eq!(conversation.record()["adapter_version"], release);
    let seen = beats(conversation.prompt("Read the candidate.").expect("a turn")).await;
    let (_, decided) = told(&seen);
    assert_eq!(
        decided,
        [
            (None, Some("candidate_read"), true),
            (None, None, false),
            (None, None, false),
            (None, None, false),
        ]
    );
    drop(conversation);
    let outcomes = script.await.expect("the script ends");
    let allowed = json!({"outcome": "selected", "optionId": "allow-once"});
    let rejected = json!({"outcome": "selected", "optionId": "reject"});
    assert_eq!(
        outcomes,
        [allowed, rejected.clone(), rejected.clone(), rejected]
    );
}

/// A Session conversation on claude-agent-acp 0.118.1 reaches Fable 5.2, which the session lists
/// only as `fable`: the conversation reads the adapter's known models, as an agent session does,
/// and selects the row shown `Fable 5.2`, read back before any prompt.
#[tokio::test]
async fn a_0118_conversation_selects_a_model_listed_by_its_alias() {
    let (mut agent, read, write) = pipe();
    let options = |current: &str| {
        json!([{"id": "model", "category": "model", "type": "select", "currentValue": current,
            "options": [{"value": "default", "name": "Default (recommended)"},
                {"value": "opus", "name": "Opus 5.5"}, {"value": "fable", "name": "Fable 5.2"}]}])
    };
    let script = tokio::spawn(async move {
        let hello = agent.expect("initialize").await;
        let mut init = initialized(true, "0.118.1");
        init["_meta"] = json!({"jetbrains": {"air": {"version": 1,
            "capabilities": ["sessionFailure", "knownModels"]}}});
        agent.reply(&hello["id"], init).await;
        let new = agent.expect("session/new").await;
        agent
            .reply(
                &new["id"],
                json!({"sessionId": "s-1", "configOptions": options("default")}),
            )
            .await;
        let asked = agent.expect("_providers/models").await;
        assert_eq!(
            asked["params"],
            json!({"candidateModels": ["claude-fable-5-2"]})
        );
        let known = json!({"knownModels": [{"id": "claude-fable-5-2", "name": "Fable 5.2"}],
            "knownCandidates": [{"id": "claude-fable-5-2", "knownId": "claude-fable-5-2"}]});
        agent.reply(&asked["id"], known).await;
        let select = agent.expect("session/set_config_option").await;
        assert_eq!(select["params"]["value"], "fable");
        agent
            .reply(&select["id"], json!({"configOptions": options("fable")}))
            .await;
        agent.read().await
    });
    let opening = Opening {
        setup: ConversationSetup::new().with_requested_model("anthropic/claude-fable-5-2"),
        offer: offer(),
        profile: Profile::ClaudeCode,
        cwd: PathBuf::from("/scratch/conversation"),
    };
    let conversation = open(read, write, opening, ())
        .await
        .expect("the conversation opens on Fable 5.2");
    assert_eq!(conversation.record()["configured_model"], "fable");
    drop(conversation);
    assert_eq!(script.await.expect("the script ends"), None);
}
