// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A gate closed by its producer's OWN skip is that skip spreading, not a
//! block. A producer whose error `on_error: { skip: true }` passed over is
//! skipped too, and what waits on it stays that error's fallout. So does
//! what waits on a skipped task AND on a failed one.

use std::collections::BTreeSet;

use nika_event::Event;

use super::{RunView, TaskRow, TaskState, seat_notices, str_field};

/// The runtime's note on a GATE cancellation (#1198): an edge of the task
/// did not admit how its producer settled (`blocked_by` names that one).
pub(crate) const GATE_CLOSED_NOTE: &str = "gate: an edge did not admit";

/// Whether a `task_skipped` frame records the task's own decision: its typed
/// outcome says class `skipped`, cause `gate` (spec 13: a closed `when:`, an
/// empty `for_each`). `on_error: { skip: true }` settles the same event kind
/// with cause `error_skip` and the error it passed over. A frame with no
/// outcome that reads so (an older trace) proves no decision: it stays out.
fn skipped_by_its_gate(event: &Event) -> bool {
    str_field(event, "outcome")
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .is_some_and(|outcome| outcome["class"] == "skipped" && outcome["cause"] == "gate")
}

/// What the fold keeps to tell a skip that spreads from a block, each set
/// written as the task's terminal frame folds.
#[derive(Debug, Default)]
pub(super) struct Ledger {
    /// The skipped tasks whose own gate decided the skip.
    own: BTreeSet<String>,
    /// The gate cancellations that read as a skip ([`RunView::skipped_upstream`]).
    spread: BTreeSet<String>,
    /// The tasks that settled failed, skipped over an error, or cancelled
    /// otherwise than by a skip spreading.
    trouble: BTreeSet<String>,
}

impl RunView {
    /// A skipped task's row settles and keeps the notices its seat sent before the skip (a
    /// failure its policy skips), like every other terminal. Whether the skip was the task's
    /// own decision is kept beside it, from the frame's typed outcome.
    pub(super) fn skip_row(&mut self, event: &Event, ts: i64) {
        if let Some(i) = self.touch(event, TaskState::Skipped) {
            self.rows[i].ended_ms = Some(ts);
            self.rows[i].seat_notices = seat_notices::SeatNotices::of(event);
            let id = self.rows[i].id.clone();
            if skipped_by_its_gate(event) {
                self.skips.trouble.remove(&id);
                self.skips.own.insert(id);
            } else {
                self.skips.own.remove(&id);
                self.skips.trouble.insert(id);
            }
        }
    }

    /// Row `i` settled failed: a gate that closes later may have waited on it.
    pub(super) fn settle_failed(&mut self, i: usize) {
        if let Some(row) = self.rows.get(i) {
            self.skips.trouble.insert(row.id.clone());
        }
    }

    /// Row `i` settled cancelled, its `blocked_by` kept: decides, once,
    /// whether it reads as a skip that spread ([`Self::skipped_upstream`]).
    pub(super) fn settle_cancelled(&mut self, i: usize) {
        let Some(row) = self.rows.get(i) else {
            return;
        };
        let id = row.id.clone();
        let own_skip_upstream = row.note == GATE_CLOSED_NOTE
            && self
                .blocked_by(&id)
                .and_then(|up| Some((up, self.row(up)?.state)))
                .is_some_and(|(up, state)| match state {
                    TaskState::Skipped => self.skips.own.contains(up),
                    TaskState::Cancelled => self.skips.spread.contains(up),
                    _ => false,
                });
        // A task that ran again since it settled is no trouble any more.
        let trouble_before = self.skips.trouble.iter().any(|other| {
            *other != id
                && self.row(other).is_some_and(|row| {
                    matches!(
                        row.state,
                        TaskState::Failed | TaskState::Skipped | TaskState::Cancelled
                    )
                })
        });
        if own_skip_upstream && !trouble_before {
            self.skips.trouble.remove(&id);
            self.skips.spread.insert(id);
        } else {
            self.skips.spread.remove(&id);
            self.skips.trouble.insert(id);
        }
    }

    /// The producer whose own skip closed `task_id`'s gate: the upstream the
    /// runtime named (`blocked_by`), when its gate skipped it (a closed
    /// `when:`, an empty `for_each`) or when it was itself cancelled that
    /// way further up. `b` under `after: { a: success }` never runs once
    /// `a` is skipped, and that is the skip spreading down the graph, not a
    /// fault: the row reads as a skip on every surface, and the record keeps
    /// its `cancelled` status.
    ///
    /// One `blocked_by` names ONE edge: the first, in declaration order,
    /// whose producer settled outside what the edge admits. A task that
    /// waits on several producers can have another edge closed too, by a
    /// failure for one, and no frame lists a task's producers. Every one of
    /// them settled before the gate closed, though, but one whose
    /// `on_error: { recover: … }` still awaits a later task: it has no frame
    /// yet, and its failure afterwards changes nothing here. So the row reads as a
    /// skip only when, as its cancellation folds, NO task of the run has
    /// settled failed, skipped over an error, or cancelled otherwise than
    /// by such a skip: a failure upstream never reads as a skip, whichever
    /// producer the task declares first. The price is the other way round:
    /// such a task settled earlier ELSEWHERE in the run keeps the row a
    /// block too, since the fold cannot tell it is not upstream.
    ///
    /// `None` for every other row: what waits on an error that `on_error: {
    /// skip: true }` turned into a skip, a failure's cascade, an operator
    /// stop, a gate an outcome closed, and a skip whose frame carries no
    /// typed outcome.
    #[must_use]
    pub fn skipped_upstream(&self, task_id: &str) -> Option<&str> {
        let reads_as_skip =
            self.skips.spread.contains(task_id) && self.row(task_id)?.state == TaskState::Cancelled;
        reads_as_skip.then(|| self.blocked_by(task_id)).flatten()
    }

    /// CANCELLED main-lane rows · rides the final meter beside `failed` (the same
    /// #393 honesty style): one root failure cancelling 22 downstream
    /// tasks used to read `23/23 done · 1 failed` — the fallout count
    /// stayed invisible and the wall of `⊘` rows had no summary voice.
    /// A row cancelled only because its producer's own gate skipped it
    /// ([`Self::skipped_upstream`]) is no fallout and is not counted: it
    /// renders as a skip.
    #[must_use]
    pub fn cancelled_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| {
                !self.cleanup.contains_key(&r.id)
                    && r.state == TaskState::Cancelled
                    && self.skipped_upstream(&r.id).is_none()
            })
            .count()
    }

    fn row(&self, id: &str) -> Option<&TaskRow> {
        self.index.get(id).and_then(|&i| self.rows.get(i))
    }
}

#[cfg(test)]
mod tests;
