// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §Reference images on the verb: `vision:` rides a seat only. The runtime refuses
//! the engine's own loop first (`NIKA-INFER-006`, before any read); the verb keeps a caller
//! that skips the runtime from losing the images silently: its own loop refuses them before
//! any model call.

use std::sync::Arc;

use nika_error::traits::NikaErrorCode as _;
use nika_kernel::ai::harness::HarnessPromptImage;
use nika_kernel_mock::{MockProvider, MockToolDefinitionProvider, MockToolExecutor};

use super::*;

#[tokio::test]
async fn the_native_loop_refuses_vision_before_any_call() {
    let provider = Arc::new(MockProvider::new("mock"));
    let verb = AgentVerb::new(
        Arc::clone(&provider),
        Arc::new(nika_verb_invoke::InvokeVerb::new(Arc::new(
            MockToolExecutor::new(),
        ))),
        Arc::new(MockToolDefinitionProvider::new()),
        "mock/agent",
    );
    let mut input = AgentInput::new("describe the attached image");
    input.vision = vec![AgentVisionImage::new(
        HarnessPromptImage::new("image/png", "iVBORw0KGgo="),
        r#"{"schema":"nika/agent-vision-image@1","index":0}"#.to_owned(),
    )];
    let err = verb
        .run(input)
        .await
        .expect_err("the native loop refuses vision");
    assert!(
        matches!(&err, VerbAgentError::VisionRoute { detail }
            if detail.contains("protocol: acp") && detail.contains("nothing was sent")),
        "{err:?}"
    );
    assert_eq!(
        (err.spec_code(), err.is_transient()),
        ("NIKA-INFER-006".to_owned(), false),
        "the runtime's own code for this route, never transient"
    );
    assert!(provider.captured_requests().is_empty(), "no call was made");
}

/// The image's bytes are counted in a debug print, never printed.
#[test]
fn a_vision_image_never_prints_its_bytes() {
    let image = AgentVisionImage::new(
        HarnessPromptImage::new("image/png", "iVBORw0KGgoPLANTED"),
        "{}".to_owned(),
    );
    let printed = format!("{image:?}");
    assert!(!printed.contains("PLANTED"), "{printed}");
    assert!(printed.contains("18 base64 chars"), "{printed}");
}
