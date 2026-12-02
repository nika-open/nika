// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The fold over records whose output withholds opaque bytes: the journal
//! kept their length and digest, never the bytes, so such a record never
//! enters the plan and its task runs. A record that holds its bytes inline
//! (an earlier engine's journal) folds as it always did.

#![allow(clippy::expect_used)]

use nika_types::id::EventId;
use nika_types::resource::KeyValue;
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;

/// The sha256 of the four bytes `00 ff 68 69`, whose base64 is `AP9oaQ==`.
const FOUR_SHA: &str = "c2e3bc8f9da2ee3ce16154800840a917a9effdcbf1020f6346412903055afa51";

/// A journaled success of `task` with its resume identity and `output`.
fn settled(kind: EventKind, task: &str, output: &Value) -> Event {
    let text = FieldValue::String;
    Event::new(EventId::new(Uuid::nil()), Timestamp::from_unix_ms(0), kind)
        .with_field(KeyValue::new("task", text(task.to_owned())))
        .with_field(KeyValue::new(fields::DEF_HASH, text("d".repeat(64))))
        .with_field(KeyValue::new(fields::INPUT_HASH, text("f".repeat(64))))
        .with_field(KeyValue::new(fields::OUTPUT, text(output.to_string())))
}

/// What the journal carries in place of the four bytes.
fn withheld() -> Value {
    json!({
        "bytes_base64": null,
        "bytes_withheld": {"len": 4, "sha256": FOUR_SHA},
        "len": 4,
    })
}

/// The same read as an earlier engine journaled it: the bytes inline.
fn inline() -> Value {
    json!({"bytes_base64": "AP9oaQ==", "len": 4})
}

#[test]
fn a_record_that_withholds_bytes_is_never_served() {
    let events = [
        settled(EventKind::TaskCompleted, "r", &withheld()),
        settled(EventKind::TaskCompleted, "w", &json!("./out/page.bin")),
        // At any depth, on a cache hit too, and without a measure.
        settled(
            EventKind::TaskCacheHit,
            "pages",
            &json!([{"n": 1}, {"file": withheld()}]),
        ),
        settled(
            EventKind::TaskCompleted,
            "odd",
            &json!({"bytes_base64": null, "bytes_withheld": {}}),
        ),
    ];
    let fold = fold_plan(&events);
    assert_eq!(
        fold.plan.keys().collect::<Vec<_>>(),
        ["w"],
        "only the record that holds its whole value is served"
    );
    assert_eq!(fold.withheld, 3);
    assert_eq!((fold.keyless, fold.unreadable), (0, 0));
}

#[test]
fn inline_bytes_from_an_older_journal_still_serve() {
    let events = [
        settled(EventKind::TaskCompleted, "r", &inline()),
        settled(EventKind::TaskCompleted, "w", &json!("./out/page.bin")),
    ];
    let fold = fold_plan(&events);
    assert_eq!(fold.plan["r"].output, inline(), "served with its bytes");
    assert!(fold.plan.contains_key("w"));
    assert_eq!(fold.withheld, 0);
}

/// One file can carry a run and its resume appended: the last record of a
/// task decides, so bytes an earlier record held are not served once a
/// later record of the same task withholds them.
#[test]
fn the_last_record_of_a_task_decides_whether_its_bytes_are_served() {
    let then_withheld = [
        settled(EventKind::TaskCompleted, "r", &inline()),
        settled(EventKind::TaskCompleted, "r", &withheld()),
    ];
    let fold = fold_plan(&then_withheld);
    assert!(fold.plan.is_empty(), "the later record withholds them");
    assert_eq!(fold.withheld, 1);

    let then_inline = [
        settled(EventKind::TaskCompleted, "r", &withheld()),
        settled(EventKind::TaskCompleted, "r", &inline()),
    ];
    assert_eq!(fold_plan(&then_inline).plan["r"].output, inline());
}
