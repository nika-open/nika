// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A gate a SKIPPED producer closed is a skip spreading, not a block.

use super::{RunView, TaskRow, TaskState};

/// The runtime's note on a GATE cancellation (#1198): an edge of the task
/// did not admit how its producer settled (`blocked_by` names that one).
pub(crate) const GATE_CLOSED_NOTE: &str = "gate: an edge did not admit";

impl RunView {
    /// The producer whose SKIP closed `task_id`'s gate, when that is the
    /// whole story: the producer was skipped (a closed `when:`), or was
    /// itself cancelled this way further up. `b` under `after: { a:
    /// success }` never runs once `a` is skipped, and that is the skip
    /// spreading down the graph, not a fault. `None` for every other row:
    /// a failure's cascade, an operator stop, a gate an outcome closed.
    pub(crate) fn skipped_upstream(&self, task_id: &str) -> Option<&str> {
        let producer = self.blocked_by(task_id)?;
        let mut id = task_id;
        // Each step climbs one edge, and a chain of edges never holds more
        // rows than the run has: the bound keeps a malformed stream finite.
        for _ in 0..self.rows.len() {
            let row = self.row(id)?;
            if row.state != TaskState::Cancelled || row.note != GATE_CLOSED_NOTE {
                return None;
            }
            let up = self.blocked_by(id)?;
            match self.row(up)?.state {
                TaskState::Skipped => return Some(producer),
                TaskState::Cancelled => id = up,
                _ => return None,
            }
        }
        None
    }

    fn row(&self, id: &str) -> Option<&TaskRow> {
        self.index.get(id).and_then(|&i| self.rows.get(i))
    }
}
