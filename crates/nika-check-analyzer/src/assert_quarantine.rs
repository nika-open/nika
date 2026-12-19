// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `assert-quarantine` hint: which writes a red assert can leave behind.
//!
//! The run teardown's quarantine (`nika-dap` · `quarantine`) acts on a run
//! that settles FAILED, whatever task failed: each file a Success-settled
//! `nika:write` / `nika:edit` task CREATED in that run moves under
//! `.nika/quarantine/<run>/`. A file that existed before the run stays in
//! place, its prior bytes kept under `originals/`. A writer admitted by an
//! `after:` entry on `failure`, `terminal` or `unwind` writes the record of
//! the failure and keeps its file, and so does a `nika:write` marked
//! `keep_on_failure: true` (part of the run's report). Other effects
//! (`nika:chart`, `nika:emit`) never move.
//!
//! A red `nika:assert` is the deliberate way to fail a run, so the hint asks
//! one question per assert: which writers can still finish when it fails?
//! A writer the assert gates is cancelled before it writes: some route from
//! the assert to it requires the assert to pass (a value read, `after:
//! success`) and every later hop requires its producer to have run (the gate
//! algebra · [`EdgeKind::admits`]). A writer on the failure path is spared.
//! A writer the assert waits for (through a `with:` read, an `after:` entry or
//! a `group.<name>` fold, directly or through other tasks) has settled before
//! the assert runs: no gate on the assert can apply to it, so it is not
//! listed. When no writer is left, the assert already runs before every
//! write it can stop and the hint is silent.
//!
//! The gate each listed writer is told to take must clear the hint and raise
//! no other. A writer that reads the assert's `.error` writes the record of
//! its failure: `after: success` would leave it no state to run on (the read
//! passes {failure, skipped}), and `after: terminal` restates that read
//! (`redundant-gate`). `after: failure` keeps its file and runs it only when
//! the assert fails. So does a writer a passing assert cancels through the
//! tasks it reads (it reads a task that reads that `.error`): it is never
//! told to wait for the assert's success either.
//!
//! It descended from `nika-check` (`hints/quarantine.rs`) at the 25k prod-LOC
//! wall (ADR-154): the rule reads the AST and the derived edges alone, and the
//! parent ladder wraps each row into its `assert-quarantine` hint.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use nika_schema::raw::{RawAction, RawTask, RawWorkflow};
use nika_schema::types::AfterPredicate;

use crate::edges::{EdgeKind, SettledState, derive_edges};

/// One `(task id, advice)` row per `nika:assert` that leaves a quarantined writer ungated, in
/// declaration order.
#[must_use]
pub fn scan(wf: &RawWorkflow) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let writers: Vec<&str> = wf
        .tasks
        .iter()
        .map(|task| &task.value)
        .filter(|t| moves_on_a_failed_run(t))
        .map(|t| t.id.value.as_str())
        .collect();
    if writers.is_empty() {
        return rows;
    }
    let graph = Graph::of(wf);
    for task in &wf.tasks {
        let t = &task.value;
        if !invokes(t, "nika:assert") {
            continue;
        }
        let id = t.id.value.as_str();
        let gated = graph.cancelled_when(id, SettledState::Failure);
        let on_failure = graph.cancelled_when(id, SettledState::Success);
        let upstream = graph.upstream_of(id);
        let open: Vec<&str> = writers
            .iter()
            .copied()
            .filter(|w| !gated.contains(w) && !upstream.contains(*w))
            .collect();
        if open.is_empty() {
            continue;
        }
        let (reports, others): (Vec<&str>, Vec<&str>) =
            open.iter().copied().partition(|w| on_failure.contains(w));
        let (reports, through): (Vec<&str>, Vec<&str>) = reports
            .iter()
            .copied()
            .partition(|w| graph.reads_the_error_of(w, id));
        let mut advice = format!(
            "`nika:assert` on `{id}` does not gate {}: they can still write when it fails, and a \
             failed run (this assert or any task) moves each file a `nika:write`/`nika:edit` \
             task created into `.nika/quarantine/<run>/`. A file that existed before the run \
             stays in place, its prior bytes kept under `originals/`; a writer admitted by \
             `after:` on `failure`, `terminal` or `unwind` keeps its file, and so does a \
             `nika:write` marked `keep_on_failure: true`, the run's report.",
            ticked(&open)
        );
        if !others.is_empty() {
            let _ = write!(
                advice,
                " Gate {} on the assert (`after: {{ {id}: success }}`) so a red assert stops it \
                 before it writes, or admit it with `after: {{ {id}: terminal }}` to keep its \
                 file from a red run.",
                ticked(&others)
            );
        }
        if !reports.is_empty() {
            let _ = write!(
                advice,
                " {} reads `tasks.{id}.error`, so it writes the record of the failure: admit it \
                 with `after: {{ {id}: failure }}` to keep its file; it then runs only when \
                 `{id}` fails (`success` would leave that read no state to run on, and \
                 `terminal` restates it).",
                ticked(&reports)
            );
        }
        if !through.is_empty() {
            let _ = write!(
                advice,
                " {} runs only when `{id}` fails: a passing `{id}` cancels a task it reads, so it \
                 writes the record of the failure. Admit it with `after: {{ {id}: failure }}` to \
                 keep its file; `success` would leave it no state to run on.",
                ticked(&through)
            );
        }
        advice.pop();
        rows.push((id.to_owned(), advice));
    }
    rows
}

/// `a` · `b`, each in backticks.
fn ticked(ids: &[&str]) -> String {
    ids.iter()
        .map(|w| format!("`{w}`"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A writer whose created file the teardown moves when the run fails: not
/// on the failure path, and not a `nika:write` marked `keep_on_failure: true`.
fn moves_on_a_failed_run(t: &RawTask) -> bool {
    (invokes(t, "nika:write") || invokes(t, "nika:edit"))
        && !keeps_on_failure(t)
        && !t.after.iter().any(|(_, predicate)| {
            matches!(
                predicate.value,
                AfterPredicate::Failure | AfterPredicate::Terminal | AfterPredicate::Unwind
            )
        })
}

/// The literal mark the teardown reads (`nika-dap` · `quarantine`).
fn keeps_on_failure(t: &RawTask) -> bool {
    invokes(t, "nika:write")
        && matches!(&t.action, RawAction::Invoke(a) if a.args.as_ref().is_some_and(|args| {
            args.value.get("keep_on_failure") == Some(&serde_json::Value::Bool(true))
        }))
}

fn invokes(t: &RawTask, tool: &str) -> bool {
    matches!(&t.action, RawAction::Invoke(a) if a.tool().is_some_and(|x| x.value == tool))
}

/// The workflow's derived edges ([`derive_edges`]: `with:` reads, `group.<name>` folds, one
/// edge per member, and `after:` entries), by task id.
struct Graph<'w> {
    /// Producer → every `(consumer, edge kind)` on it.
    forward: BTreeMap<&'w str, Vec<(&'w str, EdgeKind)>>,
    /// Consumer → every `(producer, edge kind)` it declares.
    backward: BTreeMap<&'w str, Vec<(&'w str, EdgeKind)>>,
}

impl<'w> Graph<'w> {
    fn of(wf: &'w RawWorkflow) -> Self {
        let id: Vec<&str> = wf.tasks.iter().map(|t| t.value.id.value.as_str()).collect();
        let ids: BTreeMap<String, usize> = id
            .iter()
            .enumerate()
            .map(|(i, name)| ((*name).to_owned(), i))
            .collect();
        let mut graph = Self {
            forward: BTreeMap::new(),
            backward: BTreeMap::new(),
        };
        for edge in derive_edges(&wf.tasks, &ids) {
            let (from, to) = (id[edge.from], id[edge.to]);
            graph.forward.entry(from).or_default().push((to, edge.kind));
            graph
                .backward
                .entry(to)
                .or_default()
                .push((from, edge.kind));
        }
        graph
    }

    /// Whether `writer` reads `assert`'s `.error` (a failure-observation edge on it).
    fn reads_the_error_of(&self, writer: &str, assert: &str) -> bool {
        self.backward
            .get(writer)
            .into_iter()
            .flatten()
            .any(|&(from, kind)| from == assert && kind == EdgeKind::FailureObservation)
    }

    /// Every task `target` waits for, directly or through others: each has settled before
    /// `target` runs, so no gate on `target` can apply to it (one would make a cycle).
    fn upstream_of(&self, target: &str) -> BTreeSet<&'w str> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![target];
        while let Some(task) = stack.pop() {
            for &(producer, _) in self.backward.get(task).into_iter().flatten() {
                if seen.insert(producer) {
                    stack.push(producer);
                }
            }
        }
        seen
    }

    /// The tasks `source` cancels when it settles in `state`: a consumer whose edge from it
    /// admits no such state, then every consumer of a cancelled task whose edge admits no
    /// cancellation. Edges compose by intersection, so one such edge suffices.
    fn cancelled_when(&self, source: &str, state: SettledState) -> BTreeSet<&'w str> {
        let mut dead = BTreeSet::new();
        let mut stack = Vec::new();
        for &(consumer, kind) in self.forward.get(source).into_iter().flatten() {
            if !kind.admits(state) && dead.insert(consumer) {
                stack.push(consumer);
            }
        }
        while let Some(task) = stack.pop() {
            for &(consumer, kind) in self.forward.get(task).into_iter().flatten() {
                if !kind.admits(SettledState::Cancelled) && dead.insert(consumer) {
                    stack.push(consumer);
                }
            }
        }
        dead
    }
}
