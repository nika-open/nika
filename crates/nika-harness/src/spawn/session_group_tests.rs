// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Every session child leads its own process group, ended however the session ends, against
//! keyless scripted adapters that fork a `sleep` grandchild (an npm wrapper forks the real
//! adapter): an agent session that completes, one the consumer's stop ends and one whose stream
//! is dropped mid-turn, and a one-shot that ends on its deadline. In each, the grandchild is
//! gone once the session's last beat is read or its stream is dropped, while the stream is
//! still held where it completes.
use super::*;
use crate::authoring::acp::{Completion, Deadline, Door, Progress};
use futures_core::Stream as _;
use nika_kernel::ai::harness::{HarnessEvent, HarnessOutcome, HarnessStop, HarnessStopReason};
use std::time::Duration;

/// A scripted agent. It forks a `sleep` grandchild and writes its pid to `grandchild.pid`,
/// appends every method it receives to `seen.log`, advertises the close, streams `partial` on
/// the prompt, and then, in `mode` `complete`, ends the turn; in `mode` `hang`, waits. On
/// `session/cancel` it streams one more chunk and ends the turn `cancelled`; it answers
/// `session/close`.
fn agent(dir: &std::path::Path, mode: &str) -> SpawnedHarness {
    let script = dir.join("agent.py");
    std::fs::write(
        &script,
        format!(
            r#"import json, subprocess, sys
kid = subprocess.Popen(["sleep", "600"])
open({pid:?}, "w").write(str(kid.pid))
def send(obj):
    print(json.dumps(obj))
    sys.stdout.flush()
def answer(req, result):
    send({{"jsonrpc": "2.0", "id": req["id"], "result": result}})
def chunk(text):
    send({{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": "s-group",
          "update": {{"sessionUpdate": "agent_message_chunk",
                      "content": {{"type": "text", "text": text}}}}}}}})
prompt = None
for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method", "<answer>")
    with open({seen:?}, "a") as log:
        log.write(method + "\n")
    if method == "initialize":
        answer(req, {{"protocolVersion": 1,
                     "agentInfo": {{"name": "scripted-acp", "version": "0.16.2"}},
                     "agentCapabilities": {{"sessionCapabilities": {{"close": {{}}}}}}}})
    elif method == "session/new":
        answer(req, {{"sessionId": "s-group"}})
    elif method == "session/prompt":
        prompt = req
        chunk("partial")
        if {mode:?} == "complete":
            answer(req, {{"stopReason": "end_turn"}})
    elif method == "session/cancel":
        chunk(" then stopped")
        answer(prompt, {{"stopReason": "cancelled"}})
    elif method == "session/close":
        answer(req, {{}})
"#,
            pid = dir.join("grandchild.pid").to_string_lossy(),
            seen = dir.join("seen.log").to_string_lossy(),
        ),
    )
    .expect("script");
    let row = HarnessAdapter::new("scripted-acp", "python3")
        .expect("id is fine")
        .with_args(vec![script.to_string_lossy().into_owned()])
        .with_handshake_probe()
        .with_version_pin(crate::probe::VersionPin::new((0, 16), 0));
    SpawnedHarness::new(row)
}

fn seen(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("seen.log"))
        .map(|log| log.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Whether the adapter's grandchild is gone, asked for up to two seconds.
async fn grandchild_ended(dir: &std::path::Path) -> bool {
    let pid: i32 = std::fs::read_to_string(dir.join("grandchild.pid"))
        .expect("the adapter wrote its grandchild's pid")
        .trim()
        .parse()
        .expect("a pid");
    let grandchild = rustix::process::Pid::from_raw(pid).expect("a positive pid");
    for _ in 0..40 {
        if rustix::process::test_kill_process(grandchild).is_err() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// The next beat, within a generous outer bound.
async fn beat(
    stream: &mut HarnessEventStream,
) -> Option<Result<HarnessEvent, nika_kernel::ai::harness::HarnessError>> {
    tokio::time::timeout(
        Duration::from_secs(20),
        std::future::poll_fn(|cx| std::pin::Pin::new(&mut *stream).poll_next(cx)),
    )
    .await
    .expect("the session moves long before its idle bound")
}

/// Read up to the terminal outcome, then the stream's end; return the outcome.
async fn to_the_end(stream: &mut HarnessEventStream) -> HarnessOutcome {
    let mut outcome = None;
    while let Some(next) = beat(stream).await {
        if let HarnessEvent::Completed { outcome: done } = next.expect("no session error") {
            outcome = Some(*done);
        }
    }
    outcome.expect("the session completed")
}

/// A completed agent session: its group is ended once its last beat is read, before the
/// consumer lets the stream go; the session was closed first.
#[tokio::test]
async fn a_completed_agent_session_ends_its_group() {
    let dir = tempfile::tempdir().expect("dir");
    let seat = agent(dir.path(), "complete");
    let mut stream =
        (seat.run_agent(HarnessRequest::new("p", dir.path())).await).expect("the session opens");
    let outcome = to_the_end(&mut stream).await;
    assert_eq!(outcome.output, "partial");
    assert_eq!(outcome.stop_reason, Some(HarnessStopReason::EndTurn));
    assert!(
        grandchild_ended(dir.path()).await,
        "the group outlived the completed session"
    );
    drop(stream);
    assert_eq!(
        seen(dir.path()),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/close"
        ]
    );
}

/// A stopped agent session: one cancel, the text before and after it, the agent's stop
/// reason, the close, and the group ended.
#[tokio::test]
async fn a_stopped_agent_session_ends_its_group() {
    let dir = tempfile::tempdir().expect("dir");
    let seat = agent(dir.path(), "hang");
    let stop = HarnessStop::new();
    let request = HarnessRequest::new("p", dir.path()).with_stop(stop.clone());
    let mut stream = (seat.run_agent(request).await).expect("the session opens");
    let first = beat(&mut stream).await;
    assert!(
        matches!(&first, Some(Ok(HarnessEvent::MessageChunk { text })) if text == "partial"),
        "{first:?}"
    );
    assert!(stop.request(), "the session serves the turn in flight");
    let outcome = to_the_end(&mut stream).await;
    assert_eq!(outcome.output, "partial then stopped");
    assert_eq!(outcome.stop_reason, Some(HarnessStopReason::Cancelled));
    assert!(
        grandchild_ended(dir.path()).await,
        "the group outlived the stopped session"
    );
    drop(stream);
    assert_eq!(
        seen(dir.path()),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/cancel",
            "session/close"
        ]
    );
}

/// A stream dropped mid-turn ends the group at once: nothing is cancelled or closed.
#[tokio::test]
async fn a_dropped_agent_session_ends_its_group() {
    let dir = tempfile::tempdir().expect("dir");
    let seat = agent(dir.path(), "hang");
    let mut stream =
        (seat.run_agent(HarnessRequest::new("p", dir.path())).await).expect("the session opens");
    let first = beat(&mut stream).await;
    assert!(
        matches!(&first, Some(Ok(HarnessEvent::MessageChunk { .. }))),
        "{first:?}"
    );
    drop(stream);
    assert!(
        grandchild_ended(dir.path()).await,
        "the group outlived the dropped session"
    );
    assert_eq!(
        seen(dir.path()),
        ["initialize", "session/new", "session/prompt"]
    );
}

/// A one-shot completion whose adapter answers `initialize` and nothing else ends on its
/// deadline: its group is ended once its last beat is read.
#[tokio::test]
async fn a_one_shot_ended_by_its_deadline_ends_its_group() {
    let dir = tempfile::tempdir().expect("dir");
    let script = dir.path().join("one_shot.py");
    std::fs::write(
        &script,
        format!(
            r#"import json, subprocess, sys
kid = subprocess.Popen(["sleep", "600"])
open({pid:?}, "w").write(str(kid.pid))
req = json.loads(sys.stdin.readline())
identity = {{"protocolVersion": 1,
            "agentInfo": {{"name": "@agentclientprotocol/claude-agent-acp", "version": "0.81.1"}}}}
print(json.dumps({{"jsonrpc": "2.0", "id": req["id"], "result": identity}}))
sys.stdout.flush()
sys.stdin.read()
"#,
            pid = dir.path().join("grandchild.pid").to_string_lossy(),
        ),
    )
    .expect("script");
    let row = HarnessAdapter::new("claude-code", "python3")
        .expect("id is fine")
        .with_args(vec![script.to_string_lossy().into_owned()])
        .with_identities(vec!["@agentclientprotocol/claude-agent-acp".to_owned()])
        .with_handshake_probe();
    let seat = SpawnedHarness::new(row)
        .for_completion(Completion::Authoring)
        .expect("an audited profile");
    let opened = seat
        .open(
            HarnessRequest::new("p", dir.path()),
            Deadline::start(Duration::from_millis(1500)),
            Progress::default(),
        )
        .await
        .expect("the adapter opens");
    let mut stream = opened.stream;
    let first = beat(&mut stream).await;
    assert!(
        matches!(&first, Some(Err(HarnessError::Session { reason })) if reason.contains("idle deadline")),
        "{first:?}"
    );
    assert!(beat(&mut stream).await.is_none(), "the session ended");
    assert!(
        grandchild_ended(dir.path()).await,
        "the group outlived the one-shot"
    );
}
