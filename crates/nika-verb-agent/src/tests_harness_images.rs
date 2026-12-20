// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §Harness images on the verb (B-D18) and a seat's `schema:` (D2): the images whose
//! bytes this session received become `.output.images`, written through `nika:write` under
//! `images.save`; a reported path is never one; a declared save with nothing received fails
//! `NIKA-AGENT-007`; the native loop refuses `images:`; a seat's final message is validated.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use base64::Engine as _;
use nika_error::traits::NikaErrorCode as _;
use nika_kernel::ai::harness::{
    AdapterReport, DeclaredImages, DynAgentBackend, FolderReadState, HarnessError, HarnessEvent,
    HarnessEventStream, HarnessFolderImage, HarnessFolderRead, HarnessImage, HarnessOutcome,
    HarnessRequest, HarnessStopReason, TokenUsage,
};
use nika_kernel::blob::{BlobError, BlobMetadata, BlobStoreDyn};
use nika_kernel::{ToolErrorMeta, ToolResult};
use nika_kernel_mock::{MockProvider, MockToolDefinitionProvider, MockToolExecutor};
use sha2::Digest as _;

use super::*;
use crate::harness_path::HarnessSeat;

/// A tape the seat plays back, and the requests it was asked.
struct Tape {
    tape: Mutex<Vec<HarnessEvent>>,
    asked: Mutex<Vec<HarnessRequest>>,
}

struct Playback(Vec<HarnessEvent>);

impl futures_core::Stream for Playback {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.0.is_empty() {
            Poll::Ready(None)
        } else {
            Poll::Ready(Some(Ok(self.0.remove(0))))
        }
    }
}

impl DynAgentBackend for Tape {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        self.asked.lock().unwrap().push(request);
        let tape = std::mem::take(&mut *self.tape.lock().unwrap());
        Box::pin(async move { Ok(Box::pin(Playback(tape)) as HarnessEventStream) })
    }
}

/// An in-memory image store answering every put.
#[derive(Default)]
struct Kept(Mutex<Vec<bytes::Bytes>>);

impl BlobStoreDyn for Kept {
    fn put(
        &self,
        data: bytes::Bytes,
        mime_type: &str,
    ) -> impl Future<Output = Result<BlobMetadata, BlobError>> + Send {
        let meta = BlobMetadata::new("blake3:kept", mime_type, data.len() as u64);
        self.0.lock().unwrap().push(data);
        std::future::ready(Ok(meta))
    }
    fn get(&self, hash: &str) -> impl Future<Output = Result<bytes::Bytes, BlobError>> + Send {
        let hash = hash.to_owned();
        std::future::ready(Err(BlobError::NotFound { hash }))
    }
    fn exists(&self, _: &str) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }
    fn stat(&self, hash: &str) -> impl Future<Output = Result<BlobMetadata, BlobError>> + Send {
        let hash = hash.to_owned();
        std::future::ready(Err(BlobError::NotFound { hash }))
    }
    fn delete(&self, hash: &str) -> impl Future<Output = Result<(), BlobError>> + Send {
        let hash = hash.to_owned();
        std::future::ready(Err(BlobError::NotFound { hash }))
    }
}

/// A recording observer.
#[derive(Default)]
struct Seen(Mutex<Vec<AgentEvent>>);

impl AgentObserver for Seen {
    fn on_event(&self, event: &AgentEvent) {
        let mut log = self.0.lock().unwrap();
        AgentEvent::record_into(&mut log, event);
    }
}

/// A whole baseline JPEG, 5×7, whose scan holds `seed`.
fn jpeg(seed: u8) -> bytes::Bytes {
    let mut bytes = [0xFF_u8, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46].to_vec();
    bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x07, 0x00, 0x05]);
    bytes.extend_from_slice(&[0x01, 0x01, 0x11, 0x00]);
    bytes.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
    bytes.extend_from_slice(&[0x12, seed, 0xFF, 0x00, 0x34, 0xFF, 0xD9]);
    bytes.into()
}

/// What the read of the seat's session folder found: `images` images, or nothing for `state`.
fn folder_read(state: FolderReadState, images: usize) -> HarnessEvent {
    let mut read = HarnessFolderRead::unread("antigravity", state);
    if state == FolderReadState::Read {
        (read.listed, read.new_entries, read.images) = (images, images, images);
    }
    HarnessEvent::ImageFolderRead {
        read: Box::new(read),
    }
}

/// Image `index` the client read from the seat's session folder, as it reports one: its bytes,
/// their type and digest, its entry, and a key that is no call's id.
fn from_folder(index: usize, bytes: &bytes::Bytes) -> HarnessEvent {
    let mut image = HarnessImage::new(format!("\u{0}session-folder-image-{index}"));
    image.data = Some(bytes.clone());
    image.received_bytes = Some(bytes.len() as u64);
    image.mime_type = nika_types::media::sniff(bytes).map(|info| info.image_type.mime().to_owned());
    image.sha256 = Some(sha(bytes));
    let entry = format!("boat-{index}.jpg");
    image.folder = Some(HarnessFolderImage::new(
        "antigravity",
        &entry,
        1_764_700_000_000,
    ));
    HarnessEvent::ImageObserved {
        image: Box::new(image),
    }
}

/// A 2×3 PNG header and a tail: enough for the media bound and the dimensions.
fn png(tail: &[u8]) -> bytes::Bytes {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.extend_from_slice(&2_u32.to_be_bytes());
    bytes.extend_from_slice(&3_u32.to_be_bytes());
    bytes.extend_from_slice(tail);
    bytes.into()
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", sha2::Sha256::digest(bytes))
}

/// An image received on the session: bytes, MIME and their digest, as the client reports them.
fn received(id: &str, bytes: &bytes::Bytes) -> HarnessEvent {
    let mut image = HarnessImage::new(id);
    image.data = Some(bytes.clone());
    image.received_bytes = Some(bytes.len() as u64);
    image.mime_type = Some("image/png".to_owned());
    image.sha256 = Some(sha(bytes));
    image.reported_saved_path = Some("/Users/someone/.codex/generated_images/other/x.png".into());
    HarnessEvent::ImageObserved {
        image: Box::new(image),
    }
}

/// An image the harness only REPORTED (a path, no bytes).
fn reported(id: &str) -> HarnessEvent {
    let mut image = HarnessImage::new(id);
    image.reported_saved_path = Some("/Users/someone/.codex/generated_images/x.png".into());
    HarnessEvent::ImageObserved {
        image: Box::new(image),
    }
}

fn completed(text: &str) -> HarnessEvent {
    HarnessEvent::Completed {
        outcome: Box::new(HarnessOutcome::new(text)),
    }
}

type Verb = AgentVerb<MockProvider, MockToolExecutor, MockToolDefinitionProvider>;

/// A seated verb over `tape`, its images kept, its tools the recording mock.
fn seated(
    tape: Vec<HarnessEvent>,
    tools: MockToolExecutor,
) -> (Verb, Arc<Tape>, Arc<MockToolExecutor>) {
    let backend = Arc::new(Tape {
        tape: Mutex::new(tape),
        asked: Mutex::new(Vec::new()),
    });
    let tools = Arc::new(tools);
    let verb = AgentVerb::new(
        Arc::new(MockProvider::new("mock")),
        Arc::new(nika_verb_invoke::InvokeVerb::new(Arc::clone(&tools))),
        Arc::new(MockToolDefinitionProvider::new()),
        "openai/gpt-6-luna",
    )
    .with_harness_seat(HarnessSeat::new(backend.clone(), "/tmp"))
    .with_harness_image_store(Arc::new(Kept::default()));
    (verb, backend, tools)
}

fn saving(path: &str) -> AgentInput {
    let mut input = AgentInput::new("draw the banner");
    input.images = Some(AgentImages::new(Some(path.to_owned())));
    input
}

/// B-D18 · the received bytes are the value and the file: `nika:write` gets exactly those
/// bytes at the declared path (then `-2` for the second), the value carries their digest, size
/// and header dimensions, and each observation settles with its `saved_path`.
#[tokio::test]
async fn received_images_become_the_value_and_are_written_where_declared() {
    let (first, second) = (png(b"first"), png(b"second"));
    let (verb, _, tools) = seated(
        vec![
            received("ig-1", &first),
            received("ig-2", &second),
            completed("here is your banner"),
        ],
        MockToolExecutor::new()
            .enqueue_ok(ToolResult::success("w1", "./out/banner.png"))
            .enqueue_ok(ToolResult::success("w2", "./out/banner-2.png")),
    );
    let seen = Seen::default();
    let out = verb
        .run_observed(saving("./out/banner.png"), &seen)
        .await
        .expect("delivered");
    let AgentValue::Structured(value) = &out.output else {
        panic!("{:?}", out.output);
    };
    assert_eq!(value["message"], "here is your banner");
    let images = value["images"].as_array().expect("images");
    assert_eq!(images.len(), 2);
    for (index, (bytes, path)) in [
        (&first, "./out/banner.png"),
        (&second, "./out/banner-2.png"),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            images[index],
            serde_json::json!({"index": index, "path": path, "sha256": sha(bytes),
                "size_bytes": bytes.len(), "mime_type": "image/png", "width": 2, "height": 3})
        );
    }
    let calls = tools.captured_calls();
    assert_eq!(calls.len(), 2, "one write per received image, nothing else");
    for (call, (bytes, path)) in calls.iter().zip([
        (&first, "./out/banner.png"),
        (&second, "./out/banner-2.png"),
    ]) {
        assert_eq!(call.name, "nika:write");
        assert_eq!(call.input["path"], path);
        assert_eq!(call.input["overwrite"], true);
        let written = base64::engine::general_purpose::STANDARD
            .decode(
                call.input["content"]["bytes_base64"]
                    .as_str()
                    .expect("bytes"),
            )
            .expect("base64");
        assert_eq!(
            written,
            bytes.as_ref(),
            "the very bytes received, never a reported path"
        );
    }
    let log = seen.0.lock().unwrap();
    let saved: Vec<(Option<String>, Option<String>)> = log
        .iter()
        .filter_map(AgentEvent::harness_image)
        .map(|image| {
            let observation = image.observation();
            (
                observation["saved_path"].as_str().map(str::to_owned),
                observation["received_sha256"].as_str().map(str::to_owned),
            )
        })
        .collect();
    assert_eq!(
        saved,
        [
            (Some("./out/banner.png".to_owned()), Some(sha(&first))),
            (Some("./out/banner-2.png".to_owned()), Some(sha(&second))),
        ],
        "each observation settles with where its bytes were written"
    );
}

/// The value without `save:`: listed, digested, never written.
#[tokio::test]
async fn without_save_the_images_are_a_value_only() {
    let bytes = png(b"only");
    let (verb, _, tools) = seated(
        vec![received("ig-1", &bytes), completed("done")],
        MockToolExecutor::new(),
    );
    let mut input = AgentInput::new("draw");
    input.images = Some(AgentImages::new(None));
    let out = verb.run(input).await.expect("delivered");
    let AgentValue::Structured(value) = &out.output else {
        panic!("{:?}", out.output);
    };
    assert_eq!(value["images"][0]["path"], serde_json::Value::Null);
    assert_eq!(value["images"][0]["sha256"], sha(&bytes));
    assert!(tools.captured_calls().is_empty(), "nothing is written");
}

/// B-D18 · a path the harness reported is never opened, listed or saved: with nothing
/// received, a declared save fails NIKA-AGENT-007 — and no write is ever attempted.
#[tokio::test]
async fn a_reported_path_alone_is_never_saved_and_the_task_fails_agent_007() {
    let (verb, _, tools) = seated(
        vec![
            reported("ig-1"),
            completed("saved to ~/.codex/generated_images/x.png"),
        ],
        MockToolExecutor::new(),
    );
    let err = verb
        .run(saving("./out/banner.png"))
        .await
        .expect_err("nothing received");
    assert_eq!(err.spec_code(), "NIKA-AGENT-007");
    assert!(
        matches!(&err, VerbAgentError::NoImage { reported: 1, partial_output, .. }
            if partial_output.contains("generated_images")),
        "{err:?}"
    );
    assert!(
        tools.captured_calls().is_empty(),
        "the reported path is never a source"
    );
}

/// A save whose draw calls drew nothing fails NIKA-AGENT-007 naming why: the run's draw words
/// reach the failure through `deliver_images`, after the bytes the harness never sent.
#[tokio::test]
async fn a_save_whose_draws_drew_nothing_names_why() {
    let (verb, _, tools) = seated(Vec::new(), MockToolExecutor::new());
    let output = crate::AgentOutput::new(
        crate::AgentValue::Text("no boat".to_owned()),
        nika_kernel::runtime::agent::AgentStopReason::Completed,
        1,
        0,
    );
    let mut run = crate::harness_images::HarnessRun::new(output, Vec::new(), 0);
    run.draws = Some(
        "the engine's image tool drew nothing for 1 call(s): the image model's provider \
         failed; nothing was drawn (NIKA-BUILTIN-IMAGE_GENERATE-003)"
            .to_owned(),
    );
    let request = AgentImages::new(Some("./out/boat.png".to_owned()));
    let err = verb
        .deliver_images(&request, None, run, &crate::NoopObserver)
        .await
        .expect_err("nothing was drawn");
    assert_eq!(err.spec_code(), "NIKA-AGENT-007");
    let said = err.to_string();
    assert!(
        said.ends_with("(NIKA-BUILTIN-IMAGE_GENERATE-003)"),
        "{said}"
    );
    assert!(
        matches!(&err, VerbAgentError::NoImage { draws: Some(_), .. }),
        "{err:?}"
    );
    assert!(tools.captured_calls().is_empty(), "nothing is written");
}

/// A turn that completed and reported its counts, whose declared save then fails
/// NIKA-AGENT-007: the seat was asked, so the failure keeps what the adapter reported
/// (`AgentEvent::HarnessTurnFailed`), once.
#[tokio::test]
async fn a_save_that_fails_after_the_turn_keeps_what_the_turn_reported() {
    let mut outcome = HarnessOutcome::new("saved to ~/.codex/generated_images/x.png")
        .with_stop_reason(HarnessStopReason::EndTurn);
    outcome.usage = Some(TokenUsage::new(12, 5));
    outcome.usage_source = Some(AdapterReport::PromptResult);
    let turn = HarnessEvent::Completed {
        outcome: Box::new(outcome),
    };
    let (verb, _, _) = seated(vec![reported("ig-1"), turn], MockToolExecutor::new());
    let seen = Seen::default();
    let err = verb
        .run_observed(saving("./out/banner.png"), &seen)
        .await
        .expect_err("nothing received");
    assert_eq!(err.spec_code(), "NIKA-AGENT-007");
    let mut seat = SeatReport::new();
    seat.stop_reason = Some("end_turn".to_owned());
    seat.usage_source = Some("adapter_prompt_result");
    let failed: Vec<AgentEvent> = (seen.0.lock().unwrap().iter())
        .filter(|event| matches!(event, AgentEvent::HarnessTurnFailed { .. }))
        .cloned()
        .collect();
    assert_eq!(
        failed,
        [AgentEvent::HarnessTurnFailed {
            usage: Some(TokenUsage::new(12, 5)),
            seat: Box::new(seat),
            model_reported: None,
            model_reported_source: None,
        }]
    );
}

/// The boundary speaks first: a save outside `permits.fs.write` is the write builtin's own
/// NIKA-SEC-004, never fed anywhere and never a success.
#[tokio::test]
async fn a_save_the_boundary_refuses_fails_with_its_code() {
    let bytes = png(b"x");
    let refusal = ToolResult::error("w1", "path outside permits.fs.write")
        .with_error_meta(ToolErrorMeta::new(Some("NIKA-SEC-004".to_owned()), false));
    let (verb, _, _) = seated(
        vec![received("ig-1", &bytes), completed("done")],
        MockToolExecutor::new().enqueue_ok(refusal),
    );
    let err = verb
        .run(saving("../outside.png"))
        .await
        .expect_err("refused");
    assert_eq!(err.spec_code(), "NIKA-SEC-004");
    assert!(
        matches!(err, VerbAgentError::SecurityBoundary { .. }),
        "{err:?}"
    );
}

/// Spec 02 §Harness images · every path is judged before any byte: a grant that holds the
/// first image and not its `-2` sibling refuses the delivery with NIKA-SEC-004, and the first
/// image is never written either.
#[tokio::test]
async fn a_second_image_outside_the_grant_refuses_before_the_first_is_written() {
    let (verb, _, tools) = seated(
        vec![
            received("ig-1", &png(b"first")),
            received("ig-2", &png(b"second")),
            completed("two banners"),
        ],
        MockToolExecutor::new(),
    );
    let mut input = saving("./out/banner.png");
    let mut permits = nika_schema::types::Permits::new();
    permits.fs = Some(nika_schema::types::FsPermits::new(
        Vec::new(),
        vec!["./out/banner.png".to_owned()],
    ));
    input.permits = Some(permits);
    let err = verb.run(input).await.expect_err("no room for banner-2.png");
    assert_eq!(err.spec_code(), "NIKA-SEC-004");
    assert!(
        matches!(&err, VerbAgentError::SecurityBoundary { tool, .. } if tool == "nika:write"),
        "{err:?}"
    );
    assert!(
        tools.captured_calls().is_empty(),
        "nothing is written when any path is outside"
    );
}

/// Spec 02 §Harness images · a save names at most four files (the path, then `-2` to `-4`, the
/// paths every check judged): a turn that delivers a fifth image fails `NIKA-AGENT-007` before
/// any write, the code of this law on every seat (the ACP client counts no images). The writer
/// keeps its own cap.
#[tokio::test]
async fn a_fifth_received_image_refuses_the_save_before_any_write() {
    let mut tape: Vec<HarnessEvent> = (1..=5)
        .map(|n| received(&format!("ig-{n}"), &png(format!("image {n}").as_bytes())))
        .collect();
    tape.push(completed("five banners"));
    let (verb, _, tools) = seated(tape, MockToolExecutor::new());
    let err = verb
        .run(saving("./out/banner.png"))
        .await
        .expect_err("a save names at most four files");
    assert_eq!(err.spec_code(), "NIKA-AGENT-007");
    assert!(
        matches!(&err, VerbAgentError::ImageDelivery { reason, partial_output, .. }
            if reason.contains("delivered 5 images") && reason.contains("nothing was written")
                && partial_output.contains("five banners")),
        "{err:?}"
    );
    assert!(
        tools.captured_calls().is_empty(),
        "no image is written, the first four included: {:?}",
        tools.captured_calls()
    );
}

/// Spec 02 §Harness images · without `save:` no law counts the images: five images the session
/// delivered are all the task's, in the order they came, and nothing is written. Only a save
/// refuses a fifth (above), so the count is judged in one place, the same on every seat.
#[tokio::test]
async fn without_save_a_fifth_received_image_is_the_tasks_too() {
    let images: Vec<bytes::Bytes> = (1..=5)
        .map(|n| png(format!("image {n}").as_bytes()))
        .collect();
    let mut tape: Vec<HarnessEvent> = (images.iter().enumerate())
        .map(|(n, bytes)| received(&format!("ig-{n}"), bytes))
        .collect();
    tape.push(completed("five banners"));
    let (verb, _, tools) = seated(tape, MockToolExecutor::new());
    let mut input = AgentInput::new("draw five banners");
    input.images = Some(AgentImages::new(None));
    let out = verb.run(input).await.expect("no save, no count");
    let AgentValue::Structured(value) = &out.output else {
        panic!("{:?}", out.output);
    };
    let digests: Vec<&serde_json::Value> = (value["images"].as_array().expect("a list").iter())
        .map(|image| &image["sha256"])
        .collect();
    let expected: Vec<serde_json::Value> = (images.iter())
        .map(|bytes| serde_json::Value::String(sha(bytes)))
        .collect();
    assert_eq!(digests, expected.iter().collect::<Vec<_>>());
    assert!(tools.captured_calls().is_empty(), "nothing is written");
}

/// `images:` is a seat's field: the engine's own loop refuses it before any model call.
#[tokio::test]
async fn the_native_loop_refuses_images_before_any_call() {
    let provider = Arc::new(MockProvider::new("mock"));
    let verb = AgentVerb::new(
        Arc::clone(&provider),
        Arc::new(nika_verb_invoke::InvokeVerb::new(Arc::new(
            MockToolExecutor::new(),
        ))),
        Arc::new(MockToolDefinitionProvider::new()),
        "mock/agent",
    );
    let err = verb
        .run(saving("./out/a.png"))
        .await
        .expect_err("native refuses images");
    assert!(
        matches!(&err, VerbAgentError::InvalidParam { param: "images", detail }
            if detail.contains("nika:image_generate")),
        "{err:?}"
    );
    assert!(provider.captured_requests().is_empty(), "no call was made");
}

/// D2 · a seat's `schema:`: the prompt carries it, the final message is validated, the value
/// is the object (and the `images` message under `images:`).
#[tokio::test]
async fn a_seat_schema_is_validated_on_the_final_message() {
    let bytes = png(b"s");
    let (verb, backend, _) = seated(
        vec![
            received("ig-1", &bytes),
            completed("Done!\n```json\n{\"caption\": \"a calm sea\"}\n```"),
        ],
        MockToolExecutor::new(),
    );
    let mut input = AgentInput::new("draw and caption");
    input.schema = Some(
        serde_json::json!({"type": "object", "required": ["caption"],
        "properties": {"caption": {"type": "string"}}}),
    );
    input.images = Some(AgentImages::new(None));
    let out = verb.run(input).await.expect("validated");
    let AgentValue::Structured(value) = &out.output else {
        panic!("{:?}", out.output);
    };
    assert_eq!(
        value["message"],
        serde_json::json!({"caption": "a calm sea"})
    );
    {
        let asked = backend.asked.lock().unwrap();
        assert!(
            asked[0].prompt.starts_with("draw and caption")
                && asked[0]
                    .prompt
                    .contains("ONLY a JSON value that satisfies this JSON Schema"),
            "{}",
            asked[0].prompt
        );
    }

    let (verb, _, _) = seated(vec![completed("no json at all")], MockToolExecutor::new());
    let mut input = AgentInput::new("caption");
    input.schema = Some(serde_json::json!({"type": "object"}));
    let err = verb.run(input).await.expect_err("never valid");
    assert_eq!(err.spec_code(), "NIKA-INFER-002");
    assert!(err.to_string().contains("without a repair turn"), "{err}");
}

/// Spec 02 §Harness images · a JPEG the seat's session folder gave is an image of the task like
/// any other: written with its bytes as read at a `.jpg` path, its type and size read from the
/// bytes, stored under its own type, and journaled after the read's record, with no call's
/// image activity (it came with no call). The request said the task declares a save.
#[tokio::test]
async fn a_folder_jpeg_is_saved_with_the_type_its_bytes_hold() {
    let bytes = jpeg(1);
    let (verb, backend, tools) = seated(
        vec![
            folder_read(FolderReadState::Read, 1),
            from_folder(1, &bytes),
            completed("Here is the boat."),
        ],
        MockToolExecutor::new().enqueue_ok(ToolResult::success("w1", "./out/boat.jpg")),
    );
    let seen = Seen::default();
    let out = verb
        .run_observed(saving("./out/boat.jpg"), &seen)
        .await
        .expect("delivered");
    assert_eq!(
        backend.asked.lock().unwrap()[0].declared_images,
        Some(DeclaredImages::Save)
    );
    let AgentValue::Structured(value) = &out.output else {
        panic!("{:?}", out.output);
    };
    assert_eq!(
        value["images"],
        serde_json::json!([{"index": 0, "path": "./out/boat.jpg", "sha256": sha(&bytes),
            "size_bytes": bytes.len(), "mime_type": "image/jpeg", "width": 5, "height": 7}])
    );
    let calls = tools.captured_calls();
    let [call] = calls.as_slice() else {
        panic!("one write: {calls:?}");
    };
    let written = base64::engine::general_purpose::STANDARD
        .decode(
            call.input["content"]["bytes_base64"]
                .as_str()
                .expect("bytes"),
        )
        .expect("base64");
    assert_eq!(
        written,
        bytes.as_ref(),
        "the bytes as read, never converted"
    );
    let log = seen.0.lock().unwrap();
    let folder_at = (log.iter())
        .position(|event| matches!(event, AgentEvent::HarnessImageFolderRead { .. }))
        .expect("the read's record");
    let image_at = (log.iter())
        .position(|event| event.harness_image().is_some())
        .expect("the image");
    assert!(folder_at < image_at, "the record before the image");
    assert!(
        !log.iter()
            .any(|event| matches!(event, AgentEvent::HarnessImageActivity { .. })),
        "a folder image came with no call"
    );
    let observation = log[image_at].harness_image().expect("image").observation();
    assert_eq!(observation["source"], "seat_session_folder");
    assert_eq!(observation["folder_entry"], "boat-1.jpg");
    assert_eq!(observation["blob"]["mime_type"], "image/jpeg");
    assert_eq!(observation["saved_path"], "./out/boat.jpg");
}

/// Spec 02 §Harness images · a JPEG under a `.png` save is refused `NIKA-INFER-006` before any
/// write: the bytes are never converted and nothing is written.
#[tokio::test]
async fn a_folder_jpeg_under_a_png_path_is_refused_before_any_write() {
    let (verb, _, tools) = seated(
        vec![
            folder_read(FolderReadState::Read, 1),
            from_folder(1, &jpeg(1)),
            completed("Here is the boat."),
        ],
        MockToolExecutor::new(),
    );
    let err = verb
        .run(saving("./out/boat.png"))
        .await
        .expect_err("a JPEG is no PNG");
    assert_eq!(err.spec_code(), "NIKA-INFER-006");
    assert!(
        matches!(&err, VerbAgentError::ImageType { path, named: "image/png",
            found: Some("image/jpeg"), .. } if path == "./out/boat.png"),
        "{err:?}"
    );
    assert_eq!(
        VerbAgentError::details_of(&err),
        Some(serde_json::json!({"partial_output": "Here is the boat."})),
        "the turn ran: its text is kept"
    );
    assert!(tools.captured_calls().is_empty(), "nothing is written");
}

/// Spec 02 §Harness images · five images from the folder under `save:` fail `NIKA-AGENT-007`
/// before any write, the type law never reached.
#[tokio::test]
async fn five_folder_images_refuse_the_save_before_the_type_is_judged() {
    let mut tape = vec![folder_read(FolderReadState::Read, 5)];
    tape.extend((1..=5).map(|n| from_folder(n, &jpeg(u8::try_from(n).unwrap()))));
    tape.push(completed("five boats"));
    let (verb, _, tools) = seated(tape, MockToolExecutor::new());
    let err = verb
        .run(saving("./out/boat.png"))
        .await
        .expect_err("a save names at most four files");
    assert_eq!(err.spec_code(), "NIKA-AGENT-007");
    assert!(
        matches!(&err, VerbAgentError::ImageDelivery { .. }),
        "{err:?}"
    );
    assert!(tools.captured_calls().is_empty());
}

/// Spec 02 §Harness images · under `save:`, a session id that names no folder fails
/// `NIKA-AGENT-007` on the read's record, which is journaled; without `save:` the record is
/// journaled and the task completes with no image.
#[tokio::test]
async fn a_refused_session_id_fails_a_save_and_only_journals_without_one() {
    let (verb, _, tools) = seated(
        vec![folder_read(FolderReadState::SessionIdRefused, 0)],
        MockToolExecutor::new(),
    );
    let seen = Seen::default();
    let err = verb
        .run_observed(saving("./out/boat.jpg"), &seen)
        .await
        .expect_err("no folder to read");
    assert_eq!(err.spec_code(), "NIKA-AGENT-007");
    assert!(
        matches!(&err, VerbAgentError::ImageDelivery { reason, .. }
            if reason.contains("not one plain path component")
                && reason.contains("no prompt was sent")),
        "{err:?}"
    );
    assert!(tools.captured_calls().is_empty());
    let refused = |event: &AgentEvent| {
        matches!(event, AgentEvent::HarnessImageFolderRead { read }
            if read.state == FolderReadState::SessionIdRefused)
    };
    assert!(seen.0.lock().unwrap().iter().any(refused), "journaled");

    let (verb, backend, _) = seated(
        vec![
            folder_read(FolderReadState::SessionIdRefused, 0),
            completed("Here is the boat."),
        ],
        MockToolExecutor::new(),
    );
    let mut input = AgentInput::new("draw");
    input.images = Some(AgentImages::new(None));
    let out = verb.run(input).await.expect("a value without images");
    assert_eq!(
        backend.asked.lock().unwrap()[0].declared_images,
        Some(DeclaredImages::Value)
    );
    let AgentValue::Structured(value) = &out.output else {
        panic!("{:?}", out.output);
    };
    assert_eq!(value["images"], serde_json::json!([]));
}

/// A task the access plan routes to a seat by its id (spec 01 §A task's own route) is delivered
/// like any seat's: a draw its image tool refused opens the failed save with that cause, and the
/// seat it names ran the turn.
#[tokio::test]
async fn a_named_seats_refused_draw_opens_the_failed_save_with_its_cause() {
    let quota = "Encountered error in tool execution: image generation quota exceeded, try again \
                 later: transport error (ResourceExhausted, HTTP 429): You have exhausted your \
                 capacity on this model. Your quota will reset after 3h19m2s.";
    let backend = Arc::new(Tape {
        tape: Mutex::new(vec![completed(quota)]),
        asked: Mutex::new(Vec::new()),
    });
    let tools = Arc::new(MockToolExecutor::new());
    let verb: Verb = AgentVerb::new(
        Arc::new(MockProvider::new("mock")),
        Arc::new(nika_verb_invoke::InvokeVerb::new(Arc::clone(&tools))),
        Arc::new(MockToolDefinitionProvider::new()),
        "openai/gpt-6-luna",
    )
    .with_named_harness_seat("antigravity", HarnessSeat::new(backend.clone(), "/tmp"))
    .with_harness_image_store(Arc::new(Kept::default()));
    let mut input = saving("./out/boat.png");
    input.seat = Some("antigravity".to_owned());
    let err = verb.run(input).await.expect_err("no image");
    assert_eq!(err.spec_code(), "NIKA-AGENT-007");
    assert!(
        err.to_string().starts_with(
            "its image tool refused to draw: the seat's image quota is spent (HTTP 429), and the \
             seat says it resets after 3h19m2s (its own estimate; a draw may pass sooner). Nothing \
             was saved: the task declares `images: { save: }`"
        ),
        "{err}"
    );
    let asked = backend.asked.lock().unwrap().len();
    assert_eq!(asked, 1, "the named seat ran the turn");
    assert!(tools.captured_calls().is_empty(), "nothing was written");
}

/// Spec 02 §Harness images · a save with no image says why the folder gave none.
#[tokio::test]
async fn a_save_with_no_folder_image_names_the_folder_state() {
    let (verb, _, _) = seated(
        vec![
            folder_read(FolderReadState::Absent, 0),
            completed("I could not draw it."),
        ],
        MockToolExecutor::new(),
    );
    let err = verb
        .run(saving("./out/boat.jpg"))
        .await
        .expect_err("no image");
    assert_eq!(err.spec_code(), "NIKA-AGENT-007");
    assert!(
        err.to_string()
            .ends_with("by design); its session folder was absent after the turns"),
        "{err}"
    );
}
