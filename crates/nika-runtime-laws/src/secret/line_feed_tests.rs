// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The sink's one rule against line feeds: a run secret is found also when line feeds stand
//! between its bytes (the byte `\n`, and in a JSON text the escape `\n`), the secret's own line
//! feeds counted the same way, and the union of every hit is masked once.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use nika_types::id::EventId;
use nika_types::resource::KeyValue;
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};

use super::*;

/// The run's secrets, each under a name of its own.
pub(super) fn resolved(values: &[&str]) -> BTreeMap<String, Value> {
    (values.iter().enumerate())
        .map(|(n, value)| (format!("s{n}"), Value::String((*value).to_owned())))
        .collect()
}

/// The text of the field `key` once one event carrying `text` there crossed the sink.
pub(super) fn sunk(values: &[&str], key: &'static str, text: &str) -> String {
    let event = Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(0),
        EventKind::TaskCompleted,
    )
    .with_field(KeyValue::new(key, FieldValue::String(text.to_owned())));
    let mut inner = crate::VecSink::new();
    {
        let mut sink = RedactingSink::new(&mut inner, &resolved(values));
        sink.emit(event);
    }
    let events = inner.into_events();
    match (events.first().and_then(|e| e.fields.first())).map(|kv| &kv.value) {
        Some(FieldValue::String(text)) => text.clone(),
        other => panic!("the field rides as text: {other:?}"),
    }
}

/// `text` as a returned value once the run's `outputs:` scrub went over it.
pub(super) fn returned(values: &[&str], text: &str) -> Value {
    let mut outputs = BTreeMap::from([("v".to_owned(), json!(text))]);
    scrub_outputs(&mut outputs, &resolved(values));
    outputs.remove("v").expect("the value")
}

/// A key of twenty bytes, wider than the bound under which only the payload fields are scrubbed.
pub(super) const KEY: &str = "sk-live-7c3a9e1f5b2d";

/// Line feeds between a secret's bytes, in a plain text: the secret is masked from its first
/// byte to its last, the line feeds inside included, in a payload field, in any other field and
/// in a returned value; a line feed before or after it stays.
#[test]
fn a_secret_with_line_feeds_between_its_bytes_is_masked_whole_in_a_plain_text() {
    for (text, masked) in [
        ("Key sk-li\nve-7c3a\n9e1f5b2d end", "Key *** end"),
        ("Key sk-live-7c3a9e1f5\n\nb2d end", "Key *** end"),
        ("Key \nsk-live-7c3a9e1f5b2d\n end", "Key \n***\n end"),
        (
            "Key sk-live-7c3a\n9e1f5b2 end",
            "Key sk-live-7c3a\n9e1f5b2 end",
        ),
    ] {
        for key in ["seat_transcript", "integrity"] {
            assert_eq!(sunk(&[KEY], key, text), masked, "{key}");
        }
        assert_eq!(returned(&[KEY], text), json!(masked));
    }
}

/// In a JSON text a line feed is also its escape, a backslash then `n`: the escaped secret is
/// masked across it, a quote of the secret's own escaped too. A backslash the text escaped,
/// then `n`, is no line feed.
#[test]
fn the_escape_of_a_line_feed_counts_in_a_json_text() {
    let quoted = "ab\"cd1234";
    for (value, masked) in [
        ("Key sk-li\nve-7c3a9e1f5b2d end", "Key *** end"),
        ("ab\"c\nd1234 and ab\n\"cd1234", "*** and ***"),
        ("sk-live-7c3a\\n9e1f5b2d", "sk-live-7c3a\\n9e1f5b2d"),
    ] {
        let payload = json!({"value": value}).to_string();
        assert_eq!(
            sunk(&[KEY, quoted], "outcome", &payload),
            json!({"value": masked}).to_string()
        );
    }
}

/// A secret with a line feed of its own, split at another of its bytes, is masked whole, as
/// written and escaped; written without its line feed it is found too, its line feeds counting
/// the same way as the text's.
#[test]
fn a_secret_with_its_own_line_feed_split_at_another_byte_is_masked_whole() {
    let pem = "pem-line-one\npem-line-two";
    for (text, masked) in [
        ("read pem-li\nne-one\npem-line-two then", "read *** then"),
        ("read pem-line-one\npem-l\nine-two then", "read *** then"),
        ("read pem-line-onepem-line-two then", "read *** then"),
    ] {
        assert_eq!(sunk(&[pem], "seat_transcript", text), masked);
        let payload = json!({"value": text}).to_string();
        assert_eq!(
            sunk(&[pem], "outcome", &payload),
            json!({"value": masked}).to_string()
        );
    }
}

/// Two secrets that overlap, as written or across a line feed, are one marker: every hit is
/// found before any is masked, and their union is masked once, so no tail of either survives.
#[test]
fn two_overlapping_secrets_are_masked_as_one_marker() {
    let (first, second) = ("abcdefgh12", "gh12345678");
    for text in [
        "abcdefgh12345678 end",
        "abcdef\ngh12345678 end",
        "abcdefgh1\n2345678 end",
    ] {
        assert_eq!(sunk(&[first, second], "seat_transcript", text), "*** end");
        assert_eq!(returned(&[first, second], text), json!("*** end"));
    }
}

/// A secret of line feeds only is masked where it is written, and adds no hit across line feeds.
#[test]
fn a_secret_of_line_feeds_only_adds_no_hit_across_line_feeds() {
    assert_eq!(sunk(&["\n\n"], "seat_transcript", "a\nb\n\nc"), "a\nb***c");
    assert_eq!(returned(&["\n\n"], "a\nb"), json!("a\nb"));
}

/// A needle under the bound is masked across a line feed in a payload field and never in a field
/// that carries no value, written whole or split.
#[test]
fn a_short_needle_stays_out_of_a_field_that_carries_no_value() {
    let code = "zq7Kx9";
    assert_eq!(
        sunk(&[code], "seat_transcript", "code zq7\nKx9 used"),
        "code *** used"
    );
    for text in ["zq7\nKx9", "zq7Kx9"] {
        assert_eq!(sunk(&[code], "integrity", text), text);
    }
}

/// A secret whose text without its line feeds is shorter than the bound is sought across line
/// feeds only where a short needle is: in a payload field and in a returned value, never in a
/// field that carries no value.
#[test]
fn a_secret_short_without_its_line_feeds_stays_out_of_a_field_that_carries_no_value() {
    let feeds = "\n\n\n\n\n\nab";
    for key in ["integrity", "task"] {
        assert_eq!(sunk(&[feeds], key, "ab and ab"), "ab and ab", "{key}");
    }
    assert_eq!(
        sunk(&[feeds], "seat_transcript", "ab and ab"),
        "*** and ***"
    );
    assert_eq!(returned(&[feeds], "ab and ab"), json!("*** and ***"));
}

/// A secret that overlaps itself, on a text of 1 MiB of its byte broken into lines: the search
/// keeps one range for each run of overlapping occurrences, and the whole text, its line feeds
/// included, becomes one marker.
#[test]
fn a_secret_that_overlaps_itself_keeps_one_range_and_one_marker() {
    let line = "0".repeat(1023);
    let text = vec![line.as_str(); 1024].join("\n");
    assert_eq!(text.len(), (1 << 20) - 1);
    let unbroken = text.replace('\n', "");
    let ranges = super::hits::occurrences(&unbroken, "0000");
    assert_eq!(ranges.len(), 1, "one range");
    assert_eq!(ranges.first(), Some(&(0..unbroken.len())));
    assert_eq!(
        super::hits::occurrences(&text, "0000").len(),
        1024,
        "one per line"
    );
    assert_eq!(sunk(&["0000"], "seat_transcript", &text), "***");
    assert_eq!(returned(&["0000"], &text), json!("***"));
}

/// The bound is the secret's own: a secret whose text without line feeds is shorter than it is
/// sought across line feeds in neither form outside a payload field, even when its escaped form,
/// longer, would pass it.
#[test]
fn the_bound_judges_both_forms_by_the_secrets_own_text() {
    let quoted = "\"a\"b\"c\n\n";
    let text = "x \"a\"b\"c and \\\"a\\\"b\\\"c y";
    assert_eq!(sunk(&[quoted], "integrity", text), text);
    assert_eq!(sunk(&[quoted], "seat_transcript", text), "x *** and *** y");
}

/// A secret that does not overlap itself, said twice with one line feed between, is one marker;
/// two different secrets on two lines are two.
#[test]
fn a_secret_said_twice_across_a_line_feed_is_one_marker() {
    let other = "pk-test-5d1e8c2a9f4b";
    let twice = format!("{KEY}\n{KEY}");
    assert_eq!(sunk(&[KEY], "seat_transcript", &twice), "***");
    assert_eq!(returned(&[KEY], &twice), json!("***"));
    let two = format!("{KEY}\n{other}");
    assert_eq!(sunk(&[KEY, other], "seat_transcript", &two), "***\n***");
    assert_eq!(returned(&[KEY, other], &two), json!("***\n***"));
}
