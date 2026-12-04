// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The Antigravity row's session folder, end to end (spec 02 §Harness images · spec 17 §Harness
//! image folder reads): a scripted program answers the row's own probes, then speaks ACP and,
//! during its turn, writes files in `.gemini/antigravity-cli/brain/<session id>/` under the home
//! it was started with, a home of the test's own. The session reads that folder only for a task
//! that declares `images:`, only after turns that ran, and says what it found before any image
//! of it.
use super::*;
use futures_core::Stream as _;
use nika_kernel::ai::harness::{
    DeclaredImages, FolderReadState, HarnessEvent, HarnessFolderRead, HarnessImage, HarnessOutcome,
};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::Duration;

/// What the scripted server does: the id it gives its session, whether its turn reports its
/// counts (a turn it ran), and the files (`source`, `name`) it writes in its session folder
/// during the turn.
struct Plan<'a> {
    session_id: &'a str,
    counts: bool,
    files: Vec<(std::path::PathBuf, &'a str)>,
}

/// The registry's own Antigravity row, its program replaced by a scripted one in `dir` that
/// answers as Antigravity 1.5.22 does, follows `plan`, and logs each method it receives in
/// `dir/methods.log`; started under `home`.
fn seat(dir: &Path, home: &Path, plan: &Plan<'_>) -> SpawnedHarness {
    let program = dir.join("agy-scripted");
    let files = serde_json::to_string(
        &(plan.files.iter())
            .map(|(source, name)| (source.to_string_lossy().into_owned(), (*name).to_owned()))
            .collect::<Vec<_>>(),
    )
    .expect("files");
    let script = format!(
        r#"#!/usr/bin/env python3
import json, os, shutil, sys
args = sys.argv[1:]
if args == ["--version"]:
    print("1.5.22")
    sys.exit(0)
if args == ["acp", "--help"]:
    print("Start the Agent Client Protocol server", file=sys.stderr)
    sys.exit(0)
if args != ["acp"]:
    sys.exit(2)
SESSION = {session:?}
FILES = json.loads({files:?})
LOG = {log:?}
def send(obj):
    print(json.dumps(obj))
    sys.stdout.flush()
for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    with open(LOG, "a") as log:
        log.write(str(method) + "\n")
    if method == "initialize":
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"protocolVersion": 1,
              "agentInfo": {{"name": "Antigravity ACP Server", "version": "1.5.22"}},
              "agentCapabilities": {{}}}}}})
    elif method == "session/new":
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"sessionId": SESSION}}}})
    elif method == "session/prompt":
        folder = os.path.join(os.environ["HOME"], ".gemini", "antigravity-cli", "brain", SESSION)
        os.makedirs(folder, exist_ok=True)
        for source, name in FILES:
            shutil.copyfile(source, os.path.join(folder, name))
        send({{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": SESSION,
              "update": {{"sessionUpdate": "agent_message_chunk",
                          "content": {{"type": "text", "text": "Here is the boat."}}}}}}}})
        result = {{"stopReason": "end_turn"}}
        if {counts}:
            result["usage"] = {{"inputTokens": 10, "outputTokens": 2, "totalTokens": 12}}
        send({{"jsonrpc": "2.0", "id": req["id"], "result": result}})
    elif "id" in req:
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{}}}})
"#,
        session = plan.session_id,
        log = dir.join("methods.log").to_string_lossy(),
        counts = if plan.counts { "True" } else { "False" },
    );
    std::fs::write(&program, script).expect("script");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let rows = crate::registry::registry_with(&|_| None).expect("the table loads");
    let mut adapter = (rows.into_iter())
        .find(|row| row.adapter.id == "antigravity")
        .expect("the row ships")
        .adapter;
    adapter.command = program.to_string_lossy().into_owned();
    SpawnedHarness::new(adapter).with_home(home)
}

/// One beat of the session, as the test reads it.
#[derive(Debug)]
enum Seen {
    Folder(HarnessFolderRead),
    Image(Box<HarnessImage>),
    Completed(Box<HarnessOutcome>),
    Failed(HarnessError),
    Other,
}

/// Every beat of a session that asks `declared` of its images, in order, to its end.
async fn beats(seat: &SpawnedHarness, dir: &Path, declared: Option<DeclaredImages>) -> Vec<Seen> {
    let mut request = HarnessRequest::new("draw a red paper boat", dir);
    if let Some(declared) = declared {
        request = request.with_declared_images(declared);
    }
    let mut stream = match seat.run_agent(request).await {
        Ok(stream) => stream,
        Err(error) => return vec![Seen::Failed(error)],
    };
    let mut seen = Vec::new();
    loop {
        let beat = std::future::poll_fn(|cx| std::pin::Pin::new(&mut stream).poll_next(cx));
        let next = (tokio::time::timeout(Duration::from_secs(20), beat).await)
            .expect("the session moves long before its idle bound");
        seen.push(match next {
            None => return seen,
            Some(Err(error)) => Seen::Failed(error),
            Some(Ok(HarnessEvent::ImageFolderRead { read })) => Seen::Folder(*read),
            Some(Ok(HarnessEvent::ImageObserved { image })) => Seen::Image(image),
            Some(Ok(HarnessEvent::Completed { outcome })) => Seen::Completed(outcome),
            Some(Ok(_)) => Seen::Other,
        });
    }
}

/// The beats that matter here: the folder's record, the images, the end.
fn kept(seen: Vec<Seen>) -> Vec<Seen> {
    seen.into_iter()
        .filter(|beat| !matches!(beat, Seen::Other))
        .collect()
}

/// The methods the scripted server received.
fn methods(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("methods.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// A JPEG the turn drew in its session folder reaches the task: the read's record first (one
/// new entry, one image), then the image with its bytes as the file holds them, its type read
/// from them and its folder entry, then the turn's end.
#[tokio::test]
async fn a_jpeg_the_turn_drew_is_read_after_the_turn_and_announced_first() {
    let (dir, home) = (
        tempfile::tempdir().expect("dir"),
        tempfile::tempdir().expect("home"),
    );
    let source = dir.path().join("boat.jpg");
    let bytes = crate::session_folder::tests::jpeg(1);
    std::fs::write(&source, &bytes).expect("source");
    let plan = Plan {
        session_id: "s-agy",
        counts: true,
        files: vec![(source, "red_paper_boat.jpg")],
    };
    let seen = kept(
        beats(
            &seat(dir.path(), home.path(), &plan),
            dir.path(),
            Some(DeclaredImages::Save),
        )
        .await,
    );
    let [
        Seen::Folder(read),
        Seen::Image(image),
        Seen::Completed(outcome),
    ] = seen.as_slice()
    else {
        panic!("the record, the image, then the end: {seen:?}");
    };
    assert_eq!(
        read.record(),
        serde_json::json!({"schema": "nika/harness-image-folder@1", "seat": "antigravity",
            "state": "read", "listed": 1, "new_entries": 1, "stale": 0, "images": 1,
            "not_examined": 0, "skipped": [], "skipped_more": 0})
    );
    assert_eq!(image.data.as_deref(), Some(bytes.as_slice()));
    assert_eq!(image.mime_type.as_deref(), Some("image/jpeg"));
    let observation = image.observation();
    assert_eq!(observation["source"], "seat_session_folder");
    assert_eq!(observation["folder_entry"], "red_paper_boat.jpg");
    assert_eq!(observation["tool_call_id"], serde_json::Value::Null);
    assert_eq!(observation["reported_saved_path"], serde_json::Value::Null);
    assert_eq!(observation["file_verified"], true);
    assert_eq!(outcome.output, "Here is the boat.");
}

/// A turn the server ends as finished without counting it did not run: the folder is not
/// read, though the turn left a JPEG in it; the record says `turn_not_run` with every count 0,
/// and the turn's own failure follows.
#[tokio::test]
async fn an_unrun_turn_reads_no_folder() {
    let (dir, home) = (
        tempfile::tempdir().expect("dir"),
        tempfile::tempdir().expect("home"),
    );
    let source = dir.path().join("boat.jpg");
    std::fs::write(&source, crate::session_folder::tests::jpeg(2)).expect("source");
    let plan = Plan {
        session_id: "s-agy",
        counts: false,
        files: vec![(source, "boat.jpg")],
    };
    let seen = kept(
        beats(
            &seat(dir.path(), home.path(), &plan),
            dir.path(),
            Some(DeclaredImages::Save),
        )
        .await,
    );
    let [
        Seen::Folder(read),
        Seen::Failed(HarnessError::TurnFailed { .. }),
    ] = seen.as_slice()
    else {
        panic!("no image, the record, then the turn's own failure: {seen:?}");
    };
    assert_eq!(
        *read,
        HarnessFolderRead::unread("antigravity", FolderReadState::TurnNotRun)
    );
}

/// Under `save:`, a session id that is not one plain path component ends the session before
/// any prompt: the record says `session_id_refused`, the failure follows, and the server never
/// received a prompt. Without `save:` the turn runs, and the folder is not read.
#[tokio::test]
async fn a_session_id_that_names_no_folder_is_refused_before_the_prompt_under_save() {
    let (dir, home) = (
        tempfile::tempdir().expect("dir"),
        tempfile::tempdir().expect("home"),
    );
    let plan = Plan {
        session_id: "../x",
        counts: true,
        files: Vec::new(),
    };
    let seen = kept(
        beats(
            &seat(dir.path(), home.path(), &plan),
            dir.path(),
            Some(DeclaredImages::Save),
        )
        .await,
    );
    let [
        Seen::Folder(read),
        Seen::Failed(HarnessError::Refused { reason }),
    ] = seen.as_slice()
    else {
        panic!("the record, then the refusal: {seen:?}");
    };
    assert_eq!(
        *read,
        HarnessFolderRead::unread("antigravity", FolderReadState::SessionIdRefused)
    );
    assert!(reason.contains("no prompt was sent"), "{reason}");
    assert!(
        !methods(dir.path()).iter().any(|m| m == "session/prompt"),
        "no turn is spent: {:?}",
        methods(dir.path())
    );

    let (dir, home) = (
        tempfile::tempdir().expect("dir"),
        tempfile::tempdir().expect("home"),
    );
    let seen = kept(
        beats(
            &seat(dir.path(), home.path(), &plan),
            dir.path(),
            Some(DeclaredImages::Value),
        )
        .await,
    );
    let [Seen::Folder(read), Seen::Completed(_)] = seen.as_slice() else {
        panic!("the record once, then the turn's end: {seen:?}");
    };
    assert_eq!(read.state, FolderReadState::SessionIdRefused);
    assert!(methods(dir.path()).iter().any(|m| m == "session/prompt"));
}

/// A task that declares no `images:` reads no folder, and a row that names no session folder
/// (the Codex row among them) never opens one: no record, no image, though the turn drew one.
#[tokio::test]
async fn no_declaration_and_no_named_folder_read_nothing() {
    let (dir, home) = (
        tempfile::tempdir().expect("dir"),
        tempfile::tempdir().expect("home"),
    );
    let source = dir.path().join("boat.jpg");
    std::fs::write(&source, crate::session_folder::tests::jpeg(3)).expect("source");
    let plan = Plan {
        session_id: "s-agy",
        counts: true,
        files: vec![(source, "boat.jpg")],
    };
    let undeclared = kept(beats(&seat(dir.path(), home.path(), &plan), dir.path(), None).await);
    assert!(
        matches!(undeclared.as_slice(), [Seen::Completed(_)]),
        "{undeclared:?}"
    );

    let mut unnamed = seat(dir.path(), home.path(), &plan);
    unnamed.adapter.session_image_folder = None;
    let seen = kept(beats(&unnamed, dir.path(), Some(DeclaredImages::Save)).await);
    assert!(matches!(seen.as_slice(), [Seen::Completed(_)]), "{seen:?}");

    let rows = crate::registry::registry_with(&|_| None).expect("the table loads");
    let codex = (rows.into_iter())
        .find(|row| row.adapter.id == "codex")
        .expect("the row ships");
    let codex = SpawnedHarness::new(codex.adapter).with_home(home.path());
    assert_eq!(
        codex.session_folder(&[]),
        None,
        "the Codex row names no session folder: its sessions share where they save"
    );
}
