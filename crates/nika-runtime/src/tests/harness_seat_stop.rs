// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat task's `timeout:`, end to end on the REAL ACP client: the timer fires while the seat
//! streams its turn, the runtime asks the turn to stop instead of dropping it, and the seat
//! hears one `session/cancel`, ends its turn and is closed. The task fails with its timeout
//! (`NIKA-TIMEOUT-001`, never retried, even under a `retry:` that names the turn's own failure)
//! and its record keeps the text received, masked, with the agent's stop reason, and the
//! counts the stopped turn reported as one unpriced call; with a `schema:` and the timer firing
//! during the repair turn, it keeps the FIRST turn's message. A `schema:` answer met at once is
//! returned only once its session is closed, and a retry the timer fired in opens no session.
//! A typed seat whose stop came before its first prompt (the client then refuses to write it)
//! fails with its timeout alone: no access refusal, no text, no retry, no call. An image the turn
//! delivered before the timer fired is named on the record of a task that declares `images:`.
//!
//! The clock fires the task's timer once the seat has streamed the turn it stops (or, in one
//! case, when a retry's backoff starts); every other wait (the stop's grace, a backoff) is a
//! real one, which a seat that answers its stop at once never spends. A seat that never ends
//! its stopped turn is dropped when the grace passes, which that case's clock lets pass at
//! once. The seat answers its close a moment late, so a close the task did not wait for would
//! be answered after the stream was dropped.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use futures_util::StreamExt as _;
use nika_kernel::ai::harness::{
    DynAgentBackend, HarnessError, HarnessEvent, HarnessEventStream, HarnessRequest, HarnessStop,
};
use nika_kernel::clock::ClockDyn;
use nika_kernel_mock::{MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor};
use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
use nika_providers::{ExecutionAccessPlan, ModelNeed, VerbNeeds};
use nika_types::access::AccessClass;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Notify;

use super::*;

/// A key the seat streams before its stop: no frame and no record may carry it.
const SECRET: &str = "sk-live-7c2a9e41d0b3";

/// The task's `timeout:`.
const LIMIT: Duration = Duration::from_secs(5);

/// How the seat plays one prompt.
#[derive(Clone)]
enum Turn {
    /// Streams its text and ends the turn.
    Answers(String),
    /// Streams its text, lets the task's timer fire, and waits for the stop: on
    /// `session/cancel` it streams ` then stopped` and ends the turn `cancelled`.
    Stalls(String),
    /// Streams its text, lets the task's timer fire, and never answers anything again.
    Ignores(String),
    /// As [`Turn::Stalls`], and the cancelled turn's result reports its counts.
    Counts(String),
    /// Streams its text and ends the turn on a refusal.
    Refuses(String),
    /// Delivers [`png`] and waits until the task kept it ([`Kept`]), then plays as
    /// [`Turn::Stalls`], or as [`Turn::Ignores`] when `ignores`.
    Draws {
        text: String,
        ignores: bool,
        kept: Arc<Notify>,
    },
}

/// A PNG header (1×1) and a tag.
fn png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0".to_vec();
    bytes.extend_from_slice(b"late");
    bytes
}

/// The image operation codex-acp reports: its start, then its completed result with the bytes.
async fn image(w: &mut Writer, session: &str) {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(png());
    for update in [
        json!({"sessionUpdate": "tool_call", "toolCallId": "ig-1", "title": "Image generation",
            "status": "in_progress"}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "ig-1", "status": "completed",
            "rawOutput": {"status": "completed", "result": data},
            "content": [{"type": "content",
                "content": {"type": "image", "mimeType": "image/png", "data": data}}]}),
    ] {
        let params = json!({"sessionId": session, "update": update});
        send(
            w,
            &json!({"jsonrpc": "2.0", "method": "session/update", "params": params}),
        )
        .await;
    }
}

/// A session's stream that tells `told` when the task asks for the event after an image: it has
/// stored that image's bytes by then.
struct Kept {
    stream: HarnessEventStream,
    told: Arc<Notify>,
    image: bool,
}

impl futures_util::Stream for Kept {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if std::mem::take(&mut this.image) {
            this.told.notify_one();
        }
        let polled = this.stream.as_mut().poll_next(cx);
        this.image = matches!(
            polled,
            std::task::Poll::Ready(Some(Ok(HarnessEvent::ImageObserved { .. })))
        );
        polled
    }
}

/// A [`Seat`] whose sessions are [`Kept`].
struct Drawing(Seat, Arc<Notify>);

impl DynAgentBackend for Drawing {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let session = self.0.run_agent_boxed(request);
        let told = Arc::clone(&self.1);
        Box::pin(async move {
            Ok(Box::pin(Kept {
                stream: session.await?,
                told,
                image: false,
            }) as HarnessEventStream)
        })
    }
}

/// What the seat read: each method, in order.
type Heard = Arc<Mutex<Vec<String>>>;

/// When the seat answered its close, and when the task dropped the session's stream (where a
/// spawned adapter's process group is ended).
type Order = Arc<Mutex<Vec<&'static str>>>;

/// How late the seat answers its close: well inside the close's bound.
const CLOSE_DELAY: Duration = Duration::from_millis(150);

struct Seat {
    turns: Arc<Mutex<VecDeque<Turn>>>,
    sessions: Arc<AtomicUsize>,
    heard: Heard,
    streamed: Arc<Notify>,
    order: Order,
}

/// A session's stream that records when it is dropped.
struct Watched(HarnessEventStream, Order);

impl futures_util::Stream for Watched {
    type Item = Result<nika_kernel::ai::harness::HarnessEvent, HarnessError>;
    fn poll_next(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.get_mut().0.as_mut().poll_next(cx)
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.1.lock().expect("order").push("stream dropped");
    }
}

type Reader = BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>;
type Writer = tokio::io::WriteHalf<tokio::io::DuplexStream>;

async fn send(w: &mut Writer, message: &Value) {
    let mut bytes = serde_json::to_vec(message).expect("JSON");
    bytes.push(b'\n');
    let _ = w.write_all(&bytes).await;
    let _ = w.flush().await;
}

async fn chunk(w: &mut Writer, session: &str, text: &str) {
    let update = json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": text}});
    let params = json!({"sessionId": session, "update": update});
    send(
        w,
        &json!({"jsonrpc": "2.0", "method": "session/update", "params": params}),
    )
    .await;
}

/// The scripted seat's half of the session (the arguments: its turns, its session id, what it
/// heard, the timer's trigger, and the close's order).
type PeerSeat = (
    Arc<Mutex<VecDeque<Turn>>>,
    String,
    Heard,
    Arc<Notify>,
    Order,
);

async fn peer(mut r: Reader, mut w: Writer, seat: PeerSeat) {
    let (turns, session, heard, streamed, order) = seat;
    let config = json!([{"id":"model","name":"Model","category":"model","type":"select",
        "currentValue":"echo","options":[{"value":"echo","name":"Echo"}]}]);
    // The stalled prompt's id, and whether its cancelled result reports counts.
    let mut stalled: Option<(Value, bool)> = None;
    let mut line = String::new();
    loop {
        line.clear();
        if !matches!(r.read_line(&mut line).await, Ok(n) if n > 0) {
            return;
        }
        let request: Value = serde_json::from_str(&line).expect("JSON request");
        let method = request["method"].as_str().unwrap_or("<answer>").to_owned();
        heard.lock().expect("heard").push(method.clone());
        let result = match method.as_str() {
            "initialize" => json!({"protocolVersion": 1,
                "agentInfo": {"name": "scripted-seat"},
                "agentCapabilities": {"sessionCapabilities": {"close": {}}}}),
            "session/new" => json!({"sessionId": session, "configOptions": config}),
            "session/set_config_option" => json!({"configOptions": config}),
            "session/prompt" => {
                let turn = turns.lock().expect("turns").pop_front().expect("a turn");
                let counts = matches!(turn, Turn::Counts(_));
                let turn = match turn {
                    Turn::Draws {
                        text,
                        ignores,
                        kept,
                    } => {
                        image(&mut w, &session).await;
                        kept.notified().await;
                        if ignores {
                            Turn::Ignores(text)
                        } else {
                            Turn::Stalls(text)
                        }
                    }
                    turn => turn,
                };
                match turn {
                    Turn::Answers(text) => {
                        chunk(&mut w, &session, &text).await;
                        json!({"stopReason": "end_turn"})
                    }
                    Turn::Refuses(text) => {
                        chunk(&mut w, &session, &text).await;
                        json!({"stopReason": "refusal"})
                    }
                    Turn::Stalls(text) | Turn::Counts(text) => {
                        chunk(&mut w, &session, &text).await;
                        stalled = Some((request["id"].clone(), counts));
                        streamed.notify_one();
                        continue;
                    }
                    Turn::Ignores(text) | Turn::Draws { text, .. } => {
                        chunk(&mut w, &session, &text).await;
                        streamed.notify_one();
                        // Silent, its pipe open, until the client hangs up.
                        while matches!(r.read_line(&mut line).await, Ok(n) if n > 0) {
                            line.clear();
                        }
                        return;
                    }
                }
            }
            "session/cancel" => {
                if let Some((id, counts)) = stalled.take() {
                    chunk(&mut w, &session, " then stopped").await;
                    let mut ended = json!({"stopReason": "cancelled"});
                    if counts {
                        ended["usage"] = json!({"inputTokens": 200, "outputTokens": 80,
                            "cachedReadTokens": 1000, "cachedWriteTokens": 0,
                            "totalTokens": 1280});
                    }
                    send(
                        &mut w,
                        &json!({"jsonrpc": "2.0", "id": id, "result": ended}),
                    )
                    .await;
                }
                continue;
            }
            "session/close" => {
                tokio::time::sleep(CLOSE_DELAY).await;
                let answer = json!({"jsonrpc": "2.0", "id": request["id"], "result": {}});
                send(&mut w, &answer).await;
                order.lock().expect("order").push("close answered");
                continue;
            }
            _ => json!({}),
        };
        send(
            &mut w,
            &json!({"jsonrpc": "2.0", "id": request["id"], "result": result}),
        )
        .await;
    }
}

impl DynAgentBackend for Seat {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let (ours, theirs) = tokio::io::duplex(1024 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (peer_read, peer_write) = tokio::io::split(theirs);
        let session = format!("s-{}", self.sessions.fetch_add(1, Ordering::SeqCst) + 1);
        let seat = (
            Arc::clone(&self.turns),
            session,
            Arc::clone(&self.heard),
            Arc::clone(&self.streamed),
            Arc::clone(&self.order),
        );
        tokio::spawn(peer(BufReader::new(peer_read), peer_write, seat));
        let order = Arc::clone(&self.order);
        Box::pin(async move {
            let stream = nika_harness::drive(client_read, client_write, request);
            Ok(Box::pin(Watched(stream, order)) as HarnessEventStream)
        })
    }
}

/// The run's clock: the task's timer fires once the seat streamed the turn it stops, or when a
/// retry's backoff starts when `fires_in_backoff`; the stop's grace passes at once when
/// `grace_passes`, and any other wait is real.
struct Timed {
    base: Instant,
    streamed: Arc<Notify>,
    grace_passes: bool,
    fires_in_backoff: bool,
}

impl ClockDyn for Timed {
    fn now(&self) -> Instant {
        self.base
    }

    fn system_now(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH
    }

    async fn sleep(&self, duration: Duration) {
        if duration == LIMIT {
            self.streamed.notified().await;
        } else if duration == HarnessStop::GRACE {
            if !self.grace_passes {
                tokio::time::sleep(duration).await;
            }
        } else {
            if self.fires_in_backoff {
                self.streamed.notify_one();
            }
            tokio::time::sleep(duration).await;
        }
    }
}

/// The composer's resolver, scripted: `tok` is [`SECRET`].
struct Resolver;

impl WorkflowSecretResolver for Resolver {
    fn resolve(
        &self,
        name: &str,
        _reference: &nika_schema::types::SecretRef,
    ) -> Result<String, SecretResolveError> {
        match name {
            "tok" => Ok(SECRET.to_owned()),
            _ => Err(SecretResolveError {
                name: name.to_owned(),
                reason: "absent".to_owned(),
            }),
        }
    }
}

/// One run of the timed task on a seat that plays `turns`, with `task` lines under the task
/// and `agent` lines under its `agent:`: the outcome, the frames, and the methods the seat read.
async fn run_seat(
    task: &str,
    agent: &str,
    turns: &[Turn],
) -> (RunOutcome, Vec<Event>, Vec<String>) {
    run_on(task, agent, turns, false).await
}

/// [`run_seat`], the stop's grace passing at once when `grace_passes`.
async fn run_on(
    task: &str,
    agent: &str,
    turns: &[Turn],
    grace_passes: bool,
) -> (RunOutcome, Vec<Event>, Vec<String>) {
    let (outcome, events, heard, _) = run_ordered(task, agent, turns, grace_passes).await;
    (outcome, events, heard)
}

/// [`run_on`], with the order of the close's answer and the stream's drop.
async fn run_ordered(
    task: &str,
    agent: &str,
    turns: &[Turn],
    grace_passes: bool,
) -> (RunOutcome, Vec<Event>, Vec<String>, Vec<&'static str>) {
    let heard: Heard = Arc::new(Mutex::new(Vec::new()));
    let order: Order = Arc::new(Mutex::new(Vec::new()));
    let streamed = Arc::new(Notify::new());
    let seat = Seat {
        turns: Arc::new(Mutex::new(turns.iter().cloned().collect())),
        sessions: Arc::new(AtomicUsize::new(0)),
        heard: Arc::clone(&heard),
        streamed: Arc::clone(&streamed),
        order: Arc::clone(&order),
    };
    let clock = Timed {
        base: Instant::now(),
        streamed,
        grace_passes,
        fires_in_backoff: false,
    };
    let (outcome, events) = run_with(task, agent, Arc::new(seat), clock).await;
    let heard = heard.lock().expect("heard").clone();
    let order = order.lock().expect("order").clone();
    (outcome, events, heard, order)
}

/// One run of the timed task on `backend`, under `clock`: the outcome and the frames.
async fn run_with(
    task: &str,
    agent: &str,
    backend: Arc<dyn DynAgentBackend>,
    clock: Timed,
) -> (RunOutcome, Vec<Event>) {
    let yaml = format!(
        "nika: seat-stop\nmodel: mock/echo\npermits: {{}}\nsecrets:\n  tok: {{ source: env, \
         key: NIKA_TOK }}\ntasks:\n  ask:\n    timeout: \"5s\"\n{task}    agent:\n      \
         prompt: \"research the anchoring bias\"\n{agent}"
    );
    run_yaml(&yaml, backend, clock, None).await
}

/// One run of `yaml` on `backend`, under `clock`, with the access `plan` the CLI resolved
/// for a file that declares its route (its seat is then `codex`): the outcome and the frames.
async fn run_yaml(
    yaml: &str,
    backend: Arc<dyn DynAgentBackend>,
    clock: Timed,
    plan: Option<ExecutionAccessPlan>,
) -> (RunOutcome, Vec<Event>) {
    run_in(yaml, backend, clock, plan, RuntimeConfig::default()).await
}

/// [`run_yaml`] under `config`: a run with a project root keeps the images a seat delivers.
async fn run_in(
    yaml: &str,
    backend: Arc<dyn DynAgentBackend>,
    clock: Timed,
    plan: Option<ExecutionAccessPlan>,
    config: RuntimeConfig,
) -> (RunOutcome, Vec<Event>) {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    // The verbs' default model stands in for the file's `model:`, the composer's job.
    let model = if plan.is_some() {
        DECLARED_MODEL
    } else {
        "mock/echo"
    };
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            model,
        ),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            model,
        ),
        clock,
        config,
    )
    .with_secret_resolver(Arc::new(Resolver));
    let seat = if plan.is_some() {
        "codex"
    } else {
        "scripted-seat"
    };
    let runtime = match plan {
        Some(plan) => runtime.with_access_plan(plan),
        None => runtime,
    };
    let runtime = (runtime.with_harness_backend(backend, seat.into())).expect("seated");
    let mut sink = VecSink::new();
    let outcome = tokio::time::timeout(
        Duration::from_secs(30),
        runtime.run(&wf, &report, &mut DeterministicStamper::new(), &mut sink),
    )
    .await
    .expect("the stopped task ends within its grace")
    .expect("the run settles");
    (outcome, sink.into_events())
}

/// The `task_failed` frame's error.
fn failed_frame(events: &[Event]) -> Value {
    let raw = (events.iter().rev())
        .find(|e| e.kind == EventKind::TaskFailed && e.str_field("task") == Some("ask"))
        .and_then(|e| e.str_field("outcome"))
        .expect("the task_failed frame");
    let outcome: Value = serde_json::from_str(raw).expect("JSON");
    outcome["payload"]["error"].clone()
}

/// The timer fires mid-turn: one cancel, one close, and the task fails with its timeout and
/// the text received, masked, with the agent's stop reason. A `retry:` naming the turn's own
/// failure never replays it: the budget is spent.
#[tokio::test]
async fn a_seat_task_timeout_stops_the_turn_and_keeps_its_text() {
    let retry = "    retry: { max_attempts: 3, backoff_ms: 1, on_codes: [NIKA-INFER-001] }\n";
    let turns = [
        Turn::Stalls(format!("found {SECRET}")),
        Turn::Answers("again".to_owned()),
    ];
    let (outcome, events, heard) = run_seat(retry, "", &turns).await;
    assert!(!outcome.ok);
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(
        (error.code.as_str(), error.message.as_str(), error.transient),
        (
            "NIKA-TIMEOUT-001",
            "task exceeded its timeout of 5000 ms",
            false
        )
    );
    let kept = json!({
        "partial_output": format!("found {} then stopped", secret::REDACTED),
        "stop_reason": "cancelled",
    });
    assert_eq!(error.details.map(Value::Object), Some(kept.clone()));
    assert_eq!(failed_frame(&events)["details"], kept);
    assert_eq!(
        heard,
        [
            "initialize",
            "session/new",
            "session/set_config_option",
            "session/prompt",
            "session/cancel",
            "session/close"
        ],
        "one session, stopped and closed, never replayed"
    );
    assert_eq!(
        (outcome.priced_calls, outcome.unpriced_calls),
        (0, 1),
        "the stopped turn is one call of unknown counts"
    );
    let journal = (events.iter())
        .map(|e| serde_json::to_string(e).expect("event"))
        .collect::<String>();
    assert!(!journal.contains(SECRET), "no frame carries the key");
}

/// The timer fires during the repair turn: the task fails with its timeout, and its partial
/// output is the FIRST turn's message, masked, which the stopped repair never replaced.
#[tokio::test]
async fn a_timeout_during_the_repair_keeps_the_first_message() {
    let schema = "      schema: { type: object, required: [title], properties: { title: { type: \
                  string } } }\n";
    let turns = [
        Turn::Answers(format!(r#"{{"note": "first {SECRET}"}}"#)),
        Turn::Stalls(r#"{"tit"#.to_owned()),
    ];
    let (outcome, events, heard) = run_seat("", schema, &turns).await;
    assert!(!outcome.ok);
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(error.code, "NIKA-TIMEOUT-001");
    let kept = json!({"partial_output": format!(r#"{{"note": "first {}"}}"#, secret::REDACTED)});
    assert_eq!(error.details.map(Value::Object), Some(kept.clone()));
    assert_eq!(failed_frame(&events)["details"], kept);
    assert_eq!(
        heard,
        [
            "initialize",
            "session/new",
            "session/set_config_option",
            "session/prompt",
            "session/prompt",
            "session/cancel",
            "session/close"
        ]
    );
}

/// A seat that never ends its stopped turn is dropped once the stop's grace passes on the run's
/// clock: the task fails with its timeout, as a dropped attempt does, and keeps no text.
#[tokio::test]
async fn a_seat_that_never_ends_its_turn_is_dropped_after_the_grace() {
    let turns = [Turn::Ignores("half".to_owned())];
    let (outcome, _, heard) = run_on("", "", &turns, true).await;
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(error.code, "NIKA-TIMEOUT-001");
    assert_eq!(error.details, None, "a dropped attempt hands nothing back");
    assert_eq!(
        (outcome.priced_calls, outcome.unpriced_calls),
        (0, 0),
        "a dropped attempt reports no call"
    );
    assert_eq!(heard.first().map(String::as_str), Some("initialize"));
}

/// The task's `task_failed` frame.
fn failed_event(events: &[Event]) -> &Event {
    (events.iter().rev())
        .find(|e| e.kind == EventKind::TaskFailed && e.str_field("task") == Some("ask"))
        .expect("the task_failed frame")
}

/// A `schema:` task settled at its first turn's end, by an answer met at once or by a refusal,
/// ends only once its session is closed: the seat answers the close before the session's stream
/// is dropped (where a spawned adapter's process group is ended). The value is that first
/// answer; the refusal fails the task as it would have.
#[tokio::test]
async fn a_schema_task_settled_at_its_turn_end_returns_once_its_session_is_closed() {
    let schema = "      schema: { type: object, required: [title], properties: { title: { type: \
                  string } } }\n";
    let one_session = [
        "initialize",
        "session/new",
        "session/set_config_option",
        "session/prompt",
        "session/close",
    ];
    let answered = [Turn::Answers(r#"{"title": "first"}"#.to_owned())];
    let (outcome, _, heard, order) = run_ordered("", schema, &answered, false).await;
    assert!(outcome.ok, "the answer is the task's value");
    assert_eq!(outcome.records["ask"].output, json!({"title": "first"}));
    assert_eq!(heard, one_session);
    assert_eq!(
        order,
        ["close answered", "stream dropped"],
        "the close is answered before the session's stream ends"
    );

    let refused = [Turn::Refuses("no".to_owned())];
    let (outcome, _, heard, order) = run_ordered("", schema, &refused, false).await;
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(error.code, "NIKA-INFER-001");
    assert_eq!(heard, one_session);
    assert_eq!(order, ["close answered", "stream dropped"]);
}

/// The stopped turn reported its counts: the timeout record keeps them as one call of the
/// seat's, unpriced for the subscription that served it, never a $0.
#[tokio::test]
async fn a_stopped_turn_that_reported_its_counts_is_one_unpriced_call() {
    let turns = [Turn::Counts("found".to_owned())];
    let (outcome, events, _) = run_seat("", "", &turns).await;
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(error.code, "NIKA-TIMEOUT-001");
    let frame = failed_event(&events);
    let counts = [
        "tokens_in",
        "tokens_out",
        "tokens_cache_read",
        "tokens_cache_write",
        "tokens_reasoning",
    ]
    .map(|key| frame.int_field(key));
    assert_eq!(counts, [Some(1200), Some(80), Some(1000), Some(0), None]);
    assert_eq!(
        (
            frame.str_field("cost_unpriced"),
            frame.str_field("usage_source"),
            frame.str_field("seat_stop_reason"),
        ),
        (
            Some("subscription_quota"),
            Some("adapter_prompt_result"),
            Some("cancelled")
        )
    );
    assert_eq!(frame.field("cost_usd"), None, "never a $0");
    let spend = &outcome.settlement.spend;
    assert_eq!(
        (
            outcome.priced_calls,
            outcome.unpriced_calls,
            spend.total_cost_usd,
            spend.qualifier
        ),
        (0, 1, None, nika_event::settlement::CostQualifier::Unpriced)
    );
}

/// A seat whose session fails at once with a session death, which a `retry:` replays, while its
/// driver still serves the stop for a while, as one still closing its session does.
struct Lingering(Arc<AtomicUsize>);

impl DynAgentBackend for Lingering {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        if let Some(guard) = request.stop.as_ref().map(HarnessStop::serve) {
            tokio::spawn(async move {
                let _serving = guard;
                tokio::time::sleep(Duration::from_secs(2)).await;
            });
        }
        let died = HarnessError::Session {
            reason: "the adapter exited".to_owned(),
        };
        let stream = futures_util::stream::iter([Err(died)]);
        Box::pin(async move { Ok(Box::pin(stream) as HarnessEventStream) })
    }
}

/// The timer fires during a retry's backoff while the failed attempt's driver still serves the
/// stop: the next attempt opens no session, and the task fails with its timeout, keeping no
/// text, never retried again.
#[tokio::test]
async fn a_retry_the_timer_fired_in_opens_no_session() {
    let sessions = Arc::new(AtomicUsize::new(0));
    let clock = Timed {
        base: Instant::now(),
        streamed: Arc::new(Notify::new()),
        grace_passes: false,
        fires_in_backoff: true,
    };
    let retry = "    retry: { max_attempts: 3, backoff_ms: 200 }\n";
    let seat = Arc::new(Lingering(Arc::clone(&sessions)));
    let (outcome, _) = run_with(retry, "", seat, clock).await;
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(
        (error.code.as_str(), error.transient, error.details),
        ("NIKA-TIMEOUT-001", false, None)
    );
    assert_eq!(
        sessions.load(Ordering::SeqCst),
        1,
        "one session, never a second"
    );
}

/// The model a declared route's task runs.
const DECLARED_MODEL: &str = "openai/gpt-6-astra";

/// The plan the CLI resolves for a file that declares the codex ACP route: a signed-in codex
/// seat, an unused API key.
fn declared_plan(wf: &RawWorkflow) -> ExecutionAccessPlan {
    let readiness =
        |priced, locus, class| ProviderReadiness::new(true, true, None, None, priced, locus, class);
    let api = ProviderProbe::new(
        "openai",
        true,
        true,
        "OPENAI_API_KEY",
        false,
        readiness(true, ExecutionLocus::Cloud, AccessClass::Api),
        "https://api.openai.com",
    );
    let codex = ProviderProbe::new(
        "codex",
        false,
        true,
        "",
        false,
        readiness(false, ExecutionLocus::Loopback, AccessClass::Harness),
        "",
    )
    .with_serves(vec!["openai".to_owned()]);
    let requirement = (wf.run.as_ref())
        .and_then(|run| run.value.access_requirement())
        .expect("declared");
    nika_providers::resolve_execution_plan_declared(
        &[ModelNeed::new(DECLARED_MODEL, false, true)],
        &[api, codex],
        None,
        VerbNeeds::new(false, true),
        Some(&requirement),
    )
}

/// A seat that serves the stop from its first beat and, once the stop is asked, ends as the
/// client does when the stop comes before its first prompt: the closing beat, then its refusal
/// to write the prompt. It counts the sessions it opens and the refusals it handed back (read
/// once the stop was asked, so the runtime waited for them).
struct RefusesItsFirstPrompt {
    sessions: Arc<AtomicUsize>,
    handed_back: Arc<AtomicUsize>,
    streamed: Arc<Notify>,
}

impl DynAgentBackend for RefusesItsFirstPrompt {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        self.sessions.fetch_add(1, Ordering::SeqCst);
        let stop = request.stop.expect("the seat request carries the stop");
        let serving = stop.serve();
        let (streamed, handed_back) = (Arc::clone(&self.streamed), Arc::clone(&self.handed_back));
        let beats = async move {
            streamed.notify_one();
            stop.requested().await;
            handed_back.fetch_add(1, Ordering::SeqCst);
            drop(serving);
            let reason = "the stop was asked before the session's first prompt was written: no \
                          prompt was sent and no turn ran"
                .to_owned();
            futures_util::stream::iter([
                Ok(HarnessEvent::SessionClosing),
                Err(HarnessError::Refused { reason }),
            ])
        };
        let stream = futures_util::stream::once(beats).flatten();
        Box::pin(async move { Ok(Box::pin(stream) as HarnessEventStream) })
    }
}

/// The timer fires on a typed seat task (the file declares the codex ACP route) before its
/// session's first prompt: the client refuses to write it, a refusal that is no access refusal.
/// The task fails with its timeout alone: no `access_refused`, no text, one session under a
/// `retry:` that names the code of the attempt stopped before its turn, and no call counted.
#[tokio::test]
async fn a_typed_seat_stopped_before_its_first_prompt_fails_with_its_timeout_alone() {
    let yaml = format!(
        "nika: seat-stop-typed\nmodel: {DECLARED_MODEL}\npermits: {{}}\nrun:\n  access:\n    \
         via: codex\n    protocol: acp\n    fallback: none\ntasks:\n  ask:\n    timeout: \
         \"5s\"\n    retry: {{ max_attempts: 3, backoff_ms: 1, on_codes: [NIKA-INFER-001] \
         }}\n    agent:\n      prompt: \"research the anchoring bias\"\n"
    );
    let wf = nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let plan = declared_plan(&wf);
    assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
    let streamed = Arc::new(Notify::new());
    let (sessions, handed_back) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let seat = RefusesItsFirstPrompt {
        sessions: Arc::clone(&sessions),
        handed_back: Arc::clone(&handed_back),
        streamed: Arc::clone(&streamed),
    };
    let clock = Timed {
        base: Instant::now(),
        streamed,
        grace_passes: false,
        fires_in_backoff: false,
    };
    let (outcome, events) = run_yaml(&yaml, Arc::new(seat), clock, Some(plan)).await;
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(
        (error.code.as_str(), error.transient, error.details),
        ("NIKA-TIMEOUT-001", false, None),
        "the timeout alone, with no partial text"
    );
    let frame = failed_event(&events);
    assert_eq!(frame.field("access_refused"), None, "no access refusal");
    assert_eq!(frame.field("cost_unpriced"), None);
    assert_eq!(failed_frame(&events)["details"], Value::Null);
    assert_eq!(
        (outcome.priced_calls, outcome.unpriced_calls),
        (0, 0),
        "no prompt went out: no call"
    );
    assert_eq!(sessions.load(Ordering::SeqCst), 1, "never retried");
    assert_eq!(
        handed_back.load(Ordering::SeqCst),
        1,
        "the served stop's refusal was read, not dropped"
    );
}

/// The run of a task under `images` whose seat delivers [`png`], then stalls (or, `ignores`,
/// never ends its turn): the outcome, the frames, and whether anything was written at `save:`.
async fn run_drawing(images: &str, ignores: bool) -> (RunOutcome, Vec<Event>, bool) {
    let project = std::env::temp_dir().join(format!(
        "nika-seat-stop-image-{}-{}-{ignores}",
        std::process::id(),
        images.len()
    ));
    let _ = std::fs::remove_dir_all(&project);
    std::fs::create_dir_all(&project).expect("project");
    let streamed = Arc::new(Notify::new());
    let text = "drawn".to_owned();
    let kept = Arc::new(Notify::new());
    let turn = Turn::Draws {
        text,
        ignores,
        kept: Arc::clone(&kept),
    };
    let seat = Seat {
        turns: Arc::new(Mutex::new([turn].into())),
        sessions: Arc::new(AtomicUsize::new(0)),
        heard: Arc::new(Mutex::new(Vec::new())),
        streamed: Arc::clone(&streamed),
        order: Arc::new(Mutex::new(Vec::new())),
    };
    let clock = Timed {
        base: Instant::now(),
        streamed,
        grace_passes: ignores,
        fires_in_backoff: false,
    };
    let yaml = format!(
        "nika: seat-stop\nmodel: mock/echo\npermits:\n  fs:\n    write: [\"./out/**\"]\ntasks:\n  \
         ask:\n    timeout: \"5s\"\n    agent:\n      prompt: \"draw a paper boat\"\n{images}"
    );
    let config = RuntimeConfig::default().with_sandbox_root(project.clone());
    let (outcome, events) = run_in(&yaml, Arc::new(Drawing(seat, kept)), clock, None, config).await;
    let written = project.join("out").exists();
    let _ = std::fs::remove_dir_all(&project);
    (outcome, events, written)
}

/// #2484 · an image the seat delivered before the task's timer fired was paid for and its bytes
/// are kept, but the record named nothing: neither the person nor an `on_error:` could find it.
/// The timeout names each one, whether the stopped turn was handed back or dropped; nothing is
/// saved for a task that failed.
#[tokio::test]
async fn an_image_delivered_before_the_timeout_is_named_on_its_record() {
    use sha2::Digest as _;
    let images = "      images:\n        save: \"./out/boat.png\"\n";
    for ignores in [false, true] {
        let (outcome, events, written) = run_drawing(images, ignores).await;
        let error = outcome.records["ask"].error.clone().expect("a failure");
        assert_eq!(error.code, "NIKA-TIMEOUT-001");
        assert!(!written, "a failed task saves nothing");
        let observed: Value = (events.iter())
            .find(|e| e.kind == EventKind::AgentImageObserved)
            .and_then(|e| e.str_field("harness_image"))
            .and_then(|raw| serde_json::from_str(raw).ok())
            .expect("the image's own frame");
        let blob = observed["blob"]["hash"].as_str().expect("a kept image");
        let size = png().len();
        let details = Value::Object(error.details.expect("details"));
        assert_eq!(
            details["images"],
            json!([{
                "sha256": format!("{:x}", sha2::Sha256::digest(png())),
                "mime_type": "image/png",
                "size_bytes": size,
                "blob": blob,
            }]),
            "ignores {ignores}"
        );
        assert_eq!(
            error.message,
            format!(
                "task exceeded its timeout of 5000 ms · received and kept, not saved: image/png, \
                 {size} bytes, blob {blob}"
            )
        );
        assert_eq!(failed_frame(&events)["details"], details);
        assert_eq!(details.get("partial_output").is_some(), !ignores);
    }
}

/// Without `images:` a seat's image is trace evidence alone (spec 02 §Harness images): the
/// timeout's record is what it was.
#[tokio::test]
async fn a_timeout_names_no_image_of_a_task_that_declares_none() {
    let (outcome, _, _) = run_drawing("", false).await;
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(error.message, "task exceeded its timeout of 5000 ms");
    assert_eq!(
        error.details.map(Value::Object),
        Some(json!({"partial_output": "drawn then stopped", "stop_reason": "cancelled"}))
    );
}
