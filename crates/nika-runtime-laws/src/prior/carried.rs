// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The settled tasks a resumed leg neither served nor ran again, carried on its last frame
//! ([`fields::CARRIED`]): a leg that stops at a gate, or ends before it reaches a task finished
//! earlier, leaves a trace that still says that task is done. Their names go on the line itself
//! ([`fields::CARRIED_TASKS`]): a reader that has lost a record still knows its task ran. The
//! leg's first frame names every task finished before it, for a leg killed before its last one.

use serde_json::{Map, Value, json};

use super::{PriorRecovery, PriorSuccess, ResumePlan};
use crate::approval::Released;
use crate::record::TaskErrorRecord;
use crate::resume_fields::fields;

/// The frame field that names the tasks of `plan`. None for a plan that holds nothing.
#[must_use]
pub fn carried_tasks(plan: &ResumePlan) -> Option<(&'static str, String)> {
    let names: Vec<&String> = plan.keys().collect();
    (!names.is_empty()).then(|| (fields::CARRIED_TASKS, json!(names).to_string()))
}

/// The frame fields that hand `plan` on: the names of its tasks, and their records but those
/// with a value whose text `leaks` a secret, and those whose value the journal did not keep.
/// None for a plan that holds nothing.
#[must_use]
pub fn carried(plan: &ResumePlan, leaks: &dyn Fn(&str) -> bool) -> Vec<(&'static str, String)> {
    let mut fields: Vec<_> = carried_tasks(plan).into_iter().collect();
    let rows: Map<String, Value> = (plan.iter())
        .filter(|(_, prior)| prior.value_kept)
        .filter(|(_, prior)| !values(prior).iter().any(|value| leaks(value)))
        .map(|(task, prior)| (task.clone(), row(prior)))
        .collect();
    if !rows.is_empty() {
        fields.push((fields::CARRIED, Value::Object(rows).to_string()));
    }
    fields
}

/// The tasks a frame named beside the records it carried ([`carried`]).
#[must_use]
pub fn read_carried_tasks(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

/// The records a frame carried, read back from the text [`carried`] gave. A row that does not
/// read back is left out: its task runs, as one with no record does.
#[must_use]
pub fn read_carried(text: &str) -> ResumePlan {
    let Ok(Value::Object(rows)) = serde_json::from_str(text) else {
        return ResumePlan::new();
    };
    (rows.into_iter())
        .filter_map(|(task, row)| Some((task, prior(&row)?)))
        .collect()
}

/// The values the record `prior` holds, as text: what its task returned, the error its recovery
/// repaired and its rows. The rest is digests, counts and the names of the file.
fn values(prior: &PriorSuccess) -> Vec<String> {
    let mut values = vec![prior.output.to_string()];
    if let Some(mark) = &prior.recovery {
        values.push(mark.recovered_from.to_value().to_string());
        values.extend(mark.items.clone());
    }
    values
}

fn row(prior: &PriorSuccess) -> Value {
    let mut row = json!({
        "def_hash": prior.def_hash,
        "input_hash": prior.input_hash,
        "output": *prior.output,
    });
    if let Some(hash) = &prior.approval_shown_hash {
        row["approval_shown_hash"] = json!(hash);
    }
    if let Some(released) = &prior.approval_released {
        row["approval_released"] = released.value();
    }
    if prior.withdrawn {
        row["withdrawn"] = json!(true);
    }
    if let Some(mark) = &prior.recovery {
        row["recovery"] = json!({
            "recovered_from": mark.recovered_from.to_value(),
            "attempts": mark.attempts,
            "def_hash_core": mark.def_hash_core,
            "recover_identity": mark.recover_identity,
            "rows": mark.rows,
            "items": mark.items,
            "output_held": mark.output_held,
            "recipe": mark.recipe,
            "failed": mark.failed,
        });
    }
    row
}

fn prior(row: &Value) -> Option<PriorSuccess> {
    let text = |key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
    let recovery = match row.get("recovery") {
        None => None,
        Some(mark) => Some(recovery(mark)?),
    };
    let prior = PriorSuccess::new(
        text("def_hash")?,
        text("input_hash")?,
        row.get("output")?.clone(),
    )
    .with_approval_shown_hash(text("approval_shown_hash"))
    .with_approval_released(row.get("approval_released").and_then(Released::from_value))
    .with_recovery(recovery);
    let withdrawn = row.get("withdrawn").and_then(Value::as_bool) == Some(true);
    Some(if withdrawn {
        prior.into_withdrawn()
    } else {
        prior
    })
}

fn recovery(mark: &Value) -> Option<PriorRecovery> {
    let text = |key: &str| mark.get(key).and_then(Value::as_str).map(str::to_owned);
    let count = |key: &str| u32::try_from(mark.get(key)?.as_u64()?).ok();
    let error = mark.get("recovered_from")?;
    let recovered_from = TaskErrorRecord::detailed(
        error.get("code")?.as_str()?,
        error.get("message")?.as_str()?,
        error.get("transient")?.as_bool()?,
        error.get("details").cloned(),
    );
    let rows = (mark.get("rows")?.as_array()?.iter())
        .map(|row| usize::try_from(row.as_u64()?).ok())
        .collect::<Option<Vec<usize>>>()?;
    let read = PriorRecovery::new(recovered_from, count("attempts")?)
        .with_def_hash_core(text("def_hash_core"))
        .with_recover_identity(text("recover_identity"))
        .with_rows(rows, text("items"))
        .with_output_held(mark.get("output_held")?.as_bool()?)
        .with_recipe(count("recipe")?);
    let failed = mark.get("failed")?.as_bool()?;
    Some(if failed { read.into_failed() } else { read })
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)] // REASON: test fixtures
mod tests;
