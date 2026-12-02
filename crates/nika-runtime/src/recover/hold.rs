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

use std::collections::{BTreeMap, BTreeSet};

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
    /// always releases at least one held task, so the passes end: when
    /// none is free it releases them all and the gate cancels them,
    /// loudly. The caller resolves a stalled park table first
    /// ([`Self::stalled`]), after which a held task is always free unless
    /// the precedence graph had a cycle, which the checker refuses.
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

    /// Every held task still waits while a park remains: the recoveries
    /// and the tasks waiting on them form a cycle no settle can break, so
    /// only the workflow-end rule ([`super::resolve_at_end`]) progresses.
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

/// Whether `task` has a producer in `waiting`: through a scheduling edge
/// (the edges the gate judges · an `unwind` attachment never schedules) or
/// as a member of a group it folds (one fan-in edge per member).
fn waits(task: &RawTask, tasks: &[Spanned<RawTask>], waiting: &BTreeSet<&str>) -> bool {
    let by_edge = nika_check::analyzer::edges::incoming_of(task)
        .iter()
        .filter(|(_, kind)| kind.is_scheduling())
        .any(|(producer, _)| waiting.contains(producer.as_str()));
    by_edge
        || crate::task::folded_groups(task, tasks)
            .values()
            .flatten()
            .any(|member| waiting.contains(member.as_str()))
}
