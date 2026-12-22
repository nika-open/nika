// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The identity of a recovery's render (spec 17 `recover_identity`): the
//! JCS+blake3 digest of the value `recover:` renders to, read over the
//! records as a resume rebuilds them. A leg that serves, or evaluates
//! again, the tasks the render reads therefore computes the same identity
//! from the same values, whatever their clocks and however they settled.

use std::collections::{BTreeMap, BTreeSet};

use nika_schema::Spanned;
use nika_schema::raw::RawTask;
use nika_schema::types::OnErrorAction;
use nika_tmpl::expression::{NamespaceRef, expr_refs, scan_templates};
use serde_json::{Value, json};

use crate::ValueBound;
use crate::bags::ValueBags;
use crate::expr::{self, Scope};
use crate::record::{TaskRecord, TaskStatus, TerminalCause};

use super::{PriorRecovery, PriorSuccess, ResumeContext, ResumeStamp};

/// The identity of `template`, a task's `recover:`, rendered as `scope`
/// renders it (its value authorities, `with:`, `item` and `index`) over the
/// [`projection`] of the scope's records, `tasks` naming the workflow's
/// tasks. `None` when that render fails, or when its canonical text carries
/// a value the scope guards (a resolved secret, a connection's credential):
/// no digest is taken over such a value.
pub(crate) fn recover_identity(
    template: &Value,
    scope: &Scope<'_>,
    tasks: &[Spanned<RawTask>],
) -> Option<String> {
    let records = projection(scope.records(), tasks, read_ids(template).as_ref());
    // A room's bound holds this render too, counted apart from the run's own.
    let bound = scope
        .value_bound()
        .map(|room| ValueBound::new(room.limit()));
    let projected = (ValueBags::of(scope).scope(&records))
        .with_value_bound(bound.as_ref())
        .with_task_context(scope.with_namespace(), scope.item(), scope.index(), None);
    let value = expr::render_json(template, &projected).ok()?;
    let text = super::jcs_text(&value)?;
    let secrets = super::HeldSecrets::new(&scope.guarded());
    let carries = |seen: &str| secrets.found_in(seen);
    if carries(text.as_str()) || any_text(&value, &carries) {
        return None;
    }
    Some(blake3::hash(text.as_bytes()).to_hex().to_string())
}

/// The identity of a `for_each` task's recovery: the JCS+blake3 digest of
/// the pairs (`index`, the identity of that row's render), one per recovered
/// row in index order. `None` when no row recovered or when any recovered
/// row has no identity.
pub(crate) fn fan_out_identity(rows: &[(usize, Option<String>)]) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let mut rows = rows.to_vec();
    rows.sort_by_key(|(index, _)| *index);
    let pairs = (rows.iter())
        .map(|(index, identity)| Some(json!([index, identity.as_deref()?])))
        .collect::<Option<Vec<Value>>>()?;
    super::jcs_blake3(&Value::Array(pairs))
}

/// The ids of the tasks `template` reads (`tasks.<id>`), or `None` when it
/// may read any of them: a bare `tasks`, an id computed at the render, a
/// text that does not scan.
fn read_ids(template: &Value) -> Option<BTreeSet<String>> {
    let mut leaves = Vec::new();
    crate::recover::string_leaves(template, &mut leaves);
    let mut ids = BTreeSet::new();
    for leaf in leaves {
        for island in scan_templates(leaf).ok()? {
            for reference in expr_refs(&island.expr) {
                match reference {
                    NamespaceRef::Tasks { id, .. } if id.is_empty() => return None,
                    NamespaceRef::Tasks { id, .. } => {
                        ids.insert(id);
                    }
                    _ => {}
                }
            }
        }
    }
    Some(ids)
}

/// The records a recovery's identity reads (those of `reads` when it names
/// them, every one otherwise), each as a resume rebuilds it, whichever leg
/// it settled in:
/// - a success recovered by `recover:` is evaluated again by a resume: it
///   reads `success`/`recovered`, its `recovered_from` as its error;
/// - any other success is served by a resume: it reads as the record a
///   resume serves (`success`/`normal`, no error);
/// - any other record reads as it settled.
///
/// Each keeps its output and the `output:` bindings computed from it, and
/// none keeps a clock (`started_at`, `ended_at`, `duration_ms`).
fn projection(
    records: &BTreeMap<String, TaskRecord>,
    tasks: &[Spanned<RawTask>],
    reads: Option<&BTreeSet<String>>,
) -> BTreeMap<String, TaskRecord> {
    let evaluated_again: BTreeSet<&str> = (tasks.iter())
        .map(|task| &task.value)
        .filter(|task| holds_recover(task))
        .map(|task| task.id.value.as_str())
        .collect();
    (records.iter())
        .filter(|(id, _)| reads.is_none_or(|ids| ids.contains(id.as_str())))
        .map(|(id, record)| {
            let again = evaluated_again.contains(id.as_str());
            (id.clone(), rebuilt(record, again))
        })
        .collect()
}

/// One record as [`projection`] reads it; `evaluated_again` when its task's
/// `on_error` holds `recover:`.
fn rebuilt(record: &TaskRecord, evaluated_again: bool) -> TaskRecord {
    let mut read = if record.status != TaskStatus::Success {
        record.clone()
    } else if evaluated_again && record.cause == TerminalCause::Recovered {
        let mut again = record.clone();
        again.error.clone_from(&record.recovered_from);
        again
    } else {
        let (output, named) = (record.output.clone(), record.named.clone());
        crate::settle::served_record(output, named, &record.integrity)
    };
    read.started_at = None;
    read.ended_at = None;
    read.duration_ms = None;
    read
}

/// Whether a journaled recovery stands for the task `stamp` keys this run
/// (spec 17 §a recovered task on resume, rule 1): its definition without
/// the value of `recover:` and its inputs both equal the journal's. A
/// journal with no such definition hash is judged by the whole one.
pub(crate) fn unchanged(stamp: &ResumeStamp, prior: &PriorSuccess, mark: &PriorRecovery) -> bool {
    let definition = match &mark.def_hash_core {
        Some(core) => stamp.def_hash_core() == Some(core.as_str()),
        None => stamp.def_hash == prior.def_hash,
    };
    definition && stamp.input_hash == prior.input_hash
}

/// Whether `task`'s definition this run is the one `prior` journaled,
/// without its inputs. A recovery whose task still holds `recover:` is
/// judged by its definition without the value of `recover:` where the
/// journal carries that hash; every other record by the whole definition. A
/// finished task whose record holds no definition hash is taken for the same.
pub(crate) fn same_definition(task: &RawTask, prior: &PriorSuccess, ctx: &ResumeContext) -> bool {
    if !prior.value_kept && prior.def_hash.is_empty() {
        return true;
    }
    let core = (prior.recovery.as_ref())
        .filter(|_| holds_recover(task))
        .and_then(|mark| mark.def_hash_core.as_deref());
    match core {
        Some(core) => core_definition_digest(task, ctx).is_some_and(|hash| hash == core),
        None => super::definition_digest(task, ctx).is_some_and(|hash| hash == prior.def_hash),
    }
}

/// `task`'s definition hash this run with the value of `recover:` left out
/// (`def_hash_core`), without its inputs. `None` unless its `on_error` holds
/// `recover:` and it has a definition identity this run.
fn core_definition_digest(task: &RawTask, ctx: &ResumeContext) -> Option<String> {
    let definition = super::definition_identity(task, ctx)?;
    let (id, verb) = (task.id.value.clone(), task.action.verb().to_owned());
    super::core_digest(&super::ResumeKey::new(id, verb, definition, Value::Null))
}

/// Whether `task`'s `on_error` holds `recover:`.
pub(crate) fn holds_recover(task: &RawTask) -> bool {
    (task.on_error.as_ref())
        .is_some_and(|on_error| matches!(on_error.value.action, OnErrorAction::Recover(_)))
}

/// Whether `found` holds for any string of `value`, an object's keys
/// included, read as written rather than as the canonical text escapes it.
fn any_text(value: &Value, found: &dyn Fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => found(text.as_str()),
        Value::Array(items) => items.iter().any(|item| any_text(item, found)),
        Value::Object(map) => {
            (map.iter()).any(|(key, item)| found(key.as_str()) || any_text(item, found))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
