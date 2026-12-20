// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A named profile (`run.access.profile`, spec 01 §run) on a real process: the Antigravity row
//! launches its ACP server with `--agent <name>` after its own argv, the session records the
//! option and the name sent and reads none back, and every refusal comes before any process of
//! the seat starts, its probes included. A scripted program stands in for `agy`: it answers the
//! row's probes as Antigravity 1.5.23 does, appends each argv it is started with to a log and
//! each ACP method it is asked to another, and refuses `session/new` when the test leaves a
//! `refuse-session` marker in its folder.
use super::*;
use futures_core::Stream as _;
use nika_kernel::ai::harness::{HarnessEvent, HarnessOutcome};
use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

/// The registry's own row `id`, its program replaced by the scripted `agy` in `dir`, which
/// logs every argv it is started with to `dir/argv.log`, one JSON array per line, and every
/// ACP method it is asked to `dir/methods.log`, one per line.
fn seat(dir: &std::path::Path, id: &str) -> SpawnedHarness {
    let program = dir.join("agy-scripted");
    let log = dir.join("argv.log");
    let methods = dir.join("methods.log");
    let refuse = dir.join("refuse-session");
    let script = format!(
        r#"#!/usr/bin/env python3
import json, os, sys
args = sys.argv[1:]
with open({log:?}, "a") as log:
    log.write(json.dumps(args) + "\n")
if args == ["--version"]:
    print("1.5.23")
    sys.exit(0)
if args == ["acp", "--help"]:
    print("Start the Agent Client Protocol server", file=sys.stderr)
    sys.exit(0)
if args[:1] != ["acp"]:
    sys.exit(2)
def send(obj):
    print(json.dumps(obj))
    sys.stdout.flush()
for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    with open({methods:?}, "a") as asked:
        asked.write(str(method) + "\n")
    if method == "initialize":
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"protocolVersion": 1,
              "agentInfo": {{"name": "Antigravity ACP Server", "version": "1.5.23"}},
              "agentCapabilities": {{}}}}}})
    elif method == "session/new" and os.path.exists({refuse:?}):
        send({{"jsonrpc": "2.0", "id": req["id"],
              "error": {{"code": -32602, "message": "unknown agent"}}}})
    elif method == "session/new":
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"sessionId": "s-agy"}}}})
    elif method == "session/prompt":
        send({{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": "s-agy",
              "update": {{"sessionUpdate": "agent_message_chunk",
                          "content": {{"type": "text", "text": "ok"}}}}}}}})
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"stopReason": "end_turn",
              "usage": {{"inputTokens": 10, "outputTokens": 2, "totalTokens": 12}}}}}})
    elif "id" in req:
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{}}}})
"#,
        log = log.to_string_lossy(),
        methods = methods.to_string_lossy(),
        refuse = refuse.to_string_lossy(),
    );
    std::fs::write(&program, script).expect("script");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let rows = crate::registry::registry_with(&|_| None).expect("the table loads");
    let mut adapter = (rows.into_iter())
        .find(|row| row.adapter.id == id)
        .expect("the row ships")
        .adapter;
    adapter.command = program.to_string_lossy().into_owned();
    SpawnedHarness::new(adapter)
}

/// Every ACP method the scripted program was asked, in order.
fn asked(dir: &std::path::Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(dir.join("methods.log")) else {
        return Vec::new();
    };
    text.lines().map(str::to_owned).collect()
}

/// Every argv the scripted program was started with, in order.
fn launches(dir: &std::path::Path) -> Vec<Vec<String>> {
    let Ok(text) = std::fs::read_to_string(dir.join("argv.log")) else {
        return Vec::new();
    };
    text.lines()
        .map(|line| serde_json::from_str(line).expect("one JSON array per launch"))
        .collect()
}

/// The session read to its end: its completed outcome, or the error that ended it.
async fn ended(
    seat: &SpawnedHarness,
    request: HarnessRequest,
) -> Result<HarnessOutcome, HarnessError> {
    let mut stream = (seat.run_agent(request).await)?;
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

/// `agy acp --agent draw`: the option and the name follow the row's own argv as two
/// arguments, and the session records them as sent, with no profile read back.
#[tokio::test]
async fn a_named_profile_launches_the_antigravity_server_with_its_agent_option() {
    let dir = tempfile::tempdir().expect("dir");
    let request =
        HarnessRequest::new("p", dir.path()).with_requested_profile(Some("draw".to_owned()));
    let outcome = ended(&seat(dir.path(), "antigravity"), request)
        .await
        .expect("the turn ran");
    assert_eq!(outcome.output, "ok");
    let with_option: Vec<_> = (launches(dir.path()).into_iter())
        .filter(|argv| argv.iter().any(|arg| arg == "--agent"))
        .collect();
    assert_eq!(
        with_option,
        [["acp", "--agent", "draw"]],
        "the session's launch alone carries the option; the probes keep their own argv"
    );
    let selection = &outcome.selection;
    assert_eq!(selection.profile_option.as_deref(), Some("--agent"));
    assert_eq!(selection.transmitted_profile.as_deref(), Some("draw"));
    assert_eq!(
        selection.configured_profile, None,
        "the session reports no profile: requested, never confirmed"
    );
    assert_eq!(selection.configured_profile_source, None);
}

/// No profile asked: the bare `agy acp`, and no profile fact recorded.
#[tokio::test]
async fn no_profile_launches_the_bare_server_and_records_none() {
    let dir = tempfile::tempdir().expect("dir");
    let outcome = ended(
        &seat(dir.path(), "antigravity"),
        HarnessRequest::new("p", dir.path()),
    )
    .await
    .expect("the turn ran");
    assert!(
        launches(dir.path()).contains(&vec!["acp".to_owned()]),
        "the session ran the bare server: {:?}",
        launches(dir.path())
    );
    assert!(
        launches(dir.path())
            .iter()
            .all(|argv| !argv.contains(&"--agent".to_owned())),
        "no launch carries the option"
    );
    let selection = &outcome.selection;
    assert_eq!(selection.profile_option, None);
    assert_eq!(selection.transmitted_profile, None);
}

/// A name that is not kebab-case never reaches an argv: it refuses before any process of the
/// seat starts, probes included, so `--dangerously-skip-permissions` cannot ride the option.
#[tokio::test]
async fn a_name_that_is_not_kebab_case_refuses_before_any_process() {
    for name in ["--dangerously-skip-permissions", "Draw Agent", "draw\n", ""] {
        let dir = tempfile::tempdir().expect("dir");
        let request =
            HarnessRequest::new("p", dir.path()).with_requested_profile(Some(name.to_owned()));
        let Err(error) = seat(dir.path(), "antigravity").run_agent(request).await else {
            panic!("{name:?}: refused before the session");
        };
        assert!(
            matches!(&error, HarnessError::Selection { reason, .. } if reason.contains("kebab-case")),
            "{name:?}: a kebab-case refusal"
        );
        assert_eq!(launches(dir.path()), Vec::<Vec<String>>::new(), "{name:?}");
    }
}

/// A seat with no measured binding refuses a profile before any process, naming the seats
/// that run one: its default never runs in the profile's place.
#[tokio::test]
async fn a_seat_with_no_profile_binding_refuses_before_any_process() {
    let dir = tempfile::tempdir().expect("dir");
    let request =
        HarnessRequest::new("p", dir.path()).with_requested_profile(Some("draw".to_owned()));
    let Err(error) = seat(dir.path(), "codex").run_agent(request).await else {
        panic!("refused before the session");
    };
    let HarnessError::Selection { reason, .. } = &error else {
        panic!("a selection refusal");
    };
    assert_eq!(
        reason,
        "the seat `codex` runs no named profile, so `run.access.profile: draw` cannot be \
         honored; a named profile runs on antigravity (the seat was not started)"
    );
    assert_eq!(launches(dir.path()), Vec::<Vec<String>>::new());
}

/// An application that refuses the session it was launched for (a route that refuses an
/// undefined name, spec conformance `032`/`033`) fails the call before any prompt is sent: the
/// launch carried the name, and the session was asked to open and nothing after it.
#[tokio::test]
async fn a_session_refused_under_a_profile_fails_before_any_prompt() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("refuse-session"), "").expect("marker");
    let request =
        HarnessRequest::new("p", dir.path()).with_requested_profile(Some("draw".to_owned()));
    let outcome = ended(&seat(dir.path(), "antigravity"), request).await;
    assert!(outcome.is_err(), "the refused session fails the call");
    let asked = asked(dir.path());
    assert!(
        asked.iter().any(|method| method == "session/new"),
        "the session was asked to open"
    );
    assert!(
        asked.iter().all(|method| method != "session/prompt"),
        "zero prompts"
    );
    assert!(
        launches(dir.path()).contains(&vec![
            "acp".to_owned(),
            "--agent".to_owned(),
            "draw".to_owned()
        ]),
        "the launch carried the name"
    );
}

/// A one-shot completion runs its own audited launch, which carries no named profile: the
/// seat refuses the name before any process, naming the task shape that runs one.
#[tokio::test]
async fn a_one_shot_completion_refuses_a_named_profile_before_any_process() {
    let dir = tempfile::tempdir().expect("dir");
    let one_shot = (seat(dir.path(), "codex")
        .for_completion(crate::authoring::acp::Completion::Infer))
    .expect("the codex row has an audited one-shot");
    let request =
        HarnessRequest::new("p", dir.path()).with_requested_profile(Some("draw".to_owned()));
    let Err(HarnessError::Selection { reason, .. }) = one_shot.named_profile(&request) else {
        panic!("a selection refusal");
    };
    assert_eq!(
        reason,
        "a one-shot completion on the seat `codex` runs its own audited launch, so \
         `run.access.profile: draw` cannot be applied to it; run the task as `agent:` (the seat \
         was not started)"
    );
    assert_eq!(launches(dir.path()), Vec::<Vec<String>>::new());
}
