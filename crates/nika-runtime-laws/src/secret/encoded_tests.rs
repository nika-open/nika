// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The sink's one rule against another writing of a secret of at least eight bytes: percent
//! escapes, another letter case and base64 are masked wherever the secret itself is, and nothing
//! else is.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use base64::Engine as _;
use base64::engine::general_purpose::{
    GeneralPurpose, STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD,
};
use nika_types::id::EventId;
use nika_types::resource::KeyValue;
use nika_types::timestamp::Timestamp;
use proptest::prelude::*;
use serde_json::json;

use super::line_feed_tests::{KEY, resolved, returned, sunk};
use super::*;
use crate::resume_fields::fields::{IDENTITY, is_structure};

/// A secret most of whose bytes a URL escapes.
const PASS: &str = "p@ss w/rd+7c3a=9\u{e9}";

/// `text` with the bytes `escaped` names as `%XX` escapes, in lower or upper case digits.
fn percent(text: &str, upper: bool, escaped: impl Fn(u8) -> bool) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in text.bytes() {
        if !escaped(byte) {
            out.push(char::from(byte));
        } else if upper {
            write!(out, "%{byte:02X}").unwrap();
        } else {
            write!(out, "%{byte:02x}").unwrap();
        }
    }
    out
}

/// What a URL escapes.
fn reserved(byte: u8) -> bool {
    !byte.is_ascii_alphanumeric() && !b"-._~".contains(&byte)
}

/// What a resume may serve: never a text with a secret as written or in another form, on one line
/// or several, since the journal holds it masked.
#[test]
fn a_text_with_an_encoded_secret_is_held_for_a_resume() {
    let secrets = HeldSecrets::new(&resolved(&[KEY, "ab1"]));
    let base64 = STANDARD.encode(format!("user:{KEY}"));
    let (head, tail) = base64.split_at(16);
    for text in [
        KEY.to_owned(),
        format!("x{}y", KEY.to_ascii_uppercase()),
        percent(KEY, true, |_| true),
        json!(format!("{head}\n{tail}")).to_string(),
        "an ab1 inside".to_owned(),
        base64.clone(),
    ] {
        assert!(secrets.found_in(&text), "{text}");
    }
    for text in ["nothing of it", "AB1"] {
        assert!(!secrets.found_in(text), "{text}");
    }
}

/// A record is kept from a resume exactly where the journal masks it: a secret with a character
/// JSON escapes, and one the text breaks with a line feed, as a value and as the JSON text a
/// record holds.
#[test]
fn a_text_the_journal_masks_is_never_served_whatever_the_secrets_characters() {
    let (head, tail) = KEY.split_at(9);
    let mut served = Vec::new();
    for (secret, said) in [
        ("pa\"ss-word-1234", "pa\"ss-word-1234".to_owned()),
        ("pa\\ss-word-1234", "pa\\ss-word-1234".to_owned()),
        ("pass-word\n1234", "pass-word\n1234".to_owned()),
        ("a\"b", "a\"b".to_owned()),
        (KEY, format!("{head}\n{tail}")),
        ("ab1", "a\nb1".to_owned()),
    ] {
        let secrets = HeldSecrets::new(&resolved(&[secret]));
        for text in [
            format!("x {said} y"),
            json!(format!("x {said} y")).to_string(),
        ] {
            assert_ne!(sunk(&[secret], "output", &text), text, "masked: {text:?}");
            if !secrets.found_in(&text) {
                served.push(text);
            }
        }
    }
    assert_eq!(served, [""; 0], "masked, and served");
}

/// A field that names a workflow, a task, a run or a hash is compared by its exact text: a secret
/// that spells it in another letter case, or in another form, leaves it as it is. The secret as
/// written is masked there, and any other field masks every form.
#[test]
fn a_field_that_identifies_is_masked_only_where_the_secret_stands_as_written() {
    let hash = "5f0c9ab1e7d24c33aa10b2c3d4e5f60718293a4b5c6d7e8f9011223344556677";
    let encoded = STANDARD.encode("weekly-report");
    let mut rewritten = Vec::new();
    for key in IDENTITY {
        for (secret, text) in [
            ("SEND_MAIL_A", "send_mail_a"),
            ("WEEKLY-REPORT", "weekly-report"),
            ("9AB1E7D24C33", hash),
            ("weekly-report", encoded.as_str()),
            ("weekly-report", "%77eekly-report"),
        ] {
            if sunk(&[secret], key, text) != text {
                rewritten.push((key, secret));
            }
            assert_ne!(sunk(&[secret], "tool", text), text, "tool: {secret}");
        }
        assert_eq!(sunk(&["send_mail_a"], key, "send_mail_a"), "***", "{key}");
        assert_eq!(sunk(&["weekly"], key, "weekly"), "weekly", "{key}: short");
        assert!(is_structure(key), "{key} holds none of the run's text");
    }
    assert_eq!(rewritten, [("", ""); 0]);
}

/// Percent-encoded in either digit case, whole or only where a URL needs it, once or twice, a
/// space as `+`: masked whole, in every place the journal or a returned value holds a text.
#[test]
fn a_percent_encoded_secret_is_masked_whole() {
    let mut encoded = Vec::new();
    for upper in [false, true] {
        let once = percent(PASS, upper, reserved);
        encoded.push(once.replace("%20", "+"));
        encoded.push(percent(&once, upper, reserved));
        encoded.push(once);
        encoded.push(percent(PASS, upper, |_| true));
    }
    for form in encoded {
        let text = format!("https://a.test/?k={form}&z=1");
        let masked = "https://a.test/?k=***&z=1";
        for key in ["output", "seat_transcript", "attempt_detail"] {
            assert_eq!(sunk(&[PASS], key, &text), masked, "{key}: {form}");
        }
        let payload = json!({"value": text}).to_string();
        let kept = json!({"value": masked}).to_string();
        assert_eq!(sunk(&[PASS], "outcome", &payload), kept, "{form}");
        assert_eq!(returned(&[PASS], &text), json!(masked), "{form}");
    }
}

/// In another ASCII letter case, also percent-encoded, a line feed inside included.
#[test]
fn a_secret_in_another_letter_case_is_masked_whole() {
    for (text, masked) in [
        ("Key SK-LIVE-7C3A9E1F5B2D end", "Key *** end"),
        ("Key Sk-Live-7c3A9e1F5b2D end", "Key *** end"),
        ("Key SK%2dLIVE%2D7C3A9E1F5B2D end", "Key *** end"),
        ("Key SK-LIVE-7C3A\n9E1F5B2D end", "Key *** end"),
        ("Key SK-LIVE-7C3A%0a9E1F5B2D end", "Key *** end"),
        ("Key SK-LIVE-7C3A9E1F5B2 end", "Key SK-LIVE-7C3A9E1F5B2 end"),
    ] {
        assert_eq!(sunk(&[KEY], "output", text), masked);
        assert_eq!(returned(&[KEY], text), json!(masked));
    }
}

/// In base64, wherever the secret starts in the bytes encoded, in either alphabet, padded or
/// not: every character that holds one of its bits is masked, and no other.
#[test]
fn a_secret_in_base64_is_masked_at_every_alignment() {
    let engines: [&GeneralPurpose; 4] = [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD];
    for (secret, engine) in [KEY, PASS, "\u{ff}\u{fe}\u{ff}\u{fe}\u{fb}"]
        .into_iter()
        .flat_map(|secret| engines.map(|engine| (secret, engine)))
    {
        for (before, after) in (0..6).flat_map(|before| (0..4).map(move |after| (before, after))) {
            let (head, tail) = (":".repeat(before), "\n".repeat(after));
            let encoded = engine.encode(format!("{head}{secret}{tail}"));
            let (start, end) = (before * 8 / 6, ((before + secret.len()) * 8).div_ceil(6));
            let kept = format!("Basic {}***{}.", &encoded[..start], &encoded[end..]);
            let case = format!("{before} before, {after} after: {encoded}");
            let text = format!("Basic {encoded}.");
            assert_eq!(sunk(&[secret], "output", &text), kept, "{case}");
            assert_eq!(returned(&[secret], &text), json!(kept), "{case}");
        }
    }
}

/// A long base64 text is written on lines: the secret is masked across their line feeds, in a
/// plain text and in a JSON one, whose grammar stays whole also after another escape.
#[test]
fn a_secret_in_base64_on_several_lines_is_masked_whole() {
    let encoded = STANDARD_NO_PAD.encode(format!("user:{KEY}"));
    for at in 1..encoded.len() {
        let (first, second) = encoded.split_at(at);
        let text = format!("{first}\n{second}");
        let masked = sunk(&[KEY], "output", &text);
        // The seventh character is the first that holds bits of the secret.
        assert!(masked.starts_with(&encoded[..at.min(6)]), "{at}: {masked}");
        assert!(
            masked.ends_with("***") && masked.len() <= 10,
            "{at}: {masked}"
        );
        for breaks in ["\n", "\r\n", "\t"] {
            let value = format!("{first}{breaks}{second}");
            let payload = sunk(&[KEY], "outcome", &json!({ "value": value }).to_string());
            let read: Value = serde_json::from_str(&payload).expect("the payload stays JSON");
            assert!(read["value"].is_string(), "{at}: {payload}");
        }
    }
}

/// The run's `outputs:` on its terminal frame are withheld whole when one of them holds a secret
/// in another form, as they are when it holds the secret.
#[test]
fn the_terminal_outputs_with_an_encoded_secret_are_withheld() {
    for (value, withheld) in [
        (KEY.to_owned(), true),
        (KEY.to_uppercase(), true),
        (percent(KEY, false, |_| true), true),
        (STANDARD.encode(format!("k:{KEY}")), true),
        (KEY[..19].to_uppercase(), false),
    ] {
        let mut event = Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            EventKind::WorkflowCompleted,
        );
        let outputs = json!({"seen": [{"text": value}]}).to_string();
        event = event.with_field(KeyValue::new(
            OUTPUTS_FIELD,
            FieldValue::String(outputs.clone()),
        ));
        let mut inner = crate::VecSink::new();
        RedactingSink::new(&mut inner, &resolved(&[KEY])).emit(event);
        let events = inner.into_events();
        let field = &events[0].fields[0];
        let expected = if withheld {
            (OUTPUTS_WITHHELD_FIELD, FieldValue::Bool(true))
        } else {
            (OUTPUTS_FIELD, FieldValue::String(outputs))
        };
        assert_eq!(
            (field.key.as_str(), field.value.clone()),
            expected,
            "{value}"
        );
    }
}

/// A secret shorter than eight bytes is sought as written only, in both its forms: its letters in
/// another case, or its base64, stand inside ordinary words.
#[test]
fn a_short_secret_is_masked_only_as_written() {
    let short = "Release";
    for (text, masked) in [
        ("the Release of a release", "the *** of a release"),
        ("%52elease", "%52elease"),
        ("UmVsZWFzZQ==", "UmVsZWFzZQ=="),
    ] {
        assert_eq!(sunk(&[short], "output", text), masked);
    }
}

/// Two secrets, one the other in another case, and one inside the other's escapes: one marker
/// for each place, no byte around it lost.
#[test]
fn encoded_hits_and_written_ones_are_masked_once() {
    let (long, short) = ("Alpha-Beta-Gamma", "beta-gam");
    let text = "ALPHA-BETA-GAMMA, alpha%2dbeta-gamma, xbeta-gamx %zz %";
    assert_eq!(
        sunk(&[long, short], "output", text),
        "***, ***, x***x %zz %"
    );
}

/// `text` masked by the plain reading of the rule: every place it holds `secret` in any letter
/// case, their union once.
fn masked_by_hand(text: &str, secret: &str) -> String {
    let hits = (0..text.len())
        .filter(|&at| {
            (text.get(at..at + secret.len()))
                .is_some_and(|there| there.eq_ignore_ascii_case(secret))
        })
        .map(|at| at..at + secret.len())
        .collect();
    hits::masked(text, hits)
}

proptest! {
    /// Reading four bytes every five misses no occurrence and adds none, overlapping ones and
    /// two secrets at once included.
    #[test]
    fn the_sampled_search_finds_what_a_plain_one_does(
        secret in "[aAbB]{8,13}",
        texts in proptest::collection::vec("[aAbB]{0,40}", 1..4),
    ) {
        let text = texts.join(&secret.to_ascii_uppercase());
        prop_assert_eq!(sunk(&[&secret], "output", &text), masked_by_hand(&text, &secret));
    }

    /// Any bytes around it, any escapes: what stands outside the secret is kept as it was.
    #[test]
    fn the_text_around_an_encoded_secret_is_kept(
        before in "[a-z%0-9\u{e9} ]{0,12} ",
        after in " [a-z%0-9\u{e9} ]{0,12}",
        upper in any::<bool>(),
    ) {
        let text = format!("{before}{}{after}", percent(PASS, upper, |_| true));
        prop_assert_eq!(sunk(&[PASS], "output", &text), format!("{before}***{after}"));
    }
}
