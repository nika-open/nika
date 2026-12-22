// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The redacted projection — the evidence pack's DEFAULT class (T9).
//! The SLSA/in-toto posture applied to the run journal: an attestation
//! carries the payload's HASH, never the payload. The bundle an
//! auditor takes offline proves the run's INTEGRITY (chain · head ·
//! seal — all computed over the ORIGINAL bytes the operator keeps);
//! the CONTENT (what the model answered · what a tool returned · what
//! a file read) is a separate, operator-side disclosure. Two
//! different asks — the pack says so, never conflates them.
//!
//! Which fields hold content is the runtime's own list
//! ([`fields::content`]): the ones its secret masking reads as carrying a
//! resolved value, and the ones that hold content under a rule of their own.
//! What stays readable is a list too ([`fields::is_structure`]), and a name
//! on neither is redacted: a journal another version wrote never gives its
//! content because this one does not know the field.
//!
//! The walk is per line, three rules:
//!
//! - a line that holds structure alone rides BYTE-VERBATIM: a journal of
//!   such lines projects to its exact bytes, and its chain still re-walks
//!   (the untouched-line law);
//! - any other is re-serialized with each content VALUE replaced by its
//!   placeholder: sha256 over the field's own bytes + the reason in
//!   `unavailable` (the pack's honest-null pattern, turned on content). The
//!   same rule reads the line's own keys (an old settlement record carries
//!   the outputs there) and the seal's `covers`, which names the files a
//!   failed run moved aside. Structural fields — kind · ids · timestamps ·
//!   hashes · chain links · durations · counts · error classes — are never
//!   touched, so the auditor keeps the run's full SHAPE;
//! - a line that is no JSON object (the torn tail of a crash mid-write)
//!   becomes ONE marker object carrying its sha256: a half-written payload
//!   never crosses either.
//!
//! The `chain` fields stay the ORIGINAL ones by design: they attest
//! the linkage of the bytes the operator holds. They do NOT re-walk
//! over the projection (the placeholders change the hashed bytes —
//! that is the construction, not a tamper). VERIFY.md says so plainly,
//! and `trace.projection_sha256` gives the auditor the one offline
//! check the projection itself supports.

use std::borrow::Cow;
use std::collections::BTreeSet;

use nika_runtime::resume::fields;
use serde_json::{Value, json};

use nika_event::source_id::sha256_hex;

/// The marker key naming an unparseable tail line in the projection —
/// NOT `kind`: the line is not an event, it never parsed.
const TAIL_MARKER: &str = "unparseable_tail";

/// The tail marker's `unavailable` reason.
const TAIL_REASON: &str = "the torn final line (a crash mid-write) never parses — its bytes stay with the operator's own journal (VERIFY.md §3)";

/// The keys of a journal's line that hold none of the run's text: an event's
/// own, the chain's link, and the closed words of the settlement record an
/// interrupted run ends on. `fields` is read entry by entry.
const LINE: [&str; 9] = [
    "cause",
    "chain",
    "correlation",
    "execution",
    "id",
    "kind",
    "run",
    "status",
    "timestamp",
];

/// The seal's signed facts, on its event and in the manifest.
const COVERS: &str = "covers";

/// What a seal covers that names no file and quotes no text: hashes, counts,
/// ids and versions. Of `memory`, a store that could not be read says why, and
/// that text can name an entry.
const COVERED: [&str; 9] = [
    "budgets",
    "effects",
    "engine",
    "events",
    "head",
    "memory",
    "receipt_digest",
    "sdk_receipt",
    "workflow",
];

/// One redaction pass's result.
pub(crate) struct Redaction {
    /// `journal.ndjson`'s content on the redacted class.
    pub(crate) projection: String,
    /// The content fields replaced + the tail marker, when minted.
    pub(crate) placeholders: usize,
    /// Every field the pass redacts: the runtime's list, and each name this
    /// journal carries that no list knows.
    pub(crate) fields: BTreeSet<String>,
}

/// The `unavailable` reason one placeholder carries — the pack's
/// honest-null pattern class, per content kind.
fn reason_for(key: &str) -> &'static str {
    match key {
        "output" | "outcome" | "outputs" | "classification" | "seat_transcript"
        | "carried_records" => {
            "redacted — the task payload (model output · tool result · file content) stays with the operator's own journal; this pack proves integrity, not content (VERIFY.md §3)"
        }
        "detail" | "error" | "error_message" | "error_details" | "note" | "why" | "parked"
        | "recovered_from" => {
            "redacted — the failure detail can embed payload text; it stays with the operator's own journal (VERIFY.md §3)"
        }
        "delta" => {
            "redacted — a streamed model chunk stays with the operator's own journal (VERIFY.md §3)"
        }
        "message" | "choices" | "values" | "question" | "answer" => {
            "redacted — what a gate shows can embed resolved task output, and the answer is a person's own words; both stay with the operator's own journal (VERIFY.md §3)"
        }
        "gate" | "entry" | "manifest_error" | "vision_image" | "written_paths" | "quarantine"
        | "child_files" | "changed_since_read" => {
            "redacted — a path, a program or a host can be named after the run's content; it stays with the operator's own journal (VERIFY.md §3)"
        }
        "when" | "because" => {
            "redacted — the text the workflow's file gives here can quote what it judges; it stays with the operator's own journal (VERIFY.md §3)"
        }
        "harness_tool_call"
        | "harness_image_request"
        | "harness_image"
        | "harness_image_folder"
        | "harness_session"
        | "access_refused"
        | "route_receipts"
        | "seat_notices"
        | "tool_call_id" => {
            "redacted — a delegated seat's own record can quote the run's content; it stays with the operator's own journal (VERIFY.md §3)"
        }
        "items" => {
            "redacted — a fan-out's per-item terminals carry each item's failure text; they stay with the operator's own journal (VERIFY.md §3)"
        }
        "warning" => {
            "redacted — a non-fatal diagnostic can quote model output or a path; it stays with the operator's own journal (VERIFY.md §3)"
        }
        _ => {
            "redacted — this version does not know that this field holds none of the run's text; it stays with the operator's own journal (VERIFY.md §3)"
        }
    }
}

/// sha256 over the field's OWN bytes: the string verbatim · the
/// compact JSON for a non-string (payload fields are strings by
/// construction — the fallback keeps the walk total). The disclosure
/// check hashes the same bytes (`VERIFY.md` §3 shows the command).
fn field_digest(value: &Value) -> String {
    match value {
        Value::String(s) => sha256_hex(s.as_bytes()),
        other => sha256_hex(other.to_string().as_bytes()),
    }
}

/// What stands in the pack for `value`, the content of the field `key`.
fn placeholder(key: &str, value: &Value) -> Value {
    json!({ "sha256": field_digest(value), "unavailable": reason_for(key) })
}

/// Redact one entry of an event's `fields`, naming in `named` each field cut:
/// how many placeholders that took.
fn redact_field(entry: &mut Value, named: &mut BTreeSet<String>) -> usize {
    let Some(key) = entry.get("key").and_then(Value::as_str).map(str::to_owned) else {
        *entry = placeholder("", entry);
        return 1;
    };
    let Some(value) = entry.get_mut("value") else {
        return 0;
    };
    if key == COVERS
        && let Some(mut covers) = (value.as_str())
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .filter(Value::is_object)
    {
        let cut = redact_covers(&mut covers, named);
        if cut > 0 {
            *value = Value::String(covers.to_string());
        }
        return cut;
    }
    if key != COVERS && fields::is_structure(&key) {
        return 0;
    }
    *value = placeholder(&key, value);
    named.insert(key);
    1
}

/// Redact the parsed `covers` of a seal: each fact it names a file in, or that
/// this version does not know, rides as its sha256 (over the compact JSON);
/// every other rides as signed. The signature is the export's to judge, over
/// the original bytes.
pub(super) fn redact_covers(covers: &mut Value, named: &mut BTreeSet<String>) -> usize {
    let mut cut = 0;
    for (key, value) in covers.as_object_mut().into_iter().flatten() {
        if !COVERED.contains(&key.as_str()) {
            *value = placeholder(key, value);
            named.insert(format!("{COVERS}.{key}"));
            cut += 1;
        } else if key == "memory" {
            let stores = value.get_mut("stores").and_then(Value::as_array_mut);
            for error in (stores.into_iter().flatten()).filter_map(|store| store.get_mut("error")) {
                *error = placeholder("error", error);
                named.insert(format!("{COVERS}.memory.stores.error"));
                cut += 1;
            }
        }
    }
    cut
}

/// Redact one line: byte-verbatim when it holds structure alone,
/// re-serialized with placeholders when it does not. The trailing `\r` of
/// a CRLF survivor rides back where it was.
fn redact_line<'l>(line: &'l str, named: &mut BTreeSet<String>) -> (Cow<'l, str>, usize) {
    if line.trim().is_empty() {
        return (Cow::Borrowed(line), 0);
    }
    let (body, cr) = line.strip_suffix('\r').map_or((line, ""), |b| (b, "\r"));
    let Ok(Value::Object(mut record)) = serde_json::from_str::<Value>(body) else {
        let marker = json!({
            TAIL_MARKER: true,
            "sha256": sha256_hex(body.as_bytes()),
            "unavailable": TAIL_REASON,
        });
        return (Cow::Owned(format!("{marker}{cr}")), 1);
    };
    let mut n = 0;
    for (key, value) in &mut record {
        if key == "fields" && value.is_array() {
            for entry in value.as_array_mut().into_iter().flatten() {
                n += redact_field(entry, named);
            }
        } else if !LINE.contains(&key.as_str()) {
            *value = placeholder(key, value);
            named.insert(key.clone());
            n += 1;
        }
    }
    if n == 0 {
        (Cow::Borrowed(line), 0)
    } else {
        (Cow::Owned(format!("{}{cr}", Value::Object(record))), n)
    }
}

/// Project the whole journal: same line count, same order, the
/// newline shape preserved byte for byte (a torn tail has no trailing
/// newline; the projection adds none either).
pub(crate) fn redact_journal(raw: &str) -> Redaction {
    let mut fields: BTreeSet<String> = (fields::content().into_iter()).map(str::to_owned).collect();
    let mut projection = String::with_capacity(raw.len());
    let mut placeholders = 0;
    let mut rest = raw;
    loop {
        if let Some(idx) = rest.find('\n') {
            let (line, n) = redact_line(&rest[..idx], &mut fields);
            projection.push_str(&line);
            projection.push('\n');
            placeholders += n;
            rest = &rest[idx + 1..];
        } else {
            if !rest.is_empty() {
                let (line, n) = redact_line(rest, &mut fields);
                projection.push_str(&line);
                placeholders += n;
            }
            break;
        }
    }
    Redaction {
        projection,
        placeholders,
        fields,
    }
}
