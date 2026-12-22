// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The words of a provider's refusal never hold the key: every media family.

use super::*;

/// Whether `text` holds 6 characters of the key in a row.
fn holds_the_key(text: &str) -> bool {
    let key = key();
    let key = key.expose();
    (0..=key.len() - 6).any(|at| text.contains(&key[at..at + 6]))
}

/// What a provider says of a key, by the part of it the words hold and where.
fn said() -> Vec<String> {
    let key = key();
    let key = key.expose();
    let mut said = vec![
        format!("{key} is refused"),
        format!("the key {key} is refused"),
        format!("refused, starts with {}", &key[..9]),
        format!("refused, holds {}", &key[12..24]),
        format!("refused, ends with {}", &key[key.len() - 9..]),
    ];
    said.extend([262, 270, 285, 288].map(|before| format!("{}{key} refused", "-".repeat(before))));
    said.extend(
        [170, 180, 188].map(|before| format!("{}{key}{}", "-".repeat(before), "-".repeat(99))),
    );
    said
}

/// Every media family: its tool, its arguments, and the status and body it refuses with.
type Family = (&'static str, &'static str, u16, fn(&str) -> String);

const FAMILIES: [Family; 13] = [
    (
        "nika:image_generate",
        "provider: openai, prompt: \"a star\"",
        401,
        |said| serde_json::json!({ "error": { "message": said, "code": said } }).to_string(),
    ),
    (
        "nika:image_generate",
        "provider: openai, prompt: \"a star\"",
        400,
        |said| {
            serde_json::json!({ "error": {
            "code": "moderation_blocked", "type": said, "message": said,
            "moderation_details": { "notes": [said] }
        } })
            .to_string()
        },
    ),
    (
        "nika:image_generate",
        "provider: xai, prompt: \"a star\"",
        400,
        |said| serde_json::json!({ "error": said }).to_string(),
    ),
    (
        "nika:image_generate",
        "provider: xai, prompt: \"a star\"",
        403,
        |said| serde_json::json!({ "msg": said }).to_string(),
    ),
    (
        "nika:image_generate",
        "provider: gemini, prompt: \"a star\"",
        400,
        |said| serde_json::json!({ "error": { "message": said, "status": said } }).to_string(),
    ),
    (
        "nika:image_generate",
        "provider: gemini, prompt: \"a star\"",
        200,
        |said| serde_json::json!({ "promptFeedback": { "blockReason": said } }).to_string(),
    ),
    (
        "nika:image_generate",
        "provider: gemini, prompt: \"a star\"",
        200,
        |said| serde_json::json!({ "candidates": [{ "finishReason": said }] }).to_string(),
    ),
    (
        "nika:image_generate",
        "provider: local, prompt: \"a star\"",
        401,
        str::to_owned,
    ),
    (
        "nika:image_generate",
        "provider: local, prompt: \"a star\"",
        404,
        |said| serde_json::json!({ "note": said }).to_string(),
    ),
    (
        "nika:tts_generate",
        "provider: openai, text: \"hi\"",
        401,
        |said| serde_json::json!({ "error": { "message": said } }).to_string(),
    ),
    (
        "nika:tts_generate",
        "provider: elevenlabs, text: \"hi\", voice: \"v1\"",
        401,
        |said| serde_json::json!({ "detail": { "status": said, "message": said } }).to_string(),
    ),
    (
        "nika:tts_generate",
        "provider: local, text: \"hi\"",
        401,
        |said| serde_json::json!({ "error": { "message": said } }).to_string(),
    ),
    (
        "nika:tts_generate",
        "provider: local, text: \"hi\"",
        404,
        str::to_owned,
    ),
];

#[tokio::test]
async fn the_words_of_a_refusal_never_hold_the_key() {
    let mut wrong = std::collections::BTreeSet::new();
    for (tool, args, status, body) in FAMILIES {
        for said in said() {
            let http = MockHttp::new().enqueue_ok(status, body(&said).into_bytes());
            let (result, sink) = settle_with(tool, args, "", &http, None).await;
            let outcome = result.expect("a refused call settles its run");
            assert_eq!(http.sent_requests().len(), 1, "{tool} {args}");
            let place = format!("{tool} {args} {status}");
            let error = outcome.records["media"].error.as_ref().expect("failed");
            let error = format!("{error:?}");
            if holds_the_key(&error) || !error.contains("[w") {
                wrong.insert(format!("{place}, its error"));
            }
            if holds_the_key(&format!("{:?}", sink.events())) {
                wrong.insert(format!("{place}, its journal"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A long refusal is cut as a jq error is: its two ends, and its length.
#[tokio::test]
async fn a_long_refusal_keeps_its_two_ends_and_says_its_length() {
    for (tool, args, status, body) in FAMILIES.into_iter().filter(|family| family.2 != 200) {
        let said = format!("first {} last", "word ".repeat(100));
        let http = MockHttp::new().enqueue_ok(status, body(&said).into_bytes());
        let outcome = (settle(tool, args, &http, None).await).expect("a refused call settles");
        let error = outcome.records["media"].error.as_ref().expect("failed");
        let place = format!("{tool} {args} {status}: {}", error.message);
        for kept in ["first word", "…", " last", " characters in full)"] {
            assert!(error.message.contains(kept), "{place}");
        }
        assert!(!error.message.contains(&"word ".repeat(50)), "{place}");
    }
}
