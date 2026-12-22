// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A recovered `for_each` task on resume (spec 17 §a recovered task on
//! resume, rule 2). Each recovered row is evaluated again with its own
//! `item`, `index` and `with:`, as a live iteration renders it, and never
//! waits: a row whose render would wait for a task fails at once, and the
//! task with it. The task's identity pairs each recovered row with the
//! identity of its render; where it equals the journal's and the journal
//! holds the value, the journaled value is served, otherwise the recovered
//! rows take their evaluated values beside the journaled values of the items
//! that ran. The frame carries the recorded rows without the evidence of the
//! leg that ran them.

use std::collections::BTreeMap;

use nika_schema::raw::{RawTask, RawWorkflow};
use serde_json::Value;

use super::super::fan_out::resolve_fan_out_items;
use super::super::{FanItems, SettleAs, VAR_TYPE_CODE, render_with, runtime_error_record};
use super::{Reevaluated, failed};
use crate::bags::ValueBags;
use crate::errors::RuntimeError;
use crate::expr;
use crate::record::{TaskErrorRecord, TaskRecord};
use crate::resume::{PriorRecovery, PriorSuccess, fan_out_identity, withholds_bytes};

/// The evidence of the leg that ran an item, which a frame that evaluates
/// its recovery again does not carry.
const LEG_EVIDENCE: [&str; 3] = ["duration_ms", "model_reported", "model_reported_source"];

/// Evaluate again every recovered row of a `for_each` task. `None` where
/// the journal cannot stand for the rows the task does not evaluate: its
/// rows do not read back, a row an action gave withholds its bytes, or the
/// record holds no value while some row was not recovered. The task then
/// runs again, as any settled task whose output the journal does not hold.
pub(super) fn evaluate(
    (task, wf): (&RawTask, &RawWorkflow),
    template: &Value,
    (records, bags, boundary_with): (
        &BTreeMap<String, TaskRecord>,
        ValueBags<'_>,
        &BTreeMap<String, Value>,
    ),
    (prior, mark): (&PriorSuccess, &PriorRecovery),
) -> Option<Reevaluated> {
    let table = mark.items.as_deref().and_then(without_leg_evidence)?;
    let collection = &task.for_each.as_ref()?.value;
    let max_items = task.max_items.as_ref().map(|cap| cap.value);
    let items = match resolve_fan_out_items(collection, max_items, boundary_with, bags) {
        Ok(items) => items,
        Err(settle) => return Some(failed(collection_error(*settle), mark, None)),
    };
    let mut output = action_rows(prior, mark, items.len())?;
    let mut pairs = Vec::with_capacity(mark.rows.len());
    let mut values = Vec::with_capacity(mark.rows.len());
    for &index in &mark.rows {
        let Some(item) = items.get(index) else {
            let gone = format!("the recovered row {index} is not in the for_each collection");
            return Some(failed(
                TaskErrorRecord::new(VAR_TYPE_CODE, gone, false),
                mark,
                None,
            ));
        };
        match row((task, wf), template, (records, bags), (item, index)) {
            Ok((value, identity)) => {
                pairs.push((index, identity));
                values.push((index, value));
            }
            Err(error) => return Some(failed(error, mark, None)),
        }
    }
    let identity = fan_out_identity(&pairs);
    let held = mark.output_held && !withholds_bytes(&prior.output);
    let value = if held && identity.is_some() && identity == mark.recover_identity {
        Value::clone(&prior.output)
    } else {
        for (index, value) in values {
            if let Some(slot) = output.get_mut(index) {
                *slot = value;
            }
        }
        Value::Array(output)
    };
    Some(Reevaluated {
        settled: Ok(value),
        identity,
        recovered_from: mark.recovered_from.clone(),
        attempts: mark.attempts,
        items: Some(FanItems::new(table, mark.rows.len())),
        evaluated: true,
        awaits: None,
    })
}

/// One recovered row rendered again: its `with:` and its `recover:` over
/// `records` with its `item` and `index`, the run's value authorities and
/// no effect authority, and the identity of that render. The first error
/// of either render fails the row.
fn row(
    (task, wf): (&RawTask, &RawWorkflow),
    template: &Value,
    (records, bags): (&BTreeMap<String, TaskRecord>, ValueBags<'_>),
    (item, index): (&Value, usize),
) -> Result<(Value, Option<String>), TaskErrorRecord> {
    let with_ns = render_with(task, &wf.tasks, records, bags, Some(item), Some(index))
        .map_err(|err| runtime_error_record(&err))?;
    let scope =
        (bags.scope(records)).with_task_context(Some(&with_ns), Some(item), Some(index), None);
    let value = expr::render_json(template, &scope)
        .map_err(|err| runtime_error_record(&RuntimeError::from(err)))?;
    let identity = crate::resume::recover_identity(template, &scope, &wf.tasks);
    Ok((value, identity))
}

/// The journaled values of a fan-out of `total` items, its recovered rows
/// to be replaced. `None` where a row an action gave withholds its bytes,
/// or where the record holds no value while some row was not recovered.
fn action_rows(prior: &PriorSuccess, mark: &PriorRecovery, total: usize) -> Option<Vec<Value>> {
    match &*prior.output {
        Value::Array(rows) if rows.len() == total => {
            let held = (rows.iter().enumerate())
                .filter(|(index, _)| !mark.rows.contains(index))
                .all(|(_, value)| !withholds_bytes(value));
            held.then(|| rows.clone())
        }
        _ if mark.rows.len() == total => Some(vec![Value::Null; total]),
        _ => None,
    }
}

/// The error of a `for_each` collection that no longer resolves.
fn collection_error(settle: SettleAs) -> TaskErrorRecord {
    match settle {
        SettleAs::FailedBeforeStart { error, .. } => error,
        _ => TaskErrorRecord::new(
            VAR_TYPE_CODE,
            "the for_each collection holds no item",
            false,
        ),
    }
}

/// The recorded `items` rows as one compact JSON array text, each row
/// without the evidence of the leg that ran it (`child` stays). `None` when
/// the text is not an array of rows.
pub(super) fn without_leg_evidence(items: &str) -> Option<String> {
    let Value::Array(mut rows) = serde_json::from_str::<Value>(items).ok()? else {
        return None;
    };
    for row in &mut rows {
        let row = row.as_object_mut()?;
        for key in LEG_EVIDENCE {
            row.remove(key);
        }
    }
    serde_json::to_string(&rows).ok()
}
