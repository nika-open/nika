// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's own image tool on a scripted seat: a draw delivered, recorded and billed as
//! fixture 043 records it; a call past `max:`, a reference outside the session directory or
//! outside `permits.fs.read`, and a call the ceiling refuses, each a tool error stating the rule
//! with its record written and nothing drawn; `NIKA-INFER-006` on a seat with an image channel
//! of its own before any session; the server stopped once the attempt returns; the bearer in no
//! event; the ask's decision joined to its row.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use nika_error::traits::NikaErrorCode as _;
use nika_kernel::ai::harness::{
    DrawAnswer, DrawCall, DrawReply, DrawRequest, DynAgentBackend, EngineToolServer,
    EngineToolSession, HarnessError, HarnessEvent, HarnessEventStream, HarnessOutcome,
    HarnessRequest, HarnessStop, HarnessToolCall, HarnessToolMount, ImageReference,
    ImageReferences,
};
use nika_types::access::SeatImageChannel;
use nika_verb_invoke::{InvokeInput, InvokeOutput, VerbInvokeError};
use serde_json::{Value, json};

use super::{
    AFTER_THE_STOP, DrawTools, NOT_EDITABLE, NOT_KEPT, NOT_SESSION_PATH, NOT_TAKEN, PAST_MAX,
    PROVIDER_FAILED, REFUSED_AFTER_THE_STOP, SERVES_THE_TOOL, STOPPED, TOOL,
};
use crate::harness_images::HarnessRun;
use crate::harness_path::{BuiltinCall, HarnessSeat};
use crate::{AgentDraw, AgentEvent, AgentImages, AgentInput, AgentObserver, VerbAgentError};

/// The server's key in these tests: named so that no rule on secret names reads it, and
/// asserted absent from every event.
const KEY_TEXT: &str = "5d2c8e0a91f74b36a0c4e7d19b82f6c3";
/// The 1 by 1 grey PNG of fixtures 039 to 043.
const PNG: [u8; 67] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x00, 0x00, 0x00, 0x00, 0x3a, 0x7e, 0x9b,
    0x55, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x68, 0x00, 0x00, 0x00,
    0x82, 0x00, 0x81, 0xda, 0x45, 0x08, 0x3b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];
/// The head of a GIF: a whole image of a type the edit mode does not take.
const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
const PNG_SHA256: &str = "e124007e0371a272f11e7fbc2414aff5a1095f3a46ad29771ea1bf3f8a5b07ca";
/// Fixture 043's sent prompt and the call's prompt, a whole line of it.
const SENT: &str = "Draw one image with the draw_image tool.\n\
    A small red paper boat on calm blue water, soft morning light.\n";
const BOAT: &str = "A small red paper boat on calm blue water, soft morning light.";
/// A prompt the builtin refuses as written, before any request.
const REFUSED_PROMPT: &str = "a boat described at a length the model does not take";
/// A prompt whose request the provider fails (code 003), in words that carry a masked key.
const FAILED_PROMPT: &str = "a boat the provider will not draw";
/// The provider's own words for that failure, which no failure of the task may carry.
const PROVIDER_WORDS: &str = "openai HTTP 401: Incorrect API key provided: sk-proj-****abcd";

fn b64(bytes: &[u8]) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
}

/// The answers the engine gave, in order.
type Answers = Arc<Mutex<Vec<DrawAnswer>>>;

/// One call of the tool, its answer recorded into `answers`.
fn call(request: DrawRequest, answers: &Answers) -> DrawCall {
    let answers = Arc::clone(answers);
    let reply = DrawReply::new(Box::new(move |answer| answers.lock().unwrap().push(answer)));
    DrawCall::new(request, reply)
}

/// Calls queued before the session, then none; dropping them says the server stopped.
struct Queued {
    calls: VecDeque<DrawCall>,
    stopped: Arc<AtomicBool>,
}

impl futures_core::Stream for Queued {
    type Item = DrawCall;
    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<DrawCall>> {
        Poll::Ready(self.calls.pop_front())
    }
}

impl Drop for Queued {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

/// A server whose one opening hands over the queued calls, counting its openings.
struct Server {
    calls: Mutex<Vec<DrawCall>>,
    opened: AtomicUsize,
    stopped: Arc<AtomicBool>,
}

impl Server {
    fn with(calls: Vec<DrawCall>) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(calls),
            opened: AtomicUsize::new(0),
            stopped: Arc::new(AtomicBool::new(false)),
        })
    }
}

impl EngineToolServer for Server {
    fn open(&self, _session_dir: &std::path::Path) -> Result<EngineToolSession, HarnessError> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        let calls = std::mem::take(&mut *self.calls.lock().unwrap()).into();
        let queued = Queued {
            calls,
            stopped: Arc::clone(&self.stopped),
        };
        let tools = vec!["draw_image".to_owned()];
        let mount = HarnessToolMount::new("nika", tools, "http://127.0.0.1:9/mcp", KEY_TEXT);
        Ok(EngineToolSession::new(mount, Box::pin(queued)))
    }
}

/// The builtin calls, recorded, answered as `nika:read` and `nika:image_generate` would be: a
/// read of `outside.png` is refused by `permits.fs.read`, a read of `boat.gif` gives a GIF, any
/// other read gives the PNG; a draw of `REFUSED_PROMPT` is refused as written (code 001) before
/// any request, a draw while `stop_on_draw` is set asks that stop and never answers, any other
/// draw gives the PNG at $0.04.
#[derive(Default)]
struct Tools {
    calls: Mutex<Vec<(String, Value)>>,
    /// Whether each `nika:image_generate` call was marked as the engine's own.
    served: Mutex<Vec<bool>>,
    stop_on_draw: Mutex<Option<HarnessStop>>,
}

impl Tools {
    fn named(&self, tool: &str) -> Vec<Value> {
        let calls = self.calls.lock().unwrap();
        (calls.iter())
            .filter(|(name, _)| name == tool)
            .map(|(_, args)| args.clone())
            .collect()
    }
}

impl DrawTools for Tools {
    fn invoke(
        &self,
        call: InvokeInput,
    ) -> Pin<Box<dyn Future<Output = Result<InvokeOutput, VerbInvokeError>> + Send + '_>> {
        let named = (call.tool.clone(), call.args.clone());
        self.calls.lock().unwrap().push(named);
        if call.tool == TOOL {
            self.served.lock().unwrap().push(call.engine_served);
        }
        if call.tool == TOOL
            && let Some(stop) = self.stop_on_draw.lock().unwrap().clone()
        {
            return Box::pin(async move {
                let _ = stop.request();
                std::future::pending::<Result<InvokeOutput, VerbInvokeError>>().await
            });
        }
        let refused = |code: &str, why: &str| VerbInvokeError::ToolReportedError {
            tool: call.tool.clone(),
            content_tail: why.to_owned(),
            spec_code: Some(code.to_owned()),
            transient: false,
        };
        let answer = match call.tool.as_str() {
            "nika:read" if call.args["path"] == "refs/outside.png" => {
                Err(refused("NIKA-SEC-004", "outside the read grants"))
            }
            "nika:read" if call.args["path"] == "refs/boat.gif" => {
                Ok(json!({"bytes_base64": b64(GIF), "len": GIF.len()}))
            }
            "nika:read" => Ok(json!({"bytes_base64": b64(&PNG), "len": PNG.len()})),
            _ if call.args["prompt"] == REFUSED_PROMPT => Err(refused(
                "NIKA-BUILTIN-IMAGE_GENERATE-001",
                "the prompt is longer than the model takes",
            )),
            _ if call.args["prompt"] == FAILED_PROMPT => {
                Err(refused("NIKA-BUILTIN-IMAGE_GENERATE-003", PROVIDER_WORDS))
            }
            _ => Ok(json!({"images": [{"index": 0, "mime_type": "image/png",
                "bytes_base64": b64(&PNG)}], "cost_usd": 0.04})),
        };
        let output = answer.map(|value| {
            let mut output = InvokeOutput::new(call.tool.clone(), value.to_string());
            output.structured = Some(value);
            output
        });
        Box::pin(async move { output })
    }
}

/// A backend recording its requests and playing its tape; it asks `stop_on_start` once its
/// session starts, when set.
struct Backend {
    tape: Mutex<Option<Tape>>,
    requests: Mutex<Vec<HarnessRequest>>,
    stop_on_start: Mutex<Option<HarnessStop>>,
}

/// The session's beats: `before` at once; `after` once `gate`'s answers number its count, as a
/// seat sends the row and the end of a turn only once its calls of the tool are answered.
#[derive(Default)]
struct Tape {
    before: VecDeque<HarnessEvent>,
    after: VecDeque<HarnessEvent>,
    gate: Option<(Answers, usize)>,
}

impl futures_core::Stream for Tape {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(beat) = self.before.pop_front() {
            return Poll::Ready(Some(Ok(beat)));
        }
        if let Some((answers, needed)) = &self.gate
            && answers.lock().unwrap().len() < *needed
        {
            // The verb answers the waiting call on this same read, then polls again.
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready(self.after.pop_front().map(Ok))
    }
}

impl DynAgentBackend for Backend {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        self.requests.lock().unwrap().push(request);
        if let Some(stop) = self.stop_on_start.lock().unwrap().as_ref() {
            let _ = stop.request();
        }
        let tape = self.tape.lock().unwrap().take().unwrap_or_default();
        Box::pin(async move { Ok(Box::pin(tape) as HarnessEventStream) })
    }
}

/// A backend playing `before`, then `after` once `gate` holds its count of answers.
fn taped(
    before: Vec<HarnessEvent>,
    after: Vec<HarnessEvent>,
    gate: Option<(Answers, usize)>,
) -> Arc<Backend> {
    let tape = Tape {
        before: before.into(),
        after: after.into(),
        gate,
    };
    Arc::new(Backend {
        tape: Mutex::new(Some(tape)),
        requests: Mutex::new(Vec::new()),
        stop_on_start: Mutex::new(None),
    })
}

/// A backend playing `tape` at once.
fn backend(tape: Vec<HarnessEvent>) -> Arc<Backend> {
    taped(tape, Vec::new(), None)
}

/// A backend playing `tape` once `needed` calls are answered into `answers`.
fn answered_then(answers: &Answers, needed: usize, tape: Vec<HarnessEvent>) -> Arc<Backend> {
    taped(Vec::new(), tape, Some((Arc::clone(answers), needed)))
}

fn completed(text: &str) -> HarnessEvent {
    HarnessEvent::Completed {
        outcome: Box::new(HarnessOutcome::new(text)),
    }
}

#[derive(Default)]
struct Events(Mutex<Vec<AgentEvent>>);

impl AgentObserver for Events {
    fn on_event(&self, event: &AgentEvent) {
        self.0.lock().unwrap().push(event.clone());
    }
}

impl Events {
    fn all(&self) -> Vec<AgentEvent> {
        self.0.lock().unwrap().clone()
    }

    fn records(&self) -> Vec<Value> {
        (self.all().iter())
            .filter_map(|event| match event {
                AgentEvent::HarnessImageRequestObserved { request } => Some(request.record()),
                _ => None,
            })
            .collect()
    }
}

/// A store keeping nothing, answering every put.
struct Store;

impl crate::spill::SpillStoreDyn for Store {
    fn put(
        &self,
        data: bytes::Bytes,
        mime: &'static str,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<nika_kernel::BlobMetadata, nika_kernel::BlobError>>
                + Send
                + '_,
        >,
    > {
        let size = data.len() as u64;
        Box::pin(async move { Ok(nika_kernel::BlobMetadata::new("fixture-blob", mime, size)) })
    }
}

/// A store refusing every put.
struct FullStore;

impl crate::spill::SpillStoreDyn for FullStore {
    fn put(
        &self,
        _data: bytes::Bytes,
        _mime: &'static str,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<nika_kernel::BlobMetadata, nika_kernel::BlobError>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async {
            Err(nika_kernel::BlobError::Io {
                reason: "the store is full".to_owned(),
            })
        })
    }
}

/// A task drawing with `model`, at most `max` images, `prompt` its text.
fn drawing(model: &str, max: u8, prompt: &str) -> AgentInput {
    let mut input = AgentInput::new(prompt);
    input.images = Some(AgentImages::new(None).with_draw(AgentDraw::new(model, max)));
    input
}

/// One attempt on `seat` with the scripted tools and store.
async fn attempt(
    seat: &HarnessSeat,
    input: AgentInput,
    tools: &Tools,
    events: &Events,
) -> Result<HarnessRun, VerbAgentError> {
    let store: Arc<dyn crate::spill::SpillStoreDyn> = Arc::new(Store);
    super::super::run_on_harness_drawing(seat, input, events, Some(&store), Some(tools)).await
}

fn served_seat(backend: &Arc<Backend>, server: &Arc<Server>) -> HarnessSeat {
    let server: Arc<dyn EngineToolServer> = server.clone();
    HarnessSeat::new(backend.clone(), "/work/project").serving_draw(server, None)
}

/// An image drawn that the task's store refuses fails the task, and the seat is told the image
/// was drawn and could not be kept, never that nothing was drawn.
#[tokio::test]
async fn an_image_the_store_refuses_is_answered_drawn_and_not_kept() {
    let answers = Answers::default();
    let server = Server::with(vec![call(DrawRequest::new(BOAT, None, None), &answers)]);
    let backend = answered_then(&answers, 1, vec![completed("never")]);
    let (tools, events) = (Tools::default(), Events::default());
    let seat = served_seat(&backend, &server);
    let store: Arc<dyn crate::spill::SpillStoreDyn> = Arc::new(FullStore);
    let input = drawing("mock/mock-image-1", 1, SENT);
    let outcome =
        super::super::run_on_harness_drawing(&seat, input, &events, Some(&store), Some(&tools))
            .await;
    let error = outcome.expect_err("the task fails");
    assert!(
        error.to_string().contains("could not be stored"),
        "the store's refusal fails the task: {error}"
    );
    let answers = answers.lock().unwrap().clone();
    let [DrawAnswer::Refused { text }] = answers.as_slice() else {
        panic!("one refusal answered, got {answers:?}");
    };
    assert_eq!(text, NOT_KEPT);
    assert_eq!(tools.named(TOOL).len(), 1, "the image was drawn");
}

/// Fixture 043 · one call drawn: its image delivered and answered as image 0, its record and
/// its observation as the fixture holds them, one `nika:image_generate` call with `n: 1` on the
/// declared model writing nothing, its cost on the output, the mount on the request, the server
/// stopped once the attempt returned, and the bearer in no event.
#[tokio::test]
async fn a_draw_is_delivered_recorded_and_billed() {
    let answers = Answers::default();
    let server = Server::with(vec![call(DrawRequest::new(BOAT, None, None), &answers)]);
    let backend = answered_then(&answers, 1, vec![completed("Here is the red paper boat.")]);
    let (tools, events) = (Tools::default(), Events::default());
    let seat = served_seat(&backend, &server);
    let run = attempt(
        &seat,
        drawing("mock/mock-image-1", 1, SENT),
        &tools,
        &events,
    )
    .await
    .expect("the attempt completes");

    assert_eq!(run.received.len(), 1);
    assert_eq!(run.received[0].sha256, PNG_SHA256);
    assert_eq!(run.output.tools_cost_usd, Some(0.04));
    let answers = answers.lock().unwrap().clone();
    let [
        DrawAnswer::Image {
            bytes,
            mime_type,
            text,
        },
    ] = answers.as_slice()
    else {
        panic!("one image answered, got {answers:?}");
    };
    assert_eq!((&bytes[..], mime_type.as_str()), (&PNG[..], "image/png"));
    assert_eq!(text, "The image is image 0 of the task's images.");

    assert_eq!(
        events.records(),
        vec![
            json!({"in_sent_prompt": true, "matched_prefix_bytes": 62, "prompt": BOAT,
            "prompt_bytes": 62, "prompt_cut": false, "prompt_role": "tool_prompt",
            "recognizer": "nika.draw", "references": null, "references_more": null,
            "references_outside": null, "request_sent": true,
            "schema": "nika/harness-image-request-observation@3", "source": "engine_served",
            "status": "completed", "tool_call_id": "nika-draw-1", "verbatim": true})
        ]
    );
    let observed: Vec<Value> = (events.all().iter())
        .filter_map(|event| match event {
            AgentEvent::HarnessImageObserved { image } => Some(image.observation()),
            _ => None,
        })
        .collect();
    let [observation] = observed.as_slice() else {
        panic!("one observation, got {observed:?}");
    };
    assert_eq!(observation["source"], "engine_draw");
    assert_eq!(observation["tool_call_id"], "nika-draw-1");
    assert_eq!(observation["model"], "mock/mock-image-1");
    assert_eq!(observation["received_sha256"], PNG_SHA256);
    assert_eq!(observation["reported_saved_path"], Value::Null);

    let draws = tools.named(TOOL);
    assert_eq!(
        draws,
        vec![
            json!({"provider": "mock", "model": "mock-image-1", "prompt": BOAT, "n": 1,
            "timeout_ms": 600_000, "engine_draw": {}})
        ]
    );
    assert_eq!(
        *tools.served.lock().unwrap(),
        [true],
        "the draw is the engine's own call"
    );
    let requests = backend.requests.lock().unwrap();
    let mount = requests[0]
        .tool_mount
        .as_ref()
        .expect("the session mounts the server");
    assert_eq!(mount.server, "nika");
    // Compared, never printed: a failed equality would show the bearer.
    assert!(
        mount.bearer() == KEY_TEXT,
        "the session carries the attempt's bearer"
    );
    assert!(
        server.stopped.load(Ordering::SeqCst),
        "the server stops with the attempt"
    );
    for event in events.all() {
        assert!(!format!("{event:?}").contains(KEY_TEXT));
    }
}

/// Fixture 040 · with `max: 1` a second call is refused, its record written `failed`, and only
/// the first is drawn.
#[tokio::test]
async fn a_call_past_max_is_refused_and_recorded() {
    let answers = Answers::default();
    let calls = vec![
        call(DrawRequest::new(BOAT, None, None), &answers),
        call(DrawRequest::new("a second boat", None, None), &answers),
    ];
    let server = Server::with(calls);
    let backend = answered_then(&answers, 2, vec![completed("one boat")]);
    let (tools, events) = (Tools::default(), Events::default());
    let run = attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 1, SENT),
        &tools,
        &events,
    )
    .await
    .unwrap();
    assert_eq!(run.received.len(), 1);
    assert_eq!(
        tools.named(TOOL).len(),
        1,
        "the call past max sends nothing"
    );
    let answers = answers.lock().unwrap().clone();
    assert_eq!(
        answers.get(1),
        Some(&DrawAnswer::Refused {
            text: PAST_MAX.to_owned()
        })
    );
    let records = events.records();
    assert_eq!(records.len(), 2);
    assert_eq!(
        (
            records[1]["tool_call_id"].clone(),
            records[1]["status"].clone()
        ),
        (json!("nika-draw-2"), json!("failed"))
    );
    assert_eq!(records[1]["in_sent_prompt"], false);
    assert_eq!(
        (
            records[0]["request_sent"].clone(),
            records[1]["request_sent"].clone()
        ),
        (json!(true), json!(false)),
        "the drawn call's request went out, the one past max did not"
    );
}

/// Fixture 041 · a reference that is no session path refuses the call before any read, with a
/// tool error that names no path, and the turn goes on.
#[tokio::test]
async fn a_reference_that_is_no_session_path_is_refused_with_a_rule_only_text() {
    let answers = Answers::default();
    let elsewhere = ImageReferences::from_judged([ImageReference::Outside]);
    let server = Server::with(vec![call(
        DrawRequest::new(BOAT, None, Some(elsewhere)),
        &answers,
    )]);
    let backend = answered_then(&answers, 1, vec![completed("no boat")]);
    let (tools, events) = (Tools::default(), Events::default());
    let run = attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 4, SENT),
        &tools,
        &events,
    )
    .await
    .unwrap();
    assert!(run.received.is_empty());
    assert!(tools.named(TOOL).is_empty(), "nothing drawn");
    assert!(tools.named("nika:read").is_empty(), "nothing read");
    let answers = answers.lock().unwrap().clone();
    assert_eq!(
        answers,
        vec![DrawAnswer::Refused {
            text: NOT_SESSION_PATH.to_owned()
        }]
    );
    assert!(!format!("{:?}", answers[0]).contains('/'));
    let records = events.records();
    assert_eq!(
        (
            records[0]["references"].clone(),
            records[0]["references_outside"].clone()
        ),
        (json!([]), json!(1))
    );
    assert_eq!(
        (
            records[0]["status"].clone(),
            records[0]["request_sent"].clone()
        ),
        (json!("failed"), json!(false))
    );
}

/// Fixture 044 · a reference outside `permits.fs.read` is a security boundary: the read's own
/// judgment refuses it, the call's record is written with no request sent, nothing is drawn,
/// and the task fails `NIKA-SEC-004`; no rule is fed back to the seat.
#[tokio::test]
async fn a_reference_outside_the_read_grant_fails_the_task() {
    let answers = Answers::default();
    let outside_reads =
        ImageReferences::from_judged([ImageReference::Inside("refs/outside.png".to_owned())]);
    let server = Server::with(vec![call(
        DrawRequest::new(BOAT, None, Some(outside_reads)),
        &answers,
    )]);
    let backend = answered_then(&answers, 1, vec![completed("never")]);
    let (tools, events) = (Tools::default(), Events::default());
    let error = attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 4, SENT),
        &tools,
        &events,
    )
    .await
    .expect_err("the task fails");
    assert_eq!(error.spec_code(), "NIKA-SEC-004");
    assert!(matches!(error, VerbAgentError::SecurityBoundary { .. }));
    assert!(tools.named(TOOL).is_empty(), "nothing drawn");
    assert_eq!(tools.named("nika:read").len(), 1, "the read was judged");
    assert!(answers.lock().unwrap().is_empty(), "no rule is fed back");
    let records = events.records();
    assert_eq!(records[0]["references"], json!(["refs/outside.png"]));
    assert_eq!(
        (
            records[0]["status"].clone(),
            records[0]["request_sent"].clone()
        ),
        (json!("failed"), json!(false))
    );
}

/// A call the cost cap cannot admit is refused before its request: nothing is sent or drawn,
/// its record is written, and the task fails `NIKA-AGENT-008`; the cap is never fed back to the
/// seat as a tool error.
#[tokio::test]
async fn a_call_the_cost_cap_refuses_fails_the_task() {
    let answers = Answers::default();
    let server = Server::with(vec![call(DrawRequest::new(BOAT, None, None), &answers)]);
    // The seat said something before its call: that text is the failure's partial output.
    let said = HarnessEvent::MessageChunk {
        text: "Drawing the boat now.".to_owned(),
    };
    let backend = taped(
        vec![said],
        vec![completed("never")],
        Some((Arc::clone(&answers), 1)),
    );
    let (tools, events) = (Tools::default(), Events::default());
    let mut input = drawing("openai/gpt-image-2", 1, SENT);
    input.cost_remaining_usd = Some(0.000_001);
    let error = attempt(&served_seat(&backend, &server), input, &tools, &events)
        .await
        .expect_err("the task fails");
    assert_eq!(error.spec_code(), "NIKA-AGENT-008");
    let VerbAgentError::DrawCostCapped { partial_output, .. } = &error else {
        panic!("a draw cost cap, got {error:?}");
    };
    assert_eq!(partial_output, "Drawing the boat now.");
    assert!(tools.named(TOOL).is_empty(), "nothing sent");
    assert!(answers.lock().unwrap().is_empty(), "no rule is fed back");
    assert_eq!(
        (
            events.records()[0]["status"].clone(),
            events.records()[0]["request_sent"].clone()
        ),
        (json!("failed"), json!(false))
    );
}

/// The partial output of a cost cap's failure is the last assistant message: the text of the
/// turn that made the call, never the text of a turn before it (a repair turn draws here).
#[tokio::test]
async fn a_cost_cap_keeps_only_the_turn_that_drew_as_its_partial_output() {
    let answers = Answers::default();
    let server = Server::with(vec![call(DrawRequest::new(BOAT, None, None), &answers)]);
    let chunk = |text: &str| HarnessEvent::MessageChunk {
        text: text.to_owned(),
    };
    let first_turn = HarnessEvent::TurnEnded {
        outcome: Box::new(HarnessOutcome::new("not the shape asked")),
        follow_up: nika_kernel::ai::harness::FollowUpReply::new(Box::new(|_| {})),
    };
    let backend = taped(
        vec![
            chunk("The first turn's words."),
            first_turn,
            chunk("The repair turn draws."),
        ],
        vec![completed("never")],
        Some((Arc::clone(&answers), 1)),
    );
    let (tools, events) = (Tools::default(), Events::default());
    let mut input = drawing("openai/gpt-image-2", 1, SENT);
    input.schema = Some(json!({"type": "object", "required": ["title"],
        "properties": {"title": {"type": "string"}}}));
    input.cost_remaining_usd = Some(0.000_001);
    let error = attempt(&served_seat(&backend, &server), input, &tools, &events)
        .await
        .expect_err("the task fails");
    let VerbAgentError::DrawCostCapped { partial_output, .. } = &error else {
        panic!("a draw cost cap, got {error:?}");
    };
    assert_eq!(partial_output, "The repair turn draws.");
}

/// A seat whose application brings an image channel of its own (`codex` · `antigravity`) is
/// refused `NIKA-INFER-006` before any session and before the server opens.
#[tokio::test]
async fn a_seat_with_an_image_channel_of_its_own_is_refused_before_the_first_prompt() {
    for channel in [
        SeatImageChannel::SessionBytes,
        SeatImageChannel::SessionFolder,
    ] {
        let server = Server::with(Vec::new());
        let backend = backend(vec![completed("never")]);
        let as_server: Arc<dyn EngineToolServer> = server.clone();
        let seat = HarnessSeat::new(backend.clone(), "/work/project")
            .serving_draw(as_server, Some(channel));
        let (tools, events) = (Tools::default(), Events::default());
        let error = attempt(&seat, drawing("mock/m", 1, "draw"), &tools, &events)
            .await
            .expect_err("refused");
        assert_eq!(error.spec_code(), "NIKA-INFER-006");
        assert!(matches!(error, VerbAgentError::DrawRoute { .. }));
        assert!(backend.requests.lock().unwrap().is_empty(), "no session");
        assert_eq!(server.opened.load(Ordering::SeqCst), 0, "no server");
    }
}

/// A seat built without a server (one the engine serves no tool of its own) refuses a draw
/// before any session, `NIKA-INFER-006`, with or without an authored access requirement.
#[tokio::test]
async fn a_seat_that_serves_no_tool_refuses_a_draw_before_the_session() {
    for typed in [false, true] {
        let backend = backend(vec![completed("never")]);
        let seat = HarnessSeat::new(backend.clone(), "/work/project");
        let (tools, events) = (Tools::default(), Events::default());
        let mut input = drawing("mock/m", 1, "draw");
        if typed {
            input.requirement = Some(nika_types::access::AccessRequirement::new());
        }
        let error = attempt(&seat, input, &tools, &events)
            .await
            .expect_err("refused");
        assert_eq!(error.spec_code(), "NIKA-INFER-006", "typed: {typed}");
        assert!(matches!(error, VerbAgentError::DrawRoute { .. }));
        assert!(backend.requests.lock().unwrap().is_empty(), "no session");
    }
}

/// Fixture 042 · a seat whose client refuses the server (no `mcpCapabilities.http`) fails the
/// task `NIKA-INFER-001` before its first prompt: the client's refusal is the stream's first
/// beat, nothing is drawn and the server stops with the attempt.
#[tokio::test]
async fn a_seat_that_refuses_the_server_fails_infer_001() {
    for typed in [false, true] {
        let server = Server::with(Vec::new());
        let refused = HarnessError::Refused {
            reason: "the agent does not advertise HTTP MCP servers".to_owned(),
        };
        let as_server: Arc<dyn EngineToolServer> = server.clone();
        let refusing = Arc::new(Refusing(Mutex::new(Some(refused))));
        let seat = HarnessSeat::new(refusing, "/work/project").serving_draw(as_server, None);
        let (tools, events) = (Tools::default(), Events::default());
        let mut input = drawing("mock/m", 1, SENT);
        if typed {
            input.requirement = Some(nika_types::access::AccessRequirement::new());
        }
        let error = attempt(&seat, input, &tools, &events)
            .await
            .expect_err("refused");
        assert_eq!(error.spec_code(), "NIKA-INFER-001");
        assert_eq!(matches!(error, VerbAgentError::Harness { .. }), typed);
        assert!(tools.named(TOOL).is_empty(), "nothing drawn");
        assert!(
            server.stopped.load(Ordering::SeqCst),
            "the server stops with the attempt"
        );
    }
}

/// A backend whose stream's one beat is the client's refusal, as the ACP client sends a
/// refusal of the mount on `initialize`.
struct Refusing(Mutex<Option<HarnessError>>);

/// The refusal as the stream's one beat, then its end.
struct Refusal(Option<HarnessError>);

impl futures_core::Stream for Refusal {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.0.take().map(Err))
    }
}

impl DynAgentBackend for Refusing {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let refused = self.0.lock().unwrap().take();
        Box::pin(async move { Ok(Box::pin(Refusal(refused)) as HarnessEventStream) })
    }
}

/// Spec 02 §Harness images, `draw:` · a reference of a type the edit mode does not take (a GIF)
/// refuses the call before any request, with the rule alone: read, judged, nothing drawn, its
/// record written `failed`, and no call counted against `max:`, so the next one draws.
#[tokio::test]
async fn a_gif_reference_refuses_the_call_before_its_request() {
    let answers = Answers::default();
    let gif = ImageReferences::from_judged([ImageReference::Inside("refs/boat.gif".to_owned())]);
    let calls = vec![
        call(DrawRequest::new(BOAT, None, Some(gif)), &answers),
        call(DrawRequest::new(BOAT, None, None), &answers),
    ];
    let server = Server::with(calls);
    let backend = answered_then(&answers, 2, vec![completed("one boat")]);
    let (tools, events) = (Tools::default(), Events::default());
    let run = attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 1, SENT),
        &tools,
        &events,
    )
    .await
    .unwrap();
    assert_eq!(tools.named("nika:read").len(), 1);
    assert_eq!(tools.named(TOOL).len(), 1, "only the second call is sent");
    assert_eq!(run.received.len(), 1);
    let answers = answers.lock().unwrap().clone();
    assert_eq!(
        answers.first(),
        Some(&DrawAnswer::Refused {
            text: NOT_EDITABLE.to_owned()
        })
    );
    assert!(!NOT_EDITABLE.contains("gif") && !NOT_EDITABLE.contains('/'));
    let records = events.records();
    assert_eq!(records[0]["status"], "failed");
    assert_eq!(records[0]["references"], json!(["refs/boat.gif"]));
    assert_eq!(records[1]["status"], "completed");
}

/// The decisions a reference read's boundary takes, as a seat that witnesses its reads gives
/// them back: one `fs` decision per read, recorded where the read runs.
fn judged_read(witness: Arc<nika_cap::PermitWitness>, call: BuiltinCall<'_>) -> BuiltinCall<'_> {
    Box::pin(async move {
        let read = call.await;
        let decision = if read.is_ok() { "allow" } else { "deny" };
        witness.record("fs", "read reference", decision, "permits.fs.read");
        read
    })
}

/// Fixture 041's order for a judged read · on a seat that witnesses its reads, each reference
/// read's `permit_checked` decision is journaled when the reference is judged: one per read,
/// before the call's `nika.draw` record and its image, with no call id, no path the agent
/// named and no prompt; a refused read's decision is journaled too, before its record.
#[tokio::test]
async fn each_judged_read_is_journaled_before_the_calls_record() {
    let answers = Answers::default();
    let two = ImageReferences::from_judged([
        ImageReference::Inside("refs/a.png".to_owned()),
        ImageReference::Inside("refs/b.png".to_owned()),
    ]);
    let outside =
        ImageReferences::from_judged([ImageReference::Inside("refs/outside.png".to_owned())]);
    let calls = vec![
        call(DrawRequest::new(BOAT, None, Some(two)), &answers),
        call(DrawRequest::new(BOAT, None, Some(outside)), &answers),
    ];
    let server = Server::with(calls);
    let backend = answered_then(&answers, 2, vec![completed("one boat")]);
    let seat = served_seat(&backend, &server).witnessing_reads(Arc::new(judged_read));
    let (tools, events) = (Tools::default(), Events::default());
    let failed = attempt(&seat, drawing("mock/m", 2, SENT), &tools, &events).await;
    assert_eq!(
        failed
            .expect_err("the denied read fails the task")
            .spec_code(),
        "NIKA-SEC-004"
    );
    let order: Vec<String> = (events.all().iter())
        .filter_map(|event| match event {
            AgentEvent::PermissionJudged {
                plane,
                decision,
                tool_call_id,
                gate,
                why,
            } => {
                assert_eq!(
                    (tool_call_id, gate.as_str(), why.as_str()),
                    (&None, "read reference", "permits.fs.read")
                );
                Some(format!("{plane}:{decision}"))
            }
            AgentEvent::HarnessImageRequestObserved { request } => {
                Some(format!("record:{}", request.tool_call_id()))
            }
            AgentEvent::HarnessImageObserved { .. } => Some("image".to_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(
        order,
        [
            "fs:allow",
            "fs:allow",
            "record:nika-draw-1",
            "image",
            "fs:deny",
            "record:nika-draw-2"
        ]
    );
}

/// The client's decision on an ask about the tool is one `permit_checked` decision: plane
/// `tool`, gate `nika:image_generate`, `allow`, the rule, and the call's id, before the call's
/// row, which it joins; it holds neither the bearer nor the call's prompt.
#[tokio::test]
async fn the_engine_ask_writes_one_decision_joined_to_its_row() {
    let server = Server::with(Vec::new());
    let mut row = HarnessToolCall::new("toolu_draw_1");
    row.set_status("completed");
    let backend = backend(vec![
        HarnessEvent::EngineToolAllowed {
            tool_call_id: Some("toolu_draw_1".to_owned()),
            tool: "draw_image".to_owned(),
        },
        HarnessEvent::ToolCallObserved {
            call: Box::new(row),
        },
        completed("done"),
    ]);
    let (tools, events) = (Tools::default(), Events::default());
    attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 1, SENT),
        &tools,
        &events,
    )
    .await
    .unwrap();
    let all = events.all();
    let decisions: Vec<(usize, &AgentEvent)> = (all.iter().enumerate())
        .filter(|(_, event)| matches!(event, AgentEvent::PermissionJudged { .. }))
        .collect();
    let [(decided_at, decision)] = decisions.as_slice() else {
        panic!("one decision, got {decisions:?}");
    };
    let AgentEvent::PermissionJudged {
        plane,
        gate,
        decision: verdict,
        why,
        tool_call_id,
    } = decision
    else {
        panic!("filtered to decisions");
    };
    assert_eq!(
        (
            *plane,
            gate.as_str(),
            *verdict,
            why.as_str(),
            tool_call_id.as_deref()
        ),
        ("tool", TOOL, "allow", SERVES_THE_TOOL, Some("toolu_draw_1"))
    );
    assert_eq!(SERVES_THE_TOOL, "images.draw serves the tool");
    let row_at = (all.iter())
        .position(|event| {
            matches!(event, AgentEvent::HarnessToolCallObserved { call }
                if call.tool_call_id() == "toolu_draw_1")
        })
        .expect("the row");
    assert!(decided_at < &row_at, "the decision comes before the row");
    let rendered = format!("{decision:?}");
    assert!(!rendered.contains(KEY_TEXT) && !rendered.contains("paper boat"));
}

/// What the attempt's draws spent, on its output or on its failure: priced USD and why the rest
/// is unknown.
fn spend_of(
    ran: &Result<HarnessRun, VerbAgentError>,
) -> (Option<f64>, Vec<nika_types::cost::UnpricedReason>) {
    match ran {
        Ok(run) => (run.output.tools_cost_usd, run.output.tools_unpriced.clone()),
        Err(error) => error.spend().map_or((None, Vec::new()), |spend| {
            (spend.tools_cost_usd, spend.tools_unpriced.clone())
        }),
    }
}

/// `max:` counts the calls whose request went out: with `max: 1`, a call the builtin refuses as
/// written before any request is refused with its own rule, its record written, and the next
/// call is still drawn.
#[tokio::test]
async fn a_call_refused_before_its_request_does_not_use_up_max() {
    let answers = Answers::default();
    let calls = vec![
        call(DrawRequest::new(REFUSED_PROMPT, None, None), &answers),
        call(DrawRequest::new(BOAT, None, None), &answers),
    ];
    let server = Server::with(calls);
    let backend = answered_then(&answers, 2, vec![completed("one boat")]);
    let (tools, events) = (Tools::default(), Events::default());
    let run = attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 1, SENT),
        &tools,
        &events,
    )
    .await
    .unwrap();
    assert_eq!(tools.named(TOOL).len(), 2, "both reached the builtin");
    assert_eq!(run.received.len(), 1, "the second is drawn");
    let answers = answers.lock().unwrap().clone();
    assert_eq!(
        answers.first(),
        Some(&DrawAnswer::Refused {
            text: NOT_TAKEN.to_owned()
        })
    );
    assert!(matches!(answers.get(1), Some(DrawAnswer::Image { .. })));
    let statuses: Vec<Value> = (events.records().iter())
        .map(|record| record["status"].clone())
        .collect();
    assert_eq!(statuses, [json!("failed"), json!("completed")]);
    let sent: Vec<Value> = (events.records().iter())
        .map(|record| record["request_sent"].clone())
        .collect();
    assert_eq!(
        sent,
        [json!(false), json!(true)],
        "the refused call sent nothing"
    );
}

/// A call whose provider fails after its request is answered with the rule alone. The run then
/// says why its calls drew nothing, in the engine's words with the builtin's code (so a save's
/// `NIKA-AGENT-007` names the cause), and never in the provider's own words.
#[tokio::test]
async fn a_call_its_provider_fails_is_named_by_its_rule_and_code_only() {
    let answers = Answers::default();
    let calls = vec![
        call(DrawRequest::new(FAILED_PROMPT, None, None), &answers),
        call(DrawRequest::new(FAILED_PROMPT, None, None), &answers),
    ];
    let server = Server::with(calls);
    let backend = answered_then(&answers, 2, vec![completed("no boat")]);
    let (tools, events) = (Tools::default(), Events::default());
    let run = attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 2, SENT),
        &tools,
        &events,
    )
    .await
    .unwrap();
    assert!(run.received.is_empty(), "nothing was drawn");
    let answers = answers.lock().unwrap().clone();
    let refused = DrawAnswer::Refused {
        text: PROVIDER_FAILED.to_owned(),
    };
    assert_eq!(answers, [refused.clone(), refused]);
    assert_eq!(
        run.draws.as_deref(),
        Some(
            "the engine's image tool drew nothing for 2 call(s): the image model's provider \
             failed; nothing was drawn (NIKA-BUILTIN-IMAGE_GENERATE-003)"
        )
    );
    let said = format!("{:?}{answers:?}{:?}", run.draws, events.all());
    assert!(!said.contains("sk-proj") && !said.contains("401"), "{said}");
}

/// The draw words name each rule once, in the order met, with how many calls it answered, and
/// keep a builtin's code only when it is an engine code.
#[test]
fn the_draw_words_name_each_rule_once_and_only_engine_codes() {
    assert_eq!(super::undrawn_words(&[]), None);
    let failed = || Some("NIKA-BUILTIN-IMAGE_GENERATE-003".to_owned());
    let words = super::undrawn_words(&[
        (PROVIDER_FAILED, failed()),
        (PAST_MAX, None),
        (PROVIDER_FAILED, failed()),
    ]);
    let expected = format!(
        "the engine's image tool drew nothing for 2 call(s): {PROVIDER_FAILED} \
         (NIKA-BUILTIN-IMAGE_GENERATE-003) · 1 call(s): {PAST_MAX}"
    );
    assert_eq!(words.as_deref(), Some(expected.as_str()));
    assert!(super::is_engine_code("NIKA-BUILTIN-IMAGE_GENERATE-003"));
    for text in [
        "openai HTTP 401",
        "nika-builtin-x",
        "NIKA-X 401",
        "NIKA-sk-proj",
    ] {
        assert!(!super::is_engine_code(text), "{text}");
    }
}

/// Every call drawn leaves the run's draw words empty.
#[tokio::test]
async fn a_run_whose_calls_all_drew_has_no_draw_words() {
    let answers = Answers::default();
    let server = Server::with(vec![call(DrawRequest::new(BOAT, None, None), &answers)]);
    let backend = answered_then(&answers, 1, vec![completed("one boat")]);
    let (tools, events) = (Tools::default(), Events::default());
    let run = attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 1, SENT),
        &tools,
        &events,
    )
    .await
    .unwrap();
    assert_eq!(run.received.len(), 1);
    assert_eq!(run.draws, None);
}

/// Once the task's stop is asked, a call is refused with the rule alone, its record written,
/// and nothing reaches the builtin.
#[tokio::test]
async fn a_call_after_the_stop_is_refused_and_recorded() {
    let answers = Answers::default();
    let server = Server::with(vec![call(DrawRequest::new(BOAT, None, None), &answers)]);
    let backend = answered_then(&answers, 1, vec![completed("stopped")]);
    let stop = HarnessStop::new();
    *backend.stop_on_start.lock().unwrap() = Some(stop.clone());
    let (tools, events) = (Tools::default(), Events::default());
    let mut input = drawing("mock/m", 1, SENT);
    input.seat_stop = Some(stop);
    let _ = attempt(&served_seat(&backend, &server), input, &tools, &events).await;
    assert!(tools.named(TOOL).is_empty(), "nothing sent");
    assert_eq!(
        answers.lock().unwrap().clone(),
        vec![DrawAnswer::Refused {
            text: AFTER_THE_STOP.to_owned()
        }]
    );
    let records = events.records();
    assert_eq!(
        (
            records[0]["tool_call_id"].clone(),
            records[0]["status"].clone()
        ),
        (json!("nika-draw-1"), json!("failed"))
    );
    assert_eq!(records[0]["request_sent"], false, "nothing was sent");
}

/// A call in flight when the task's stop is asked is cut at once, never waited for: refused
/// with the rule alone, its record written, and, its paid model's bill unknown, the attempt's
/// spend names why it is unknown, priced at nothing.
#[tokio::test]
async fn a_call_in_flight_when_the_stop_is_asked_is_cut_and_its_spend_kept() {
    let answers = Answers::default();
    let server = Server::with(vec![call(DrawRequest::new(BOAT, None, None), &answers)]);
    let backend = answered_then(&answers, 1, vec![completed("stopped")]);
    let stop = HarnessStop::new();
    let tools = Tools::default();
    *tools.stop_on_draw.lock().unwrap() = Some(stop.clone());
    let events = Events::default();
    let mut input = drawing("openai/gpt-image-2", 1, SENT);
    input.seat_stop = Some(stop);
    let seat = served_seat(&backend, &server);
    let ran = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        attempt(&seat, input, &tools, &events),
    )
    .await
    .expect("the cut call is not waited for");
    assert_eq!(tools.named(TOOL).len(), 1, "the call went out");
    assert_eq!(
        answers.lock().unwrap().clone(),
        vec![DrawAnswer::Refused {
            text: STOPPED.to_owned()
        }]
    );
    assert_eq!(events.records()[0]["status"], "failed");
    assert_eq!(
        events.records()[0]["request_sent"],
        true,
        "the cut call's request went out"
    );
    let (usd, unpriced) = spend_of(&ran);
    assert_eq!(usd, None);
    let [reason] = unpriced.as_slice() else {
        panic!("one reason the cut call's bill is unknown, got {unpriced:?}");
    };
    assert!(matches!(
        reason,
        nika_types::cost::UnpricedReason::ProviderDidNotReportUsage
            | nika_types::cost::UnpricedReason::MissingCatalogPrice
    ));
}

/// The client's refusal of an ask about the tool after the stop is one `permit_checked`
/// decision: plane `tool`, gate `nika:image_generate`, `deny`, the rule, and the call's id,
/// before the call's row; no bearer, no prompt.
#[tokio::test]
async fn an_engine_ask_after_the_stop_writes_a_deny_decision_before_its_row() {
    let server = Server::with(Vec::new());
    let mut row = HarnessToolCall::new("toolu_draw_9");
    row.set_status("failed");
    let backend = backend(vec![
        HarnessEvent::EngineToolRefused {
            tool_call_id: Some("toolu_draw_9".to_owned()),
            tool: "draw_image".to_owned(),
        },
        HarnessEvent::ToolCallObserved {
            call: Box::new(row),
        },
        completed("stopped"),
    ]);
    let (tools, events) = (Tools::default(), Events::default());
    let _ = attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 1, SENT),
        &tools,
        &events,
    )
    .await;
    let all = events.all();
    let judged: Vec<(usize, String)> = (all.iter().enumerate())
        .filter_map(|(at, event)| match event {
            AgentEvent::PermissionJudged {
                plane,
                gate,
                decision,
                why,
                tool_call_id,
            } => {
                assert_eq!(
                    (*plane, gate.as_str(), why.as_str(), tool_call_id.as_deref()),
                    ("tool", TOOL, REFUSED_AFTER_THE_STOP, Some("toolu_draw_9"))
                );
                Some((at, (*decision).to_owned()))
            }
            _ => None,
        })
        .collect();
    let [(decided_at, decision)] = judged.as_slice() else {
        panic!("one decision, got {judged:?}");
    };
    assert_eq!(decision, "deny");
    let row_at = (all.iter())
        .position(|event| matches!(event, AgentEvent::HarnessToolCallObserved { .. }))
        .expect("the row");
    assert!(decided_at < &row_at);
    assert!(!REFUSED_AFTER_THE_STOP.contains('/') && !REFUSED_AFTER_THE_STOP.contains(KEY_TEXT));
}

/// Fixture 043's order with the ask's decision and the call both ready: the session's beat is
/// read first, so the decision comes before the call's record, then its image, then the row.
#[tokio::test]
async fn the_sessions_ready_beats_are_read_before_a_waiting_call() {
    let answers = Answers::default();
    let server = Server::with(vec![call(DrawRequest::new(BOAT, None, None), &answers)]);
    let mut row = HarnessToolCall::new("toolu_draw_1");
    row.set_status("completed");
    let allowed = HarnessEvent::EngineToolAllowed {
        tool_call_id: Some("toolu_draw_1".to_owned()),
        tool: "draw_image".to_owned(),
    };
    let row = HarnessEvent::ToolCallObserved {
        call: Box::new(row),
    };
    let gate = Some((Arc::clone(&answers), 1));
    let backend = taped(vec![allowed], vec![row, completed("done")], gate);
    let (tools, events) = (Tools::default(), Events::default());
    attempt(
        &served_seat(&backend, &server),
        drawing("mock/m", 1, SENT),
        &tools,
        &events,
    )
    .await
    .unwrap();
    let order: Vec<&str> = (events.all().iter())
        .filter_map(|event| match event {
            AgentEvent::PermissionJudged { .. } => Some("decision"),
            AgentEvent::HarnessImageRequestObserved { .. } => Some("record"),
            AgentEvent::HarnessImageObserved { .. } => Some("observation"),
            AgentEvent::HarnessToolCallObserved { .. } => Some("row"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["decision", "record", "observation", "row"]);
}
