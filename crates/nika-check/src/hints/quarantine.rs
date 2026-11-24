// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `assert-quarantine` hint: which writes a red assert can leave behind.
//!
//! The run teardown's quarantine (`nika-dap` · `quarantine`) acts on a run
//! that settles FAILED, whatever task failed: each file a Success-settled
//! `nika:write` / `nika:edit` task CREATED in that run moves under
//! `.nika/quarantine/<run>/`. A file that existed before the run stays in
//! place, its prior bytes kept under `originals/`. A writer admitted by an
//! `after:` entry on `failure`, `terminal` or `unwind` writes the record of
//! the failure and keeps its file. Other effects (`nika:chart`, `nika:emit`)
//! never move.
//!
//! A red `nika:assert` is the deliberate way to fail a run, so the hint asks
//! one question per assert: which writers can still finish when it fails?
//! A writer the assert gates is cancelled before it writes: some route from
//! the assert to it requires the assert to pass (a value read, `after:
//! success`) and every later hop requires its producer to have run (the gate
//! algebra · [`EdgeKind::admits`]). A writer on the failure path is spared.
//! A writer the assert waits for (it reads what that writer wrote) has
//! settled before the assert runs: no gate on the assert can apply to it, so
//! it is not listed. When no writer is left, the assert already runs before
//! every write it can stop and the hint is silent.

use std::collections::{BTreeMap, BTreeSet};

use nika_schema::raw::{RawAction, RawTask, RawWorkflow};
use nika_schema::types::AfterPredicate;

use crate::analyzer::edges::{EdgeKind, SettledState, incoming_of};

use super::{Hint, hint};

/// One hint per `nika:assert` that leaves a quarantined writer ungated.
pub(super) fn push_assert_quarantine_hint(hints: &mut Vec<Hint>, wf: &RawWorkflow) {
    let writers: Vec<&str> = wf
        .tasks
        .iter()
        .map(|task| &task.value)
        .filter(|t| moves_on_a_failed_run(t))
        .map(|t| t.id.value.as_str())
        .collect();
    if writers.is_empty() {
        return;
    }
    let forward = forward_edges(wf);
    for task in &wf.tasks {
        let t = &task.value;
        if !invokes(t, "nika:assert") {
            continue;
        }
        let id = t.id.value.as_str();
        let gated = cancelled_when_failed(&forward, id);
        let upstream = upstream_of(wf, id);
        let open: Vec<&str> = writers
            .iter()
            .copied()
            .filter(|w| !gated.contains(w) && !upstream.contains(*w))
            .collect();
        if open.is_empty() {
            continue;
        }
        let list = open
            .iter()
            .map(|w| format!("`{w}`"))
            .collect::<Vec<_>>()
            .join(" · ");
        hints.push(hint(
            "assert-quarantine",
            id,
            format!(
                "`nika:assert` on `{id}` does not gate {list}: they can still write when it \
                 fails, and a failed run (this assert or any task) moves each file a \
                 `nika:write`/`nika:edit` task created into `.nika/quarantine/<run>/`. A file \
                 that existed before the run stays in place, its prior bytes kept under \
                 `originals/`; a writer admitted by `after:` on `failure`, `terminal` or \
                 `unwind` keeps its file. Gate each writer on the assert (`after: {{ {id}: \
                 success }}`) so a red assert stops it before it writes, or admit it with \
                 `after: {{ {id}: terminal }}` to keep its file from a red run"
            ),
        ));
    }
}

/// A writer whose created file the teardown moves when the run fails.
fn moves_on_a_failed_run(t: &RawTask) -> bool {
    (invokes(t, "nika:write") || invokes(t, "nika:edit"))
        && !t.after.iter().any(|(_, predicate)| {
            matches!(
                predicate.value,
                AfterPredicate::Failure | AfterPredicate::Terminal | AfterPredicate::Unwind
            )
        })
}

fn invokes(t: &RawTask, tool: &str) -> bool {
    matches!(&t.action, RawAction::Invoke(a) if a.tool().is_some_and(|x| x.value == tool))
}

/// Producer id → every `(consumer id, edge kind)` a task declares on it.
fn forward_edges(wf: &RawWorkflow) -> BTreeMap<String, Vec<(&str, EdgeKind)>> {
    let mut out: BTreeMap<String, Vec<(&str, EdgeKind)>> = BTreeMap::new();
    for task in &wf.tasks {
        let t = &task.value;
        for (producer, kind) in incoming_of(t) {
            out.entry(producer)
                .or_default()
                .push((t.id.value.as_str(), kind));
        }
    }
    out
}

/// Every task `target` waits for, directly or through others: each has settled before `target`
/// runs, so no gate on `target` can apply to it (one would make a cycle).
fn upstream_of(wf: &RawWorkflow, target: &str) -> BTreeSet<String> {
    let producers: BTreeMap<&str, Vec<String>> = wf
        .tasks
        .iter()
        .map(|task| {
            let t = &task.value;
            let of = incoming_of(t).into_iter().map(|(producer, _)| producer);
            (t.id.value.as_str(), of.collect())
        })
        .collect();
    let mut seen = BTreeSet::new();
    let mut stack = vec![target.to_owned()];
    while let Some(task) = stack.pop() {
        for producer in producers.get(task.as_str()).into_iter().flatten() {
            if seen.insert(producer.clone()) {
                stack.push(producer.clone());
            }
        }
    }
    seen
}

/// The tasks a failed `source` cancels: a consumer whose edge from it admits
/// no failure, then every consumer of a cancelled task whose edge admits no
/// cancellation. Edges compose by intersection, so one such edge suffices.
fn cancelled_when_failed<'a>(
    forward: &BTreeMap<String, Vec<(&'a str, EdgeKind)>>,
    source: &str,
) -> BTreeSet<&'a str> {
    let mut dead = BTreeSet::new();
    let mut stack = Vec::new();
    for &(consumer, kind) in forward.get(source).into_iter().flatten() {
        if !kind.admits(SettledState::Failure) && dead.insert(consumer) {
            stack.push(consumer);
        }
    }
    while let Some(task) = stack.pop() {
        for &(consumer, kind) in forward.get(task).into_iter().flatten() {
            if !kind.admits(SettledState::Cancelled) && dead.insert(consumer) {
                stack.push(consumer);
            }
        }
    }
    dead
}
