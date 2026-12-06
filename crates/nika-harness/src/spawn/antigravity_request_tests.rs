// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! An Antigravity image request and the image the turn drew, end to end (spec 17 §Harness image
//! requests · §Harness image folder reads): a scripted program answers the row's own probes,
//! then speaks ACP and, during its turn, reports calls to its image subagent as Antigravity
//! 1.5.22 does, or to its image tool as 1.5.24 does in a session opened with an agent profile,
//! and writes a JPEG in its session folder under a home of the test's own. The image read from
//! the folder names the request when the attempt made exactly one, and none when it made none or
//! two; a tool call's references are judged against the directory the session was opened in.
use super::*;
use futures_core::Stream as _;
use nika_kernel::ai::harness::{DeclaredImages, HarnessEvent, HarnessImage, HarnessImageRequest};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::Duration;

/// The task's prompt; the briefs below are part of it.
const PROMPT: &str = "draw a red paper boat on a calm sea";

/// The registry's own Antigravity row, its program replaced by a scripted one in `dir`: during its
/// turn, for each `[id, brief]` of `calls` it calls its image subagent as Antigravity 1.5.22
/// does, and for each `[id, prompt, paths]` its image tool as 1.5.24 does, then copies `jpeg`
/// into its session folder; its turn reports its counts. Started under `home`.
fn seat(dir: &Path, home: &Path, calls: &[serde_json::Value], jpeg: &Path) -> SpawnedHarness {
    let program = dir.join("agy-scripted");
    let calls = serde_json::to_string(calls).expect("calls");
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
SESSION = "s-agy-request"
CALLS = json.loads({calls:?})
JPEG = {jpeg:?}
def send(obj):
    print(json.dumps(obj))
    sys.stdout.flush()
def update(fields):
    send({{"jsonrpc": "2.0", "method": "session/update",
          "params": {{"sessionId": SESSION, "update": fields}}}})
for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    if method == "initialize":
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"protocolVersion": 1,
              "agentInfo": {{"name": "Antigravity ACP Server", "version": "1.5.22"}},
              "agentCapabilities": {{}}}}}})
    elif method == "session/new":
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"sessionId": SESSION}}}})
    elif method == "session/prompt":
        for call in CALLS:
            call_id, brief = call[0], call[1]
            if len(call) > 2:
                update({{"sessionUpdate": "tool_call", "toolCallId": call_id,
                        "status": "in_progress", "kind": "other",
                        "title": "Run generate_image",
                        "rawInput": {{"AspectRatio": "1:1", "ImageName": "red_paper_boat",
                                     "ImagePaths": call[2], "Prompt": brief}}}})
            else:
                update({{"sessionUpdate": "tool_call", "toolCallId": call_id,
                        "name": "invoke_subagent", "args": {{}}, "status": "in_progress",
                        "kind": "other", "title": "Run invoke_subagent",
                        "rawInput": {{"Prompt": brief, "Role": "Image Generator",
                                     "TypeName": "image-generator"}}}})
            update({{"sessionUpdate": "tool_call_update", "toolCallId": call_id,
                    "status": "completed"}})
        folder = os.path.join(os.environ["HOME"], ".gemini", "antigravity-cli", "brain", SESSION)
        os.makedirs(folder, exist_ok=True)
        shutil.copyfile(JPEG, os.path.join(folder, "red_paper_boat.jpg"))
        update({{"sessionUpdate": "agent_message_chunk",
                "content": {{"type": "text", "text": "Here is the boat."}}}})
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{"stopReason": "end_turn",
              "usage": {{"inputTokens": 10, "outputTokens": 2, "totalTokens": 12}}}}}})
    elif "id" in req:
        send({{"jsonrpc": "2.0", "id": req["id"], "result": {{}}}})
"#,
        jpeg = jpeg.to_string_lossy(),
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
    Request(Box<HarnessImageRequest>),
    Folder,
    Image(Box<HarnessImage>),
    Completed,
    Failed(
        #[expect(dead_code, reason = "shown through `Debug` when an order check fails")]
        HarnessError,
    ),
    Other,
}

/// The beats that matter here, in order, to the session's end: the requests, the folder's
/// record, the images and the end, under `images: { save: }`.
async fn kept(seat: &SpawnedHarness, dir: &Path) -> Vec<Seen> {
    let request = HarnessRequest::new(PROMPT, dir).with_declared_images(DeclaredImages::Save);
    let mut stream = match seat.run_agent(request).await {
        Ok(stream) => stream,
        Err(error) => return vec![Seen::Failed(error)],
    };
    let mut seen = Vec::new();
    loop {
        let beat = std::future::poll_fn(|cx| std::pin::Pin::new(&mut stream).poll_next(cx));
        let next = (tokio::time::timeout(Duration::from_secs(20), beat).await)
            .expect("the session moves long before its idle bound");
        let kept = match next {
            None => return seen,
            Some(Err(error)) => Seen::Failed(error),
            Some(Ok(HarnessEvent::ImageRequestObserved { request })) => Seen::Request(request),
            Some(Ok(HarnessEvent::ImageFolderRead { .. })) => Seen::Folder,
            Some(Ok(HarnessEvent::ImageObserved { image })) => Seen::Image(image),
            Some(Ok(HarnessEvent::Completed { .. })) => Seen::Completed,
            Some(Ok(_)) => Seen::Other,
        };
        if !matches!(kept, Seen::Other) {
            seen.push(kept);
        }
    }
}

/// A session whose scripted turn calls the image subagent once per `(id, brief)` of `calls`
/// and draws one JPEG: its beats.
async fn session(calls: &[(&str, &str)]) -> Vec<Seen> {
    session_with(|_| {
        (calls.iter())
            .map(|(id, brief)| serde_json::json!([id, brief]))
            .collect()
    })
    .await
}

/// A session opened in a directory of its own, whose scripted turn makes the calls `calls`
/// names for that directory and draws one JPEG: its beats.
async fn session_with(calls: impl FnOnce(&Path) -> Vec<serde_json::Value>) -> Vec<Seen> {
    let (dir, home) = (
        tempfile::tempdir().expect("dir"),
        tempfile::tempdir().expect("home"),
    );
    let jpeg = dir.path().join("boat.jpg");
    std::fs::write(&jpeg, crate::session_folder::tests::jpeg(3)).expect("jpeg");
    let calls = calls(dir.path());
    kept(&seat(dir.path(), home.path(), &calls, &jpeg), dir.path()).await
}

/// The image's join key, in its observation.
fn joined(image: &HarnessImage) -> serde_json::Value {
    image.observation()["request_tool_call_id"].clone()
}

/// One image request in the attempt: its record comes first, with the brief, which is part of
/// the prompt sent; then the folder's record, and the image read from the folder names that
/// request's id (spec 17: `request_tool_call_id`). Without the join the image names none.
#[tokio::test]
async fn a_folder_image_names_the_one_request_its_attempt_made() {
    let seen = session(&[("call_boat", "a red paper boat")]).await;
    let [
        Seen::Request(request),
        Seen::Folder,
        Seen::Image(image),
        Seen::Completed,
    ] = seen.as_slice()
    else {
        panic!("the request, the folder's record, the image, then the end: {seen:?}");
    };
    assert_eq!(
        request.record(),
        serde_json::json!({"schema": "nika/harness-image-request-observation@3",
            "source": "harness_reported", "tool_call_id": "call_boat",
            "recognizer": "antigravity.image_subagent", "prompt_role": "subagent_brief",
            "prompt": "a red paper boat", "prompt_bytes": 16, "prompt_cut": false,
            "in_sent_prompt": true, "status": "completed", "verbatim": false,
            "matched_prefix_bytes": 0, "references": null, "references_more": null,
            "references_outside": null})
    );
    assert_eq!(joined(image), "call_boat");
    assert_eq!(
        image
            .folder
            .as_ref()
            .and_then(|folder| folder.request_tool_call_id.as_deref()),
        Some(request.tool_call_id())
    );
    assert_eq!(image.observation()["tool_call_id"], serde_json::Value::Null);
}

/// Two image requests in the attempt, or none: the image read from the folder names no
/// request, since which one drew it is not known; both requests keep their records.
#[tokio::test]
async fn a_folder_image_names_no_request_when_its_attempt_made_two_or_none() {
    let two = [("call_one", "a red paper boat"), ("call_two", "a calm sea")];
    let seen = session(&two).await;
    let [
        Seen::Request(first),
        Seen::Request(second),
        Seen::Folder,
        Seen::Image(image),
        Seen::Completed,
    ] = seen.as_slice()
    else {
        panic!("two requests, the folder's record, the image, then the end: {seen:?}");
    };
    assert_eq!(
        (first.tool_call_id(), second.tool_call_id()),
        ("call_one", "call_two")
    );
    assert_eq!(joined(image), serde_json::Value::Null);

    let seen = session(&[]).await;
    let [Seen::Folder, Seen::Image(image), Seen::Completed] = seen.as_slice() else {
        panic!("the folder's record, the image, then the end: {seen:?}");
    };
    assert_eq!(joined(image), serde_json::Value::Null);
}

/// Antigravity's own image tool call, as 1.5.24 reports it in a session opened with an agent
/// profile: its record keeps the prompt the agent gave the tool, role `tool_prompt`, and the
/// references its raw input lists, judged against the directory the session was opened in (an
/// absolute path in it and a relative one taken lexically are listed, one elsewhere is counted);
/// the image read from the folder names the call.
#[tokio::test]
async fn a_generate_image_call_keeps_its_prompt_and_its_session_references() {
    let seen = session_with(|dir| {
        let inside = dir.join("refs").join("boat.png");
        let paths = serde_json::json!([
            inside.to_string_lossy(),
            "style/../sea.png",
            "/elsewhere/palette.png"
        ]);
        vec![serde_json::json!(["call_tool", "a red paper boat", paths])]
    })
    .await;
    let [
        Seen::Request(request),
        Seen::Folder,
        Seen::Image(image),
        Seen::Completed,
    ] = seen.as_slice()
    else {
        panic!("the request, the folder's record, the image, then the end: {seen:?}");
    };
    let record = request.record();
    assert_eq!(
        (&record["recognizer"], &record["prompt_role"]),
        (
            &serde_json::json!("antigravity.generate_image"),
            &serde_json::json!("tool_prompt")
        )
    );
    assert_eq!(
        (
            &record["in_sent_prompt"],
            &record["verbatim"],
            &record["matched_prefix_bytes"]
        ),
        (
            &serde_json::json!(true),
            &serde_json::json!(false),
            &serde_json::json!(0)
        ),
        "inside the prompt's line, from no line's start"
    );
    assert_eq!(
        record["references"],
        serde_json::json!(["refs/boat.png", "sea.png"])
    );
    assert_eq!(
        (&record["references_more"], &record["references_outside"]),
        (&serde_json::json!(0), &serde_json::json!(1))
    );
    assert_eq!(joined(image), "call_tool");
}
