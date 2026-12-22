// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The recovered mark of a journaled success (spec 17 §a recovered task on
//! resume): a record that settled `success`/`recovered` says what repaired
//! it, how many attempts it counted, the digests that judge it again and,
//! for a `for_each` task, which rows were recovered. A record an earlier
//! engine journaled without `outcome` is recovered when its leg journaled
//! `task_recovered` for that task just before it.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use nika_event::{Event, EventKind};
use nika_runtime::TaskErrorRecord;
use nika_runtime::resume::{PriorRecovery, PriorSuccess, fields, withholds_bytes};
use serde_json::Value;

use super::{int_field, str_field};
use crate::spill::held::{HeldValues, Unheld};

/// The `task_items` pages a leg journaled, kept per task until the task's
/// terminal frame takes them.
#[derive(Default)]
pub(super) struct ItemPages {
    pages: BTreeMap<String, BTreeMap<i64, Result<String, Unheld>>>,
}

impl ItemPages {
    /// Read one frame. A `task_items` page is kept for its task; the task's
    /// start forgets the pages an earlier occurrence left, and its terminal
    /// frame takes the pages kept for it, in page order; a new leg forgets
    /// every page. A page `kept` cannot hold is an error once the task ends.
    pub(super) fn read(
        &mut self,
        event: &Event,
        kept: &mut HeldValues,
    ) -> Result<Vec<String>, Unheld> {
        match event.kind {
            EventKind::WorkflowStarted => {
                self.pages.clear();
                Ok(Vec::new())
            }
            EventKind::TaskItems => {
                let (task, page) = (str_field(event, "task"), int_field(event, "page"));
                let items = kept.text(event, "items").transpose();
                if let (Some(task), Some(page), Some(items)) = (task, page, items) {
                    let of_task = self.pages.entry(task.to_owned()).or_default();
                    of_task.insert(page, items.map(Cow::into_owned));
                }
                Ok(Vec::new())
            }
            EventKind::TaskStarted
            | EventKind::TaskCompleted
            | EventKind::TaskCacheHit
            | EventKind::TaskFailed
            | EventKind::TaskSkipped
            | EventKind::TaskCancelled => (str_field(event, "task"))
                .and_then(|task| self.pages.remove(task))
                .map_or(Ok(Vec::new()), |pages| pages.into_values().collect()),
            _ => Ok(Vec::new()),
        }
    }
}

/// What a success journaled: its value, shared by every record of the same one, and its
/// recovered mark.
pub(super) type Recorded = (Arc<Value>, Option<PriorRecovery>);

/// The journaled value of `event` and its recovered mark. A record that
/// journals no `output` reads as `null` when it is recovered (its mark then
/// holds no value); `None` when the value does not read back, or is absent
/// from a record that is not recovered. [`Unheld`] when `kept` cannot hold it.
pub(super) fn read(
    event: &Event,
    before: &[Event],
    pages: &[String],
    kept: &mut HeldValues,
) -> Result<Option<Recorded>, Unheld> {
    if str_field(event, fields::OUTPUT).is_some() {
        let Some(output) = kept.output(event)? else {
            return Ok(None);
        };
        let recovery = mark(event, before, pages, &output, kept)?;
        Ok(Some((output, recovery)))
    } else {
        let recovery = mark(event, before, pages, &Value::Null, kept)?;
        Ok(recovery.map(|mark| (Arc::new(Value::Null), Some(mark.with_output_held(false)))))
    }
}

/// The recovered mark of `event`, a journaled success whose output reads
/// `output`, with the `task_items` pages its leg journaled for it (`pages`)
/// and the frames before it (`before`). `None` unless its `outcome` is
/// `success`/`recovered`, or, for a `task_completed` with no `outcome`,
/// unless its leg journaled `task_recovered` for that task just before it.
pub(super) fn mark(
    event: &Event,
    before: &[Event],
    pages: &[String],
    output: &Value,
    kept: &mut HeldValues,
) -> Result<Option<PriorRecovery>, Unheld> {
    let outcome = kept.outcome(event)?;
    let recovered = str_field(event, "task").and_then(|task| {
        if str_field(event, "outcome").is_some() {
            recorded(outcome.as_deref()?, before, task)
        } else if event.kind == EventKind::TaskCompleted {
            let code = earlier_engine_code(before, task)?;
            Some((TaskErrorRecord::new(code, "", false), 1))
        } else {
            None
        }
    });
    let Some((recovered_from, attempts)) = recovered else {
        return Ok(None);
    };
    let items = items_text(event, pages, kept)?;
    let rows = items.as_deref().map(recovered_rows).unwrap_or_default();
    let text = |key: &str| str_field(event, key).map(str::to_owned);
    Ok(Some(
        PriorRecovery::new(recovered_from, attempts)
            .with_def_hash_core(text(fields::DEF_HASH_CORE))
            .with_recover_identity(text(fields::RECOVER_IDENTITY))
            .with_rows(rows, items)
            .with_output_held(!withholds_bytes(output)),
    ))
}

/// The repaired error and the attempts of an `outcome` that reads
/// `success`/`recovered`; `None` for any other outcome. An outcome that names
/// no readable error takes the code of the leg's `task_recovered` frame.
fn recorded(outcome: &Value, before: &[Event], task: &str) -> Option<(TaskErrorRecord, u32)> {
    let class = outcome.get("class").and_then(Value::as_str);
    let cause = outcome.get("cause").and_then(Value::as_str);
    if (class, cause) != (Some("success"), Some("recovered")) {
        return None;
    }
    let payload = outcome.get("payload");
    let attempts = (payload.and_then(|p| p.get("attempts")))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(1);
    let error = (payload.and_then(|p| p.get("recovered_from")))
        .and_then(error_record)
        .unwrap_or_else(|| {
            let code = earlier_engine_code(before, task).unwrap_or_default();
            TaskErrorRecord::new(code, "", false)
        });
    Some((error, attempts))
}

/// A journaled error object (`{code, message, transient, details?}`) read
/// back; `None` without a code.
fn error_record(value: &Value) -> Option<TaskErrorRecord> {
    let code = value.get("code")?.as_str()?;
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let transient = value
        .get("transient")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let details = value.get("details").cloned();
    Some(TaskErrorRecord::detailed(code, message, transient, details))
}

/// The code of the `task_recovered` frame the leg journaled for `task` just
/// before its completion, as an engine that wrote no `outcome` marked a
/// recovery. The frames before the completion are read back within the
/// leg, those of other tasks passed over, until a frame of that task that
/// marks a recovery or ends or begins an occurrence of it (a terminal
/// frame, `task_scheduled`, `task_started`, `task_retrying`, a pause).
fn earlier_engine_code<'e>(before: &'e [Event], task: &str) -> Option<&'e str> {
    for event in before.iter().rev() {
        if event.kind == EventKind::WorkflowStarted {
            return None;
        }
        if str_field(event, "task") != Some(task) {
            continue;
        }
        match event.kind {
            EventKind::TaskRecovered => return str_field(event, "code"),
            EventKind::TaskCompleted
            | EventKind::TaskCacheHit
            | EventKind::TaskFailed
            | EventKind::TaskSkipped
            | EventKind::TaskCancelled
            | EventKind::TaskScheduled
            | EventKind::TaskStarted
            | EventKind::TaskRetrying
            | EventKind::WorkflowPaused => return None,
            _ => {}
        }
    }
    None
}

/// The recoveries a pause left waiting, read from the `parked` rows of the
/// `workflow_paused` frame `event`, in row order: each planned as a mark
/// that holds no value, with the error and attempts its row states and its
/// three hashes. A row without both hashes, or that does not read back,
/// plans nothing: that task runs.
pub(super) fn parked(event: &Event, recipe: u32) -> Vec<(String, PriorSuccess)> {
    let Some(text) = str_field(event, fields::PARKED) else {
        return Vec::new();
    };
    let Ok(Value::Array(rows)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    (rows.iter())
        .filter_map(|row| parked_row(row, recipe))
        .collect()
}

/// The mark of a recovered task a resume settled `failure` without running
/// its action, read from its `task_failed` frame `event` and the `task_items`
/// pages its leg journaled for it (spec 17 §a recovered task on resume,
/// rules 2 and 6): a mark that holds no value, with the error its
/// `recovered_from` names, the attempts its outcome counts, its hashes and its
/// recorded `items` rows. A failed frame that names no readable
/// `recovered_from`, or lacks a hash, plans nothing.
pub(super) fn failed(
    event: &Event,
    pages: &[String],
    recipe: u32,
    kept: &mut HeldValues,
) -> Result<Option<(String, PriorSuccess)>, Unheld> {
    let (Some(task), Some(def), Some(input)) = (
        str_field(event, "task"),
        str_field(event, fields::DEF_HASH),
        str_field(event, fields::INPUT_HASH),
    ) else {
        return Ok(None);
    };
    let repaired = kept.text(event, fields::RECOVERED_FROM)?;
    let error = (repaired.and_then(|text| serde_json::from_str::<Value>(&text).ok()))
        .and_then(|repaired| error_record(&repaired));
    let Some(error) = error else {
        return Ok(None);
    };
    let attempts = (kept.outcome(event)?)
        .and_then(|outcome| outcome.get("payload")?.get("attempts")?.as_u64())
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(1);
    let items = items_text(event, pages, kept)?;
    let rows = items.as_deref().map(recovered_rows).unwrap_or_default();
    let mark = PriorRecovery::new(error, attempts)
        .with_def_hash_core(str_field(event, fields::DEF_HASH_CORE).map(str::to_owned))
        .with_rows(rows, items)
        .with_recipe(recipe)
        .into_failed();
    let prior = PriorSuccess::new(def.to_owned(), input.to_owned(), Value::Null);
    Ok(Some((task.to_owned(), prior.with_recovery(Some(mark)))))
}

/// The key recipe the `workflow_started` frame `event` declares for its
/// leg's hashes (`resume_key_version`): `1` where it declares none or one
/// that does not read as a version.
pub(super) fn recipe(event: &Event) -> u32 {
    int_field(event, fields::RESUME_KEY_VERSION)
        .and_then(|version| u32::try_from(version).ok())
        .unwrap_or(1)
}

/// One `parked` row read back as the task's planned mark, its hashes taken
/// with `recipe`.
fn parked_row(row: &Value, recipe: u32) -> Option<(String, PriorSuccess)> {
    let text = |key: &str| row.get(key).and_then(Value::as_str);
    let task = text("task")?;
    let (def, input) = (text(fields::DEF_HASH)?, text(fields::INPUT_HASH)?);
    let attempts = (row.get("attempts").and_then(Value::as_u64))
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(1);
    let mark = PriorRecovery::new(error_record(row)?, attempts)
        .with_def_hash_core(text(fields::DEF_HASH_CORE).map(str::to_owned))
        .with_output_held(false)
        .with_recipe(recipe);
    let prior = PriorSuccess::new(def.to_owned(), input.to_owned(), Value::Null);
    Some((task.to_owned(), prior.with_recovery(Some(mark))))
}

/// Whether a recovered record holds every value a recovery did not give:
/// off a fan-out (no `items` rows) always; on one, the value of every row
/// its `items` do not name recovered, none of them withholding bytes. A
/// record that journals no value holds them only when every row was
/// recovered.
pub(super) fn holds_action_rows(output: &Value, mark: &PriorRecovery) -> bool {
    let Some(items) = mark.items.as_deref() else {
        return true;
    };
    let total = serde_json::from_str::<Value>(items)
        .ok()
        .and_then(|rows| rows.as_array().map(Vec::len))
        .unwrap_or(0);
    match output {
        Value::Array(rows) => (rows.iter().enumerate())
            .filter(|(index, _)| !mark.rows.contains(index))
            .all(|(_, row)| !withholds_bytes(row)),
        _ => total == mark.rows.len(),
    }
}

/// The `items` rows `event` journaled, as one JSON array text: its inline
/// `items` field, or the `pages` its leg journaled before it when the frame
/// counts that many (`items_pages`). `None` off a fan-out, and where a page
/// is missing or does not read back.
fn items_text(
    event: &Event,
    pages: &[String],
    kept: &mut HeldValues,
) -> Result<Option<String>, Unheld> {
    let inline = kept.text(event, "items")?.map(Cow::into_owned);
    Ok(inline.or_else(|| paged_items(event, pages)))
}

/// The rows of `pages`, when they are as many as `event` counts.
fn paged_items(event: &Event, pages: &[String]) -> Option<String> {
    let count = usize::try_from(int_field(event, "items_pages")?).ok()?;
    if count != pages.len() {
        return None;
    }
    let mut rows = Vec::new();
    for page in pages {
        let Value::Array(page_rows) = serde_json::from_str::<Value>(page).ok()? else {
            return None;
        };
        rows.extend(page_rows);
    }
    serde_json::to_string(&rows).ok()
}

/// The indices of the rows `items` names `recovered`, in order.
fn recovered_rows(items: &str) -> Vec<usize> {
    let Ok(Value::Array(rows)) = serde_json::from_str::<Value>(items) else {
        return Vec::new();
    };
    let mut indices: Vec<usize> = (rows.iter())
        .filter(|row| row.get("status").and_then(Value::as_str) == Some("recovered"))
        .filter_map(|row| row.get("index").and_then(Value::as_u64))
        .filter_map(|index| usize::try_from(index).ok())
        .collect();
    indices.sort_unstable();
    indices.dedup();
    indices
}
