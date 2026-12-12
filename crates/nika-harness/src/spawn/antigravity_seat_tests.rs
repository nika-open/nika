// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The Antigravity row started as a real process, against a scripted program that answers the
//! row's own probes and then speaks ACP. The session the spawner opens knows which row it runs,
//! so a turn the server ends as finished without running it fails even when that server names
//! itself otherwise: the row admits a release on its version alone, and a later release may
//! rename the server.
use super::*;
use futures_core::Stream as _;
use nika_kernel::ai::harness::{HarnessEvent, HarnessOutcome, TurnFailureCategory};
use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

/// The registry's own Antigravity row, its program replaced by a scripted one in `dir`. That
/// program answers `--version` and `acp --help` as Antigravity 1.5.22 does, and under `acp`
/// it is a server named `name` that ends each prompt `end_turn` after one message, with
/// `usage` in its result only when `counts`.
fn seat(dir: &std::path::Path, name: &str, counts: bool) -> SpawnedHarness {
    let program = dir.join("agy-scripted");
    let script = format!(
        r#"#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args == ["--version"]:
    print("1.5.22")
    sys.exit(0)
if args == ["acp", "--help"]:
    print("Start the Agent Client Protocol server", file=sys.stderr)
    sys.exit(0)
if args != ["acp"]:
    sys.exit(2)
def send(obj):
    print(json.dumps(obj))
    sys.stdout.flush()
for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    if method == "initialize":
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"protocolVersion": 1,
              "agentInfo": {{"name": {name:?}, "version": "1.5.22"}},
              "agentCapabilities": {{}}}}}})
    elif method == "session/new":
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"sessionId": "s-agy"}}}})
    elif method == "session/prompt":
        send({{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": "s-agy",
              "update": {{"sessionUpdate": "agent_message_chunk",
                          "content": {{"type": "text", "text": "a notice"}}}}}}}})
        result = {{"stopReason": "end_turn"}}
        if {counts}:
            result["usage"] = {{"inputTokens": 10, "outputTokens": 2, "totalTokens": 12}}
        send({{"jsonrpc": "2.0", "id": req["id"], "result": result}})
    elif "id" in req:
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{}}}})
"#,
        counts = if counts { "True" } else { "False" },
    );
    std::fs::write(&program, script).expect("script");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let rows = crate::registry::registry_with(&|_| None).expect("the table loads");
    let mut adapter = (rows.into_iter())
        .find(|row| row.adapter.id == "antigravity")
        .expect("the row ships")
        .adapter;
    adapter.command = program.to_string_lossy().into_owned();
    SpawnedHarness::new(adapter)
}

/// The session read to its end: its completed outcome, or the error that ended it.
async fn ended(
    seat: &SpawnedHarness,
    dir: &std::path::Path,
) -> Result<HarnessOutcome, HarnessError> {
    let mut stream = (seat.run_agent(HarnessRequest::new("p", dir)).await)?;
    let mut outcome = None;
    loop {
        let beat = std::future::poll_fn(|cx| std::pin::Pin::new(&mut stream).poll_next(cx));
        let next = (tokio::time::timeout(Duration::from_secs(20), beat).await)
            .expect("the session moves long before its idle bound");
        match next {
            None => return Ok(outcome.expect("the session completed")),
            Some(Err(error)) => return Err(error),
            Some(Ok(HarnessEvent::Completed { outcome: done })) => outcome = Some(*done),
            Some(Ok(_)) => {}
        }
    }
}

/// The row is admitted on its version, so a server that names itself otherwise still opens
/// its session, and its unrun turn still fails: the session was told the row it runs.
#[tokio::test]
async fn a_renamed_server_on_the_antigravity_row_still_fails_its_unrun_turn() {
    for name in ["Antigravity Agent Server", "Antigravity ACP Server"] {
        let dir = tempfile::tempdir().expect("dir");
        let error = ended(&seat(dir.path(), name, false), dir.path())
            .await
            .expect_err("a turn that did not run is never an answer");
        let HarnessError::TurnFailed {
            category: TurnFailureCategory::Unknown,
            retry_offered: false,
            reason,
            ..
        } = error
        else {
            panic!("{name}: the turn fails as a failed turn, got {error:?}");
        };
        assert_eq!(
            reason,
            "the harness ended the turn as finished and counted no token for it, where a turn \
             it ran reports its counts, so the turn did not run; its text: \"a notice\"",
            "{name}"
        );
    }
}

/// The same row and the same renamed server, on a turn that counts its tokens: an answer.
#[tokio::test]
async fn a_counted_turn_on_the_antigravity_row_is_an_answer() {
    let dir = tempfile::tempdir().expect("dir");
    let outcome = ended(
        &seat(dir.path(), "Antigravity Agent Server", true),
        dir.path(),
    )
    .await
    .expect("the turn ran");
    assert_eq!(outcome.output, "a notice");
}
