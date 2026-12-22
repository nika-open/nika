// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An error's message, masked: its writer may cut it anywhere, and what it keeps holds no part of
//! a secret, whatever the secret's characters and the form it is written in.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use nika_cap::jq_error_within_bound;

use super::super::json_escaped;
use super::super::line_feed_tests::{KEY, resolved, returned, sunk};
use super::*;

/// What stands around the secret: a character no form of a secret has.
const AROUND: &str = "~";

/// The characters a jq error keeps before its cut.
const HEAD: usize = 200;

/// The characters of a secret that can stay beside a cut.
const SHORT: usize = LEAST - 1;

/// `text` percent-encoded whole, once.
fn percent(text: &str) -> String {
    text.bytes().fold(String::new(), |mut encoded, byte| {
        write!(encoded, "%{byte:02X}").unwrap();
        encoded
    })
}

/// `written` between `before` and `after` other characters, cut, then masked.
fn kept(held: &HeldSecrets, written: &str, before: usize, after: usize) -> String {
    let message = [&AROUND.repeat(before), written, &AROUND.repeat(after)].concat();
    let cut = jq_error_within_bound(&message);
    assert!(cut.ends_with(STATED), "a cut message: {cut}");
    held.mask_message(&cut).into_owned()
}

/// The characters of `message` that are neither what stood around the secret, nor the mask, the
/// cut or the length stated.
fn left(message: &str) -> String {
    let (said, _) = message.rsplit_once(" (").expect("a length");
    said.replace([AROUND.chars().next().unwrap(), '*', CUT], "")
}

/// Every place the cut can stand at in `written`, on its two sides (one of seventeen in a long
/// one): at most `most` characters of it stay.
fn holds_no_part(secret: &str, written: &str, most: usize) {
    let held = HeldSecrets::new(&resolved(&[secret]));
    let length = written.chars().count();
    for inside in (0..=length).step_by(if length > HEAD { 17 } else { 1 }) {
        for (before, after) in [
            ((HEAD + inside).saturating_sub(length), HEAD + TAIL),
            (HEAD + TAIL, (TAIL + inside).saturating_sub(length)),
        ] {
            let message = kept(&held, written, before, after);
            let left = left(&message);
            assert!(
                left.chars().count() <= most,
                "{left:?} of {written:?} stays, cut with {before} before and {after} after"
            );
        }
    }
}

#[test]
fn a_cut_message_holds_no_part_of_a_secret() {
    let long: String = (0..60).fold(String::new(), |long, n| format!("{long}k{n:02}-z"));
    for secret in [
        KEY,
        "ab1",
        "pa\"ss-w\\rd-1234",
        "pass\nword-1234",
        "p@ss w/rd+7c3a=9\u{e9}",
        long.as_str(),
    ] {
        holds_no_part(secret, secret, SHORT);
        let escaped = json_escaped(secret);
        holds_no_part(secret, &escaped, SHORT);
        holds_no_part(secret, &json_escaped(&escaped), SHORT);
        let (head, tail) = secret.split_at(secret.len() / 2);
        holds_no_part(secret, &format!("{head}\n{tail}"), SHORT + 1);
    }
}

#[test]
fn a_cut_message_holds_no_part_of_a_secret_in_another_form() {
    for secret in [KEY, "p@ss w/rd+7c3a=9\u{e9}"] {
        holds_no_part(secret, &secret.to_ascii_uppercase(), SHORT);
        // The last one can be of two bytes, and the cut can go through one more escape.
        let bytes = SHORT - 1 + secret.chars().next_back().map_or(0, char::len_utf8);
        holds_no_part(secret, &percent(secret), "%C3".len() * (bytes + 1) - 1);
        let twice = percent(secret).replace('%', "%25");
        holds_no_part(secret, &twice, "%25C3".len() * (bytes + 1) - 1);
        for others in ["", "a", "ab"] {
            let text = format!("{others}{secret}");
            // The others' own characters, and one that holds bits of theirs and of the secret's.
            let most = others.len() + 1 + SHORT;
            holds_no_part(secret, STANDARD.encode(&text).trim_end_matches('='), most);
            holds_no_part(secret, &URL_SAFE_NO_PAD.encode(&text), most);
        }
    }
}

/// A JSON text quoted in another writes a secret's own quotes and backslashes escaped twice: it is
/// masked whole there in an error, in a field and in a returned value.
#[test]
fn a_secret_escaped_twice_is_masked_whole() {
    let secret = "pa\"ss-w\\rd-1234";
    let quoted = serde_json::json!({ "k": secret }).to_string();
    let text = serde_json::json!(quoted).to_string();
    let masked = "\"{\\\"k\\\":\\\"***\\\"}\"";
    let held = HeldSecrets::new(&resolved(&[secret]));
    assert_eq!(held.mask_message(&text), masked);
    assert_eq!(sunk(&[secret], "outcome", &text), masked);
    assert_eq!(returned(&[secret], &text), serde_json::json!(masked));
}

/// A message that holds no secret is the one the writer cut; one that holds a secret whole is
/// masked as any text is.
#[test]
fn another_message_keeps_its_words() {
    let held = HeldSecrets::new(&resolved(&[KEY]));
    for message in [
        "cannot use \"abc\" as number".to_owned(),
        jq_error_within_bound(&format!("cannot use {} as number", "Q".repeat(400))).into_owned(),
        "half\u{2026}of it (12 characters in full)".to_owned(),
        STATED.to_owned(),
        format!("\u{2026}{} ({STATED}", AROUND.repeat(TAIL)),
        String::new(),
    ] {
        assert!(
            matches!(held.mask_message(&message), Cow::Borrowed(same) if same == message),
            "{message}"
        );
    }
    let whole = format!("cannot use \"{KEY}\" as number");
    assert_eq!(held.mask_message(&whole), "cannot use \"***\" as number");
    let none = HeldSecrets::default();
    assert!(matches!(none.mask_message(&whole), Cow::Borrowed(_)));
}

/// The parts are sought in the message a wrapper names the failure with, before it and after it.
#[test]
fn a_message_inside_another_is_read_the_same() {
    let held = HeldSecrets::new(&resolved(&[KEY]));
    let message = [&AROUND.repeat(HEAD - 8), KEY, &AROUND.repeat(HEAD)].concat();
    let cut = jq_error_within_bound(&message);
    let said = held
        .mask_message(&format!(
            "task `a`: output binding `n` \u{b7} {cut}; it stops here"
        ))
        .into_owned();
    let total = message.chars().count();
    assert_eq!(
        said,
        format!(
            "task `a`: output binding `n` \u{b7} {}***\u{2026}{} ({total} characters in full); it \
             stops here",
            AROUND.repeat(HEAD - 8),
            AROUND.repeat(TAIL)
        )
    );
}

/// A failed command keeps the end of its text, a violation and a label keep the beginning: beside
/// an ellipsis with no length after it, three characters of a secret are masked and two stay.
#[test]
fn a_text_with_one_end_holds_no_part_of_a_secret() {
    let held = HeldSecrets::new(&resolved(&[KEY]));
    let around = AROUND.repeat(9);
    for (at, _) in KEY.char_indices().skip(1) {
        let (begun, ended) = KEY.split_at(at);
        let of = |part: &str| if part.len() < LEAST { part } else { "***" }.to_owned();
        let failed = |part: &str| format!("status 3: \u{2026}{part}{around}: \u{2026}{around}");
        assert_eq!(held.mask_message(&failed(ended)), failed(&of(ended)));
        let violation = |part: &str| format!("/a: \u{2026}{around}{part}\u{2026}");
        assert_eq!(held.mask_message(&violation(begun)), violation(&of(begun)));
        let mut listed = serde_json::json!({ "violations": [violation(begun)] });
        held.scrub(&mut listed);
        assert_eq!(listed["violations"][0], violation(&of(begun)));
        assert_eq!(
            sunk(&[KEY], "gate", &violation(begun)),
            violation(&of(begun))
        );
    }
}

/// Twenty secrets, and messages that hold none: what stands beside a cut stays.
#[test]
fn an_ordinary_message_keeps_its_words_beside_many_secrets() {
    // A linear congruential sequence, the same in every run.
    let mut state = 0x2545_u64;
    let mut next = |below: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        usize::try_from(state >> 33).unwrap() % below
    };
    let digits: Vec<char> = "0123456789abcdef".chars().collect();
    let secrets: Vec<String> = (0..20)
        .map(|_| (0..40).map(|_| digits[next(16)]).collect())
        .collect();
    let secrets: Vec<&str> = secrets.iter().map(String::as_str).collect();
    let held = HeldSecrets::new(&resolved(&secrets));
    let words: Vec<&str> =
        "the report was sent to people on monday and nobody read it before noon \
                            because their inbox held invoices tickets drafts numbers photos of \
                            cats and an agenda for 2026-12-22 at 14:30 id=48213 0.75 null"
            .split(' ')
            .collect();
    let changed = (0..500)
        .filter(|_| {
            let text: Vec<&str> = (0..90).map(|_| words[next(words.len())]).collect();
            let cut = jq_error_within_bound(&text.join(" ")).into_owned();
            held.mask_message(&cut) != cut
        })
        .count();
    assert!(changed <= 10, "{changed} of 500 messages");
}

/// A side is read within the bound of its message, and one that is not is masked whole.
#[test]
fn past_the_bound_a_side_is_masked_whole() {
    let sought = forms(&Needle::new(KEY.to_owned(), json_escaped(KEY)));
    // Line feeds are left out of a side before it is counted.
    let side = [AROUND.repeat(SIDE), "\n".repeat(SIDE), KEY[..9].to_owned()].concat();
    let within = |mut work: usize| {
        let masked = part(side.as_bytes(), true, &sought, &mut work);
        (masked, work)
    };
    let (masked, unspent) = within(WORK);
    assert_eq!(masked, 9);
    let spent = WORK - unspent;
    assert!(spent <= sought.len() * 2 * KEY.len(), "{spent}");
    assert_eq!(within(spent), (9, 0));
    assert_eq!(within(spent - 1).0, side.len());
}
