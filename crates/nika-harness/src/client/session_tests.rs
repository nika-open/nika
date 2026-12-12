// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The session an agent session announces (spec 17 §Harness sessions): once, right when the
//! application answers `session/new` with the session's id and before the prompt is written;
//! never when the session did not open, and never unasked.
use super::*;
use serde_json::json;
use tokio::io::{DuplexStream, ReadHalf, WriteHalf};

/// Every beat of a stream, the error that ended it included.
type Beats = Vec<Result<HarnessEvent, HarnessError>>;

/// Answer the request `asked` as the scripted agent, under `key` (`result` or `error`).
async fn answer(writer: &mut WriteHalf<DuplexStream>, asked: &Value, key: &str, body: &Value) {
    let frame = json!({"jsonrpc": "2.0", "id": asked["id"], key: body});
    let line = format!("{frame}\n");
    writer
        .write_all(line.as_bytes())
        .await
        .expect("agent writes");
}

/// Read one JSON line the client wrote; its method, or `""` for an answer.
async fn heard(reader: &mut BufReader<ReadHalf<DuplexStream>>) -> (String, Value) {
    let mut line = String::new();
    reader.read_line(&mut line).await.expect("agent reads");
    let value: Value = serde_json::from_str(line.trim_end()).expect("client lines are JSON");
    let method = value["method"].as_str().unwrap_or_default().to_owned();
    (method, value)
}

/// A scripted agent: it answers `initialize`, then `session/new` with the id `s-42` when
/// `opens`, else with an error; an opened session's prompt ends its turn. Returns the methods
/// the client wrote, in order.
async fn script(
    reader: ReadHalf<DuplexStream>,
    mut writer: WriteHalf<DuplexStream>,
    opens: bool,
) -> Vec<String> {
    let mut reader = BufReader::new(reader);
    let (init, asked) = heard(&mut reader).await;
    let agent = json!({"protocolVersion": 1, "agentCapabilities": {}});
    answer(&mut writer, &asked, "result", &agent).await;
    let (new, asked) = heard(&mut reader).await;
    if !opens {
        let error = json!({"code": -32603, "message": "no session today"});
        answer(&mut writer, &asked, "error", &error).await;
        return vec![init, new];
    }
    let opened = json!({"sessionId": "s-42"});
    answer(&mut writer, &asked, "result", &opened).await;
    let (prompt, asked) = heard(&mut reader).await;
    let ended = json!({"stopReason": "end_turn"});
    answer(&mut writer, &asked, "result", &ended).await;
    vec![init, new, prompt]
}

/// Every beat of a session driven over a scripted agent, and the methods the client wrote.
async fn session(request: HarnessRequest, opens: bool) -> (Beats, Vec<String>) {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let (client_read, client_write) = tokio::io::split(ours);
    let (agent_read, agent_write) = tokio::io::split(theirs);
    let agent = tokio::spawn(script(agent_read, agent_write, opens));
    let mut stream = drive(client_read, client_write, request);
    let mut beats = Vec::new();
    while let Some(beat) = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
        beats.push(beat);
    }
    (beats, agent.await.expect("scripted agent"))
}

/// The ids of the sessions `beats` announced, in order.
fn announced(beats: &[Result<HarnessEvent, HarnessError>]) -> Vec<&str> {
    (beats.iter())
        .filter_map(|beat| match beat {
            Ok(HarnessEvent::SessionOpened { session }) => Some(session.session_id.as_str()),
            _ => None,
        })
        .collect()
}

/// An opened session is announced once, with the id the application answered, as the first
/// beat: before the chunks, the turn and the outcome its prompt brings.
#[tokio::test]
async fn an_opened_session_is_announced_once_before_its_prompt_brings_anything() {
    let request = HarnessRequest::new("hi", "/tmp").with_announced_session();
    let (beats, methods) = session(request, true).await;
    assert_eq!(methods, ["initialize", "session/new", "session/prompt"]);
    assert_eq!(announced(&beats), ["s-42"]);
    let Some(Ok(HarnessEvent::SessionOpened { session })) = beats.first() else {
        panic!("the announcement is the first beat: {beats:?}");
    };
    assert_eq!(
        session.record(),
        json!({"schema": "nika/harness-session@1", "session_id": "s-42"})
    );
    assert_eq!(
        session.agent_info,
        Some(AgentInfo::new(None, None)),
        "the session keeps how the application named itself on `initialize`: here, nothing"
    );
    assert!(
        matches!(beats.last(), Some(Ok(HarnessEvent::Completed { .. }))),
        "the turn completes after it: {beats:?}"
    );
}

/// A session the application refused to open is announced by nothing: the stream ends with
/// the refusal alone. A request that does not ask for the announcement gets none either.
#[tokio::test]
async fn a_session_that_never_opened_or_was_not_asked_for_is_not_announced() {
    let request = HarnessRequest::new("hi", "/tmp").with_announced_session();
    let (beats, methods) = session(request, false).await;
    assert_eq!(methods, ["initialize", "session/new"]);
    assert!(announced(&beats).is_empty(), "{beats:?}");
    assert!(
        matches!(beats.as_slice(), [Err(_)]),
        "the refusal alone: {beats:?}"
    );

    let (beats, methods) = session(HarnessRequest::new("hi", "/tmp"), true).await;
    assert_eq!(methods, ["initialize", "session/new", "session/prompt"]);
    assert!(announced(&beats).is_empty(), "{beats:?}");
    assert!(
        matches!(beats.last(), Some(Ok(HarnessEvent::Completed { .. }))),
        "{beats:?}"
    );
}
