// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The consumer's stop and the session's close over a duplex pipe, against scripted agents: a
//! stop writes `session/cancel` once, answers the ask still pending `cancelled`, keeps the text
//! and the agent's stop reason, and writes nothing the consumer answers after it; an agent that
//! never ends its turn is waited for [`HarnessStop::TURN_BOUND`], then its close for
//! [`HarnessStop::CLOSE_BOUND`], never more; a stop before a follow-up sends none, and one
//! before the first prompt sends no prompt; a session is closed after its last turn only when
//! its agent advertised the close; a turn Antigravity ends as finished without running it is
//! never the stopped turn's finished answer.

use std::pin::Pin;
use std::time::Duration;

use futures_core::Stream as _;
use nika_kernel::ai::harness::{
    HarnessError, HarnessEvent, HarnessEventStream, HarnessOutcome, HarnessRequest, HarnessStop,
    HarnessStopReason, PermissionDecision, PermissionReply,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::oneshot;

/// A safety net only: every case ends in milliseconds of its own clock when the client behaves.
const LIMIT: Duration = Duration::from_secs(20);

/// The agent's end of the pipe.
struct Agent {
    reader: BufReader<ReadHalf<DuplexStream>>,
    writer: WriteHalf<DuplexStream>,
}

impl Agent {
    /// The client's next message, or `None` once the client closed the pipe. A client silent
    /// past [`LIMIT`] fails the case rather than hanging it.
    async fn read(&mut self) -> Option<Value> {
        let mut line = String::new();
        let reading = tokio::time::timeout(LIMIT, self.reader.read_line(&mut line));
        let read = (reading.await)
            .expect("the client writes or hangs up in time")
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
        (self.writer.write_all(line.as_bytes()).await).expect("the agent writes");
    }

    async fn reply(&mut self, id: &Value, result: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await;
    }

    async fn chunk(&mut self, text: &str) {
        self.send(
            &json!({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": "s-stop",
            "update": {"sessionUpdate": "agent_message_chunk",
                       "content": {"type": "text", "text": text}}}}),
        )
        .await;
    }

    async fn ask(&mut self, id: &str) {
        self.send(
            &json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission",
            "params": {"sessionId": "s-stop",
                "toolCall": {"title": "run `ls`", "kind": "execute",
                             "rawInput": {"command": ["ls"]}},
                "options": [{"optionId": "once", "name": "Once", "kind": "allow_once"},
                            {"optionId": "no", "name": "No", "kind": "reject_once"}]}}),
        )
        .await;
    }

    /// Answer `initialize` (with `capabilities` as its session capabilities) and `session/new`;
    /// return the prompt that follows.
    async fn open(&mut self, capabilities: Value) -> Value {
        self.open_as(None, capabilities).await
    }

    /// [`Self::open`], the agent naming itself `agent_info` in its `initialize` answer.
    async fn open_as(&mut self, agent_info: Option<Value>, capabilities: Value) -> Value {
        let init = self.expect("initialize").await;
        let agent = json!({"sessionCapabilities": capabilities});
        let mut answer = json!({"protocolVersion": 1, "agentCapabilities": agent});
        if let Some(agent_info) = agent_info {
            answer["agentInfo"] = agent_info;
        }
        self.reply(&init["id"], answer).await;
        let new = self.expect("session/new").await;
        self.reply(&new["id"], json!({"sessionId": "s-stop"})).await;
        self.expect("session/prompt").await
    }

    /// Every message the client writes until it closes the pipe.
    async fn rest(&mut self) -> Vec<Value> {
        let mut rest = Vec::new();
        while let Some(message) = self.read().await {
            rest.push(message);
        }
        rest
    }
}

/// A client driving `request` and the scripted agent at the other end.
fn pair(request: HarnessRequest) -> (HarnessEventStream, Agent) {
    pair_on(None, request)
}

/// [`pair`], the session opened by a spawner that launched the row `seat`, when one did.
fn pair_on(seat: Option<&str>, request: HarnessRequest) -> (HarnessEventStream, Agent) {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let (client_read, client_write) = tokio::io::split(ours);
    let (agent_read, agent_write) = tokio::io::split(theirs);
    let stream = crate::client::drive_profile(
        client_read,
        client_write,
        request,
        std::time::Duration::from_secs(crate::IDLE_TIMEOUT_SECS),
        None,
        None,
        None,
        seat.map(crate::client::StartJudge::launched),
    );
    let agent = Agent {
        reader: BufReader::new(agent_read),
        writer: agent_write,
    };
    (stream, agent)
}

/// The next beat; a stream silent past [`LIMIT`] fails the case rather than hanging it.
async fn next_beat(stream: &mut HarnessEventStream) -> Option<Result<HarnessEvent, HarnessError>> {
    let beat = std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx));
    (tokio::time::timeout(LIMIT, beat).await).expect("the session moves in time")
}

/// The next permission ask's reply lane, every other beat before it passed over.
async fn next_ask(stream: &mut HarnessEventStream) -> PermissionReply {
    loop {
        match next_beat(stream).await {
            Some(Ok(
                HarnessEvent::PermissionAsked { reply, .. }
                | HarnessEvent::EscalationAsked { reply, .. },
            )) => return reply,
            Some(Ok(_)) => {}
            other => panic!("an ask arrives: {other:?}"),
        }
    }
}

/// The terminal outcome, every beat before it passed over.
async fn completed(stream: &mut HarnessEventStream) -> HarnessOutcome {
    loop {
        match next_beat(stream).await {
            Some(Ok(HarnessEvent::Completed { outcome })) => return *outcome,
            Some(Ok(_)) => {}
            other => panic!("the session completes: {other:?}"),
        }
    }
}

/// The first chunk's text, every other beat before it passed over.
async fn first_chunk(stream: &mut HarnessEventStream) -> String {
    loop {
        match next_beat(stream).await {
            Some(Ok(HarnessEvent::MessageChunk { text })) => return text,
            Some(Ok(_)) => {}
            other => panic!("a chunk arrives: {other:?}"),
        }
    }
}

fn methods(messages: &[Value]) -> Vec<&str> {
    messages
        .iter()
        .map(|message| message["method"].as_str().unwrap_or("<answer>"))
        .collect()
}

/// A stop mid-turn against an agent that answers it: an ask the consumer answered before the
/// stop is answered as decided, once; one `session/cancel`; the ask the consumer still held
/// answered `cancelled` (never an option, though a refusal was offered), and its late answer
/// never written; an ask after the stop answered `cancelled` at once and still handed to the
/// consumer; the text before and after the stop kept with the agent's `cancelled`.
#[tokio::test]
async fn a_stop_cancels_once_answers_the_pending_ask_cancelled_and_keeps_the_text() {
    let stop = HarnessStop::new();
    let request = HarnessRequest::new("work", "/tmp").with_stop(stop.clone());
    let (mut stream, mut agent) = pair(request);
    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    let peer = tokio::spawn(async move {
        let prompt = agent.open(json!({})).await;
        agent.chunk("before the stop. ").await;
        agent.ask("ask-1").await;
        let first = agent.read().await.expect("the decided ask is answered");
        assert_eq!(first["id"], "ask-1");
        assert_eq!(
            first["result"],
            json!({"outcome": {"outcome": "selected", "optionId": "once"}})
        );
        agent.ask("ask-2").await;
        let cancel = agent.expect("session/cancel").await;
        assert_eq!(cancel["params"], json!({"sessionId": "s-stop"}));
        assert!(cancel.get("id").is_none(), "a notification: {cancel}");
        let pending = agent.read().await.expect("the pending ask is answered");
        assert_eq!(
            (&pending["id"], &pending["result"]),
            (&json!("ask-2"), &cancelled)
        );
        agent.ask("ask-3").await;
        let late = agent
            .read()
            .await
            .expect("an ask after the stop is answered");
        assert_eq!(
            (&late["id"], &late["result"]),
            (&json!("ask-3"), &cancelled)
        );
        agent.chunk("after the stop").await;
        agent
            .reply(&prompt["id"], json!({"stopReason": "cancelled"}))
            .await;
        agent.rest().await
    });
    assert_eq!(first_chunk(&mut stream).await, "before the stop. ");
    next_ask(&mut stream)
        .await
        .respond(PermissionDecision::AllowOnce);
    let held = next_ask(&mut stream).await;
    assert!(stop.request(), "the driver serves the turn in flight");
    // Handed over by the stop itself, once the pending ask was answered: the held answer is late.
    drop(next_ask(&mut stream).await);
    held.respond(PermissionDecision::AllowOnce);
    let outcome = completed(&mut stream).await;
    assert_eq!(outcome.output, "before the stop. after the stop");
    assert_eq!(outcome.stop_reason, Some(HarnessStopReason::Cancelled));
    let rest = peer.await.expect("the agent does not panic");
    assert_eq!(
        rest,
        Vec::<Value>::new(),
        "nothing after the stop's answers"
    );
    assert!(!stop.request(), "the ended driver serves nothing");
}

/// An agent that never ends its turn after the stop: the client hands back the text after
/// [`HarnessStop::TURN_BOUND`] (not before, and not long after), with no stop reason; a close
/// it advertised and never answers is waited for [`HarnessStop::CLOSE_BOUND`]; the whole stop
/// stays inside [`HarnessStop::GRACE`].
#[tokio::test(start_paused = true)]
async fn a_stop_the_agent_never_answers_ends_within_the_bounds() {
    for (capabilities, waited) in [
        (json!({}), HarnessStop::TURN_BOUND),
        (
            json!({"close": {}}),
            HarnessStop::TURN_BOUND + HarnessStop::CLOSE_BOUND,
        ),
    ] {
        let stop = HarnessStop::new();
        let request = HarnessRequest::new("work", "/tmp").with_stop(stop.clone());
        let (mut stream, mut agent) = pair(request);
        let (release, released) = oneshot::channel::<()>();
        let closes = capabilities.get("close").is_some();
        let peer = tokio::spawn(async move {
            agent.open(capabilities).await;
            agent.chunk("partial").await;
            agent.expect("session/cancel").await;
            if closes {
                let close = agent.expect("session/close").await;
                assert_eq!(close["params"], json!({"sessionId": "s-stop"}));
            }
            // Silent, the pipe open, until the test ends.
            let _ = released.await;
        });
        assert_eq!(first_chunk(&mut stream).await, "partial");
        let asked = tokio::time::Instant::now();
        assert!(stop.request());
        let outcome = completed(&mut stream).await;
        let took = asked.elapsed();
        assert!(
            took >= waited && took < waited + Duration::from_millis(100),
            "{took:?} against {waited:?}"
        );
        assert!(took < HarnessStop::GRACE, "{took:?}");
        assert_eq!(outcome.output, "partial");
        assert_eq!(outcome.stop_reason, None, "the agent never said how");
        drop(release);
        peer.await.expect("the agent does not panic");
    }
}

/// A stop that meets a turn Antigravity ends as finished without running it (no token counted in
/// the prompt's answer): the stop never hands that turn back as the agent's finished answer. The
/// text so far comes back with no stop reason, at once, like a turn whose failure the adapter
/// reports. That holds on the Antigravity seat whatever its server names itself. The same
/// answer from an adapter that is not Antigravity stays the agent's own end.
#[tokio::test(start_paused = true)]
async fn a_stop_never_reads_an_unrun_antigravity_turn_as_finished() {
    let antigravity = json!({"name": "Antigravity ACP Server", "version": "1.5.22"});
    let renamed = json!({"name": "Antigravity Agent Server", "version": "1.5.22"});
    let another = json!({"name": "another-agent", "version": "1.5.22"});
    for (seat, agent_info, ended) in [
        (None, antigravity, None),
        (Some("antigravity"), renamed, None),
        (
            Some("gemini-cli"),
            another.clone(),
            Some(HarnessStopReason::EndTurn),
        ),
        (None, another, Some(HarnessStopReason::EndTurn)),
    ] {
        let stop = HarnessStop::new();
        let request = HarnessRequest::new("work", "/tmp").with_stop(stop.clone());
        let (mut stream, mut agent) = pair_on(seat, request);
        let named = agent_info.clone();
        let peer = tokio::spawn(async move {
            let prompt = agent.open_as(Some(named), json!({})).await;
            agent.chunk("a notice").await;
            agent.expect("session/cancel").await;
            agent
                .reply(&prompt["id"], json!({"stopReason": "end_turn"}))
                .await;
            agent.rest().await
        });
        assert_eq!(first_chunk(&mut stream).await, "a notice");
        let asked = tokio::time::Instant::now();
        assert!(stop.request());
        let outcome = completed(&mut stream).await;
        assert!(
            asked.elapsed() < HarnessStop::TURN_BOUND,
            "{agent_info}: the answer came, nothing is waited for"
        );
        assert_eq!(outcome.output, "a notice", "{agent_info}");
        assert_eq!(outcome.stop_reason, ended, "{agent_info}");
        let rest = peer.await.expect("the agent does not panic");
        assert_eq!(methods(&rest), Vec::<&str>::new(), "{agent_info}");
    }
}

/// A stop seen while the first turn's outcome waits on the follow-up lane sends no follow-up,
/// even one the consumer then sends: the first turn is the session's last, and its very outcome
/// is the terminal beat's (a consumer counts that one turn once by it).
#[tokio::test]
async fn a_stop_before_the_follow_up_sends_no_follow_up() {
    let stop = HarnessStop::new();
    let request = HarnessRequest::new("work", "/tmp")
        .with_follow_up()
        .with_stop(stop.clone());
    let (mut stream, mut agent) = pair(request);
    let peer = tokio::spawn(async move {
        let prompt = agent.open(json!({})).await;
        agent.chunk("not quite").await;
        agent
            .reply(&prompt["id"], json!({"stopReason": "end_turn"}))
            .await;
        agent.rest().await
    });
    let (ended, lane) = loop {
        match next_beat(&mut stream).await {
            Some(Ok(HarnessEvent::TurnEnded { outcome, follow_up })) => {
                break (*outcome, follow_up);
            }
            Some(Ok(_)) => {}
            other => panic!("the turn ends with the lane: {other:?}"),
        }
    };
    assert!(
        stop.request(),
        "the session waits on its lane: it serves the stop"
    );
    lane.prompt("repair".to_owned());
    let outcome = completed(&mut stream).await;
    assert_eq!(outcome.output, "not quite");
    assert_eq!(outcome.stop_reason, Some(HarnessStopReason::EndTurn));
    assert_eq!(
        outcome, ended,
        "the terminal beat carries the first turn's very outcome"
    );
    let rest = peer.await.expect("the agent does not panic");
    assert_eq!(methods(&rest), Vec::<&str>::new(), "no follow-up prompt");
}

/// A session is closed after its last turn, once, before its terminal beat, when its agent
/// advertised the close; an agent that did not, or advertised it as anything but an object,
/// hears nothing after the turn.
#[tokio::test]
async fn a_session_is_closed_after_its_last_turn_only_when_its_agent_offers_it() {
    for (capabilities, closed) in [
        (json!({"close": {}}), true),
        (json!({}), false),
        (json!({"close": true}), false),
    ] {
        let (mut stream, mut agent) = pair(HarnessRequest::new("work", "/tmp"));
        let (heard, heard_rx) = oneshot::channel();
        let (go, go_rx) = oneshot::channel::<()>();
        let peer = tokio::spawn(async move {
            let prompt = agent.open(capabilities).await;
            agent.chunk("done").await;
            agent
                .reply(&prompt["id"], json!({"stopReason": "end_turn"}))
                .await;
            if closed {
                let close = agent.expect("session/close").await;
                assert_eq!(close["params"], json!({"sessionId": "s-stop"}));
                let _ = heard.send(());
                let _ = go_rx.await;
                agent.reply(&close["id"], json!({})).await;
            }
            agent.rest().await
        });
        if closed {
            heard_rx.await.expect("the agent heard the close");
            let early = tokio::time::timeout(Duration::from_millis(100), completed(&mut stream));
            assert!(
                early.await.is_err(),
                "the terminal beat waits for the close"
            );
            let _ = go.send(());
        }
        let outcome = completed(&mut stream).await;
        assert_eq!(outcome.output, "done");
        assert_eq!(outcome.stop_reason, Some(HarnessStopReason::EndTurn));
        let rest = peer.await.expect("the agent does not panic");
        assert_eq!(
            methods(&rest),
            Vec::<&str>::new(),
            "nothing after the turn or its close"
        );
    }
}

/// An error answer to the close fails nothing: the session completes with its turn.
#[tokio::test]
async fn a_refused_close_fails_nothing() {
    let (mut stream, mut agent) = pair(HarnessRequest::new("work", "/tmp"));
    let peer = tokio::spawn(async move {
        let prompt = agent.open(json!({"close": {}})).await;
        agent.chunk("done").await;
        agent
            .reply(&prompt["id"], json!({"stopReason": "end_turn"}))
            .await;
        let close = agent.expect("session/close").await;
        let error = json!({"code": -32603, "message": "cannot close"});
        agent
            .send(&json!({"jsonrpc": "2.0", "id": close["id"], "error": error}))
            .await;
        agent.rest().await
    });
    let outcome = completed(&mut stream).await;
    assert_eq!(outcome.output, "done");
    assert_eq!(outcome.stop_reason, Some(HarnessStopReason::EndTurn));
    assert!(next_beat(&mut stream).await.is_none(), "nothing after it");
    peer.await.expect("the agent does not panic");
}

/// What the consumer hears after the turn of a closable session: the closing beat before the
/// close is written, then an ask the agent sends during the close, answered `cancelled` on the
/// wire and witnessed as a refused call, then the terminal beat once the close is answered. An
/// agent that cannot close one sends no closing beat.
#[tokio::test]
async fn an_ask_during_the_close_comes_after_the_closing_beat_and_hears_cancelled() {
    for closable in [true, false] {
        let (mut stream, mut agent) = pair(HarnessRequest::new("work", "/tmp"));
        let capabilities = if closable {
            json!({"close": {}})
        } else {
            json!({})
        };
        let peer = tokio::spawn(async move {
            let prompt = agent.open(capabilities).await;
            agent.chunk("done").await;
            agent
                .reply(&prompt["id"], json!({"stopReason": "end_turn"}))
                .await;
            if !closable {
                return agent.rest().await;
            }
            let close = agent.expect("session/close").await;
            agent.ask("ask-close").await;
            let answer = agent.read().await.expect("the client answers the ask");
            assert_eq!(answer["id"], "ask-close");
            assert_eq!(
                answer["result"],
                json!({"outcome": {"outcome": "cancelled"}})
            );
            agent.reply(&close["id"], json!({})).await;
            agent.rest().await
        });
        let mut after_the_turn = Vec::new();
        loop {
            match next_beat(&mut stream).await {
                Some(Ok(HarnessEvent::SessionClosing)) => after_the_turn.push("closing".into()),
                Some(Ok(HarnessEvent::ClientCallRefused { method })) => after_the_turn.push(method),
                Some(Ok(HarnessEvent::Completed { outcome })) => {
                    assert_eq!(outcome.output, "done");
                    after_the_turn.push("completed".into());
                    break;
                }
                Some(Ok(_)) => {}
                other => panic!("the session completes: {other:?}"),
            }
        }
        let expected: &[&str] = if closable {
            &["closing", "session/request_permission", "completed"]
        } else {
            &["completed"]
        };
        assert_eq!(after_the_turn, expected);
        let rest = peer.await.expect("the agent does not panic");
        assert_eq!(
            methods(&rest),
            Vec::<&str>::new(),
            "nothing after the close"
        );
    }
}

/// A stop asked before the session's first prompt is written sends no prompt: the session is
/// closed when the agent can close one, nothing more is written, and the stream fails with the
/// driver's own refusal, no turn having run.
#[tokio::test]
async fn a_stop_before_the_first_prompt_sends_no_prompt() {
    for closable in [true, false] {
        let stop = HarnessStop::new();
        assert!(!stop.request(), "no driver serves a turn yet");
        let (mut stream, mut agent) = pair(HarnessRequest::new("work", "/tmp").with_stop(stop));
        let capabilities = if closable {
            json!({"close": {}})
        } else {
            json!({})
        };
        let peer = tokio::spawn(async move {
            let init = agent.expect("initialize").await;
            let agent_capabilities = json!({"sessionCapabilities": capabilities});
            let answer = json!({"protocolVersion": 1, "agentCapabilities": agent_capabilities});
            agent.reply(&init["id"], answer).await;
            let new = agent.expect("session/new").await;
            agent
                .reply(&new["id"], json!({"sessionId": "s-stop"}))
                .await;
            if closable {
                let close = agent.expect("session/close").await;
                assert_eq!(close["params"], json!({"sessionId": "s-stop"}));
                agent.reply(&close["id"], json!({})).await;
            }
            agent.rest().await
        });
        let mut beats = Vec::new();
        let refusal = loop {
            match next_beat(&mut stream).await {
                Some(Ok(HarnessEvent::SessionClosing)) => beats.push("closing"),
                Some(Ok(HarnessEvent::MessageChunk { .. } | HarnessEvent::Completed { .. })) => {
                    panic!("no turn runs")
                }
                Some(Ok(_)) => {}
                Some(Err(HarnessError::Refused { reason })) => break reason,
                other => panic!("the driver refuses the turn: {other:?}"),
            }
        };
        assert_eq!(
            refusal,
            "the stop was asked before the session's first prompt was written: no prompt was \
             sent and no turn ran"
        );
        let closing: &[&str] = if closable { &["closing"] } else { &[] };
        assert_eq!(beats, closing);
        let rest = peer.await.expect("the agent does not panic");
        assert_eq!(methods(&rest), Vec::<&str>::new(), "no prompt is written");
    }
}
