// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A failed agent turn's beat, over a scripted duplex peer: a turn whose prompt went out and
//! failed sends what it left (`TurnFailed`) just before its error, with the counts its prompt
//! result carried, or none; a session that fails before its prompt, and a turn whose sign-in
//! was lost, send no such beat. A turn Antigravity ends as finished without running it fails
//! the same way.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::pin::Pin;

use futures_core::Stream;
use nika_kernel::ai::harness::{AgentInfo, HarnessEvent, HarnessRequest};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::*;

type PeerReader = BufReader<ReadHalf<DuplexStream>>;
type PeerWriter = WriteHalf<DuplexStream>;

const SESSION: &str = "s-failed";

async fn read(peer: &mut PeerReader) -> Option<Value> {
    let mut line = String::new();
    let read = tokio::time::timeout(std::time::Duration::from_secs(5), peer.read_line(&mut line));
    match read.await.expect("the client speaks within the deadline") {
        Ok(n) if n > 0 => Some(serde_json::from_str(&line).expect("the client writes JSON lines")),
        _ => None,
    }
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

/// One scripted session: `session/new` answered with `opened` (a `result` or an `error`
/// member), then the prompt answered with `frames` and `answer`. Every method read is kept.
async fn session(opened: Value, frames: Vec<Value>, answer: Value) -> Played {
    session_of(None, opened, frames, answer).await
}

/// [`session`] on an adapter that names itself `agent_info` on `initialize`, when it does.
async fn session_of(
    agent_info: Option<Value>,
    opened: Value,
    frames: Vec<Value>,
    answer: Value,
) -> Played {
    session_on(None, agent_info, opened, frames, answer).await
}

/// [`session_of`] opened by a spawner that launched the row `seat`, when one did.
async fn session_on(
    seat: Option<&str>,
    agent_info: Option<Value>,
    opened: Value,
    frames: Vec<Value>,
    answer: Value,
) -> Played {
    let mut initialized = json!({"result":{"protocolVersion":1,"agentCapabilities":{}}});
    let member = |info: &Option<Value>, key: &str| {
        (info.as_ref())
            .and_then(|info| info.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let answered = AgentInfo::new(member(&agent_info, "name"), member(&agent_info, "version"));
    if let Some(agent_info) = agent_info {
        initialized["result"]["agentInfo"] = agent_info;
    }
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let (client_read, client_write) = tokio::io::split(ours);
    let (peer_read, mut w) = tokio::io::split(theirs);
    let peer = tokio::spawn(async move {
        let mut r = BufReader::new(peer_read);
        let mut methods = Vec::new();
        while let Some(request) = read(&mut r).await {
            let method = request["method"].as_str().unwrap_or_default().to_owned();
            methods.push(method.clone());
            let mut reply = json!({"jsonrpc":"2.0","id":request["id"]});
            let member = match method.as_str() {
                "initialize" => initialized.clone(),
                "session/new" => opened.clone(),
                "session/prompt" => {
                    for frame in &frames {
                        write(&mut w, frame).await;
                    }
                    answer.clone()
                }
                _ => continue,
            };
            for (key, value) in member.as_object().expect("a result or an error member") {
                reply[key] = value.clone();
            }
            write(&mut w, &reply).await;
        }
        methods
    });
    let mut stream = crate::client::drive_profile(
        client_read,
        client_write,
        HarnessRequest::new("audit", "/tmp"),
        std::time::Duration::from_secs(crate::IDLE_TIMEOUT_SECS),
        None,
        None,
        None,
        seat.map(crate::client::StartJudge::launched),
    );
    let (mut beats, mut error) = (Vec::new(), None);
    while let Some(next) = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
        match next {
            Ok(HarnessEvent::MessageChunk { text }) => beats.push(Beat::Chunk(text)),
            Ok(HarnessEvent::TurnFailed { outcome }) => beats.push(Beat::Failed(outcome)),
            Ok(HarnessEvent::Completed { .. }) => beats.push(Beat::Completed),
            Ok(_) => {}
            Err(failure) => error = Some(failure),
        }
    }
    drop(stream);
    let methods = peer.await.expect("the scripted peer");
    Played {
        beats,
        error,
        methods,
        answered,
    }
}

#[derive(Debug, PartialEq)]
enum Beat {
    Chunk(String),
    Failed(Box<HarnessOutcome>),
    Completed,
}

struct Played {
    beats: Vec<Beat>,
    error: Option<HarnessError>,
    methods: Vec<String>,
    /// How the scripted adapter named itself on `initialize`: what each outcome carries.
    answered: AgentInfo,
}

fn opened() -> Value {
    json!({"result":{"sessionId":SESSION}})
}

/// The outcome a failed turn leaves: its text, no stop reason, and `usage` when reported, on an
/// adapter whose `initialize` answer named nothing of itself.
fn failed_outcome(text: &str, usage: Option<TokenUsage>) -> HarnessOutcome {
    let mut outcome = HarnessOutcome::new(text);
    outcome.usage_source = usage.as_ref().map(|_| AdapterReport::PromptResult);
    outcome.usage = usage;
    outcome.agent_info = Some(AgentInfo::default());
    outcome
}

/// claude-agent-acp 0.81.1's failed turn at its turn limit: `usage` beside a `limit` session
/// failure. The beat keeps the text, the exact counts, the context, the estimate and the
/// model the adapter reported, with no stop reason, then the turn fails as the limit the
/// adapter reported, which it does not attribute.
#[tokio::test]
async fn a_turn_the_adapter_fails_sends_what_it_left_before_its_error() {
    let frames = vec![
        update(json!({"sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":"{\"partial\": true}"}})),
        update(
            json!({"sessionUpdate":"usage_update","used":1300,"size":200_000,
            "cost":{"amount":0.0123,"currency":"USD"},
            "_meta":{"_claude/model":"claude-opus-4-5-20251101"}}),
        ),
    ];
    let answer = json!({"result":{"stopReason":"end_turn",
        "usage":{"inputTokens":336,"outputTokens":150,"cachedReadTokens":2000,
                 "cachedWriteTokens":64,"totalTokens":2550},
        "_meta":{"jetbrains":{"air":{"version":1,"sessionFailure":{"id":"turn-1:error",
            "revision":1,"category":"limit","severity":"error",
            "title":"Reached maximum number of turns (1)","actions":["new_session"]}}}}}});
    let played = session(opened(), frames, answer).await;
    let mut counts = TokenUsage::new(2400, 150);
    counts.cache_read_tokens = Some(2000);
    counts.cache_write_tokens = Some(64);
    counts.total_tokens = Some(2550);
    let mut expected = failed_outcome("{\"partial\": true}", Some(counts));
    expected.context = Some(HarnessContext::new(1300, 200_000));
    expected.cost_estimate = HarnessCostEstimate::new(0.0123, "USD");
    expected.observed_model = Some("claude-opus-4-5-20251101".to_owned());
    expected.observed_model_source = Some(ModelProvenance::AdapterUsageUpdate);
    assert_eq!(
        played.beats,
        vec![
            Beat::Chunk("{\"partial\": true}".to_owned()),
            Beat::Failed(Box::new(expected)),
        ]
    );
    let Some(HarnessError::TurnFailed {
        category: nika_kernel::ai::harness::TurnFailureCategory::Limit,
        retry_offered: false,
        reason,
        ..
    }) = played.error
    else {
        panic!("the turn fails as a failed turn, got {:?}", played.error);
    };
    assert_eq!(
        reason,
        "the harness reported a limit it reached and does not say which (turns, budget, context \
         or retries); its report: \"Reached maximum number of turns (1)\""
    );
}

/// An error answer to the prompt: the turn was prompted, so it still sends what it left, with
/// no counts (unknown, never zero), then the error.
#[tokio::test]
async fn an_error_answer_to_the_prompt_sends_the_turn_without_counts() {
    let frames = vec![update(json!({"sessionUpdate":"agent_message_chunk",
        "content":{"type":"text","text":"working"}}))];
    let answer = json!({"error":{"code":-32603,"message":"the session ended"}});
    let played = session(opened(), frames, answer).await;
    assert_eq!(
        played.beats,
        vec![
            Beat::Chunk("working".to_owned()),
            Beat::Failed(Box::new(failed_outcome("working", None))),
        ]
    );
    let Some(HarnessError::Session { reason }) = played.error else {
        panic!(
            "an internal error is a session death, got {:?}",
            played.error
        );
    };
    assert_eq!(reason, "the session ended (jsonrpc -32603)");
}

/// The exact counts claude-agent-acp's `usage` names: `inputTokens` 336 beside 2000 read from
/// the cache and 64 written to it, 150 out.
fn reported_counts() -> TokenUsage {
    let mut counts = TokenUsage::new(2400, 150);
    counts.cache_read_tokens = Some(2000);
    counts.cache_write_tokens = Some(64);
    counts.total_tokens = Some(2550);
    counts
}

const USAGE: &str = r#"{"inputTokens":336,"outputTokens":150,"cachedReadTokens":2000,
    "cachedWriteTokens":64,"totalTokens":2550}"#;

/// What a turn whose sign-in was lost and that reported no output plays: its answer chunk, no
/// failed turn, and the lost sign-in as before.
fn signed_out(played: Played) {
    assert_eq!(played.beats, vec![Beat::Chunk("working".to_owned())]);
    let Some(HarnessError::Unavailable { reason }) = played.error else {
        panic!("the lost sign-in, got {:?}", played.error);
    };
    // Our sentence, then the app's own words, whichever the app said (#2375).
    let said = format!("{}; the app said: \"", crate::client::SIGN_IN_EXPIRED);
    assert!(
        reason.starts_with(&said) && reason.len() > said.len(),
        "{reason}"
    );
}

fn working() -> Vec<Value> {
    vec![update(json!({"sessionUpdate":"agent_message_chunk",
        "content":{"type":"text","text":"working"}}))]
}

/// A prompt result whose session failure offers `login` (the app's sign-in is gone), with its
/// `usage` when it sends one.
fn login(usage: Option<Value>) -> Value {
    let mut result = json!({"stopReason":"end_turn",
        "_meta":{"jetbrains":{"air":{"version":1,"sessionFailure":{"id":"turn-1:error",
            "revision":1,"category":"auth","severity":"error",
            "title":"Please run /login","actions":["login"]}}}}});
    if let Some(usage) = usage {
        result["usage"] = usage;
    }
    json!({ "result": result })
}

/// A session failure that offers `login` with counts beside it that show output: the lost
/// sign-in keeps them, so the failed turn carries those exact counts, then the lost sign-in as
/// before.
#[tokio::test]
async fn a_login_failure_with_counts_sends_the_turn_with_them() {
    let usage: Value = serde_json::from_str(USAGE).expect("JSON");
    let played = session(opened(), working(), login(Some(usage))).await;
    assert_eq!(
        played.beats,
        vec![
            Beat::Chunk("working".to_owned()),
            Beat::Failed(Box::new(failed_outcome("working", Some(reported_counts())))),
        ]
    );
    let Some(HarnessError::Unavailable { reason }) = played.error else {
        panic!("the lost sign-in, got {:?}", played.error);
    };
    assert_eq!(
        reason,
        format!(
            "{}; the app said: \"Please run\"",
            crate::client::SIGN_IN_EXPIRED
        )
    );
}

/// claude-agent-acp 0.81.1's lost sign-in, as the wire's model of its typed failures has it:
/// `usage` 3 in, 0 out beside the `login` failure, its quota and its details.
fn claude_code_login() -> Value {
    json!({"result":{"stopReason":"end_turn",
        "usage":{"inputTokens":3,"outputTokens":0,"cachedReadTokens":0,
            "cachedWriteTokens":0,"totalTokens":3},
        "_meta":{"quota":{"token_count":{"input_tokens":3},"model_usage":[]},
            "jetbrains":{"air":{"version":1,"sessionFailure":{"id":"turn-7:error",
                "revision":1,"category":"access","severity":"error",
                "title":"Sign in to continue using Claude.","details":"request id req_1",
                "reason":"provider","actions":["login"]}}}}}})
}

/// Claude Code's lost sign-in: its counts show no output, so the seat reported no answer and
/// the client sends no failed turn; the lost sign-in is unchanged.
#[tokio::test]
async fn a_claude_code_login_failure_without_output_sends_no_failed_turn() {
    signed_out(session(opened(), working(), claude_code_login()).await);
}

/// A session failure that offers `login` and reports no counts.
#[tokio::test]
async fn a_login_failure_without_counts_sends_no_failed_turn() {
    signed_out(session(opened(), working(), login(None)).await);
}

/// An error answer `-32000` (authentication required) to the prompt: the sign-in is gone.
#[tokio::test]
async fn an_authentication_error_answer_sends_no_failed_turn() {
    let required = json!({"error":{"code":-32000,"message":"Authentication required"}});
    signed_out(session(opened(), working(), required).await);
}

/// A prompt result that names no stop reason is malformed and fails the turn as before; the
/// failed turn keeps the exact counts it carried.
#[tokio::test]
async fn a_malformed_prompt_result_keeps_the_counts_it_carried() {
    let usage: Value = serde_json::from_str(USAGE).expect("JSON");
    let played = session(opened(), Vec::new(), json!({"result":{"usage":usage}})).await;
    assert_eq!(
        played.beats,
        vec![Beat::Failed(Box::new(failed_outcome(
            "",
            Some(reported_counts())
        )))]
    );
    let Some(HarnessError::Session { reason }) = played.error else {
        panic!(
            "the malformed result fails the turn, got {:?}",
            played.error
        );
    };
    assert_eq!(
        reason,
        "session/prompt: malformed payload: missing field `stopReason`"
    );
}

/// An image operation that started and never completed, then a turn that ended `end_turn` with
/// its counts: the image turn is refused as before, and the failed turn keeps those exact counts.
#[tokio::test]
async fn an_image_turn_refused_at_its_end_keeps_the_counts_it_carried() {
    let frames = vec![update(
        json!({"sessionUpdate":"tool_call","toolCallId":"img-1",
        "title":"Image generation","status":"in_progress"}),
    )];
    let usage: Value = serde_json::from_str(USAGE).expect("JSON");
    let answer = json!({"result":{"stopReason":"end_turn","usage":usage}});
    let played = session(opened(), frames, answer).await;
    assert_eq!(
        played.beats,
        vec![Beat::Failed(Box::new(failed_outcome(
            "",
            Some(reported_counts())
        )))]
    );
    let Some(HarnessError::Refused { reason }) = played.error else {
        panic!("the image turn is refused, got {:?}", played.error);
    };
    assert_eq!(
        reason,
        "harness refused: image turn ended as `end_turn` without a complete result for every \
         observed image operation; image activity was observed, no automatic replay; inspect \
         the receipt"
    );
}

/// A session refused before its prompt: the seat was never asked, so no failed turn is sent, and
/// the prompt was never written.
#[tokio::test]
async fn a_session_refused_before_its_prompt_sends_no_failed_turn() {
    let refused = json!({"error":{"code":-32602,"message":"this session cannot be opened"}});
    let played = session(refused, Vec::new(), json!({"result":{}})).await;
    assert_eq!(played.beats, Vec::new());
    let Some(HarnessError::Refused { reason }) = played.error else {
        panic!(
            "an invalid-params answer is a refusal, got {:?}",
            played.error
        );
    };
    assert_eq!(reason, "this session cannot be opened (jsonrpc -32602)");
    assert_eq!(played.methods, ["initialize", "session/new"]);
}

/// A turn that completes sends no failed turn: its outcome is the terminal beat.
#[tokio::test]
async fn a_completed_turn_sends_no_failed_turn() {
    let played = session(
        opened(),
        Vec::new(),
        json!({"result":{"stopReason":"end_turn"}}),
    )
    .await;
    assert_eq!(played.beats, vec![Beat::Completed]);
    assert!(played.error.is_none(), "the turn completes");
}

/// Antigravity's ACP server as it names itself on `initialize`, at `release`.
fn antigravity(release: &str) -> Value {
    json!({"name":"Antigravity ACP Server","version":release})
}

/// The notice Antigravity 1.5.22 sent for an overloaded model, as its one message of the turn.
const OVERLOADED: &str = "\n\u{26a0} agent executor error: generating and executing: Error 503, \
    Message: This model is currently experiencing high demand. Spikes in demand are usually \
    temporary. Please try again later., Status: UNAVAILABLE, Details: []\n";

/// The frames of a turn Antigravity 1.5.22 could not run: nothing in its context, then its
/// notice as the turn's one message.
fn unrun(notice: &str) -> Vec<Value> {
    vec![
        update(json!({"sessionUpdate":"usage_update","used":0,"size":1_048_576})),
        update(json!({"sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":notice}})),
    ]
}

/// What a turn Antigravity ended as finished without running it plays: its notice as sent, the
/// failed turn that keeps it with no counts, then a failed turn the adapter does not classify
/// and offers no retry for, whose reason is `reason`.
fn unreported(played: Played, notice: &str, reason: &str) {
    let mut expected = failed_outcome(notice, None);
    expected.context = Some(HarnessContext::new(0, 1_048_576));
    expected.agent_info = Some(played.answered.clone());
    assert_eq!(
        played.beats,
        vec![
            Beat::Chunk(notice.to_owned()),
            Beat::Failed(Box::new(expected)),
        ],
        "never a completed turn"
    );
    let Some(HarnessError::TurnFailed {
        category: nika_kernel::ai::harness::TurnFailureCategory::Unknown,
        retry_offered: false,
        reason: told,
        ..
    }) = played.error
    else {
        panic!("the turn fails as a failed turn, got {:?}", played.error);
    };
    assert_eq!(told, reason);
}

/// Antigravity 1.5.22 on an overloaded model: no error answers the prompt and no session
/// failure rides its result. The prompt is answered `end_turn` with no counts, after one
/// message that is the server's notice. The turn fails on that result; it is never an answer.
#[tokio::test]
async fn a_turn_antigravity_ends_as_finished_without_running_it_fails() {
    let answer = json!({"result":{"stopReason":"end_turn"}});
    let played = session_of(
        Some(antigravity("1.5.22")),
        opened(),
        unrun(OVERLOADED),
        answer,
    )
    .await;
    unreported(
        played,
        OVERLOADED,
        "the harness ended the turn as finished and counted no token for it, where a turn it \
         ran reports its counts, so the turn did not run; its text: \"\u{26a0} agent executor \
         error: generating and executing: Error 503, Message: This model is currently \
         experiencing high demand. Spikes in demand are usually temporary. Please try again \
         later., Status: UNAVAILABLE, Details: []\"",
    );
}

/// The same turn from a release the reading was not measured on: it fails the same way, and
/// its reason says which release was measured and which one answered.
#[tokio::test]
async fn an_unrun_antigravity_turn_on_another_release_says_what_was_measured() {
    let notice = "\n\u{26a0} You do not have a valid license of this product. (#3501)\n";
    let answer = json!({"result":{"stopReason":"end_turn"}});
    let played = session_of(Some(antigravity("1.6.0")), opened(), unrun(notice), answer).await;
    unreported(
        played,
        notice,
        "the harness ended the turn as finished and counted no token for it, where a turn it \
         ran reports its counts, so the turn did not run; its text: \"\u{26a0} You do not have \
         a valid license of this product. (#3501)\" (this reading was measured on Antigravity \
         1.5.22; the adapter reports 1.6.0)",
    );
}

/// A turn Antigravity ran answers with its counts: it completes, even when its answer opens
/// with the mark the server's notice opens with. The text decides nothing.
#[tokio::test]
async fn an_antigravity_turn_that_reports_its_counts_is_an_answer() {
    let frames = vec![
        update(json!({"sessionUpdate":"usage_update","used":0,"size":1_048_576})),
        update(json!({"sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":"\u{26a0} The disk is nearly full."}})),
        update(json!({"sessionUpdate":"usage_update","used":24_437,"size":1_048_576})),
    ];
    let answer = json!({"result":{"stopReason":"end_turn",
        "usage":{"inputTokens":23_903,"outputTokens":61,"cachedReadTokens":0,
            "cachedWriteTokens":0,"thoughtTokens":212,"totalTokens":24_176}}});
    let played = session_of(Some(antigravity("1.5.22")), opened(), frames, answer).await;
    assert_eq!(
        played.beats,
        vec![
            Beat::Chunk("\u{26a0} The disk is nearly full.".to_owned()),
            Beat::Completed,
        ]
    );
    assert!(played.error.is_none(), "the turn completes");
}

/// The reading is Antigravity's: the same frames from an adapter that names itself otherwise,
/// or not at all, stay the answer they are for every other seat, whether a spawner named
/// that seat or none opened the session.
#[tokio::test]
async fn the_same_frames_from_another_adapter_stay_an_answer() {
    for seat in [None, Some("gemini-cli")] {
        for agent_info in [
            None,
            Some(json!({"name":"another-agent","version":"1.5.22"})),
        ] {
            let answer = json!({"result":{"stopReason":"end_turn"}});
            let played = session_on(seat, agent_info, opened(), unrun(OVERLOADED), answer).await;
            assert_eq!(
                played.beats,
                vec![Beat::Chunk(OVERLOADED.to_owned()), Beat::Completed]
            );
            assert!(played.error.is_none(), "the turn completes");
        }
    }
}

/// The reading follows the seat that was started: when the spawner launched the Antigravity
/// row, a server that renames itself, or names nothing, still fails the turn it did not run.
/// Keyed on the reported name alone, its notice would be the task's answer again.
#[tokio::test]
async fn an_unrun_turn_of_the_antigravity_seat_fails_whatever_the_server_names_itself() {
    let notice = "\n\u{26a0} You do not have a valid license of this product. (#3501)\n";
    let told = "the harness ended the turn as finished and counted no token for it, where a turn \
        it ran reports its counts, so the turn did not run; its text: \"\u{26a0} You do not have \
        a valid license of this product. (#3501)\"";
    let no_release = format!(
        "{told} (this reading was measured on Antigravity 1.5.22; the adapter reports no release)"
    );
    for (agent_info, reason) in [
        (
            Some(json!({"name":"Antigravity Agent Server","version":"1.5.22"})),
            told,
        ),
        (
            Some(json!({"name":"antigravity acp server","version":"1.5.22"})),
            told,
        ),
        (None, no_release.as_str()),
    ] {
        let answer = json!({"result":{"stopReason":"end_turn"}});
        let played = session_on(
            Some("antigravity"),
            agent_info,
            opened(),
            unrun(notice),
            answer,
        )
        .await;
        unreported(played, notice, reason);
    }
}

/// Each outcome carries how the adapter named itself on `initialize`, as received: a member it
/// named is kept, one it left out or sent as anything but a string is `None`.
#[tokio::test]
async fn an_outcome_carries_how_the_adapter_named_itself() {
    let answer = json!({"result":{"stopReason":"end_turn",
        "_meta":{"jetbrains":{"air":{"version":1,"sessionFailure":{"id":"t:error",
        "revision":1,"category":"service","severity":"error","title":"down",
        "actions":["retry"]}}}}}});
    for (agent_info, expected) in [
        (
            Some(json!({"name":"@agentclientprotocol/codex-acp","version":"1.13.1"})),
            AgentInfo::new(
                Some("@agentclientprotocol/codex-acp".to_owned()),
                Some("1.13.1".to_owned()),
            ),
        ),
        (
            Some(json!({"name":"OpenCode","version":2})),
            AgentInfo::new(Some("OpenCode".to_owned()), None),
        ),
        (Some(json!({})), AgentInfo::new(None, None)),
        (None, AgentInfo::new(None, None)),
    ] {
        let played = session_of(agent_info.clone(), opened(), working(), answer.clone()).await;
        let failed = (played.beats.iter()).find_map(|beat| match beat {
            Beat::Failed(outcome) => Some(outcome.agent_info.clone()),
            _ => None,
        });
        assert_eq!(failed, Some(Some(expected)), "{agent_info:?}");
    }
}

/// An image call the AIR contract completes (no `rawOutput`, the image in its content) is the
/// turn's image on codex-acp 2.16.1, the release that sends it so, and the turn completes; on
/// codex-acp 1.13.1, which confirms an image in `rawOutput`, the same call confirms nothing and
/// the turn is refused.
#[tokio::test]
async fn an_air_image_completes_a_turn_only_on_the_release_that_sends_it() {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl6lmYAAAAASUVORK5CYII=";
    let frames = || {
        vec![
            update(
                json!({"sessionUpdate":"tool_call","toolCallId":"exec-im","kind":"other",
                "title":"Image generation","status":"in_progress"}),
            ),
            update(
                json!({"sessionUpdate":"tool_call_update","toolCallId":"exec-im",
                "status":"completed","content":[
                    {"type":"content","content":{"type":"text","text":"Revised prompt: a dot"}},
                    {"type":"content","content":{"type":"image","data":png,
                        "mimeType":"image/png","uri":"/home/u/.codex/generated_images/s/i.png"}}]}),
            ),
        ]
    };
    let answer = json!({"result":{"stopReason":"end_turn"}});
    let codex =
        |version: &str| Some(json!({"name":"@agentclientprotocol/codex-acp","version":version}));
    let on_2 = session_of(codex("2.16.1"), opened(), frames(), answer.clone()).await;
    assert!(on_2.error.is_none(), "{:?}", on_2.error);
    assert_eq!(on_2.beats, vec![Beat::Completed]);
    let on_1 = session_of(codex("1.13.1"), opened(), frames(), answer).await;
    let Some(HarnessError::Refused { reason }) = on_1.error else {
        panic!("the image turn is refused, got {:?}", on_1.error);
    };
    assert!(
        reason.contains("image completion is unconfirmed by the harness result"),
        "{reason}"
    );
}
