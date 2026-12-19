// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The edges ONE producer sends to one reader, judged together (#2380). They compose by
//! intersection (spec 03 §gate algebra v2): the producer settles one state, and every edge must
//! admit it. Each can admit alone while no state admits them all, which is a dead task
//! ([`disagreements`] · the gate lane refuses it as `NIKA-DAG-006`).
//!
//! The pair an author writes without seeing it is an output beside an error of the same task: the
//! output admits a success or a skip, the error a failure or a skip. Only a skip admits both, so
//! the reader is cancelled when the producer succeeds, and the value it binds is `null` whenever
//! it runs: never « the answer if there is one, the error otherwise », which the two bindings look
//! like. The run exits 0 either way. [`scan`] names that pair as a HINT when the producer can skip
//! (an `on_error: { skip: true }` keeps the error there, so the reader does run on a skip). Both
//! name the shape that reads whichever there is: a group fold, whose edge admits every settled
//! state (§group).

use std::collections::BTreeMap;

use nika_schema::raw::{RawTask, RawWorkflow};

use crate::edges::{Edge, EdgeKind};
use crate::settle::{S_ALL, S_CANCELLED, S_FAILURE, S_SKIPPED, S_SUCCESS, edge_mask};

/// One site: the reading task and the advice body (the wrap adds the kind).
pub type Site = (String, String);

/// One line per producer whose edges to one reader (`incoming`: the producer's index and the edge)
/// never admit together, in task order, saying why ([`no_common_state`]). `settles` gives the
/// states a task can settle.
pub fn disagreements<'a>(
    wf: &'a RawWorkflow,
    incoming: &[(usize, EdgeKind)],
    settles: impl Fn(&str) -> u8 + 'a,
) -> impl Iterator<Item = String> + 'a {
    let mut sent: BTreeMap<usize, Vec<EdgeKind>> = BTreeMap::new();
    for &(from, kind) in incoming {
        sent.entry(from).or_default().push(kind);
    }
    sent.into_iter().filter_map(move |(from, kinds)| {
        let producer = &wf.tasks.get(from)?.value;
        no_common_state(&kinds, settles(producer.id.value.as_str()), producer)
    })
}

/// Why the edges of `kinds`, all from `producer`, never admit together, when no state it can
/// settle (`reachable`, the settled-state bitset) is in every pass-set; `None` when one is.
fn no_common_state(kinds: &[EdgeKind], reachable: u8, producer: &RawTask) -> Option<String> {
    let admitted = (kinds.iter()).fold(S_ALL, |mask, kind| mask & edge_mask(*kind));
    if reachable & admitted != 0 {
        return None;
    }
    let name = producer.id.value.as_str();
    let mut edges: Vec<String> = Vec::new();
    for kind in kinds.iter().filter(|kind| edge_mask(**kind) != S_ALL) {
        let edge = format!("{} {{{}}}", kind.wire_kind(), state_names(edge_mask(*kind)));
        if !edges.contains(&edge) {
            edges.push(edge);
        }
    }
    let mut why = format!(
        "no one state of `{name}` admits every edge from it: {}, and `{name}` can only settle \
         {{{}}} (edges from one task compose by intersection · spec 03 \u{a7}gate algebra v2); \
         this task is cancelled on every run",
        edges.join(" · "),
        state_names(reachable)
    );
    if output_beside_error(kinds) {
        why.push_str("; ");
        why.push_str(&fold_instead(producer));
    }
    Some(why)
}

/// The terminal statuses a set holds, as the spec spells them.
#[must_use]
pub fn state_names(set: u8) -> String {
    [
        (S_SUCCESS, "success"),
        (S_FAILURE, "failure"),
        (S_SKIPPED, "skipped"),
        (S_CANCELLED, "cancelled"),
    ]
    .iter()
    .filter(|(bit, _)| set & bit != 0)
    .map(|(_, name)| *name)
    .collect::<Vec<_>>()
    .join(", ")
}

/// Every reader of both the output and the error of one task, in task order, one site per
/// (reader, producer) pair. `dead` answers for a reader the gate lane already refuses: it is not
/// said twice.
#[must_use]
pub fn scan(wf: &RawWorkflow, edges: &[Edge], dead: impl Fn(&str) -> bool) -> Vec<Site> {
    let mut sent: BTreeMap<(usize, usize), Vec<&Edge>> = BTreeMap::new();
    for edge in edges {
        sent.entry((edge.to, edge.from)).or_default().push(edge);
    }
    sent.into_iter()
        .filter_map(|((to, from), edges)| {
            let reader = wf.tasks.get(to)?.value.id.value.as_str();
            let producer = &wf.tasks.get(from)?.value;
            let binding = |kind: EdgeKind| {
                let edge = edges.iter().find(|edge| edge.kind == kind)?;
                edge.binding.clone()
            };
            let value = binding(EdgeKind::Value)?;
            let error = binding(EdgeKind::FailureObservation)?;
            let id = producer.id.value.as_str();
            let advice = format!(
                "`{value}` reads the output of `{id}` and `{error}` its error, and only a \
                 skipped `{id}` admits both: this task is cancelled when `{id}` succeeds, and \
                 `{value}` is null whenever it runs; {}",
                fold_instead(producer)
            );
            (!dead(reader)).then(|| (reader.to_owned(), advice))
        })
        .collect()
}

/// Whether the edges one producer sends hold both a read of its value and of its error.
fn output_beside_error(kinds: &[EdgeKind]) -> bool {
    kinds.contains(&EdgeKind::Value) && kinds.contains(&EdgeKind::FailureObservation)
}

/// The shape that reads the output if there is one and the error otherwise: the producer's group,
/// the one it joins already or one to give it.
fn fold_instead(producer: &RawTask) -> String {
    let id = producer.id.value.as_str();
    let (group, give) = match &producer.group {
        Some(group) => (group.value.clone(), String::new()),
        None => (
            format!("{id}_outcome"),
            format!("give `{id}` a group (`group: {id}_outcome`) and "),
        ),
    };
    format!(
        "to read whichever there is, {give}bind `${{{{ group.{group} }}}}`: one record per member, \
         its `status`, `output` and `error`, whatever happened"
    )
}
