// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An `agent:` task on a seat, end to end on the REAL ACP client: the task record and its
//! terminal frame say how the turn ended, where its counts came from, the context and the
//! adapter's own cost estimate (never `cost_usd`), and keep the whole text, masked, when the
//! value is the turn's last message. A seat that reported no counts leaves `tokens` unknown;
//! a turn that did not end fails with its reason and the text received.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use nika_kernel::ai::harness::{DynAgentBackend, HarnessError, HarnessEventStream, HarnessRequest};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::*;

/// A key the scripted seat repeats in its narration: no frame may carry it.
const SECRET: &str = "sk-live-7c3a9e1f5b2d";

/// A secret shorter than the bound under which only the payload fields are scrubbed.
const SHORT: &str = "zq7Kx9";

/// A secret that holds a line break, like a key in a PEM block: no frame may carry either half.
const LINE_CANARY: &str = "pem-line-one\npem-line-two";

/// A canary of four words, which a hook's message may break at one of its blanks.
const PHRASE_CANARY: &str = "correct horse battery staple";

/// A canary with a quote and a backslash, which JSON text holds escaped.
const ESCAPE_CANARY: &str = "pa\"ss\\wo-rd91";

/// A canary whose characters take several bytes.
const WIDE_CANARY: &str = "clé-secrète-ü9";

/// `text` with both secrets masked.
fn masked(text: &str) -> String {
    text.replace(SECRET, secret::REDACTED)
        .replace(SHORT, secret::REDACTED)
}

const SESSION: &str = "s-1";

/// One prompt's answer: the updates the seat sends, then the prompt's result.
type Answer = (Vec<Value>, Value);

/// A seat that answers its one prompt with the scripted frames.
struct Seat(Arc<Mutex<Option<Answer>>>);

type Reader = BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>;
type Writer = tokio::io::WriteHalf<tokio::io::DuplexStream>;

async fn send(w: &mut Writer, message: &Value) {
    let mut bytes = serde_json::to_vec(message).expect("JSON");
    bytes.push(b'\n');
    let _ = w.write_all(&bytes).await;
    let _ = w.flush().await;
}

async fn peer(mut r: Reader, mut w: Writer, answer: Arc<Mutex<Option<Answer>>>) {
    let config = json!([{"id":"model","name":"Model","category":"model","type":"select",
        "currentValue":"echo","options":[{"value":"echo","name":"Echo"}]}]);
    let mut line = String::new();
    loop {
        line.clear();
        if !matches!(r.read_line(&mut line).await, Ok(n) if n > 0) {
            return;
        }
        let request: Value = serde_json::from_str(&line).expect("JSON request");
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => json!({"protocolVersion":1,"agentInfo":{"name":"scripted-seat"}}),
            "session/new" => json!({"sessionId": SESSION, "configOptions": config}),
            "session/set_config_option" => json!({"configOptions": config}),
            "session/prompt" => {
                let (frames, result) = answer.lock().expect("answer").take().expect("one prompt");
                for update in frames {
                    let mut frame = json!({"jsonrpc":"2.0","method":"session/update",
                        "params":{"sessionId": SESSION}});
                    frame["params"]["update"] = update;
                    send(&mut w, &frame).await;
                }
                result
            }
            _ => json!({}),
        };
        send(
            &mut w,
            &json!({"jsonrpc":"2.0","id":request["id"],"result":result}),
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
        tokio::spawn(peer(
            BufReader::new(peer_read),
            peer_write,
            Arc::clone(&self.0),
        ));
        Box::pin(async move { Ok(nika_harness::drive(client_read, client_write, request)) })
    }
}

/// The run's secrets resolve to [`SECRET`], [`SHORT`], [`LINE_CANARY`], [`PHRASE_CANARY`],
/// [`ESCAPE_CANARY`] and [`WIDE_CANARY`].
struct Resolver;

impl WorkflowSecretResolver for Resolver {
    fn resolve(
        &self,
        name: &str,
        _reference: &nika_schema::types::SecretRef,
    ) -> Result<String, SecretResolveError> {
        match name {
            "tok" => Ok(SECRET.to_owned()),
            "otp" => Ok(SHORT.to_owned()),
            "pem" => Ok(LINE_CANARY.to_owned()),
            "phrase" => Ok(PHRASE_CANARY.to_owned()),
            "esc" => Ok(ESCAPE_CANARY.to_owned()),
            "wide" => Ok(WIDE_CANARY.to_owned()),
            _ => Err(SecretResolveError {
                name: name.to_owned(),
                reason: "absent".to_owned(),
            }),
        }
    }
}

/// One run of an `agent:` task (with `extra` keys) on a seat that answers `answer`: the
/// outcome and the frames.
async fn run_seat(extra: &str, answer: Answer) -> (RunOutcome, Vec<Event>) {
    let tools = MockToolExecutor::new();
    run_seat_under("{}", extra, (tools, RuntimeConfig::default()), answer).await
}

/// [`run_seat`] under the flow-style `permits` block, the tools answering as `tools` does and
/// the runtime configured as `config` is.
async fn run_seat_under(
    permits: &str,
    extra: &str,
    (tools, config): (MockToolExecutor, RuntimeConfig),
    answer: Answer,
) -> (RunOutcome, Vec<Event>) {
    let yaml = format!(
        "nika: seat-turn-outcome\nmodel: mock/echo\npermits: {permits}\nsecrets:\n  tok: {{ \
         source: env, key: NIKA_TOK }}\n  otp: {{ source: env, key: NIKA_OTP }}\n  pem: {{ \
         source: env, key: NIKA_PEM }}\n  phrase: {{ source: env, key: NIKA_PHRASE }}\n  esc: \
         {{ source: env, key: NIKA_ESC }}\n  wide: {{ source: env, key: NIKA_WIDE }}\ntasks:\n  \
         ask:\n    agent:\n      prompt: \"research the anchoring bias\"\n{extra}"
    );
    let wf = nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let invoke = Arc::new(InvokeVerb::new(Arc::new(tools)));
    let api = Arc::new(MockProvider::new("mock"));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::clone(&api),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        config,
    )
    .with_secret_resolver(Arc::new(Resolver))
    .with_harness_backend(
        Arc::new(Seat(Arc::new(Mutex::new(Some(answer))))),
        "scripted-seat".into(),
    )
    .expect("seated");
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    assert!(
        api.captured_requests().is_empty(),
        "the seat answers, never the API"
    );
    (outcome, sink.into_events())
}

fn text(text: &str) -> Value {
    json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}})
}

fn terminal(events: &[Event], kind: EventKind) -> &Event {
    (events.iter().rev())
        .find(|e| e.kind == kind && e.str_field("task") == Some("ask"))
        .expect("the task's terminal frame")
}

fn no_frame_carries_the_secret(events: &[Event]) {
    for event in events {
        let line = serde_json::to_string(event).expect("event");
        assert!(!line.contains(SECRET), "{:?} carries the key", event.kind);
        assert!(
            !line.contains(SHORT),
            "{:?} carries the short secret",
            event.kind
        );
    }
}

const SCHEMA: &str = "      schema: { type: object, required: [title, tags], properties: { title: \
                      { type: string }, tags: { type: array } } }\n";

/// claude-agent-acp 0.81.1's frames: narration that repeats a key, a tool call, the JSON
/// answer, then its end-of-turn update and the recorded prompt-result counts. The value is the
/// answer; the frame keeps the whole text with the key masked, the exact counts with their
/// source, the context, and the cost as the adapter's estimate beside no `cost_usd`.
#[tokio::test]
async fn a_seat_turn_records_its_text_counts_context_and_estimate() {
    let narration = format!("I read the notes (token {SECRET}, code {SHORT}) first. ");
    let answer = r#"{"title": "Anchoring", "tags": []}"#;
    let frames = vec![
        text(&narration),
        json!({"sessionUpdate":"tool_call","toolCallId":"t1","title":"Read notes.md",
            "kind":"read","status":"pending"}),
        text(answer),
        json!({"sessionUpdate":"usage_update","used":3,"size":200_000,
            "cost":{"amount":0.0123,"currency":"USD"},
            "_meta":{"_claude/origin":"user","_claude/model":"claude-opus-4-5-20251101"}}),
    ];
    let result = json!({"stopReason":"end_turn",
        "usage":{"inputTokens":3,"outputTokens":0,"cachedReadTokens":0,
                 "cachedWriteTokens":0,"totalTokens":3}});
    let (outcome, events) = run_seat(
        &format!("{SCHEMA}      max_tokens_total: 100\n"),
        (frames, result),
    )
    .await;
    assert!(outcome.ok, "{events:?}");
    assert_eq!(
        outcome.records["ask"].output,
        json!({"title": "Anchoring", "tags": []})
    );
    let done = terminal(&events, EventKind::TaskCompleted);
    // `tokens` is the completion count, the `tokens_out` beside it (#2502).
    assert_eq!(
        (done.int_field("tokens"), done.int_field("tokens_out")),
        (Some(0), Some(0))
    );
    assert_eq!(done.int_field("tokens_in"), Some(3));
    assert_eq!(
        done.str_field("usage_source"),
        Some("adapter_prompt_result")
    );
    assert_eq!(done.str_field("seat_stop_reason"), Some("end_turn"));
    assert_eq!(
        done.str_field("token_ceiling"),
        None,
        "judged on real counts"
    );
    assert_eq!(done.int_field("context_used"), Some(3));
    assert_eq!(done.int_field("context_size"), Some(200_000));
    let estimate: Value =
        serde_json::from_str(done.str_field("cost_estimate").expect("an estimate")).expect("JSON");
    assert_eq!(
        estimate,
        json!({"amount": 0.0123, "currency": "USD", "source": "adapter_usage_update",
            "scope": "session", "billed": false})
    );
    assert_eq!(done.field("cost_usd"), None, "an estimate is never spend");
    assert_eq!(
        done.str_field("model_reported"),
        Some("claude-opus-4-5-20251101")
    );
    assert_eq!(
        done.str_field("model_reported_source"),
        Some("adapter_usage_update")
    );
    assert_eq!(
        done.str_field("seat_transcript"),
        Some(format!("{}\n{answer}", masked(&narration)).as_str())
    );
    assert_eq!(
        (done.field("seat_notices"), done.field("seat_notice_count")),
        (None, None),
        "no notice arrived"
    );
    no_frame_carries_the_secret(&events);
}

/// #2502 · `tokens` on a seat's frame is the completion count, as on an `infer:` frame. The
/// measured Codex turn of the issue (129 fresh prompt tokens, 33,928 read from the cache, 5
/// produced) reads `tokens: 5`, the `tokens_out` beside it, never the 134 of its fresh prompt
/// plus output; the other meters keep their values.
#[tokio::test]
async fn a_seat_turn_counts_its_completion_as_its_tokens() {
    let result = json!({"stopReason":"end_turn",
        "usage":{"inputTokens":129,"outputTokens":5,"cachedReadTokens":33_928,
                 "cachedWriteTokens":0,"totalTokens":34_062}});
    let (outcome, events) = run_seat("", (vec![text("7")], result)).await;
    assert!(outcome.ok, "{events:?}");
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(
        (done.int_field("tokens"), done.int_field("tokens_out")),
        (Some(5), Some(5))
    );
    assert_eq!(done.int_field("tokens_in"), Some(34_057));
    assert_eq!(done.int_field("tokens_cache_read"), Some(33_928));
    assert_eq!(done.int_field("tokens_cache_write"), Some(0));
    assert_eq!(
        done.str_field("usage_source"),
        Some("adapter_prompt_result")
    );
}

/// codex-acp's turn without counts (`usage: null`): `tokens` is unknown, not 0, the frame
/// says the counts were not reported, and a declared ceiling reads unjudged.
#[tokio::test]
async fn a_seat_turn_without_counts_leaves_the_tokens_unknown() {
    let frames = vec![
        text("done"),
        json!({"sessionUpdate":"usage_update","used":53_000,"size":258_400}),
    ];
    let result = json!({"stopReason":"end_turn","usage":null,
        "_meta":{"quota":{"token_count":null,"model_usage":[]}}});
    let (outcome, events) = run_seat("      max_tokens_total: 15\n", (frames, result)).await;
    assert!(outcome.ok, "{events:?}");
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(done.field("tokens"), None, "unknown, never 0");
    assert_eq!(done.str_field("usage_source"), Some("unreported"));
    assert_eq!(done.str_field("token_ceiling"), Some("unjudged"));
    assert_eq!(done.field("tokens_in"), None);
    assert_eq!(done.field("cost_estimate"), None);
    assert_eq!(done.int_field("context_used"), Some(53_000));
}

/// A refused turn fails `NIKA-INFER-001` naming its reason, the text received kept in the
/// record with the key masked.
#[tokio::test]
async fn a_refused_seat_turn_fails_with_its_reason_and_the_masked_text() {
    let said = format!("I looked at {SECRET} and {SHORT}, and I can't help with that.");
    let (outcome, events) =
        run_seat("", (vec![text(&said)], json!({"stopReason":"refusal"}))).await;
    assert!(!outcome.ok);
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(
        (error.code.as_str(), error.transient),
        ("NIKA-INFER-001", false)
    );
    assert!(
        error.message.contains("stop reason `refusal`"),
        "{}",
        error.message
    );
    assert_eq!(
        error.details.as_ref().map(|d| Value::Object(d.clone())),
        Some(json!({"partial_output": masked(&said),
            "stop_reason": "refusal"}))
    );
    let failed = terminal(&events, EventKind::TaskFailed);
    assert_eq!(
        (
            failed.field("seat_notices"),
            failed.field("seat_notice_count")
        ),
        (None, None),
        "no notice arrived"
    );
    no_frame_carries_the_secret(&events);
}

/// A `notice` update of `severity`, `title` and `description`.
fn notice(severity: &str, title: &str, description: &str) -> Value {
    json!({"sessionUpdate":"notice","severity":severity,"title":title,"description":description})
}

/// No frame of the run holds a word of the phrase or a line of the two-line canary.
fn no_frame_carries_a_part_of_the_canaries(events: &[Event]) {
    for event in events {
        let line = serde_json::to_string(event).expect("event");
        let parts = (PHRASE_CANARY.split(' ')).chain(LINE_CANARY.split('\n'));
        for part in parts {
            assert!(!line.contains(part), "a frame carries a part of a canary");
        }
    }
}

/// No record of the run holds either secret.
fn no_record_carries_the_secret(outcome: &RunOutcome) {
    let records = format!("{:?}", outcome.records);
    assert!(!records.contains(SECRET), "a record carries the key");
    assert!(
        !records.contains(SHORT),
        "a record carries the short secret"
    );
}

/// The notices a terminal frame lists, read back.
fn listed(frame: &Event) -> Value {
    serde_json::from_str(frame.str_field("seat_notices").expect("seat_notices")).expect("JSON")
}

/// A warning between two chunks of one message: the value is the two chunks joined with
/// nothing between them, the turn is still one message (no `seat_transcript`), and only the
/// task's terminal frame records the notice, with its count.
#[tokio::test]
async fn a_notice_between_two_chunks_is_never_part_of_the_value() {
    let frames = vec![
        text("Here is "),
        notice("warning", "Model fallback", "Opus is busy; using Sonnet."),
        text("the answer."),
    ];
    let (outcome, events) = run_seat("", (frames, json!({"stopReason":"end_turn"}))).await;
    assert!(outcome.ok, "{events:?}");
    assert_eq!(outcome.records["ask"].output, json!("Here is the answer."));
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(done.int_field("seat_notice_count"), Some(1));
    assert_eq!(
        listed(done),
        json!([{"attempt": 1, "severity": "warning", "title": "Model fallback",
            "description": "Opus is busy; using Sonnet."}])
    );
    assert_eq!(done.field("seat_transcript"), None, "one message");
    let holding = (events.iter())
        .filter(|event| (serde_json::to_string(event).expect("event")).contains("Model fallback"))
        .count();
    assert_eq!(holding, 1, "the terminal frame alone holds the title");
}

/// Under a `schema:`, the live-measured notice before the narration, then the JSON answer split
/// around a second notice that names both secrets: the task passes on the JSON alone, the kept
/// text holds the narration and the answer and no notice, the frame lists both notices with
/// both secrets masked, and no frame and no record holds a secret.
#[tokio::test]
async fn a_schema_task_passes_on_its_answer_with_notices_around_it() {
    let narration = "I read the notes first. ";
    let frames = vec![
        notice(
            "warning",
            "Auto mode unavailable",
            "The selected model does not support Auto mode; using Accept edits instead.",
        ),
        text(narration),
        json!({"sessionUpdate":"tool_call","toolCallId":"t1","title":"Read notes.md",
            "kind":"read","status":"pending"}),
        text("{\"title\": \"Anchoring\", "),
        notice(
            "warning",
            &format!("Hook saw {SECRET}"),
            &format!("the code {SHORT} was printed"),
        ),
        text("\"tags\": []}"),
    ];
    let (outcome, events) = run_seat(SCHEMA, (frames, json!({"stopReason":"end_turn"}))).await;
    assert!(outcome.ok, "the task passes");
    no_frame_carries_the_secret(&events);
    no_record_carries_the_secret(&outcome);
    assert_eq!(
        outcome.records["ask"].output,
        json!({"title": "Anchoring", "tags": []})
    );
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(done.int_field("seat_notice_count"), Some(2));
    assert_eq!(
        listed(done),
        json!([
            {"attempt": 1, "severity": "warning", "title": "Auto mode unavailable", "description":
                "The selected model does not support Auto mode; using Accept edits instead."},
            {"attempt": 1, "severity": "warning", "title": "Hook saw ***",
                "description": "the code *** was printed"}
        ])
    );
    assert_eq!(
        done.str_field("seat_transcript"),
        Some(format!("{narration}\n{{\"title\": \"Anchoring\", \"tags\": []}}").as_str())
    );
}

/// A tool call of the scripted seat: it starts a new message.
fn tool_call() -> Value {
    json!({"sessionUpdate":"tool_call","toolCallId":"t1","title":"Read notes.md",
        "kind":"read","status":"pending"})
}

/// A task without `schema:` whose seat narrates with the run's secrets, calls a tool, then
/// answers: the value is the answer alone, so no record holds the narration's secrets, and the
/// frame keeps the whole text, the answer on a line of its own, with the secrets masked.
#[tokio::test]
async fn a_seat_task_without_a_schema_takes_its_last_message() {
    let narration = format!("I read the notes (token {SECRET}, code {SHORT}) first.");
    let answer = "Anchoring is the pull of the first number you hear.";
    let frames = vec![text(&narration), tool_call(), text(answer)];
    let (outcome, events) = run_seat("", (frames, json!({"stopReason":"end_turn"}))).await;
    assert!(outcome.ok, "{events:?}");
    assert_eq!(outcome.records["ask"].output, json!(answer));
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(
        done.str_field("seat_transcript"),
        Some(format!("{}\n{answer}", masked(&narration)).as_str())
    );
    no_frame_carries_the_secret(&events);
    no_record_carries_the_secret(&outcome);
}

/// A turn that stopped fails the task with its two messages at `partial_output`, each on its
/// own line, the run's secrets masked.
#[tokio::test]
async fn a_stopped_seat_turn_keeps_its_messages_on_their_own_lines() {
    let first = format!("I looked at {SECRET} and {SHORT}.");
    let second = "I can't help with that.";
    for stop in ["refusal", "cancelled"] {
        let frames = vec![text(&first), tool_call(), text(second)];
        let (outcome, events) = run_seat("", (frames, json!({"stopReason":stop}))).await;
        assert!(!outcome.ok, "{stop}");
        let error = outcome.records["ask"].error.clone().expect("a failure");
        assert_eq!(error.code, "NIKA-INFER-001", "{stop}");
        assert_eq!(
            error.details.as_ref().map(|d| Value::Object(d.clone())),
            Some(
                json!({"partial_output": format!("{}\n{second}", masked(&first)),
                "stop_reason": stop})
            ),
            "{stop}"
        );
        no_frame_carries_the_secret(&events);
        no_record_carries_the_secret(&outcome);
    }
}

/// The two canaries said across two messages, each with its head in the first message and its
/// tail in the second, a tool call between them: the two-line one at its own line break, the
/// phrase at one of its blanks.
fn said_across_two_messages() -> [(Vec<Value>, &'static str); 2] {
    let (head, tail) = LINE_CANARY.split_once('\n').expect("two lines");
    let (start, end) = PHRASE_CANARY.split_at(14);
    assert_eq!((start, end), ("correct horse ", "battery staple"));
    [
        (
            vec![
                text(&format!("Key: {head}")),
                tool_call(),
                text(&format!("{tail} loaded.")),
            ],
            "Key: *** loaded.",
        ),
        (
            vec![
                text(&format!("Login failed for {start}")),
                tool_call(),
                text(&format!("{end} was the phrase.")),
            ],
            "Login failed for *** was the phrase.",
        ),
    ]
}

/// A secret said across two messages, the line break Nika places between them inside it: the
/// whole text the frame keeps masks it from its first byte to its last.
#[tokio::test]
async fn a_secret_said_across_two_messages_is_masked_in_the_whole_text() {
    for (n, (frames, kept)) in said_across_two_messages().into_iter().enumerate() {
        let (outcome, events) = run_seat("", (frames, json!({"stopReason":"end_turn"}))).await;
        assert!(outcome.ok, "case {n}: the task completes");
        let done = terminal(&events, EventKind::TaskCompleted);
        assert_eq!(done.str_field("seat_transcript"), Some(kept), "case {n}");
    }
}

/// A task without `schema:` takes the turn's last message as its value, where the tail of a
/// secret begun in an earlier message stands alone. The value a later task reads is that message
/// exactly as the seat sent it; no frame of the run holds the tail, no frame carries a value a
/// resume could serve, and the outputs the run returns hold it masked.
#[tokio::test]
async fn the_tail_of_a_secret_begun_in_an_earlier_message_is_masked_in_every_record_of_the_value() {
    let values = [
        ("pem-line-two loaded.", "*** loaded."),
        ("battery staple was the phrase.", "*** was the phrase."),
    ];
    for (n, ((frames, _), (value, kept))) in said_across_two_messages()
        .into_iter()
        .zip(values)
        .enumerate()
    {
        let extra = "outputs:\n  answer: ${{ tasks.ask.output }}\n";
        let (outcome, events) = run_seat(extra, (frames, json!({"stopReason":"end_turn"}))).await;
        assert!(outcome.ok, "case {n}: the task completes");
        assert_eq!(outcome.records["ask"].output, json!(value), "case {n}");
        assert_eq!(outcome.outputs["answer"], json!(kept), "case {n}");
        let done = terminal(&events, EventKind::TaskCompleted);
        let settled: Value =
            serde_json::from_str(done.str_field("outcome").expect("an outcome")).expect("JSON");
        assert_eq!(settled["payload"]["value"], json!(kept), "case {n}");
        assert_eq!(done.str_field("output"), None, "case {n}: nothing to serve");
        let tail = value.split(' ').next().expect("a word");
        for event in &events {
            let line = serde_json::to_string(event).expect("event");
            assert!(!line.contains(tail), "case {n}: {line}");
        }
    }
}

/// An `error` notice, then `end_turn`: the notice is no verdict, and the task completes.
#[tokio::test]
async fn an_error_notice_does_not_fail_the_task() {
    let frames = vec![
        notice("error", "PreToolUse hook failed", "exit status 2"),
        text("done"),
    ];
    let (outcome, events) = run_seat("", (frames, json!({"stopReason":"end_turn"}))).await;
    assert!(outcome.ok, "{events:?}");
    assert!(outcome.records["ask"].error.is_none(), "no failure");
    assert_eq!(outcome.records["ask"].output, json!("done"));
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(done.int_field("seat_notice_count"), Some(1));
    assert_eq!(
        listed(done),
        json!([{"attempt": 1, "severity": "error", "title": "PreToolUse hook failed",
            "description": "exit status 2"}])
    );
    assert_eq!(done.str_field("seat_stop_reason"), Some("end_turn"));
}

/// A refused turn fails the task, and its failure frame records the notices the seat
/// surfaced, masked: where an `error` notice matters most.
#[tokio::test]
async fn a_failed_seat_task_records_the_notices_its_seat_surfaced() {
    let frames = vec![
        notice(
            "error",
            "PreToolUse hook failed",
            &format!("the hook printed {SECRET} and exited 2"),
        ),
        text("I can't help with that."),
    ];
    let (outcome, events) = run_seat("", (frames, json!({"stopReason":"refusal"}))).await;
    assert!(!outcome.ok, "the refusal fails the task");
    no_frame_carries_the_secret(&events);
    let failed = terminal(&events, EventKind::TaskFailed);
    assert_eq!(failed.int_field("seat_notice_count"), Some(1));
    assert_eq!(
        listed(failed),
        json!([{"attempt": 1, "severity": "error", "title": "PreToolUse hook failed",
            "description": "the hook printed *** and exited 2"}])
    );
}

/// Seventeen notices in one turn: the frame counts every one and lists the sixteen surfaced,
/// in arrival order.
#[tokio::test]
async fn past_sixteen_notices_the_frame_counts_every_one_and_lists_sixteen() {
    let frames = (1..=17)
        .map(|n| notice("info", &format!("Notice {n}"), "compacted"))
        .chain([text("done")])
        .collect();
    let (outcome, events) = run_seat("", (frames, json!({"stopReason":"end_turn"}))).await;
    assert!(outcome.ok, "the task completes");
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(done.int_field("seat_notice_count"), Some(17));
    let titles: Vec<Value> = (1..=16).map(|n| json!(format!("Notice {n}"))).collect();
    let listed = listed(done);
    let listed: Vec<Value> = (listed.as_array().expect("an array").iter())
        .map(|row| row["title"].clone())
        .collect();
    assert_eq!(listed, titles);
}

/// A notice whose words hold a secret with a line break: the title and the description are
/// folded onto one line, the secret is masked whole in the folded words, and no frame carries a
/// line of it.
#[tokio::test]
async fn a_secret_with_a_line_break_is_masked_whole_in_the_folded_notice() {
    let frames = vec![
        notice(
            "warning",
            "Key\nloaded",
            &format!("read {LINE_CANARY}\nthen stopped"),
        ),
        text("done"),
    ];
    let (outcome, events) = run_seat("", (frames, json!({"stopReason":"end_turn"}))).await;
    assert!(outcome.ok, "the task completes");
    for event in &events {
        let line = serde_json::to_string(event).expect("event");
        for half in LINE_CANARY.split('\n') {
            assert!(!line.contains(half), "a frame carries half of the canary");
        }
    }
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(
        listed(done),
        json!([{"attempt": 1, "severity": "warning", "title": "Key loaded",
            "description": "read *** then stopped"}])
    );
}

/// A secret split at its line break the way claude-agent-acp splits a hook's text (its first
/// line the title, the rest the description): both parts are masked on the frame and in every
/// other frame of the run.
#[tokio::test]
async fn a_secret_split_into_a_title_and_a_description_is_masked_in_both() {
    let (head, tail) = LINE_CANARY.split_once('\n').expect("two lines");
    let frames = vec![
        notice("error", head, &format!("{tail}\nexit status 2")),
        text("done"),
    ];
    let (outcome, events) = run_seat("", (frames, json!({"stopReason":"end_turn"}))).await;
    assert!(outcome.ok, "the task completes");
    for event in &events {
        let line = serde_json::to_string(event).expect("event");
        for half in LINE_CANARY.split('\n') {
            assert!(!line.contains(half), "a frame carries half of the canary");
        }
    }
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(
        done.str_field("seat_notices"),
        Some(
            r#"[{"attempt":1,"description":"*** exit status 2","severity":"error","title":"***"}]"#
        )
    );
}

/// A Stop hook's message on two lines or more, as Claude Code labels each line and
/// claude-agent-acp splits it (the first line the title, the rest the description): the label
/// leaves the description before the run sees the words, so a canary broken at a blank or at
/// its line break is masked across the title and the description, and a two-line canary under
/// a first line of its own is masked whole in the description.
#[tokio::test]
async fn a_hook_message_labelled_on_every_line_is_masked_across_its_lines() {
    let (head, tail) = LINE_CANARY.split_once('\n').expect("two lines");
    let frames = vec![
        notice(
            "warning",
            "Stop says: Login failed for correct horse",
            "Stop says: battery staple",
        ),
        notice(
            "warning",
            &format!("Stop says: {head}"),
            &format!("Stop says: {tail}"),
        ),
        notice(
            "warning",
            "Stop says: Key loaded:",
            &format!("Stop says: {head}\nStop says: {tail}"),
        ),
        text("done"),
    ];
    let (outcome, events) = run_seat("", (frames, json!({"stopReason":"end_turn"}))).await;
    assert!(outcome.ok, "the task completes");
    no_frame_carries_a_part_of_the_canaries(&events);
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(
        done.str_field("seat_notices"),
        Some(concat!(
            r#"[{"attempt":1,"description":"***","severity":"warning","#,
            r#""title":"Stop says: Login failed for ***"},"#,
            r#"{"attempt":1,"description":"***","severity":"warning","title":"Stop says: ***"},"#,
            r#"{"attempt":1,"description":"***","severity":"warning","#,
            r#""title":"Stop says: Key loaded:"}]"#
        ))
    );
}

/// A Stop hook's message that ends with a line break, `Key loaded:` then the two-line canary,
/// or the phrase broken at a blank: Claude Code labels every line, the empty last one too, and
/// claude-agent-acp trims the whole text and then the rest, so the last line reaches the reader
/// as the label without its blank. It counts as labelled, every label leaves the description,
/// and the canary is masked as written.
#[tokio::test]
async fn a_hook_message_whose_empty_last_line_the_adapter_trimmed_is_masked() {
    let (head, tail) = LINE_CANARY.split_once('\n').expect("two lines");
    let frames = vec![
        notice(
            "warning",
            "Stop says: Key loaded:",
            &format!("Stop says: {head}\nStop says: {tail}\nStop says:"),
        ),
        notice(
            "warning",
            "Stop says: Login failed for correct horse",
            "Stop says: battery staple\nStop says:",
        ),
        text("done"),
    ];
    let (outcome, events) = run_seat("", (frames, json!({"stopReason":"end_turn"}))).await;
    assert!(outcome.ok, "the task completes");
    no_frame_carries_a_part_of_the_canaries(&events);
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(
        done.str_field("seat_notices"),
        Some(concat!(
            r#"[{"attempt":1,"description":"***","severity":"warning","#,
            r#""title":"Stop says: Key loaded:"},"#,
            r#"{"attempt":1,"description":"***","severity":"warning","#,
            r#""title":"Stop says: Login failed for ***"}]"#
        ))
    );
}

mod seat_images;
mod split_secrets;
