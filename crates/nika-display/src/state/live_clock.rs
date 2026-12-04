// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The live clock (#2010). A task's frames reach the fold only when it settles, so the stream
//! is mute while a task runs. The run verb's timer hands the view a reading of its own clock
//! (`Instant` time since the first frame arrived, added to that frame's stamp, in the stream's
//! unix ms): the elapsed readout moves with it, and the task the runtime dispatched first among
//! the unsettled members of the current wave is drawn running with its own timer. Display only:
//! nothing here is folded from an event, and a view that reached its terminal frame reads as if
//! no clock had ever been set (a replay never sets one).
//!
//! The claim is « dispatched first », never « running »: [`RunView::in_flight`] says which task
//! that is and what it cannot see.

use std::collections::BTreeSet;

use super::{RunView, TaskState};

/// What the run verb sets on a view for its live clock: never folded from an event.
#[derive(Debug, Default)]
pub(super) struct LiveClock {
    /// The timer's last reading (unix ms), as [`RunView::set_live_now`] set it.
    now_ms: Option<i64>,
    /// The tasks that invoke `nika:prompt`, as [`RunView::set_prompt_tasks`] named them.
    prompts: BTreeSet<String>,
}

impl RunView {
    /// Set the live clock: `now_ms` is the run verb's reading, `Instant` time since the first
    /// frame arrived added to that frame's stamp (the stream's unix ms). The elapsed readout and
    /// the task dispatched first move with it while the stream is mute (#2010). Display only:
    /// nothing is folded, and a view before its opening frame or after its terminal one ignores
    /// the clock, so a settled view reads the same with or without it (a replay never sets it).
    /// Returns whether the run is open, i.e. whether its timer still has something to move.
    pub fn set_live_now(&mut self, now_ms: i64) -> bool {
        self.live.now_ms = Some(now_ms);
        self.is_open()
    }

    /// Name the tasks that invoke `nika:prompt`: [`Self::in_flight`] never draws one running. A
    /// prompt answers at once or parks the run at the end of its wave without a frame, so the
    /// sibling dispatched after it is the one the stream waits for.
    pub fn set_prompt_tasks(&mut self, tasks: BTreeSet<String>) {
        self.live.prompts = tasks;
    }

    /// The opening frame folded and no terminal one (completed · failed · cancelled · paused).
    fn is_open(&self) -> bool {
        self.first_ts_ms.is_some()
            && self.verdict.is_none()
            && !self.cancelled
            && self.paused_task.is_none()
    }

    /// The live clock while the run is open: `None` before the opening frame, after a terminal
    /// frame (completed · failed · cancelled · paused) and when no timer set it.
    fn live_now(&self) -> Option<i64> {
        self.live.now_ms.filter(|_| self.is_open())
    }

    /// The elapsed readout: the folded span, carried forward by the live clock while the run is
    /// open, never backwards while it is (a frame stamped before the clock's last reading keeps
    /// the larger value). The terminal frame drops the clock: the readout is then the folded
    /// span, which the clock can have run ahead of when it reads another time base than the
    /// stamps (the run verb keeps the clock off under deterministic stamps).
    pub(crate) fn shown_elapsed_ms(&self) -> u64 {
        self.live_now()
            .zip(self.first_ts_ms)
            .and_then(|(now, first)| u64::try_from(now.saturating_sub(first)).ok())
            .map_or(self.elapsed_ms, |live| live.max(self.elapsed_ms))
    }

    /// The task the live clock draws running, with how long it has run (ms): in plan order, the
    /// first member of the first unsettled wave that has not settled and is not a prompt. The
    /// runtime dispatches a wave's members together and delivers their frames in plan order, so
    /// that member is the one it dispatched first among those whose frames the stream still
    /// waits for; a later sibling may already be done, its frames held behind it, and stays
    /// pending. A `nika:prompt` task ([`Self::set_prompt_tasks`]) is never that member: it
    /// answers at once or, with nothing to bind, parks the run at the end of its wave without a
    /// frame of its own while its siblings run. Its clock starts at the last settle of the waves
    /// before (the opening frame for the first). `None` without a live clock or a plan, and once
    /// the member's own frames arrived (the fold then draws it).
    ///
    /// Known limits: the member named can still be one that is not running while a sibling runs
    /// when its `on_error.recover` waits on a task that has not settled (the runtime parks it
    /// without a frame, and a task waiting on a parked one is held out of its wave: either keeps
    /// the clock on that wave), or when it is an `agent:` task stopped at its harness gate (the
    /// pause is recorded without a frame and the run parks at the end of the wave).
    #[must_use]
    pub fn in_flight(&self) -> Option<(&str, u64)> {
        let now = self.live_now()?;
        let plan = self.plan_waves.as_deref()?;
        let row = |id: &str| self.index.get(id).and_then(|&i| self.rows.get(i));
        let settled = |id: &str| {
            row(id).is_some_and(|r| {
                matches!(
                    r.state,
                    TaskState::Ok | TaskState::Failed | TaskState::Skipped | TaskState::Cancelled
                )
            })
        };
        let at = plan
            .iter()
            .position(|wave| wave.iter().any(|id| !settled(id)))?;
        let head = plan
            .get(at)?
            .iter()
            .find(|id| !settled(id) && !self.live.prompts.contains(id.as_str()))?;
        if row(head)?.state != TaskState::Pending {
            return None;
        }
        let opened = plan
            .iter()
            .take(at)
            .flatten()
            .filter_map(|id| row(id).and_then(|r| r.ended_ms))
            .max()
            .or(self.first_ts_ms)?;
        let ran = u64::try_from(now.saturating_sub(opened)).unwrap_or(0);
        Some((head.as_str(), ran))
    }
}
