// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The order the traces of one scan are removed in, and what a removal
//! that failed keeps (#1968). The collection at a run's start and
//! `nika trace rm` in bulk share it.
//!
//! A chain of pauses goes from its start: a pause before the legs that
//! passed it on, those before the run that answered it, and so on down the
//! chain. A removal that stops midway (a removal that fails, a process
//! that is stopped) then never leaves a pause standing without the run that
//! answered it: that pause would read as waiting, and answering it would
//! run again what that run already did.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::Runs;
use crate::store::{Continuations, TraceMeta};

/// Remove the `chosen` traces of `traces`, one scan of one directory
/// (indices into it), through `remove`, which removes one journal and says
/// whether it is gone. Returns the traces removed.
///
/// The members of a chain of pauses go first, from its start (see the
/// module doc), then the other runs, then the child traces they cite. A
/// trace is held, never handed to `remove`, while:
///
/// - the trace before it on its chain was chosen and is still there: a
///   removal that fails keeps every later member of its chain;
/// - it answered a pause that stays, and no other run left answers it;
/// - it passed on a pause that stays and was answered: the run that
///   answered the pause reaches it through this one;
/// - it is a child trace outside any chain, and a run that cites it is
///   still there.
pub fn remove_in_order(
    traces: &[TraceMeta],
    chosen: &BTreeSet<usize>,
    remove: &mut dyn FnMut(&Path) -> bool,
) -> BTreeSet<usize> {
    let answers = Continuations::of(traces);
    let runs = Runs::of(traces, &answers);
    let answered = answered_by(&answers, traces.len());
    let members = chain_members(&answers, traces.len());
    let chosen: BTreeSet<usize> = (chosen.iter().copied())
        .filter(|&i| i < traces.len())
        .collect();
    let mut removed = BTreeSet::new();
    for i in order(&runs, &answers, &members, &chosen) {
        let behind =
            (answers.after(i)).is_some_and(|at| chosen.contains(&at) && !removed.contains(&at));
        let orphans = answered.get(&i).is_some_and(|&pause| {
            !removed.contains(&pause)
                && !(answers.by(pause).iter()).any(|&leg| leg != i && !chosen.contains(&leg))
        });
        let carries = (answers.passes_on(i))
            .is_some_and(|pause| !removed.contains(&pause) && !answers.awaits_answer(pause));
        let cited =
            !members.contains(&i) && (runs.roots_of[i].iter()).any(|root| !removed.contains(root));
        if !behind && !orphans && !carries && !cited && remove(&traces[i].path) {
            removed.insert(i);
        }
    }
    removed
}

/// The pause each run answered ([`Continuations::by`], read from the run's
/// side): a run names at most one.
fn answered_by(answers: &Continuations, traces: usize) -> BTreeMap<usize, usize> {
    (0..traces)
        .flat_map(|pause| answers.by(pause).iter().map(move |&leg| (leg, pause)))
        .collect()
}

/// The traces that go before the run that answered their pause: an
/// answered pause, a pause a leg passed on, and that leg.
fn chain_members(answers: &Continuations, traces: usize) -> BTreeSet<usize> {
    let mut members = BTreeSet::new();
    for i in 0..traces {
        if !answers.by(i).is_empty() {
            members.insert(i);
        }
        if let Some(pause) = answers.passes_on(i) {
            members.extend([pause, i]);
        }
    }
    members
}

/// The order `chosen` is removed in: the members of a chain of pauses,
/// the earliest first, then the roots, then the children they cite.
fn order(
    runs: &Runs,
    answers: &Continuations,
    members: &BTreeSet<usize>,
    chosen: &BTreeSet<usize>,
) -> Vec<usize> {
    let (mut chain, rest): (Vec<usize>, Vec<usize>) =
        chosen.iter().partition(|&i| members.contains(i));
    chain.sort_by_key(|&i| (answers.depth(i), i));
    let (roots, children): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&i| runs.is_root(i));
    chain.into_iter().chain(roots).chain(children).collect()
}
