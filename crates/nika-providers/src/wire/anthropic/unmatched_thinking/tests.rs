// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]

//! What Anthropic receives when it refuses a thinking block whose conversation changed, and when
//! it refuses anything else.

use std::sync::Arc;

use nika_kernel::ai::provider::{
    ContentBlock, InferEvent, InferRequest, Message, ProviderInferDyn as _, ProviderStreamDyn as _,
    Role, ToolDef,
};
use nika_kernel::http::{HttpError, HttpPostDyn, HttpResponse, HttpStreamResponse};
use nika_kernel::secret::Secret;
use nika_types::cost::Cost;

use super::*;
use crate::test_support::{Answer, FakeHttp, collect, resolved_with};

/// The error as the page « Fix a thinking block bound to a different conversation » prints it.
const BOUND: &str = r#"{"type":"error","error":{"type":"invalid_request_error","message":"messages.1.content.0: Invalid `signature` in `thinking` block. The block is bound to a different conversation. Remove the block, or set `thinking.block_binding.prefix_mismatch_behavior` to \"drop_block\"."}}"#;
/// Another refusal of the same status, on a thinking block too.
const TAMPERED: &str = r#"{"type":"error","error":{"type":"invalid_request_error","message":"messages.1.content.0: Invalid `signature` in `thinking` block"}}"#;
const NEVER: Answer<'static> = (200, "{}", &[]);

fn answered(model: &str) -> String {
    json!({
        "id": "msg_2", "model": model, "stop_reason": "end_turn",
        "content": [{"type": "text", "text": "{\"n\":2}"}],
        "usage": {"input_tokens": 30, "output_tokens": 5}
    })
    .to_string()
}

/// The typed re-ask of a final `agent:` answer: the signed thinking of an earlier turn goes back,
/// and the tools it was signed with are gone.
fn re_ask() -> InferRequest {
    let signed = json!({"type": "thinking", "thinking": "", "signature": "sig"});
    let turn = vec![
        ContentBlock::Thinking {
            text: String::new(),
        },
        ContentBlock::Reasoning {
            wire: "anthropic".into(),
            state: signed,
        },
        ContentBlock::Text { text: "2".into() },
    ];
    let mut request = InferRequest::new(
        "m",
        vec![
            Message::text(Role::User, "count"),
            Message::new(Role::Assistant, turn),
            Message::text(Role::User, "as JSON"),
        ],
    );
    request.max_tokens = Some(512);
    request
}

fn with_thinking(thinking: Value) -> InferRequest {
    let mut request = re_ask();
    request.extra.params.insert("thinking".into(), thinking);
    request
}

/// The body and the beta header of each request `fake` received.
fn received(fake: &FakeHttp) -> Vec<(Value, Option<String>)> {
    (fake.captured().iter())
        .map(|request| {
            let body = request.body.as_deref().expect("a body");
            (
                serde_json::from_slice(body).expect("json"),
                request.headers.get("anthropic-beta").cloned(),
            )
        })
        .collect()
}

/// The status and the words of the provider's own error.
fn refused_with(error: &ProviderError) -> (u16, String) {
    match error.unobserved() {
        ProviderError::HttpResponse { details } => (
            details.status(),
            details.message().unwrap_or_default().to_owned(),
        ),
        other => panic!("expected the API's error, got {other:?}"),
    }
}

/// Whatever the model, the answer decides: the refused request leaves once more, unchanged but
/// for the setting and its header, the call ends, and its report counts both requests without
/// making the charge unknown.
#[tokio::test]
async fn a_request_refused_for_its_earlier_thinking_is_sent_once_more_without_it() {
    for model in [
        "claude-opus-5-6",
        "claude-sonnet-5-6",
        "claude-opus-5-5",
        "claude-sonnet-5-5",
        "claude-next-9",
    ] {
        let reply = answered(model);
        let fake = FakeHttp::with_sequence(&[(400, BOUND, &[]), (200, &reply, &[]), NEVER]);
        let rp = resolved_with(&fake, &format!("anthropic/{model}"), "sk-ant-test");
        let (response, report) = rp.infer_reported(re_ask()).await.expect("answered");

        let sent = received(&fake);
        let [(first, no_beta), (second, beta)] = sent.as_slice() else {
            panic!("{model}: two requests, never three");
        };
        assert!(first.get("thinking").is_none(), "{model}: {first}");
        assert_eq!(*no_beta, None, "{model}");
        assert_eq!(
            beta.as_deref(),
            Some("thinking-binding-controls-2026-08-01")
        );
        let mut expected = first.clone();
        expected["thinking"] = json!({"type": "adaptive",
            "block_binding": {"prefix_mismatch_behavior": "drop_block"}});
        assert_eq!(*second, expected, "{model}: the same request otherwise");
        assert_eq!(second["messages"][1]["content"][0]["signature"], "sig");
        let wired = fake.captured();
        assert_eq!(wired[1].url, wired[0].url);
        assert_eq!(wired[1].timeout, wired[0].timeout);
        assert_eq!(
            wired[1].headers.get("x-api-key"),
            wired[0].headers.get("x-api-key")
        );

        assert!(matches!(&response.content[0], ContentBlock::Text { text } if text == "{\"n\":2}"));
        let carried = response
            .reasoning_wire
            .expect("read from the answered request");
        assert_eq!(carried.thinking.as_deref(), Some("adaptive"), "{model}");
        assert_eq!(
            (report.attempts, &report.statuses[..]),
            (2, &[400][..]),
            "{model}"
        );
        assert_eq!(report.inference_calls.len(), 1, "{model}: one charge");
        assert_eq!(
            report.summary().as_deref(),
            Some("retried 1× on HTTP 400 (waited 0.0 s)")
        );
    }
}

/// A conversation nothing changed keeps today's single request: no setting, no beta header.
#[tokio::test]
async fn a_request_anthropic_takes_is_sent_once_as_before() {
    for model in ["claude-opus-5-6", "claude-sonnet-5-6", "claude-sonnet-5-5"] {
        let reply = answered(model);
        let fake = FakeHttp::with_sequence(&[(200, &reply, &[]), NEVER]);
        let rp = resolved_with(&fake, &format!("anthropic/{model}"), "sk-ant-test");
        let mut turn = re_ask();
        turn.tools = vec![ToolDef::new("nika:read", "read", json!({"type": "object"}))];
        let (_, report) = rp.infer_reported(turn).await.expect("answered");
        let sent = received(&fake);
        let [(body, beta)] = sent.as_slice() else {
            panic!("{model}: one request");
        };
        assert!(body.get("thinking").is_none(), "{model}: {body}");
        assert_eq!(*beta, None, "{model}");
        assert_eq!((report.attempts, report.retried()), (1, false), "{model}");
    }
}

/// Any other refusal is the caller's, at the first answer: another 400, or the phrase under
/// another status.
#[tokio::test]
async fn any_other_refusal_ends_the_call_at_the_first_answer() {
    for (status, body) in [(400, TAMPERED), (400, "{}"), (403, BOUND), (500, BOUND)] {
        let fake = FakeHttp::with_sequence(&[(status, body, &[]), NEVER]);
        let rp = resolved_with(&fake, "anthropic/claude-sonnet-5-6", "sk-ant-test");
        let error = rp.infer(re_ask()).await.expect_err("refused");
        assert_eq!(refused_with(&error).0, status);
        assert_eq!(fake.captured().len(), 1, "{status} {body}");

        let fake = FakeHttp::with_refusals_then_stream(
            &[(status, body, &[])],
            200,
            "data: {\"type\":\"message_stop\"}\n\n",
            64,
        );
        let rp = resolved_with(&fake, "anthropic/claude-sonnet-5-6", "sk-ant-test");
        let Err(error) = rp.infer_stream(re_ask()).await else {
            panic!("the open is refused");
        };
        assert_eq!(refused_with(&error).0, status);
        assert_eq!(fake.captured().len(), 1, "streamed {status} {body}");
    }
}

/// A second refusal is the API's error, never a third request, whatever it says.
#[tokio::test]
async fn a_second_refusal_is_the_error_never_a_third_request() {
    for (second, says) in [
        (BOUND, "different conversation"),
        (TAMPERED, "Invalid `signature`"),
    ] {
        let fake = FakeHttp::with_sequence(&[(400, BOUND, &[]), (400, second, &[]), NEVER]);
        let rp = resolved_with(&fake, "anthropic/claude-opus-5-6", "sk-ant-test");
        let (error, report) = rp.infer_reported(re_ask()).await.expect_err("refused");
        let (status, words) = refused_with(&error);
        assert!(status == 400 && words.contains(says), "{status} {words}");
        assert_eq!(fake.captured().len(), 2);
        assert_eq!((report.attempts, &report.statuses[..]), (2, &[400][..]));

        let refusals: [Answer<'_>; 2] = [(400, BOUND, &[]), (400, second, &[])];
        let fake = FakeHttp::with_refusals_then_stream(&refusals, 200, "", 64);
        let rp = resolved_with(&fake, "anthropic/claude-opus-5-6", "sk-ant-test");
        let Err(error) = rp.infer_stream(re_ask()).await else {
            panic!("the open is refused twice");
        };
        assert!(refused_with(&error).1.contains(says), "{error}");
        assert_eq!(fake.captured().len(), 2);
    }
}

/// The streamed call: both requests are sent before the caller holds a stream, and the stream is
/// the second answer's alone, event for event.
#[tokio::test]
async fn a_streamed_request_is_sent_once_more_before_any_event() {
    let sse = concat!(
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_s\",\"usage\":{\"input_tokens\":7}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"deux\"}}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    for model in ["claude-sonnet-5-6", "claude-opus-5-5"] {
        let model = format!("anthropic/{model}");
        let plain = FakeHttp::with_stream(200, sse, 11);
        let rp = resolved_with(&plain, &model, "sk-ant-test");
        let alone = collect(rp.infer_stream(re_ask()).await.expect("opens")).await;

        let fake = FakeHttp::with_refusals_then_stream(&[(400, BOUND, &[])], 200, sse, 11);
        let rp = resolved_with(&fake, &model, "sk-ant-test");
        let stream = rp
            .infer_stream(re_ask())
            .await
            .expect("opens on the second answer");
        let sent = received(&fake);
        let [(first, no_beta), (second, beta)] = sent.as_slice() else {
            panic!("{model}: two requests, before the stream is read");
        };
        assert!(
            first.get("thinking").is_none() && no_beta.is_none(),
            "{first}"
        );
        assert_eq!(first["stream"], true);
        assert_eq!(beta.as_deref(), Some(BLOCK_BINDING_BETA));
        assert_eq!(
            second["thinking"]["block_binding"]["prefix_mismatch_behavior"],
            "drop_block"
        );
        let events = collect(stream).await;
        let texts: Vec<&str> = (events.iter())
            .filter_map(|event| match event {
                Ok(InferEvent::Delta { text }) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["deux"], "{model}");
        assert_eq!(format!("{events:?}"), format!("{alone:?}"), "{model}");
        assert_eq!(fake.captured().len(), 2, "{model}: reading sends nothing");
    }
}

/// The setting rides the author's own adaptive thinking; it is never sent beside another type,
/// where the API refuses it, nor over a `block_binding` the author wrote.
#[tokio::test]
async fn the_authors_thinking_decides_whether_the_request_is_sent_again() {
    let shown = with_thinking(json!({"type": "adaptive", "display": "summarized"}));
    let reply = answered("claude-sonnet-5-6");
    let fake = FakeHttp::with_sequence(&[(400, BOUND, &[]), (200, &reply, &[])]);
    let rp = resolved_with(&fake, "anthropic/claude-sonnet-5-6", "sk-ant-test");
    rp.infer(shown).await.expect("answered");
    assert_eq!(
        received(&fake)[1].0["thinking"],
        json!({"type": "adaptive", "display": "summarized",
            "block_binding": {"prefix_mismatch_behavior": "drop_block"}})
    );
    for thinking in [
        json!({"type": "disabled"}),
        json!({"type": "between_tools"}),
        json!({"type": "enabled", "budget_tokens": 1024}),
        json!({"type": "adaptive", "block_binding": {"prefix_mismatch_behavior": "error"}}),
    ] {
        let fake = FakeHttp::with_sequence(&[(400, BOUND, &[]), NEVER]);
        // A model the catalogue does not know, whose controls are never refused beforehand.
        let rp = resolved_with(&fake, "anthropic/claude-next-9", "sk-ant-test");
        let error = (rp.infer(with_thinking(thinking.clone())).await).expect_err("refused");
        assert!(refused_with(&error).1.contains(BOUND_ELSEWHERE), "{error}");
        let sent = received(&fake);
        let [(body, beta)] = sent.as_slice() else {
            panic!("{thinking}: one request");
        };
        assert_eq!((&body["thinking"], beta), (&thinking, &None));
    }
}

/// An operator-pointed endpoint answers for itself: its refusal is the caller's.
#[tokio::test]
async fn a_gateways_refusal_is_never_answered() {
    let fake = FakeHttp::with_sequence(&[(400, BOUND, &[]), NEVER]);
    let config = crate::ProvidersConfig::new()
        .with_key("anthropic", Secret::new("sk-ant-test"))
        .with_base_url("anthropic", "https://gateway.example/v1/messages");
    let gateway = crate::ProviderRegistry::new(Arc::clone(&fake), config)
        .resolve("anthropic/claude-sonnet-5-6")
        .expect("resolves");
    let error = gateway.infer(re_ask()).await.expect_err("refused");
    assert!(refused_with(&error).1.contains(BOUND_ELSEWHERE), "{error}");
    assert_eq!(fake.captured().len(), 1);
}

/// `FakeHttp` as an allowance needs it: a client that never sends one post twice.
struct SingleAttempt(Arc<FakeHttp>);

impl HttpPostDyn for SingleAttempt {
    fn supports_single_attempt(&self) -> bool {
        true
    }
    async fn post(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.0.post(request).await
    }
    async fn send_streaming(&self, _: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        panic!("bounded inference must not stream");
    }
}

/// Under an allowance a call was reserved for one request, so it sends one, whatever the answer;
/// one that sends thinking back is refused before any byte, as it always was.
#[tokio::test]
async fn a_bounded_call_is_sent_once_whatever_the_answer() {
    let ask = vec![Message::text(Role::User, "count")];
    let mut text = InferRequest::new("claude-sonnet-5-6", ask);
    text.max_tokens = Some(512);
    for (request, posts, attempts) in [(re_ask(), 0, 0), (text, 1, 1)] {
        let account = crate::InferenceAdmission::new(Cost::new(50_000_000_000));
        let fake = FakeHttp::with_sequence(&[(400, BOUND, &[]), NEVER]);
        let config =
            crate::ProvidersConfig::new().with_key("anthropic", Secret::new("sk-ant-test"));
        let rp = crate::ProviderRegistry::new(Arc::new(SingleAttempt(Arc::clone(&fake))), config)
            .with_inference_admission(account.expect("an allowance"))
            .resolve("anthropic/claude-sonnet-5-6")
            .expect("an admitted route");
        let (error, report) = rp.infer_reported(request).await.expect_err("refused");
        assert_eq!(fake.captured().len(), posts, "{error}");
        assert_eq!((report.attempts, report.retried()), (attempts, false));
    }
}
