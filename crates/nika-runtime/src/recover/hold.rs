// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The hold (spec 03 §admit · a task is admitted once EVERY edge producer
//! settled): a task with a producer that is parked on a recovery, or that
//! is held itself, waits instead of reaching the gate with no record for
//! that producer. The gate then judges the producer's FINAL state: a
//! recovered value flows, a failed recovery cancels as any failure does.
//!
//! Admission reads only the park table and the hold list, both mutated on
//! the sequential settle spine, so the split never depends on the
//! wave-parallelism cap. With no park and no hold a wave passes unchanged,
//! which keeps the stream of every other run byte-identical.
//!
//! The wait graph (read by a forced round): a park points at each task it
//! awaits that still waits itself (parked or held), and a held task at
//! each such producer.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use nika_schema::raw::{RawTask, RawWorkflow};
use nika_schema::source::Spanned;

use super::{Parked, ParkedRecoveries};

impl ParkedRecoveries {
    /// The tasks one pass dispatches: first the held tasks that no longer
    /// wait (in the order they were held), then the wave's own tasks that
    /// do not wait. Every other candidate is held. A task released here
    /// never waits on another member of the same pass, so the wave-frozen
    /// records stay the whole truth its pipeline reads.
    ///
    /// An index outside the task list is never held: it reaches the
    /// dispatch, which refuses it (NIKA-1701). A pass (an empty `wave`)
    /// always releases at least one held task, so the passes end. The
    /// caller first resolves a stall ([`Self::stalled`]), so a pass that
    /// finds no held task free has no park left either: every held task
    /// then waits on another held task, a cycle in the precedence graph
    /// that the checker refuses. Rather than loop, it releases them all and
    /// the gate cancels them, loudly.
    pub(crate) fn admit(&mut self, wave: &[usize], wf: &RawWorkflow) -> Vec<usize> {
        if self.entries.is_empty() && self.held.is_empty() {
            return wave.to_vec();
        }
        let held = std::mem::take(&mut self.held);
        let waiting = waiting_ids(&self.entries, &held, wf);
        let mut members = Vec::with_capacity(held.len() + wave.len());
        for index in held.iter().chain(wave).copied() {
            match wf.tasks.get(index) {
                Some(task) if waits(&task.value, &wf.tasks, &waiting) => self.held.push(index),
                _ => members.push(index),
            }
        }
        if wave.is_empty() && members.is_empty() {
            members = std::mem::take(&mut self.held);
        }
        members
    }

    /// Whether a task still waits for a pending recovery.
    pub(crate) fn holds(&self) -> bool {
        !self.held.is_empty()
    }

    /// Every held task still waits while a park remains: no settle can
    /// happen before a forced round resolves some park
    /// ([`Self::parks_to_force`] names which).
    pub(crate) fn stalled(&self, wf: &RawWorkflow) -> bool {
        if self.held.is_empty() || self.entries.is_empty() {
            return false;
        }
        let waiting = waiting_ids(&self.entries, &self.held, wf);
        self.held.iter().all(|&index| {
            wf.tasks
                .get(index)
                .is_some_and(|task| waits(&task.value, &wf.tasks, &waiting))
        })
    }

    /// The parks the next forced round resolves, in task-id order: those
    /// on a cycle of the wait graph (recoveries awaiting one another,
    /// directly or through a held task). A park that only waits BEHIND a
    /// cycle is left to drain once the cycle settled, with its target's
    /// real record. Once the covered parks drained, a stall or the end of
    /// a run always holds a cycle (every waiting task waits on another
    /// one, and held tasks alone cannot close one: that would be a
    /// precedence cycle, which the checker refuses). When none is left (a
    /// park awaiting a task that will not run, at the budget or operator
    /// boundary), every park is named.
    pub(crate) fn parks_to_force(&self, wf: &RawWorkflow) -> Vec<String> {
        let waiting = waiting_ids(&self.entries, &self.held, wf);
        let mut next: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (id, park) in &self.entries {
            let awaited = park.pending.awaiting.iter().map(String::as_str);
            next.insert(id, awaited.filter(|t| waiting.contains(t)).collect());
        }
        for task in self.held.iter().filter_map(|&index| wf.tasks.get(index)) {
            let producers = producers(&task.value, &wf.tasks);
            let blockers = producers.iter().filter_map(|p| waiting.get(p.as_str()));
            next.insert(&task.value.id.value, blockers.copied().collect());
        }
        let on_cycle: Vec<String> = self
            .entries
            .keys()
            .filter(|id| reachable(&next, id.as_str()).contains(id.as_str()))
            .cloned()
            .collect();
        if on_cycle.is_empty() {
            return self.entries.keys().cloned().collect();
        }
        on_cycle
    }
}

/// Every node reachable from `start` over at least one edge of `next`.
fn reachable<'a>(next: &BTreeMap<&'a str, Vec<&'a str>>, start: &str) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut queue: VecDeque<&str> = next.get(start).into_iter().flatten().copied().collect();
    while let Some(node) = queue.pop_front() {
        if seen.insert(node) {
            queue.extend(next.get(node).into_iter().flatten().copied());
        }
    }
    seen
}

/// The ids a task can wait on: every parked task and every held one.
fn waiting_ids<'a>(
    parked: &'a BTreeMap<String, Parked>,
    held: &[usize],
    wf: &'a RawWorkflow,
) -> BTreeSet<&'a str> {
    let held = held
        .iter()
        .filter_map(|&index| wf.tasks.get(index))
        .map(|task| task.value.id.value.as_str());
    parked.keys().map(String::as_str).chain(held).collect()
}

/// The producers of `task` that admission waits for: those of its
/// scheduling edges (the edges the gate judges · an `unwind` attachment
/// never schedules) and the members of every group it folds (one fan-in
/// edge per member).
fn producers(task: &RawTask, tasks: &[Spanned<RawTask>]) -> Vec<String> {
    let mut out: Vec<String> = nika_check::analyzer::edges::incoming_of(task)
        .into_iter()
        .filter(|(_, kind)| kind.is_scheduling())
        .map(|(producer, _)| producer)
        .collect();
    out.extend(
        crate::task::folded_groups(task, tasks)
            .into_values()
            .flatten(),
    );
    out
}

/// Whether `task` has a producer in `waiting`.
fn waits(task: &RawTask, tasks: &[Spanned<RawTask>], waiting: &BTreeSet<&str>) -> bool {
    producers(task, tasks)
        .iter()
        .any(|producer| waiting.contains(producer.as_str()))
}
