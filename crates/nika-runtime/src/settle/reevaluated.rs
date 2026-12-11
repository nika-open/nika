// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The frames of a recovered task evaluated again on resume (spec 17 §a
//! recovered task on resume, rule 4): `task_recovered` with the recorded
//! `code` and `reevaluated: true`, then `task_completed` with outcome
//! `success`/`recovered`, the recorded `recovered_from` and attempts,
//! `duration_ms: 0` and the resume fields. No `task_started` precedes them,
//! and they carry no cost, usage, tokens or stopped call: the leg that ran
//! the action counted those. A render that failed settles `task_failed` with
//! its own error and the recorded attempts, with no start and no spend; so
//! does a render that waits for a task that can never settle, and a recovery
//! a declared compatibility refuses (rule 6). That `task_failed` keeps the
//! mark, with no value, so the next leg judges the task by the same section.

use std::collections::BTreeMap;

use nika_event::EventKind;
use serde_json::Value;

use crate::record::{self, TaskErrorRecord, TaskRecord, TaskStatus, TerminalCause};
use crate::stamp::{EventSink, Stamper};
use crate::task::{FanItems, Reevaluated};
use crate::{FieldValue, emit, emit_task, i, resume, s};

/// The note the frames of a recovery evaluated again carry.
const NOTE: &str = "recover · evaluated again";

/// Settle `again` for task `id`: its frames, and the record downstream reads
/// (with its `output:` bindings `named`, its stamp and its label).
pub(super) fn settle(
    id: &str,
    again: Reevaluated,
    (named, stamp, integrity): (
        BTreeMap<String, Value>,
        Option<&resume::ResumeStamp>,
        &nika_cap::Integrity,
    ),
    ok: &mut bool,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) -> TaskRecord {
    let Reevaluated {
        settled,
        identity,
        recovered_from,
        attempts,
        items,
        evaluated,
        awaits: _,
    } = again;
    let mut record = match settled {
        Ok(value) => {
            let stamp = stamp.map(|stamp| stamp.with_recover_identity(identity));
            let mut record = recovered_record(value, recovered_from, attempts, items.as_ref());
            record.integrity = integrity.clone();
            emit_value(
                id,
                &mut record,
                (stamp.as_ref(), items.as_ref()),
                stamper,
                sink,
            );
            record
        }
        Err(error) => {
            *ok = false;
            let mark = (&recovered_from, stamp, items.as_ref(), evaluated);
            settle_failed(id, error, (attempts, integrity), mark, stamper, sink)
        }
    };
    record.named = named;
    record
}

/// The record of a recovery evaluated again that settled with `value`.
fn recovered_record(
    value: Value,
    recovered_from: TaskErrorRecord,
    attempts: u32,
    items: Option<&FanItems>,
) -> TaskRecord {
    let mut record = TaskRecord::unran(TaskStatus::Success, TerminalCause::Recovered);
    record.attempts = Some(attempts);
    record.duration_ms = Some(0);
    record.recovered_items = items.map_or(1, |fan| fan.recovered);
    record.error = Some(recovered_from.clone());
    record.recovered_from = Some(recovered_from);
    record.output = value;
    record
}

/// `task_recovered` (`reevaluated: true`) then `task_completed` for
/// `record`, a recovery evaluated again that settled with a value, with its
/// stamp and its recorded `items` rows.
fn emit_value(
    id: &str,
    record: &mut TaskRecord,
    (stamp, items): (Option<&resume::ResumeStamp>, Option<&FanItems>),
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) {
    let code = (record.recovered_from.as_ref()).map_or("", |error| error.code.as_str());
    emit(
        stamper,
        sink,
        EventKind::TaskRecovered,
        &[
            ("task", s(id)),
            ("code", s(code)),
            (resume::fields::REEVALUATED, FieldValue::Bool(true)),
        ],
    );
    let mut fields = vec![("task", s(id)), ("note", s(NOTE)), ("duration_ms", i(0))];
    let journaled = emit_task::journaled(&record.output);
    if let Some(stamp) = stamp {
        let text = serde_json::to_string(journaled.as_ref()).unwrap_or_else(|_| "null".to_owned());
        emit_task::push_resume_fields(&mut fields, stamp, &text, true);
    }
    if let Some(fan) = items {
        crate::emit_items::push(&mut fields, id, &fan.json, stamper, sink);
    }
    fields.push(("outcome", s(&record::outcome_json_with(record, &journaled))));
    emit_task::push_integrity_fields(&mut fields, record);
    record.ended_at = Some(emit(stamper, sink, EventKind::TaskCompleted, &fields));
}

/// `task_failed` for a recovery a resume settled `failure` with `error`
/// without running its action, its render failed (`evaluated`) or refused
/// by rule 6: the recorded attempts, no start and no spend. The frame keeps
/// the mark with no value (spec 17 rule 2): `reevaluated` where the leg
/// rendered `recover:`, the recorded `recovered_from`, the stamp's hashes and
/// the recorded `items` rows; never an output or an identity.
fn settle_failed(
    id: &str,
    error: TaskErrorRecord,
    (attempts, integrity): (u32, &nika_cap::Integrity),
    (recovered_from, stamp, items, evaluated): (
        &TaskErrorRecord,
        Option<&resume::ResumeStamp>,
        Option<&FanItems>,
        bool,
    ),
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) -> TaskRecord {
    let cause = record::failure_cause(&error, attempts);
    let mut record = TaskRecord::unran(TaskStatus::Failure, cause);
    record.integrity = integrity.clone();
    record.attempts = Some(attempts);
    record.duration_ms = Some(0);
    let detail = format!("{} · {}", error.code, error.message);
    record.error = Some(error);
    let mut fields = vec![
        ("task", s(id)),
        ("note", s(NOTE)),
        ("detail", s(&detail)),
        ("duration_ms", i(0)),
    ];
    if evaluated {
        fields.push((resume::fields::REEVALUATED, FieldValue::Bool(true)));
    }
    let repaired = serde_json::json!({
        "code": recovered_from.code,
        "message": recovered_from.message,
        "transient": recovered_from.transient,
    });
    fields.push((resume::fields::RECOVERED_FROM, s(&repaired.to_string())));
    if let Some(stamp) = stamp {
        fields.push((resume::fields::DEF_HASH, s(&stamp.def_hash)));
        fields.push((resume::fields::INPUT_HASH, s(&stamp.input_hash)));
        if let Some(core) = stamp.def_hash_core() {
            fields.push((resume::fields::DEF_HASH_CORE, s(core)));
        }
    }
    if let Some(fan) = items {
        crate::emit_items::push(&mut fields, id, &fan.json, stamper, sink);
    }
    fields.push(("outcome", s(&record::outcome_json(&record))));
    emit_task::push_integrity_fields(&mut fields, &record);
    record.ended_at = Some(emit(stamper, sink, EventKind::TaskFailed, &fields));
    record
}
