// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! NIKA-INFER-005: an answer the provider stopped at the output cap fails typed. It is never
//! the output and never validated against `schema:`; the cut text and the provider's stop
//! reason ride the record's details. A blank cut answer keeps its earlier failure: NIKA-INFER-004
//! on the text lane, the truncation fast-fail of the schema lane under `schema:`.

use super::*;
use nika_error::traits::NikaErrorCode;

/// The flash shape observed 2026-10-10: 4,096 of 4,096 output tokens, 3,860 of them reasoning,
/// and the visible answer cut mid-sentence.
const FLASH_CUT: &str = r#"{"choices":[{"message":{"content":"The three stories are: first, the"},"finish_reason":"length"}],"usage":{"prompt_tokens":900,"completion_tokens":4096,"completion_tokens_details":{"reasoning_tokens":3860}}}"#;

#[tokio::test]
async fn an_answer_cut_at_the_cap_fails_with_its_partial_text() {
    let seam = SeamHttp::with_json(&[FLASH_CUT]);
    let mut input = InferInput::new("brief me");
    input.max_tokens = Some(4096);
    let err = (openai_verb(&seam).run(input).await).expect_err("a cut answer is not an answer");
    let VerbInferError::AnswerCut {
        partial_output,
        stop_reason,
        detail,
        spend,
        ..
    } = &err
    else {
        panic!("expected AnswerCut, got {err:?}");
    };
    assert_eq!(partial_output, "The three stories are: first, the");
    assert_eq!(stop_reason, "length");
    assert!(detail.contains("the task's max_tokens 4096"), "{detail}");
    assert!(
        detail.contains("4096 output tokens, 3860 of them reasoning"),
        "{detail}"
    );
    assert!(spend.has_signal(), "the cut round-trip is billed");
    assert_eq!(err.spec_code(), "NIKA-INFER-005");
    assert_eq!(err.nika_code(), nika_error::codes::NIKA_436);
    assert!(!err.is_transient(), "the same cap cuts again");
    assert_eq!(
        VerbInferError::details_of(&err),
        Some(json!({
            "partial_output": "The three stories are: first, the",
            "stop_reason": "length",
        }))
    );
    assert!(err.to_string().contains("stop reason `length`"), "{err}");
}

#[tokio::test]
async fn a_cut_structured_answer_is_never_validated_nor_repaired() {
    let seam = SeamHttp::with_json(&[
        r#"{"choices":[{"message":{"content":"{\"title\": \"Three"},"finish_reason":"length"}],"usage":{"prompt_tokens":9,"completion_tokens":64}}"#,
        r#"{"choices":[{"message":{"content":"{\"title\": \"Three\"}"},"finish_reason":"stop"}],"usage":{"prompt_tokens":9,"completion_tokens":8}}"#,
    ]);
    let mut input = InferInput::new("extract the title");
    input.schema = Some(json!({"type": "object", "properties": {"title": {"type": "string"}}}));
    let err = (openai_verb(&seam).run(input).await).expect_err("a cut answer is not an answer");
    assert!(matches!(err, VerbInferError::AnswerCut { .. }), "{err:?}");
    // The cap is the provider's default here: never imputed to the task.
    assert!(
        err.to_string().contains("no max_tokens on the task"),
        "{err}"
    );
    assert_eq!(
        seam.captured().len(),
        1,
        "a repair under the same cap would be cut again"
    );
}

/// Every other answer is untouched: a complete one stays the output, and a cut one that shows
/// nothing stays the empty-answer gate's (`empty_answer_with_reasoning_spend_fails_typed`).
#[tokio::test]
async fn a_complete_answer_is_never_read_as_cut() {
    let seam = SeamHttp::with_json(&[
        r#"{"choices":[{"message":{"content":"Done."},"finish_reason":"stop"}],"usage":{"prompt_tokens":9,"completion_tokens":2}}"#,
    ]);
    let out = (openai_verb(&seam).run(InferInput::new("finish"))).await;
    assert!(matches!(out.expect("complete").output, InferValue::Text(ref t) if t == "Done."));
}

/// An answer that parses, and even satisfies `schema:`, is still cut when the provider says it
/// stopped at the output cap: the finish field decides, never the text.
#[tokio::test]
async fn a_cut_answer_that_parses_and_matches_its_schema_is_still_cut() {
    let seam = SeamHttp::with_json(&[
        r#"{"choices":[{"message":{"content":"{\"items\": [\"a\", \"b\"]}"},"finish_reason":"length"}],"usage":{"prompt_tokens":9,"completion_tokens":64}}"#,
    ]);
    let mut input = InferInput::new("list every item");
    input.schema = Some(json!({"type": "object", "properties": {"items": {"type": "array"}}}));
    let err = (openai_verb(&seam).run(input).await).expect_err("a cut answer is not an answer");
    assert!(matches!(err, VerbInferError::AnswerCut { .. }), "{err:?}");
    assert_eq!(
        VerbInferError::details_of(&err),
        Some(json!({"partial_output": "{\"items\": [\"a\", \"b\"]}", "stop_reason": "length"}))
    );
    assert_eq!(seam.captured().len(), 1, "never validated, never repaired");
}

/// An answer the provider interrupted on its side fails as a provider call (NIKA-INFER-001),
/// transient, in the provider's own word, with no partial output.
#[tokio::test]
async fn an_interrupted_answer_fails_as_a_transient_provider_call() {
    let seam = SeamHttp::with_json(&[
        r#"{"choices":[{"message":{"content":"The three"},"finish_reason":"insufficient_system_resource"}],"usage":{"prompt_tokens":9,"completion_tokens":3}}"#,
    ]);
    let err = (openai_verb(&seam).run(InferInput::new("brief me")).await)
        .expect_err("an interrupted answer is not an answer");
    assert!(
        matches!(err, VerbInferError::AnswerInterrupted { .. }),
        "{err:?}"
    );
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(err.nika_code(), nika_error::codes::NIKA_430);
    assert!(err.is_transient(), "the author's retry: decides");
    assert_eq!(VerbInferError::details_of(&err), None);
    assert!(
        err.to_string().contains("insufficient_system_resource"),
        "{err}"
    );
    assert_eq!(seam.captured().len(), 1);
}

/// One answer of Anthropic's API: `text`, and why it stopped.
fn claude(text: &str, stop: &str) -> String {
    json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-opus-5-6",
        "content": [{"type": "text", "text": text}], "stop_reason": stop,
        "usage": {"input_tokens": 100, "output_tokens": 20}
    })
    .to_string()
}

/// A `schema:` task on Claude Opus 5.6 that receives `answers` in order, and the bodies it sent.
async fn total_from(
    answers: &[(&str, &str)],
) -> (Result<InferOutput, VerbInferError>, Vec<serde_json::Value>) {
    let answers: Vec<String> = (answers.iter())
        .map(|(text, stop)| claude(text, stop))
        .collect();
    let seam = SeamHttp::with_json(&answers.iter().map(String::as_str).collect::<Vec<_>>());
    let registry = Registry::new(
        Arc::clone(&seam),
        ProvidersConfig::new().with_key("anthropic", Secret::new("sk-ant-test")),
    );
    let mut input = InferInput::new("add the numbers");
    input.schema = Some(json!({
        "type": "object", "properties": {"total": {"type": "integer"}}, "required": ["total"]
    }));
    let verb = InferVerb::new(Arc::new(registry), "anthropic/claude-opus-5-6");
    let out = verb.run(input).await;
    let sent = (seam.captured().iter())
        .map(|request| {
            serde_json::from_slice(request.body.as_ref().expect("a body")).expect("json")
        })
        .collect();
    (out, sent)
}

const NOT_HELD: &str = "schema_enforcement_failed";

/// Anthropic's models later than 5.5 can end an answer they could not hold to its schema, and say
/// to discard it and send the request again (« Handling output that never matches a schema »,
/// read 2026-12-22): it goes again as it was, on the schema re-ask budget.
#[tokio::test]
async fn an_answer_the_api_could_not_hold_to_its_schema_is_asked_again_and_discarded() {
    let (out, sent) = total_from(&[
        (r#"{"total": "4"#, NOT_HELD),
        (r#"{"total": 42}"#, "end_turn"),
    ])
    .await;
    let out = out.expect("the second answer is the output");
    assert!(
        matches!(&out.output, InferValue::Structured(v) if *v == json!({"total": 42})),
        "{:?}",
        out.output
    );
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], sent[1], "the discarded answer is never shown back");
    assert_eq!(out.usage.output_tokens, 40, "both answers are billed");
}

/// The two kinds of re-ask spend one budget, and the last word of such an answer is the
/// interruption, never the text it left, even one that matches.
#[tokio::test]
async fn an_answer_never_held_to_its_schema_ends_as_an_interruption() {
    let matching = r#"{"total": 42}"#;
    let (out, sent) = total_from(&[
        ("no number here", "end_turn"),
        (matching, NOT_HELD),
        (matching, NOT_HELD),
        (matching, "end_turn"),
    ])
    .await;
    let err = out.expect_err("the budget is spent");
    let VerbInferError::AnswerInterrupted {
        stop_reason, spend, ..
    } = &err
    else {
        panic!("expected AnswerInterrupted, got {err:?}");
    };
    assert_eq!(stop_reason, NOT_HELD);
    assert_eq!(spend.usage.output_tokens, 60, "three answers are billed");
    assert_eq!(err.spec_code(), "NIKA-INFER-001");
    assert_eq!(sent.len(), 3, "one call and two re-asks");
    assert_eq!(sent[1], sent[2]);
    let turns = |body: &serde_json::Value| body["messages"].as_array().map(Vec::len);
    assert_eq!((turns(&sent[0]), turns(&sent[1])), (Some(1), Some(3)));
}

/// Any other interruption fails at the first one, `schema:` or not: the author's `retry:` decides.
#[tokio::test]
async fn another_interruption_is_never_asked_again() {
    let (out, sent) = total_from(&[(r#"{"total": 42}"#, "pause_turn")]).await;
    let err = out.expect_err("an interrupted answer is not an answer");
    assert!(
        matches!(err, VerbInferError::AnswerInterrupted { .. }),
        "{err:?}"
    );
    assert_eq!(sent.len(), 1);
}
