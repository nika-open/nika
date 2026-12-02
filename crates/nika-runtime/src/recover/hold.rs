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
    /// ([`Self::sink_parks`] names which).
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

    /// The parks the next forced round resolves, in task-id order. Only
    /// the SINK loops of the wait graph are forced: the strongly connected
    /// components that no wait edge leaves (recoveries awaiting one
    /// another, directly or through a held task, and nothing outside the
    /// loop that could still settle). A loop that also awaits a task
    /// outside it is forced only once that task settled, and a park on no
    /// loop drains with its target's real record: round after round, the
    /// loops go in reverse topological order of the condensation.
    ///
    /// Within a sink loop, the fewest parks: first those that await only
    /// parks (they read the loop's other recoveries as failed, as
    /// recoveries that read each other always did), which can free a held
    /// task of the loop to run, so a park that awaits it then drains with
    /// its real record. Only when no park of the loop qualifies (each one
    /// awaits a held task) are they all forced, and a target that never
    /// ran is unresolved.
    ///
    /// Once the covered parks drained, a stall or the end of a run always
    /// holds a sink loop with a park (every waiting task waits on another
    /// one, and held tasks alone cannot close a loop: that would be a
    /// precedence cycle, which the checker refuses). Should none be found,
    /// every park is named. One round is O(V+E) ([`sink_loops`]).
    pub(crate) fn sink_parks(&self, wf: &RawWorkflow) -> Vec<String> {
        let next = self.wait_graph(wf);
        let (loop_of, _) = sink_loops(&next);
        let is_park = |id: &str| self.entries.contains_key(id);
        let reads_parks = |id: &str| {
            next.get(id)
                .is_some_and(|targets| targets.iter().all(|&target| is_park(target)))
        };
        let first: BTreeSet<usize> = loop_of
            .iter()
            .filter(|&(&id, _)| is_park(id) && reads_parks(id))
            .map(|(_, &number)| number)
            .collect();
        let parks: Vec<String> = loop_of
            .iter()
            .filter(|&(&id, number)| is_park(id) && (!first.contains(number) || reads_parks(id)))
            .map(|(&id, _)| id.to_owned())
            .collect();
        if parks.is_empty() {
            return self.entries.keys().cloned().collect();
        }
        parks
    }

    /// The wait graph: each park points at the tasks it awaits that still
    /// wait themselves (parked or held), each held task at its producers
    /// that still wait.
    fn wait_graph<'a>(&'a self, wf: &'a RawWorkflow) -> BTreeMap<&'a str, Vec<&'a str>> {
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
        next
    }
}

/// The loops of a wait graph that no edge leaves (its sink strongly
/// connected components): each of their nodes mapped to its loop's
/// number, in node order, and the steps the search took (a node entered
/// or an edge followed: exactly V+E). One iterative Tarjan pass, so a
/// long chain cannot exhaust the stack.
pub(super) fn sink_loops<'a>(
    next: &BTreeMap<&'a str, Vec<&'a str>>,
) -> (BTreeMap<&'a str, usize>, usize) {
    let slot: BTreeMap<&str, usize> = next.keys().enumerate().map(|(i, &id)| (id, i)).collect();
    let edges: Vec<Vec<usize>> = next
        .values()
        .map(|targets| {
            targets
                .iter()
                .filter_map(|t| slot.get(t).copied())
                .collect()
        })
        .collect();
    let mut search = Tarjan::new(edges.len());
    for root in 0..edges.len() {
        search.visit(root, &edges);
    }
    let mut leaves = vec![false; search.found];
    for (node, targets) in edges.iter().enumerate() {
        for &target in targets {
            if search.component[node] != search.component[target] {
                leaves[search.component[node]] = true;
            }
        }
    }
    let sinks = next
        .keys()
        .zip(&search.component)
        .filter(|&(_, &number)| !leaves[number])
        .map(|(&id, &number)| (id, number))
        .collect();
    (sinks, search.steps)
}

/// Tarjan's strongly connected components, iterative (an explicit call
/// stack of `(node, next edge)`): every node is entered once and every
/// edge followed once.
struct Tarjan {
    /// Discovery number of each node (`usize::MAX`: not entered yet).
    order: Vec<usize>,
    low: Vec<usize>,
    on_stack: Vec<bool>,
    /// Component number of each node, numbered as they close.
    component: Vec<usize>,
    stack: Vec<usize>,
    calls: Vec<(usize, usize)>,
    entered: usize,
    found: usize,
    steps: usize,
}

impl Tarjan {
    fn new(count: usize) -> Self {
        Self {
            order: vec![usize::MAX; count],
            low: vec![0; count],
            on_stack: vec![false; count],
            component: vec![usize::MAX; count],
            stack: Vec::new(),
            calls: Vec::new(),
            entered: 0,
            found: 0,
            steps: 0,
        }
    }

    fn enter(&mut self, node: usize) {
        self.order[node] = self.entered;
        self.low[node] = self.entered;
        self.entered += 1;
        self.stack.push(node);
        self.on_stack[node] = true;
        self.calls.push((node, 0));
        self.steps += 1;
    }

    fn visit(&mut self, root: usize, edges: &[Vec<usize>]) {
        if self.order[root] != usize::MAX {
            return;
        }
        self.enter(root);
        while let Some(top) = self.calls.last_mut() {
            let node = top.0;
            if let Some(&target) = edges[node].get(top.1) {
                top.1 += 1;
                self.steps += 1;
                if self.order[target] == usize::MAX {
                    self.enter(target);
                } else if self.on_stack[target] {
                    self.low[node] = self.low[node].min(self.order[target]);
                }
                continue;
            }
            self.calls.pop();
            if let Some(&(parent, _)) = self.calls.last() {
                self.low[parent] = self.low[parent].min(self.low[node]);
            }
            if self.low[node] == self.order[node] {
                while let Some(member) = self.stack.pop() {
                    self.on_stack[member] = false;
                    self.component[member] = self.found;
                    if member == node {
                        break;
                    }
                }
                self.found += 1;
            }
        }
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
