// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `session/cancel` and the `cancelled` stop, judged by the official SDK.
//!
//! The engine's one-turn client (`nika_harness::drive`) sends `session/cancel` when its
//! consumer asks the request's stop (`HarnessRequest::stop`), as the agent verb does at a task's
//! `timeout:`. So the cases here take two routes. One asks that stop mid-turn: the SDK agent
//! parses one cancel for the engine's session, reads the ask it left pending answered with the
//! protocol's `cancelled` outcome, and answers its prompt with a `cancelled` stop. The other
//! drops the engine's event stream mid-turn, then has the agent ask the client something only a
//! client still reading its pipe can answer, and counts the cancels the agent heard: a drop is
//! not a stop. The agent runs the prompt in a task of its own (`cx.spawn`), because a handler
//! blocks the SDK's dispatch loop and the cancel must get in.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::v1::schema::{
    AGENT_METHOD_NAMES, AgentCapabilities, CancelNotification, ContentBlock, ContentChunk,
    InitializeRequest, InitializeResponse, NewSessionRequest, NewSessionResponse, PermissionOption,
    PermissionOptionKind, PromptRequest, PromptResponse, ReadTextFileRequest,
    RequestPermissionRequest, SessionId, SessionNotification, SessionUpdate, StopReason,
    TextContent, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use agent_client_protocol::{Agent, ByteStreams};
use futures_core::Stream as _;
use nika_harness::wire;
use nika_kernel::ai::harness::{
    AgentInfo, HarnessEvent, HarnessEventStream, HarnessOutcome, HarnessRequest, HarnessStop,
    HarnessStopReason, ToolCallStatus,
};
use serde_json::Value;
use tokio::io::DuplexStream;
use tokio::sync::Notify;
use tokio_util::compat::{TokioAsyncReadCompatExt as _, TokioAsyncWriteCompatExt as _};

const SESSION: &str = "sdk-cancel";
/// What the agent says before it is stopped.
const PARTIAL: &str = "half an answer";
/// The file the agent asks the client to read after the drop. The engine offers no file reads,
/// so it refuses the request without opening anything.
const PROBE: &str = "/nonexistent/judge-probe.txt";
/// The engine's refusal of that request, as the agent reads it: JSON-RPC `Method not found`
/// and the engine's own words.
const REFUSED: &str = "-32601: `fs/read_text_file` is not offered by this client";
/// A safety net only: every case ends in milliseconds when the engine behaves.
const LIMIT: Duration = Duration::from_secs(30);

/// One beat of the engine's event stream, in the order it came.
#[derive(Debug, PartialEq)]
enum Seen {
    Chunk(String),
    /// A tool call the agent reported, as the engine journals it: its id, its last status and
    /// whether the agent asked about it.
    Call(String, ToolCallStatus, bool),
    Completed(Box<HarnessOutcome>),
    Failed(String),
    Other(String),
}

/// How the agent's prompt task ends its turn.
#[derive(Clone, Copy)]
enum Ending {
    /// Wait for `session/cancel`, then answer `cancelled`.
    OnCancel,
    /// Ask a permission and log its answer, then wait for `session/cancel` and answer
    /// `cancelled`.
    AsksThenOnCancel,
    /// Wait for the test's own signal, then answer `end_turn`.
    OnRelease,
}

/// What the agent heard, and the signals its prompt task waits on.
#[derive(Default)]
struct Ears {
    /// The session of every `session/cancel` the agent parsed, in order.
    cancels: Mutex<Vec<SessionId>>,
    /// How many prompts reached the agent.
    prompts: AtomicUsize,
    /// What the client answered to the agent's `fs/read_text_file` request, in order.
    answers: Mutex<Vec<String>>,
    /// What the client answered to the agent's permission request, in order.
    outcomes: Mutex<Vec<String>>,
    /// Raised by the agent's cancel handler.
    cancelled: Notify,
    /// Raised by the test.
    release: Notify,
}

impl Ears {
    fn cancels(&self) -> Vec<SessionId> {
        self.cancels
            .lock()
            .expect("the cancel log is never poisoned")
            .clone()
    }

    fn answers(&self) -> Vec<String> {
        self.answers
            .lock()
            .expect("the answer log is never poisoned")
            .clone()
    }
}

/// How the agent reads the client's answer to its request: the error code and message the
/// client wrote, or what it served.
fn answer_of<T: std::fmt::Debug>(asked: Result<T, agent_client_protocol::Error>) -> String {
    match asked {
        Ok(served) => format!("served: {served:?}"),
        Err(error) => format!("{}: {}", i32::from(error.code), error.message),
    }
}

fn chunk(session_id: SessionId, text: &str) -> SessionNotification {
    SessionNotification::new(
        session_id,
        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            text,
        )))),
    )
}

/// A permission request for a command, offering a one-time allow and a one-time refusal.
fn permission(session_id: SessionId) -> RequestPermissionRequest {
    let call = ToolCallUpdateFields::new()
        .title("run `ls`".to_owned())
        .kind(ToolKind::Execute);
    RequestPermissionRequest::new(
        session_id,
        ToolCallUpdate::new("call-1", call),
        vec![
            PermissionOption::new("once", "Once", PermissionOptionKind::AllowOnce),
            PermissionOption::new("no", "No", PermissionOptionKind::RejectOnce),
        ],
    )
}

/// The SDK agent: speaks `PARTIAL`, then ends its turn the way `ending` says. On release it
/// first asks the client to read `PROBE`, twice and one after the other, and logs each answer.
async fn serve(sdk_in: DuplexStream, sdk_out: DuplexStream, ears: Arc<Ears>, ending: Ending) {
    let ears_on_cancel = Arc::clone(&ears);
    let ears_on_prompt = ears;
    let _ = Agent
        .v1()
        .name("sdk-cancel-judge")
        .on_receive_request(
            async move |initialize: InitializeRequest, responder, _connection| {
                responder.respond(
                    InitializeResponse::new(initialize.protocol_version)
                        .agent_capabilities(AgentCapabilities::new()),
                )
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |_new_session: NewSessionRequest, responder, _connection| {
                responder.respond(NewSessionResponse::new(SessionId::new(SESSION)))
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |prompt: PromptRequest, responder, connection| {
                ears_on_prompt.prompts.fetch_add(1, Ordering::SeqCst);
                let ears = Arc::clone(&ears_on_prompt);
                let speaker = connection.clone();
                connection.spawn(async move {
                    let session_id = prompt.session_id;
                    speaker.send_notification(chunk(session_id.clone(), PARTIAL))?;
                    let stop = match ending {
                        Ending::OnCancel => {
                            ears.cancelled.notified().await;
                            StopReason::Cancelled
                        }
                        Ending::AsksThenOnCancel => {
                            let answered = speaker
                                .send_request(permission(session_id.clone()))
                                .block_task()
                                .await;
                            let outcome = match answered {
                                Ok(response) => format!("{:?}", response.outcome),
                                Err(error) => format!("failed: {}", error.message),
                            };
                            ears.outcomes
                                .lock()
                                .expect("the outcome log is never poisoned")
                                .push(outcome);
                            ears.cancelled.notified().await;
                            StopReason::Cancelled
                        }
                        Ending::OnRelease => {
                            ears.release.notified().await;
                            // Only a client still reading its pipe can answer these; at the
                            // end of the connection the SDK fails a request instead. The
                            // second is asked once the first is answered, after the engine
                            // has also tried to report its first refusal to the dropped stream.
                            for _ in 0..2 {
                                let asked = speaker
                                    .send_request(ReadTextFileRequest::new(
                                        session_id.clone(),
                                        PROBE,
                                    ))
                                    .block_task()
                                    .await;
                                let answer = answer_of(asked);
                                ears.answers
                                    .lock()
                                    .expect("the answer log is never poisoned")
                                    .push(answer);
                            }
                            StopReason::EndTurn
                        }
                    };
                    responder.respond(PromptResponse::new(stop))
                })
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_notification(
            async move |cancel: CancelNotification, _connection| {
                ears_on_cancel
                    .cancels
                    .lock()
                    .expect("the cancel log is never poisoned")
                    .push(cancel.session_id);
                ears_on_cancel.cancelled.notify_one();
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_to(ByteStreams::new(sdk_out.compat_write(), sdk_in.compat()))
        .await;
}

/// Read the engine's stream to its end.
async fn collect(mut stream: HarnessEventStream) -> Vec<Seen> {
    let mut seen = Vec::new();
    while let Some(next) = next_beat(&mut stream).await {
        seen.push(next);
    }
    seen
}

async fn next_beat(stream: &mut HarnessEventStream) -> Option<Seen> {
    let next = std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await?;
    Some(match next {
        Ok(HarnessEvent::MessageChunk { text }) => Seen::Chunk(text),
        Ok(HarnessEvent::ToolCallObserved { call }) => {
            Seen::Call(call.tool_call_id().to_owned(), call.status(), call.asked())
        }
        Ok(HarnessEvent::Completed { outcome }) => Seen::Completed(outcome),
        Ok(other) => Seen::Other(format!("{other:?}")),
        Err(error) => Seen::Failed(error.to_string()),
    })
}

/// The cancel frame the engine writes for `SESSION`, on a requested stop as on the
/// conversation driver's Stop.
fn engine_cancel_frame() -> String {
    wire::notification_line(
        wire::METHOD_SESSION_CANCEL,
        &wire::CancelParams {
            session_id: SESSION.to_owned(),
        },
    )
    .expect("the engine renders its cancel frame")
}

/// The engine's cancel frame names the method the SDK routes as `session/cancel`.
#[test]
fn the_engine_and_the_sdk_name_cancel_alike() {
    assert_eq!(
        AGENT_METHOD_NAMES.session_cancel,
        wire::METHOD_SESSION_CANCEL
    );
    let frame: Value = serde_json::from_str(&engine_cancel_frame()).expect("one JSON value");
    assert_eq!(
        frame,
        serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": {"sessionId": SESSION},
        })
    );
}

/// A stop asked mid-turn: the SDK parses ONE `session/cancel` for the engine's session, and its
/// agent then stops with `cancelled`. The engine names that stop on the outcome with the text
/// received, as in the `cancelled` case of `turn_stop.rs`; judging it is the caller's part (the
/// agent verb fails such a task, at its `timeout:` with the task's timeout).
#[tokio::test]
async fn a_stopped_turn_cancels_once_and_completes_with_the_partial_text() {
    let (engine_out, sdk_in) = tokio::io::duplex(64 * 1024);
    let (sdk_out, engine_in) = tokio::io::duplex(64 * 1024);
    let ears = Arc::new(Ears::default());
    let agent = tokio::spawn(serve(sdk_in, sdk_out, Arc::clone(&ears), Ending::OnCancel));

    let stop = HarnessStop::new();
    let request = HarnessRequest::new("start, then stop when told", "/tmp").with_stop(stop.clone());
    let mut stream = nika_harness::drive(engine_in, engine_out, request);
    let first = tokio::time::timeout(LIMIT, next_beat(&mut stream))
        .await
        .expect("the first beat arrives");
    assert_eq!(first, Some(Seen::Chunk(PARTIAL.to_owned())));
    assert!(stop.request(), "the engine serves the turn in flight");
    let rest = tokio::time::timeout(LIMIT, collect(stream))
        .await
        .expect("the engine's stream ends");
    tokio::time::timeout(LIMIT, agent)
        .await
        .expect("the agent ends once the engine hangs up")
        .expect("the agent task does not panic");

    assert_eq!(ears.cancels(), vec![SessionId::new(SESSION)]);
    assert_eq!(ears.prompts.load(Ordering::SeqCst), 1);
    assert_eq!(
        rest,
        vec![Seen::Completed(Box::new(
            HarnessOutcome::new(PARTIAL)
                .with_stop_reason(HarnessStopReason::Cancelled)
                .with_agent_info(Some(AgentInfo::new(None, None))),
        ))]
    );
}

/// A stop asked while a permission request is pending: the SDK reads that request answered with
/// the protocol's `cancelled` outcome, never an option (a refusal was offered), and the turn
/// ends `cancelled` after one `session/cancel`.
#[tokio::test]
async fn a_stop_answers_the_pending_permission_cancelled() {
    let (engine_out, sdk_in) = tokio::io::duplex(64 * 1024);
    let (sdk_out, engine_in) = tokio::io::duplex(64 * 1024);
    let ears = Arc::new(Ears::default());
    let agent = tokio::spawn(serve(
        sdk_in,
        sdk_out,
        Arc::clone(&ears),
        Ending::AsksThenOnCancel,
    ));

    let stop = HarnessStop::new();
    let request = HarnessRequest::new("start, ask, be stopped", "/tmp").with_stop(stop.clone());
    let mut stream = nika_harness::drive(engine_in, engine_out, request);
    // The ask's reply lane is held, unanswered, while the stop is asked.
    let held = loop {
        let next = tokio::time::timeout(
            LIMIT,
            std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)),
        )
        .await
        .expect("the ask arrives");
        match next {
            Some(Ok(
                HarnessEvent::PermissionAsked { reply, .. }
                | HarnessEvent::EscalationAsked { reply, .. },
            )) => break reply,
            Some(Ok(_)) => {}
            other => panic!("the ask arrives before the end: {other:?}"),
        }
    };
    assert!(stop.request(), "the engine serves the turn in flight");
    let rest = tokio::time::timeout(LIMIT, collect(stream))
        .await
        .expect("the engine's stream ends");
    drop(held);
    tokio::time::timeout(LIMIT, agent)
        .await
        .expect("the agent ends once the engine hangs up")
        .expect("the agent task does not panic");

    let outcomes = ears
        .outcomes
        .lock()
        .expect("the outcome log is never poisoned")
        .clone();
    assert_eq!(outcomes, vec!["Cancelled".to_owned()]);
    assert_eq!(ears.cancels(), vec![SessionId::new(SESSION)]);
    // The asked call never ended: the stopped turn's end still journals it once, with the
    // last status it was reported in, before the outcome.
    assert_eq!(
        rest,
        vec![
            Seen::Call("call-1".to_owned(), ToolCallStatus::Pending, true),
            Seen::Completed(Box::new(
                HarnessOutcome::new(PARTIAL)
                    .with_stop_reason(HarnessStopReason::Cancelled)
                    .with_agent_info(Some(AgentInfo::new(None, None))),
            )),
        ]
    );
}

/// A drop is not a stop: over bare `drive` on pipes, dropping the event stream mid-turn sends no
/// `session/cancel`, and the driver reads on after the drop: it still answers both of the
/// agent's requests. That it then reads the agent's final answer and returns is not asserted
/// here; it follows from the engine's code (`drive` ignores its failed sends to the dropped
/// stream and returns at the prompt result). The spawned path differs: dropping its stream ends
/// the adapter's whole process group at once, so a shipped turn does not run on. A caller that
/// wants the turn back asks the request's stop instead (the cases above); `Drop` cannot wait.
#[tokio::test]
async fn dropping_the_stream_mid_turn_sends_no_cancel() {
    let (engine_out, sdk_in) = tokio::io::duplex(64 * 1024);
    let (sdk_out, engine_in) = tokio::io::duplex(64 * 1024);
    let ears = Arc::new(Ears::default());
    let agent = tokio::spawn(serve(sdk_in, sdk_out, Arc::clone(&ears), Ending::OnRelease));

    let mut stream = nika_harness::drive(
        engine_in,
        engine_out,
        HarnessRequest::new("start, and be left", "/tmp"),
    );
    let first = tokio::time::timeout(LIMIT, next_beat(&mut stream))
        .await
        .expect("the first beat arrives");
    assert_eq!(first, Some(Seen::Chunk(PARTIAL.to_owned())));

    // The caller walks away mid-turn, then the agent is let finish.
    drop(stream);
    ears.release.notify_one();
    tokio::time::timeout(LIMIT, agent)
        .await
        .expect("the agent ends once the engine hangs up")
        .expect("the agent task does not panic");

    assert_eq!(ears.prompts.load(Ordering::SeqCst), 1);
    // The driver read on after the drop: it refused both requests in its own words. A client
    // that hung up at the drop would leave the first request failed by the end of the
    // connection, with another code and message; one that stopped at its first failed report
    // to the dropped stream would leave the second one failed.
    assert_eq!(ears.answers(), vec![REFUSED.to_owned(), REFUSED.to_owned()]);
    assert_eq!(ears.cancels(), Vec::<SessionId>::new());
}
