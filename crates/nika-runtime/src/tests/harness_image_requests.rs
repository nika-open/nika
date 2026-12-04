// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! D3 (spec 17 §Harness image requests · spec 02 §Harness images): what a seat said it asked
//! its image tool, the rows of the calls it reported and the paths those calls named are trace
//! evidence only. Under `images:`, saved or not, a task's `.output` holds the turn's message and
//! the images the engine took, never the request's text, a row's title, a path a row named or
//! the path the image call reported. The trace still holds each of them, so their absence from
//! the value is the law at work, not a run that never saw them.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use nika_kernel::ai::harness::{
    DynAgentBackend, HarnessError, HarnessEvent, HarnessEventStream, HarnessImage,
    HarnessImageRequest, HarnessOutcome, HarnessRequest, HarnessToolCall, ImageRequestRecognizer,
};
use nika_kernel::tool_executor::ToolResult;
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::Value;
use sha2::Digest as _;

use super::*;

/// The text the seat reported for its image call: the prompt as its image service rewrote it.
const REQUEST_TEXT: &str = "A crimson origami boat on a glassy sea, request-text-51c9";
/// The title of another call the turn reported.
const ROW_TITLE: &str = "rg boat --files row-title-3e1c";
/// A path that call named.
const ROW_PATH: &str = "/outside/rows/row-path-3e1c.txt";
/// The path the image call named and reported it saved its image at, never opened.
const REQUEST_PATH: &str = "/outside/generated/request-path-51c9.png";
/// The turn's last message: the task's `message`.
const MESSAGE: &str = "Here is the boat.";

/// A PNG header (1×1) and a tag.
fn png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0".to_vec();
    bytes.extend_from_slice(b"boat");
    bytes
}

/// A codex seat whose turn reports a search's row, the image's bytes with the path its call
/// reported, the image call's row and its request, then its message: the beats the client
/// sends for such a turn, in its order.
struct DrawingSeat;

impl DynAgentBackend for DrawingSeat {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let mut search = HarnessToolCall::new("cmd-1");
        search.set_title(ROW_TITLE);
        search.set_locations([ROW_PATH]);
        search.set_status("completed");
        let mut drawing = HarnessToolCall::new("ig_1");
        drawing.set_title("Image generation");
        drawing.set_locations([REQUEST_PATH]);
        drawing.set_status("completed");
        let codex = ImageRequestRecognizer::CodexImageGeneration;
        let mut request = HarnessImageRequest::new(&drawing, codex);
        request.set_prompt(REQUEST_TEXT, std::iter::empty());
        let bytes = png();
        let mut image = HarnessImage::new("ig_1");
        image.mime_type = Some("image/png".to_owned());
        image.received_bytes = u64::try_from(bytes.len()).ok();
        image.reported_saved_path = Some(REQUEST_PATH.to_owned());
        image.data = Some(bytes::Bytes::from(bytes));
        let events: Vec<Result<HarnessEvent, HarnessError>> = vec![
            Ok(HarnessEvent::ToolCallObserved {
                call: Box::new(search),
            }),
            Ok(HarnessEvent::ImageObserved {
                image: Box::new(image),
            }),
            Ok(HarnessEvent::ToolCallObserved {
                call: Box::new(drawing),
            }),
            Ok(HarnessEvent::ImageRequestObserved {
                request: Box::new(request),
            }),
            Ok(HarnessEvent::Completed {
                outcome: Box::new(HarnessOutcome::new(MESSAGE)),
            }),
        ];
        Box::pin(
            async move { Ok(Box::pin(futures_util::stream::iter(events)) as HarnessEventStream) },
        )
    }
}

/// One run of a task that draws on [`DrawingSeat`] under `images:`, with `save:` or without:
/// the outcome, the events, and the tool calls the save made.
async fn draw(save: bool) -> (RunOutcome, Vec<Event>, Vec<Value>) {
    let base =
        std::env::temp_dir().join(format!("nika-image-requests-{}-{save}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).expect("project");
    let mut tools = MockToolExecutor::new();
    if save {
        tools = tools.enqueue_ok(ToolResult::success("w", "./out/boat.png"));
    }
    let tools = Arc::new(tools);
    let invoke = Arc::new(InvokeVerb::new(Arc::clone(&tools)));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default().with_sandbox_root(base.clone()),
    )
    .with_harness_backend(Arc::new(DrawingSeat), "scripted-seat".into())
    .expect("seated");
    let (permits, images) = if save {
        (
            "permits:\n  fs:\n    write: [\"./out/**\"]\n",
            "      images:\n        save: \"./out/boat.png\"\n",
        )
    } else {
        ("permits: {}\n", "      images: {}\n")
    };
    let yaml = format!(
        "nika: image-requests\nmodel: mock/echo\n{permits}tasks:\n  draw:\n    agent:\n      \
         prompt: \"draw a paper boat\"\n{images}"
    );
    let wf = nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "save {save}: {report:?}");
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let calls = (tools.captured_calls().iter())
        .map(|call| serde_json::json!({"name": call.name, "input": call.input}))
        .collect();
    let _ = std::fs::remove_dir_all(&base);
    (outcome, sink.into_events(), calls)
}

/// Every string field of every frame, one per line: what the trace holds.
fn trace_text(events: &[Event]) -> String {
    (events.iter())
        .flat_map(|event| event.fields.iter())
        .filter_map(|field| match &field.value {
            FieldValue::String(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The task's `.output`, with `save:` and without, holds no request text, no row title, no path
/// a row named and no path the image call reported, nor does the task's terminal frame; the
/// trace holds each of them. The value is the message and the one image the engine took.
#[tokio::test]
async fn a_tasks_output_holds_no_image_request_row_text_or_reported_path() {
    let evidence = [
        ("the request's text", REQUEST_TEXT),
        ("a row's title", ROW_TITLE),
        ("a path a row named", ROW_PATH),
        ("the path the image call reported", REQUEST_PATH),
    ];
    for save in [false, true] {
        let (outcome, events, calls) = draw(save).await;
        let output = &outcome.records["draw"].output;
        let value = output.to_string();
        let completed = (events.iter())
            .filter(|e| e.kind == EventKind::TaskCompleted && e.str_field("task") == Some("draw"))
            .map(|e| trace_text(std::slice::from_ref(e)))
            .collect::<Vec<_>>()
            .join("\n");
        let trace = trace_text(&events);
        for (what, text) in evidence {
            assert!(!value.contains(text), "save {save}: `.output` holds {what}");
            assert!(
                !completed.contains(text),
                "save {save}: the terminal frame holds {what}"
            );
            assert!(trace.contains(text), "save {save}: the trace holds {what}");
        }
        assert!(outcome.ok, "save {save}: {events:?}");
        assert_eq!(output["message"], MESSAGE, "save {save}");
        let images = output["images"].as_array().expect("images");
        assert_eq!(images.len(), 1, "save {save}: {output}");
        let digest = format!("{:x}", sha2::Sha256::digest(png()));
        assert_eq!(images[0]["sha256"], digest, "save {save}");
        let written = calls.first().map(|call| call["input"]["path"].clone());
        if save {
            assert_eq!(
                written,
                Some(Value::from("./out/boat.png")),
                "the save's write"
            );
            assert_eq!(images[0]["path"], "./out/boat.png");
        } else {
            assert_eq!(written, None, "nothing is written");
            assert_eq!(images[0]["path"], Value::Null);
        }
    }
}
