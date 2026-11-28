// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An `images: { save: }` task without `schema:` on a turn of three messages and two tool calls,
//! end to end on the real client: its `message` is the turn's last message, and a turn that
//! delivered no image fails `NIKA-AGENT-007` with every message of the turn kept.

use base64::Engine as _;
use nika_kernel::tool_executor::ToolResult;

use super::*;

/// The grant the save needs, flow-style.
const WRITE_OUT: &str = "{ fs: { write: [\"./out/**\"] } }";

/// The task's image request.
const SAVE: &str = "      images:\n        save: \"./out/boat.png\"\n";

/// A PNG header of one pixel.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0boat";

/// The turn's three messages.
const MESSAGES: [&str; 3] = [
    "I looked at the brief.",
    "Drawing it now.",
    "A paper boat on a pond.",
];

/// One image operation as codex-acp reports it: its start, then its result with the bytes.
fn image() -> [Value; 2] {
    let data = base64::engine::general_purpose::STANDARD.encode(PNG);
    [
        json!({"sessionUpdate":"tool_call","toolCallId":"ig-1","title":"Image generation",
            "status":"in_progress"}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"ig-1","status":"completed",
            "rawOutput":{"status":"completed","result":data},
            "content":[{"type":"content","content":{"type":"image","mimeType":"image/png",
            "data":data}}]}),
    ]
}

/// A project folder of the test's own, emptied, and the runtime configured over it (the room
/// received images are kept in).
fn project(name: &str) -> (std::path::PathBuf, RuntimeConfig) {
    let base = std::env::temp_dir().join(format!("nika-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).expect("the project folder");
    let config = RuntimeConfig::default().with_sandbox_root(base.clone());
    (base, config)
}

/// The turn: the first message, a read, the second, then `between` (the image, or another
/// tool call), then the last message.
fn three_messages(between: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut frames = vec![text(MESSAGES[0]), tool_call(), text(MESSAGES[1])];
    frames.extend(between);
    frames.push(text(MESSAGES[2]));
    frames
}

/// The image received: the task saves it, and its `message` is the last message.
#[tokio::test]
async fn an_image_task_without_a_schema_takes_the_last_message_as_its_message() {
    let tools = MockToolExecutor::new().enqueue_ok(ToolResult::success("w", "./out/boat.png"));
    let frames = three_messages(image());
    let answer = (frames, json!({"stopReason":"end_turn"}));
    let (base, config) = project("seat-image-message");
    let (outcome, events) = run_seat_under(WRITE_OUT, SAVE, (tools, config), answer).await;
    let _ = std::fs::remove_dir_all(&base);
    assert!(outcome.ok, "{events:?}");
    let output = &outcome.records["ask"].output;
    assert_eq!(output["message"], json!(MESSAGES[2]));
    assert_eq!(output["images"][0]["path"], json!("./out/boat.png"));
    let done = terminal(&events, EventKind::TaskCompleted);
    assert_eq!(
        done.str_field("seat_transcript"),
        Some(MESSAGES.join("\n").as_str())
    );
}

/// No image received: the task fails `NIKA-AGENT-007`, and its `partial_output` holds the turn's
/// whole text, every message on a line of its own.
#[tokio::test]
async fn an_image_task_that_got_no_image_keeps_every_message_of_its_turn() {
    let other = json!({"sessionUpdate":"tool_call","toolCallId":"t2","title":"List the folder",
        "kind":"read","status":"pending"});
    let frames = three_messages([other]);
    let answer = (frames, json!({"stopReason":"end_turn"}));
    let (base, config) = project("seat-no-image");
    let tools = (MockToolExecutor::new(), config);
    let (outcome, _) = run_seat_under(WRITE_OUT, SAVE, tools, answer).await;
    let _ = std::fs::remove_dir_all(&base);
    assert!(!outcome.ok, "no image, no success");
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(error.code, "NIKA-AGENT-007");
    let received = (error.details.as_ref()).and_then(|d| d.get("partial_output"));
    assert_eq!(received, Some(&json!(MESSAGES.join("\n"))));
}

/// Under `schema:`, a turn of one message that delivered no image: there is no transcript, so
/// `partial_output` holds the task's message, the object the schema validated, as JSON.
#[tokio::test]
async fn an_image_task_under_a_schema_that_got_no_image_keeps_its_validated_object() {
    let schema = "      schema: { type: object, required: [title], properties: { title: { type: \
                  string } } }\n";
    let frames = vec![text("Here it is: {\"title\": \"boat\"}")];
    let answer = (frames, json!({"stopReason":"end_turn"}));
    let (base, config) = project("seat-no-image-schema");
    let tools = (MockToolExecutor::new(), config);
    let (outcome, _) = run_seat_under(WRITE_OUT, &format!("{SAVE}{schema}"), tools, answer).await;
    let _ = std::fs::remove_dir_all(&base);
    let error = outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(error.code, "NIKA-AGENT-007");
    let received = (error.details.as_ref()).and_then(|d| d.get("partial_output"));
    assert_eq!(received, Some(&json!("{\"title\":\"boat\"}")));
}
