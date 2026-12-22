// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Each run secret said across two messages of a seat's turn, at each character boundary inside
//! it, a tool call between the two: the line break Nika places between the messages stands
//! inside the secret, and every text the run keeps of the whole turn masks it whole. That is the
//! seat transcript of a completed task without and with `schema:`, the value its frame records
//! without one (the second message), the received text of the failure frame of a stopped turn,
//! and that text as a later task reads it.

use nika_kernel::tool_executor::ToolResult;

use super::*;

/// The canaries the sweep splits: one word, several words, a quote and a backslash, a line
/// feed of their own, characters of several bytes.
const CANARIES: [&str; 5] = [
    SECRET,
    PHRASE_CANARY,
    ESCAPE_CANARY,
    LINE_CANARY,
    WIDE_CANARY,
];

/// The splits the sweep runs: one per character boundary strictly inside each canary.
const SPLITS: usize = 95;

/// Each canary's splits: its head and its tail.
fn splits() -> Vec<(&'static str, &'static str)> {
    (CANARIES.iter())
        .flat_map(|canary| (canary.char_indices().skip(1)).map(|(at, _)| canary.split_at(at)))
        .collect()
}

/// A later task that writes what it reads of the failed task, which recovered by `skip`.
const LATER: &str = "    on_error: { skip: true }\n  later:\n    with: { received: \"${{ \
                     tasks.ask.error.details.partial_output }}\" }\n    invoke: { tool: \
                     \"nika:write\", args: { path: \"./out/received.txt\", content: \"${{ \
                     with.received }}\" } }\n";

/// The grant the later task's write needs, flow-style.
const WRITE_OUT: &str = "{ tools: [\"nika:write\"], fs: { write: [\"./out/**\"] } }";

/// The answer object of a task under [`SCHEMA`].
const OBJECT: &str = r#"{"title": "Anchoring", "tags": []}"#;

/// The kept text of every case: the secret masked whole, nothing else changed.
const KEPT: &str = "Before *** after.";

/// The turn of the split `(head, tail)`, ended `stop`: the head ends the first message, the tail
/// starts the second, a tool call between them; with `object`, the answer object follows a
/// second tool call.
fn said((head, tail): (&str, &str), stop: &str, object: bool) -> Answer {
    let mut frames = vec![
        text(&format!("Before {head}")),
        tool_call(),
        text(&format!("{tail} after.")),
    ];
    if object {
        frames.extend([tool_call(), text(OBJECT)]);
    }
    (frames, json!({ "stopReason": stop }))
}

/// What the later task wrote of the failed task's received text, in a run of the split.
async fn read_later(split: (&str, &str)) -> Option<Value> {
    let tools = MockToolExecutor::new().enqueue_ok(ToolResult::success("w", "./out/r.txt"));
    let config = (tools.clone(), RuntimeConfig::default());
    let (outcome, _) =
        run_seat_under(WRITE_OUT, LATER, config, said(split, "refusal", false)).await;
    let status = (
        outcome.records["ask"].status,
        outcome.records["later"].status,
    );
    assert_eq!(status, (TaskStatus::Skipped, TaskStatus::Success));
    let calls = tools.captured_calls();
    let write = calls.iter().find(|call| call.name == "nika:write")?;
    Some(write.input["content"].clone())
}

/// The received text of the failure frame of the task `ask`.
fn failure_frame_text(events: &[Event]) -> Option<String> {
    let outcome = terminal(events, EventKind::TaskFailed).str_field("outcome")?;
    let outcome: Value = serde_json::from_str(outcome).ok()?;
    let received = outcome.pointer("/payload/error/details/partial_output")?;
    received.as_str().map(str::to_owned)
}

/// Every split of every canary, through the real client, the run and its sink: each kept text of
/// the whole turn holds [`KEPT`] exactly, and the sweep runs every pinned split.
#[tokio::test]
async fn every_split_secret_is_masked_in_every_text_the_run_keeps() {
    assert_eq!(CANARIES.len(), 5, "the canaries");
    let mut ran = 0;
    for (n, split) in splits().into_iter().enumerate() {
        let (outcome, events) = run_seat("", said(split, "end_turn", false)).await;
        assert!(outcome.ok, "case {n}: completes");
        let done = terminal(&events, EventKind::TaskCompleted);
        assert_eq!(done.str_field("seat_transcript"), Some(KEPT), "case {n}");
        let settled: Value =
            serde_json::from_str(done.str_field("outcome").expect("an outcome")).expect("JSON");
        assert_eq!(
            settled["payload"]["value"],
            json!("*** after."),
            "case {n}: the value, whose head is the secret's tail"
        );

        let (outcome, events) = run_seat(SCHEMA, said(split, "end_turn", true)).await;
        assert!(outcome.ok, "case {n}: completes under a schema");
        assert_eq!(
            outcome.records["ask"].output,
            json!({"title": "Anchoring", "tags": []})
        );
        let done = terminal(&events, EventKind::TaskCompleted);
        let whole = format!("{KEPT}\n{OBJECT}");
        assert_eq!(
            done.str_field("seat_transcript"),
            Some(whole.as_str()),
            "case {n}"
        );

        let (outcome, events) = run_seat("", said(split, "refusal", false)).await;
        assert!(!outcome.ok, "case {n}: fails");
        assert_eq!(
            failure_frame_text(&events).as_deref(),
            Some(KEPT),
            "case {n}"
        );
        let error = outcome.records["ask"].error.clone().expect("a failure");
        assert_eq!(error.code, "NIKA-INFER-001", "case {n}");
        let received = (error.details.as_ref()).and_then(|d| d.get("partial_output"));
        assert_eq!(received, Some(&json!(KEPT)), "case {n}");

        assert_eq!(
            read_later(split).await,
            Some(json!(KEPT)),
            "case {n}: a later task"
        );
        ran += 1;
    }
    assert_eq!(ran, SPLITS, "the splits the sweep ran");
}

/// A turn of one message, no tool call, holding a run secret with the writer's own line feed
/// between two of its bytes: the completed frame carries the value as JSON text, where that line
/// feed is the escape `\n`, and masks the secret whole there. It records nothing a resume could
/// serve in its place.
#[tokio::test]
async fn a_secret_the_writer_broke_with_a_line_feed_is_masked_in_the_completed_frame() {
    let (head, tail) = SECRET.split_at(12);
    let frames = vec![text(&format!("Key: {head}\n{tail} loaded."))];
    let (outcome, events) = run_seat("", (frames, json!({ "stopReason": "end_turn" }))).await;
    assert!(outcome.ok, "the task completes");
    let done = terminal(&events, EventKind::TaskCompleted);
    let kept = json!({"cause": "normal", "class": "success",
        "payload": {"attempts": 1, "value": "Key: *** loaded."}});
    assert_eq!(done.str_field("outcome"), Some(kept.to_string().as_str()));
    for recorded in ["output", "def_hash", "input_hash"] {
        assert_eq!(done.str_field(recorded), None, "{recorded}");
    }
    assert_eq!(done.str_field("seat_transcript"), None);
}
