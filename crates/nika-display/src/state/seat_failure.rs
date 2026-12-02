// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The class of a seat failure, as a failed task's terminal frame records it: the record's
//! `error.details.access.class` inside the frame's `outcome` (`unavailable`, `session`,
//! `refused`, `selection` or `turn_failed`). A reader that would name a seat to pin reads it:
//! a turn a seat served and reported as failed is not one a pin cures, while a seat that was
//! absent or signed out served nothing. The display trusts no frame: an `outcome` past its
//! bound or not that JSON, and a class that is not one short word, fold to none.

use super::{Event, EventKind, TaskRow, str_field};

/// The most bytes of an `outcome` field the fold reads. A failure's outcome holds its error
/// record and its attempts, far below this bound; a longer field is not read.
const FIELD_BYTES: usize = 256 * 1024;

/// The longest class word the fold keeps (the record's longest is `turn_failed`).
const CLASS_CHARS: usize = 32;

/// Fold a terminal frame's access facts into its row, on a success and on a failure alike: the
/// access class of the task's lane, and the class of the seat failure its record names.
pub(super) fn fold(row: &mut TaskRow, event: &Event) {
    if let Some(access) = str_field(event, "access") {
        row.access = Some(access.to_owned());
    }
    row.seat_failure = class_of(event);
}

/// The class a failed task's record names at `error.details.access.class`, when it names one.
/// Any other frame (a success, a skip) names none.
fn class_of(event: &Event) -> Option<String> {
    if event.kind != EventKind::TaskFailed {
        return None;
    }
    let outcome = str_field(event, "outcome").filter(|text| text.len() <= FIELD_BYTES)?;
    let outcome: serde_json::Value = serde_json::from_str(outcome).ok()?;
    let class = outcome
        .pointer("/payload/error/details/access/class")?
        .as_str()?;
    let word = !class.is_empty()
        && class.len() <= CLASS_CHARS
        && class.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    word.then(|| class.to_owned())
}

#[cfg(test)]
mod tests {
    use nika_types::resource::{KeyValue, Value};

    use super::super::RunView;
    use super::*;
    use crate::demo;

    fn frame(kind: EventKind, task: &str, fields: &[(&str, String)]) -> Event {
        let event = demo::bare_event(kind, 10)
            .with_field(KeyValue::new("task", Value::String(task.to_owned())));
        fields.iter().fold(event, |event, (key, value)| {
            event.with_field(KeyValue::new(*key, Value::String(value.clone())))
        })
    }

    fn failed_with(details: &serde_json::Value) -> String {
        serde_json::json!({"class": "failure", "cause": "error", "payload": {
            "error": {"code": "NIKA-INFER-001", "message": "m", "transient": false,
                "details": details}, "attempts": 1}})
        .to_string()
    }

    /// The fold keeps the access class a terminal frame names, on a failure as on a success,
    /// and leaves it absent when the frame names none.
    #[test]
    fn a_terminal_frame_keeps_the_access_class_of_its_lane() {
        let access = |value: &str| vec![("access", value.to_owned())];
        let mut view = RunView::new();
        view.apply(&frame(EventKind::TaskFailed, "seat", &access("harness")));
        view.apply(&frame(EventKind::TaskCompleted, "key", &access("api")));
        view.apply(&frame(EventKind::TaskFailed, "shell", &[]));
        let access: Vec<_> = (view.rows().iter())
            .map(|row| (row.id.as_str(), row.access.as_deref()))
            .collect();
        assert_eq!(
            access,
            [
                ("seat", Some("harness")),
                ("key", Some("api")),
                ("shell", None)
            ]
        );
    }

    /// A failed task's record names the class of its seat failure; the row keeps it. A
    /// failure whose record names none, a success, a malformed or oversized outcome and a
    /// class that is no short word keep none.
    #[test]
    fn a_failed_frame_keeps_the_class_its_record_names() {
        let outcome = |text: String| vec![("outcome", text)];
        let turn = failed_with(&serde_json::json!({"access": {"class": "turn_failed",
            "diagnostic": "NIKA-1805", "category": "service", "retry_offered": false}}));
        let gone = failed_with(&serde_json::json!({"access": {"class": "unavailable",
            "diagnostic": "NIKA-1803"}}));
        let other = failed_with(&serde_json::json!({"partial_output": "half"}));
        let shouted = failed_with(&serde_json::json!({"access": {"class": "Turn Failed"}}));
        let oversized = failed_with(&serde_json::json!({"access": {"class": "turn_failed",
            "pad": "x".repeat(FIELD_BYTES)}}));
        let mut view = RunView::new();
        view.apply(&frame(
            EventKind::TaskFailed,
            "served",
            &outcome(turn.clone()),
        ));
        view.apply(&frame(EventKind::TaskFailed, "absent", &outcome(gone)));
        view.apply(&frame(EventKind::TaskFailed, "cut", &outcome(other)));
        view.apply(&frame(EventKind::TaskCompleted, "ok", &outcome(turn)));
        view.apply(&frame(
            EventKind::TaskFailed,
            "torn",
            &outcome("{\"pay".to_owned()),
        ));
        view.apply(&frame(EventKind::TaskFailed, "loud", &outcome(shouted)));
        view.apply(&frame(EventKind::TaskFailed, "huge", &outcome(oversized)));
        let classes: Vec<_> = (view.rows().iter())
            .map(|row| (row.id.as_str(), row.seat_failure.as_deref()))
            .collect();
        assert_eq!(
            classes,
            [
                ("served", Some("turn_failed")),
                ("absent", Some("unavailable")),
                ("cut", None),
                ("ok", None),
                ("torn", None),
                ("loud", None),
                ("huge", None)
            ]
        );
    }
}
