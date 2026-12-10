// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A recovery a pause leaves waiting (spec 17 §a recovered task on resume,
//! rule 5). The task has no terminal frame in the leg that pauses. What it
//! ran is journaled at the pause, before `workflow_paused`, in the order a
//! live settle uses (`task_started`, the `declassify` receipts, the
//! `permit_checked` decisions, the `task_retrying` frames, the agent
//! observation rows), and the pause frame names it in a row of its `parked`
//! array: its error's `code`, `message` and `transient`, its `attempts`, its
//! three hashes and its spend (`cost_usd`), never its rendered `with:`. A
//! recovery evaluated again that waits again ran nothing in its leg: it
//! journals only its row, with the recorded error and attempts and no spend.

use serde_json::{Map, Value, json};

use crate::record::TaskErrorRecord;
use crate::resume::{ResumeStamp, fields};
use crate::stamp::{EventSink, Stamper};
use crate::{EventKind, emit, s};

use super::{Origin, Parked, ParkedRecoveries};

impl ParkedRecoveries {
    /// Journal every recovery still waiting at a pause, in task-id order,
    /// and give its `parked` rows as one compact JSON text; `None` when no
    /// recovery waits. The table is left empty: the run ends at the pause.
    pub(crate) fn journal_at_pause(
        &mut self,
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) -> Option<String> {
        let entries = std::mem::take(&mut self.entries);
        if entries.is_empty() {
            return None;
        }
        let mut rows = Vec::with_capacity(entries.len());
        for (id, park) in entries {
            rows.push(journal(&id, park, stamper, sink));
        }
        serde_json::to_string(&rows).ok()
    }
}

/// Journal one waiting recovery's evidence and give its `parked` row.
fn journal(id: &str, park: Parked, stamper: &mut dyn Stamper, sink: &mut dyn EventSink) -> Value {
    let attempts = park.attempts();
    let Parked { resume, origin, .. } = park;
    match origin {
        Origin::Live {
            note,
            retries,
            agent_events,
            decisions,
            declassified,
            pending,
            ..
        } => {
            emit(
                stamper,
                sink,
                EventKind::TaskStarted,
                &[("task", s(id)), ("note", s(&note))],
            );
            let ran = (&decisions[..], &retries[..], &agent_events[..]);
            crate::settle::emit_ran_preamble(id, &declassified, ran, stamper, sink);
            let failed = &pending.failed;
            row(
                id,
                (&failed.record, attempts),
                resume.as_ref(),
                failed.cost_usd,
            )
        }
        // Nothing ran in this leg: the recorded error and attempts, no spend.
        Origin::Replayed(recorded) => row(
            id,
            (&recorded.mark.recovered_from, attempts),
            resume.as_ref(),
            None,
        ),
    }
}

/// One `parked` row: the task, its error, its attempts, the three hashes its
/// stamp holds and, when it spent, its spend.
fn row(
    id: &str,
    (error, attempts): (&TaskErrorRecord, u32),
    stamp: Option<&ResumeStamp>,
    cost_usd: Option<f64>,
) -> Value {
    let mut row = Map::new();
    row.insert("task".to_owned(), json!(id));
    row.insert("code".to_owned(), json!(error.code));
    row.insert("message".to_owned(), json!(error.message));
    row.insert("transient".to_owned(), json!(error.transient));
    row.insert("attempts".to_owned(), json!(attempts));
    if let Some(stamp) = stamp {
        row.insert(fields::DEF_HASH.to_owned(), json!(stamp.def_hash));
        row.insert(fields::INPUT_HASH.to_owned(), json!(stamp.input_hash));
        if let Some(core) = stamp.def_hash_core() {
            row.insert(fields::DEF_HASH_CORE.to_owned(), json!(core));
        }
    }
    if let Some(cost) = cost_usd {
        row.insert("cost_usd".to_owned(), json!(cost));
    }
    Value::Object(row)
}
