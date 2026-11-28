// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An agent turn with session notices, over a scripted duplex peer: what the client advertises,
//! the events a notice becomes, the text it never enters and the count the turn keeps.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::pin::Pin;

use futures_core::Stream;
use nika_kernel::ai::harness::{
    HarnessError, HarnessEvent, HarnessNotice, HarnessOutcome, HarnessRequest, HarnessStopReason,
    NoticeSeverity,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

type PeerReader = BufReader<ReadHalf<DuplexStream>>;
type PeerWriter = WriteHalf<DuplexStream>;

const SESSION: &str = "s-notice";

/// The Claude Code notice measured live on 27 November 2026, as the adapter sends it apart.
const AUTO_TITLE: &str = "Auto mode unavailable";
const AUTO_DESCRIPTION: &str =
    "The selected model does not support Auto mode; using Accept edits instead.";
/// The same notice as the adapter writes it into the answer to a client that cannot read
/// notices.
const AUTO_TEXT: &str = "**Auto mode unavailable:** the selected model does not support Auto \
                         mode; using Accept edits instead.";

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

/// An agent message chunk, with its `messageId` when given.
fn text(text: &str, id: Option<&str>) -> Value {
    let mut chunk = json!({"sessionUpdate":"agent_message_chunk",
        "content":{"type":"text","text":text}});
    if let Some(id) = id {
        chunk["messageId"] = json!(id);
    }
    update(chunk)
}

/// A `notice` update of `severity`, `title` and `description`.
fn notice(severity: &str, title: &str, description: Option<&str>) -> Value {
    let mut notice = json!({"sessionUpdate":"notice","severity":severity,"title":title});
    if let Some(description) = description {
        notice["description"] = json!(description);
    }
    update(notice)
}

/// What one scripted session showed the engine.
struct Played {
    /// The client's `initialize` params.
    init: Value,
    /// Every text chunk published, in order.
    chunks: Vec<String>,
    /// Every notice published, in order.
    notices: Vec<HarnessNotice>,
    /// How the turn settled.
    outcome: Result<HarnessOutcome, HarnessError>,
}

impl Played {
    fn completed(&self) -> &HarnessOutcome {
        self.outcome.as_ref().expect("the turn completes")
    }
}

/// One scripted session on the agent path: `before` is sent just before `session/new` is
/// answered, then the prompt is read, `during` is sent and the prompt is answered `end_turn`.
async fn play(before: Vec<Value>, during: Vec<Value>) -> Played {
    let (ours, theirs) = tokio::io::duplex(1024 * 1024);
    let (client_read, client_write) = tokio::io::split(ours);
    let (peer_read, mut w) = tokio::io::split(theirs);
    let peer = tokio::spawn(async move {
        let mut r = BufReader::new(peer_read);
        let init = read(&mut r).await;
        assert_eq!(init["method"], "initialize");
        let identity = json!({"protocolVersion":1,"agentCapabilities":{}});
        write(
            &mut w,
            &json!({"jsonrpc":"2.0","id":init["id"],"result":identity}),
        )
        .await;
        let new = read(&mut r).await;
        assert_eq!(new["method"], "session/new");
        for frame in &before {
            write(&mut w, frame).await;
        }
        let opened = json!({"sessionId": SESSION});
        write(
            &mut w,
            &json!({"jsonrpc":"2.0","id":new["id"],"result":opened}),
        )
        .await;
        let prompt = read(&mut r).await;
        assert_eq!(prompt["method"], "session/prompt");
        for frame in &during {
            write(&mut w, frame).await;
        }
        let ended = json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":"end_turn"}});
        write(&mut w, &ended).await;
        init["params"].clone()
    });
    let mut stream = crate::client::drive(
        client_read,
        client_write,
        HarnessRequest::new("research", "/tmp"),
    );
    let (mut chunks, mut notices) = (Vec::new(), Vec::new());
    let outcome = loop {
        match std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
            Some(Ok(HarnessEvent::Completed { outcome })) => break Ok(*outcome),
            Some(Ok(HarnessEvent::MessageChunk { text })) => chunks.push(text),
            Some(Ok(HarnessEvent::Notice { notice })) => notices.push(notice),
            Some(Ok(_)) => {}
            Some(Err(error)) => break Err(error),
            None => panic!("the turn completes or fails"),
        }
    };
    let init = peer.await.expect("the scripted peer");
    Played {
        init,
        chunks,
        notices,
        outcome,
    }
}

fn expected(severity: NoticeSeverity, title: &str, description: Option<&str>) -> HarnessNotice {
    let notice = HarnessNotice::new(severity, title).expect("a notice");
    match description {
        Some(description) => notice.with_description(description),
        None => notice,
    }
}

/// The prompt session's `initialize` says it reads notices, and its Air extension is the one
/// it sent before, byte for byte.
#[tokio::test]
async fn the_prompt_sessions_initialize_says_it_reads_notices() {
    let played = play(Vec::new(), vec![text("done", None)]).await;
    let capabilities = &played.init["clientCapabilities"];
    assert_eq!(capabilities["session"], json!({"notices": {}}));
    assert_eq!(
        capabilities["_meta"].to_string(),
        r#"{"jetbrains":{"air":{"capabilities":["sessionFailure"],"version":1}}}"#
    );
    assert_eq!(
        capabilities.as_object().map(serde_json::Map::len),
        Some(2),
        "nothing else: {capabilities}"
    );
    assert_eq!(played.completed().notices, 0, "a peer that sends none");
}

/// A warning between two chunks of one message is an event with its exact fields: the text
/// is the two chunks joined with nothing between them, still one message, and the turn counts
/// one notice. With ids on both sides of it, the notice still splits nothing.
#[tokio::test]
async fn a_notice_between_two_chunks_is_an_event_and_never_text() {
    for message in [None, Some("msg_01")] {
        let played = play(
            Vec::new(),
            vec![
                text("{\"title\": \"Anchoring\", ", message),
                notice(
                    "warning",
                    "Model fallback",
                    Some("Opus is busy; using Sonnet."),
                ),
                text("\"tags\": []}", message),
            ],
        )
        .await;
        let outcome = played.completed();
        assert_eq!(outcome.output, "{\"title\": \"Anchoring\", \"tags\": []}");
        assert_eq!(
            played.chunks,
            ["{\"title\": \"Anchoring\", ", "\"tags\": []}"]
        );
        assert_eq!(outcome.last_message, None, "one message");
        assert_eq!(
            played.notices,
            [expected(
                NoticeSeverity::Warning,
                "Model fallback",
                Some("Opus is busy; using Sonnet.")
            )]
        );
        assert!(!outcome.output.contains("Model fallback"));
        assert_eq!(outcome.notices, 1);
    }
}

/// The live-measured notice, sent apart before the answer: the output is the JSON answer
/// alone, and the notice is an event with the adapter's exact words.
#[tokio::test]
async fn the_measured_auto_mode_notice_sent_apart_never_starts_the_answer() {
    let answer = "{\"title\": \"Anchoring\", \"tags\": []}";
    let played = play(
        Vec::new(),
        vec![
            notice("warning", AUTO_TITLE, Some(AUTO_DESCRIPTION)),
            text(answer, Some("msg_01")),
        ],
    )
    .await;
    let outcome = played.completed();
    assert_eq!(outcome.output, answer);
    assert_eq!(outcome.last_message(), answer);
    assert_eq!(
        played.notices,
        [expected(
            NoticeSeverity::Warning,
            AUTO_TITLE,
            Some(AUTO_DESCRIPTION)
        )]
    );
    assert_eq!(outcome.notices, 1);
}

/// An adapter that cannot send the notice apart writes it as text without a `messageId`. Nika
/// does not read that text: it stays in the turn's text, counted as no notice, and the answer
/// after it, which carries an id, is the turn's last message, on a line of its own.
#[tokio::test]
async fn a_notice_written_as_text_is_text_and_not_the_last_message() {
    let answer = "{\"title\": \"Anchoring\", \"tags\": []}";
    let played = play(
        Vec::new(),
        vec![text(AUTO_TEXT, None), text(answer, Some("msg_01"))],
    )
    .await;
    let outcome = played.completed();
    assert_eq!(outcome.output, format!("{AUTO_TEXT}\n{answer}"));
    assert_eq!(outcome.last_message(), answer);
    assert_eq!((played.notices.len(), outcome.notices), (0, 0));
}

/// A notice between two messages adds no line break of its own: the two messages stand on two
/// lines, one line break between them, the one the change of `messageId` places.
#[tokio::test]
async fn a_notice_between_two_messages_adds_no_line_break() {
    let played = play(
        Vec::new(),
        vec![
            text("Reading the notes.", Some("msg_01")),
            notice("info", "Context compacted", None),
            text("{\"a\": 1}", Some("msg_02")),
        ],
    )
    .await;
    let outcome = played.completed();
    assert_eq!(outcome.output, "Reading the notes.\n{\"a\": 1}");
    assert_eq!(outcome.last_message.as_deref(), Some("{\"a\": 1}"));
    assert_eq!(played.chunks, ["Reading the notes.", "\n{\"a\": 1}"]);
    assert_eq!(outcome.notices, 1);
}

/// An `error` notice fails nothing: the turn ends as the adapter said, with no text.
#[tokio::test]
async fn an_error_notice_is_not_the_turns_failure() {
    let played = play(
        Vec::new(),
        vec![notice(
            "error",
            "PreToolUse hook failed",
            Some("exit status 2"),
        )],
    )
    .await;
    let outcome = played.completed();
    assert_eq!(outcome.stop_reason, Some(HarnessStopReason::EndTurn));
    assert_eq!(outcome.output, "");
    assert_eq!(played.notices[0].severity(), NoticeSeverity::Error);
    assert_eq!(outcome.notices, 1);
}

/// Seventeen notices in one turn: the first sixteen are surfaced, all seventeen are counted.
#[tokio::test]
async fn past_sixteen_notices_a_turn_only_counts_them() {
    let during = (1..=17)
        .map(|n| notice("info", &format!("Notice {n}"), None))
        .chain([text("done", None)])
        .collect();
    let played = play(Vec::new(), during).await;
    let titles: Vec<&str> = played.notices.iter().map(HarnessNotice::title).collect();
    let first: Vec<String> = (1..=16).map(|n| format!("Notice {n}")).collect();
    assert_eq!(titles, first);
    assert_eq!(played.completed().notices, 17);
    assert_eq!(played.completed().output, "done");
}

/// Over-long words, severities outside the three, control characters and notices with no title
/// to show, end to end: what the event carries is bounded in bytes, as received, and `other`,
/// and a notice without a title, or with one that would show nothing, is neither surfaced nor
/// counted.
#[tokio::test]
async fn a_hostile_notice_is_bounded_as_received_or_passed_over() {
    let long_title = "t".repeat(5_000);
    let long_description = "d".repeat(20_000);
    let played = play(
        Vec::new(),
        vec![
            notice("_custom", &long_title, Some(&long_description)),
            notice("critical", "Fast mode\nturned\toff\u{1b}[31m", None),
            update(json!({"sessionUpdate":"notice","severity":"warning"})),
            update(json!({"sessionUpdate":"notice","severity":"warning","title":""})),
            update(json!({"sessionUpdate":"notice","severity":"warning","title":"\u{200b}\n"})),
        ],
    )
    .await;
    let [cut, raw] = played.notices.as_slice() else {
        panic!("two notices surfaced: {:?}", played.notices);
    };
    assert_eq!(cut.severity(), NoticeSeverity::Other);
    assert_eq!(cut.title(), format!("{}\u{2026}", "t".repeat(4_093)));
    assert_eq!(
        cut.description(),
        Some(format!("{}\u{2026}", "d".repeat(16_381)).as_str())
    );
    assert_eq!(raw.severity(), NoticeSeverity::Other);
    assert_eq!(raw.title(), "Fast mode\nturned\toff\u{1b}[31m");
    assert_eq!(played.completed().notices, 2);
    assert_eq!(played.completed().output, "");
}

/// After `session/new` answered, a notice that arrives while the client waits on another
/// answer (here the model selection) counts only when it names this session: another
/// session's is passed over, like one during the turn.
#[tokio::test]
async fn a_notice_of_another_session_is_not_counted_before_the_prompt() {
    let (ours, theirs) = tokio::io::duplex(1024 * 1024);
    let (client_read, client_write) = tokio::io::split(ours);
    let (peer_read, mut w) = tokio::io::split(theirs);
    let config = |current: &str| {
        json!([{"id":"model","name":"Model","category":"model","type":"select",
            "currentValue":current,"options":[{"value":"echo","name":"Echo"},
            {"value":"gpt-x","name":"GPT X"}]}])
    };
    let peer = tokio::spawn(async move {
        let mut r = BufReader::new(peer_read);
        let mut selections = 0;
        loop {
            let request = read(&mut r).await;
            let result = match request["method"].as_str().unwrap_or_default() {
                "initialize" => json!({"protocolVersion":1,"agentCapabilities":{}}),
                "session/new" => json!({"sessionId": SESSION, "configOptions": config("echo")}),
                "session/set_config_option" => {
                    selections += 1;
                    let mut theirs = notice("warning", "Another session's", None);
                    theirs["params"]["sessionId"] = json!("s-another");
                    write(&mut w, &theirs).await;
                    write(&mut w, &notice("warning", "This session's", None)).await;
                    json!({"configOptions": config("gpt-x")})
                }
                "session/prompt" => {
                    write(&mut w, &text("done", None)).await;
                    let ended = json!({"jsonrpc":"2.0","id":request["id"],
                        "result":{"stopReason":"end_turn"}});
                    write(&mut w, &ended).await;
                    return selections;
                }
                _ => json!({}),
            };
            write(
                &mut w,
                &json!({"jsonrpc":"2.0","id":request["id"],"result":result}),
            )
            .await;
        }
    });
    let request = HarnessRequest::new("research", "/tmp").with_requested_model("gpt-x");
    let mut stream = crate::client::drive(client_read, client_write, request);
    let mut surfaced = Vec::new();
    let outcome = loop {
        match std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
            Some(Ok(HarnessEvent::Completed { outcome })) => break *outcome,
            Some(Ok(HarnessEvent::Notice { notice })) => surfaced.push(notice.title().to_owned()),
            Some(Ok(_)) => {}
            Some(Err(error)) => panic!("the turn completes: {error:?}"),
            None => panic!("the session completes"),
        }
    };
    assert_eq!(peer.await.expect("the scripted peer"), 1, "one selection");
    assert_eq!(surfaced, ["This session's"]);
    assert_eq!((outcome.output.as_str(), outcome.notices), ("done", 1));
}

/// A notice sent before the prompt is the first turn's: surfaced and counted there.
#[tokio::test]
async fn a_notice_before_the_prompt_is_the_first_turns() {
    let played = play(
        vec![notice(
            "warning",
            "Configuration warning",
            Some("unknown key `foo`"),
        )],
        vec![text("done", None)],
    )
    .await;
    assert_eq!(
        played.notices,
        [expected(
            NoticeSeverity::Warning,
            "Configuration warning",
            Some("unknown key `foo`")
        )]
    );
    assert_eq!(played.completed().notices, 1);
    assert_eq!(played.completed().output, "done");
}

/// Two turns on one session (a follow-up): each turn counts its own notices and has its own
/// bound, so the follow-up's outcome holds only its own, and its notices are surfaced again.
#[tokio::test]
async fn each_turn_of_a_session_counts_and_bounds_its_own_notices() {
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
        let opened = json!({"sessionId": SESSION});
        write(
            &mut w,
            &json!({"jsonrpc":"2.0","id":new["id"],"result":opened}),
        )
        .await;
        for (turn, count) in [(1, 17), (2, 3)] {
            let prompt = read(&mut r).await;
            assert_eq!(prompt["method"], "session/prompt");
            for n in 1..=count {
                write(
                    &mut w,
                    &notice("info", &format!("Turn {turn} notice {n}"), None),
                )
                .await;
            }
            write(&mut w, &text(&format!("answer {turn}"), None)).await;
            let ended = json!({"jsonrpc":"2.0","id":prompt["id"],
                "result":{"stopReason":"end_turn"}});
            write(&mut w, &ended).await;
        }
    });
    let request = HarnessRequest::new("research", "/tmp").with_follow_up();
    let mut stream = crate::client::drive(client_read, client_write, request);
    let (mut surfaced, mut first) = (Vec::new(), None);
    let last = loop {
        match std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
            Some(Ok(HarnessEvent::TurnEnded { outcome, follow_up })) => {
                first = Some(*outcome);
                follow_up.prompt("again".to_owned());
            }
            Some(Ok(HarnessEvent::Completed { outcome })) => break *outcome,
            Some(Ok(HarnessEvent::Notice { notice })) => surfaced.push(notice.title().to_owned()),
            Some(Ok(_)) => {}
            Some(Err(error)) => panic!("both turns complete: {error:?}"),
            None => panic!("the session completes"),
        }
    };
    peer.await.expect("the scripted peer");
    let first = first.expect("the first turn ended");
    assert_eq!((first.output.as_str(), first.notices), ("answer 1", 17));
    assert_eq!((last.output.as_str(), last.notices), ("answer 2", 3));
    let expected: Vec<String> = (1..=16)
        .map(|n| format!("Turn 1 notice {n}"))
        .chain((1..=3).map(|n| format!("Turn 2 notice {n}")))
        .collect();
    assert_eq!(surfaced, expected);
}
