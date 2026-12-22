// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The ONE tolerant NDJSON trace reader — every static consumer
//! (`--resume` · `trace show` · the store scan · the forecast gather ·
//! the DAP replayer) parses through THIS fold: a torn tail keeps its
//! valid prefix, a dead FIRST line refuses. Descended from the run
//! verb's resume module (2026-07-09 · the nika-dap split) so the
//! forensics plane has one home; nika-cli re-exports it at the old
//! path (zero call-site churn).
//!
//! A whole frame whose kind this build does not read is skipped and
//! counted, never taken for a torn tail: the frames after it are still
//! read. A kind is a wire slug (`[a-z0-9_]`, at most 64 bytes); anything
//! else in its place is a malformed line, and so the end of the prefix.

use std::collections::BTreeMap;

use nika_event::{Event, EventKind};

/// A recovered NDJSON trace — the valid prefix + an optional truncation
/// note (a crashed run leaves a half-written last line; recovering the
/// prefix is the whole point of a flight recorder).
#[derive(Debug)]
#[non_exhaustive]
pub struct RecoveredTrace {
    /// The parsed events, in journal order.
    pub events: Vec<Event>,
    /// Present when the tail was truncated/corrupt — a human diagnostic
    /// (the caller routes it to stderr).
    pub truncated_note: Option<String>,
    /// The frames skipped because this build does not read their kind,
    /// counted by kind: at most [`MAX_SKIPPED_KINDS`] kinds by name, the
    /// rest under [`OTHER_KINDS`].
    pub skipped_kinds: BTreeMap<String, usize>,
}

impl RecoveredTrace {
    /// Assemble a recovered trace (invariant #19: every
    /// `#[non_exhaustive]` struct constructs through `new`, never a
    /// literal — the field set stays free to grow).
    #[must_use]
    pub fn new(events: Vec<Event>, truncated_note: Option<String>) -> Self {
        Self {
            events,
            truncated_note,
            skipped_kinds: BTreeMap::new(),
        }
    }

    /// The same trace, with the frames skipped for their kind counted.
    #[must_use]
    pub fn with_skipped_kinds(mut self, skipped_kinds: BTreeMap<String, usize>) -> Self {
        self.skipped_kinds = skipped_kinds;
        self
    }

    /// A human diagnostic naming the frames skipped for their kind, if any
    /// (the caller routes it beside the truncation note).
    #[must_use]
    pub fn skipped_note(&self, label: &str) -> Option<String> {
        if self.skipped_kinds.is_empty() {
            return None;
        }
        let total: usize = self.skipped_kinds.values().sum();
        let kinds = (self.skipped_kinds.iter())
            .map(|(kind, n)| format!("{kind} ×{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!(
            "{label}: {total} frame(s) of a kind this build does not read were skipped ({kinds})"
        ))
    }
}

/// Why a trace could not be recovered AT ALL — the valid-prefix fold
/// found nothing to keep. A torn tail is NOT this error: it rides
/// [`RecoveredTrace::truncated_note`] beside the recovered prefix.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RecoverError {
    /// The FIRST non-blank line is not a valid event — not a journal.
    #[error("{label}:{line}: bad event: {source}")]
    BadFirstLine {
        /// The caller's file label (path or display name).
        label: String,
        /// 1-based FILE line number.
        line: usize,
        /// The parse failure on that line.
        source: serde_json::Error,
    },
    /// No events at all.
    #[error("{label}: empty trace")]
    Empty {
        /// The caller's file label (path or display name).
        label: String,
    },
}

/// Parse an NDJSON trace, tolerating a truncated/corrupt TAIL. Stops at
/// the first bad line and returns the valid prefix; a bad FIRST line
/// (nothing recovered) or an empty trace is a genuinely unreadable
/// trace and errors.
///
/// # Errors
///
/// [`RecoverError`] — its `Display` names the file + line (the
/// environment class every consumer renders).
pub fn recover_events(raw: &str, label: &str) -> Result<RecoveredTrace, RecoverError> {
    let mut events = Vec::new();
    let mut truncated_note = None;
    let mut skipped_kinds = BTreeMap::new();
    for (lineno, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Event>(line) {
            Ok(event) => events.push(event),
            Err(e) => {
                // 0.116.0 writes a stdout settlement envelope (`run_settled`)
                // through the journal sink. It is not an `Event` (no `id`).
                // Skip it; a torn Event tail still truncates.
                if is_run_settlement(line) {
                    continue;
                }
                if let Some(kind) = unread_kind(line) {
                    let named = skipped_kinds.contains_key(&kind)
                        || skipped_kinds.len() < MAX_SKIPPED_KINDS;
                    let key = if named { kind } else { OTHER_KINDS.to_owned() };
                    *skipped_kinds.entry(key).or_insert(0) += 1;
                    continue;
                }
                if events.is_empty() {
                    return Err(RecoverError::BadFirstLine {
                        label: label.to_owned(),
                        line: lineno + 1,
                        source: e,
                    });
                }
                truncated_note = Some(format!(
                    "{label}:{}: trace truncated ({e}) — recovered {} event(s)",
                    lineno + 1,
                    events.len()
                ));
                break;
            }
        }
    }
    if events.is_empty() {
        return Err(RecoverError::Empty {
            label: label.to_owned(),
        });
    }
    Ok(RecoveredTrace::new(events, truncated_note).with_skipped_kinds(skipped_kinds))
}

/// The most kinds [`RecoveredTrace::skipped_kinds`] names; past them, frames
/// count under [`OTHER_KINDS`].
pub const MAX_SKIPPED_KINDS: usize = 16;

/// The key frames of the kinds past [`MAX_SKIPPED_KINDS`] count under (never a
/// wire slug, so never a kind's own name).
pub const OTHER_KINDS: &str = "(other kinds)";

/// Whether `kind` reads as a wire slug: `[a-z0-9_]`, 1 to 64 bytes.
fn is_slug(kind: &str) -> bool {
    (1..=64).contains(&kind.len())
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The kind of a whole frame this build does not read: a JSON object whose
/// kind is a wire slug this build does not know, and that decodes as an
/// event once its kind is one this build knows. `None` for a torn or
/// malformed line, which stays the end of the readable prefix.
fn unread_kind(line: &str) -> Option<String> {
    let mut value = serde_json::from_str::<serde_json::Value>(line).ok()?;
    let kind = value.get("kind")?.as_str()?.to_owned();
    if !is_slug(&kind)
        || serde_json::from_value::<EventKind>(serde_json::Value::String(kind.clone())).is_ok()
    {
        return None;
    }
    let known = serde_json::Value::String(EventKind::TaskStarted.as_str().to_owned());
    *value.get_mut("kind")? = known;
    serde_json::from_value::<Event>(value).ok().map(|_| kind)
}

/// Load a journal file and tolerantly recover its events (the file
/// half of [`recover_events`] — the static trace readers share it), the
/// values it keeps beside it read back ([`crate::spill::rehydrate`]: one
/// missing or altered keeps its digest).
///
/// # Errors
///
/// A reason string when the file cannot be read or the recovery
/// refuses (garbage from line one).
pub fn load_events(trace: &str) -> Result<Vec<Event>, String> {
    load_with_kept(trace).map(|(events, _)| events)
}

/// [`load_events`], with what became of the values kept beside the journal:
/// a reader that shows one says why it is not there
/// ([`crate::spill::Rehydrated::why`]).
///
/// # Errors
///
/// As [`load_events`].
pub fn load_with_kept(trace: &str) -> Result<(Vec<Event>, crate::spill::Rehydrated), String> {
    let raw = std::fs::read_to_string(trace) // seam-bypass-ok: L4 verb reading the journal it folds
        .map_err(|e| format!("cannot read {trace}: {e}"))?;
    let mut recovered = recover_events(&raw, trace).map_err(|e| e.to_string())?;
    let kept = crate::spill::rehydrate(&mut recovered.events, std::path::Path::new(trace));
    Ok((recovered.events, kept))
}

fn is_run_settlement(line: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return false;
    };
    value.get("kind").and_then(|k| k.as_str()) == Some("run_settled")
}

/// The first wire-code-shaped token in a failure detail (`NIKA-INFER-001`
/// · `DAG-003`) — uppercase segments joined by dashes, at least two
/// (descended from `verbs::trace::peek` 2026-07-21 · the 15k wall —
/// the autopsy's teach line asks this, never the journal's prose).
#[must_use]
pub fn first_wire_code(detail: &str) -> Option<&str> {
    detail
        .split([' ', '·', ':', '(', ')'])
        .map(str::trim)
        .find(|t| {
            t.len() >= 5
                && t.contains('-')
                && t.split('-').count() >= 2
                && t.split('-').all(|s| {
                    !s.is_empty()
                        && s.bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recover_events_keeps_the_valid_prefix_of_a_torn_trace() {
        // One valid journal line, hand-shaped on the wire dialect — the
        // test proves DESERIALIZATION, so it starts from raw JSON.
        let line = serde_json::json!({
            "id": {"uuid": "01912345-0000-7000-8000-000000000001"},
            "timestamp": 1000, "kind": "task_completed",
            "run": null, "correlation": null, "fields": []
        })
        .to_string();
        let raw = format!("{line}\n{line}\n{{\"id\":{{\"uuid\":\"torn");
        let recovered = recover_events(&raw, "t").expect("prefix recovers");
        assert_eq!(recovered.events.len(), 2);
        let note = recovered.truncated_note.expect("the tear is surfaced");
        assert!(
            note.starts_with("t:3:") && note.contains("recovered 2 event(s)"),
            "the note names the 1-based FILE line of the tear: {note}"
        );

        let err = recover_events("{not json\n", "t").expect_err("bad first line");
        assert!(
            err.to_string().starts_with("t:1: bad event:"),
            "the error names the 1-based FILE line: {err}"
        );
        assert!(recover_events("", "t").is_err(), "empty trace");
    }

    #[test]
    fn a_frame_of_a_kind_this_engine_does_not_read_is_skipped_not_a_tear() {
        let frame = |kind: &str| {
            serde_json::json!({
                "id": {"uuid": "01912345-0000-7000-8000-000000000001"},
                "timestamp": 1000, "kind": kind,
                "run": null, "correlation": null, "fields": []
            })
            .to_string()
        };
        let raw = [
            frame("workflow_started"),
            frame("approval_decided"),
            frame("a_later_kind"),
            frame("task_completed"),
            frame("a_later_kind"),
            frame("another_later_kind"),
            frame("workflow_completed"),
        ]
        .join("\n");
        let recovered = recover_events(&raw, "t").expect("recovers");
        let kinds: Vec<&str> = recovered.events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "workflow_started",
                "approval_decided",
                "task_completed",
                "workflow_completed"
            ],
            "every frame after an unread kind is still read"
        );
        assert!(
            recovered.truncated_note.is_none(),
            "an unread kind is no tear"
        );
        assert_eq!(
            recovered.skipped_kinds,
            BTreeMap::from([
                ("a_later_kind".to_owned(), 2),
                ("another_later_kind".to_owned(), 1)
            ])
        );
        assert_eq!(
            recovered.skipped_note("t").as_deref(),
            Some(
                "t: 3 frame(s) of a kind this build does not read were skipped \
                 (a_later_kind ×2, another_later_kind ×1)"
            )
        );

        // A malformed frame whose kind is unknown is still the tear.
        let torn = format!(
            "{}\n{{\"kind\":\"a_later_kind\",\"id\":7}}\n{}",
            frame("workflow_started"),
            frame("task_completed")
        );
        let recovered = recover_events(&torn, "t").expect("prefix");
        assert_eq!(recovered.events.len(), 1);
        let note = recovered.truncated_note.expect("the tear is said");
        assert!(
            note.starts_with("t:2: trace truncated (")
                && note.ends_with(") — recovered 1 event(s)"),
            "the note names line 2 and the one event before it: {note}"
        );
        assert!(recovered.skipped_kinds.is_empty());
        assert!(
            RecoveredTrace::new(Vec::new(), None)
                .skipped_note("t")
                .is_none()
        );
    }

    fn frame_of(kind: &str) -> String {
        serde_json::json!({
            "id": {"uuid": "01912345-0000-7000-8000-000000000001"},
            "timestamp": 1000, "kind": kind,
            "run": null, "correlation": null, "fields": []
        })
        .to_string()
    }

    #[test]
    fn a_known_kind_with_a_bad_payload_and_a_kind_that_is_no_slug_are_tears() {
        let bad_payload = serde_json::json!({
            "id": {"uuid": "01912345-0000-7000-8000-000000000001"},
            "timestamp": "never", "kind": "task_completed",
            "run": null, "correlation": null, "fields": []
        })
        .to_string();
        for (name, middle) in [
            ("a known kind, bad payload", bad_payload),
            ("a terminal escape", frame_of("\u{1b}]0;x\u{7}")),
            ("upper case", frame_of("A_Later_Kind")),
            ("too long", frame_of(&"k".repeat(65))),
            ("empty", frame_of("")),
        ] {
            let raw = format!(
                "{}\n{middle}\n{}",
                frame_of("workflow_started"),
                frame_of("task_completed")
            );
            let recovered = recover_events(&raw, "t").expect("prefix");
            assert_eq!(recovered.events.len(), 1, "{name}: the line is the tear");
            assert!(recovered.truncated_note.is_some(), "{name}");
            assert!(recovered.skipped_kinds.is_empty(), "{name}");
        }
    }

    #[test]
    fn past_sixteen_kinds_the_rest_count_as_other_kinds() {
        let mut lines = vec![frame_of("workflow_started")];
        for i in 0..20 {
            lines.push(frame_of(&format!("later_kind_{i:02}")));
        }
        lines.push(frame_of("later_kind_00"));
        lines.push(frame_of("workflow_completed"));
        let recovered = recover_events(&lines.join("\n"), "t").expect("recovers");
        assert_eq!(recovered.events.len(), 2);
        assert_eq!(recovered.skipped_kinds.len(), MAX_SKIPPED_KINDS + 1);
        assert_eq!(recovered.skipped_kinds.get("later_kind_00"), Some(&2));
        assert_eq!(recovered.skipped_kinds.get(OTHER_KINDS), Some(&4));
        assert_eq!(recovered.skipped_kinds.values().sum::<usize>(), 21);
    }

    #[test]
    fn recover_events_skips_the_run_settled_envelope() {
        let event = serde_json::json!({
            "id": {"uuid": "01912345-0000-7000-8000-000000000001"},
            "timestamp": 1000, "kind": "workflow_paused",
            "run": null, "correlation": null, "fields": []
        })
        .to_string();
        let settlement = serde_json::json!({
            "kind": "run_settled",
            "status": "paused",
            "outputs": {},
            "chain": "abc"
        })
        .to_string();
        let raw = format!("{event}\n{settlement}\n{event}\n");
        let recovered = recover_events(&raw, "t").expect("settlement is not a tear");
        assert_eq!(recovered.events.len(), 2);
        assert!(recovered.truncated_note.is_none(), "{recovered:?}");
    }
}
