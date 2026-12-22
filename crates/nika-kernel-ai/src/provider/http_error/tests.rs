// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The provider's own message: relayed for the person, one bounded line, no secret.

use super::{MESSAGE_CHARS, ProviderHttpError, WITHHELD};

const CREDIT: &str = "Your credit balance is too low to access the Anthropic API. Please go to \
                      Plans & Billing to upgrade or purchase credits.";

fn said(status: u16, message: &str, withheld: &[&str]) -> ProviderHttpError {
    ProviderHttpError::new(status, None, None, None).with_message(message, withheld)
}

#[test]
fn the_person_reads_what_the_provider_said() {
    let details = ProviderHttpError::new(400, None, Some("invalid_request_error"), None)
        .with_message(CREDIT, &[]);
    assert_eq!(details.message(), Some(CREDIT));
    assert_eq!(
        details.to_string(),
        format!(
            "provider API error (HTTP 400); type=invalid_request_error; the provider said: \
             \"{CREDIT}\"; usage and billing unknown"
        )
    );
}

#[test]
fn what_the_provider_said_is_relayed_never_classified() {
    for (status, transient) in [(400, false), (429, true), (503, true)] {
        let details = said(status, "insufficient_quota credit_balance_exhausted", &[]);
        assert!(!details.is_quota_exhausted(), "prose is never classified");
        assert_eq!(details.is_transient(), transient);
        assert_eq!((details.code(), details.error_type()), (None, None));
    }
}

#[test]
fn nothing_said_attaches_nothing() {
    for raw in ["", "  ", "\n\t\r", "\u{200B}\u{202E}\u{FEFF}"] {
        let details = said(400, raw, &[]);
        assert_eq!(details.message(), None, "{raw:?}");
        assert_eq!(
            details.to_string(),
            "provider API error (HTTP 400); usage and billing unknown"
        );
    }
}

#[test]
fn the_credential_the_call_sent_never_survives() {
    // Unprefixed and short: only the value itself can recognise these.
    for key in ["Q7Z9-K2M4", "8F3A9C1D", "ZZ.91~QX", "K2_M4+Z9/Q7"] {
        let spread: String = key.chars().flat_map(|c| [c, '\u{200B}']).collect();
        for echo in [key.to_owned(), spread] {
            for raw in [
                echo.clone(),
                format!("Invalid key {echo}."),
                format!("key '{echo}' refused; {echo} again"),
                format!("x{echo}y"),
            ] {
                let details = said(401, &raw, &[key]);
                let shown = format!("{details} {details:?}");
                assert!(!shown.contains(key), "the key is withheld");
                assert!(shown.contains(WITHHELD), "the mark is shown");
            }
        }
    }
}

#[test]
fn credential_shaped_words_are_withheld_without_being_known() {
    for secret in [
        "sk-ant-api03-AbCdEf0123456789",
        "sk-proj-****************************abcd",
        "sk-secret",
        "AIzaSyA1b2C3d4E5f6G7h8I9j0",
        "gsk_0123456789abcdefABCDEF",
        "hf_AbCdEfGhIjKlMnOp",
        "nvapi-0123456789abcdef",
        "xai-AbCdEf012345",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl",
        "AKIAIOSFODNN7EXAMPLE",
        "0a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d",
        "AbCdEfGhIjKlMnOpQrStUvWxYzAbCdEf",
        "baaf5fa1-4db8-4636-8dbd-81ce7cf789f0",
        "req_011CXyZ0123456789abc",
    ] {
        let details = said(401, &format!("refused: {secret}, retry"), &[]);
        let expected = format!("refused: {WITHHELD}, retry");
        assert_eq!(details.message(), Some(expected.as_str()), "withheld");
    }
    for (raw, shown) in [
        (
            "Authorization: Bearer abc123",
            "Authorization: [withheld] [withheld]",
        ),
        (
            "Your api key: ****abcd is invalid",
            "Your api key: [withheld] is invalid",
        ),
        (
            "sent api_key=hunter2&model=x",
            "sent api_key=[withheld]&model=x",
        ),
        ("use Bearer tok", "use Bearer [withheld]"),
    ] {
        assert_eq!(said(401, raw, &[]).message(), Some(shown), "{raw}");
    }
    for kept in [
        "claude-haiku-4-5-20251001",
        "gpt-4o-mini-2024-07-18",
        "deepseek-v4-flash-0731",
        "Qwen2.5-72B-Instruct",
        "GenerateContentRequest.contents",
        "https://platform.openai.com/account/api-keys",
        "generativelanguage.googleapis.com/generate_content_free_tier_requests",
        "max_completion_tokens",
        "128000",
    ] {
        let raw = format!("see {kept} here");
        assert_eq!(said(400, &raw, &[]).message(), Some(raw.as_str()));
    }
}

#[test]
fn what_the_provider_said_is_one_line_a_terminal_cannot_be_steered_by() {
    let raw = "one\r\n\ttwo \u{1b}[31mred\u{1b}[0m \u{202E}desrever\u{202C} zero\u{200B}width \
               \u{E0041}\u{E0042}tags";
    assert_eq!(
        said(400, raw, &[]).message(),
        Some("one two [31mred [0m desrever zerowidth tags")
    );
}

#[test]
fn a_long_message_is_cut_at_its_bound() {
    for unit in ["word ", "\u{E9}"] {
        let raw = unit.repeat(1000);
        let details = said(500, &raw, &[]);
        let shown = details.message().unwrap_or_default();
        let (kept, full) = shown.split_once('\u{2026}').expect("cut");
        assert!(kept.chars().count() <= MESSAGE_CHARS, "{shown}");
        assert!(kept.chars().count() >= MESSAGE_CHARS - 1, "{shown}");
        assert!(raw.starts_with(kept), "{shown}");
        let length = raw.trim_end().chars().count();
        assert_eq!(full, format!(" ({length} characters in full)"));
    }
}

/// The documented overflow code is kept and recognized; the same words in the
/// provider's prose classify nothing, and a status waiting may help (429,
/// 5xx) is never an overflow, whatever code rides it.
#[test]
fn only_the_documented_code_marks_a_context_overflow() {
    let coded = ProviderHttpError::new(
        400,
        Some("context_length_exceeded"),
        Some("invalid_request_error"),
        None,
    );
    assert!(coded.is_context_overflow());
    assert_eq!(coded.code(), Some("context_length_exceeded"));
    let prose = said(
        400,
        "This model's maximum context length is 128000 tokens: context_length_exceeded",
        &[],
    );
    assert!(!prose.is_context_overflow(), "prose is never classified");
    for status in [429, 503, 529] {
        let transient = ProviderHttpError::new(status, Some("context_length_exceeded"), None, None);
        assert!(
            !transient.is_context_overflow(),
            "{status} stays a transient rejection"
        );
        assert!(transient.is_transient(), "{status}");
    }
    let invalid = ProviderHttpError::new(400, None, Some("invalid_request_error"), None);
    assert!(invalid.is_invalid_request() && !invalid.is_context_overflow());
    assert!(
        !ProviderHttpError::new(422, None, Some("invalid_request_error"), None)
            .is_invalid_request()
    );
}

/// #2367 · a key past its spending limit reads as a spent key with the provider's words, final:
/// never « authentication failed », never a rate limit waiting heals. A 403 that says nothing of
/// a limit stays an authentication failure, and a rate limit stays transient.
#[test]
fn a_spent_key_reads_as_its_spending_limit_never_as_authentication() {
    const SPENT: &str = "Key limit exceeded (total limit). Manage it using \
                         https://openrouter.ai/settings/keys. This limit does not reset.";
    for status in [402, 403, 429] {
        let details = said(status, SPENT, &[]);
        let text = details.to_string();
        assert!(
            text.starts_with(&format!(
                "the key's spending limit is reached: raise the key's limit with the provider \
                 or use another key; automatic retry disabled (HTTP {status})"
            )),
            "{text}"
        );
        assert!(
            text.contains("the provider said: \"Key limit exceeded (total limit)."),
            "{text}"
        );
        assert!(!text.contains("authentication failed"), "{text}");
        assert!(
            details.is_quota_exhausted() && !details.is_transient(),
            "{text}"
        );
        assert_eq!(details.code(), Some("key_limit_reached"));
    }
    let refused = said(403, "Invalid API key provided.", &[]);
    assert!(
        refused
            .to_string()
            .starts_with("authentication failed (HTTP 403)")
    );
    let rate = said(429, "Rate limit exceeded: free-models-per-min.", &[]);
    assert!(rate.is_transient() && !rate.is_quota_exhausted());
    // The words of a 400 or a 401 are not read: their status already says what they are.
    let other = said(401, "Your key limit is reached.", &[]);
    assert!(!other.is_quota_exhausted());
}

/// #2568 · a call that sent a key and got a 401 or a 403 says first that the provider refused the
/// key, the variable it came from and the command that checks it; then the provider's words and,
/// last, the pins. The status and its class are what they were.
#[test]
fn a_refused_key_is_named_before_anything_else() {
    let refused = |status, from, checkable| {
        said(status, "Incorrect API key provided", &[])
            .with_key_sent(from, checkable)
            .to_string()
    };
    let text = refused(401, Some("OPENAI_API_KEY"), true);
    assert!(
        text.starts_with(
            "the provider refused the key from OPENAI_API_KEY (HTTP 401): `nika doctor --ping` \
             checks every key without a model call, and the local servers; the provider said: \
             \"Incorrect API key provided\"; usage and billing unknown — `--model` / envelope"
        ),
        "{text}"
    );
    let text = refused(403, Some("OPENAI_API_KEY"), true);
    assert!(
        text.starts_with(
            "the provider refused the key from OPENAI_API_KEY for this request (HTTP 403): "
        ),
        "{text}"
    );
    // A provider whose key nothing checks for free: no command that could not judge it.
    let text = refused(401, Some("HF_TOKEN"), false);
    assert!(
        text.starts_with("the provider refused the key from HF_TOKEN (HTTP 401); the provider"),
        "{text}"
    );
    assert!(!text.contains("--ping"), "{text}");
    let text = refused(401, None, false);
    assert!(
        text.starts_with("the provider refused the key this call sent (HTTP 401); "),
        "{text}"
    );
    let details = said(401, "no", &[]).with_key_sent(None, true);
    assert_eq!((details.status(), details.code()), (401, None));
    assert!(!details.is_transient() && !details.is_quota_exhausted());
}

/// The key a call sent changes no other answer: a spent key keeps its limit, a rate limit and a
/// missing model their own label, and a call that sent no key stays an authentication failure.
#[test]
fn a_key_that_was_sent_is_blamed_for_a_refusal_only() {
    for (status, message, label) in [
        (
            403,
            "Key limit exceeded",
            "the key's spending limit is reached",
        ),
        (429, "slow down", "rate limited (HTTP 429)"),
        (404, "no such model", "provider endpoint or model not found"),
        (500, "oops", "provider API error (HTTP 500)"),
    ] {
        let text = said(status, message, &[])
            .with_key_sent(Some("OPENAI_API_KEY"), true)
            .to_string();
        assert!(text.starts_with(label), "{text}");
        assert!(!text.contains("OPENAI_API_KEY"), "{text}");
    }
    let keyless = said(401, "who are you", &[]).to_string();
    assert!(
        keyless.starts_with("authentication failed (HTTP 401); "),
        "{keyless}"
    );
}
