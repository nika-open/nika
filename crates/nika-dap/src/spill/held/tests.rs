// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a resume holds of the values kept beside a journal: each one once, within a bound, and
//! never another value in the place of one it does not read.

#![allow(clippy::expect_used)]

use nika_event::EventKind;
use nika_types::id::EventId;
use nika_types::resource::{KeyValue, Value as FieldValue};
use nika_types::timestamp::Timestamp;

use super::*;

/// A frame whose `keys` are kept as files of `dir` holding `values`.
fn citing(dir: &Path, values: &[(&str, &str)]) -> Event {
    std::fs::create_dir_all(dir).expect("the folder of values");
    let mut event = Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(1),
        EventKind::TaskCompleted,
    );
    let mut keys = Vec::new();
    for (key, value) in values {
        let digest = nika_event::source_id::sha256_hex(value.as_bytes());
        std::fs::write(dir.join(&digest), value).expect("a kept value");
        event = event.with_field(KeyValue::new(
            *key,
            FieldValue::string(format!("sha256:{digest}")),
        ));
        keys.push(*key);
    }
    event.with_field(KeyValue::new(
        SPILLED_FIELDS,
        FieldValue::string(serde_json::to_string(&keys).expect("keys")),
    ))
}

fn beside(most: u64) -> (tempfile::TempDir, PathBuf, HeldValues) {
    let tmp = tempfile::tempdir().expect("dir");
    let journal = tmp.path().join("run.ndjson");
    let dir = values_dir(&journal);
    let held = HeldValues::beside(&journal, most);
    (tmp, dir, held)
}

/// Forty citations of one output hold it once: they share one parsed value, within a bound one
/// byte under two copies.
#[test]
fn an_output_cited_by_many_tasks_is_held_once() {
    let text = serde_json::to_string(&"x".repeat(1000)).expect("text");
    let size = u64::try_from(text.len()).expect("size");
    let (_tmp, dir, mut held) = beside(2 * size - 1);
    let event = citing(&dir, &[("output", &text)]);
    let first = held.output(&event).expect("held").expect("a value");
    for _ in 1..40 {
        let again = held.output(&event).expect("held").expect("a value");
        assert!(Arc::ptr_eq(&first, &again));
    }
    assert_eq!(held.held, size);
    // Another value of that size does not fit beside it, and says so.
    let other = serde_json::to_string(&"y".repeat(1000)).expect("text");
    let refused = held.output(&citing(&dir, &[("output", &other)]));
    let expected = Unheld {
        field: "output".to_owned(),
        bytes: size,
        held: size,
        most: 2 * size - 1,
    };
    assert_eq!(refused, Err(expected));
}

/// The size is judged before a byte is read: a file far over the bound is refused at once.
#[test]
fn a_value_over_the_bound_is_named_with_its_size_and_never_read() {
    let (_tmp, dir, mut held) = beside(4096 * 1024 * 1024);
    let event = citing(&dir, &[("output", "\"small\"")]);
    let digest = nika_event::source_id::sha256_hex(b"\"small\"");
    std::fs::File::options()
        .write(true)
        .open(dir.join(digest))
        .and_then(|file| file.set_len(5120 * 1024 * 1024))
        .expect("a sparse file");
    let refused = held.output(&event).expect_err("over the bound");
    assert_eq!(
        refused.to_string(),
        "its `output` is 5120.0 MiB, and a resume holds at most 4096.0 MiB"
    );
    assert!(held.unresolved.is_empty(), "it is not a missing value");
}

/// A missing or altered value reads as absent, is said once per citation, and its file is not
/// read again. An `items` text stays the digest the line carries, never nothing.
#[test]
fn an_altered_value_is_absent_and_is_read_once() {
    let (_tmp, dir, mut held) = beside(1 << 20);
    let event = citing(&dir, &[("output", "[1]"), ("items", "[]")]);
    for key in ["[1]", "[]"] {
        let digest = nika_event::source_id::sha256_hex(key.as_bytes());
        std::fs::write(dir.join(digest), "[2]").expect("altered");
    }
    assert_eq!(held.output(&event), Ok(None));
    let read = held.held;
    assert_eq!(held.output(&event), Ok(None));
    assert_eq!(held.held, read, "nothing is read a second time");
    let items = held.text(&event, "items").expect("held").expect("a text");
    assert!(items.starts_with("sha256:"), "{items}");
    assert!(held.unverified_in(&event));
    assert_eq!(held.unresolved.len(), 2, "{:?}", held.unresolved);
    assert!(held.unresolved[0].starts_with("task_completed.output sha256:"));
}

/// A folder, or anything else that is no file, in the place of a value is an altered value.
#[test]
fn what_is_not_a_file_holds_no_value() {
    let (_tmp, dir, mut held) = beside(1 << 20);
    let event = citing(&dir, &[("output", "[1]")]);
    let digest = nika_event::source_id::sha256_hex(b"[1]");
    std::fs::remove_file(dir.join(&digest)).expect("removed");
    std::fs::create_dir(dir.join(&digest)).expect("a folder");
    assert_eq!(held.output(&event), Ok(None));
    assert_eq!(held.unresolved.len(), 1);
}

/// An outcome is held without the value its task returned, which its `output` holds already.
#[test]
fn an_outcome_is_held_without_the_value_it_repeats() {
    let value = "x".repeat(4000);
    let text = serde_json::json!({
        "class": "success", "cause": "normal", "payload": {"attempts": 3, "value": value},
    })
    .to_string();
    let (_tmp, dir, mut held) = beside(8192);
    let event = citing(&dir, &[("outcome", &text)]);
    for _ in 0..20 {
        let outcome = held.outcome(&event).expect("held").expect("an outcome");
        assert_eq!(
            *outcome,
            serde_json::json!({
                "class": "success", "cause": "normal", "payload": {"attempts": 3},
            })
        );
    }
    assert!(held.held < 2000, "{} bytes for twenty of them", held.held);
}

/// Events that hold their values inline are read as they are.
#[test]
fn a_line_that_keeps_nothing_beside_the_journal_is_read_whole() {
    let mut held = HeldValues::default();
    let digest = format!("sha256:{}", "a".repeat(64));
    let event = Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(1),
        EventKind::TaskCompleted,
    )
    .with_field(KeyValue::new("output", FieldValue::string("[1,2]")))
    .with_field(KeyValue::new("items", FieldValue::string(digest.clone())));
    let output = held.output(&event).expect("held").expect("a value");
    assert_eq!(*output, serde_json::json!([1, 2]));
    let items = held.text(&event, "items").expect("held").expect("a text");
    assert_eq!(items, digest, "a text that looks like a digest is a text");
}
